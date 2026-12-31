//! The call's own window: everyone's picture as a grid or around whoever speaks, and the controls.

use std::{collections::HashMap, sync::PoisonError, time::Duration};

use oniontato_client_core::{
    AccountId, Action, Id,
    action::OrgAction,
    state::{Account, Call, CallPhase},
};
use oniontato_media::{Access, Chosen, DeviceKind, Devices, Source, VideoFrame, Watch};
use oniontato_policy::keys;
use oniontato_ui_kit::{
    avatar, choice, empty_state, note, page_header, section_label,
    text::{SCREEN_SILENT, encryption_words, now_ms},
    theme,
};
use parallax::{
    gpui::{
        Bounds, DevicePixels, DismissEvent, LiveImage, LiveImageFrame, ObjectFit, Role, Task,
        TitlebarOptions, WindowBounds, WindowHandle, live_image,
    },
    prelude::*,
    widgets::{
        AvatarSize, Space, Text,
        button::elastic::Variant,
        generic::{Button, Select},
    },
};

use super::{Engine, captures, deadline};
use crate::{
    conversation::{ConversationPane, REACTIONS},
    shell::pages::action_button,
    store,
};

const STRIP_HEIGHT: f32 = 120.;
const PANEL_WIDTH: f32 = 340.;

/// The devices that can be chosen: what each is, its name in the list, and where the choice is kept.
type Choosable = (DeviceKind, &'static str, fn(&Devices) -> &[String]);

const DEVICES: [Choosable; 4] = [
    (DeviceKind::Camera, "Camera", |d| &d.cameras),
    (DeviceKind::Microphone, "Microphone", |d| &d.microphones),
    (DeviceKind::Speaker, "Speaker", |d| &d.speakers),
    (DeviceKind::Screen, "Screen", |d| &d.screens),
];

/// Said in a build with `synthetic-devices`, so that nobody takes it for the real app.
const STAND_IN: &str = "Test sound and picture";

/// The devices a call opens: what each is called, what is said while it opens, what going without it means, and its
/// place in the system's privacy settings.
const OPENED: [(DeviceKind, [&str; 4]); 3] = [
    (
        DeviceKind::Speaker,
        [
            "speaker",
            "Opening the speaker…",
            "you can't hear the others",
            "Speaker",
        ],
    ),
    (
        DeviceKind::Microphone,
        [
            "microphone",
            "Waiting for permission to use the microphone",
            "the others can't hear you",
            "Microphone",
        ],
    ),
    (
        DeviceKind::Camera,
        [
            "camera",
            "Waiting for permission to use the camera",
            "the others can't see you",
            "Camera",
        ],
    ),
];

/// Where a refusal is taken back.
fn allow(place: &str) -> String {
    match std::env::consts::OS {
        "macos" => format!("Allow it in System Settings, Privacy & Security, {place}."),
        "windows" => format!("Allow it in Settings, Privacy & security, {place}."),
        _ => "Allow it in your system's settings.".to_owned(),
    }
}

/// What the call does without, in words.
fn missing_devices(call: &Call) -> impl Iterator<Item = String> {
    OPENED
        .iter()
        .filter_map(|(kind, [name, opening, without, place])| {
            Some(match call.access.get(kind)? {
                Access::Asking => (*opening).to_owned(),
                Access::Refused => {
                    format!(
                        "No permission to use the {name}: {without}. {}",
                        allow(place)
                    )
                }
                Access::Missing => format!("No {name} was found: {without}."),
                // The microphone's own button says it.
                Access::Opening | Access::Open => return None,
            })
        })
}

/// What stands beside the pictures.
#[derive(Default)]
enum Panel {
    #[default]
    None,
    Devices,
    /// The conversation the call is in, which is the call's chat.
    Chat {
        pane: Entity<ConversationPane>,
        _closed: Subscription,
    },
}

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
    /// Its media is still looking for the way to it.
    connecting: bool,
    /// Takes a picture of it, where the org allows that and there is a picture to take.
    capture: Option<OrgAction>,
}

pub(super) struct CallWindow {
    engine: Engine,
    layout: Layout,
    panel: Panel,
    /// The newest notice there was when the window opened: later ones are about this call, and are shown here too,
    /// where the person is looking.
    told_before: u64,
    /// What is being watched; dropping an entry stops it.
    videos: HashMap<Source, (LiveImage, Watch)>,
    _subscriptions: Vec<Subscription>,
    /// Redraws each second, for the call's length.
    _clock: Task<()>,
}

