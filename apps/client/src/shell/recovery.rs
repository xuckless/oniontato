//! The recovery kit on screen: making one, using one, and the bar that offers it and says when one was used.

use std::path::PathBuf;

use oniontato_client_core::{
    AccountId, Action,
    action::OrgAction,
    state::{Account, AppState, Connection, KitDue, KitOrg, KitStep, OrgPage, Secret},
};
use oniontato_ui_kit::{
    note, section_label,
    text::{KIT, KIT_DEVICES, KIT_HOLDER, KIT_STOLEN, date},
};
use parallax::{
    TestTextExt as _,
    gpui::PathPromptOptions,
    prelude::*,
    widgets::{
        Space, Text,
        button::elastic::Variant,
        generic::{Button, Switch, TextField},
    },
};
use parallax_system::{Alert, AlertButton, alert};

use super::Run;
use crate::store;

/// What has been typed and chosen; everything else is in the store.
pub struct KitPanel {
    /// Whether the form for using a kit is open.
    using: bool,
    path: Option<PathBuf>,
    code: SharedString,
    /// The groups of the new code, typed back.
    groups: [SharedString; 2],
    sign_out_others: bool,
    _state: Subscription,
}

fn button(label: &'static str, variant: Variant, action: Action) -> Button {
    Button::new(label, label)
        .variant(variant)
        .on_click(move |_, _, cx| store::send(action.clone(), cx))
}

fn row(children: Vec<AnyElement>, window: &Window, cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(Space::Related.px(window, cx))
        .children(children)
        .into_any_element()
}

/// How an account that a kit brought back is doing.
fn standing(connection: &Connection) -> String {
    match connection {
        Connection::Online => "Signed in".to_owned(),
        Connection::Connecting => "Signing in…".to_owned(),
        Connection::Offline => "Can't be reached now; it is tried again".to_owned(),
        Connection::Waiting => "Waiting for an admin to let this device in".to_owned(),
        Connection::Refused { message } => message.clone(),
    }
}

/// The person's other devices in one org, each with a way out.
fn devices(account: &Account, window: &Window, cx: &App) -> impl Iterator<Item = AnyElement> {
    let id = account.id;
    let others = account.devices.iter().filter(|device| !device.current);
    others.map(move |device| {
        let revoke = OrgAction::RevokeDevice(device.id.clone());
        let kit = if device.recovery {
            " · came with a recovery kit"
        } else {
            ""
        };
        let words = format!("{} · added {}{kit}", device.name, date(device.created_at));
        row(
            vec![
                div()
                    .flex_1()
                    .min_w_0()
                    .child(note(words))
                    .into_any_element(),
                Button::new(
                    SharedString::from(format!("sign-out-{:?}-{:?}", id.0, device.id)),
                    "Sign out that device",
                )
                .variant(Variant::Secondary)
                .on_click(move |_, _, cx| store::send(Action::Org(id, revoke.clone()), cx))
                .into_any_element(),
            ],
            window,
            cx,
        )
    })
}

