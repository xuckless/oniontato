//! Joining an org by invite, and linking this device to an account or approving another.

use oniontato_client_core::{
    Action,
    state::{AppState, Join, Link},
};
use oniontato_ui_kit::text::clock;
use parallax::{
    gpui::{ClipboardItem, black, white},
    prelude::*,
    widgets::{
        Heading, Space, Spinner, Text,
        button::elastic::Variant,
        generic::{Button, TextField},
    },
};
use qrcode::{Color, QrCode};

use crate::store;

/// What has been typed; everything else is in the store.
#[derive(Default)]
pub struct Welcome {
    link: SharedString,
    username: SharedString,
    display_name: SharedString,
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

    /// The linking in progress, else the joining.
    fn step(&self, state: &AppState, cx: &mut Context<Self>) -> (&'static str, Vec<AnyElement>) {
        let cancel_link =
            || button("Cancel", Variant::Ghost, Action::CancelLink).into_any_element();
        let cancel_join =
            || button("Cancel", Variant::Ghost, Action::CancelJoin).into_any_element();
        let waiting = || Spinner::new("waiting").into_any_element();
        match (&state.link, &state.join) {
            (Link::Showing { code, expires_at }, _) => {
                let text = code.clone();
                // Black on white whatever the theme: scanners expect it.
                let picture = match QrCode::new(code) {
                    Ok(picture) => div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .p(rems(1.))
                        .bg(white())
                        .children(picture.to_colors().chunks(picture.width()).map(|line| {
                            div().flex().children(line.iter().map(|cell| {
                                div()
                                    .size(rems(0.25))
                                    .when(*cell == Color::Dark, |d| d.bg(black()))
                            }))
                        }))
                        .into_any_element(),
                    Err(_) => Text::muted("This code is too long for a picture; copy it instead.")
                        .into_any_element(),
                };
                (
                    "Link this device",
                    vec![
                        Text::muted("On a device that is signed in, open Devices and scan or paste this code.").into_any_element(),
                        picture,
                        Text::mono(code.clone()).into_any_element(),
                        Text::caption(format!("Valid until {} UTC", clock(*expires_at))).into_any_element(),
                        Button::new("copy", "Copy code")
                            .on_click(move |_, _, cx| cx.write_clipboard(parallax::gpui::ClipboardKind::Standard, ClipboardItem::new_string(text.clone())))
                            .into_any_element(),
                        cancel_link(),
                    ],
                )
            }
            (Link::Confirm { device_name, .. }, _) => (
                "Approve this device?",
                vec![
                    Text::body(format!(
                        "{device_name} will be able to read new messages as you."
                    ))
                    .into_any_element(),
                    button("Approve", Variant::Primary, Action::ApproveLink).into_any_element(),
                    cancel_link(),
                ],
            ),
            (Link::Working, _) => ("Linking…", vec![waiting(), cancel_link()]),
            (Link::Done, _) => (
                "Device linked",
                vec![button("Done", Variant::Primary, Action::CancelLink).into_any_element()],
            ),
            (Link::Failed { message }, _) => (
                "Linking failed",
                vec![
                    Text::body(message.clone()).into_any_element(),
                    button("Back", Variant::Primary, Action::CancelLink).into_any_element(),
                ],
            ),
            (Link::Idle, Join::Idle) => {
                let link = self.link.trim().to_owned();
                (
                    "Join an org",
                    vec![
                        Text::muted("Paste an invite link from someone in the org.")
                            .into_any_element(),
                        self.field("Invite link", &self.link, |this, v| this.link = v, cx)
                            .into_any_element(),
                        button(
                            "Open invite",
                            Variant::Primary,
                            Action::OpenInvite { link: link.clone() },
                        )
                        .disabled(link.is_empty())
                        .into_any_element(),
                        button(
                            "Link to my account",
                            Variant::Ghost,
                            Action::StartLink {
                                invite: link.clone(),
                                session_only: false,
                            },
                        )
                        .disabled(link.is_empty())
                        .into_any_element(),
                    ],
                )
            }
            (
                Link::Idle,
                Join::Preview {
                    link,
                    org_name,
                    address,
                    rules,
                    welcome,
                    waits,
                    problem,
                },
            ) => {
                let (username, display_name) = (
                    self.username.trim().to_owned(),
                    self.display_name.trim().to_owned(),
                );
                let join = Action::Join {
                    link: link.clone(),
                    username: username.clone(),
                    display_name: display_name.clone(),
                    rules: rules.clone(),
                    session_only: false,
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
                .map(|text| Text::body(text.to_owned()).into_any_element());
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
                            button(label, Variant::Primary, join)
                                .disabled(username.is_empty() || display_name.is_empty())
                                .into_any_element(),
                            cancel_join(),
                        ])
                        .collect(),
                )
            }
            (Link::Idle, Join::Working) => ("Joining…", vec![waiting(), cancel_join()]),
            (Link::Idle, Join::Failed { message }) => (
                "Could not join",
                vec![
                    Text::body(message.clone()).into_any_element(),
                    button("Back", Variant::Primary, Action::CancelJoin).into_any_element(),
                ],
            ),
        }
    }
}

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, parts) = self.step(&store::state(cx), cx);
        div().id("welcome").size_full().overflow_y_scroll().child(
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
        )
    }
}
