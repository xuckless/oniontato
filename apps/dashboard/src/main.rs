//! The server's dashboard: one window and a tray icon over one [`Dashboard`].

mod api;
mod computer;
mod dashboard;
mod letin;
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

use crate::{computer::Computer, dashboard::Dashboard};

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
            tray(dashboard.clone(), cx);
            open_window(dashboard, cx);
        });
    })
    .detach();
}

fn tray(dashboard: Entity<Dashboard>, cx: &mut App) {
    // A potato-coloured disc.
    const SIDE: u32 = 32;
    let [_, red, green, blue] = theme::POTATO.to_be_bytes();
    let rgba = (0..SIDE * SIDE)
        .flat_map(|at| {
            let (x, y) = ((at % SIDE) as i32 * 2 - 31, (at / SIDE) as i32 * 2 - 31);
            [
                red,
                green,
                blue,
                if x * x + y * y <= 31 * 31 { 255 } else { 0 },
            ]
        })
        .collect();
    let config = TrayConfig {
        image: TrayImage {
            rgba,
            width: SIDE,
            height: SIDE,
            is_template: false,
        },
        tooltip: Some(NAME.into()),
        menu: vec![
            TrayMenuItem::item("open", "Open dashboard"),
            TrayMenuItem::Separator,
            TrayMenuItem::item("quit", "Quit and stop the server"),
        ],
    };
    let shown = show_tray_icon(
        config,
        move |event, cx| match event {
            TrayEvent::MenuItemChosen { id } if id == "quit" => cx.quit(),
            TrayEvent::MenuItemChosen { .. } => match cx.windows().is_empty() {
                true => open_window(dashboard.clone(), cx),
                false => cx.activate(true),
            },
            _ => {}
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
