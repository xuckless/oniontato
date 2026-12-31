//! The title, what protects the conversation in words, and what can be done with it.

use oniontato_client_core::{
    action::OrgAction,
    state::{
        Account, AsideKind, CallPhase, Connection, Conversation, ConversationKind, OrgPage, Trust,
    },
};
use oniontato_policy::keys;
use oniontato_ui_kit::{
    note, page_header,
    text::{encryption_words, meaning},
};
use parallax::{
    prelude::*,
    widgets::{Space, Text, button::elastic::Variant, generic::Button},
};

use super::{ConversationPane, aside, blocked_direct, send};
use crate::store;

/// Said before a call where the server can't help the two ends find each other.
pub const CALLS_MAY_FAIL: &str =
    "The org's server can't help connect calls here, so calls between homes may not connect.";

fn vanishing(ms: i64) -> Option<String> {
    const UNITS: [(i64, &str); 4] = [
        (86_400_000, "d"),
        (3_600_000, "h"),
        (60_000, "min"),
        (1000, "s"),
    ];
    let (size, unit) = UNITS.into_iter().find(|(size, _)| ms >= *size)?;
    Some(format!("Messages vanish after {} {unit}.", ms / size))
}

/// The other person of a direct conversation whose account key changed.
pub(super) fn key_changed(account: &Account, conversation: &Conversation) -> bool {
    conversation.kind == ConversationKind::Direct
        && conversation.members.iter().any(|m| {
            account
                .members
                .get(m)
                .is_some_and(|m| m.trust == Trust::KeyChanged)
        })
}

impl ConversationPane {
    /// The connection in words, while it is not fine.
    pub(super) fn offline(
        &self,
        account: &Account,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = account.id;
        let (words, retry): (SharedString, bool) = match &account.connection {
            Connection::Online => ("Online".into(), false),
            Connection::Connecting => ("Connecting…".into(), false),
            Connection::Offline => ("Offline".into(), true),
            Connection::Waiting => ("Waiting for an admin".into(), false),
            Connection::Refused { message } => (message.clone().into(), true),
        };
        div()
            .flex()
            .items_center()
            .gap(Space::Related.px(window, cx))
            .px(Space::Group.px(window, cx))
            .py(Space::Tight.px(window, cx))
            .bg(cx.theme().colors.muted)
            .child(div().flex_1().child(Text::body(words)))
            .children(retry.then(|| {
                Button::new("retry-connection", "Reconnect")
                    .variant(Variant::Secondary)
                    .on_click(move |_, _, cx| send(id, OrgAction::Reconnect, cx))
            }))
    }

    pub(super) fn header(
        &self,
        account: &Account,
        conversation: &Conversation,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (id, c) = (account.id, conversation.id);
        let button = |key: &'static str, label: &'static str, action: OrgAction| {
            Button::new(key, label)
                .variant(Variant::Ghost)
                .on_click(move |_, _, cx| send(id, action.clone(), cx))
        };
        let calls = [
            (keys::CALLS_VOICE, "voice", "Call", "Join call", false),
            (keys::CALLS_VIDEO, "video", "Video", "Join with video", true),
        ];
        // Nothing to start or join while one is in this conversation's call. One that rings here can still be joined,
        // and one that only says why it ended can be followed by another.
        let in_it = store::state(cx).call.as_ref().is_some_and(|call| {
            (call.account, call.conversation) == (id, c)
                && !matches!(call.phase, CallPhase::RingingIn | CallPhase::Failed(_))
        });
        let calls = calls
            .into_iter()
            .filter(|(setting, ..)| {
                !in_it && account.policy.flag(setting) && !blocked_direct(account, conversation)
            })
            .map(|(_, key, start, join, video)| {
                let label = if conversation.active_call.is_some() {
                    join
                } else {
                    start
                };
                button(
                    key,
                    label,
                    OrgAction::StartCall {
                        conversation: c,
                        video,
                    },
                )
            });
        let group = conversation.kind != ConversationKind::Direct;
        let mute = match conversation.muted {
            true => "Unmute",
            false => "Mute",
        };
        let title = match conversation.kind {
            ConversationKind::Channel => format!("# {}", conversation.title),
            _ => conversation.title.clone(),
        };
        let other = conversation
            .members
            .iter()
            .find(|m| **m != account.me && !group)
            .copied();
        let mut facts = vec![
            encryption_words(conversation.server_readable).to_owned(),
            meaning(conversation.server_readable).to_owned(),
        ];
        facts.extend(conversation.private.then(|| "Private.".to_owned()));
        facts.extend(
            conversation
                .announcement
                .then(|| "Announcements.".to_owned()),
        );
        facts.extend(vanishing(conversation.disappear_after_ms));
        let may_fail = account.calls_may_fail
            && [keys::CALLS_VOICE, keys::CALLS_VIDEO]
                .iter()
                .any(|setting| account.policy.flag(setting));
        facts.extend((!conversation.topic.is_empty()).then(|| conversation.topic.clone()));

        let open = aside::open_in(account, c).map(|a| a.kind);
        let (aside_open, pins_open) = (open.is_some(), open == Some(AsideKind::Pins));
        let pins = match pins_open {
            true => OrgAction::CloseAside,
            false => OrgAction::OpenAside {
                conversation: c,
                kind: AsideKind::Pins,
            },
        };
        let pinned = (!conversation.pinned.is_empty()).then(|| {
            let label = format!("Pins ({})", conversation.pinned.len());
            Button::new("pins", label)
                .variant(Variant::Ghost)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.members_open = false;
                    send(id, pins.clone(), cx);
                    cx.notify();
                }))
        });
        div()
            .flex_none()
            .child(
                page_header(title, window, cx)
                    .flex_wrap()
                    .children(calls)
                    .children(pinned)
                    .child(button("mute", mute, OrgAction::Mute { conversation: c, muted: !conversation.muted }))
                    .children(other.map(|other| button("profile", "Profile", OrgAction::Open(OrgPage::Profile(other)))))
                    .child(Button::new("members", "Details").variant(Variant::Ghost).on_click(cx.listener(move |this, _, _, cx| {
                        this.members_open = aside_open || !this.members_open;
                        if aside_open {
                            send(id, OrgAction::CloseAside, cx);
                        }
                        cx.notify();
                    })))
                    .children(group.then(|| button("leave", "Leave", OrgAction::Leave(c)))),
            )
            .child(
                div()
                    .px(Space::Group.px(window, cx))
                    .py(Space::Inline.px(window, cx))
                    .child(Text::caption(facts.join(" · "))),
            )
            .children(may_fail.then(|| {
                div()
                    .px(Space::Group.px(window, cx))
                    .py(Space::Tight.px(window, cx))
                    .child(note(CALLS_MAY_FAIL))
            }))
            .children(key_changed(account, conversation).then(|| {
                div()
                    .px(Space::Group.px(window, cx))
                    .py(Space::Tight.px(window, cx))
                    .text_color(cx.theme().colors.danger)
                    .child("Their account key changed. Compare the safety number in their profile before trusting it.")
            }))
    }
}
