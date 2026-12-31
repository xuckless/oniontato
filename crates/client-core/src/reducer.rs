//! The only place `AppState` changes. Pure: no clock, no disk, no network.

use std::sync::Arc;

use crate::{
    AccountId, Action, Id,
    action::OrgAction,
    event::{Change, Event},
    features,
    state::{
        Account, AppState, AsideKind, Conversation, ConversationKind, Join, KitEvent, KitStep,
        Link, Lock, Member, Message, Notice, Older, OrgPage, Route, Timeline, Trust,
    },
};

/// Older notices fall off.
const NOTICES: usize = 5;

/// Why an action may not be taken now. The engine refuses it: no change, no effect.
pub(crate) fn refusal(state: &AppState, action: &Action) -> Option<&'static str> {
    let account = |id: &AccountId| state.accounts.iter().find(|a| a.id == *id);
    match (state.lock, action) {
        (Lock::Locked, Action::Unlock { .. } | Action::DismissNotice(_)) => None,
        (Lock::Locked, _) => Some("Unlock the app first."),
        (Lock::Off | Lock::Open, Action::Unlock { .. }) => Some("The app isn't locked."),
        (Lock::Off, Action::Lock) => Some("Set a PIN first: without one there is nothing to lock."),
        // Looking is how the person learns why; leaving is always theirs.
        (
            _,
            Action::Org(
                _,
                OrgAction::Open(_)
                | OrgAction::SignOut
                | OrgAction::DeleteAccount
                | OrgAction::WithdrawRequest
                | OrgAction::Reconnect
                | OrgAction::LookForServer,
            ),
        ) => None,
        (_, Action::Org(id, _)) if account(id).is_some_and(|a| state.needs_pin(a)) => {
            Some("This org asks for a PIN on this app. Set one first.")
        }
        (_, Action::Org(id, OrgAction::Download { .. } | OrgAction::ExportAccount(_)))
            if account(id).is_some_and(|a| a.session_only) =>
        {
            Some("Nothing of this org is written to disk, so nothing of it can be saved.")
        }
        _ => None,
    }
}

/// What an action changes by itself, before any effect.
pub(crate) fn act(state: &mut AppState, action: &Action) {
    if refusal(state, action).is_some() {
        return;
    }
    match action {
        // The PIN is checked by the effect, which says what the lock is then.
        Action::SetPin { .. } | Action::Unlock { .. } => {}
        Action::Lock => {
            *state = AppState {
                lock: Lock::Locked,
                kit: std::mem::take(&mut state.kit),
                settings: std::mem::take(&mut state.settings),
                ..AppState::default()
            };
        }
        Action::Go(route) => state.route = route.clone(),
        Action::DismissNotice(id) => state.notices.retain(|n| n.id != *id),
        Action::ChangeSettings(settings) => state.settings = settings.clone(),
        // Join lifecycle: (any, open or join) -> Working -> Preview | Idle (joined) | Failed; (any, cancel) -> Idle.
        Action::OpenInvite { .. } | Action::Join { .. } => state.join = Join::Working,
        Action::CancelJoin => state.join = Join::Idle,
        // Link lifecycle: (any, start or read) or (Confirm, approve) -> Working -> what linking says; (any, cancel) -> Idle.
        Action::StartLink { .. } | Action::ReadLinkCode { .. } => state.link = Link::Working,
        Action::ApproveLink => {
            if matches!(state.link, Link::Confirm { .. }) {
                state.link = Link::Working;
            }
        }
        Action::CancelLink => state.link = Link::Idle,
        Action::PostponeKit => state.kit = state.kit.after(KitEvent::Later),
        Action::RefuseKit => state.kit = state.kit.after(KitEvent::Never),
        Action::CloseKit => state.kit_step = KitStep::Idle,
        // Their effects say what comes of them.
        Action::MakeKit
        | Action::SaveKit { .. }
        | Action::OpenKit { .. }
        | Action::Restore { .. } => {}
        Action::Org(account, action) => {
            if matches!(action, OrgAction::Send { .. }) {
                state.kit = state.kit.after(KitEvent::Wrote);
            }
            if let OrgAction::Open(page) = action {
                state.route = Route::Org {
                    account: *account,
                    page: page.clone(),
                };
            }
            let Some(account) = account_mut(state, *account) else {
                return;
            };
            match action {
                OrgAction::SetDraft { conversation, text } => {
                    if let Some(c) = account
                        .conversations
                        .iter_mut()
                        .find(|c| c.id == *conversation)
                    {
                        c.draft.clone_from(text);
                    }
                }
                OrgAction::Send { conversation, .. } => {
                    if let Some(c) = account
                        .conversations
                        .iter_mut()
                        .find(|c| c.id == *conversation)
                    {
                        c.draft.clear();
                    }
                }
                OrgAction::LoadOlder(conversation) => {
                    if let Some(timeline) = account.timelines.get_mut(conversation)
                        && timeline.older == Older::Available
                    {
                        Arc::make_mut(timeline).older = Older::Loading;
                    }
                }
                OrgAction::CloseAside => account.aside = None,
                OrgAction::ForgetInviteLink => account.new_invite_link = None,
                _ => {}
            }
        }
    }
}

