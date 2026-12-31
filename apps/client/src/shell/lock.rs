//! The app lock: one form that sets, changes and removes the PIN and gets the person back in, and the two screens
//! that show nothing but it.

use oniontato_client_core::{Action, state::Lock};
use oniontato_ui_kit::{note, text::PIN_KEEPS};
use parallax::{
    gpui::{Entity, TextInputConfiguration},
    prelude::*,
    widgets::{
        Space,
        button::elastic::Variant,
        generic::Button,
        text_field::{TextField, TextFieldEvent},
    },
};

use crate::store;

/// Every field there can be, by label.
const FIELDS: [&str; 4] = ["PIN", "Current PIN", "New PIN", "New PIN again"];
const UNLOCK: usize = 0;
const CURRENT: usize = 1;
const NEW: usize = 2;
const AGAIN: usize = 3;

/// The fields each state of the lock asks for.
fn fields(lock: Lock) -> &'static [usize] {
    match lock {
        Lock::Off => &[NEW, AGAIN],
        Lock::Open => &[CURRENT, NEW, AGAIN],
        Lock::Locked => &[UNLOCK],
    }
}

pub struct PinForm {
    inputs: [Entity<TextField>; 4],
    _events: Vec<Subscription>,
}

impl PinForm {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let inputs = FIELDS.map(|label| {
            cx.new(|cx| {
                // Drawn masked, and never read out.
                let secret = TextInputConfiguration {
                    secure: true,
                    ..Default::default()
                };
                TextField::new(label, cx).label(label).configuration(secret)
            })
        });
        let events = inputs
            .iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event, window, cx| match event {
                    // Enter does what the first button does.
                    TextFieldEvent::Submit => {
                        let first = this.offered(cx).into_iter().next();
                        if let Some(action) = first.and_then(|(_, action)| action) {
                            this.send(action, window, cx);
                        }
                    }
                    _ => cx.notify(),
                })
            })
            .collect();
        Self {
            inputs,
            _events: events,
        }
    }

    /// The buttons for the lock as it is, each with what it would send if the fields allow it.
    fn offered(&self, cx: &App) -> Vec<(&'static str, Option<Action>)> {
        let [pin, current, new, again] = self
            .inputs
            .each_ref()
            .map(|input| input.read(cx).text().to_owned());
        let chosen = (!new.is_empty() && new == again).then_some(new);
        let set = |old: String| chosen.clone().map(|new| Action::SetPin { old, new });
        let known = (!current.is_empty()).then_some(current.clone());
        match store::state(cx).lock {
            Lock::Off => vec![("Set PIN", set(String::new()))],
            Lock::Open => vec![
                ("Change PIN", known.clone().and_then(set)),
                (
                    "Remove PIN",
                    known.map(|old| Action::SetPin {
                        old,
                        new: String::new(),
                    }),
                ),
                ("Lock now", Some(Action::Lock)),
            ],
            Lock::Locked => vec![(
                "Unlock",
                (!pin.is_empty()).then_some(Action::Unlock { pin }),
            )],
        }
    }

    /// Sends it, and keeps no PIN in the fields.
    fn send(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        for input in &self.inputs {
            input.update(cx, |input, cx| input.set_text("", window, cx));
        }
        store::send(action, cx);
        cx.notify();
    }
}

impl Render for PinForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lock = store::state(cx).lock;
        let new = self.inputs[NEW].read(cx).text();
        let again = self.inputs[AGAIN].read(cx).text();
        let differ = !again.is_empty() && new != again;
        let buttons = self
            .offered(cx)
            .into_iter()
            .enumerate()
            .map(|(at, (label, action))| {
                let variant = match at {
                    0 => Variant::Primary,
                    _ => Variant::Secondary,
                };
                Button::new(label, label)
                    .variant(variant)
                    .disabled(action.is_none())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(action) = action.clone() {
                            this.send(action, window, cx);
                        }
                    }))
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap(Space::Related.px(window, cx))
            .children(fields(lock).iter().map(|&at| self.inputs[at].clone()))
            .children(differ.then(|| note("The two PINs differ.")))
            .children((lock != Lock::Locked).then(|| note(PIN_KEEPS)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(Space::Tight.px(window, cx))
                    .children(buttons),
            )
    }
}
