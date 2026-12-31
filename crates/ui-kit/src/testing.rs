//! An app in a headless window: tests act on what is on screen by its accessible name.

use std::time::Duration;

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

use crate::theme;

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
    /// Answers the system's question of where to save.
    Save(&'static str),
    /// Answers the system's question of which file to open.
    Pick(&'static str),
}

pub struct Screen {
    pub cx: VisualTestContext,
}

/// A window of its own for `view`, after `start` has done what the app does before it opens one.
pub fn open<V: Render + 'static>(
    cx: &mut TestAppContext,
    width: f32,
    start: impl FnOnce(&mut App),
    view: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> Screen {
    cx.update(|cx| {
        parallax::widgets::init(cx);
        theme::install(cx);
        start(cx);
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

    pub fn frames(&mut self, count: usize) {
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
        // Windows and macOS ask in a dialog of their own, which is not drawn in the window.
        let asked = self.cx.platform().pending_prompt();
        words.extend(asked.into_iter().flat_map(|(said, more)| [said, more]));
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

    /// Chooses `name`, a button of the system's dialog if one is asking, and draws nothing after: for what closes
    /// the window.
    pub fn press_on(&mut self, name: &str) {
        if self.cx.platform().has_pending_prompt() {
            self.cx.platform().simulate_prompt_answer(name);
        } else {
            let at = self.at(name);
            self.cx.simulate_click(at, Modifiers::default());
        }
        self.cx.run_until_parked();
    }

    pub fn click(&mut self, name: &str) {
        self.press_on(name);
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
        if self.cx.platform().has_pending_prompt() {
            return self.click(name);
        }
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
            Step::Save(path) => {
                self.cx
                    .platform()
                    .simulate_new_path_selection(|_| Some(path.into()));
                self.draw();
            }
            Step::Pick(path) => {
                self.cx
                    .platform()
                    .simulate_path_prompt_response(|_| Some(vec![path.into()]));
                self.draw();
            }
        }
    }
}
