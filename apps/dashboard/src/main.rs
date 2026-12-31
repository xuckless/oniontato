//! The server's dashboard: one window and a tray icon over one [`Dashboard`].

// No console window beside the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod api;
mod backups;
mod computer;
mod dashboard;
mod health;
mod leave;
mod letin;
mod live;
mod logbook;
#[cfg(test)]
mod page_tests;
mod pages;
mod server;
mod settings;

use oniontato_ui_kit::theme;
use parallax::{
    gpui::{Bounds, Global, TaskExt as _, TitlebarOptions, WindowBounds},
    prelude::*,
};
use parallax_desktop_app_lifecycle::{
    Error as LifecycleError, SingleInstance, claim_single_instance,
};
use parallax_tray_icon::{Tray, TrayConfig, TrayEvent, TrayImage, TrayMenuItem, show_tray_icon};

use crate::{
    computer::Computer,
    dashboard::{Dashboard, Page},
    leave::{Choice, Ending, Leave},
};

pub const APP_ID: &str = "com.oniontato.dashboard";
pub const NAME: &str = "Oniontato Server";

/// Held for the process's life.
struct Instance(#[allow(dead_code, reason = "dropping it gives up the claim")] SingleInstance);

impl Global for Instance {}

/// Dropping it removes the icon.
struct TrayIcon(#[allow(dead_code, reason = "held to keep the icon")] Tray);

impl Global for TrayIcon {}

fn main() -> Result<(), parallax::Error> {
    let logger = env_logger::Builder::from_default_env().build();
    let level = logger.filter();
    if let Err(error) = parallax::set_logger(Box::new(logger), level) {
        eprintln!("no logging: {error}");
    }
    parallax::run(launch)
}

fn launch(cx: &mut App) {
    parallax::widgets::init(cx);
    theme::install(cx);
    let claim = claim_single_instance(APP_ID, |_, cx| cx.activate(true), cx);
    cx.spawn(async move |cx| {
        match claim.await {
            Ok(instance) => cx.update(|cx| cx.set_global(Instance(instance))),
            Err(LifecycleError::AnotherCopyIsRunning) => return cx.update(|cx| cx.quit()),
            Err(error) => log::warn!("cannot claim to be the only copy: {error}"),
        }
        cx.update(|cx| {
            let dashboard =
                cx.new(|cx| Dashboard::new(dashboard::installed(), Computer::default(), cx));
            // Without a tray there is no way back to a closed window, so closing it quits.
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() && !cx.has_global::<TrayIcon>() {
                    cx.quit();
                }
            })
            .detach();
            tray(dashboard.clone(), None, cx);
            // The icon says the worst of the server's health, so it is made again when that changes.
            let mut said = None;
            cx.observe(&dashboard, move |dashboard, cx| {
                let worst = dashboard.read(cx).health_line();
                if worst != said && cx.has_global::<TrayIcon>() {
                    said.clone_from(&worst);
                    // One at a time: the old one goes first.
                    cx.remove_global::<TrayIcon>();
                    tray(dashboard, worst, cx);
                }
            })
            .detach();
            open_window(dashboard, cx);
        });
    })
    .detach();
}

fn tray(dashboard: Entity<Dashboard>, worst: Option<String>, cx: &mut App) {
    let (side, rgba) = theme::tray_disc();
    let config = TrayConfig {
        image: TrayImage {
            rgba,
            width: side,
            height: side,
            is_template: false,
        },
        tooltip: Some(
            worst
                .as_ref()
                .map_or_else(|| NAME.into(), |worst| format!("{NAME}. {worst}")),
        ),
        // Not every system shows the hover text, so the menu says it too.
        menu: worst
            .into_iter()
            .map(|worst| TrayMenuItem::item("health", worst))
            .chain([
                TrayMenuItem::item("open", "Open dashboard"),
                TrayMenuItem::Separator,
                TrayMenuItem::item("quit", "Quit and stop the server"),
            ])
            .collect(),
    };
    let shown = show_tray_icon(
        config,
        move |event, cx| {
            let TrayEvent::MenuItemChosen { id } = event else {
                return;
            };
            if id == "quit" {
                dashboard.update(cx, |this, cx| this.leave(Choice::Ask(Ending::Quit), cx));
                // Nothing to ask: it is quitting.
                if dashboard.read(cx).leaving == Leave::Stay {
                    return;
                }
            }
            if id == "health" {
                dashboard.update(cx, |this, cx| this.go(Page::Health, cx));
            }
            match cx.windows().is_empty() {
                true => open_window(dashboard.clone(), cx),
                false => cx.activate(true),
            }
        },
        cx,
    );
    cx.spawn(async move |cx| match shown.await {
        Ok(tray) => cx.update(|cx| cx.set_global(TrayIcon(tray))),
        Err(error) => log::warn!("no tray icon: {error}"),
    })
    .detach();
}

fn open_window(dashboard: Entity<Dashboard>, cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(980.), px(700.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some(NAME.into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        if let Some(subscription) = theme::follow(window, cx) {
            subscription.detach();
        }
        cx.new(|cx| Root::new(dashboard, window, cx))
    })
    .detach_and_log_err(cx);
    cx.activate(true);
}
