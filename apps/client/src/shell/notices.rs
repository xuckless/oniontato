//! What the person should hear about: the core's notices as toasts, and new messages and calls as system
//! notifications and the app's badge.

use std::{path::Path, sync::Arc};

use oniontato_client_core::{
    AccountId, Action, Id,
    state::{Account, AppState, CallPhase, Conversation, NotificationText, OrgPage},
};
use parallax::{
    gpui::{App, Global, Task, TaskExt as _, Window},
    widgets::{Status, Toast, Toasts},
};
use parallax_notifications::Notification;
use parallax_permissions::PermissionAnswer;

use crate::{conversation, store};

/// The toasts one window has shown.
#[derive(Default)]
pub struct Announcer {
    /// Notice ids only grow: everything up to here has been shown.
    toasted: u64,
}

/// What has been told in system notifications and the badge already, by whichever window or none.
#[derive(Default)]
struct Told(Arc<AppState>);

impl Global for Told {}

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

/// A notification about `conversation`, saying no more than `tells` allows ([`AppState::notification_text`]). `text` is the message, `event` what
/// happened when its words aren't said.
fn notification(
    account: &Account,
    conversation: &Conversation,
    tells: NotificationText,
    event: &str,
    text: Option<&str>,
) -> Notification {
    let title = match tells {
        NotificationText::Hidden => "Oniontato".to_owned(),
        _ => format!("{} · {}", conversation.title, account.org_name),
    };
    let body = text
        .filter(|_| tells == NotificationText::Full)
        .unwrap_or(event);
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
    }
}

/// Whether the notification plugin's own calls may be made. A Mac ends a program that asks from outside an app
/// bundle, and a test program also lacks the Swift code behind those calls: both would crash.
pub fn plugin_reachable() -> bool {
    !cfg!(target_os = "macos") || std::env::current_exe().is_ok_and(|exe| in_bundle(&exe))
}

fn in_bundle(program: &Path) -> bool {
    program
        .parent()
        .is_some_and(|folder| folder.ends_with("Contents/MacOS"))
}

/// What the system has last said about this app's notifications. Only a Mac can say no.
pub struct Permitted(pub PermissionAnswer);

impl Global for Permitted {}

/// Notes the answer to a question about notifications, once it comes.
pub fn learn(asked: Task<Result<PermissionAnswer, parallax_notifications::Error>>, cx: &mut App) {
    cx.spawn(async move |cx| match asked.await {
        Ok(answer) => cx.update(|cx| cx.set_global(Permitted(answer))),
        Err(error) => log::warn!("cannot tell whether notifications are allowed: {error}"),
    })
    .detach();
}

/// Tells of what is new since the last time: new messages and ringing calls, and the count on the app's badge.
/// `window` is the app's own, if it has one open.
pub fn announce(mut window: Option<&mut Window>, cx: &mut App) {
    let now = store::state(cx);
    let seen = cx.default_global::<Told>().0.clone();
    let app = &*cx;
    let watched = |account, conversation| conversation::watched(account, conversation, app);
    let news: Vec<_> = arrivals(&seen, &now, watched)
        .map(|(account, conversation)| {
            let text = conversation.last_message.as_ref().map(|m| m.text.as_str());
            let tells = now.notification_text(account);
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
        && seen.call.as_ref().is_none_or(|old| old.id != call.id)
        && !window.as_ref().is_some_and(|w| w.is_window_active())
        && let Some(account) = now.accounts.iter().find(|a| a.id == call.account)
        && let Some(conversation) = account
            .conversations
            .iter()
            .find(|c| c.id == call.conversation)
    {
        let tells = now.notification_text(account);
        let shown = notification(account, conversation, tells, "Incoming call", None);
        parallax_notifications::show(shown, cx).detach_and_log_err(cx);
    }
    let badge = unread(&now);
    // Only a Mac's icon takes a number.
    if cfg!(target_os = "macos") && plugin_reachable() && badge != unread(&seen) {
        parallax_notifications::set_badge(badge, cx).detach_and_log_err(cx);
    }
    // Asked for when there is first something to notify about, not on a bare first start.
    if let Some(window) = window.as_mut()
        && plugin_reachable()
        && seen.accounts.is_empty()
        && !now.accounts.is_empty()
    {
        let asked = parallax_notifications::ask_permission(window, cx);
        learn(asked, cx);
    }
    cx.set_global(Told(now));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_program_inside_an_app_bundle_counts_as_one() {
        for (program, bundled) in [
            ("/Applications/Oniontato.app/Contents/MacOS/oniontato", true),
            ("/Users/someone/.local/bin/oniontato", false),
            (
                "/work/target/debug/build/oniontato/1/out/oniontato-1",
                false,
            ),
            ("oniontato", false),
        ] {
            assert_eq!(in_bundle(Path::new(program)), bundled, "{program}");
        }
    }
}
