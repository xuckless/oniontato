//! Linking a new device: it waits under a link id until a signed-in device certifies it. Links live in memory.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use oniontato_protocol::{self as protocol, server_frame};
use rusqlite::params;
use tokio::sync::mpsc;

use crate::app::{App, Outbound};
use crate::session::{Session, cert_valid};
use crate::{Error, Reply, audit, conversations, devices, members};

pub(crate) const TTL_MS: i64 = 10 * 60_000;

#[derive(Clone)]
struct Link {
    org: [u8; 16],
    device: [u8; 32],
    name: String,
    platform: i32,
    tx: mpsc::Sender<Outbound>,
    expires_at: i64,
}

#[derive(Default)]
pub(crate) struct Links(Mutex<HashMap<[u8; 16], Link>>);

impl Links {
    fn lock(&self) -> MutexGuard<'_, HashMap<[u8; 16], Link>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn close(&self, id: &[u8; 16]) {
        self.lock().remove(id);
    }
}

pub(crate) fn link_open(
    app: &App,
    org: [u8; 16],
    req: protocol::LinkOpen,
    address: IpAddr,
    tx: mpsc::Sender<Outbound>,
) -> Result<([u8; 16], protocol::LinkOpened), Error> {
    app.rate(
        "link-open",
        address.to_string().as_bytes(),
        app.limits.rates.link_open,
    )?;
    let id: [u8; 16] = req
        .link_id
        .as_ref()
        .try_into()
        .map_err(|_| Error::bad_request("The link id must be 16 bytes."))?;
    let device = req
        .device_id
        .as_ref()
        .try_into()
        .map_err(|_| Error::bad_request("The device id must be 32 bytes."))?;
    let name = members::valid_name(&req.device_name)?;
    let now = app.now();
    let expires_at = now + TTL_MS;
    let mut links = app.links.lock();
    links.retain(|_, link| link.expires_at > now);
    if links.contains_key(&id) {
        return Err(Error::conflict("That link is already open."));
    }
    links.insert(
        id,
        Link {
            org,
            device,
            name,
            platform: req.platform,
            tx,
            expires_at,
        },
    );
    Ok((id, protocol::LinkOpened { expires_at }))
}

pub async fn link_offer(app: &Arc<App>, s: &Session, req: protocol::LinkOffer) -> Reply {
    let id: [u8; 16] = req
        .link_id
        .as_ref()
        .try_into()
        .map_err(|_| Error::bad_request("The link id must be 16 bytes."))?;
    let cert = req
        .device
        .ok_or_else(|| Error::bad_request("The device certificate is missing."))?;
    let bundle = req
        .bundle
        .ok_or_else(|| Error::bad_request("The link bundle is missing."))?;
    let now = app.now();
    let link = app
        .links
        .lock()
        .get(&id)
        .filter(|link| link.org == s.org && link.expires_at > now)
        .cloned()
        .ok_or_else(|| Error::expired("That link has ended. Start again on the new device."))?;
    if cert.device_id.as_ref() != link.device {
        return Err(Error::bad_request("The certificate is for another device."));
    }
    let (org, user, username) = (s.org, s.user, s.username.clone());
    let device = app
        .db
        .write(move |c| {
            let account_key: Vec<u8> = c.query_row(
                "SELECT account_key FROM users WHERE id = ?1",
                params![user],
                |row| row.get(0),
            )?;
            if !cert_valid(&account_key, org, &link.device, &cert.cert) {
                return Err(Error::bad_signature("The signature does not match."));
            }
            devices::insert(
                c,
                org,
                user,
                link.device,
                &cert.cert,
                &link.name,
                link.platform,
                now,
            )?;
            audit::record(c, org, &username, "linked a device", now)?;
            let offered = protocol::LinkOffered {
                link_id: id.to_vec().into(),
                bundle: Some(bundle),
            };
            let frame = protocol::ServerFrame {
                request_id: 0,
                body: Some(server_frame::Body::LinkOffered(offered)),
            };
            Ok((
                frame,
                protocol::Device {
                    device_id: link.device.to_vec().into(),
                    name: link.name,
                    platform: link.platform,
                    created_at: now,
                    last_seen_at: now,
                    current: false,
                },
            ))
        })
        .await?;
    let (offered, device) = device;
    // Removing the link drops its sender, after the offer is queued.
    if let Some(link) = app.links.lock().remove(&id) {
        // A new device that left can still sign in: it is registered now.
        let _ = link.tx.try_send(Outbound::Frame(Box::new(offered)));
    }
    conversations::devices_changed(app, org, user).await?;
    Ok(server_frame::Body::Device(device))
}