impl CallWindow {
    pub(super) fn new(engine: Engine, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = vec![store::observe(window, cx, |_: &mut Self, _, cx| {
            cx.notify()
        })];
        subscriptions.extend(theme::follow(window, cx));
        // Minimised or covered, nothing is drawn: stop watching, so that nothing is sent for it.
        let this = cx.weak_entity();
        subscriptions.push(window.observe_window_visibility(move |visibility, _, cx| {
            // The window may be closing.
            let _ = this.update(cx, |this, cx| {
                if !visibility.is_visible() {
                    this.videos.clear();
                }
                cx.notify();
            });
        }));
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
            panel: Panel::default(),
            told_before: store::state(cx)
                .notices
                .iter()
                .map(|notice| notice.id)
                .max()
                .unwrap_or(0),
            videos: HashMap::new(),
            _subscriptions: subscriptions,
            _clock: clock,
        }
    }

    fn tile(
        &self,
        index: usize,
        account: AccountId,
        tile: &Tile,
        window: &Window,
        cx: &App,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let video = tile
            .video
            .as_ref()
            .and_then(|source| self.videos.get(source));
        let marks = [
            (tile.screen, " · screen"),
            (tile.muted, " · muted"),
            (tile.connecting, " · connecting"),
        ];
        let label = marks
            .iter()
            .filter(|(is, _)| *is)
            .fold(tile.name.to_string(), |label, (_, mark)| label + mark);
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
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(Space::Related.px(window, cx))
                    .child(Text::caption(label))
                    .children(tile.capture.clone().map(|capture| {
                        action_button(("capture", index), "Capture", account, capture)
                            .variant(Variant::Ghost)
                    })),
            )
    }

    /// The lists of cameras, microphones, speakers and screens. A choice is kept in the settings, which the call
    /// follows by itself.
    fn devices(&self, call: &Call, window: &Window, cx: &App) -> Div {
        let chosen = &store::state(cx).settings.call_devices;
        let lists = DEVICES.iter().filter_map(|&(kind, label, names)| {
            let names = names(&call.devices);
            if names.is_empty() {
                return None;
            }
            let mut held = chosen.clone();
            let picked = held
                .of(kind)
                .as_ref()
                .and_then(|name| names.iter().position(|n| n == name))
                .map_or(0, |at| at + 1);
            let options = std::iter::once("System default".to_owned()).chain(names.iter().cloned());
            // The list reads its options when first shown, so other devices must be another list.
            let id = SharedString::from(format!("{label}-{}", names.join("\n")));
            let offered = names.to_vec();
            let select = Select::new(id, Some(picked), options.map(SharedString::from))
                .label(label)
                .on_change(move |at, _, cx| {
                    let Some(at) = *at else { return };
                    let mut settings = store::state(cx).settings.clone();
                    let name = at.checked_sub(1).and_then(|at| offered.get(at)).cloned();
                    *Chosen::of(&mut settings.call_devices, kind) = name;
                    store::send(Action::ChangeSettings(settings), cx);
                });
            Some(choice(select))
        });
        div()
            .flex()
            .flex_col()
            .gap(Space::Related.px(window, cx))
            .p(Space::Related.px(window, cx))
            .child(section_label("Devices", window, cx))
            .children(lists)
    }

    fn toggle_devices(&mut self, account: AccountId, cx: &mut Context<Self>) {
        self.panel = match self.panel {
            Panel::Devices => Panel::None,
            _ => {
                store::send(Action::Org(account, OrgAction::RefreshCallDevices), cx);
                Panel::Devices
            }
        };
        cx.notify();
    }

    fn toggle_chat(&mut self, call: (AccountId, Id), window: &mut Window, cx: &mut Context<Self>) {
        let (account, conversation) = call;
        self.panel = match self.panel {
            Panel::Chat { .. } => Panel::None,
            _ => {
                let pane =
                    cx.new(|cx| ConversationPane::new(account, conversation, window, cx).in_call());
                let closed = cx.subscribe(&pane, |this, _, _: &DismissEvent, cx| {
                    this.panel = Panel::None;
                    cx.notify();
                });
                Panel::Chat {
                    pane,
                    _closed: closed,
                }
            }
        };
        cx.notify();
    }
}

