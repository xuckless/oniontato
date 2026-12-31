//! Search over what this device holds: people by name, messages by their text and file names.

use std::sync::Arc;

use oniontato_protocol::content;

use super::{FeatureEvent, tell};
use crate::{
    AccountId, Id,
    action::OrgAction,
    ctx::{Ctx, Error},
    db::Table,
    messages::Stored,
    reducer,
    state::{AppState, Search},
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
        found.messages = ctx
            .db
            .scan(Table::Messages)?
            .into_iter()
            .rev()
            .filter_map(|row| {
                let (conversation, key) = row.key.split_at_checked(16)?;
                let stored: Stored = serde_json::from_slice(&row.value).ok()?;
                let Some(content::Body::Text(text)) = stored.content().body else {
                    return None;
                };
                let mut said =
                    std::iter::once(&text.text).chain(text.attachments.iter().map(|a| &a.name));
                let around = said.find_map(|said| {
                    let lower = said.to_lowercase();
                    let at = lower[..lower.find(&wanted)?].chars().count();
                    Some(
                        said.chars()
                            .skip(at.saturating_sub(BEFORE))
                            .take(BEFORE + AFTER)
                            .collect::<String>(),
                    )
                })?;
                Some((Id::from_slice(conversation)?, Id::from_slice(key)?, around))
            })
            .take(MOST)
            .collect();
    }
    tell(&ctx, FeatureEvent::Search(Event::Found(found)));
    Ok(())
}
