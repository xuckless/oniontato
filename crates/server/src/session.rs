//! Signing in: the server proves itself (Hello), then the device does (Authenticate, ResumeSession or Register).
//! Tokens are 32 random bytes, kept hashed. Every later request reloads the [`Session`] here, so a revoked device or
//! a changed role applies at once.

use std::net::IpAddr;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use oniontato_policy::{HOUR_MS, Policy, keys, version};
use oniontato_protocol::{self as protocol, ErrorCode, Role, Versions, context, sign};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::app::{App, random};
use crate::directory::{Holder, share};
use crate::limits::{per_hour, subject};
use crate::members::Newcomer;
use crate::tls::CertHash;
use crate::{Error, approvals, audit, devices, invites, jobs, members, orgs, policy, recovery};

/// Who is asking.
#[derive(Clone, Debug)]
pub struct Session {
    pub org: [u8; 16],
    pub user: [u8; 16],
    pub device: [u8; 32],
    pub role: Role,
    /// The settings a custom role lets them through, besides what `role` does.
    pub grants: Vec<String>,
    pub username: String,
    /// Which signed-in session this is: the hash of its token.
    pub token_hash: [u8; 32],
}

impl Session {
    fn of(user: &members::UserRow, device: [u8; 32], token_hash: [u8; 32]) -> Self {
        Self {
            org: user.org,
            user: user.id,
            device,
            role: user.role,
            grants: user.grants.clone(),
            username: user.username.clone(),
            token_hash,
        }
    }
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

pub(crate) fn auth_valid(
    app: &App,
    greeting: &Greeting,
    device_key: &[u8],
    signature: &[u8],
) -> bool {
    let parts: [&[u8]; 4] = [
        &app.key.id(),
        &greeting.org,
        &greeting.client_nonce,
        &greeting.server_nonce,
    ];
    sign::verify(device_key, context::AUTH, &parts, signature)
}

/// Answers `Hello`. `web` says the client is a browser.
pub(crate) async fn hello(
    app: &App,
    req: protocol::Hello,
    address: IpAddr,
    web: bool,
    CertHash(tls): CertHash,
    straight: bool,
) -> Result<(Greeting, protocol::Challenge), Error> {
    app.rate("hello", &subject(address), app.limits.rates.hello)?;
    let offered = Versions::said(req.min_protocol_version, req.protocol_version);
    Versions::agree(offered, app.versions)
        .map_err(|older| Error::new(ErrorCode::Version, older.advice()))?;
    let client_nonce: [u8; 32] = req
        .client_nonce
        .as_ref()
        .try_into()
        .map_err(|_| Error::bad_request("The client nonce must be 32 bytes."))?;
    if !crate::reach::answers_at(app, &req.address) {
        return Err(Error::forbidden(
            "This server doesn't know that address. Its owner can add it to the server's public addresses.",
        ));
    }
    let org = orgs::by_slug(app, &req.org)
        .await?
        .ok_or_else(|| Error::not_found("There is no org with that name here."))?;
    let policy = policy::of(app, org.id).await?;
    check_address(&policy, address)?;
    if web {
        policy::require_on(app, org.id, keys::SECURITY_WEB_CLIENT).await?;
    }
    let greeting = Greeting {
        org: org.id,
        client_nonce,
        server_nonce: random()?,
    };
    let versions = Versions::signed(offered, app.versions);
    let signed: [&[u8]; 6] = [
        &greeting.client_nonce,
        &greeting.server_nonce,
        &greeting.org,
        &tls,
        &versions,
        req.address.as_bytes(),
    ];
    let signature = app
        .key
        .sign(context::SERVER_HELLO, &signed)
        .ok_or_else(|| Error::internal("the server key could not sign"))?;
    // Only to an app that came straight: what stands in between would not pass UDP on.
    let quic_port = straight
        .then(|| crate::reach::quic_port(app, &req.address))
        .flatten()
        .map(u32::from);
    let quic_signature = match quic_port {
        Some(port) => {
            let offered: [&[u8]; 5] = [
                &greeting.client_nonce,
                &greeting.server_nonce,
                &greeting.org,
                &port.to_be_bytes(),
                req.address.as_bytes(),
            ];
            app.key
                .sign(context::QUIC_OFFER, &offered)
                .ok_or_else(|| Error::internal("the server key could not sign"))?
        }
        None => Vec::new(),
    };
    let challenge = protocol::Challenge {
        quic_port: quic_port.unwrap_or_default(),
        quic_signature: quic_signature.into(),
        server_nonce: greeting.server_nonce.to_vec().into(),
        server_key: app.key.public().to_vec().into(),
        org_id: greeting.org.to_vec().into(),
        tls_cert_sha256: if tls == [0; 32] {
            Default::default()
        } else {
            tls.to_vec().into()
        },
        signature: signature.into(),
        server_time: app.now(),
        org: Some(org.info(&policy)),
        min_client_version: policy.text(keys::SECURITY_MIN_CLIENT_VERSION),
        min_protocol_version: app.versions.min,
        protocol_version: app.versions.max,
    };
    Ok((greeting, challenge))
}

/// Stops an address that keeps failing to sign in, and counts this attempt if it fails.
pub(crate) async fn guarded<T>(
    app: &App,
    org: [u8; 16],
    address: IpAddr,
    attempt: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    let limit = policy::of(app, org)
        .await?
        .number(keys::SECURITY_FAILED_SIGN_INS_PER_HOUR);
    let rate = per_hour(u32::try_from(limit).unwrap_or(u32::MAX));
    let key = [org.as_slice(), &subject(address)].concat();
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

/// A session as it was just made or found, with what the reply needs.
pub(crate) struct Issued {
    token: String,
    signed: SignedIn,
    user: members::UserRow,
    expires_at: i64,
    policy: Policy,
}

/// How a sign-in ends when it isn't refused.
pub(crate) enum Entry {
    SignedIn(Box<SignedIn>, Box<protocol::Session>),
    /// This device waits for an admin.
    Waits([u8; 32]),
}

impl Issued {
    pub(crate) fn entry(self, app: &App) -> Entry {
        let mut me = self.user.wire(app);
        me.online = self.policy.flag(keys::MESSAGES_PRESENCE);
        let reply = protocol::Session {
            token: self.token,
            expires_at: self.expires_at,
            device_id: self.signed.session.device.to_vec().into(),
            me: Some(me),
            policy: self.policy.to_wire(),
            keeps: Some(jobs::keeps(&app.cfg)),
            addresses: crate::reach::shareable(app),
            restore_floor: app.restore_floor,
            no_call_help: crate::reach::no_call_help(app),
            directory: share(app, &Holder::Device(self.signed.session.device)),
            link_directory: share(app, &app.directory.link(self.signed.session.org)),
        };
        Entry::SignedIn(Box::new(self.signed), Box::new(reply))
    }
}

/// Refuses an app older than the org takes. With no minimum the app doesn't say its version, and isn't asked.
pub(crate) fn check_version(policy: &Policy, said: &str) -> Result<(), Error> {
    let least = policy.text(keys::SECURITY_MIN_CLIENT_VERSION);
    if !least.is_empty() && version(said) < version(&least) {
        return Err(Error::new(
            ErrorCode::Version,
            format!("This org needs version {least} of the app or newer. Update it."),
        ));
    }
    Ok(())
}

/// Makes a session. Call inside the sign-in's transaction.
pub(crate) fn issue(
    c: &Connection,
    org: [u8; 16],
    device: [u8; 32],
    address: IpAddr,
    now: i64,
    token: String,
) -> Result<Issued, Error> {
    let user = members::by_device(c, &device)?
        .ok_or_else(|| Error::unauthenticated("This device is not signed up."))?;
    user.check_standing(now)?;
    let policy = policy::load(c, org)?;
    let expires_at = now + policy.number(keys::SECURITY_SESSION_HOURS) * HOUR_MS;
    let token_hash = hash_secret(&token);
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
    Ok(Issued {
        token,
        signed: SignedIn {
            session: Session::of(&user, device, token_hash),
            token_hash,
        },
        user,
        expires_at,
        policy,
    })
}

pub(crate) async fn authenticate(
    app: &Arc<App>,
    greeting: &Greeting,
    req: protocol::Authenticate,
    address: IpAddr,
) -> Result<Entry, Error> {
    let org = greeting.org;
    guarded(app, org, address, async {
        let device: [u8; 32] =
            req.device_id.as_ref().try_into().map_err(|_| Error::bad_request("The device id must be 32 bytes."))?;
        let token = new_secret::<32>()?;
        let now = app.now();
        let key: Option<Vec<u8>> = app
            .db
            .read(move |c| {
                let key = c
                    .query_row(
                        "SELECT key FROM devices WHERE id = ?1
                         UNION ALL SELECT device_key FROM approvals WHERE device_id = ?1",
                        [device],
                        |row| row.get(0),
                    )
                    .optional()?;
                Ok(key)
            })
            .await?;
        let Some(key) = key else {
            return Err(Error::unauthenticated("This device is not signed up."));
        };
        if !auth_valid(app, greeting, &key, &req.signature) {
            return Err(Error::bad_signature("The signature does not match."));
        }
        let issued = app
            .db
            .write(move |c| {
                check_version(&policy::load(c, org)?, &req.client_version)?;
                let found: Option<(Vec<u8>, [u8; 16], Vec<u8>)> = c
                    .query_row(
                        "SELECT d.cert, d.org_id, u.account_key FROM devices d JOIN users u ON u.id = d.user_id
                         WHERE d.id = ?1 AND d.revoked_at IS NULL AND u.removed_at IS NULL",
                        [device],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()?;
                match found {
                    None if approvals::waits(c, &device)? => Ok(None),
                    Some((cert, device_org, account_key))
                        if device_org == org
                            && sign::device_cert_valid(&account_key, &org, &device, &key, &cert) =>
                    {
                        Ok(Some(issue(c, org, device, address, now, token)?))
                    }
                    _ => Err(recovery::why_gone(c, org, &device)?),
                }
            })
            .await?;
        Ok(issued.map_or(Entry::Waits(device), |issued| issued.entry(app)))
    })
    .await
}

/// Why a stored session can no longer be used.
enum Dead {
    Unknown,
    Expired,
    /// Suspended, a guest whose time is over, or somewhere the org takes no connections from.
    Barred(Error),
}

impl From<Dead> for Error {
    fn from(dead: Dead) -> Self {
        match dead {
            Dead::Unknown => Self::unauthenticated("Sign in again."),
            Dead::Expired => Self::expired("The session ended. Sign in again."),
            Dead::Barred(why) => why,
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

fn check_address(policy: &Policy, address: IpAddr) -> Result<(), Error> {
    if policy.admits(address) {
        return Ok(());
    }
    Err(Error::forbidden(
        "This org takes no connections from your network.",
    ))
}

fn stored(
    c: &Connection,
    token_hash: [u8; 32],
    address: IpAddr,
    now: i64,
) -> Result<Result<Stored, Dead>, Error> {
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
    if let Err(why) = user
        .check_standing(now)
        .and_then(|()| check_address(&policy, address))
    {
        return Ok(Err(Dead::Barred(why)));
    }
    Ok(Ok(Stored {
        signed: SignedIn {
            session: Session::of(&user, device, token_hash),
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
) -> Result<Entry, Error> {
    let org = greeting.org;
    guarded(app, org, address, async {
        let token_hash = hash_secret(&req.token);
        let now = app.now();
        let stored = app
            .db
            .write(move |c| {
                check_version(&policy::load(c, org)?, &req.client_version)?;
                let found = stored(c, token_hash, address, now)?;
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
        Ok(Issued {
            token: req.token,
            signed: stored.signed,
            user: stored.user,
            expires_at: stored.expires_at,
            policy: stored.policy,
        }
        .entry(app))
    })
    .await
}

/// The session as it stands now, before each signed-in request. Only what a person does (`active`) keeps it from
/// ending for want of use.
pub(crate) async fn current(
    app: &App,
    token_hash: [u8; 32],
    address: IpAddr,
    active: bool,
) -> Result<Session, Error> {
    let now = app.now();
    let stored = app
        .db
        .read(move |c| stored(c, token_hash, address, now))
        .await??;
    if active && now - stored.last_used_at > 60_000 {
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

pub(crate) fn valid_username(name: &str) -> bool {
    (3..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
}

/// Makes an account and its first device, or asks an admin to: with an invite, or as the org's join mode allows.
pub(crate) async fn register(
    app: &Arc<App>,
    greeting: &Greeting,
    req: protocol::Register,
    address: IpAddr,
) -> Result<Entry, Error> {
    app.rate("register", &subject(address), app.limits.rates.register)?;
    let org = greeting.org;
    guarded(app, org, address, async {
        let username = req.username.to_lowercase();
        if !req.username.is_ascii() || !valid_username(&username) {
            return Err(Error::new(
                ErrorCode::UsernameInvalid,
                "A username has 3 to 32 of a-z, 0-9, _ and .",
            ));
        }
        let display_name = members::valid_name(&req.display_name)?;
        let device_name = members::valid_name(&req.device_name)?;
        let account_key = req.account_key;
        let cert = req
            .device
            .ok_or_else(|| Error::bad_request("The device certificate is missing."))?;
        let device: [u8; 32] = cert
            .device_id
            .as_ref()
            .try_into()
            .map_err(|_| Error::bad_request("The device id must be 32 bytes."))?;
        if !auth_valid(app, greeting, &cert.key, &req.signature)
            || !sign::device_cert_valid(&account_key, &org, &device, &cert.key, &cert.cert)
        {
            return Err(Error::bad_signature("The signature does not match."));
        }
        let who = Newcomer {
            username,
            display_name,
            account_key: account_key.to_vec(),
            device,
            device_key: cert.key.to_vec(),
            cert: cert.cert.to_vec(),
            device_name,
            platform: req.platform,
        };
        let token = new_secret::<32>()?;
        let code = req.invite_code.trim().to_owned();
        let now = app.now();
        let admitted = app
            .db
            .write(move |c| {
                let policy = policy::load(c, org)?;
                check_version(&policy, &req.client_version)?;
                let rules = policy.text(keys::JOINING_RULES);
                if !rules.is_empty() && !ct_eq(&hash_secret(&rules), &req.accepted_rules) {
                    return Err(Error::policy(
                        keys::JOINING_RULES,
                        "Accept the org's rules as they are now to join.",
                    ));
                }
                let role = match (code.as_str(), policy.text(keys::JOINING_MODE).as_str()) {
                    ("", "open") => members::default_role(&policy),
                    ("", "approval") => {
                        members::check_vacant(c, org, &policy, &who)?;
                        members::check_guest(&policy, members::default_role(&policy))?;
                        approvals::insert(c, org, None, &who, now)?;
                        return Ok(None);
                    }
                    ("", _) => return Err(invites::invalid()),
                    // An invite is an admission of its own, whatever the mode.
                    (code, _) => invites::redeem(c, org, &policy, invites::hash_code(code), now)?,
                };
                members::enroll(c, org, &policy, &who, role, now)?;
                Ok(Some(issue(c, org, device, address, now, token)?))
            })
            .await?;
        let Some(issued) = admitted else {
            approvals::tell_admins(app, org).await?;
            return Ok(Entry::Waits(device));
        };
        Ok(issued.entry(app))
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
