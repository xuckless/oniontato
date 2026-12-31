//! The call's own window: everyone's picture as a grid or around whoever speaks, and the controls.

use std::{
    collections::HashMap,
    sync::PoisonError,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use oniontato_client_core::{AccountId, Action, action::OrgAction, state::CallPhase};
use oniontato_media::{Source, VideoFrame, Watch};
use oniontato_ui_kit::{avatar, empty_state, page_header, text::encryption_words, theme};
use parallax::{
    gpui::{
        Bounds, DevicePixels, LiveImage, LiveImageFrame, ObjectFit, Role, Task, TitlebarOptions,
        WindowBounds, WindowHandle, live_image,
    },
    prelude::*,
    widgets::{AvatarSize, Space, Text, button::elastic::Variant, generic::Button},
};

use super::Engine;
use crate::store;

const STRIP_HEIGHT: f32 = 120.;

pub fn open(engine: Engine, cx: &mut App) -> Task<parallax::gpui::Result<WindowHandle<Root>>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(760.), px(520.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Call".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        // Closing the window leaves the call; it goes once the call has.
        window.on_window_should_close(cx, |_: &mut Window, cx: &mut App| {
            let Some(account) = store::state(cx).call.as_ref().map(|call| call.account) else {
                return true;
            };
            store::send(Action::Org(account, OrgAction::EndCall), cx);
            false
        });
        let view = cx.new(|cx| CallWindow::new(engine, window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    })
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Layout {
    #[default]
    Grid,
    Speaker,
}

/// One picture in the call.
struct Tile {
    name: SharedString,
    picture: Option<std::sync::Arc<[u8]>>,
    video: Option<Source>,
    screen: bool,
    own: bool,
    speaking: bool,
    muted: bool,
}

struct CallWindow {
    engine: Engine,
    layout: Layout,
    /// What is being watched; dropping an entry stops it.
    videos: HashMap<Source, (LiveImage, Watch)>,
    _subscriptions: Vec<Subscription>,
    /// Redraws each second, for the call's length.
    _clock: Task<()>,
}

impl CallWindow {
    fn new(engine: Engine, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = vec![store::observe(window, cx, |_: &mut Self, _, cx| {
            cx.notify()
        })];
        subscriptions.extend(theme::follow(window, cx));
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        Self {
            engine,
            layout: Layout::default(),
            videos: HashMap::new(),
            _subscriptions: subscriptions,
            _clock: clock,
        }
    }

    fn tile(&self, index: usize, tile: &Tile, window: &Window, cx: &App) -> Stateful<Div> {
        let theme = cx.theme();
        let video = tile
            .video
            .as_ref()
            .and_then(|source| self.videos.get(source));
        let label = format!(
            "{}{}{}",
            tile.name,
            if tile.screen { " · screen" } else { "" },
            if tile.muted { " · muted" } else { "" },
        );
        div()
            .id(("tile", index))
            .role(Role::Group)
            .aria_label(label.clone())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(theme.radius.md)
            .bg(theme.colors.muted)
            .border_2()
            .border_color(if tile.speaking {
                theme.colors.ring
            } else {
                theme.colors.muted
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .map(|stage| match video {
                        Some((image, _)) => {
                            // A screen must be seen whole; a face may be cropped.
                            let fit = if tile.screen {
                                ObjectFit::Contain
                            } else {
                                ObjectFit::Cover
                            };
                            stage.child(live_image(image).object_fit(fit).size_full())
                        }
                        None => stage.child(avatar(
                            &tile.name,
                            tile.picture.as_ref(),
                            AvatarSize::Large,
                            None,
                        )),
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .px(Space::Related.px(window, cx))
                    .child(Text::caption(label)),
            )
    }
}

impl Render for CallWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = store::state(cx);
        let base = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().colors.background)
            .text_color(cx.theme().colors.foreground);
        let Some(call) = &state.call else {
            return base.child(empty_state("Call ended", "", window, cx));
        };
        let account = state.accounts.iter().find(|a| a.id == call.account);
        let me = account.and_then(|a| a.members.get(&a.me));
        let title = account
            .and_then(|a| a.conversations.iter().find(|c| c.id == call.conversation))
            .map_or_else(|| "Call".to_owned(), |c| c.title.clone());

        let own = |screen: bool, video: Option<Source>| Tile {
            name: "You".into(),
            picture: me.and_then(|m| m.avatar.clone()),
            video,
            screen,
            own: true,
            speaking: false,
            muted: !screen && !call.microphone,
        };
        let mut tiles = vec![own(false, call.camera.then_some(Source::OwnCamera))];
        if call.screen {
            tiles.push(own(true, Some(Source::OwnScreen)));
        }
        for peer in &call.peers {
            let member = account.and_then(|a| a.members.get(&peer.user));
            let tile = |screen: bool, video: Option<Source>| Tile {
                name: member.map_or_else(|| "Someone".into(), |m| m.display_name.clone().into()),
                picture: member.and_then(|m| m.avatar.clone()),
                video,
                screen,
                own: false,
                speaking: !screen && peer.speaking,
                muted: !screen && !peer.microphone,
            };
            tiles.push(tile(
                false,
                peer.camera.then(|| Source::PeerCamera(peer.device.clone())),
            ));
            if peer.screen {
                tiles.push(tile(true, Some(Source::PeerScreen(peer.device.clone()))));
            }
        }
        // Watch exactly the pictures that are shown.
        self.videos
            .retain(|source, _| tiles.iter().any(|tile| tile.video.as_ref() == Some(source)));
        let engine = self
            .engine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|e| e.upgrade());
        let shown = tiles.iter().filter_map(|tile| tile.video.as_ref());
        for (engine, source) in shown.filter_map(|source| Some((engine.as_ref()?, source))) {
            self.videos.entry(source.clone()).or_insert_with(|| {
                let image = LiveImage::new();
                let into = image.clone();
                let show = move |frame: VideoFrame| {
                    let size = size(
                        DevicePixels(frame.width as i32),
                        DevicePixels(frame.height as i32),
                    );
                    match LiveImageFrame::bgra8(size, frame.stride as u32, frame.bytes.to_vec()) {
                        Ok(frame) => into.show(frame),
                        Err(error) => log::warn!("a video frame can't be shown: {error}"),
                    }
                };
                (image, engine.watch(source.clone(), Box::new(show)))
            });
        }

        let status = match &call.phase {
            CallPhase::RingingIn => "Incoming call".to_owned(),
            CallPhase::RingingOut => "Calling…".to_owned(),
            CallPhase::Connecting => "Connecting…".to_owned(),
            CallPhase::Active { since } => {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as i64);
                let seconds = now.saturating_sub(*since).max(0) / 1000;
                format!("{:02}:{:02}", seconds / 60, seconds % 60)
            }
            CallPhase::Failed(message) => message.clone(),
        };

        let gap = Space::Related.px(window, cx);
        let stage = div().flex_1().min_h_0().flex().flex_col().gap(gap).p(gap);
        let stage = match self.layout {
            Layout::Grid => {
                let columns = (1..).find(|c| c * c >= tiles.len()).unwrap_or(1);
                stage.children(tiles.chunks(columns).enumerate().map(|(row, chunk)| {
                    div().flex_1().min_h_0().flex().gap(gap).children(
                        chunk
                            .iter()
                            .enumerate()
                            .map(|(at, tile)| self.tile(row * columns + at, tile, window, cx)),
                    )
                }))
            }
            Layout::Speaker => {
                // A shared screen first, else who speaks, else the first of the others.
                let main = tiles
                    .iter()
                    .position(|t| t.screen && !t.own)
                    .or_else(|| tiles.iter().position(|t| t.speaking))
                    .or_else(|| tiles.iter().position(|t| !t.own))
                    .unwrap_or(0);
                stage
                    .children(tiles.get(main).map(|tile| {
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(self.tile(main, tile, window, cx))
                    }))
                    .child(
                        div()
                            .flex_none()
                            .h(px(STRIP_HEIGHT))
                            .flex()
                            .gap(gap)
                            .children(
                                tiles
                                    .iter()
                                    .enumerate()
                                    .filter(|(at, _)| *at != main)
                                    .map(|(at, tile)| self.tile(at, tile, window, cx)),
                            ),
                    )
            }
        };

        let account: AccountId = call.account;
        let send =
            move |id: &'static str, label: &'static str, variant: Variant, action: OrgAction| {
                Button::new(id, label)
                    .variant(variant)
                    .on_click(move |_, _, cx| store::send(Action::Org(account, action.clone()), cx))
            };
        let row = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .justify_center()
            .gap(Space::Related.px(window, cx))
            .p(Space::Group.px(window, cx));
        // Each switch: whether it is on, its words when on and off, and what asks for the other.
        type Turn = fn(bool) -> OrgAction;
        let switches: [(&str, bool, [&str; 2], Turn); 3] = [
            (
                "microphone",
                call.microphone,
                ["Mute", "Unmute"],
                OrgAction::SetMicrophone,
            ),
            (
                "camera",
                call.camera,
                ["Stop video", "Start video"],
                OrgAction::SetCamera,
            ),
            (
                "screen",
                call.screen,
                ["Stop sharing", "Share screen"],
                OrgAction::SetScreen,
            ),
        ];
        let (other, words) = match self.layout {
            Layout::Grid => (Layout::Speaker, "Speaker view"),
            Layout::Speaker => (Layout::Grid, "Grid view"),
        };
        let this = cx.weak_entity();
        let controls = if matches!(call.phase, CallPhase::Failed(_)) {
            row.child(send("close", "Close", Variant::Primary, OrgAction::EndCall))
        } else {
            row.children(switches.map(|(id, on, [stop, start], ask)| {
                send(
                    id,
                    if on { stop } else { start },
                    Variant::Secondary,
                    ask(!on),
                )
            }))
            .child(
                Button::new("layout", words)
                    .variant(Variant::Ghost)
                    .on_click(move |_, _, cx| {
                        // The window may be closing.
                        this.update(cx, |this, cx| {
                            this.layout = other;
                            cx.notify();
                        })
                        .ok();
                    }),
            )
            .child(send("leave", "Leave", Variant::Primary, OrgAction::EndCall))
        };

        base.child(
            page_header(title, window, cx)
                .child(Text::caption(encryption_words(false)))
                .child(Text::muted(status)),
        )
        .child(stage)
        .child(controls)
    }
}
