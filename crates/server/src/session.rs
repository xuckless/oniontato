//! Signing in: the server proves itself (Hello), then the device does (Authenticate, ResumeSession or Register).
//! Tokens are 32 random bytes, kept hashed. Every later request reloads the [`Session`] here, so a revoked device or
//! a changed role applies at once.

use std::net::IpAddr;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, VerifyingKey};
use oniontato_policy::{HOUR_MS, Policy, keys};
use oniontato_protocol::{self as protocol, ErrorCode, PROTOCOL_VERSION, Role, context};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::app::{App, random};
use crate::limits::per_hour;
use crate::tls::CertHash;
use crate::{Error, audit, devices, invites, jobs, members, orgs, policy};

/// Who is asking.
#[derive(Clone, Debug)]
pub struct Session {
    pub org: [u8; 16],
    pub user: [u8; 16],
    pub device: [u8; 32],
    pub role: Role,
    pub username: String,
    /// Which signed-in session this is: the hash of its token.
    pub token_hash: [u8; 32],
}

/// A signed-in socket.
#[derive(Clone, Debug)]
pub(crate) struct SignedIn {
    pub session: Session,
    pub token_hash: [u8; 32],
}

/// What a socket knows after `Hello`.
#[derive(Clone)]
pub(crate) struct Greeting {
    pub org: [u8; 16],
    pub client_nonce: [u8; 32],
    pub server_nonce: [u8; 32],
}

pub fn hash_secret(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

/// Compares without telling by its timing how much matched.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && std::hint::black_box(a.iter().zip(b).fold(0u8, |diff, (x, y)| diff | (x ^ y))) == 0
}

pub(crate) fn new_secret<const N: usize>() -> Result<String, Error> {
    Ok(URL_SAFE_NO_PAD.encode(random::<N>()?))
}

/// The signature input `context || 0x00 || parts`.
fn signed_input(context: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut input = context.to_vec();
    input.push(0);
    for part in parts {
        input.extend_from_slice(part);
    }
    input
}

fn verify(public: &[u8], input: &[u8], signature: &[u8]) -> bool {
    let Ok(public) = <[u8; 32]>::try_from(public) else {
        return false;
    };
    let Ok(key) = VerifyingKey::from_bytes(&public) else {
        return false;
    };
    let Ok(signature) = Signature::from_slice(signature) else {
        return false;
    };
    key.verify_strict(input, &signature).is_ok()
}

/// Whether the account key certified the device for this org.
pub(crate) fn cert_valid(
    account_key: &[u8],
    org: [u8; 16],
    device: &[u8; 32],
    cert: &[u8],
) -> bool {
    verify(
        account_key,
        &signed_input(context::DEVICE_CERT, &[&org, device]),
        cert,
    )
}

fn auth_valid(app: &App, greeting: &Greeting, device: &[u8; 32], signature: &[u8]) -> bool {
    let key = app.key.public();
    let input = signed_input(
        context::AUTH,
        &[
            &key,
            &greeting.org,
            &greeting.client_nonce,
            &greeting.server_nonce,
        ],
    );
    verify(device, &input, signature)
}

/// Answers `Hello`. `web` says the client is a browser.
pub(crate) async fn hello(
    app: &App,
    req: protocol::Hello,
    address: IpAddr,
    web: bool,
    CertHash(tls): CertHash,
) -> Result<(Greeting, protocol::Challenge), Error> {
    app.rate(
        "hello",
        address.to_string().as_bytes(),
        app.limits.rates.hello,
    )?;
    if req.protocol_version != PROTOCOL_VERSION {
        return Err(Error::new(
            ErrorCode::Version,
            "This server speaks another version of Oniontato. Update the app or the server.",
        ));
    }
    let client_nonce: [u8; 32] = req
        .client_nonce
        .as_ref()
        .try_into()
        .map_err(|_| Error::bad_request("The client nonce must be 32 bytes."))?;
    let org = orgs::by_slug(app, &req.org)
        .await?
        .ok_or_else(|| Error::not_found("There is no org with that name here."))?;
    if web {
        policy::require_on(app, org.id, keys::SECURITY_WEB_CLIENT).await?;
    }
    let greeting = Greeting {
        org: org.id,
        client_nonce,
        server_nonce: random()?,
    };
    let input = signed_input(
        context::SERVER_HELLO,
        &[
            &greeting.client_nonce,
            &greeting.server_nonce,
            &greeting.org,
            &tls,
        ],
    );
    let challenge = protocol::Challenge {
        server_nonce: greeting.server_nonce.to_vec().into(),
        server_key: app.key.public().to_vec().into(),
        org_id: greeting.org.to_vec().into(),
        tls_cert_sha256: if tls == [0; 32] {
            Default::default()
        } else {
            tls.to_vec().into()
        },
        signature: app.key.sign(&input).to_vec().into(),
        server_time: app.now(),
        org: Some(org.info()),
    };
    Ok((greeting, challenge))
}

