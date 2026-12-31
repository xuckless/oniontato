//! Linking a device. The new one opens a link and shows a code; a signed-in one certifies it and seals the account to it.
//! `state::Link`'s transitions are in the reducer.

use std::{path::PathBuf, sync::Arc, time::Duration};

use oniontato_protocol::{self as protocol, client_frame, server_frame};
use tokio::time::timeout;

use crate::{
    Id, conversations,
    ctx::{Ctx, Error, now, reply},
    directory::Looks,
    event::{Emit, Event},
    join::{self, Begun, Facts, Joined},
    net,
    state::Link,
};

/// New device: shows the code, waits for another device's offer and writes the account to disk.
pub(crate) async fn start(
    dir: PathBuf,
    key: [u8; 32],
    invite: String,
    device_name: String,
    session_only: bool,
    may_look: bool,
    emit: Emit,
) -> Result<Joined, Error> {
    let say = |link| emit.send(Event::Link(link));
    let result = async {
        let to = join::invite(&invite)?;
        let mut begun = Begun::new(&dir, &key, session_only)?;
        let greeted = net::find(
            &to.addresses,
            &to.org,
            &to.server_key,
            to.directory.as_ref().filter(|_| may_look),
            &mut Looks::default(),
            None,
        )
        .await?;
        let greeted_org = Id::from_slice(&greeted.challenge.org_id)
            .ok_or(Error::Protocol)?
            .0;
        let mut socket = greeted.socket;
        let started = begun.core.link_start(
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
            device_key: started.device_key.into(),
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
        let offered = socket.pushed(|body| match body {
            server_frame::Body::LinkOffered(offered) => Some(offered),
            _ => None,
        });
        let offered = timeout(left, offered)
            .await
            .map_err(|_| Error::Invalid("The code has expired."))??;
        say(Link::Working);

        let (identity, known) = begun.core.link_finish(&offered, greeted_org)?;
        conversations::keep_known(&begun.db, known)?;
        begun.db.persist(&mut begun.core)?;
        let org = greeted.challenge.org.unwrap_or_default();
        let mut facts = Facts {
            addresses: to.addresses,
            org: to.org,
            server_key: to.server_key.to_vec(),
            org_name: org.name,
            org_icon: org.icon.to_vec(),
            user_id: identity.user_id.try_into().map_err(|_| Error::Protocol)?,
            device_id: identity.device_id,
            ..Facts::default()
        };
        facts.keep_directory(to.directory.as_ref(), None);
        // The one that answered goes first: it may be one the directory gave.
        facts.learn(std::slice::from_ref(&greeted.address));
        facts.save(&begun.db)?;
        Ok(begun.done())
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
