//! MLS commits, messages and typing. The server orders commits and never reads what is encrypted.

use std::sync::Arc;

use oniontato_policy::{Policy, Said, keys};
use oniontato_protocol::prost::Message as _;
use oniontato_protocol::{
    self as protocol, Content, ConversationKind, ErrorCode, Event, Protection, Role, content,
    event, server_frame,
};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::app::App;
use crate::conversations::{
    Room, audience, check_direct, found_again, id16, joined, listed, member_devices, member_for,
};
use crate::limits::per_minute;
use crate::mailbox::{self, Post};
use crate::session::Session;
use crate::{Error, Reply, files, history, keys as key_packages, policy};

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
            // The answer to this very commit may have been lost, however many came after it.
            let won: bool = c.query_row(
                "SELECT EXISTS (SELECT 1 FROM commits WHERE conversation_id = ?1 AND epoch = ?2 AND print = ?3)",
                params![conversation, req.epoch.cast_signed(), print],
                |row| row.get(0),
            )?;
            return won
                .then(|| (req.epoch + 1, Vec::new()))
                .ok_or_else(stale);
        }
        if req.commit.is_empty() && req.epoch != 0 {
            return Err(Error::bad_request("The commit is missing."));
        }
        // One made for an older list would leave out who joined since, or keep who left.
        let now_listed = listed(c, conversation)?;
        let current = now_listed
            .iter()
            .fold(Sha256::new(), |hash, device| hash.chain_update(device))
            .finalize();
        if req.devices_sha256[..] != current[..] {
            return Err(Error::conflict("The members have changed. Look again."));
        }
        let mut devices = audience(c, conversation)?;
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
            "UPDATE conversations SET epoch = ?2 WHERE id = ?1",
            params![conversation, next],
        )?;
        c.execute(
            "INSERT INTO commits (conversation_id, epoch, print, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![conversation, room.epoch, print, now],
        )?;
        key_packages::spend(c, conversation, room.epoch)?;
        for device in now_listed {
            c.execute(
                "INSERT INTO group_devices (conversation_id, device_id, listed_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (conversation_id, device_id) DO UPDATE SET listed_at = ?3",
                params![conversation, device, now],
            )?;
        }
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
        posts.extend(found_again(c, conversation, now)?);
        Ok((next.cast_unsigned(), posts))
    })
    .await?;
    Ok(server_frame::Body::CommitAccepted(
        protocol::CommitAccepted { epoch },
    ))
}

/// What the conversation asks of someone who posts: the right to, and, with slow mode, patience.
fn may_say(
    c: &Connection,
    policy: &Policy,
    s: &Session,
    room: &Room,
    now: i64,
) -> Result<(), Error> {
    if !room.may_post(s.user, s.role) {
        return Err(Error::forbidden("Only moderators may post here."));
    }
    if room.kind == ConversationKind::Direct {
        let other = c
            .query_row(
                "SELECT user_id FROM conversation_members WHERE conversation_id = ?1 AND user_id <> ?2",
                params![room.id, s.user],
                |row| row.get(0),
            )
            .optional()?;
        // After the other person left there is no one to protect.
        return other.map_or(Ok(()), |other| check_direct(c, policy, s.user, other));
    }
    if room.kind != ConversationKind::Channel || s.role >= Role::Moderator {
        return Ok(());
    }
    let last: i64 = c.query_row(
        "SELECT last_sent_at FROM conversation_members WHERE conversation_id = ?1 AND user_id = ?2",
        params![room.id, s.user],
        |row| row.get(0),
    )?;
    let left = last + policy.number(keys::MESSAGES_SLOW_MODE_MS) - now;
    if left > 0 {
        return Err(Error::Api {
            code: ErrorCode::Policy,
            message: format!(
                "This channel is in slow mode. Wait {} seconds.",
                left / 1000 + 1
            ),
            setting: keys::MESSAGES_SLOW_MODE_MS.to_owned(),
            retry_after_ms: left,
        });
    }
    c.execute(
        "UPDATE conversation_members SET last_sent_at = ?3 WHERE conversation_id = ?1 AND user_id = ?2",
        params![room.id, s.user, now],
    )?;
    Ok(())
}

