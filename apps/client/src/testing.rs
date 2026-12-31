//! The app in a headless window: tests set the state, act on what is on screen by its accessible name and read
//! back the actions that would have gone to the core.

use std::time::Duration;

use oniontato_client_core::{Action, AppState};
use oniontato_ui_kit::theme;
use parallax::{
    gpui::{
        Modifiers, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext,
        VisualTestContext,
        accesskit::{Node, Role as A11yRole},
        point,
    },
    prelude::*,
    test::{
        TestWindowExt as _,
        snapshot::{begin_frame, texts},
    },
};

use crate::{app::Main, conversation, shell, store};

pub const WIDE: f32 = 1100.;
pub const NARROW: f32 = 500.;

/// One thing a person does, for tables of them.
pub enum Step {
    Click(&'static str),
    RightClick(&'static str),
    Type(&'static str),
    Press(&'static str),
    /// Turns the wheel over the thing so named: positive goes to older.
    Wheel(&'static str, f32),
    /// The topmost so named: in a dialog.
    Over(&'static str),
}

pub struct Screen {
    pub cx: VisualTestContext,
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
    cx.update(|cx| {
        cx.set_app_identity("test.oniontato", "Oniontato");
        parallax::widgets::init(cx);
        parallax_command_palette::init(cx);
        theme::install(cx);
        shell::init(cx);
        conversation::init(cx);
        store::show(state, cx);
    });
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| view(window, cx));
        Root::new(view, window, cx)
    });
    let mut screen = Screen { cx: cx.clone() };
    screen.cx.update(|window, _| window.activate_window());
    screen.cx.simulate_resize(size(px(width), px(800.)));
    screen.cx.simulate_a11y_activation();
    screen.draw();
    screen
}

impl Screen {
    /// Half a second of frames: springs move by the frames they are drawn in.
    pub fn draw(&mut self) {
        self.frames(30);
    }

    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.cx.advance_clock(Duration::from_millis(16));
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                // Parallax 0.12 never drops the last frame's recorded text by itself.
                begin_frame(window);
                window.render_frame(cx);
            });
        }
    }

    /// Makes the window tall enough for the longest page, the org settings, to show whole.
    pub fn tall(&mut self) {
        self.cx.simulate_resize(size(px(WIDE), px(6000.)));
        // Two frames, not `draw`: time passing would let a toast expire in the middle of a test.
        self.frames(2);
    }

    pub fn close(mut self) {
        self.cx.update(|window, _| window.remove_window());
        self.cx.run_until_parked();
    }

    pub fn show(&mut self, state: AppState) {
        self.cx.update(|_, cx| store::show(state, cx));
        self.frames(2);
    }

    pub fn nodes(&mut self) -> Vec<Node> {
        let update = self.cx.a11y_tree_updates().pop().expect("a tree update");
        update.nodes.into_iter().map(|(_, node)| node).collect()
    }

    /// Every accessible name and every drawn text on screen.
    pub fn words(&mut self) -> Vec<String> {
        let mut words: Vec<String> = self
            .nodes()
            .iter()
            .flat_map(|node| [node.label().or(node.value()), node.description()])
            .flatten()
            .map(str::to_owned)
            .collect();
        // What a field holds, beside its name.
        words.extend(
            self.nodes()
                .iter()
                .filter_map(|node| node.value().map(str::to_owned)),
        );
        let drawn = self.cx.update(|window, _| texts(window));
        words.extend(drawn.iter().map(|text| text.text().to_owned()));
        words
    }

    pub fn says(&mut self, part: &str) -> bool {
        self.words().iter().any(|word| word.contains(part))
    }

    /// Where the first thing named `name` is: a control before the text inside it, else the drawn text.
    pub fn at(&mut self, name: &str) -> Point<Pixels> {
        let nodes = self.nodes();
        let named = |node: &&Node| node.label().or(node.value()).map(str::trim) == Some(name);
        let found = nodes
            .iter()
            .filter(named)
            .find(|node| !matches!(node.role(), A11yRole::Label | A11yRole::TextRun))
            .or_else(|| nodes.iter().find(named));
        if let Some(bounds) = found.and_then(Node::bounds) {
            return self.centre(bounds.x0, bounds.y0, bounds.x1, bounds.y1);
        }
        let drawn = self.cx.update(|window, _| texts(window));
        match drawn.iter().find(|text| text.text().trim() == name) {
            Some(text) => text.bounds().center(),
            None => panic!("nothing named {name:?} on screen: {:#?}", self.words()),
        }
    }

    /// The middle of a node's box, which is in device pixels.
    fn centre(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) -> Point<Pixels> {
        let scale = self.cx.update(|window, _| window.scale_factor()) as f64;
        point(
            px(((x0 + x1) / 2. / scale) as f32),
            px(((y0 + y1) / 2. / scale) as f32),
        )
    }

    fn click_bounds(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        let at = self.centre(x0, y0, x1, y1);
        self.cx.simulate_click(at, Modifiers::default());
        self.draw();
    }

    pub fn click(&mut self, name: &str) {
        let at = self.at(name);
        self.cx.simulate_click(at, Modifiers::default());
        self.draw();
    }

    pub fn right_click(&mut self, name: &str) {
        let at = self.at(name);
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        self.draw();
    }

    /// Turns the wheel over the thing named `name`; a positive distance goes towards the start.
    pub fn wheel(&mut self, name: &str, by: f32) {
        let position = self.at(name);
        self.wheel_at(position, by);
    }

    pub fn wheel_at(&mut self, position: Point<Pixels>, by: f32) {
        self.cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(by))),
            ..Default::default()
        });
        self.draw();
    }

    pub fn press(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.draw();
    }

    pub fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.draw();
    }

    /// Clicks the last thing named `name`: what lies over the rest, such as a dialog and its buttons.
    pub fn click_over(&mut self, name: &str) {
        let asked = self
            .nodes()
            .iter()
            .rfind(|node| node.label() == Some(name))
            .and_then(Node::bounds);
        let Some(bounds) = asked else {
            panic!("nothing named {name:?} on top: {:#?}", self.words());
        };
        self.click_bounds(bounds.x0, bounds.y0, bounds.x1, bounds.y1);
    }

    pub fn act(&mut self, step: &Step) {
        match *step {
            Step::Click(on) => self.click(on),
            Step::RightClick(on) => self.right_click(on),
            Step::Type(text) => self.type_text(text),
            Step::Press(keys) => self.press(keys),
            Step::Over(on) => self.click_over(on),
            Step::Wheel(on, by) => self.wheel(on, by),
        }
    }

    pub fn taken(&mut self) -> Vec<Action> {
        self.cx.update(|_, cx| store::taken(cx))
    }
}
