//! The app in a headless window: tests set the state, act on what is on screen by its accessible name and read
//! back the actions that would have gone to the core.

use std::time::Duration;

use oniontato_client_core::{Action, AppState};
use oniontato_ui_kit::theme;
use parallax::{
    gpui::{
        Modifiers, TestAppContext, VisualTestContext,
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

pub struct Screen {
    pub cx: VisualTestContext,
}

/// What an app does at start-up, without the core, the keychain or the system's services.
pub fn open(cx: &mut TestAppContext, state: AppState, width: f32) -> Screen {
    cx.update(|cx| {
        parallax::widgets::init(cx);
        parallax_command_palette::init(cx);
        theme::install(cx);
        shell::init(cx);
        conversation::init(cx);
        store::show(state, cx);
    });
    let (_, cx) = cx.add_window_view(|window, cx| {
        let main = cx.new(|cx| Main::new(window, cx));
        Root::new(main, window, cx)
    });
    let mut screen = Screen { cx: cx.clone() };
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

    pub fn show(&mut self, state: AppState) {
        self.cx.update(|_, cx| store::show(state, cx));
        self.frames(2);
    }

    fn nodes(&mut self) -> Vec<Node> {
        let update = self.cx.a11y_tree_updates().pop().expect("a tree update");
        update.nodes.into_iter().map(|(_, node)| node).collect()
    }

    /// Every accessible name and every drawn text on screen.
    pub fn words(&mut self) -> Vec<String> {
        let mut words: Vec<String> = self
            .nodes()
            .iter()
            .filter_map(|node| node.label().or(node.value()).map(str::to_owned))
            .collect();
        let drawn = self.cx.update(|window, _| texts(window));
        words.extend(drawn.iter().map(|text| text.text().to_owned()));
        words
    }

    pub fn says(&mut self, part: &str) -> bool {
        self.words().iter().any(|word| word.contains(part))
    }

    /// Clicks the first thing named `name`, preferring a control over the text inside it.
    pub fn click(&mut self, name: &str) {
        let nodes = self.nodes();
        let named = |node: &&Node| node.label().or(node.value()) == Some(name);
        let found = nodes
            .iter()
            .filter(named)
            .find(|node| !matches!(node.role(), A11yRole::Label | A11yRole::TextRun))
            .or_else(|| nodes.iter().find(named));
        let Some(bounds) = found.and_then(Node::bounds) else {
            panic!("nothing named {name:?} on screen: {:#?}", self.words());
        };
        let scale = self.cx.update(|window, _| window.scale_factor()) as f64;
        let at = point(
            px(((bounds.x0 + bounds.x1) / 2. / scale) as f32),
            px(((bounds.y0 + bounds.y1) / 2. / scale) as f32),
        );
        self.cx.simulate_click(at, Modifiers::default());
        self.draw();
    }

    pub fn taken(&mut self) -> Vec<Action> {
        self.cx.update(|_, cx| store::taken(cx))
    }
}
