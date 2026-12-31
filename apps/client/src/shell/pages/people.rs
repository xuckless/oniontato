//! Everyone in the org.

use oniontato_client_core::{
    AccountId,
    state::{OrgPage, Trust},
};
use oniontato_ui_kit::{avatar, empty_state, row};
use parallax::{
    gpui::Role,
    prelude::*,
    widgets::{AvatarSize, Text, generic::TextField},
};

use super::{account, follow, page, role_name};
use crate::shell::Run;

pub struct PeoplePage {
    account: AccountId,
    query: SharedString,
    _state: Subscription,
}

impl PeoplePage {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            account,
            query: SharedString::default(),
            _state: follow(window, cx),
        }
    }
}

impl Render for PeoplePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(account) = account(self.account, cx) else {
            return empty_state(
                "People",
                "This org is no longer on this device.",
                window,
                cx,
            )
            .into_any_element();
        };
        let query = self.query.to_lowercase();
        let mut body = vec![
            TextField::search("people-search", self.query.clone())
                .placeholder("Search by name or username")
                .on_change(cx.listener(|this, text: &SharedString, _, cx| {
                    this.query = text.clone();
                    cx.notify();
                }))
                .into_any_element(),
        ];
        body.extend(
            account
                .members
                .values()
                .filter(|m| {
                    m.username.contains(&query) || m.display_name.to_lowercase().contains(&query)
                })
                .map(|member| {
                    let run = Run::open(account.id, OrgPage::Profile(member.id));
                    let note = match (member.suspended, member.trust) {
                        (true, _) => "Suspended",
                        (false, Trust::KeyChanged) => "Key changed",
                        (false, Trust::Verified) => "Verified",
                        (false, Trust::Unverified) => "",
                    };
                    row(
                        SharedString::from(format!("p-{:?}", member.id.0)),
                        false,
                        window,
                        cx,
                    )
                    .role(Role::Button)
                    .aria_label(member.display_name.clone())
                    .on_click(move |_, window, cx| run.invoke(window, cx))
                    .child(avatar(
                        &member.display_name,
                        member.avatar.as_ref(),
                        AvatarSize::Small,
                        Some(member.online),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .child(Text::body(member.display_name.clone())),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .child(Text::caption(format!("@{}", member.username))),
                            ),
                    )
                    .child(Text::caption(note))
                    .child(Text::caption(role_name(member.role)))
                    .into_any_element()
                }),
        );
        if body.len() == 1 {
            let words = if query.is_empty() {
                "No people yet"
            } else {
                "Nothing found"
            };
            body.push(Text::muted(words).into_any_element());
        }
        page("People", body, window, cx)
    }
}
