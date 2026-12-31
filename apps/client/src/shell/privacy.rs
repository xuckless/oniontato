//! For every member: how they are connected to an org, what its server can see and how long it keeps things.

use oniontato_client_core::{AccountId, state::Privacy};
use oniontato_policy::keys;
use oniontato_ui_kit::{note, section_label, text::privacy_panel};
use parallax::{
    prelude::*,
    widgets::{Space, Text, dialog::Modals},
};

use crate::store;

pub fn open(account: AccountId, window: &mut Window, cx: &mut App) {
    let opened = Modals::open(window, cx, move |dialog, _, _| {
        dialog
            .title("Privacy and retention")
            .content(move |_, window, cx| {
                let state = store::state(cx);
                let Some(account) = state.accounts.iter().find(|a| a.id == account) else {
                    return Text::muted("You're no longer in this org.").into_any_element();
                };
                let relayed = state.privacy(account) == Privacy::Private
                    || account.policy.text(keys::CALLS_ROUTE) == "server";
                let mut body = div()
                    .id("privacy")
                    .max_h(rems(24.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(Space::Inline.px(window, cx));
                let keeps = account.keeps;
                let hours = (keeps.backup_hours, keeps.unfinished_upload_hours);
                for (heading, lines) in
                    privacy_panel(&account.address, relayed, &account.policy, hours)
                {
                    body = body
                        .child(section_label(heading, window, cx))
                        .children(lines.into_iter().map(note));
                }
                body.into_any_element()
            })
    });
    if let Err(error) = opened {
        log::error!("cannot open the panel: {error}");
    }
}
