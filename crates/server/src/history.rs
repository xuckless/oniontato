//! What the server keeps of server-readable conversations: each message as last edited, with its reactions.

use std::sync::Arc;

use oniontato_policy::Policy;
use oniontato_protocol::prost::Message as _;
use oniontato_protocol::{
    self as protocol, Content, Event, Protection, content, event, server_frame,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::app::App;
use crate::conversations::{id16, joined};
use crate::session::Session;
use crate::{Error, Reply};

const MOST: u32 = 100;
/// Leaves room in a frame for everything around the messages.
const PAGE_BYTES: usize = 768 * 1024;

/// A message's words and its files' names, for search.
fn searchable(content: &Content) -> String {
    match &content.body {
        Some(content::Body::Text(text)) => std::iter::once(text.text.as_str())
            .chain(text.attachments.iter().map(|a| a.name.as_str()))
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase(),
        _ => String::new(),
    }
}

/// Removes a message everywhere the server holds it: history, pins, and what waits for devices that are away.
pub(crate) fn wipe(c: &Connection, conversation: [u8; 16], seq: i64) -> Result<(), Error> {
    for table in ["history", "pins", "mailbox"] {
        c.execute(
            &format!("DELETE FROM {table} WHERE conversation_id = ?1 AND seq = ?2"),
            params![conversation, seq],
        )?;
    }
    Ok(())
}

/// Puts an edited message in place of the original, here and where it waits for devices that are away.
fn replace(
    c: &Connection,
    conversation: [u8; 16],
    seq: i64,
    content: &Content,
) -> Result<(), Error> {
    let bytes = content.encode_to_vec();
    c.execute(
        "UPDATE history SET content = ?3, text = ?4 WHERE conversation_id = ?1 AND seq = ?2",
        params![conversation, seq, bytes, searchable(content)],
    )?;
    let waiting: Vec<(i64, Vec<u8>)> = c
        .prepare("SELECT id, event FROM mailbox WHERE conversation_id = ?1 AND seq = ?2")?
        .query_map(params![conversation, seq], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<Result<_, _>>()?;
    for (id, event) in waiting {
        let mut event = Event::decode(event.as_slice()).map_err(Error::internal)?;
        event.body = Some(event::Body::Readable(bytes.clone().into()));
        c.execute(
            "UPDATE mailbox SET event = ?2 WHERE id = ?1",
            params![id, event.encode_to_vec()],
        )?;
    }
    Ok(())
}

/// A stored message: who wrote it, when, and what it says.
fn named(
    c: &Connection,
    conversation: [u8; 16],
    seq: u64,
) -> Result<([u8; 16], i64, Vec<u8>), Error> {
    c.query_row(
        "SELECT sender_user_id, sent_at, content FROM history WHERE conversation_id = ?1 AND seq = ?2",
        params![conversation, seq.cast_signed()],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()?
    .ok_or_else(|| Error::not_found("The server doesn't have that message any more."))
}

/// What a message in a server-readable conversation does to the history. Returns, for an edit or a deletion, how old
/// the message it names is. The caller's transaction undoes it if the message is refused after all.
pub(crate) fn apply(
    c: &Connection,
    policy: &Policy,
    s: &Session,
    conversation: [u8; 16],
    seq: i64,
    now: i64,
    content: &Content,
) -> Result<i64, Error> {
    let own = |seq| {
        let (author, sent_at, content) = named(c, conversation, seq)?;
        if author != s.user {
            return Err(Error::forbidden("You can only change your own messages."));
        }
        Ok((now - sent_at, content))
    };
    match &content.body {
        Some(content::Body::Text(_) | content::Body::Call(_)) => {
            let timer = policy.timer(content.disappear_after_ms);
            c.execute(
                "INSERT INTO history (conversation_id, seq, sent_at, sender_user_id, sender_device_id, content, text,
                 expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    conversation,
                    seq,
                    now,
                    s.user,
                    s.device,
                    content.encode_to_vec(),
                    searchable(content),
                    (timer > 0).then_some(now + timer)
                ],
            )?;
            Ok(0)
        }
        Some(content::Body::Edit(edit)) => {
            let (age, old) = own(edit.seq)?;
            let mut content = Content::decode(old.as_slice()).map_err(Error::internal)?;
            let Some(content::Body::Text(text)) = &mut content.body else {
                return Err(Error::bad_request("Only text can be edited."));
            };
            (text.text, text.edited) = (edit.text.clone(), true);
            replace(c, conversation, edit.seq.cast_signed(), &content)?;
            Ok(age)
        }
        Some(content::Body::Delete(delete)) => {
            let (age, _) = own(delete.seq)?;
            wipe(c, conversation, delete.seq.cast_signed())?;
            Ok(age)
        }
        Some(content::Body::Reaction(reaction)) => {
            named(c, conversation, reaction.seq)?;
            let seq = reaction.seq.cast_signed();
            c.execute(
                "DELETE FROM history_reactions WHERE conversation_id = ?1 AND seq = ?2 AND user_id = ?3 AND emoji = ?4",
                params![conversation, seq, s.user, reaction.emoji],
            )?;
            if !reaction.remove {
                c.execute(
                    "INSERT INTO history_reactions (conversation_id, seq, user_id, emoji, sent_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![conversation, seq, s.user, reaction.emoji, now],
                )?;
            }
            Ok(0)
        }
        Some(content::Body::Receipt(_)) => Ok(0),
        None => Err(Error::bad_request("The message is empty.")),
    }
}

/// The reactions to one message, as the events that made them.
fn reactions(c: &Connection, conversation: [u8; 16], seq: u64) -> Result<Vec<Event>, Error> {
    let mut statement = c.prepare_cached(
        "SELECT user_id, emoji, sent_at FROM history_reactions WHERE conversation_id = ?1 AND seq = ?2
         ORDER BY sent_at",
    )?;
    let rows = statement.query_map(params![conversation, seq.cast_signed()], |row| {
        let reaction = protocol::Reaction {
            seq,
            emoji: row.get(1)?,
            remove: false,
        };
        let content = Content {
            body: Some(content::Body::Reaction(reaction)),
            ..Default::default()
        };
        Ok(Event {
            conversation_id: conversation.to_vec().into(),
            sent_at: row.get(2)?,
            sender_user_id: row.get::<_, Vec<u8>>(0)?.into(),
            body: Some(event::Body::Readable(content.encode_to_vec().into())),
            ..Default::default()
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Messages older than `before` (0: from the newest) that contain `text` (empty: all).
async fn page(
    app: &App,
    s: &Session,
    conversation: &[u8],
    before: u64,
    text: String,
    limit: u32,
) -> Reply {
    let conversation = id16(conversation)?;
    let before = i64::try_from(before)
        .ok()
        .filter(|before| *before > 0)
        .unwrap_or(i64::MAX);
    let limit = if limit == 0 {
        MOST / 2
    } else {
        limit.min(MOST)
    };
    let (user, now) = (s.user, app.now());
    let history = app
        .db
        .read(move |c| {
            if joined(c, conversation, user)?.protection != Protection::ServerReadable {
                return Err(Error::bad_request(
                    "The server holds no history of an encrypted conversation.",
                ));
            }
            let mut statement = c.prepare(
                "SELECT seq, sent_at, sender_user_id, sender_device_id, content FROM history
                 WHERE conversation_id = ?1 AND seq < ?2 AND (?3 = '' OR instr(text, ?3) > 0)
                 AND (expires_at IS NULL OR expires_at > ?5)
                 ORDER BY seq DESC LIMIT ?4",
            )?;
            let rows = statement.query_map(
                params![conversation, before, text.to_lowercase(), limit + 1, now],
                |row| {
                    Ok(Event {
                        event_id: 0,
                        conversation_id: conversation.to_vec().into(),
                        seq: row.get::<_, i64>(0)?.cast_unsigned(),
                        sent_at: row.get(1)?,
                        sender_user_id: row.get::<_, Vec<u8>>(2)?.into(),
                        sender_device_id: row.get::<_, Vec<u8>>(3)?.into(),
                        body: Some(event::Body::Readable(row.get::<_, Vec<u8>>(4)?.into())),
                    })
                },
            )?;
            let (mut events, mut messages, mut size, mut more) = (Vec::new(), 0, 0, false);
            for row in rows {
                let event = row?;
                size += match &event.body {
                    Some(event::Body::Readable(content)) => content.len(),
                    _ => 0,
                };
                if messages == limit || (size > PAGE_BYTES && messages > 0) {
                    more = true;
                    break;
                }
                messages += 1;
                events.extend(reactions(c, conversation, event.seq)?);
                events.push(event);
            }
            Ok(protocol::History { events, more })
        })
        .await?;
    Ok(server_frame::Body::History(history))
}

pub async fn get_history(app: &Arc<App>, s: &Session, req: protocol::GetHistory) -> Reply {
    page(
        app,
        s,
        &req.conversation_id,
        req.before_seq,
        String::new(),
        req.limit,
    )
    .await
}

pub async fn search_history(app: &Arc<App>, s: &Session, req: protocol::SearchHistory) -> Reply {
    app.rate("search", &s.user, app.limits.rates.search)?;
    if req.text.is_empty() {
        return Err(Error::bad_request("There is nothing to search for."));
    }
    page(app, s, &req.conversation_id, 0, req.text, req.limit).await
}
