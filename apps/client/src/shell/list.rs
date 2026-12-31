//! The conversation list of one org: search, channels, groups, direct messages and people.

use oniontato_client_core::{
    AccountId, Action,
    action::OrgAction,
    state::{
        Account, Connection, Conversation, ConversationKind, Membership, OrgPage, Privacy, Route,
    },
};
use oniontato_ui_kit::{
    avatar, count_badge, image_source, row, section_label,
    text::{ago, date, now_ms},
};
use parallax::{
    TestTextExt as _,
    gpui::Role,
    gpui::img,
    prelude::*,
    widgets::{
        AvatarSize, Heading, Space, Text,
        button::elastic::Variant,
        generic::{Button, TextField},
    },
};

use super::{Run, commands, pages::withdraw_button};
use crate::{
    conversation::{blocked_direct, is_blocked, name_of, show_message},
    store,
};

const SECTIONS: [(&str, ConversationKind); 3] = [
    ("Channels", ConversationKind::Channel),
    ("Groups", ConversationKind::Group),
    ("Direct messages", ConversationKind::Direct),
];

pub struct ListPane {
    account: AccountId,
    /// What is typed. Kept here so the field never waits for the store.
    query: SharedString,
}

impl ListPane {
    pub fn new(account: AccountId) -> Self {
        Self {
            account,
            query: SharedString::default(),
        }
    }

    pub fn show(&mut self, account: AccountId, cx: &mut Context<Self>) {
        if self.account != account {
            *self = Self::new(account);
            cx.notify();
        }
    }
}

/// The line under a conversation's name.
fn summary(account: &Account, conversation: &Conversation) -> String {
    if blocked_direct(account, conversation) {
        return "Blocked".into();
    }
    match conversation.membership {
        Membership::NotJoined => "Choose to join".into(),
        Membership::WaitingForKeys => "Waiting for keys".into(),
        Membership::Gone => "No longer on the server".into(),
        Membership::Joined if !conversation.typing.is_empty() => "typing…".into(),
        Membership::Joined if !conversation.draft.is_empty() => {
            format!("Draft: {}", conversation.draft)
        }
        Membership::Joined => match &conversation.last_message {
            Some(m) if is_blocked(account, m.sender) => "Message from someone you blocked".into(),
            Some(m) => m.text.clone(),
            None if conversation.missed_history => "Nothing to read yet".into(),
            None => "No messages yet".into(),
        },
    }
}