pub(crate) fn account_mut(state: &mut AppState, id: AccountId) -> Option<&mut Account> {
    state
        .accounts
        .iter_mut()
        .find(|a| a.id == id)
        .map(Arc::make_mut)
}

/// Direct conversations are named after the other person; the newest conversation comes first.
fn arrange(account: &mut Account) {
    for c in account
        .conversations
        .iter_mut()
        .filter(|c| c.kind == ConversationKind::Direct)
    {
        let other = c
            .members
            .iter()
            .find(|m| **m != account.me)
            .and_then(|m| account.members.get(m));
        if let Some(other) = other {
            c.title = match other.display_name.is_empty() {
                true => other.username.clone(),
                false => other.display_name.clone(),
            };
        }
    }
    account
        .conversations
        .sort_by_key(|c| std::cmp::Reverse(c.last_message.as_ref().map(|m| m.sent_at)));
}

/// Keeps what only the interface's side knows.
fn upsert_member(account: &mut Account, mut member: Member) {
    if let Some(old) = account.members.get(&member.id) {
        member.avatar.clone_from(&old.avatar);
        // The number on show belongs to the key it was made from.
        if (member.trust == Trust::KeyChanged) == (old.trust == Trust::KeyChanged) {
            member.safety_number.clone_from(&old.safety_number);
        }
    }
    account.members.insert(member.id, member);
}

fn upsert_conversation(account: &mut Account, mut conversation: Conversation) {
    match account
        .conversations
        .iter_mut()
        .find(|c| c.id == conversation.id)
    {
        Some(old) => {
            conversation.typing = std::mem::take(&mut old.typing);
            conversation.draft = std::mem::take(&mut old.draft);
            conversation.active_call = old.active_call;
            *old = conversation;
        }
        None => account.conversations.push(conversation),
    }
}

/// Adds or replaces by key, keeping oldest first.
fn insert(messages: &mut Vec<Message>, message: Message) {
    messages.retain(|m| m.key != message.key);
    let at = messages.partition_point(|m| m.order() <= message.order());
    messages.insert(at, message);
}

fn timeline(account: &mut Account, conversation: Id) -> Option<&mut Timeline> {
    account.timelines.get_mut(&conversation).map(Arc::make_mut)
}

