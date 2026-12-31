// No console window beside the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(test)]
mod action_tests;
mod app;
#[cfg(test)]
mod app_tests;
mod background;
mod call;
mod conversation;
#[cfg(test)]
mod everyday_tests;
#[cfg(test)]
mod form_tests;
#[cfg(test)]
mod keyboard_tests;
#[cfg(test)]
mod lock_tests;
mod shell;
mod store;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod timeline_tests;

fn main() -> Result<(), parallax::Error> {
    let logger = env_logger::Builder::new()
        .filter_level(log::LevelFilter::Error)
        // libwebrtc calls it an error each time one of the computer's network cards can't reach an address, which in
        // a call is many times over and means nothing. `RUST_LOG=libwebrtc=info` shows its lines.
        .filter_module("libwebrtc", log::LevelFilter::Off)
        .parse_default_env()
        .build();
    let level = logger.filter();
    if let Err(error) = parallax::set_logger(Box::new(logger), level) {
        eprintln!("no logging: {error}");
    }
    parallax::run(app::launch)
}
