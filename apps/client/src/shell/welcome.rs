//! Joining an org by invite, and linking this device to an account.

use super::pages::{device_name_field, link_progress};
use crate::store;
use oniontato_client_core::{
    Action,
    state::{AppState, Join, Route},
};
use oniontato_ui_kit::{note, text::SESSION_ONLY};
use parallax::{
    prelude::*,
    widgets::{
        Heading, Space, Spinner, Text,
        button::elastic::Variant,
        generic::{Button, Switch, TextField},
    },
};

/// What has been typed; everything else is in the store.
#[derive(Default)]
pub struct Welcome {
    link: SharedString,
    username: SharedString,
    display_name: SharedString,
    device_name: Option<SharedString>,
    /// Keep nothing of the account on this computer.
    session_only: bool,
}

fn button(label: &'static str, variant: Variant, action: Action) -> Button {
    Button::new(label, label)
        .variant(variant)
        .on_click(move |_, _, cx| store::send(action.clone(), cx))
}

impl Welcome {
    fn field(
        &self,
        label: &'static str,
        value: &SharedString,
        set: fn(&mut Self, SharedString),
        cx: &mut Context<Self>,
    ) -> TextField {
        TextField::new(label, value.clone())
            .label(label)
            .on_change(cx.listener(move |this, text: &SharedString, _, cx| {
                set(this, text.clone());
                cx.notify();
            }))
    }

    /// What other devices will call this one, asked before there is an account to name.
    fn device_name(&self, cx: &mut Context<Self>) -> AnyElement {
        device_name_field(
            &self.device_name,
            |this: &mut Self, v| this.device_name = Some(v),
            cx,
        )
    }

    /// The choice to keep nothing on this computer, with what that costs.
    fn keeping(&self, cx: &mut Context<Self>) -> [AnyElement; 2] {
        [
            Switch::new("session-only", self.session_only)
                .label("Keep nothing on this computer")
                .on_change(cx.listener(|this, on: &bool, _, cx| {
                    this.session_only = *on;
                    cx.notify();
                }))
                .into_any_element(),
            note(SESSION_ONLY).into_any_element(),
        ]
    }

    /// The linking in progress, else the joining.
    fn step(&self, state: &AppState, cx: &mut Context<Self>) -> (&'static str, Vec<AnyElement>) {
        if let Some(linking) = link_progress(&state.link) {
            return linking;
        }
        let cancel_join =
            || button("Cancel", Variant::Ghost, Action::CancelJoin).into_any_element();
        let waiting = || Spinner::new("waiting").into_any_element();
        match &state.join {
            Join::Idle => {
                let link = self.link.trim().to_owned();
                let mut parts = vec![
                    note("Paste an invite link from someone in the org. To add this device to your account, paste the org's link from your other device's Devices page.")
                        .into_any_element(),
                    self.field("Invite link", &self.link, |this, v| this.link = v, cx)
                        .into_any_element(),
                    self.device_name(cx),
                    button(
                        "Open invite",
                        Variant::Primary,
                        Action::OpenInvite { link: link.clone() },
                    )
                    .disabled(link.is_empty())
                    .into_any_element(),
                ];
                parts.extend(self.keeping(cx));
                parts.push(
                    button(
                        "Use a recovery kit",
                        Variant::Ghost,
                        Action::Go(Route::AppSettings),
                    )
                    .into_any_element(),
                );
                parts.push(
                    button(
                        "Link to my account",
                        Variant::Ghost,
                        Action::StartLink {
                            invite: link.clone(),
                            session_only: self.session_only,
                        },
                    )
                    .disabled(link.is_empty())
                    .into_any_element(),
                );
                ("Join an org", parts)
            }
            Join::Preview {
                link,
                org_name,
                address,
                rules,
                welcome,
                waits,
                problem,
            } => {
                let (username, display_name) = (
                    self.username.trim().to_owned(),
                    self.display_name.trim().to_owned(),
                );
                let join = Action::Join {
                    link: link.clone(),
                    username: username.clone(),
                    display_name: display_name.clone(),
                    rules: rules.clone(),
                    session_only: self.session_only,
                };
                let label = if rules.is_empty() {
                    "Join"
                } else {
                    "Accept the rules and join"
                };
                let waits = waits.then_some("An admin has to let you in after you ask.");
                let said = [
                    problem.as_deref(),
                    Some(welcome.as_str()),
                    Some(rules.as_str()),
                    waits,
                ]
                .into_iter()
                .flatten()
                .filter(|text| !text.is_empty())
                .map(|text| note(text.to_owned()).into_any_element());
                (
                    "Join this org",
                    [Text::body(format!("{org_name} at {address}")).into_any_element()]
                        .into_iter()
                        .chain(said)
                        .chain([
                            self.field("Username", &self.username, |this, v| this.username = v, cx)
                                .into_any_element(),
                            self.field(
                                "Display name",
                                &self.display_name,
                                |this, v| this.display_name = v,
                                cx,
                            )
                            .into_any_element(),
                            self.device_name(cx),
                        ])
                        .chain(self.keeping(cx))
                        .chain([
                            button(label, Variant::Primary, join)
                                .disabled(username.is_empty() || display_name.is_empty())
                                .into_any_element(),
                            cancel_join(),
                        ])
                        .collect(),
                )
            }
            Join::Working => ("Joining…", vec![waiting(), cancel_join()]),
            Join::Failed { message } => (
                "Could not join",
                vec![
                    note(message.clone()).into_any_element(),
                    button("Back", Variant::Primary, Action::CancelJoin).into_any_element(),
                ],
            ),
        }
    }
}

/// A titled column in the middle of the window, which scrolls.
pub fn centred(title: &'static str, parts: Vec<AnyElement>, window: &Window, cx: &App) -> Div {
    div().size_full().child(
        div().id("centred").size_full().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .mx_auto()
                .max_w(rems(24.))
                .gap(Space::Group.px(window, cx))
                .p(Space::Section.px(window, cx))
                .child(Heading::h2(title))
                .children(parts),
        ),
    )
}

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, parts) = self.step(&store::state(cx), cx);
        centred(title, parts, window, cx)
    }
}
