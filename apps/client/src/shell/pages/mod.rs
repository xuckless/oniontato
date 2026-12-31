//! The org's pages that aren't conversations, and this app's settings.

mod app_settings;
mod devices;
mod invites;
mod linking;
mod org_settings;
mod people;
mod profile;
mod reports;

use std::sync::Arc;

use oniontato_client_core::{
    AccountId, Action,
    action::OrgAction,
    state::{Account, Member, Role},
};
use oniontato_ui_kit::{page_header, text::date};
use parallax::{
    gpui::Task,
    prelude::*,
    widgets::{ScrollView, Space, generic::Button},
};
use parallax_system::{Alert, AlertButton, ImageKinds, ImagePick, alert, pick_images};

use crate::store;

pub use app_settings::{AppSettingsPage, device_name_field};
pub use devices::DevicesPage;
pub use invites::InvitesPage;
#[cfg(test)]
pub use linking::picture;
pub use linking::{LinkingPage, progress as link_progress};
pub use org_settings::OrgSettingsPage;
pub use people::PeoplePage;
pub use profile::ProfilePage;
pub use reports::ReportsPage;

/// Lowest first, so a role's place here is `role as usize`.
const ROLES: [(Role, &str); 5] = [
    (Role::Guest, "Guest"),
    (Role::Member, "Member"),
    (Role::Moderator, "Moderator"),
    (Role::Admin, "Admin"),
    (Role::Owner, "Owner"),
];

fn role_name(role: Role) -> &'static str {
    ROLES[role as usize].1
}

fn account(id: AccountId, cx: &App) -> Option<Arc<Account>> {
    store::state(cx)
        .accounts
        .iter()
        .find(|account| account.id == id)
        .cloned()
}

fn my_role(account: &Account) -> Role {
    account
        .members
        .get(&account.me)
        .map_or(Role::Guest, |me| me.role)
}

/// Takes back what a waiting device asked for.
pub fn withdraw_button(account: AccountId) -> Button {
    explained_button(
        "withdraw-request",
        "Withdraw request",
        "Withdraw your request?".into(),
        "This org is removed from this computer.",
        account,
        OrgAction::WithdrawRequest,
    )
}

/// A member's role, their custom one, and when a guest's time is over.
fn standing(account: &Account, member: &Member) -> String {
    let custom = account
        .custom_roles
        .iter()
        .find(|role| Some(role.id) == member.custom_role);
    let until = member
        .leaves_at
        .map(|at| format!("access ends {}", date(at)));
    [
        Some(role_name(member.role).to_owned()),
        custom.map(|role| role.name.clone()),
        until,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// Redraws the page after every new state.
fn follow<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> Subscription {
    store::observe(window, cx, |_: &mut V, _, cx| cx.notify())
}

/// A header over a scrolling column.
fn page(
    title: impl Into<SharedString>,
    body: Vec<AnyElement>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(page_header(title, window, cx))
        .child(
            ScrollView::new("page").flex_1().min_h_0().child(
                div()
                    .flex()
                    .flex_col()
                    .gap(Space::Related.px(window, cx))
                    .p(Space::Group.px(window, cx))
                    .children(body),
            ),
        )
        .into_any_element()
}

/// The bytes of the picture the person chooses; `None` when they choose none.
fn pick_picture(
    window: &mut Window,
    cx: &mut App,
) -> Task<Result<Option<Vec<u8>>, parallax_system::Error>> {
    let picked = pick_images(window, cx, ImagePick::new(ImageKinds::Images));
    cx.spawn(async move |cx| {
        // Closing the picker without a choice gives no files.
        let Some(file) = picked.await?.into_iter().next() else {
            return Ok(None);
        };
        cx.update(|cx| file.read(cx)).await.map(Some)
    })
}

/// A button that asks the org to do something.
pub fn action_button(
    id: impl Into<ElementId>,
    label: &'static str,
    account: AccountId,
    action: OrgAction,
) -> Button {
    Button::new(id, label)
        .on_click(move |_, _, cx| store::send(Action::Org(account, action.clone()), cx))
}

/// The same, after the person said yes: for what can't be taken back.
pub fn confirmed_button(
    id: impl Into<ElementId>,
    label: &'static str,
    question: String,
    account: AccountId,
    action: OrgAction,
) -> Button {
    let detail = "This can't be undone.";
    explained_button(id, label, question, detail, account, action)
}

/// The same, with more said of what it does and doesn't.
pub fn explained_button(
    id: impl Into<ElementId>,
    label: &'static str,
    question: String,
    detail: &'static str,
    account: AccountId,
    action: OrgAction,
) -> Button {
    Button::new(id, label).on_click(move |_, window, cx| {
        let answer = alert(
            window,
            cx,
            Alert::new(question.clone())
                .message(detail)
                .button(AlertButton::cancel("Cancel"))
                .button(AlertButton::destructive(label)),
        );
        let action = action.clone();
        cx.spawn(async move |cx| {
            if let Ok(Some(1)) = answer.await {
                cx.update(|cx| store::send(Action::Org(account, action), cx));
            }
        })
        .detach();
    })
}
