//! Reports, for those the org sends them to: what was said about which message, a way to it, and closing.

use oniontato_client_core::{AccountId, Action, action::OrgAction, state::Account};
use oniontato_ui_kit::{
    empty_state, note,
    text::{REPORT_WORD, date},
};
use parallax::{
    prelude::*,
    widgets::{Space, Text, button::elastic::Variant, generic::Button},
};

use super::{account, action_button, follow, page};
use crate::{conversation::show_message, store};

pub struct ReportsPage {
    account: AccountId,
    _state: Subscription,
}

impl ReportsPage {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        store::send(Action::Org(account, OrgAction::LoadReports), cx);
        Self {
            account,
            _state: follow(window, cx),
        }
    }
}

fn name(account: &Account, user: oniontato_client_core::Id) -> &str {
    account
        .members
        .get(&user)
        .map_or("Someone", |m| m.display_name.as_str())
}

impl Render for ReportsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(account) = account(self.account, cx) else {
            return empty_state(
                "Reports",
                "This org is no longer on this device.",
                window,
                cx,
            )
            .into_any_element();
        };
        let id = account.id;
        let mut body: Vec<AnyElement> = account
            .reports
            .iter()
            .map(|report| {
                // Only a conversation this person is in can be gone to.
                let conversation = account
                    .conversations
                    .iter()
                    .find(|c| c.id == report.conversation);
                let place = conversation.map_or("a conversation you aren't in", |c| &c.title);
                let jump = conversation.map(|_| {
                    let (conversation, seq) = (report.conversation, report.seq);
                    Button::new(
                        SharedString::from(format!("show-{:?}", report.id.0)),
                        "Show message",
                    )
                    .variant(Variant::Secondary)
                    .on_click(move |_, _, cx| show_message(id, conversation, seq, cx))
                });
                let word = conversation
                    .is_none_or(|c| !c.server_readable)
                    .then(|| note(REPORT_WORD));
                let said = (!report.text.is_empty())
                    .then(|| note(format!("The message: {}", report.text)));
                div()
                    .flex()
                    .flex_col()
                    .gap(Space::Inline.px(window, cx))
                    .child(note(format!(
                        "{} reported a message by {} in {place} on {}",
                        name(&account, report.reporter),
                        name(&account, report.author),
                        date(report.created_at),
                    )))
                    .child(note(format!("Reason: {}", report.reason)))
                    .children(said)
                    .children(word)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(Space::Related.px(window, cx))
                            .children(jump)
                            .child(action_button(
                                SharedString::from(format!("close-{:?}", report.id.0)),
                                "Close report",
                                id,
                                OrgAction::CloseReport(report.id),
                            )),
                    )
                    .into_any_element()
            })
            .collect();
        if body.is_empty() {
            body.push(Text::muted("No open reports.").into_any_element());
        }
        page("Reports", body, window, cx)
    }
}
