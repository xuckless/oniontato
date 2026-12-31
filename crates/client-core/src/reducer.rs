//! The only place `AppState` changes. Pure: no clock, no disk, no network.

use std::sync::Arc;

use crate::{
    AccountId, Action, Id,
    action::OrgAction,
    event::{Change, Event},
    features,
    state::{
        Account, AppState, AsideKind, Conversation, ConversationKind, Join, Link, Member, Message,
        Notice, Older, OrgPage, Route, Timeline, Trust,
    },
};

/// Older notices fall off.
const NOTICES: usize = 5;

/// What an action changes by itself, before any effect.
pub(crate) fn act(state: &mut AppState, action: &Action) {
    match action {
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
        Action::Org(account, action) => {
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
        member.safety_number.clone_from(&old.safety_number);
        if member.trust != Trust::KeyChanged {
            member.trust = old.trust;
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
        Event::Notice { text, problem } => {
            let id = state.notices.last().map_or(1, |n| n.id + 1);
            state.notices.push(Notice { id, text, problem });
            let extra = state.notices.len().saturating_sub(NOTICES);
            state.notices.drain(..extra);
        }
        // A cancelled attempt has nothing to say.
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
        Event::Change(id, Change::Open(conversation)) => {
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
        Change::Org { name, icon, me } => {
            (account.org_name, account.org_icon, account.me) = (name, icon, me)
        }
        Change::Policy(policy) => account.policy = policy,
        Change::Keeps(keeps) => account.keeps = keeps,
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
