//! Older messages of server-readable conversations, newest first.

use std::sync::Arc;

use oniontato_protocol::{self as protocol, Event, Protection, event, server_frame};
use rusqlite::params;

use crate::app::App;
use crate::conversations::{id16, joined};
use crate::session::Session;
use crate::{Error, Reply};

const MOST: u32 = 100;
/// Leaves room in a frame for everything around the messages.
const PAGE_BYTES: usize = 768 * 1024;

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
    let user = s.user;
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
                 ORDER BY seq DESC LIMIT ?4",
            )?;
            let rows = statement.query_map(
                params![conversation, before, text.to_lowercase(), limit + 1],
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
            let (mut events, mut size, mut more) = (Vec::new(), 0, false);
            for row in rows {
                let event = row?;
                size += match &event.body {
                    Some(event::Body::Readable(content)) => content.len(),
                    _ => 0,
                };
                if events.len() == limit as usize || (size > PAGE_BYTES && !events.is_empty()) {
                    more = true;
                    break;
                }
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
