//! What the dashboard asks of the computer it runs on, for the server it keeps. Tests stand in for it.

use std::any::Any;

use parallax::{gpui::Task, prelude::*};
use parallax_desktop_app_lifecycle::set_start_at_login;

use crate::NAME;

/// Keeps the computer from sleeping for as long as it is held.
pub type Awake = Box<dyn Any + Send>;

/// Whether [`Computer::stay_awake`] can do anything on this system.
pub const KEEPS_AWAKE: bool = cfg!(target_os = "linux");

#[derive(Clone, Copy)]
pub struct Computer {
    pub start_at_login: fn(bool, &App) -> Task<Result<(), String>>,
    /// Blocks: ask off the main thread.
    pub stay_awake: fn() -> Result<Awake, String>,
}

impl Default for Computer {
    fn default() -> Self {
        Self {
            start_at_login: |on, cx| {
                let set = set_start_at_login(NAME, on, cx);
                cx.background_executor()
                    .spawn(async move { set.await.map_err(|error| error.to_string()) })
            },
            stay_awake,
        }
    }
}

/// logind holds off sleep for as long as the file it answers with stays open.
#[cfg(target_os = "linux")]
fn stay_awake() -> Result<Awake, String> {
    let ask = || -> zbus::Result<zbus::zvariant::OwnedFd> {
        let reply = zbus::blocking::Connection::system()?.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Inhibit",
            &("sleep", NAME, "The server is running.", "block"),
        )?;
        reply.body().deserialize()
    };
    ask()
        .map(|held| Box::new(held) as Awake)
        .map_err(|error| error.to_string())
}

#[cfg(not(target_os = "linux"))]
fn stay_awake() -> Result<Awake, String> {
    Err("Keeping this computer awake isn't supported on this system.".to_owned())
}
