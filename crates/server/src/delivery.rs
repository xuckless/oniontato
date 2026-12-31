//! MLS commits, messages and typing. The server orders commits and never reads what is encrypted.

use std::sync::Arc;

use oniontato_policy::keys;
use oniontato_protocol::prost::Message as _;
use oniontato_protocol::{
    self as protocol, Content, ErrorCode, Event, Protection, Role, content, event, server_frame,
};
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::app::App;
use crate::conversations::{audience, id16, joined, member_devices};
use crate::limits::per_minute;
use crate::mailbox::{self, Post};
use crate::session::Session;
use crate::{Error, Reply, files, policy};

/// What an encrypted message may hold beyond its text: MLS, padding and thumbnails.
const ENVELOPE_MAX: usize = 200 * 1024;

fn stale() -> Error {
    Error::new(
        ErrorCode::StaleEpoch,
        "The group has changed. Apply the change and try again.",
    )
}

/// An event from the sender's device.
fn from(s: &Session, conversation: [u8; 16], seq: i64, sent_at: i64, body: event::Body) -> Event {
    Event {
        event_id: 0,
        conversation_id: conversation.to_vec().into(),
        seq: seq.cast_unsigned(),
        sent_at,
        sender_user_id: s.user.to_vec().into(),
        sender_device_id: s.device.to_vec().into(),
        body: Some(body),
    }
}

