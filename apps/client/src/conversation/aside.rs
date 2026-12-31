//! The panel beside a conversation: its pinned messages, or one thread and where to answer in it.

use oniontato_client_core::{
    Id,
    action::OrgAction,
    state::{Account, Aside, AsideKind, Conversation, Membership},
};
use oniontato_policy::keys;
use oniontato_ui_kit::section_label;
use parallax::{
    prelude::*,
    widgets::{Space, Text, button::elastic::Variant, generic::Button},
};

use super::{ConversationPane, Rights, composer::blocked, send, show_message};

const WIDTH: f32 = 340.;

/// What is picked out beside this conversation, if anything is.
pub(super) fn open_in(account: &Account, conversation: Id) -> Option<&Aside> {
    account
        .aside
        .as_ref()
        .filter(|aside| aside.conversation == conversation)
}

impl ConversationPane {
    pub(super) fn reply_in_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = crate::store::state(cx);
        let Some(account) = super::account_in(&state, self.account) else {
            return;
        };
        let Some(AsideKind::Thread(thread)) = open_in(account, self.conversation).map(|a| a.kind)
        else {
            return;
        };
        let text = self.thread_field.read(cx).text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let conversation = self.conversation;
        send(
            self.account,
            OrgAction::SendInThread {
                conversation,
                thread,
                text,
            },
            cx,
        );
        self.thread_field
            .update(cx, |field, cx| field.set_text("", window, cx));
    }

    /// A thread's composer, where this person may say something.
    fn thread_composer(
        &self,
        account: &Account,
        conversation: &Conversation,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let may = account.policy.flag(keys::MESSAGES_THREADS)
            && conversation.membership == Membership::Joined
            && blocked(account, conversation).is_none();
        may.then(|| {
            div()
                .flex_none()
                .flex()
                .items_end()
                .gap(Space::Tight.px(window, cx))
                .p(Space::Tight.px(window, cx))
                .child(div().flex_1().min_w_0().child(self.thread_field.clone()))
                .child(
                    Button::new("send-in-thread", "Reply")
                        .variant(Variant::Primary)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.reply_in_thread(window, cx)),
                        ),
                )
        })
    }

    pub(super) fn aside(
        &self,
        account: &Account,
        conversation: &Conversation,
        aside: &Aside,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, c) = (account.id, conversation.id);
        let pins = aside.kind == AsideKind::Pins;
        let may_unpin = Rights::of(conversation).pin;
        let title = if pins { "Pinned messages" } else { "Thread" };
        let rows: Vec<_> = (0..aside.messages.len())
            .map(|at| {
                let message = &aside.messages[at];
                let (key, seq) = (message.key, message.seq);
                let jump = (seq != 0).then(|| {
                    Button::new(
                        SharedString::from(format!("jump-{:?}", key.0)),
                        "Show in conversation",
                    )
                    .variant(Variant::Ghost)
                    .on_click(move |_, _, cx| {
                        // In a narrow window the panel is over the conversation.
                        send(id, OrgAction::CloseAside, cx);
                        show_message(id, c, seq, cx);
                    })
                });
                let unpin = (pins && may_unpin).then(|| {
                    let action = OrgAction::Pin {
                        conversation: c,
                        message: key,
                        pinned: false,
                    };
                    Button::new(SharedString::from(format!("unpin-{:?}", key.0)), "Unpin")
                        .variant(Variant::Ghost)
                        .on_click(move |_, _, cx| send(id, action.clone(), cx))
                });
                div()
                    .child(self.message(account, conversation, &aside.messages, at, window, cx))
                    .child(div().flex().flex_wrap().children(jump).children(unpin))
            })
            .collect();
        let empty = rows.is_empty().then(|| {
            Text::muted(if pins {
                "Nothing is pinned that can be read here."
            } else {
                "Nothing of this thread can be read here."
            })
        });
        let composer = (!pins)
            .then(|| self.thread_composer(account, conversation, window, cx))
            .flatten();
        div()
            .id("aside")
            .h_full()
            .w(px(WIDTH))
            .flex_none()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(cx.theme().colors.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().child(section_label(title, window, cx)))
                    .child(
                        Button::new("close-aside", "Close")
                            .variant(Variant::Ghost)
                            .on_click(move |_, _, cx| send(id, OrgAction::CloseAside, cx)),
                    ),
            )
            .child(
                div()
                    .id("aside-messages")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows)
                    .children(empty),
            )
            .children(composer)
    }
}