impl Render for ListPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = store::state(cx);
        let Some(account) = state.accounts.iter().find(|a| a.id == self.account) else {
            return div().into_any_element();
        };
        let id = account.id;
        let open = match &state.route {
            Route::Org {
                account,
                page: OrgPage::Conversation(c),
            } if *account == id => Some(*c),
            _ => None,
        };
        let now = now_ms();
        let query = self.query.to_lowercase();

        let entry = |key: String, label: SharedString, selected, run: Run| {
            row(SharedString::from(key), selected, window, cx)
                .role(Role::Button)
                .aria_label(label)
                .on_click(move |_, window, cx| run.invoke(window, cx))
        };
        let lines = |title: String, under: String| {
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().child(Text::body(title)))
                .child(
                    div()
                        .truncate()
                        .child(Text::caption(under.clone()).test_text(under)),
                )
        };
        let conversation = |c: &Conversation| {
            let run = match c.membership {
                Membership::NotJoined => Run::Do(id, OrgAction::JoinChannel(c.id)),
                _ => Run::open(id, OrgPage::Conversation(c.id)),
            };
            let other = (c.kind == ConversationKind::Direct)
                .then(|| {
                    c.members
                        .iter()
                        .find(|m| **m != account.me)
                        .and_then(|m| account.members.get(m))
                })
                .flatten();
            let picture = other.and_then(|m| m.avatar.as_ref());
            entry(
                format!("c-{:?}", c.id.0),
                c.title.clone().into(),
                open == Some(c.id),
                run,
            )
            .child(avatar(
                &c.title,
                picture,
                AvatarSize::Small,
                other.map(|m| m.online),
            ))
            .child(lines(c.title.clone(), summary(account, c)))
            .children(c.muted.then(|| Text::caption("Muted")))
            .children(
                c.last_message
                    .as_ref()
                    .map(|m| Text::caption(ago(m.sent_at, now))),
            )
            .children(match c.mentions {
                0 => count_badge(c.unread, false, cx),
                mentions => count_badge(mentions, true, cx),
            })
        };
        let person = |member: &oniontato_client_core::state::Member| {
            entry(
                format!("m-{:?}", member.id.0),
                member.display_name.clone().into(),
                false,
                Run::Do(id, OrgAction::OpenDirect(member.id)),
            )
            .child(avatar(
                &member.display_name,
                member.avatar.as_ref(),
                AvatarSize::Small,
                Some(member.online),
            ))
            .child(lines(
                member.display_name.clone(),
                format!("@{}", member.username),
            ))
        };

        let mut items: Vec<AnyElement> = Vec::new();
        for (label, kind) in SECTIONS {
            let found: Vec<_> = account
                .conversations
                .iter()
                .filter(|c| c.kind == kind && c.title.to_lowercase().contains(&query))
                .collect();
            if !found.is_empty() {
                items.push(section_label(label, window, cx).into_any_element());
                items.extend(
                    found
                        .into_iter()
                        .map(|c| conversation(c).into_any_element()),
                );
            }
        }
        // While searching, the core's matches; else everyone.
        let people: Vec<_> = account
            .members
            .values()
            .filter(|m| {
                m.id != account.me
                    && !m.suspended
                    && (query.is_empty() || account.search.members.contains(&m.id))
            })
            .collect();
        if !people.is_empty() {
            items.push(section_label("People", window, cx).into_any_element());
            items.extend(people.into_iter().map(|m| person(m).into_any_element()));
        }
        if !query.is_empty() {
            if !account.search.messages.is_empty() || !account.search.on_server.is_empty() {
                items.push(section_label("Messages", window, cx).into_any_element());
            }
            items.extend(account.search.messages.iter().map(|(found, key, snippet)| {
                let title = account
                    .conversations
                    .iter()
                    .find(|c| c.id == *found)
                    .map_or_else(String::new, |c| c.title.clone());
                entry(
                    format!("s-{:?}", key.0),
                    title.clone().into(),
                    false,
                    Run::open(id, OrgPage::Conversation(*found)),
                )
                .child(lines(title, snippet.clone()))
                .into_any_element()
            }));
            items.extend(account.search.on_server.iter().map(|found| {
                let title = account
                    .conversations
                    .iter()
                    .find(|c| c.id == found.conversation)
                    .map_or_else(String::new, |c| c.title.clone());
                let (conversation, seq) = (found.conversation, found.seq);
                let sender = name_of(account, found.sender);
                row(
                    SharedString::from(format!("f-{:?}-{seq}", conversation.0)),
                    false,
                    window,
                    cx,
                )
                .role(Role::Button)
                .aria_label(SharedString::from(format!("{title}: {}", found.text)))
                .on_click(move |_, _, cx| show_message(id, conversation, seq, cx))
                .child(lines(
                    title,
                    format!("{sender} · {} · {}", date(found.sent_at), found.text),
                ))
                .into_any_element()
            }));
        }
        if items.is_empty() || account.search.running {
            let words = match (account.search.running, query.is_empty()) {
                (true, _) => "Searching…",
                (false, true) => "No conversations yet",
                (false, false) => "Nothing found",
            };
            items.push(
                div()
                    .p(Space::Group.px(window, cx))
                    .child(Text::muted(words))
                    .into_any_element(),
            );
        }

        // At the private level nobody is asked where the server is unless the person says so.
        let private = state.privacy(account) == Privacy::Private;
        // The connection in words unless it is fine.
        let (status, retry) = match &account.connection {
            Connection::Online => (None, false),
            Connection::Connecting => (Some("Connecting…".to_owned()), false),
            Connection::Offline => (Some("Offline".to_owned()), true),
            Connection::Waiting => (Some("Waiting for an admin".to_owned()), false),
            Connection::Refused { message } => (Some(message.clone()), true),
        };
        let header = div()
            .flex()
            .flex_col()
            .gap(Space::Inline.px(window, cx))
            .p(Space::Related.px(window, cx))
            .children(
                account
                    .org_banner
                    .as_ref()
                    .and_then(image_source)
                    .map(|source| img(source).w_full().h(rems(5.))),
            )
            .child(Heading::h3(account.org_name.clone()))
            .children(status.map(Text::muted))
            .children((account.connection == Connection::Waiting).then(|| withdraw_button(id)))
            .children(retry.then(|| {
                Button::new("reconnect", "Reconnect")
                    .variant(Variant::Secondary)
                    .on_click(move |_, _, cx| {
                        store::send(Action::Org(id, OrgAction::Reconnect), cx)
                    })
            }))
            .children((retry && private).then(|| {
                Button::new("look-for-server", "Look for the server in the public directory")
                    .variant(Variant::Secondary)
                    .on_click(move |_, _, cx| {
                        store::send(Action::Org(id, OrgAction::LookForServer), cx)
                    })
            }))
            .children((retry && private).then(|| {
                Text::muted(
                    "Computers in BitTorrent's public network then see this device's internet address.",
                )
            }));

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div().px(Space::Related.px(window, cx)).child(
                    // Not `::search`: Parallax rests the label under its magnifier.
                    TextField::new("search", self.query.clone())
                        .label("Search")
                        .on_change(cx.listener(move |this, text: &SharedString, _, cx| {
                            this.query = text.clone();
                            store::send(Action::Org(id, OrgAction::Search(text.to_string())), cx);
                            cx.notify();
                        })),
                ),
            )
            .child(
                div()
                    .id("conversations")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(Space::Tight.px(window, cx))
                    .children(items),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(Space::Inline.px(window, cx))
                    .p(Space::Tight.px(window, cx))
                    .border_t_1()
                    .border_color(cx.theme().colors.border)
                    .children(
                        commands(account)
                            .chain([("My profile", Run::open(id, OrgPage::Profile(account.me)))])
                            .map(|(label, run)| {
                                Button::new(label, label)
                                    .variant(Variant::Ghost)
                                    .on_click(move |_, window, cx| run.invoke(window, cx))
                            }),
                    ),
            )
            .into_any_element()
    }
}
