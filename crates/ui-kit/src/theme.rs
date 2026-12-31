//! Oniontato's colours on Parallax's neutral theme. The only file that names a colour.

use parallax::{
    gpui::{App, Hsla, Subscription, Window, rgb},
    platform::behaviour::{Behaviour, device_behaviour},
    widgets::{Appearance, Sizing, Theme, theme_tokens::ColorTokens},
};

/// Onion violet.
pub const SEED: u32 = 0x7A4E9C;
/// Potato.
pub const POTATO: u32 = 0xE3B26C;

/// Potato, for mention counts and other highlights.
pub fn potato() -> Hsla {
    rgb(POTATO).into()
}

/// The icon the apps show in the system tray, a potato-coloured disc: its side in pixels, and RGBA.
pub fn tray_disc() -> (u32, Vec<u8>) {
    const SIDE: u32 = 32;
    let [_, red, green, blue] = POTATO.to_be_bytes();
    let rgba = (0..SIDE * SIDE)
        .flat_map(|at| {
            let (x, y) = ((at % SIDE) as i32 * 2 - 31, (at / SIDE) as i32 * 2 - 31);
            let alpha = if x * x + y * y <= 31 * 31 { 255 } else { 0 };
            [red, green, blue, alpha]
        })
        .collect();
    (SIDE, rgba)
}

/// Text on [`potato`].
pub fn on_potato() -> Hsla {
    rgb(0x2a1a05).into()
}

/// Recolours the roles that carry the brand.
fn brand(colors: &mut ColorTokens, appearance: Appearance) {
    let (primary, hover, active, on_primary, accent, on_accent) = match appearance {
        Appearance::Light => (SEED, 0x6B428B, 0x5C3779, 0xFFFFFF, 0xF0E7F6, 0x3D2352),
        Appearance::Dark => (0xC3A0DE, 0xCFB1E6, 0xB18CCF, 0x27103A, 0x3A2B47, 0xF2E8F9),
    };
    colors.primary = rgb(primary).into();
    colors.primary_hover = rgb(hover).into();
    colors.primary_active = rgb(active).into();
    colors.primary_foreground = rgb(on_primary).into();
    colors.accent = rgb(accent).into();
    colors.accent_foreground = rgb(on_accent).into();
    colors.ring = rgb(primary).into();
    colors.selection = Hsla {
        a: 0.3,
        ..rgb(primary).into()
    };
}

/// The app's theme in `appearance`, sized by `sizing`.
pub fn theme(appearance: Appearance, behaviour: &Behaviour, sizing: &Sizing) -> Theme {
    let mut theme = Theme::neutral_sized(appearance, behaviour, sizing);
    brand(&mut theme.colors, appearance);
    theme
}

/// Sets the light theme at once, for tests and before the first window, and binds the shared widgets' keys.
pub fn install(cx: &mut App) {
    crate::widgets::bind_choice_keys(cx);
    match device_behaviour() {
        Ok(behaviour) => theme(Appearance::Light, &behaviour, &Sizing::of(&behaviour)).set(cx),
        Err(error) => log::error!("no behaviour row, so no theme: {error}"),
    }
}

/// Follows the OS's light or dark and contrast settings for as long as the subscription lives.
pub fn follow(window: &mut Window, cx: &mut App) -> Option<Subscription> {
    match device_behaviour() {
        Ok(behaviour) => Some(Theme::sync_window_and_contrast(
            window,
            cx,
            behaviour,
            move |appearance, sizing| theme(appearance, &behaviour, &sizing),
        )),
        Err(error) => {
            log::error!("no behaviour row, so the theme does not follow the OS: {error}");
            None
        }
    }
}
