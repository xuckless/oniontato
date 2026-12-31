//! What is set for this app on this device, and leaving orgs.

use oniontato_client_core::{
    AccountId, Action,
    action::OrgAction,
    state::{LocalSettings, Privacy},
};
use oniontato_policy::keys;
use oniontato_ui_kit::{note, section_label, text::DELETE_ACCOUNT};
use parallax::{
    gpui::Entity,
    prelude::*,
    widgets::{
        Space, Text,
        generic::{Button, Switch, TextField},
    },
};
use parallax_permissions::PermissionAnswer;

use super::{action_button, confirmed_button, explained_button, follow, page};
use crate::{
    background::{StartAtLogin, start_at_login},
    shell::{KitPanel, Permitted, PinForm, learn_permission, plugin_reachable},
    store,
};

/// An on-off setting: id, label, how it reads and how it is written. A new one is a row.
type Toggle = (
    &'static str,
    &'static str,
    fn(&LocalSettings) -> bool,
    fn(&mut LocalSettings, bool),
);

const TOGGLES: [Toggle; 3] = [
    (
        "private",
        "Private mode: calls go through the server, and notifications show no message text",
        |s| s.privacy == Privacy::Private,
        |s, on| {
            s.privacy = if on {
                Privacy::Private
            } else {
                Privacy::Standard
            }
        },
    ),
    (
        "notification-text",
        "Show message text in notifications, where the org allows it",
        |s| s.notifications_show_text,
        |s, on| s.notifications_show_text = on,
    ),
    (
        "read-receipts",
        "Send read receipts",
        |s| s.read_receipts,
        |s, on| s.read_receipts = on,
    ),
];

/// This device's name, saved as it is typed. `typed` is kept by the view so the field never waits for the store.
pub fn device_name_field<V: 'static>(
    typed: &Option<SharedString>,
    keep: fn(&mut V, SharedString),
    cx: &mut Context<V>,
) -> AnyElement {
    let name = typed
        .clone()
        .unwrap_or_else(|| store::state(cx).settings.device_name.clone().into());
    TextField::new("device-name", name)
        .label("This device's name")
        .on_change(cx.listener(move |this, text: &SharedString, _, cx| {
            keep(this, text.clone());
            let settings = LocalSettings {
                device_name: text.to_string(),
                ..store::state(cx).settings.clone()
            };
            store::send(Action::ChangeSettings(settings), cx);
            cx.notify();
        }))
        .into_any_element()
}

/// Asks where to put a copy of what the org's server holds about this account.
fn export_account(account: AccountId, cx: &mut App) {
    let folder = dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_default();
    let asked = cx.prompt_for_new_path(&folder, Some("oniontato-account.pb"));
    cx.spawn(async move |cx| match asked.await {
        Ok(Ok(Some(path))) => cx.update(|cx| {
            store::send(Action::Org(account, OrgAction::ExportAccount(path)), cx);
        }),
        // Cancelled.
        Ok(Ok(None)) | Err(_) => {}
        Ok(Err(error)) => log::warn!("cannot ask where to save: {error}"),
    })
    .detach();
}

pub struct AppSettingsPage {
    /// What is typed; `None` until it is edited, so the field never waits for the store.
    device_name: Option<SharedString>,
    pin: Entity<PinForm>,
    kit: Entity<KitPanel>,
    _state: Subscription,
    _login: Subscription,
    _permitted: [Subscription; 2],
}

/// Said where the system was told not to show this app's notifications.
pub const NOTIFICATIONS_OFF: &str = "The system isn't letting Oniontato notify you. To allow it, open System \
                                     Settings, then Notifications, then Oniontato.";

impl AppSettingsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Read again when the window comes back: the person may have been to the system's settings.
        let read = |window: &mut Window, cx: &mut App| {
            if !plugin_reachable() {
                return;
            }
            let asked = parallax_notifications::permission(window, cx);
            learn_permission(asked, cx);
        };
        read(window, cx);
        Self {
            device_name: None,
            pin: cx.new(|cx| PinForm::new(window, cx)),
            kit: cx.new(|cx| KitPanel::new(window, cx)),
            _state: follow(window, cx),
            _login: cx.observe_global_in::<StartAtLogin>(window, |_, _, cx| cx.notify()),
            _permitted: [
                cx.observe_global_in::<Permitted>(window, |_, _, cx| cx.notify()),
                cx.observe_window_activation(window, move |_, window, cx| read(window, cx)),
            ],
        }
    }
}