pub async fn send_commit(app: &Arc<App>, s: &Session, req: protocol::SendCommit) -> Reply {
    let conversation = id16(&req.conversation_id)?;
    let (s, now) = (s.clone(), app.now());
    let epoch = mailbox::commit(app, move |c| {
        let room = joined(c, conversation, s.user)?;
        if room.protection != Protection::E2ee {
            return Err(Error::bad_request("This conversation is not encrypted."));
        }
        let print: [u8; 32] = Sha256::new()
            .chain_update(s.device)
            .chain_update(&req.commit)
            .finalize()
            .into();
        if req.epoch != room.epoch.cast_unsigned() {
            // The answer to this very commit was lost.
            let last: Option<[u8; 32]> = c.query_row(
                "SELECT last_commit FROM conversations WHERE id = ?1",
                [conversation],
                |row| row.get(0),
            )?;
            if req.epoch.checked_add(1) == Some(room.epoch.cast_unsigned()) && last == Some(print) {
                return Ok((room.epoch.cast_unsigned(), Vec::new()));
            }
            return Err(stale());
        }
        if req.commit.is_empty() && req.epoch != 0 {
            return Err(Error::bad_request("The commit is missing."));
        }
        let mut devices = member_devices(c, conversation, s.user)?;
        let welcomed = req
            .welcome_device_ids
            .iter()
            .map(|id| {
                devices
                    .iter()
                    .copied()
                    .find(|device| id.as_ref() == device)
                    .ok_or_else(|| {
                        Error::bad_request("A welcomed device is not in this conversation.")
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let next = room.epoch + 1;
        c.execute(
            "UPDATE conversations SET epoch = ?2, last_commit = ?3 WHERE id = ?1",
            params![conversation, next, print],
        )?;
        let mut posts = Vec::new();
        // Before the first epoch nobody else holds the group.
        if req.epoch > 0 {
            devices.retain(|device| *device != s.device && !welcomed.contains(device));
            posts.push(Post {
                devices,
                event: from(&s, conversation, 0, now, event::Body::MlsCommit(req.commit)),
            });
        }
        if !welcomed.is_empty() {
            posts.push(Post {
                devices: welcomed,
                event: from(
                    &s,
                    conversation,
                    0,
                    now,
                    event::Body::MlsWelcome(req.welcome),
                ),
            });
        }
        Ok((next.cast_unsigned(), posts))
    })
    .await?;
    Ok(server_frame::Body::CommitAccepted(
        protocol::CommitAccepted { epoch },
    ))
}

pub async fn send_message(app: &Arc<App>, s: &Session, req: protocol::SendMessage) -> Reply {
    let conversation = id16(&req.conversation_id)?;
    let client_id = id16(&req.client_id)?;
    let policy = policy::of(app, s.org).await?;
    let per = u32::try_from(policy.number(keys::MESSAGES_PER_MINUTE)).unwrap_or(u32::MAX);
    app.rate("messages", &s.user, per_minute(per))?;
    let most = usize::try_from(policy.number(keys::MESSAGES_MAX_BYTES)).unwrap_or(usize::MAX);
    let (s, now, types) = (s.clone(), app.now(), policy.clone());
    let accepted = mailbox::commit(app, move |c| {
        let sent = c
            .query_row(
                "SELECT seq, sent_at FROM sent WHERE device_id = ?1 AND client_id = ?2",
                params![s.device, client_id],
                |row| Ok(protocol::MessageAccepted { seq: row.get::<_, i64>(0)?.cast_unsigned(), sent_at: row.get(1)? }),
            )
            .optional()?;
        if let Some(sent) = sent {
            return Ok((sent, Vec::new()));
        }
        let room = joined(c, conversation, s.user)?;
        if !room.may_post(s.user, s.role) {
            return Err(Error::forbidden("Only moderators may post here."));
        }
        let seq = room.last_seq + 1;
        let too_large = || Error::policy(keys::MESSAGES_MAX_BYTES, "This message is too large.");
        let body = match (room.protection, req.ciphertext.is_empty(), req.plaintext.is_empty()) {
            (Protection::E2ee, false, true) => {
                if room.epoch == 0 || req.epoch != room.epoch.cast_unsigned() {
                    return Err(stale());
                }
                if req.ciphertext.len() > most.saturating_add(ENVELOPE_MAX) {
                    return Err(too_large());
                }
                event::Body::MlsMessage(req.ciphertext)
            }
            (Protection::ServerReadable, true, false) => {
                let text = match Content::decode(req.plaintext.clone())?.body {
                    Some(content::Body::Text(text)) => text.text,
                    Some(content::Body::Edit(edit)) => edit.text,
                    _ => String::new(),
                };
                if text.len() > most || req.plaintext.len() > most.saturating_add(ENVELOPE_MAX) {
                    return Err(too_large());
                }
                files::check_types(&types, &req.plaintext)?;
                c.execute(
                    "INSERT INTO history (conversation_id, seq, sent_at, sender_user_id, sender_device_id, content, text)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![conversation, seq, now, s.user, s.device, req.plaintext.as_ref(), text.to_lowercase()],
                )?;
                event::Body::Readable(req.plaintext)
            }
            _ => return Err(Error::bad_request("The message does not fit how this conversation is protected.")),
        };
        c.execute("UPDATE conversations SET last_seq = ?2 WHERE id = ?1", params![conversation, seq])?;
        c.execute(
            "INSERT INTO sent (device_id, client_id, seq, sent_at) VALUES (?1, ?2, ?3, ?4)",
            params![s.device, client_id, seq, now],
        )?;
        let mut devices = audience(c, conversation)?;
        devices.retain(|device| *device != s.device);
        let post = Post { devices, event: from(&s, conversation, seq, now, body) };
        Ok((protocol::MessageAccepted { seq: seq.cast_unsigned(), sent_at: now }, vec![post]))
    })
    .await?;
    Ok(server_frame::Body::MessageAccepted(accepted))
}

pub async fn remove_message(app: &Arc<App>, s: &Session, req: protocol::RemoveMessage) -> Reply {
    policy::require_role(s, Role::Moderator)?;
    policy::require_on(app, s.org, keys::MESSAGES_MODERATOR_REMOVAL).await?;
    let conversation = id16(&req.conversation_id)?;
    let (s, now) = (s.clone(), app.now());
    mailbox::commit(app, move |c| {
        let room = joined(c, conversation, s.user)?;
        let seq = i64::try_from(req.seq)
            .ok()
            .filter(|seq| (1..=room.last_seq).contains(seq))
            .ok_or_else(|| Error::not_found("There is no such message."))?;
        c.execute(
            "DELETE FROM history WHERE conversation_id = ?1 AND seq = ?2",
            params![conversation, seq],
        )?;
        let mut devices = audience(c, conversation)?;
        devices.retain(|device| *device != s.device);
        let post = Post {
            devices,
            event: from(&s, conversation, seq, now, event::Body::RemovedSeq(req.seq)),
        };
        Ok(((), vec![post]))
    })
    .await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

/// Not stored, and never answered.
pub async fn typing(app: &Arc<App>, s: &Session, req: protocol::Typing) -> Reply {
    let conversation = id16(&req.conversation_id)?;
    let (user, device) = (s.user, s.device);
    let mut devices = app
        .db
        .read(move |c| member_devices(c, conversation, user))
        .await?;
    devices.retain(|other| *other != device);
    let typing = protocol::Typing {
        conversation_id: req.conversation_id,
        user_id: user.to_vec().into(),
    };
    for other in devices {
        app.registry
            .push_device(&other, server_frame::Body::Typing(typing.clone()));
    }
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}