pub async fn send_message(app: &Arc<App>, s: &Session, req: protocol::SendMessage) -> Reply {
    let conversation = id16(&req.conversation_id)?;
    let client_id = id16(&req.client_id)?;
    let policy = policy::of(app, s.org).await?;
    let per = u32::try_from(policy.number(keys::MESSAGES_PER_MINUTE)).unwrap_or(u32::MAX);
    app.rate("messages", &s.user, per_minute(per))?;
    let most = usize::try_from(policy.number(keys::MESSAGES_MAX_BYTES)).unwrap_or(usize::MAX);
    let (s, now) = (s.clone(), app.now());
    let accepted = mailbox::commit(app, move |c| {
        let sent = c
            .query_row(
                "SELECT seq, sent_at FROM sent WHERE device_id = ?1 AND client_id = ?2",
                params![s.device, client_id],
                |row| {
                    Ok(protocol::MessageAccepted {
                        seq: row.get::<_, i64>(0)?.cast_unsigned(),
                        sent_at: row.get(1)?,
                    })
                },
            )
            .optional()?;
        if let Some(sent) = sent {
            return Ok((sent, Vec::new()));
        }
        let room = joined(c, conversation, s.user)?;
        let seq = room.last_seq + 1;
        let too_large = || Error::policy(keys::MESSAGES_MAX_BYTES, "This message is too large.");
        // Only what the server can read tells whether something is said, or only read or reacted to.
        let (body, says) = match (
            room.protection,
            req.ciphertext.is_empty(),
            req.plaintext.is_empty(),
        ) {
            (Protection::E2ee, false, true) => {
                if room.epoch == 0 || req.epoch != room.epoch.cast_unsigned() {
                    return Err(stale());
                }
                if req.ciphertext.len() > most.saturating_add(ENVELOPE_MAX) {
                    return Err(too_large());
                }
                (event::Body::MlsMessage(req.ciphertext), true)
            }
            (Protection::ServerReadable, true, false) => {
                if req.plaintext.len() > most.saturating_add(ENVELOPE_MAX) {
                    return Err(too_large());
                }
                files::check_types(&policy, &req.plaintext)?;
                let content = Content::decode(req.plaintext.clone())?;
                let says = !matches!(
                    content.body,
                    Some(content::Body::Reaction(_) | content::Body::Receipt(_))
                );
                let age_ms = history::apply(c, &policy, &s, conversation, seq, now, &content)?;
                let said = Said {
                    content: &content,
                    role: s.role,
                    member_for_ms: member_for(c, s.user, now)?,
                    age_ms,
                    readable: true,
                };
                if let Some(refusal) = policy.refuses(said) {
                    return Err(Error::policy(refusal.key, refusal.message));
                }
                (event::Body::Readable(req.plaintext), says)
            }
            _ => {
                return Err(Error::bad_request(
                    "The message does not fit how this conversation is protected.",
                ));
            }
        };
        if says {
            may_say(c, &policy, &s, &room, now)?;
        }
        c.execute(
            "UPDATE conversations SET last_seq = ?2 WHERE id = ?1",
            params![conversation, seq],
        )?;
        c.execute(
            "INSERT INTO sent (device_id, client_id, seq, sent_at) VALUES (?1, ?2, ?3, ?4)",
            params![s.device, client_id, seq, now],
        )?;
        let mut devices = audience(c, conversation)?;
        devices.retain(|device| *device != s.device);
        let post = Post {
            devices,
            event: from(&s, conversation, seq, now, body),
        };
        Ok((
            protocol::MessageAccepted {
                seq: seq.cast_unsigned(),
                sent_at: now,
            },
            vec![post],
        ))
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
        let seq = room.message(req.seq)?;
        history::wipe(c, conversation, seq)?;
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
    if !policy::of(app, s.org)
        .await?
        .flag(keys::MESSAGES_TYPING_INDICATORS)
    {
        return Ok(server_frame::Body::Ack(protocol::Ack {}));
    }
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
