//! Linking a device: a new one shows a code as a QR and as text; a signed-in one reads it and approves.

use oniontato_client_core::{AccountId, Action, state::Link};
use oniontato_ui_kit::{note, section_label, text::clock};
use parallax::{
    gpui::{self, Bounds, ClipboardItem, canvas, fill, point},
    prelude::*,
    widgets::{
        Space, Spinner, Text,
        button::elastic::Variant,
        generic::{Button, TextField},
    },
};
use qrcode::{Color, EcLevel, QrCode};

use super::follow;
use crate::store;

/// The blank border a scanner needs, in modules.
const QUIET: usize = 4;
/// The code holds a post-quantum key, so the picture has many modules and needs the room.
const QR_SIZE: f32 = 24.;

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

/// The code as a QR picture, black on white in every theme or cameras won't read it. `None` if it is too long for one.
fn picture(code: &str) -> Option<AnyElement> {
    // The lowest correction level: a screen isn't scratched, and fewer modules scan better.
    let qr = QrCode::with_error_correction_level(code.as_bytes(), EcLevel::L).ok()?;
    let (width, colors) = (qr.width(), qr.to_colors());
    let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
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
    Some(
        canvas(|_, _, _| (), paint)
            .flex_none()
            .size(rems(QR_SIZE))
            .into_any_element(),
    )
}

/// What a linking under way shows, on the new device and on the signed-in one. `None` while there is nothing to
/// show but a start.
pub fn progress(link: &Link) -> Option<(&'static str, Vec<AnyElement>)> {
    Some(match link {
        Link::Showing { code, expires_at } => {
            let copy = code.clone();
            let mut body = vec![
                note("On a signed-in device, open Devices and scan or paste this code.")
                    .into_any_element(),
            ];
            body.extend(picture(code));
            body.extend([
                Text::mono(code.clone()).into_any_element(),
                note(format!("Valid until {}", clock(*expires_at))).into_any_element(),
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
            ("Link this device", body)
        }
        Link::Working => (
            "Linking…",
            vec![
                Spinner::new("linking").into_any_element(),
                cancel("Cancel").into_any_element(),
            ],
        ),
        Link::Done => (
            "Device linked",
            vec![
                note("The device is linked.").into_any_element(),
                cancel("OK").into_any_element(),
            ],
        ),
        Link::Failed { message } => (
            "Linking failed",
            vec![
                note(message.clone()).into_any_element(),
                cancel("Try again").into_any_element(),
            ],
        ),
        Link::Idle | Link::Confirm { .. } => return None,
    })
}

impl Render for LinkingPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let account = self.account;
        let link = store::state(cx).link.clone();
        let body: Vec<AnyElement> = match (progress(&link), &link) {
            (Some((_, body)), _) => body,
            (
                None,
                Link::Confirm {
                    account: asked,
                    device_name,
                    ..
                },
            ) if *asked == account => vec![
                note(format!("Let “{device_name}” into your account?")).into_any_element(),
                note("It will be able to read new messages as you. Only approve a code you just saw on your own device.")
                    .into_any_element(),
                Button::new("approve-link", "Approve")
                    .on_click(|_, _, cx| store::send(Action::ApproveLink, cx))
                    .into_any_element(),
                cancel("Cancel").into_any_element(),
            ],
            // A code being confirmed for another org leaves this one free to read.
            _ => {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_code_fits_a_picture() {
        // The longest the crypto tests allow a code to be.
        for (name, length, shown) in [("a code", 2000, true), ("far too long", 4000, false)] {
            assert_eq!(picture(&"a".repeat(length)).is_some(), shown, "{name}");
        }
    }
}