/// Stops an address that keeps failing to sign in, and counts this attempt if it fails.
async fn guarded<T>(
    app: &App,
    org: [u8; 16],
    address: IpAddr,
    attempt: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    let limit = policy::of(app, org)
        .await?
        .number(keys::SECURITY_FAILED_SIGN_INS_PER_HOUR);
    let rate = per_hour(u32::try_from(limit).unwrap_or(u32::MAX));
    let key = [org.as_slice(), address.to_string().as_bytes()].concat();
    app.limits.peek("failed-sign-in", &key, rate, app.now())?;
    let result = attempt.await;
    if result.as_ref().is_err_and(|e| {
        matches!(
            e.code(),
            ErrorCode::Unauthenticated | ErrorCode::BadSignature | ErrorCode::InviteInvalid
        )
    }) {
        app.limits.record("failed-sign-in", &key, rate, app.now());
    }
    result
}

/// Makes a session and reads what the reply needs. Call inside the sign-in's transaction.
fn issue(
    c: &Connection,
    org: [u8; 16],
    device: [u8; 32],
    address: IpAddr,
    now: i64,
    token: &str,
) -> Result<(SignedIn, members::UserRow, i64, Policy), Error> {
    let user = members::by_device(c, &device)?
        .ok_or_else(|| Error::unauthenticated("This device is not signed up."))?;
    let policy = policy::load(c, org)?;
    let expires_at = now + policy.number(keys::SECURITY_SESSION_HOURS) * HOUR_MS;
    let token_hash = hash_secret(token);
    c.execute(
        "DELETE FROM sessions WHERE device_id = ?1 AND expires_at <= ?2",
        params![device, now],
    )?;
    c.execute(
        "INSERT INTO sessions (token_hash, device_id, created_at, expires_at, last_used_at) VALUES (?1, ?2, ?3, ?4, ?3)",
        params![token_hash, device, now, expires_at],
    )?;
    devices::seen(c, &device, now)?;
    audit::access(c, org, device, address, now)?;
    let session = Session {
        org,
        user: user.id,
        device,
        role: user.role,
        username: user.username.clone(),
        token_hash,
    };
    Ok((
        SignedIn {
            session,
            token_hash,
        },
        user,
        expires_at,
        policy,
    ))
}

fn reply(
    app: &App,
    token: String,
    signed: &SignedIn,
    user: &members::UserRow,
    expires_at: i64,
    policy: &Policy,
) -> protocol::Session {
    let mut me = user.wire(app);
    me.online = policy.flag(keys::MESSAGES_PRESENCE);
    protocol::Session {
        token,
        expires_at,
        device_id: signed.session.device.to_vec().into(),
        me: Some(me),
        policy: policy.to_wire(),
        keeps: Some(jobs::keeps(&app.cfg)),
    }
}

