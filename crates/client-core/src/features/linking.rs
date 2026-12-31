//! Linking a device. The new one opens a link and shows a code; a signed-in one certifies it and seals the account to it.
//! `state::Link`'s transitions are in the reducer.

use std::{path::PathBuf, sync::Arc, time::Duration};

use oniontato_protocol::{self as protocol, client_frame, server_frame};
use tokio::time::{interval, timeout};

use crate::{
    AccountId, Id, conversations,
    ctx::{Ctx, Error, now, random, reply},
    event::{Emit, Event},
    join::{self, Facts},
    net,
    state::Link,
};

/// An account that isn't finished leaves nothing on disk, also when the attempt is cancelled.
struct Unfinished(Option<(PathBuf, AccountId)>);

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some((dir, account)) = self.0.take() {
            join::remove(&dir, account);
        }
    }
}

/// New device: shows the code, waits for another device's offer and writes the account to disk.
pub(crate) async fn start(
    dir: PathBuf,
    key: [u8; 32],
    invite: String,
    device_name: String,
    emit: Emit,
) -> Result<AccountId, Error> {
    let account = AccountId(random()?);
    let say = |link| emit.send(Event::Link(link));
    let result = async {
        let to = join::invite(&invite)?;
        let mut unfinished = Unfinished(Some((dir.clone(), account)));
        let (db, mut core) = join::open(&dir, &key, account)?;
        let greeted = net::greet(&to.addresses, &to.org, &to.server_key).await?;
        let greeted_org = Id::from_slice(&greeted.challenge.org_id)
            .ok_or(Error::Protocol)?
            .0;
        let mut socket = greeted.socket;
        let started = core.link_start(
            to.addresses.clone(),
            to.org.clone(),
            &to.server_key,
            device_name.clone(),
        )?;
        let open = protocol::LinkOpen {
            link_id: started.link_id.to_vec().into(),
            device_id: started.device_id.clone().into(),
            device_name,
            platform: protocol::Platform::Desktop as i32,
        };
        let opened = reply!(
            socket.call(client_frame::Body::LinkOpen(open)).await?,
            LinkOpened
        )?;
        say(Link::Showing {
            code: started.code,
            expires_at: opened.expires_at,
        });

        let left = Duration::from_millis(u64::try_from(opened.expires_at - now()).unwrap_or(0));
        let offered = timeout(left, async {
            let mut ping = interval(net::PING);
            loop {
                tokio::select! {
                    frame = socket.receive() => {
                        if let Some(server_frame::Body::LinkOffered(offered)) = frame?.body {
                            return Ok::<_, Error>(offered);
                        }
                    }
                    _ = ping.tick() => {
                        socket.send(client_frame::Body::Ping(protocol::Ping {})).await?;
                    }
                }
            }
        })
        .await
        .map_err(|_| Error::Invalid("The code has expired."))??;
        say(Link::Working);

        let (identity, known) = core.link_finish(&offered, greeted_org)?;
        conversations::keep_known(&db, known)?;
        db.persist(&mut core)?;
        let org = greeted.challenge.org.unwrap_or_default();
        Facts {
            addresses: to.addresses,
            org: to.org,
            server_key: to.server_key.to_vec(),
            org_name: org.name,
            org_icon: org.icon.to_vec(),
            user_id: identity.user_id.try_into().map_err(|_| Error::Protocol)?,
            device_id: identity.device_id,
            ..Facts::default()
        }
        .save(&db)?;
        unfinished.0 = None;
        Ok(account)
    }
    .await;
    if result.is_ok() {
        say(Link::Done);
    }
    result
}

/// Existing device: reads a code and asks the person before anything is sent.
pub(crate) async fn read_code(ctx: Arc<Ctx>, code: String) -> Result<(), Error> {
    let checked = Facts::load(&ctx.db).and_then(|facts| {
        let payload = oniontato_crypto::Core::link_parse(&code)?;
        if payload.org != facts.org || payload.server_key[..] != facts.server_key[..] {
            return Err(Error::Invalid("That code is for another org."));
        }
        Ok(payload.device_name)
    });
    let next = match checked {
        Ok(device_name) => Link::Confirm {
            account: ctx.account,
            code,
            device_name,
        },
        Err(error) => Link::Failed {
            message: error.to_string(),
        },
    };
    ctx.emit.send(Event::Link(next));
    Ok(())
}

pub(crate) async fn approve(ctx: Arc<Ctx>, code: String) -> Result<(), Error> {
    let sent = async {
        let known = conversations::known_keys(&ctx.db)?;
        let offer = ctx.crypto(|core| core.link_approve(&code, known))?;
        ctx.conn.request(client_frame::Body::LinkOffer(offer)).await
    };
    let next = match sent.await {
        Ok(_) => Link::Done,
        Err(error) => Link::Failed {
            message: error.to_string(),
        },
    };
    ctx.emit.send(Event::Link(next));
    Ok(())
}
