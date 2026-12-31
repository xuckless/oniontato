//! A recovery kit's way in: the account key certifies a new device with no signed-in one. Everything the org asks of a
//! new device holds here too, and every other device of the account hears of it.

use std::net::IpAddr;
use std::sync::Arc;

use oniontato_policy::keys;
use oniontato_protocol::{self as protocol, ErrorCode, context, server_frame, sign};
use rusqlite::{Connection, params};

use crate::app::App;
use crate::limits::subject;
use crate::members::{self, Newcomer};
use crate::session::{self, Entry, Greeting};
use crate::{Error, approvals, audit, conversations, devices, policy};

/// What a proven request came to.
enum Outcome {
    /// An admin has yet to let the device in.
    Waits,
    /// In, and these devices were signed out to make way.
    Admitted(Box<session::Issued>, Vec<[u8; 32]>),
}

/// Answers `Recover`. The signatures are checked before anything is looked up, so that nothing is told about accounts
/// to someone without the key; and only then is the try counted against the account, whose public key is no secret.
pub(crate) async fn recover(
    app: &Arc<App>,
    greeting: &Greeting,
    req: protocol::Recover,
    address: IpAddr,
) -> Result<Entry, Error> {
    app.rate("recover", &subject(address), app.limits.rates.recover)?;
    let org = greeting.org;
    session::guarded(app, org, address, async {
        let device_name = members::valid_name(&req.device_name)?;
        let cert = req
            .device
            .ok_or_else(|| Error::bad_request("The device certificate is missing."))?;
        let device: [u8; 32] = cert
            .device_id
            .as_ref()
            .try_into()
            .map_err(|_| Error::bad_request("The device id must be 32 bytes."))?;
        let account_key = req.account_key.to_vec();
        let server = app.key.id();
        let proof = sign::recovery_parts(
            &server,
            &org,
            &greeting.client_nonce,
            &greeting.server_nonce,
            &device,
            req.replace_devices,
        );
        if !session::auth_valid(app, greeting, &cert.key, &req.signature)
            || !sign::device_cert_valid(&account_key, &org, &device, &cert.key, &cert.cert)
            || !sign::verify(&account_key, context::RECOVERY, &proof, &req.proof)
        {
            return Err(Error::bad_signature("The signature does not match."));
        }
        let account = [org.as_slice(), &sign::id(&account_key)].concat();
        app.rate("recover-account", &account, app.limits.rates.recover_account)?;
        let token = session::new_secret::<32>()?;
        let now = app.now();
        let (replace, version, platform) =
            (req.replace_devices, req.client_version, req.platform);
        let (device_key, cert) = (cert.key.to_vec(), cert.cert.to_vec());
        let (user, outcome) = app
            .db
            .write(move |c| {
                let policy = policy::load(c, org)?;
                session::check_version(&policy, &version)?;
                if members::banned(c, org, &account_key)? {
                    return Err(Error::forbidden("This account is banned from the org."));
                }
                let user = members::by_account(c, org, &account_key)?.ok_or_else(|| {
                    Error::unauthenticated(
                        "This org has no account for this recovery kit. It may have been removed or deleted.",
                    )
                })?;
                user.check_standing(now)?;
                let who = Newcomer {
                    username: user.username,
                    display_name: user.display_name,
                    account_key,
                    device,
                    device_key,
                    cert,
                    device_name,
                    platform,
                };
                if policy.flag(keys::SECURITY_DEVICE_APPROVAL) {
                    devices::check_room(c, org, user.id, &device, replace)?;
                    approvals::insert(c, org, Some(user.id), &who, now)?;
                    c.execute(
                        "UPDATE approvals SET recovery = ?2 WHERE device_id = ?1",
                        params![device, replace],
                    )?;
                    audit::record(c, org, &who.username, "asked to sign in with a recovery kit", now)?;
                    return Ok((user.id, Outcome::Waits));
                }
                let gone = admit(c, org, user.id, &who, replace, now)?;
                audit::record(c, org, &who.username, "signed in with a recovery kit", now)?;
                let issued = session::issue(c, org, device, address, now, token)?;
                Ok((user.id, Outcome::Admitted(Box::new(issued), gone)))
            })
            .await?;
        match outcome {
            Outcome::Waits => {
                approvals::tell_admins(app, org).await?;
                tell(app, org, user, &[]).await?;
                Ok(Entry::Waits(device))
            }
            Outcome::Admitted(issued, gone) => {
                tell(app, org, user, &gone).await?;
                conversations::devices_changed(app, org, user).await?;
                Ok(issued.entry(app))
            }
        }
    })
    .await
}

