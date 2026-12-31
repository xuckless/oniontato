//! Running on in the system tray when the window closes, so that messages still arrive, and starting at login.

use parallax::gpui::{App, Global, QuitMode, TaskExt as _, Window};
use parallax_app_storage::Settings;
use parallax_desktop_app_lifecycle::{is_start_at_login, set_start_at_login};
use parallax_system::{Alert, AlertButton, alert};
use parallax_tray_icon::{Tray, TrayConfig, TrayEvent, TrayImage, TrayMenuItem, show_tray_icon};

use oniontato_ui_kit::{text::KEEPS_RUNNING, theme};

use crate::app::{APP_ID, NAME, show_window};

/// The stored note that the person has been told.
const TOLD: &str = "told-background";

/// What closing the window does. Without a tray there is no way back, so it does what the system does: quit, or on a
/// Mac leave the app in the Dock. `Hides`: the person has been told once, or has yet to be.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Closing {
    #[default]
    Quits,
    Hides {
        told: bool,
    },
}

impl Global for Closing {}

/// Where it is noted that the person was told; tests have none, so they write nothing.
struct Notes(Settings);

impl Global for Notes {}

/// Dropping it removes the icon.
struct TrayIcon(#[allow(dead_code, reason = "held to keep the icon")] Tray);

impl Global for TrayIcon {}

/// Whether the app is among what starts at login; there is none until the system has said.
#[derive(Clone, Copy)]
pub struct StartAtLogin(pub bool);

impl Global for StartAtLogin {}

/// Puts the icon in the tray, where the desktop shows one, and learns what is set for the login.
pub fn init(cx: &mut App) {
    match Settings::open(APP_ID) {
        Ok(settings) => cx.set_global(Notes(settings)),
        Err(error) => log::warn!("cannot open the app's settings: {error}"),
    }
    let told = match cx.try_global::<Notes>() {
        Some(Notes(settings)) => settings.get(TOLD, cx),
        None => parallax::gpui::Task::ready(Ok(None)),
    };
    let login = is_start_at_login(NAME, cx);
    cx.spawn(async move |cx| {
        match login.await {
            Ok(on) => cx.update(|cx| cx.set_global(StartAtLogin(on))),
            Err(error) => log::warn!("cannot tell what starts at login: {error}"),
        }
        let told = matches!(told.await, Ok(Some(_)));
        let shown = cx.update(|cx| {
            let (side, rgba) = theme::tray_disc();
            let config = TrayConfig {
                image: TrayImage {
                    rgba,
                    width: side,
                    height: side,
                    is_template: false,
                },
                tooltip: Some(NAME.into()),
                menu: vec![
                    TrayMenuItem::item("open", "Open Oniontato"),
                    TrayMenuItem::Separator,
                    TrayMenuItem::item("quit", "Quit"),
                ],
            };
            show_tray_icon(
                config,
                |event, cx| match event {
                    TrayEvent::MenuItemChosen { id } if id == "quit" => cx.quit(),
                    _ => show_window(cx),
                },
                cx,
            )
        });
        match shown.await {
            Ok(tray) => cx.update(|cx| {
                cx.set_global(TrayIcon(tray));
                cx.set_global(Closing::Hides { told });
                cx.set_quit_mode(QuitMode::Explicit);
            }),
            Err(error) => log::warn!("no tray icon, so closing the window quits: {error}"),
        }
    })
    .detach();
}

/// Says once, on the first closing, that the app keeps running.
pub fn guard(window: &mut Window, cx: &mut App) {
    window.on_window_should_close(cx, |window, cx| {
        if cx.try_global::<Closing>() != Some(&Closing::Hides { told: false }) {
            return true;
        }
        cx.set_global(Closing::Hides { told: true });
        let answer = alert(
            window,
            cx,
            Alert::new("Oniontato keeps running")
                .message(KEEPS_RUNNING)
                .button(AlertButton::new("OK")),
        );
        if let Some(Notes(settings)) = cx.try_global() {
            settings.set(TOLD, "yes", cx).detach_and_log_err(cx);
        }
        window
            .spawn(cx, async move |cx| {
                if let Ok(Some(_)) = answer.await {
                    cx.update(|window, _| window.remove_window()).ok();
                }
            })
            .detach();
        false
    });
}

/// Changes what starts at login, then shows what the system says is so.
pub fn start_at_login(on: bool, cx: &mut App) {
    let set = set_start_at_login(NAME, on, cx);
    cx.spawn(async move |cx| {
        if let Err(error) = set.await {
            log::warn!("cannot change what starts at login: {error}");
        }
        let now = cx.update(|cx| is_start_at_login(NAME, cx));
        if let Ok(on) = now.await {
            cx.update(|cx| cx.set_global(StartAtLogin(on)));
        }
    })
    .detach();
}
