//! A member's devices.

use std::sync::Arc;

use oniontato_policy::keys;
use oniontato_protocol::{self as protocol, server_frame};
use rusqlite::{Connection, params};

use crate::app::App;
use crate::members::Newcomer;
use crate::session::Session;
use crate::{Error, Reply, approvals, audit, conversations, policy, recovery};

/// Adds a certified device, within the org's limit. Call inside the sign-up's or link's transaction.
pub(crate) fn insert(
    c: &Connection,
    org: [u8; 16],
    user: [u8; 16],
    who: &Newcomer,
    now: i64,
) -> Result<(), Error> {
    check_room(c, org, user, &who.device, false)?;
    // Signing in records when it was last seen, if the org keeps that.
    c.execute(
        "INSERT INTO devices (id, user_id, org_id, cert, name, platform, created_at, last_seen_at, key)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8)",
        params![
            who.device,
            user,
            org,
            who.cert,
            who.device_name,
            who.platform,
            now,
            who.device_key
        ],
    )?;
    Ok(())
}

/// Whether the member may have one more device, and this one is new. Those waiting for approval count; those signed
/// in don't when they are `leaving` for this one.
pub(crate) fn check_room(
    c: &Connection,
    org: [u8; 16],
    user: [u8; 16],
    device: &[u8; 32],
    leaving: bool,
) -> Result<(), Error> {
    let (held, known): (i64, bool) = c.query_row(
        "SELECT (SELECT count(*) FROM devices WHERE user_id = ?1 AND revoked_at IS NULL AND NOT ?3)
              + (SELECT count(*) FROM approvals WHERE user_id = ?1),
                EXISTS (SELECT 1 FROM devices WHERE id = ?2)
             OR EXISTS (SELECT 1 FROM approvals WHERE device_id = ?2)",
        params![user, device, leaving],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if known {
        return Err(Error::conflict("This device is already registered."));
    }
    if held >= policy::load(c, org)?.number(keys::SECURITY_DEVICES_PER_MEMBER) {
        return Err(Error::policy(
            keys::SECURITY_DEVICES_PER_MEMBER,
            "You have as many devices as this org allows.",
        ));
    }
    Ok(())
}

pub(crate) fn seen(c: &Connection, device: &[u8; 32], now: i64) -> Result<(), Error> {
    let org = c.query_row(
        "SELECT org_id FROM devices WHERE id = ?1",
        [device],
        |row| row.get(0),
    )?;
    if !policy::load(c, org)?.flag(keys::RETENTION_LAST_SEEN) {
        return Ok(());
    }
    c.execute(
        "UPDATE devices SET last_seen_at = ?2 WHERE id = ?1",
        params![device, now],
    )?;
    c.execute(
        "UPDATE users SET last_seen_at = ?2 WHERE id = (SELECT user_id FROM devices WHERE id = ?1)",
        params![device, now],
    )?;
    Ok(())
}

/// Revokes one of the user's devices, or all, with their sessions and key packages. Returns how many.
pub(crate) fn revoke(
    c: &Connection,
    user: [u8; 16],
    device: Option<[u8; 32]>,
    now: i64,
) -> Result<usize, Error> {
    let revoked = c.execute(
        "UPDATE devices SET revoked_at = ?3 WHERE user_id = ?1 AND (?2 IS NULL OR id = ?2) AND revoked_at IS NULL",
        params![user, device, now],
    )?;
    for table in ["sessions", "key_packages"] {
        c.execute(
            &format!(
                "DELETE FROM {table} WHERE device_id IN
                 (SELECT id FROM devices WHERE user_id = ?1 AND revoked_at IS NOT NULL)"
            ),
            [user],
        )?;
    }
    Ok(revoked)
}

/// Revokes one of the caller's devices, tells it and closes its sockets.
async fn remove(app: &Arc<App>, s: &Session, device: [u8; 32]) -> Result<(), Error> {
    let (org, user, username, now) = (s.org, s.user, s.username.clone(), app.now());
    let waited = app
        .db
        .write(move |c| {
            let waited = approvals::withdraw(c, user, Some(device))? > 0;
            if !waited && revoke(c, user, Some(device), now)? == 0 {
                return Err(Error::not_found("There is no such device."));
            }
            audit::record(c, org, &username, "removed a device", now)?;
            Ok(waited)
        })
        .await?;
    if waited {
        app.lobby.decided(&device, false);
        recovery::warn(app, user).await?;
        return approvals::tell_admins(app, org).await;
    }
    app.registry.push_device(
        &device,
        server_frame::Body::DeviceRevoked(device.to_vec().into()),
    );
    app.registry.close_device(&device);
    recovery::warn(app, user).await?;
    conversations::devices_changed(app, org, user).await
}

pub async fn list_devices(app: &Arc<App>, s: &Session, _req: protocol::ListDevices) -> Reply {
    let (user, current) = (s.user, s.device);
    let devices = app
        .db
        .read(move |c| {
            let mut statement = c.prepare(
                "SELECT id, name, platform, created_at, last_seen_at, recovered_at IS NOT NULL FROM devices
                 WHERE user_id = ?1 AND revoked_at IS NULL ORDER BY created_at, id",
            )?;
            let rows = statement.query_map([user], |row| {
                let id: [u8; 32] = row.get(0)?;
                Ok(protocol::Device {
                    device_id: id.to_vec().into(),
                    name: row.get(1)?,
                    platform: row.get(2)?,
                    created_at: row.get(3)?,
                    last_seen_at: row.get(4)?,
                    current: id == current,
                    pending: false,
                    recovery: row.get(5)?,
                })
            })?;
            let mut devices = rows.collect::<Result<Vec<_>, _>>()?;
            devices.extend(approvals::devices_of(c, user)?);
            Ok(devices)
        })
        .await?;
    Ok(server_frame::Body::Devices(protocol::Devices { devices }))
}

pub async fn revoke_device(app: &Arc<App>, s: &Session, req: protocol::RevokeDevice) -> Reply {
    let device = req
        .device_id
        .as_ref()
        .try_into()
        .map_err(|_| Error::bad_request("The device id must be 32 bytes."))?;
    remove(app, s, device).await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

pub async fn sign_out(app: &Arc<App>, s: &Session, _req: protocol::SignOut) -> Reply {
    remove(app, s, s.device).await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}
