//! Cmd/Ctrl+K: every conversation, person and command of every org, filtered by typing.

use std::rc::Rc;

use oniontato_client_core::{
    action::OrgAction,
    state::{OrgPage, Route},
};
use parallax::{
    gpui::{App, AppContext as _, Window},
    widgets::dialog::Modals,
};
use parallax_command_palette::{Command, CommandItem, CommandState};

use super::{Run, commands};
use crate::store;

pub fn open(window: &mut Window, cx: &mut App) {
    let state = store::state(cx);
    let mut entries: Vec<(String, Run)> = vec![
        ("Join an org".into(), Run::Go(Route::Welcome)),
        ("Settings".into(), Run::Go(Route::AppSettings)),
    ];
    for account in state.accounts.iter().filter(|a| !state.needs_pin(a)) {
        let (id, org) = (account.id, &account.org_name);
        entries.extend(account.conversations.iter().map(|c| {
            (
                format!("{} · {org}", c.title),
                Run::open(id, OrgPage::Conversation(c.id)),
            )
        }));
        entries.extend(
            account
                .members
                .values()
                .filter(|m| m.id != account.me && !m.suspended)
                .map(|m| {
                    (
                        format!("Message {} (@{}) · {org}", m.display_name, m.username),
                        Run::Do(id, OrgAction::OpenDirect(m.id)),
                    )
                }),
        );
        entries.extend(commands(account).map(|(label, run)| (format!("{label} · {org}"), run)));
    }
    let entries = Rc::new(entries);
    let palette = cx.new(|cx| CommandState::new(window, cx));
    let opened = Modals::open(window, cx, move |dialog, _, _| {
        let (entries, palette) = (entries.clone(), palette.clone());
        dialog.title("Go to").content(move |_, _, _| {
            Command::new(&palette)
                .placeholder("Search conversations, people and commands")
                .items(
                    entries
                        .iter()
                        .map(|(label, _)| CommandItem::new().label(label.clone())),
                )
                .on_confirm(move |path, window, cx| {
                    if let Err(error) = Modals::close(window, cx) {
                        log::warn!("cannot close the palette: {error}");
                    }
                    if let Some((_, run)) = entries.get(path.row) {
                        run.invoke(window, cx);
                    }
                })
        })
    });
    if let Err(error) = opened {
        log::error!("cannot open the palette: {error}");
    }
}