pub(crate) async fn authenticate(
    app: &Arc<App>,
    greeting: &Greeting,
    req: protocol::Authenticate,
    address: IpAddr,
) -> Result<(SignedIn, protocol::Session), Error> {
    let org = greeting.org;
    guarded(app, org, address, async {
        let device: [u8; 32] =
            req.device_id.as_ref().try_into().map_err(|_| Error::bad_request("The device id must be 32 bytes."))?;
        if !auth_valid(app, greeting, &device, &req.signature) {
            return Err(Error::bad_signature("The signature does not match."));
        }
        let token = new_secret::<32>()?;
        let now = app.now();
        let (signed, user, expires_at, policy, token) = app
            .db
            .write(move |c| {
                let found: Option<(Vec<u8>, [u8; 16], Vec<u8>)> = c
                    .query_row(
                        "SELECT d.cert, d.org_id, u.account_key FROM devices d JOIN users u ON u.id = d.user_id
                         WHERE d.id = ?1 AND d.revoked_at IS NULL AND u.removed_at IS NULL",
                        [device],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()?;
                let Some((cert, device_org, account_key)) = found else {
                    return Err(Error::unauthenticated("This device is not signed up."));
                };
                if device_org != org || !cert_valid(&account_key, org, &device, &cert) {
                    return Err(Error::unauthenticated("This device is not signed up."));
                }
                let (signed, user, expires_at, policy) = issue(c, org, device, address, now, &token)?;
                if user.suspended {
                    return Err(Error::forbidden("Your account is suspended."));
                }
                Ok((signed, user, expires_at, policy, token))
            })
            .await?;
        let body = reply(app, token, &signed, &user, expires_at, &policy);
        Ok((signed, body))
    })
    .await
}

/// Why a stored session can no longer be used.
enum Dead {
    Unknown,
    Expired,
    Suspended,
}

impl From<Dead> for Error {
    fn from(dead: Dead) -> Self {
        match dead {
            Dead::Unknown => Self::unauthenticated("Sign in again."),
            Dead::Expired => Self::expired("The session ended. Sign in again."),
            Dead::Suspended => Self::forbidden("Your account is suspended."),
        }
    }
}

struct Stored {
    signed: SignedIn,
    user: members::UserRow,
    expires_at: i64,
    last_used_at: i64,
    policy: Policy,
}

fn stored(c: &Connection, token_hash: [u8; 32], now: i64) -> Result<Result<Stored, Dead>, Error> {
    let found: Option<([u8; 32], i64, i64)> = c
        .query_row(
            "SELECT s.device_id, s.expires_at, s.last_used_at FROM sessions s JOIN devices d ON d.id = s.device_id
             WHERE s.token_hash = ?1 AND d.revoked_at IS NULL",
            [token_hash],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((device, expires_at, last_used_at)) = found else {
        return Ok(Err(Dead::Unknown));
    };
    let Some(user) = members::by_device(c, &device)? else {
        return Ok(Err(Dead::Unknown));
    };
    let policy = policy::load(c, user.org)?;
    let idle_hours = policy.number(keys::SECURITY_IDLE_SIGN_OUT_HOURS);
    if expires_at <= now || (idle_hours > 0 && last_used_at + idle_hours * HOUR_MS <= now) {
        return Ok(Err(Dead::Expired));
    }
    if user.suspended {
        return Ok(Err(Dead::Suspended));
    }
    let session = Session {
        org: user.org,
        user: user.id,
        device,
        role: user.role,
        username: user.username.clone(),
        token_hash,
    };
    Ok(Ok(Stored {
        signed: SignedIn {
            session,
            token_hash,
        },
        user,
        expires_at,
        last_used_at,
        policy,
    }))
}

pub(crate) async fn resume(
    app: &Arc<App>,
    greeting: &Greeting,
    req: protocol::ResumeSession,
    address: IpAddr,
) -> Result<(SignedIn, protocol::Session), Error> {
    let org = greeting.org;
    guarded(app, org, address, async {
        let token_hash = hash_secret(&req.token);
        let now = app.now();
        let stored = app
            .db
            .write(move |c| {
                let found = stored(c, token_hash, now)?;
                match &found {
                    // Another org's token is as good as none.
                    Ok(stored) if stored.signed.session.org != org => {
                        return Ok(Err(Dead::Unknown));
                    }
                    Ok(stored) => {
                        c.execute(
                            "UPDATE sessions SET last_used_at = ?2 WHERE token_hash = ?1",
                            params![token_hash, now],
                        )?;
                        devices::seen(c, &stored.signed.session.device, now)?;
                        audit::access(c, org, stored.signed.session.device, address, now)?;
                    }
                    Err(Dead::Expired) => {
                        c.execute("DELETE FROM sessions WHERE token_hash = ?1", [token_hash])?;
                    }
                    Err(_) => {}
                }
                Ok(found)
            })
            .await??;
        let body = reply(
            app,
            req.token,
            &stored.signed,
            &stored.user,
            stored.expires_at,
            &stored.policy,
        );
        Ok((stored.signed, body))
    })
    .await
}

/// The session as it stands now, before each signed-in request.
pub(crate) async fn current(app: &App, token_hash: [u8; 32]) -> Result<Session, Error> {
    let now = app.now();
    let stored = app.db.read(move |c| stored(c, token_hash, now)).await??;
    if now - stored.last_used_at > 60_000 {
        app.db
            .write(move |c| {
                c.execute(
                    "UPDATE sessions SET last_used_at = ?2 WHERE token_hash = ?1",
                    params![token_hash, now],
                )?;
                Ok(())
            })
            .await?;
    }
    Ok(stored.signed.session)
}

/// Whether only signing in anew helps: the session ran out, or no longer exists.
pub(crate) async fn over(app: &App, token_hash: [u8; 32]) -> bool {
    current(app, token_hash).await.is_err_and(|error| {
        matches!(
            error.to_wire().code(),
            protocol::ErrorCode::Unauthenticated | protocol::ErrorCode::Expired
        )
    })
}

pub(crate) fn valid_username(name: &str) -> bool {
    (3..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
}

/// Redeems an invite: makes the account and its first device.
pub(crate) async fn register(
    app: &Arc<App>,
    greeting: &Greeting,
    req: protocol::Register,
    address: IpAddr,
) -> Result<(SignedIn, protocol::Session), Error> {
    app.rate(
        "register",
        address.to_string().as_bytes(),
        app.limits.rates.register,
    )?;
    let org = greeting.org;
    guarded(app, org, address, async {
        let username = req.username.to_lowercase();
        if !req.username.is_ascii() || !valid_username(&username) {
            return Err(Error::new(ErrorCode::UsernameInvalid, "A username has 3 to 32 of a-z, 0-9, _ and ."));
        }
        let display_name = members::valid_name(&req.display_name)?;
        let device_name = members::valid_name(&req.device_name)?;
        let account_key: [u8; 32] =
            req.account_key.as_ref().try_into().map_err(|_| Error::bad_request("The account key must be 32 bytes."))?;
        let cert = req.device.ok_or_else(|| Error::bad_request("The device certificate is missing."))?;
        let device: [u8; 32] =
            cert.device_id.as_ref().try_into().map_err(|_| Error::bad_request("The device id must be 32 bytes."))?;
        if !auth_valid(app, greeting, &device, &req.signature) || !cert_valid(&account_key, org, &device, &cert.cert) {
            return Err(Error::bad_signature("The signature does not match."));
        }
        let platform = req.platform;
        let user_id: [u8; 16] = random()?;
        let token = new_secret::<32>()?;
        let code_hash = invites::hash_code(&req.invite_code);
        let now = app.now();
        let (signed, user, expires_at, policy, token) = app
            .db
            .write(move |c| {
                let policy = policy::load(c, org)?;
                let role = invites::redeem(c, org, code_hash, now)?;
                let taken: bool = c.query_row(
                    "SELECT EXISTS (SELECT 1 FROM users WHERE org_id = ?1 AND username = ?2)",
                    params![org, username],
                    |row| row.get(0),
                )?;
                if taken {
                    return Err(Error::new(ErrorCode::UsernameTaken, "That username is taken."));
                }
                let banned: bool = c.query_row(
                    "SELECT EXISTS (SELECT 1 FROM bans WHERE org_id = ?1 AND account_key = ?2)",
                    params![org, account_key],
                    |row| row.get(0),
                )?;
                if banned {
                    return Err(Error::forbidden("This account is banned from the org."));
                }
                let known: bool = c.query_row(
                    "SELECT EXISTS (SELECT 1 FROM users WHERE org_id = ?1 AND account_key = ?2 AND removed_at IS NULL)
                         OR EXISTS (SELECT 1 FROM devices WHERE id = ?3)",
                    params![org, account_key, device],
                    |row| row.get(0),
                )?;
                if known {
                    return Err(Error::conflict("This account or device is already registered."));
                }
                if let Some(most) = policy.limit(keys::JOINING_MAX_MEMBERS) {
                    let members: i64 = c.query_row(
                        "SELECT count(*) FROM users WHERE org_id = ?1 AND removed_at IS NULL",
                        [org],
                        |row| row.get(0),
                    )?;
                    if u64::try_from(members).unwrap_or(u64::MAX) >= most {
                        return Err(Error::policy(keys::JOINING_MAX_MEMBERS, "This org is full."));
                    }
                }
                c.execute(
                    "INSERT INTO users (id, org_id, username, display_name, account_key, role, joined_at, last_seen_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
                    params![user_id, org, username, display_name, account_key, role as i32, now],
                )?;
                devices::insert(c, org, user_id, device, &cert.cert, &device_name, platform, now)?;
                audit::record(c, org, &username, "joined", now)?;
                let (signed, user, expires_at, policy) = issue(c, org, device, address, now, &token)?;
                Ok((signed, user, expires_at, policy, token))
            })
            .await?;
        let body = reply(app, token, &signed, &user, expires_at, &policy);
        Ok((signed, body))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames() {
        for good in ["abc", "a.b_c", "x1234567890123456789012345678901"] {
            assert!(valid_username(good), "{good}");
        }
        let long = "a".repeat(33);
        for bad in [
            "ab",
            "has space",
            "dash-ed",
            "ünï",
            "Alice",
            long.as_str(),
            "",
        ] {
            assert!(!valid_username(bad), "{bad}");
        }
    }

    #[test]
    fn constant_time_compare() {
        assert!(ct_eq(b"same", b"same"));
        assert!(!ct_eq(b"same", b"sane"));
        assert!(!ct_eq(b"same", b"sam"));
    }
}
