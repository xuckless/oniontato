//! People by name, and messages by their text and file names: first those this device holds, then those the server has
//! of server-readable channels.

use std::{collections::HashSet, sync::Arc};

use oniontato_protocol::{self as protocol, client_frame, content, event, prost::Message as _};

use super::{FeatureEvent, tell};
use crate::{
    AccountId, Id,
    action::OrgAction,
    conversations,
    ctx::{Ctx, Error, reply},
    db::Table,
    messages::Stored,
    reducer,
    state::{AppState, Conversation, Found, Membership, Search},
};

const MOST: usize = 100;
/// Characters shown before a match, and after its start.
const BEFORE: usize = 30;
const AFTER: usize = 60;

/// Idle -> Running -> Idle; results of an older query are dropped.
pub(crate) enum Event {
    Started(String),
    Found(Search),
}

pub(super) fn reduce(state: &mut AppState, account: AccountId, event: Event) {
    let Some(account) = reducer::account_mut(state, account) else {
        return;
    };
    match event {
        Event::Started(query) => (account.search.query, account.search.running) = (query, true),
        Event::Found(found) if found.query == account.search.query => account.search = found,
        Event::Found(_) => {}
    }
}

pub(super) async fn handle(ctx: Arc<Ctx>, action: OrgAction) -> Result<(), Error> {
    let OrgAction::Search(query) = action else {
        return Ok(());
    };
    tell(&ctx, FeatureEvent::Search(Event::Started(query.clone())));
    let wanted = query.trim().to_lowercase();
    let mut found = Search {
        query,
        ..Search::default()
    };
    if !wanted.is_empty() {
        if let Some(account) = ctx.me() {
            let named = account.members.values().filter(|m| {
                [&m.username, &m.display_name]
                    .iter()
                    .any(|name| name.to_lowercase().contains(&wanted))
            });
            found.members = named.map(|m| m.id).collect();
        }
        let mut held = HashSet::new();
        for row in ctx.db.scan(Table::Messages)?.into_iter().rev() {
            let Some((conversation, key)) = row.key.split_at_checked(16) else {
                continue;
            };
            let (Some(conversation), Some(key)) =
                (Id::from_slice(conversation), Id::from_slice(key))
            else {
                continue;
            };
            let Ok(stored) = serde_json::from_slice::<Stored>(&row.value) else {
                continue;
            };
            if conversations::blocked(&ctx.db, stored.sender())? {
                continue;
            }
            if let Some(text) = around(&stored.content(), &wanted) {
                held.insert((conversation, stored.seq()));
                found.messages.push((conversation, key, text));
                if found.messages.len() == MOST {
                    break;
                }
            }
        }
        // What is here shows at once.
        found.running = true;
        tell(&ctx, FeatureEvent::Search(Event::Found(found.clone())));
        found.on_server = on_server(&ctx, &wanted, &held).await?;
        found.running = false;
    }
    tell(&ctx, FeatureEvent::Search(Event::Found(found)));
    Ok(())
}

/// The text around the first match.
fn around(content: &protocol::Content, wanted: &str) -> Option<String> {
    let Some(content::Body::Text(text)) = &content.body else {
        return None;
    };
    let mut said = std::iter::once(&text.text).chain(text.attachments.iter().map(|a| &a.name));
    said.find_map(|said| {
        let lower = said.to_lowercase();
        let at = lower[..lower.find(wanted)?].chars().count();
        Some(
            said.chars()
                .skip(at.saturating_sub(BEFORE))
                .take(BEFORE + AFTER)
                .collect(),
        )
    })
}

/// Matches in server-readable channels that this device doesn't hold.
async fn on_server(
    ctx: &Ctx,
    wanted: &str,
    held: &HashSet<(Id, u64)>,
) -> Result<Vec<Found>, Error> {
    let mut found = Vec::new();
    let Some(account) = ctx.me().filter(|_| ctx.conn.online()) else {
        return Ok(found);
    };
    let readable = |c: &&Conversation| c.server_readable && c.membership == Membership::Joined;
    for conversation in account.conversations.iter().filter(readable).map(|c| c.id) {
        let search = protocol::SearchHistory {
            conversation_id: conversation.0.to_vec().into(),
            text: wanted.to_owned(),
            limit: MOST as u32,
        };
        let body = client_frame::Body::SearchHistory(search);
        for event in reply!(ctx.conn.request(body).await?, History)?.events {
            let (Some(sender), Some(event::Body::Readable(bytes))) =
                (Id::from_slice(&event.sender_user_id), event.body)
            else {
                continue;
            };
            let content = protocol::Content::decode(bytes).map_err(|_| Error::Protocol)?;
            if let Some(text) = around(&content, wanted)
                && !held.contains(&(conversation, event.seq))
                && !conversations::blocked(&ctx.db, sender)?
            {
                found.push(Found {
                    conversation,
                    seq: event.seq,
                    sender,
                    sent_at: event.sent_at,
                    text,
                });
            }
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.sent_at));
    Ok(found)
}