impl KitPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            using: false,
            path: None,
            code: SharedString::default(),
            groups: Default::default(),
            sign_out_others: false,
            _state: store::observe(window, cx, |this: &mut Self, _, cx| {
                // Nothing typed for one kit stays for the next.
                if store::state(cx).kit_step != KitStep::Idle {
                    (this.using, this.path, this.code) = Default::default();
                } else {
                    this.groups = Default::default();
                    this.sign_out_others = false;
                }
                cx.notify();
            }),
        }
    }

    fn choose(cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            starting_directory: None,
            prompt: None,
        });
        cx.spawn(async move |this, cx| match picked.await {
            Ok(Ok(Some(paths))) => {
                // The panel may be gone.
                let _ = this.update(cx, |this, cx| {
                    this.path = paths.into_iter().next();
                    cx.notify();
                });
            }
            // Cancelled.
            Ok(Ok(None)) | Err(_) => {}
            Ok(Err(error)) => log::warn!("cannot ask which file: {error}"),
        })
        .detach();
    }

    fn save(typed: [SharedString; 2], cx: &mut App) {
        let folder = dirs::document_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        let asked = cx.prompt_for_new_path(&folder, Some("oniontato-recovery.kit"));
        cx.spawn(async move |cx| match asked.await {
            Ok(Ok(Some(path))) => cx.update(|cx| {
                let typed = typed.map(|group| Secret::from(group.as_ref()));
                store::send(Action::SaveKit { typed, path }, cx);
            }),
            Ok(Ok(None)) | Err(_) => {}
            Ok(Err(error)) => log::warn!("cannot ask where to save: {error}"),
        })
        .detach();
    }

    /// Restores, after a last question when the other devices are to go.
    fn restore(&self, window: &mut Window, cx: &mut App) {
        let sign_out_others = self.sign_out_others;
        let restore = Action::Restore { sign_out_others };
        if !sign_out_others {
            return store::send(restore, cx);
        }
        let answer = alert(
            window,
            cx,
            Alert::new("Sign out all your other devices?")
                .message(
                    "Every other device of these accounts is signed out. This can't be undone.",
                )
                .button(AlertButton::cancel("Cancel"))
                .button(AlertButton::destructive("Sign them out")),
        );
        cx.spawn(async move |cx| {
            if let Ok(Some(1)) = answer.await {
                cx.update(|cx| store::send(restore, cx));
            }
        })
        .detach();
    }

    fn start(&self, state: &AppState, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut parts = vec![
            section_label("Recovery kit", window, cx).into_any_element(),
            note(KIT).into_any_element(),
            note(KIT_HOLDER).into_any_element(),
            note(KIT_STOLEN).into_any_element(),
        ];
        let mut buttons = Vec::new();
        if state.accounts.iter().any(|a| !a.session_only) {
            buttons.push(
                button("Make a recovery kit", Variant::Secondary, Action::MakeKit)
                    .into_any_element(),
            );
        }
        buttons.push(
            Button::new("use-kit", "Use a recovery kit")
                .variant(Variant::Ghost)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.using = !this.using;
                    cx.notify();
                }))
                .into_any_element(),
        );
        parts.push(row(buttons, window, cx));
        if !self.using {
            return parts;
        }
        let open = self.path.clone().map(|path| Action::OpenKit {
            path,
            code: Secret::from(self.code.as_ref()),
        });
        parts.extend([
            Button::new("choose-kit", "Choose the file")
                .variant(Variant::Secondary)
                .on_click(cx.listener(|_, _, _, cx| Self::choose(cx)))
                .into_any_element(),
            note(match &self.path {
                Some(path) => path.display().to_string(),
                None => "No file chosen.".to_owned(),
            })
            .into_any_element(),
            TextField::new("kit-code", self.code.clone())
                .label("The kit's code")
                .on_change(cx.listener(|this, text: &SharedString, _, cx| {
                    this.code = text.clone();
                    cx.notify();
                }))
                .into_any_element(),
            Button::new("open-kit", "Open the kit")
                .disabled(open.is_none() || self.code.trim().is_empty())
                .on_click(move |_, _, cx| {
                    if let Some(open) = open.clone() {
                        store::send(open, cx);
                    }
                })
                .into_any_element(),
        ]);
        parts
    }

    fn showing(
        &self,
        code: &Secret,
        ask: [usize; 2],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts = vec![
            section_label("Your recovery code", window, cx).into_any_element(),
            note("Write it down. It is shown only now, and the app keeps no copy of it.")
                .into_any_element(),
            Text::mono(code.expose().to_owned())
                .test_text(code.expose().to_owned())
                .into_any_element(),
            note(KIT).into_any_element(),
            note(KIT_HOLDER).into_any_element(),
            note(KIT_STOLEN).into_any_element(),
        ];
        for (slot, label) in [(0, "First group asked for"), (1, "Second group asked for")] {
            parts.push(
                note(format!("Type group {} of the code.", ask[slot] + 1)).into_any_element(),
            );
            parts.push(
                TextField::new(label, self.groups[slot].clone())
                    .label(label)
                    .on_change(cx.listener(move |this, text: &SharedString, _, cx| {
                        this.groups[slot] = text.clone();
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        let typed = self.groups.clone();
        parts.push(row(
            vec![
                Button::new("save-kit", "Save the file")
                    .disabled(typed.iter().any(|group| group.trim().is_empty()))
                    .on_click(move |_, _, cx| Self::save(typed.clone(), cx))
                    .into_any_element(),
                button("Cancel", Variant::Ghost, Action::CloseKit).into_any_element(),
            ],
            window,
            cx,
        ));
        parts
    }

    fn opened(&self, orgs: &[KitOrg], window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut parts = vec![section_label("In this kit", window, cx).into_any_element()];
        parts.extend(orgs.iter().map(|org| {
            let here = if org.already {
                " · already on this computer"
            } else {
                ""
            };
            let words = format!("{} as @{}{here}", org.name, org.username);
            Text::body(words.clone())
                .test_text(words)
                .into_any_element()
        }));
        parts.extend([
            note("This computer signs in to each as a new device. Messages from before can't be read on it.")
                .into_any_element(),
            Switch::new("sign-out-others", self.sign_out_others)
                .label("Sign out all my other devices: they are lost or stolen")
                .on_change(cx.listener(|this, on: &bool, _, cx| {
                    this.sign_out_others = *on;
                    cx.notify();
                }))
                .into_any_element(),
            row(
                vec![
                    Button::new("restore", "Bring them back")
                        .disabled(orgs.iter().all(|org| org.already))
                        .on_click(cx.listener(|this, _, window, cx| this.restore(window, cx)))
                        .into_any_element(),
                    button("Cancel", Variant::Ghost, Action::CloseKit).into_any_element(),
                ],
                window,
                cx,
            ),
        ]);
        parts
    }

    fn restored(
        state: &AppState,
        accounts: &[AccountId],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts = vec![note(KIT_DEVICES).into_any_element()];
        for account in state.accounts.iter().filter(|a| accounts.contains(&a.id)) {
            parts.push(section_label(account.org_name.clone(), window, cx).into_any_element());
            parts.push(note(standing(&account.connection)).into_any_element());
            if matches!(account.connection, Connection::Refused { .. }) {
                parts.push(
                    note("If it has no room for another device, use the kit again and choose to sign your others out.")
                        .into_any_element(),
                );
            }
            parts.extend(devices(account, window, cx));
        }
        parts.push(note(KIT_STOLEN).into_any_element());
        parts.push(button("Done", Variant::Primary, Action::CloseKit).into_any_element());
        parts
    }
}

impl Render for KitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = store::state(cx);
        let parts = match &state.kit_step {
            KitStep::Idle => self.start(&state, window, cx),
            KitStep::Showing { code, ask } => self.showing(code, *ask, window, cx),
            KitStep::Opened { orgs } => self.opened(orgs, window, cx),
            KitStep::Restored { accounts } => Self::restored(&state, accounts, window, cx),
        };
        div()
            .flex()
            .flex_col()
            .gap(Space::Related.px(window, cx))
            .children(parts)
    }
}

/// The offer or reminder to make a kit: the words, and what can be done.
fn due(due: KitDue) -> (&'static str, Vec<(&'static str, Action)>) {
    let make = ("Make a kit", Action::MakeKit);
    match due {
        KitDue::Offer => (
            "Make a recovery kit, so that a lost computer doesn't mean a lost account?",
            vec![
                make,
                ("Later", Action::PostponeKit),
                ("Never", Action::RefuseKit),
            ],
        ),
        KitDue::Remind => (
            "You have no recovery kit yet.",
            vec![make, ("Don't remind me", Action::RefuseKit)],
        ),
        KitDue::OutOfDate => (
            "Your recovery kit doesn't bring back every org you are in.",
            vec![("Make a new kit", Action::MakeKit)],
        ),
    }
}

/// What stands over everything while it is so: the kit offer, and uses of the kit on an account here.
pub fn kit_bar(state: &AppState, window: &Window, cx: &App) -> Vec<AnyElement> {
    let mut bars: Vec<AnyElement> = Vec::new();
    for account in &state.accounts {
        let id = account.id;
        bars.extend(account.recoveries.iter().map(|warning| {
            let said = match warning.pending {
                true => "Someone asks to sign in as you with your recovery kit",
                false => "Someone signed in as you with your recovery kit",
            };
            let words = format!(
                "{said}: {} in {}, {}. If that wasn't you, remove that device, then ask an admin to suspend your \
                 account: the kit still opens it.",
                warning.device_name,
                account.org_name,
                date(warning.at)
            );
            let open = Run::open(id, OrgPage::Devices);
            let mine = OrgAction::RecoveryWasMine {
                device: warning.device_id.clone(),
                at: warning.at,
            };
            let mut parts = vec![
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Text::body(words.clone()).test_text(words))
                        .into_any_element(),
                    Button::new(
                        SharedString::from(format!("recovery-{:?}-{:?}", id.0, warning.device_id)),
                        "See my devices",
                    )
                    .on_click(move |_, window, cx| open.invoke(window, cx))
                    .into_any_element(),
            ];
            // One that waits is let in or not by an admin: there is nothing to have done yet.
            if !warning.pending {
                parts.push(
                    Button::new(
                        SharedString::from(format!("mine-{:?}-{:?}", id.0, warning.device_id)),
                        "This was me",
                    )
                    .variant(Variant::Ghost)
                    .on_click(move |_, _, cx| store::send(Action::Org(id, mine.clone()), cx))
                    .into_any_element(),
                );
            }
            row(parts, window, cx)
        }));
    }
    if let Some(what) = state.kit_due() {
        let (words, actions) = due(what);
        let mut parts = vec![
            div()
                .flex_1()
                .min_w_0()
                .child(note(words))
                .into_any_element(),
        ];
        parts.extend(
            actions
                .into_iter()
                .map(|(label, action)| button(label, Variant::Ghost, action).into_any_element()),
        );
        bars.push(row(parts, window, cx));
    }
    bars
}
