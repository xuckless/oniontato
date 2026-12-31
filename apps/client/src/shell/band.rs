//! The org band: one icon for each org, "+" to join, and the app's settings.

use oniontato_client_core::{
    Action,
    state::{AppState, Lock, OrgPage, Route},
};
use oniontato_ui_kit::{avatar, count_badge, row};
use parallax::{
    gpui::Role,
    prelude::*,
    widgets::{AvatarSize, Space, Text},
};

use super::Run;
use crate::store;

const WIDTH: f32 = 64.;

pub fn band(state: &AppState, window: &Window, cx: &App) -> Stateful<Div> {
    let chosen = |id| matches!(&state.route, Route::Org { account, .. } if *account == id);
    let button = |id: SharedString, label: SharedString, selected, run: Run| {
        row(id, selected, window, cx)
            .flex_col()
            .justify_center()
            .role(Role::Button)
            .aria_label(label)
            .on_click(move |_, window, cx| run.invoke(window, cx))
    };
    div()
        .id("band")
        .flex()
        .flex_col()
        .flex_none()
        .w(px(WIDTH))
        .h_full()
        .overflow_y_scroll()
        .gap(Space::Tight.px(window, cx))
        .p(Space::Tight.px(window, cx))
        .border_r_1()
        .border_color(cx.theme().colors.border)
        .children(state.accounts.iter().map(|account| {
            // Nothing of an org is counted while it asks for a PIN there is none of.
            let shown = match state.needs_pin(account) {
                true => &[][..],
                false => &account.conversations[..],
            };
            let unread = shown.iter().filter(|c| !c.muted).map(|c| c.unread).sum();
            let mentions: u32 = shown.iter().map(|c| c.mentions).sum();
            let badge = match mentions {
                0 => count_badge(unread, false, cx),
                _ => count_badge(mentions, true, cx),
            };
            button(
                format!("org-{:?}", account.id.0).into(),
                account.org_name.clone().into(),
                chosen(account.id),
                Run::open(account.id, OrgPage::Home),
            )
            .child(avatar(
                &account.org_name,
                account.org_icon.as_ref(),
                AvatarSize::Medium,
                None,
            ))
            .children(badge)
        }))
        .child(
            button(
                "join".into(),
                "Join an org".into(),
                state.route == Route::Welcome,
                Run::Go(Route::Welcome),
            )
            .child(Text::body("+")),
        )
        .child(div().flex_1())
        .children((state.lock == Lock::Open).then(|| {
            row("lock", false, window, cx)
                .flex_col()
                .justify_center()
                .role(Role::Button)
                .aria_label("Lock")
                .on_click(|_, _, cx| store::send(Action::Lock, cx))
                .child(Text::body("🔒"))
        }))
        .child(
            button(
                "app-settings".into(),
                "Settings".into(),
                state.route == Route::AppSettings,
                Run::Go(Route::AppSettings),
            )
            .child(Text::body("⚙")),
        )
}