/// Adds a device that came with a recovery kit, after signing the others out if that was asked. Returns those. Call
/// inside the transaction that decided to let it in.
pub(crate) fn admit(
    c: &Connection,
    org: [u8; 16],
    user: [u8; 16],
    who: &Newcomer,
    replace: bool,
    now: i64,
) -> Result<Vec<[u8; 32]>, Error> {
    let gone = if replace {
        let mut statement =
            c.prepare("SELECT id FROM devices WHERE user_id = ?1 AND revoked_at IS NULL")?;
        let gone = statement
            .query_map([user], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        devices::revoke(c, user, None, now)?;
        approvals::withdraw(c, user, None)?;
        gone
    } else {
        Vec::new()
    };
    devices::insert(c, org, user, who, now)?;
    // The same moment as the others' end: how a signed-out device is told what happened.
    c.execute(
        "UPDATE devices SET recovered_at = ?2 WHERE id = ?1",
        params![who.device, now],
    )?;
    Ok(gone)
}

/// Why a device that proved its key is no longer signed up.
pub(crate) fn why_gone(c: &Connection, org: [u8; 16], device: &[u8; 32]) -> Result<Error, Error> {
    let replaced: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM devices gone JOIN devices came
         ON came.user_id = gone.user_id AND came.recovered_at = gone.revoked_at WHERE gone.id = ?1)",
        [device],
        |row| row.get(0),
    )?;
    if replaced {
        signed_out(c, org)
    } else {
        Ok(Error::unauthenticated("This device is not signed up."))
    }
}

fn signed_out(c: &Connection, org: [u8; 16]) -> Result<Error, Error> {
    let name: String = c.query_row("SELECT name FROM orgs WHERE id = ?1", [org], |row| {
        row.get(0)
    })?;
    Ok(Error::new(
        ErrorCode::Recovery,
        format!(
            "Someone signed in as you with your recovery kit and signed this device out. If that wasn't you, ask an \
             admin of {name} to suspend your account now."
        ),
    ))
}

/// Tells the devices that were signed out why, and closes them; then the rest what they should know.
pub(crate) async fn tell(
    app: &App,
    org: [u8; 16],
    user: [u8; 16],
    gone: &[[u8; 32]],
) -> Result<(), Error> {
    if !gone.is_empty() {
        let why = app.db.read(move |c| signed_out(c, org)).await?.to_wire();
        for device in gone {
            app.registry
                .push_device(device, server_frame::Body::Error(why.clone()));
            app.registry.close_device(device);
        }
    }
    warn(app, user).await
}

/// The recoveries since this device came: devices a kit added that are still there, or still wait.
const SINCE: &str = "WITH me AS (SELECT user_id, created_at FROM devices WHERE id = ?1)
    SELECT d.id, d.name, d.recovered_at, 0 FROM devices d JOIN me USING (user_id)
    WHERE d.id <> ?1 AND d.revoked_at IS NULL AND d.recovered_at >= me.created_at
    UNION ALL
    SELECT a.device_id, a.device_name, a.created_at, 1 FROM approvals a JOIN me USING (user_id)
    WHERE a.recovery IS NOT NULL AND a.created_at >= me.created_at
    ORDER BY 3";

fn since(c: &Connection, device: &[u8; 32]) -> Result<server_frame::Body, Error> {
    let mut statement = c.prepare_cached(SINCE)?;
    let rows = statement.query_map([device], |row| {
        Ok(protocol::RecoveryWarning {
            device_id: row.get::<_, Vec<u8>>(0)?.into(),
            device_name: row.get(1)?,
            at: row.get(2)?,
            pending: row.get(3)?,
        })
    })?;
    Ok(server_frame::Body::RecoveryWarnings(
        protocol::RecoveryWarnings {
            warnings: rows.collect::<Result<_, _>>()?,
        },
    ))
}

/// Pushes one device its warnings, none included, which clears what it showed.
pub(crate) async fn warn_device(app: &App, device: [u8; 32]) -> Result<(), Error> {
    let warnings = app.db.read(move |c| since(c, &device)).await?;
    app.registry.push_device(&device, warnings);
    Ok(())
}

/// [`warn_device`] for every device of the member.
pub(crate) async fn warn(app: &App, user: [u8; 16]) -> Result<(), Error> {
    let warnings = app
        .db
        .read(move |c| {
            let mut statement =
                c.prepare("SELECT id FROM devices WHERE user_id = ?1 AND revoked_at IS NULL")?;
            let devices = statement
                .query_map([user], |row| row.get(0))?
                .collect::<Result<Vec<[u8; 32]>, _>>()?;
            devices
                .into_iter()
                .map(|device| Ok((device, since(c, &device)?)))
                .collect::<Result<Vec<_>, Error>>()
        })
        .await?;
    for (device, body) in warnings {
        app.registry.push_device(&device, body);
    }
    Ok(())
}
