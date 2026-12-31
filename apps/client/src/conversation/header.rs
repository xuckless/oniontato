//! The title, what protects the conversation in words, and what can be done with it.

use oniontato_client_core::{
    action::OrgAction,
    state::{Account, Connection, Conversation, ConversationKind, OrgPage, Trust},
};
use oniontato_policy::keys;
use oniontato_ui_kit::{page_header, text::encryption_words};
use parallax::{
    prelude::*,
    widgets::{Space, Text, button::elastic::Variant, generic::Button},
};

use super::{ConversationPane, send};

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
        let calls = calls
            .into_iter()
            .filter(|(setting, ..)| account.policy.flag(setting))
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
        let meaning = match conversation.server_readable {
            true => "the server and its admins can read these messages",
            false => "only the people here can read these messages",
        };
        let mut facts = vec![format!(
            "{}: {meaning}.",
            encryption_words(conversation.server_readable)
        )];
        facts.extend(conversation.private.then(|| "Private.".to_owned()));
        facts.extend(
            conversation
                .announcement
                .then(|| "Announcements.".to_owned()),
        );
        facts.extend(vanishing(conversation.disappear_after_ms));
        facts.extend((!conversation.topic.is_empty()).then(|| conversation.topic.clone()));

        div()
            .flex_none()
            .child(
                page_header(title, window, cx)
                    .flex_wrap()
                    .children(calls)
                    .child(button("mute", mute, OrgAction::Mute { conversation: c, muted: !conversation.muted }))
                    .children(other.map(|other| button("profile", "Profile", OrgAction::Open(OrgPage::Profile(other)))))
                    .child(Button::new("members", "Members").variant(Variant::Ghost).on_click(cx.listener(|this, _, _, cx| {
                        this.members_open = !this.members_open;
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
            .children(key_changed(account, conversation).then(|| {
                div()
                    .px(Space::Group.px(window, cx))
                    .py(Space::Tight.px(window, cx))
                    .text_color(cx.theme().colors.danger)
                    .child("Their account key changed. Compare the safety number in their profile before trusting it.")
            }))
    }
}
