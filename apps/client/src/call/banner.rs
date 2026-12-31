//! The incoming call, drawn by the shell above everything.

use oniontato_client_core::{Action, action::OrgAction, state::CallPhase};
use parallax::{
    gpui::Role,
    prelude::*,
    widgets::{Space, Text, button::elastic::Variant, generic::Button},
};

use crate::{conversation::CALLS_MAY_FAIL, store};

#[derive(IntoElement)]
pub struct CallBanner;

impl RenderOnce for CallBanner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = store::state(cx);
        let Some(call) = state
            .call
            .as_ref()
            .filter(|call| call.phase == CallPhase::RingingIn)
        else {
            return div().into_any_element();
        };
        let account = state.accounts.iter().find(|a| a.id == call.account);
        if account.is_some_and(|a| state.needs_pin(a)) {
            return div().into_any_element();
        }
        let from = account.and_then(|a| a.conversations.iter().find(|c| c.id == call.conversation));
        let mut words = format!(
            "Incoming {} call · {} · {}",
            if call.video { "video" } else { "voice" },
            from.map_or("Unknown", |c| c.title.as_str()),
            account.map_or("", |a| a.org_name.as_str()),
        );
        if account.is_some_and(|a| a.calls_may_fail) {
            words = format!("{words} · {CALLS_MAY_FAIL}");
        }
        if let Some(until) = super::deadline(call) {
            words = format!("{words} · {until}");
        }
        let id = call.account;
        let answers = [
            (
                "answer",
                "Answer",
                Variant::Primary,
                OrgAction::AnswerCall { video: false },
            ),
            (
                "answer-video",
                "Answer with video",
                Variant::Secondary,
                OrgAction::AnswerCall { video: true },
            ),
            ("decline", "Decline", Variant::Ghost, OrgAction::EndCall),
        ];
        div()
            .id("call-banner")
            .role(Role::Alert)
            .aria_label(words.clone())
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(Space::Related.px(window, cx))
            .p(Space::Related.px(window, cx))
            .bg(cx.theme().colors.accent)
            .text_color(cx.theme().colors.accent_foreground)
            .child(div().flex_1().min_w_0().child(Text::body(words)))
            .children(answers.map(|(key, label, variant, action)| {
                Button::new(key, label)
                    .variant(variant)
                    .on_click(move |_, _, cx| store::send(Action::Org(id, action.clone()), cx))
            }))
            .into_any_element()
    }
}