pub(crate) fn apply(state: &mut AppState, event: Event) {
    match event {
        Event::Settings(settings) => state.settings = settings,
        Event::Lock(lock) => state.lock = lock,
        Event::Notice { text, problem } => {
            state.notices_made += 1;
            let id = state.notices_made;
            state.notices.push(Notice { id, text, problem });
            let extra = state.notices.len().saturating_sub(NOTICES);
            state.notices.drain(..extra);
        }
        // A cancelled attempt has nothing to say.
        Event::Kit(status) => state.kit = status,
        Event::KitStep(step) => state.kit_step = step,
        Event::Join(next) => {
            if state.join == Join::Working {
                state.join = next;
            }
        }
        Event::Link(next) => {
            if state.link != Link::Idle {
                state.link = next;
            }
        }
        Event::Account(mut account) => {
            arrange(&mut account);
            let id = account.id;
            state.accounts.push(Arc::new(*account));
            let joined = state.join == Join::Working;
            if joined {
                state.join = Join::Idle;
            }
            if joined || state.route == Route::Welcome {
                state.route = Route::Org {
                    account: id,
                    page: OrgPage::Home,
                };
            }
        }
        Event::Change(id, Change::Removed) => {
            state.accounts.retain(|a| a.id != id);
            if state.call.as_ref().is_some_and(|c| c.account == id) {
                state.call = None;
            }
            if matches!(state.route, Route::Org { account, .. } if account == id) {
                let first = state.accounts.first();
                state.route = first.map_or(Route::Welcome, |a| Route::Org {
                    account: a.id,
                    page: OrgPage::Home,
                });
            }
        }
        Event::Change(id, Change::Open(conversation))
            if state.accounts.iter().any(|a| a.id == id) =>
        {
            state.route = Route::Org {
                account: id,
                page: OrgPage::Conversation(conversation),
            };
        }
        Event::Change(id, change) => {
            if let Some(account) = account_mut(state, id) {
                apply_change(account, change);
            }
        }
        Event::Feature(account, event) => features::reduce(state, account, event),
    }
}

