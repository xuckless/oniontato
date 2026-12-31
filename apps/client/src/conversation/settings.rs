//! What can be changed about a conversation: its name and topic, who may post, and how soon messages vanish.

use oniontato_client_core::{
    action::OrgAction,
    state::{Account, Conversation, ConversationKind},
};
use oniontato_policy::keys;
use oniontato_ui_kit::choice;
use oniontato_ui_kit::section_label;
use parallax::{
    prelude::*,
    widgets::{
        Space,
        generic::{Button, Select, Switch, TextField},
    },
};

use super::{ConversationPane, Rights, send};

/// The timers offered, those the org's limits allow. 0 is off.
const TIMERS: [(&str, i64); 7] = [
    ("Off", 0),
    ("1 minute", 60_000),
    ("1 hour", 3_600_000),
    ("1 day", 86_400_000),
    ("7 days", 7 * 86_400_000),
    ("30 days", 30 * 86_400_000),
    ("90 days", 90 * 86_400_000),
];

/// What is typed, `None` until edited: the field never waits for the server.
#[derive(Default)]
pub(super) struct Drafts {
    name: Option<SharedString>,
    topic: Option<SharedString>,
}

/// One change, everything else left alone.
fn update(conversation: &Conversation) -> OrgAction {
    OrgAction::UpdateConversation {
        conversation: conversation.id,
        name: None,
        topic: None,
        announcement: None,
        disappear_after_ms: None,
    }
}

impl ConversationPane {
    pub(super) fn settings(
        &self,
        account: &Account,
        conversation: &Conversation,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !Rights::of(conversation).update {
            return None;
        }
        let id = account.id;
        // A direct conversation is named after the other person.
        let named = conversation.kind != ConversationKind::Direct;
        let shown = |draft: &Option<SharedString>, value: &str| {
            draft.clone().unwrap_or_else(|| value.to_owned().into())
        };
        let name = shown(&self.drafts.name, &conversation.title);
        let topic = shown(&self.drafts.topic, &conversation.topic);
        let renamed = Some(name.trim().to_owned())
            .filter(|new| !new.is_empty() && *new != conversation.title);
        let retopic = Some(topic.trim().to_owned()).filter(|new| *new != conversation.topic);
        let unchanged = renamed.is_none() && retopic.is_none();
        let mut save = update(conversation);
        if let OrgAction::UpdateConversation { name, topic, .. } = &mut save {
            (*name, *topic) = (renamed, retopic);
        }
        let names = named.then(|| {
            div()
                .flex()
                .flex_col()
                .gap(Space::Tight.px(window, cx))
                .child(
                    TextField::new("conversation-name", name)
                        .label("Name")
                        .on_change(cx.listener(|this, text: &SharedString, _, cx| {
                            this.drafts.name = Some(text.clone());
                            cx.notify();
                        })),
                )
                .child(
                    TextField::new("conversation-topic", topic)
                        .label("Topic")
                        .on_change(cx.listener(|this, text: &SharedString, _, cx| {
                            this.drafts.topic = Some(text.clone());
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("save-conversation", "Save")
                        .disabled(unchanged)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.drafts = Drafts::default();
                            send(id, save.clone(), cx);
                            cx.notify();
                        })),
                )
        });
        let announcement = (conversation.kind == ConversationKind::Channel).then(|| {
            let action = update(conversation);
            Switch::new("announcement", conversation.announcement)
                .label("Announcements only")
                .on_change(move |on, _, cx| {
                    let mut action = action.clone();
                    if let OrgAction::UpdateConversation { announcement, .. } = &mut action {
                        *announcement = Some(*on);
                    }
                    send(id, action, cx);
                })
        });
        let policy = &account.policy;
        let mode = policy.text(keys::MESSAGES_DISAPPEARING);
        let allowed = policy.number(keys::MESSAGES_DISAPPEAR_MIN_MS)
            ..=policy.number(keys::MESSAGES_DISAPPEAR_MAX_MS);
        let timers: Vec<_> = TIMERS
            .into_iter()
            .filter(|(_, ms)| match *ms {
                0 => mode != "forced",
                ms => allowed.contains(&ms),
            })
            .collect();
        let timer = (mode != "off").then(|| {
            let action = update(conversation);
            let chosen = timers
                .iter()
                .position(|(_, ms)| *ms == conversation.disappear_after_ms);
            let choices = timers.clone();
            // The list reads its options when first shown, so other options must be another list.
            let offered: Vec<_> = timers.iter().map(|timer| timer.1.to_string()).collect();
            let list = SharedString::from(format!("disappear-{}", offered.join("-")));
            choice(
                Select::new(list, chosen, timers.iter().map(|timer| timer.0))
                    .label("Messages vanish after")
                    .on_change(move |picked, _, cx| {
                        let mut action = action.clone();
                        if let (
                            OrgAction::UpdateConversation {
                                disappear_after_ms, ..
                            },
                            Some((_, ms)),
                        ) = (&mut action, picked.and_then(|at| choices.get(at)))
                        {
                            *disappear_after_ms = Some(*ms);
                            send(id, action, cx);
                        }
                    }),
            )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(Space::Related.px(window, cx))
                .px(Space::Related.px(window, cx))
                .child(section_label("Conversation", window, cx))
                .children(names)
                .children(announcement)
                .children(timer),
        )
    }
}
