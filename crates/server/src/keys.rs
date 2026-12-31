//! MLS KeyPackages: each device keeps a pool, each package is handed out once.

use std::sync::Arc;

use oniontato_protocol::{self as protocol, claimed_key_packages, server_frame};
use rusqlite::{Connection, OptionalExtension, params};

use crate::app::App;
use crate::session::Session;
use crate::{Error, Reply, conversations};

const MOST: usize = 100;
const MAX_BYTES: usize = 16 * 1024;
/// Below this many left, the device is asked for more.
const FEW: u32 = 10;

/// Those not claimed yet.
fn count(c: &Connection, device: [u8; 32]) -> Result<u32, Error> {
    Ok(c.query_row(
        "SELECT count(*) FROM key_packages WHERE device_id = ?1 AND claimed_conversation IS NULL",
        [device],
        |row| row.get(0),
    )?)
}

/// Tells a device when few of its packages are left.
fn ask_for_more(app: &App, device: &[u8; 32], count: u32) {
    if count < FEW {
        app.registry.push_device(
            device,
            server_frame::Body::KeyPackageCount(protocol::KeyPackageCount { count }),
        );
    }
}

/// [`ask_for_more`] for a device that just connected: its packages may have been claimed while it was away.
pub(crate) async fn check(app: &App, device: [u8; 32]) -> Result<(), Error> {
    let left = app.db.read(move |c| count(c, device)).await?;
    ask_for_more(app, &device, left);
    Ok(())
}

/// The commit that ends `epoch` was accepted: what was claimed for it is spent.
pub(crate) fn spend(c: &Connection, conversation: [u8; 16], epoch: i64) -> Result<(), Error> {
    c.execute(
        "DELETE FROM key_packages WHERE claimed_conversation = ?1 AND claimed_epoch <= ?2",
        params![conversation, epoch],
    )?;
    Ok(())
}

pub async fn upload_key_packages(
    app: &Arc<App>,
    s: &Session,
    req: protocol::UploadKeyPackages,
) -> Reply {
    app.rate("uploads", &s.user, app.limits.rates.uploads)?;
    if req.key_packages.len() > MOST
        || req
            .key_packages
            .iter()
            .any(|package| package.len() > MAX_BYTES)
    {
        return Err(Error::too_large("At most 100 key packages of 16 KiB each."));
    }
    let (device, now) = (s.device, app.now());
    let (had, count) = app
        .db
        .write(move |c| {
            let had = count(c, device)?;
            if req.replace {
                c.execute(
                    "DELETE FROM key_packages WHERE device_id = ?1 AND claimed_conversation IS NULL",
                    [device],
                )?;
            }
            for package in &req.key_packages {
                c.execute(
                    "INSERT INTO key_packages (device_id, data, created_at) VALUES (?1, ?2, ?3)",
                    params![device, package.as_ref(), now],
                )?;
            }
            // The pool keeps the newest.
            c.execute(
                "DELETE FROM key_packages WHERE device_id = ?1 AND id NOT IN
                 (SELECT id FROM key_packages WHERE device_id = ?1 ORDER BY id DESC LIMIT ?2)",
                params![device, MOST as i64],
            )?;
            Ok((had, count(c, device)?))
        })
        .await?;
    // Only now can this device be added to a group: whoever was told of it before found nothing to add it with.
    if had == 0 && count > 0 {
        conversations::devices_changed(app, s.org, s.user).await?;
    }
    Ok(server_frame::Body::KeyPackageCount(
        protocol::KeyPackageCount { count },
    ))
}

pub async fn claim_key_packages(
    app: &Arc<App>,
    s: &Session,
    req: protocol::ClaimKeyPackages,
) -> Reply {
    app.rate("key-claims", &s.user, app.limits.rates.key_claims)?;
    let conversation: [u8; 16] = req
        .conversation_id
        .as_ref()
        .try_into()
        .map_err(|_| Error::bad_request("The conversation id must be 16 bytes."))?;
    let user = s.user;
    let (packages, left) = app
        .db
        .write(move |c| {
            let epoch = conversations::joined(c, conversation, user)?.epoch;
            let members = conversations::audience(c, conversation)?;
            let mut packages = Vec::new();
            let mut left = Vec::new();
            for device in members.into_iter().filter(|device| req.device_ids.iter().any(|id| id.as_ref() == device)) {
                let claimed: Option<Vec<u8>> = c
                    .query_row(
                        "UPDATE key_packages SET claimed_conversation = ?2, claimed_epoch = ?3 WHERE id =
                         (SELECT id FROM key_packages WHERE device_id = ?1
                          AND (claimed_conversation IS NULL OR (claimed_conversation = ?2 AND claimed_epoch = ?3))
                          ORDER BY claimed_conversation IS NULL, id LIMIT 1) RETURNING data",
                        params![device, conversation, epoch],
                        |row| row.get(0),
                    )
                    .optional()?;
                if let Some(data) = claimed {
                    packages.push(claimed_key_packages::One {
                        device_id: device.to_vec().into(),
                        key_package: data.into(),
                    });
                    left.push((device, count(c, device)?));
                }
            }
            Ok((packages, left))
        })
        .await?;
    left.into_iter()
        .for_each(|(device, count)| ask_for_more(app, &device, count));
    Ok(server_frame::Body::ClaimedKeyPackages(
        protocol::ClaimedKeyPackages { packages },
    ))
}