/// The emoji being shown, each with who sent it.
fn reactions(call: &Call, account: Option<&Account>) -> String {
    call.reactions
        .iter()
        .map(|reaction| {
            let from = account.map_or("Someone", |a| match reaction.from == a.me {
                true => "You",
                false => a
                    .members
                    .get(&reaction.from)
                    .map_or("Someone", |m| m.display_name.as_str()),
            });
            format!("{from} {}", reaction.emoji)
        })
        .collect::<Vec<_>>()
        .join("   ")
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

        // Whether the others can hear us: the microphone is switched on, and on.
        let coming = matches!(
            call.access.get(&DeviceKind::Microphone),
            Some(Access::Asking | Access::Opening)
        );
        let heard = call.microphone && !coming;
        let own = |screen: bool, video: Option<Source>| Tile {
            name: "You".into(),
            picture: me.and_then(|m| m.avatar.clone()),
            video,
            screen,
            own: true,
            speaking: false,
            muted: !screen && !heard,
            connecting: false,
            capture: None,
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
                connecting: !screen && !peer.connected,
                capture: None,
            };
            tiles.push(tile(
                false,
                peer.camera.then(|| Source::PeerCamera(peer.device.clone())),
            ));
            if peer.screen {
                tiles.push(tile(true, Some(Source::PeerScreen(peer.device.clone()))));
            }
        }
        let folder =
            captures().filter(|_| account.is_some_and(|a| a.policy.flag(keys::CALLS_CAPTURE)));
        for tile in &mut tiles {
            tile.capture = tile
                .video
                .clone()
                .zip(folder.clone())
                .map(|(source, folder)| OrgAction::CaptureCall { source, folder });
        }
        // Watch exactly the pictures that are shown.
        let visible = window.is_visible();
        self.videos.retain(|source, _| {
            visible && tiles.iter().any(|tile| tile.video.as_ref() == Some(source))
        });
        let engine = self
            .engine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|e| e.upgrade());
        let shown = tiles.iter().filter_map(|tile| tile.video.as_ref());
        let shown = shown.filter(|_| visible);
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
                let seconds = now_ms().saturating_sub(*since).max(0) / 1000;
                format!("{:02}:{:02}", seconds / 60, seconds % 60)
            }
            CallPhase::Failed(message) => message.clone(),
        };

        let owner = call.account;
        let gap = Space::Related.px(window, cx);
        let stage = div().flex_1().min_h_0().flex().flex_col().gap(gap).p(gap);
        let stage = match self.layout {
            Layout::Grid => {
                let columns = (1..).find(|c| c * c >= tiles.len()).unwrap_or(1);
                stage.children(tiles.chunks(columns).enumerate().map(|(row, chunk)| {
                    div().flex_1().min_h_0().flex().gap(gap).children(
                        chunk.iter().enumerate().map(|(at, tile)| {
                            self.tile(row * columns + at, owner, tile, window, cx)
                        }),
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
                            .child(self.tile(main, owner, tile, window, cx))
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
                                    .map(|(at, tile)| self.tile(at, owner, tile, window, cx)),
                            ),
                    )
            }
        };

        let account_id: AccountId = call.account;
        let send = move |id: &'static str,
                         label: &'static str,
                         variant: Variant,
                         action: OrgAction| {
            Button::new(id, label)
                .variant(variant)
                .on_click(move |_, _, cx| store::send(Action::Org(account_id, action.clone()), cx))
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
                [if coming { "Turning on…" } else { "Mute" }, "Unmute"],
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
        let failed = matches!(call.phase, CallPhase::Failed(_));
        let (this, talk) = (cx.weak_entity(), (call.account, call.conversation));
        let (devices, chat) = match self.panel {
            Panel::None => ("Devices", "Chat"),
            Panel::Devices => ("Hide devices", "Chat"),
            Panel::Chat { .. } => ("Devices", "Hide chat"),
        };
        let panels = [("devices-panel", devices), ("chat-panel", chat)].map(|(id, words)| {
            Button::new(id, words).variant(Variant::Ghost).on_click({
                let this = this.clone();
                move |_, window, cx| {
                    // The window may be closing.
                    this.update(cx, |this, cx| match id {
                        "chat-panel" => this.toggle_chat(talk, window, cx),
                        _ => this.toggle_devices(talk.0, cx),
                    })
                    .ok();
                }
            })
        });
        let react = REACTIONS.map(|emoji| {
            let action = OrgAction::ReactInCall(emoji.to_owned());
            action_button(emoji, emoji, account_id, action).variant(Variant::Ghost)
        });
        let controls = if failed {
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
            .children(panels)
            .child(send("leave", "Leave", Variant::Primary, OrgAction::EndCall))
        };
        let panel = (!failed).then_some(()).and_then(|()| match &self.panel {
            Panel::None => None,
            Panel::Devices => Some(self.devices(call, window, cx).into_any_element()),
            Panel::Chat { pane, .. } => Some(pane.clone().into_any_element()),
        });
        let panel = panel.map(|panel| {
            div()
                .flex_none()
                .w(px(PANEL_WIDTH))
                .h_full()
                .border_l_1()
                .border_color(cx.theme().colors.border)
                .child(panel)
        });
        let shown = reactions(call, account.map(|a| &**a));
        let notice = state
            .notices
            .iter()
            .rfind(|notice| notice.id > self.told_before)
            .map(|notice| {
                let id = notice.id;
                div()
                    .flex()
                    .justify_center()
                    .items_center()
                    .gap(gap)
                    .child(note(notice.text.clone()))
                    .child(
                        Button::new("dismiss", "Dismiss")
                            .variant(Variant::Ghost)
                            .on_click(move |_, _, cx| store::send(Action::DismissNotice(id), cx)),
                    )
            });

        base.child(
            page_header(title, window, cx)
                .child(Text::caption(encryption_words(false)))
                .children(deadline(call).map(note))
                .child(note(status)),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(stage),
                )
                .children(panel),
        )
        .children(notice)
        .children(
            cfg!(feature = "synthetic-devices")
                .then(|| div().flex().justify_center().child(note(STAND_IN))),
        )
        .children(
            missing_devices(call)
                .filter(|_| !failed)
                .map(|words| div().flex().justify_center().child(note(words))),
        )
        .children((!shown.is_empty()).then(|| div().flex().justify_center().child(note(shown))))
        .children((!failed).then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap(Space::Inline.px(window, cx))
                .children(react)
                .child(note(SCREEN_SILENT))
        }))
        .child(controls)
    }
}
