//! The app in a headless window: tests set the state, act on what is on screen and read back the actions that would
//! have gone to the core.

use oniontato_client_core::{Action, AppState};
use oniontato_ui_kit::testing;
pub use oniontato_ui_kit::testing::{Screen, Step, WIDE};
use parallax::{gpui::TestAppContext, prelude::*};

use crate::{app::Main, conversation, shell, store};

pub const NARROW: f32 = 500.;

/// What a test does to the core's side of a screen.
pub trait Core {
    fn show(&mut self, state: AppState);
    fn taken(&mut self) -> Vec<Action>;
}

impl Core for Screen {
    fn show(&mut self, state: AppState) {
        self.cx.update(|_, cx| store::show(state, cx));
        self.frames(2);
    }

    fn taken(&mut self) -> Vec<Action> {
        self.cx.update(|_, cx| store::taken(cx))
    }
}

/// What an app does at start-up, without the core, the keychain or the system's services.
pub fn open(cx: &mut TestAppContext, state: AppState, width: f32) -> Screen {
    open_view(cx, state, width, Main::new)
}

/// A window of its own for `view`.
pub fn open_view<V: Render + 'static>(
    cx: &mut TestAppContext,
    state: AppState,
    width: f32,
    view: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> Screen {
    let start = |cx: &mut App| {
        cx.set_app_identity("test.oniontato", "Oniontato");
        parallax_command_palette::init(cx);
        shell::init(cx);
        conversation::init(cx);
        store::show(state, cx);
    };
    testing::open(cx, width, start, view)
}