impl Render for AppSettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = store::state(cx);
        let settings = &state.settings;
        let mut body: Vec<AnyElement> = TOGGLES
            .into_iter()
            .map(|(id, label, read, write)| {
                let settings = settings.clone();
                Switch::new(id, read(&settings))
                    .label(label)
                    .on_change(move |on, _, cx| {
                        let mut changed = settings.clone();
                        write(&mut changed, *on);
                        store::send(Action::ChangeSettings(changed), cx);
                    })
                    .into_any_element()
            })
            .collect();
        if let Some(Permitted(
            PermissionAnswer::Refused | PermissionAnswer::Blocked | PermissionAnswer::Restricted,
        )) = cx.try_global()
        {
            body.push(note(NOTIFICATIONS_OFF).into_any_element());
        }
        body.push(device_name_field(
            &self.device_name,
            |this: &mut Self, v| this.device_name = Some(v),
            cx,
        ));
        body.push(section_label("App lock", window, cx).into_any_element());
        body.push(self.pin.clone().into_any_element());
        body.push(self.kit.clone().into_any_element());
        let blocked: Vec<_> = state
            .accounts
            .iter()
            .filter(|account| !state.needs_pin(account))
            .flat_map(|account| {
                let people = account.members.values().filter(|m| m.blocked);
                people.map(move |m| (account, m))
            })
            .collect();
        if !blocked.is_empty() {
            body.push(section_label("Blocked people", window, cx).into_any_element());
        }
        body.extend(blocked.into_iter().map(|(account, member)| {
            let unblock = OrgAction::Block {
                member: member.id,
                blocked: false,
            };
            div()
                .flex()
                .items_center()
                .gap(Space::Related.px(window, cx))
                .child(div().flex_1().min_w_0().child(note(format!(
                    "{} (@{}) · {}",
                    member.display_name, member.username, account.org_name
                ))))
                .child(action_button(
                    SharedString::from(format!("unblock-{:?}", member.id.0)),
                    "Unblock",
                    account.id,
                    unblock,
                ))
                .into_any_element()
        }));
        if let Some(&StartAtLogin(on)) = cx.try_global() {
            body.push(
                Switch::new("start-at-login", on)
                    .label("Start Oniontato when you log in to this computer")
                    .on_change(|on, _, cx| start_at_login(*on, cx))
                    .into_any_element(),
            );
        }
        body.push(section_label("Orgs on this device", window, cx).into_any_element());
        if state.accounts.is_empty() {
            body.push(Text::muted("None.").into_any_element());
        }
        body.extend(state.accounts.iter().map(|account| {
            // Offered where the org lets members do it themselves.
            // Nothing of a session-only org may be written to disk.
            let saves = account.policy.flag(keys::RETENTION_MEMBER_EXPORT) && !account.session_only;
            let export = saves.then(|| {
                let id = account.id;
                Button::new(
                    SharedString::from(format!("export-{:?}", id.0)),
                    "Save a copy of my data",
                )
                .on_click(move |_, _, cx| export_account(id, cx))
            });
            let delete = account.policy.flag(keys::RETENTION_MEMBER_DELETE).then(|| {
                explained_button(
                    SharedString::from(format!("delete-{:?}", account.id.0)),
                    "Delete account",
                    format!("Delete your account in {}?", account.org_name),
                    DELETE_ACCOUNT,
                    account.id,
                    OrgAction::DeleteAccount,
                )
            });
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(Space::Related.px(window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Text::body(account.org_name.clone())),
                )
                .child(confirmed_button(
                    SharedString::from(format!("leave-{:?}", account.id.0)),
                    "Sign out",
                    format!("Sign out of {} and delete its data here?", account.org_name),
                    account.id,
                    OrgAction::SignOut,
                ))
                .children(export)
                .children(delete)
                .into_any_element()
        }));
        page("Settings", body, window, cx)
    }
}
