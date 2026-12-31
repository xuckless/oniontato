//! What is set for this app on this device, and leaving orgs.

use oniontato_client_core::{
    AccountId, Action,
    action::OrgAction,
    state::{LocalSettings, Privacy},
};
use oniontato_policy::keys;
use oniontato_ui_kit::{section_label, text::DELETE_ACCOUNT};
use parallax::{
    gpui::Entity,
    prelude::*,
    widgets::{
        Space, Text,
        generic::{Button, Switch, TextField},
    },
};

use super::{confirmed_button, explained_button, follow, page};
use crate::{shell::PinForm, store};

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
    _state: Subscription,
}

impl AppSettingsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            device_name: None,
            pin: cx.new(|cx| PinForm::new(window, cx)),
            _state: follow(window, cx),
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
        body.push(device_name_field(
            &self.device_name,
            |this: &mut Self, v| this.device_name = Some(v),
            cx,
        ));
        body.push(section_label("App lock", window, cx).into_any_element());
        body.push(self.pin.clone().into_any_element());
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
