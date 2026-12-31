//! What the person should hear about: the core's notices as toasts, and new messages and calls as system
//! notifications and the app's badge.

use std::sync::Arc;

use oniontato_client_core::{
    AccountId, Action, Id,
    state::{Account, AppState, CallPhase, Conversation, LocalSettings, OrgPage, Privacy},
};
use oniontato_policy::keys;
use parallax::{
    gpui::{App, TaskExt as _, Window},
    widgets::{Status, Toast, Toasts},
};
use parallax_notifications::Notification;

use crate::{conversation, store};

/// What has been told already.
#[derive(Default)]
pub struct Announcer {
    seen: Arc<AppState>,
    /// Notice ids only grow: everything up to here has been shown.
    toasted: u64,
}

/// The id of a conversation's notification, which a tap hands back.
fn tag(account: AccountId, conversation: Id) -> String {
    format!("{:?}/{:?}", account.0, conversation.0)
}

/// Where a tapped notification leads.
pub fn destination(state: &AppState, tapped: &str) -> Option<(AccountId, OrgPage)> {
    state.accounts.iter().find_map(|account| {
        let found = account
            .conversations
            .iter()
            .find(|c| tag(account.id, c.id) == tapped)?;
        Some((account.id, OrgPage::Conversation(found.id)))
    })
}

fn unread(state: &AppState) -> u32 {
    let conversations = state.accounts.iter().flat_map(|a| &a.conversations);
    conversations
        .map(|c| if c.muted { c.mentions } else { c.unread })
        .sum()
}

/// How much a notification says, least first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tells {
    /// That something happened.
    Nothing,
    /// Who wrote, and where.
    Who,
    /// The message itself too.
    Text,
}

/// The least of what the org allows and what the person wants.
fn tells(account: &Account, settings: &LocalSettings) -> Tells {
    let org = match account
        .policy
        .text(keys::SECURITY_NOTIFICATION_TEXT)
        .as_str()
    {
        "full" => Tells::Text,
        "hidden" => Tells::Nothing,
        _ => Tells::Who,
    };
    let private = settings.privacy == Privacy::Private
        || account.policy.text(keys::SECURITY_MIN_PRIVACY) == "private";
    match settings.notifications_show_text && !private {
        true => org,
        false => org.min(Tells::Who),
    }
}

/// Conversations with something new that the person isn't looking at. An org that just appeared is old news.
fn arrivals<'a>(
    before: &'a AppState,
    now: &'a AppState,
    watched: impl Fn(AccountId, Id) -> bool + Copy + 'a,
) -> impl Iterator<Item = (&'a Account, &'a Conversation)> {
    now.accounts.iter().flat_map(move |account| {
        let old = before.accounts.iter().find(|a| a.id == account.id);
        account.conversations.iter().filter_map(move |c| {
            let had = old?
                .conversations
                .iter()
                .find(|o| o.id == c.id)
                .map_or((0, 0), |o| (o.unread, o.mentions));
            let news = c.mentions > had.1 || (c.unread > had.0 && !c.muted);
            (news && !watched(account.id, c.id)).then_some((&**account, c))
        })
    })
}

/// A notification about `conversation`, saying no more than `tells` allows. `text` is the message, `event` what
/// happened when its words aren't said.
fn notification(
    account: &Account,
    conversation: &Conversation,
    tells: Tells,
    event: &str,
    text: Option<&str>,
) -> Notification {
    let title = match tells {
        Tells::Nothing => "Oniontato".to_owned(),
        _ => format!("{} · {}", conversation.title, account.org_name),
    };
    let body = text.filter(|_| tells == Tells::Text).unwrap_or(event);
    Notification::new(tag(account.id, conversation.id), title).body(body.to_owned())
}

impl Announcer {
    pub fn on_change(&mut self, window: &mut Window, cx: &mut App) {
        let now = store::state(cx);
        for notice in now.notices.iter().filter(|n| n.id > self.toasted) {
            let id = notice.id;
            let status = if notice.problem {
                Status::Danger
            } else {
                Status::Neutral
            };
            let toast = Toast::new(notice.text.clone())
                .status(status)
                .on_close(move |_, _, cx| store::send(Action::DismissNotice(id), cx));
            if let Err(error) = Toasts::show(window, cx, toast) {
                log::warn!("cannot show a notice: {error}");
            }
        }
        self.toasted = now
            .notices
            .iter()
            .map(|n| n.id)
            .fold(self.toasted, u64::max);

        let app = &*cx;
        let watched = |account, conversation| conversation::watched(account, conversation, app);
        let news: Vec<_> = arrivals(&self.seen, &now, watched)
            .map(|(account, conversation)| {
                let text = conversation.last_message.as_ref().map(|m| m.text.as_str());
                let tells = tells(account, &now.settings);
                notification(account, conversation, tells, "New message", text)
            })
            .collect();
        for shown in news {
            parallax_notifications::show(shown, cx).detach_and_log_err(cx);
        }
        let ringing = now
            .call
            .as_ref()
            .filter(|call| call.phase == CallPhase::RingingIn);
        if let Some(call) = ringing
            && self.seen.call.as_ref().is_none_or(|old| old.id != call.id)
            && !window.is_window_active()
            && let Some(account) = now.accounts.iter().find(|a| a.id == call.account)
            && let Some(conversation) = account
                .conversations
                .iter()
                .find(|c| c.id == call.conversation)
        {
            let tells = tells(account, &now.settings);
            let shown = notification(account, conversation, tells, "Incoming call", None);
            parallax_notifications::show(shown, cx).detach_and_log_err(cx);
        }
        let badge = unread(&now);
        if badge != unread(&self.seen) {
            parallax_notifications::set_badge(badge, cx).detach_and_log_err(cx);
        }
        // Asked for when there is first something to notify about, not on a bare first start.
        if self.seen.accounts.is_empty() && !now.accounts.is_empty() {
            parallax_notifications::ask_permission(window, cx).detach_and_log_err(cx);
        }
        self.seen = now;
    }
}
