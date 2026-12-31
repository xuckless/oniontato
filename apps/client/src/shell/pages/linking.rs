//! Linking a device: a new one shows a code as a QR and as text; a signed-in one reads it and approves.

use oniontato_client_core::{AccountId, Action, state::Link};
use oniontato_ui_kit::section_label;
use parallax::{
    gpui::{self, Bounds, ClipboardItem, canvas, fill, point},
    prelude::*,
    widgets::{
        Space, Text,
        button::elastic::Variant,
        generic::{Button, TextField},
    },
};
use qrcode::{Color, QrCode};

use super::follow;
use crate::store;

/// The blank border a scanner needs, in modules.
const QUIET: usize = 4;
const QR_SIZE: f32 = 16.;

pub struct LinkingPage {
    account: AccountId,
    /// The pasted code.
    code: SharedString,
    _state: Subscription,
}

impl LinkingPage {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            account,
            code: SharedString::default(),
            _state: follow(window, cx),
        }
    }
}

fn cancel(label: &'static str) -> Button {
    Button::new("cancel-link", label)
        .variant(Variant::Ghost)
        .on_click(|_, _, cx| store::send(Action::CancelLink, cx))
}

impl Render for LinkingPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let account = self.account;
        let body: Vec<AnyElement> = match &store::state(cx).link {
            Link::Showing { code, .. } => {
                let copy = code.clone();
                let mut body = vec![
                    Text::muted("On a signed-in device, open Devices and paste this code.")
                        .into_any_element(),
                ];
                // Black on white in every theme, or cameras won't read it. Text too long for a QR is still shown.
                if let Ok(qr) = QrCode::new(code.as_bytes()) {
                    let (width, colors) = (qr.width(), qr.to_colors());
                    let paint =
                        move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                            window.paint_quad(fill(bounds, gpui::white()));
                            let module = bounds.size.width / (width + 2 * QUIET) as f32;
                            for (at, _) in colors
                                .iter()
                                .enumerate()
                                .filter(|(_, color)| **color == Color::Dark)
                            {
                                let origin = point(
                                    bounds.origin.x + module * (at % width + QUIET) as f32,
                                    bounds.origin.y + module * (at / width + QUIET) as f32,
                                );
                                window.paint_quad(fill(
                                    Bounds::new(origin, size(module, module)),
                                    gpui::black(),
                                ));
                            }
                        };
                    body.push(
                        canvas(|_, _, _| (), paint)
                            .flex_none()
                            .size(rems(QR_SIZE))
                            .into_any_element(),
                    );
                }
                body.extend([
                    Text::mono(code.clone()).into_any_element(),
                    Button::new("copy-code", "Copy code")
                        .on_click(move |_, _, cx| {
                            cx.write_clipboard(
                                parallax::gpui::ClipboardKind::Standard,
                                ClipboardItem::new_string(copy.clone()),
                            )
                        })
                        .into_any_element(),
                    cancel("Cancel").into_any_element(),
                ]);
                body
            }
            Link::Confirm {
                account: asked,
                device_name,
                ..
            } if *asked == account => vec![
                Text::body(format!("Let “{device_name}” into your account?")).into_any_element(),
                Text::muted("Only approve a code you just saw on your own device.")
                    .into_any_element(),
                Button::new("approve-link", "Approve")
                    .on_click(|_, _, cx| store::send(Action::ApproveLink, cx))
                    .into_any_element(),
                cancel("Cancel").into_any_element(),
            ],
            Link::Working => vec![
                Text::muted("Linking…").into_any_element(),
                cancel("Cancel").into_any_element(),
            ],
            Link::Done => vec![
                Text::body("The device is linked.").into_any_element(),
                cancel("OK").into_any_element(),
            ],
            Link::Failed { message } => {
                vec![
                    Text::body(message.clone()).into_any_element(),
                    cancel("Try again").into_any_element(),
                ]
            }
            // A code being confirmed for another org leaves this one free to read.
            Link::Idle | Link::Confirm { .. } => {
                let code = self.code.trim().to_owned();
                vec![
                    TextField::new("link-code", self.code.clone())
                        .label("Code from the new device")
                        .on_change(cx.listener(|this, text: &SharedString, _, cx| {
                            this.code = text.clone();
                            cx.notify();
                        }))
                        .into_any_element(),
                    Button::new("read-code", "Continue")
                        .disabled(code.is_empty())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.code = SharedString::default();
                            store::send(
                                Action::ReadLinkCode {
                                    account,
                                    code: code.clone(),
                                },
                                cx,
                            );
                            cx.notify();
                        }))
                        .into_any_element(),
                ]
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(Space::Related.px(window, cx))
            .child(section_label("Link a device", window, cx))
            .children(body)
    }
}