fn apply_change(account: &mut Account, change: Change) {
    match change {
        Change::Removed | Change::Open(_) => {}
        Change::Connection(connection) => account.connection = connection,
        Change::Recoveries(warnings) => account.recoveries = warnings,
        Change::RecoveryAnswered { device, at } => account
            .recoveries
            .retain(|w| w.pending || w.device_id != device || w.at != at),
        Change::Org {
            name,
            icon,
            banner,
            me,
        } => {
            (account.org_name, account.org_icon, account.me) = (name, icon, me);
            account.org_banner = banner;
        }
        Change::Policy(policy) => account.policy = policy,
        Change::Keeps(keeps) => account.keeps = keeps,
        Change::CallsMayFail(may) => account.calls_may_fail = may,
        Change::Members(members) => {
            members.into_iter().for_each(|m| upsert_member(account, m));
            arrange(account);
        }
        Change::MemberRemoved(member) => {
            account.members.remove(&member);
        }
        Change::Conversation(conversation) => {
            upsert_conversation(account, *conversation);
            arrange(account);
        }
        Change::ConversationRemoved(id) => {
            account.conversations.retain(|c| c.id != id);
            account.timelines.remove(&id);
            account.aside.take_if(|aside| aside.conversation == id);
        }
        Change::Draft { conversation, text } => {
            if let Some(c) = account
                .conversations
                .iter_mut()
                .find(|c| c.id == conversation)
            {
                c.draft = text;
            }
        }
        Change::Timeline {
            conversation,
            messages,
            older,
        } => {
            account
                .timelines
                .insert(conversation, Arc::new(Timeline { messages, older }));
        }
        Change::Older {
            conversation,
            messages,
            older,
        } => {
            if let Some(timeline) = timeline(account, conversation) {
                messages
                    .into_iter()
                    .for_each(|m| insert(&mut timeline.messages, m));
                timeline.older = older;
            }
        }
        Change::Message {
            conversation,
            message,
        } => {
            if let Some(aside) = &mut account.aside
                && aside.conversation == conversation
            {
                let held = aside.messages.iter_mut().find(|m| m.key == message.key);
                match (held, aside.kind) {
                    (Some(held), _) => held.clone_from(&message),
                    (None, AsideKind::Thread(root)) if message.thread == Some(root) => {
                        insert(&mut aside.messages, (*message).clone());
                    }
                    (None, _) => {}
                }
            }
            if let Some(timeline) = timeline(account, conversation) {
                insert(&mut timeline.messages, *message);
            }
        }
        Change::MessageRemoved {
            conversation,
            message,
        } => {
            if let Some(timeline) = timeline(account, conversation) {
                timeline.messages.retain(|m| m.key != message);
            }
            if let Some(aside) = &mut account.aside {
                aside.messages.retain(|m| m.key != message);
            }
        }
        Change::Aside(aside) => account.aside = Some(aside),
        Change::Typing {
            conversation,
            user,
            on,
        } => {
            if let Some(c) = account
                .conversations
                .iter_mut()
                .find(|c| c.id == conversation)
            {
                c.typing.retain(|u| *u != user);
                if on {
                    c.typing.push(user);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use oniontato_policy::{Policy, Value, keys};

    use super::*;
    use crate::{
        fixtures,
        state::{LocalSettings, NotificationText, Privacy},
    };

    fn joining(n: u8) -> Join {
        match n {
            0 => Join::Idle,
            1 => Join::Working,
            2 => Join::Preview {
                link: "l".into(),
                org_name: "o".into(),
                address: "a".into(),
                rules: String::new(),
                welcome: String::new(),
                waits: false,
                problem: None,
            },
            _ => Join::Failed {
                message: "no".into(),
            },
        }
    }

    fn confirm() -> Link {
        Link::Confirm {
            account: AccountId::default(),
            code: "c".into(),
            device_name: "d".into(),
        }
    }

    fn showing() -> Link {
        Link::Showing {
            code: "c".into(),
            expires_at: 1,
        }
    }

    fn failed() -> Link {
        Link::Failed {
            message: "no".into(),
        }
    }

    fn open_invite() -> Action {
        Action::OpenInvite { link: "l".into() }
    }

    fn join() -> Action {
        Action::Join {
            link: "l".into(),
            username: "u".into(),
            display_name: "U".into(),
            rules: String::new(),
            session_only: false,
        }
    }

    fn start_link() -> Action {
        Action::StartLink {
            invite: "l".into(),
            session_only: false,
        }
    }

    fn read_code() -> Action {
        Action::ReadLinkCode {
            account: AccountId::default(),
            code: "c".into(),
        }
    }

    enum Takes {
        Action(Action),
        Event(Event),
    }

    fn after(mut state: AppState, input: Takes) -> AppState {
        match input {
            Takes::Action(action) => act(&mut state, &action),
            Takes::Event(event) => apply(&mut state, event),
        }
        state
    }

    #[test]
    fn every_transition_of_joining() {
        use Takes::{Action as A, Event as E};
        let [idle, working, preview, failed] = [0, 1, 2, 3].map(joining);
        let mut rows = Vec::new();
        for from in [&idle, &working, &preview, &failed] {
            rows.extend([
                (from.clone(), A(open_invite()), working.clone()),
                (from.clone(), A(join()), working.clone()),
                (from.clone(), A(Action::CancelJoin), idle.clone()),
            ]);
        }
        for next in [&idle, &preview, &failed] {
            rows.push((working.clone(), E(Event::Join(next.clone())), next.clone()));
        }
        // What a cancelled or finished attempt still says is ignored.
        for from in [&idle, &preview, &failed] {
            rows.push((from.clone(), E(Event::Join(preview.clone())), from.clone()));
        }
        for (i, (from, input, expected)) in rows.into_iter().enumerate() {
            let state = AppState {
                join: from.clone(),
                ..AppState::default()
            };
            assert_eq!(after(state, input).join, expected, "row {i}, from {from:?}");
        }
    }

    #[test]
    fn every_transition_of_linking() {
        use Takes::{Action as A, Event as E};
        let states = [
            Link::Idle,
            showing(),
            confirm(),
            Link::Working,
            Link::Done,
            failed(),
        ];
        let mut rows = Vec::new();
        for from in &states {
            let approved = match from {
                Link::Confirm { .. } => Link::Working,
                other => other.clone(),
            };
            // An attempt that was cancelled says nothing more.
            let told = match from {
                Link::Idle => Link::Idle,
                _ => Link::Done,
            };
            rows.extend([
                (from.clone(), A(start_link()), Link::Working),
                (from.clone(), A(read_code()), Link::Working),
                (from.clone(), A(Action::ApproveLink), approved),
                (from.clone(), A(Action::CancelLink), Link::Idle),
                (from.clone(), E(Event::Link(Link::Done)), told),
            ]);
        }
        for (i, (from, input, expected)) in rows.into_iter().enumerate() {
            let state = AppState {
                link: from.clone(),
                ..AppState::default()
            };
            assert_eq!(after(state, input).link, expected, "row {i}, from {from:?}");
        }
    }

    /// The demo state with its first org's settings, and whether that org's account leaves no trace.
    fn org(settings: &[(&str, Value)], session_only: bool) -> AppState {
        let mut state = fixtures::demo();
        let account = Arc::make_mut(&mut state.accounts[0]);
        let mut policy = Policy::default();
        for (key, value) in settings {
            policy.set(key, value.clone()).unwrap();
        }
        account.policy = Arc::new(policy);
        account.session_only = session_only;
        state
    }

    #[test]
    fn what_the_lock_the_org_and_the_account_refuse() {
        let id = fixtures::demo().accounts[0].id;
        let act_on = |action| Action::Org(id, action);
        let send = || {
            act_on(OrgAction::Send {
                conversation: Id([10; 16]),
                text: "t".into(),
                reply_to: None,
                files: Vec::new(),
            })
        };
        let download = || {
            act_on(OrgAction::Download {
                conversation: Id([10; 16]),
                message: Id([1; 16]),
                file: Id([2; 16]),
            })
        };
        let unlock = || Action::Unlock { pin: "1234".into() };
        let pinned = [(keys::SECURITY_APP_LOCK, Value::Flag(true))];
        use Lock::{Locked, Off, Open};
        // Per row: the lock, the org, what is asked, whether it is refused, and the lock afterwards.
        for (name, lock, settings, session_only, action, refused, then) in [
            (
                "locking without a PIN",
                Off,
                &[][..],
                false,
                Action::Lock,
                true,
                Off,
            ),
            ("locking", Open, &[], false, Action::Lock, false, Locked),
            (
                "locking again",
                Locked,
                &[],
                false,
                Action::Lock,
                true,
                Locked,
            ),
            ("unlocking", Locked, &[], false, unlock(), false, Locked),
            (
                "unlocking what is open",
                Open,
                &[],
                false,
                unlock(),
                true,
                Open,
            ),
            (
                "unlocking with no PIN",
                Off,
                &[],
                false,
                unlock(),
                true,
                Off,
            ),
            (
                "sending while locked",
                Locked,
                &[],
                false,
                send(),
                true,
                Locked,
            ),
            (
                "joining while locked",
                Locked,
                &[],
                false,
                join(),
                true,
                Locked,
            ),
            (
                "linking while locked",
                Locked,
                &[],
                false,
                start_link(),
                true,
                Locked,
            ),
            (
                "a PIN while locked",
                Locked,
                &[],
                false,
                Action::SetPin {
                    old: String::new(),
                    new: "9999".into(),
                },
                true,
                Locked,
            ),
            (
                "a notice while locked",
                Locked,
                &[],
                false,
                Action::DismissNotice(1),
                false,
                Locked,
            ),
            (
                "where a PIN is asked for",
                Off,
                &pinned,
                false,
                send(),
                true,
                Off,
            ),
            (
                "looking there",
                Off,
                &pinned,
                false,
                act_on(OrgAction::Open(OrgPage::Home)),
                false,
                Off,
            ),
            (
                "leaving there",
                Off,
                &pinned,
                false,
                act_on(OrgAction::SignOut),
                false,
                Off,
            ),
            (
                "with a PIN there",
                Open,
                &pinned,
                false,
                send(),
                false,
                Open,
            ),
            ("saving a file", Off, &[], false, download(), false, Off),
            (
                "saving one without a trace",
                Off,
                &[],
                true,
                download(),
                true,
                Off,
            ),
            (
                "sending without a trace",
                Off,
                &[],
                true,
                send(),
                false,
                Off,
            ),
        ] {
            let mut state = org(settings, session_only);
            state.lock = lock;
            assert_eq!(refusal(&state, &action).is_some(), refused, "{name}");
            let before = state.clone();
            let state = after(state, Takes::Action(action));
            assert_eq!(state.lock, then, "{name}");
            if refused {
                assert_eq!(state, before, "{name} changed something");
            }
        }
    }

    #[test]
    fn lock_and_clear_keeps_only_the_settings() {
        let mut state = fixtures::demo();
        state.lock = Lock::Open;
        state.link = confirm();
        let settings = state.settings.clone();
        let locked = after(state, Takes::Action(Action::Lock));
        let expected = AppState {
            lock: Lock::Locked,
            settings,
            ..AppState::default()
        };
        assert_eq!(locked, expected);
        // What the closed connections still report finds nothing to change.
        let account = fixtures::demo().accounts[0].id;
        let late = Takes::Event(Event::Change(account, Change::Open(Id([10; 16]))));
        assert_eq!(after(locked, late), expected);
    }

    #[test]
    fn the_stricter_of_the_person_and_the_org_holds() {
        use NotificationText::{Full, Hidden, Sender};
        use Privacy::{Private, Standard};
        // Own level and show text; the org's least level, text and padding; then what holds.
        for (own, show, least, text, pad, level, said, pads) in [
            (
                Standard, true, "standard", "full", false, Standard, Full, false,
            ),
            (
                Standard, false, "standard", "full", false, Standard, Sender, false,
            ),
            (
                Standard, true, "standard", "sender", false, Standard, Sender, false,
            ),
            (
                Standard, true, "standard", "hidden", true, Standard, Hidden, true,
            ),
            (
                Private, true, "standard", "full", false, Private, Sender, true,
            ),
            (
                Standard, true, "private", "full", false, Private, Sender, true,
            ),
            (
                Private, true, "standard", "hidden", false, Private, Hidden, true,
            ),
        ] {
            let mut state = org(
                &[
                    (keys::SECURITY_MIN_PRIVACY, Value::Text(least.into())),
                    (keys::SECURITY_NOTIFICATION_TEXT, Value::Text(text.into())),
                    (keys::SECURITY_PAD_MESSAGES, Value::Flag(pad)),
                ],
                false,
            );
            state.settings = LocalSettings {
                privacy: own,
                notifications_show_text: show,
                ..LocalSettings::default()
            };
            let account = state.accounts[0].clone();
            let holds = (
                state.privacy(&account),
                state.notification_text(&account),
                state.pads(&account),
            );
            assert_eq!(
                holds,
                (level, said, pads),
                "{own:?} {show} {least} {text} {pad}"
            );
        }
        // Without the PIN an org asks for, nothing of it shows.
        let state = org(&[(keys::SECURITY_APP_LOCK, Value::Flag(true))], false);
        assert_eq!(state.notification_text(&state.accounts[0]), Hidden);
    }

    /// The interface remembers which it has told: an id must not come back once its notice is gone.
    #[test]
    fn notice_ids_never_come_back() {
        let mut state = AppState::default();
        let mut ids = Vec::new();
        for _ in 0..3 {
            let notice = Event::Notice {
                text: "Again.".into(),
                problem: true,
            };
            apply(&mut state, notice);
            let id = state.notices[0].id;
            ids.push(id);
            act(&mut state, &Action::DismissNotice(id));
        }
        assert_eq!(ids, [1, 2, 3]);
    }
}
