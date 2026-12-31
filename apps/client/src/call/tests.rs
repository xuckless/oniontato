//! The banner and the call window in every phase, with several people and pictures.

use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex},
};

use futures::FutureExt as _;
use oniontato_client_core::{
    Action, AppState, Id,
    action::OrgAction,
    state::{Call, CallPeer, CallPhase, CallReaction, Notice, OrgPage},
};
use oniontato_media::{
    Access, CallMedia, DeviceKind, Devices, Error, MediaEvent, Signal, Source, VideoFrame, Watch,
};
use oniontato_policy::{Policy, Value, keys};
use oniontato_ui_kit::text::{SCREEN_SILENT, clock, now_ms};
use parallax::gpui::{self, TestAppContext, VisualTestContext, WindowVisibility};

use super::{Cue, Engine, captures, follow, window};
use crate::{
    app_tests::{at, home},
    testing::{Core as _, Screen, WIDE, open, open_view},
};

/// An engine that only remembers what is being watched.
#[derive(Default)]
pub struct Media(Arc<Mutex<Vec<Source>>>);

impl CallMedia for Media {
    fn events(&self, _: Box<dyn Fn(MediaEvent) + Send + Sync>) {}
    fn add_peer(&self, _: &[u8], _: bool) -> Result<(), Error> {
        Ok(())
    }
    fn remove_peer(&self, _: &[u8]) {}
    fn set_key(&self, _: Option<&[u8]>, _: u64, _: &[u8; 32]) -> Result<(), Error> {
        Ok(())
    }
    fn signal(&self, _: &[u8], _: Signal) -> Result<(), Error> {
        Ok(())
    }
    fn set_microphone(&self, _: bool) -> Result<(), Error> {
        Ok(())
    }
    fn set_camera(&self, _: bool) -> Result<(), Error> {
        Ok(())
    }
    fn set_screen(&self, _: bool) -> Result<(), Error> {
        Ok(())
    }
    fn devices(&self) -> Devices {
        Devices::default()
    }
    fn choose(&self, _: DeviceKind, _: Option<String>) -> Result<(), Error> {
        Ok(())
    }
    fn watch(&self, source: Source, show: Box<dyn Fn(VideoFrame) + Send + Sync>) -> Watch {
        show(VideoFrame {
            width: 2,
            height: 2,
            stride: 8,
            bytes: Arc::from([0; 16]),
        });
        let watched = self.0.clone();
        watched.lock().expect("not poisoned").push(source.clone());
        Watch(Some(Box::new(move || {
            watched
                .lock()
                .expect("not poisoned")
                .retain(|s| *s != source)
        })))
    }
    fn hang_up(&self) {}
}

/// The demo with a call in `general`, after `change`.
pub fn in_call(phase: CallPhase, change: impl FnOnce(&mut Call)) -> AppState {
    let mut state = at(OrgPage::Home, |_| {});
    let mut call = Call {
        account: home(),
        conversation: Id([10; 16]),
        id: Id([60; 16]),
        phase,
        video: false,
        microphone: true,
        camera: false,
        screen: false,
        peers: Vec::new(),
        expires_at: 0,
        reactions: Vec::new(),
        devices: Devices::default(),
        access: Default::default(),
    };
    change(&mut call);
    state.call = Some(call);
    state
}

/// The call window on its own, and the engine it watches: the window holds it only weakly, as it does the core's.
pub fn call_window(cx: &mut TestAppContext, state: AppState) -> (Screen, Arc<Media>) {
    let media = Arc::new(Media::default());
    let held: Arc<dyn CallMedia> = media.clone();
    let engine = Engine::default();
    *engine.lock().expect("not poisoned") = Some(Arc::downgrade(&held));
    let screen = open_view(cx, state, WIDE, move |window, cx| {
        window::CallWindow::new(engine, window, cx)
    });
    (screen, media)
}

fn peer(n: u8, change: impl FnOnce(&mut CallPeer)) -> CallPeer {
    let mut peer = CallPeer {
        user: Id([n; 16]),
        device: vec![n],
        connected: true,
        microphone: true,
        ..CallPeer::default()
    };
    change(&mut peer);
    peer
}

/// Ana with her camera and a shared screen, Ben muted.
fn crowd(call: &mut Call) {
    call.camera = true;
    call.screen = true;
    call.peers = vec![
        peer(2, |p| (p.camera, p.screen) = (true, true)),
        peer(3, |p| p.microphone = false),
    ];
}

fn mine(action: OrgAction) -> Action {
    Action::Org(home(), action)
}

#[gpui::test]
fn every_phase_has_its_words_and_its_way_out(cx: &mut TestAppContext) {
    let controls = [
        "Mute",
        "Start video",
        "Share screen",
        "Speaker view",
        "Leave",
        "Close",
    ];
    let going = &controls[..5];
    let active = CallPhase::Active {
        since: now_ms() - 754_000,
    };
    // The phase, what the window says, what it offers, and whether the banner rings.
    let rows: [(CallPhase, &str, &[&str], bool); 5] = [
        (CallPhase::RingingIn, "Incoming call", going, true),
        (CallPhase::RingingOut, "Calling…", going, false),
        (CallPhase::Connecting, "Connecting…", going, false),
        (active, "12:3", going, false),
        (
            CallPhase::Failed("The camera is in use.".into()),
            "The camera is in use.",
            &controls[5..],
            false,
        ),
    ];
    for (phase, says, offered, rings) in rows {
        let state = in_call(phase.clone(), |_| {});
        let (mut screen, _media) = call_window(cx, state.clone());
        assert!(screen.says(says), "{phase:?}: {:#?}", screen.words());
        let words = screen.words();
        let shown: Vec<_> = controls
            .into_iter()
            .filter(|control| words.iter().any(|word| word == control))
            .collect();
        assert_eq!(shown, offered, "{phase:?}");
        screen.close();

        let mut app = open(cx, state, WIDE);
        assert_eq!(app.says("Incoming voice call"), rings, "{phase:?}");
        app.close();
    }
}

#[gpui::test]
fn what_a_call_does_without_is_said(cx: &mut TestAppContext) {
    use Access::{Asking, Missing, Refused};
    use DeviceKind::{Camera, Microphone, Speaker};
    let rows = [
        (
            Microphone,
            Asking,
            "Waiting for permission to use the microphone",
        ),
        (
            Microphone,
            Refused,
            "No permission to use the microphone: the others can't hear you. Allow it in",
        ),
        (
            Microphone,
            Missing,
            "No microphone was found: the others can't hear you.",
        ),
        (Camera, Asking, "Waiting for permission to use the camera"),
        (
            Camera,
            Refused,
            "No permission to use the camera: the others can't see you.",
        ),
        (Speaker, Asking, "Opening the speaker…"),
        (
            Speaker,
            Missing,
            "No speaker was found: you can't hear the others.",
        ),
    ];
    for (kind, access, words) in rows {
        let state = in_call(CallPhase::Connecting, |call| {
            call.access.insert(kind, access);
        });
        let (mut screen, _media) = call_window(cx, state);
        assert!(
            screen.says(words),
            "{kind:?} {access:?}: {:#?}",
            screen.words()
        );
        screen.show(in_call(CallPhase::Connecting, |_| {}));
        screen.draw();
        assert!(!screen.says(words), "{kind:?} {access:?}: gone once open");
        screen.close();
    }
}

#[gpui::test]
fn a_call_one_is_in_is_not_offered_again(cx: &mut TestAppContext) {
    let general = Id([10; 16]);
    // The call this device has, if any, and whether the header offers to join.
    let rows = [
        (None, true),
        (Some(CallPhase::RingingIn), true),
        (Some(CallPhase::RingingOut), false),
        (Some(CallPhase::Connecting), false),
        (Some(CallPhase::Active { since: 0 }), false),
        (Some(CallPhase::Failed("No.".into())), true),
    ];
    for (phase, offered) in rows {
        let mut state = at(OrgPage::Conversation(general), |account| {
            let chat = account.conversations.iter_mut().find(|c| c.id == general);
            chat.expect("the demo's channel").active_call = Some(Id([60; 16]));
        });
        state.call = phase.clone().and_then(|phase| in_call(phase, |_| {}).call);
        let mut screen = open(cx, state, WIDE);
        let words = screen.words();
        for button in ["Join call", "Join with video"] {
            let shown = words.iter().any(|word| word == button);
            assert_eq!(shown, offered, "{phase:?} {button}");
        }
        screen.close();
    }
}

#[gpui::test]
fn that_calls_may_not_connect_is_said_before_one(cx: &mut TestAppContext) {
    let general = Id([10; 16]);
    for may_fail in [false, true] {
        let mut state = at(OrgPage::Conversation(general), |account| {
            account.calls_may_fail = may_fail;
        });
        let words = "calls between homes may not connect";
        let mut screen = open(cx, state.clone(), WIDE);
        assert_eq!(
            screen.says(words),
            may_fail,
            "header: {:#?}",
            screen.words()
        );
        screen.close();
        state.route = at(OrgPage::Home, |_| {}).route;
        state.call = in_call(CallPhase::RingingIn, |_| {}).call;
        let mut screen = open(cx, state, WIDE);
        assert_eq!(
            screen.says(words),
            may_fail,
            "banner: {:#?}",
            screen.words()
        );
        screen.close();
    }
}

#[gpui::test]
fn the_microphone_is_not_said_to_be_on_before_it_is(cx: &mut TestAppContext) {
    // Whether it is switched on, where the device stands, and the button.
    let rows = [
        (true, None, "Mute"),
        (true, Some(Access::Asking), "Turning on…"),
        (true, Some(Access::Opening), "Turning on…"),
        (false, Some(Access::Asking), "Unmute"),
    ];
    for (on, access, button) in rows {
        let state = in_call(CallPhase::Connecting, |call| {
            call.microphone = on;
            call.access
                .extend(access.map(|access| (DeviceKind::Microphone, access)));
        });
        let (mut screen, _media) = call_window(cx, state);
        // Our own picture says muted until the others can hear.
        let muted = screen.words().iter().any(|word| word == "You · muted");
        assert_eq!(muted, !(on && access.is_none()), "{on} {access:?}");
        screen.click(button);
        assert_eq!(screen.taken(), [mine(OrgAction::SetMicrophone(!on))]);
        screen.close();
    }
}

/// `cargo nextest run -p oniontato --features synthetic-devices` checks the other half.
#[gpui::test]
fn a_build_with_stand_in_devices_says_so_in_the_call(cx: &mut TestAppContext) {
    let (mut screen, _media) = call_window(cx, in_call(CallPhase::Connecting, |_| {}));
    let stand_in = cfg!(feature = "synthetic-devices");
    assert_eq!(screen.says("Test sound and picture"), stand_in);
    screen.close();
}

#[gpui::test]
fn the_banner_answers_and_declines(cx: &mut TestAppContext) {
    let answer = |video| mine(OrgAction::AnswerCall { video });
    for (video, kind) in [(false, "voice"), (true, "video")] {
        let rows = [
            ("Answer", answer(false)),
            ("Answer with video", answer(true)),
            ("Decline", mine(OrgAction::EndCall)),
        ];
        for (button, sent) in rows {
            let state = in_call(CallPhase::RingingIn, |call| call.video = video);
            let mut screen = open(cx, state, WIDE);
            let words = format!("Incoming {kind} call · general · Potato Farm");
            assert!(screen.says(&words), "{:#?}", screen.words());
            screen.taken();
            screen.click(button);
            assert_eq!(screen.taken(), [sent], "{kind} {button}");
            screen.close();
        }
    }
}

#[gpui::test]
fn each_control_asks_for_the_other_state(cx: &mut TestAppContext) {
    use OrgAction::{EndCall, SetCamera, SetMicrophone, SetScreen};
    // Whether microphone, camera and screen are on, the button and what it asks for.
    let rows = [
        (true, "Mute", SetMicrophone(false)),
        (false, "Unmute", SetMicrophone(true)),
        (true, "Stop video", SetCamera(false)),
        (false, "Start video", SetCamera(true)),
        (true, "Stop sharing", SetScreen(false)),
        (false, "Share screen", SetScreen(true)),
        (true, "Leave", EndCall),
    ];
    for (on, button, asked) in rows {
        let state = in_call(CallPhase::Connecting, |call| {
            (call.microphone, call.camera, call.screen) = (on, on, on);
        });
        let (mut screen, _media) = call_window(cx, state);
        screen.click(button);
        assert_eq!(screen.taken(), [mine(asked)], "{button}");
        screen.close();
    }
}

#[gpui::test]
fn there_is_a_picture_for_everyone_and_only_those_shown_are_watched(cx: &mut TestAppContext) {
    let state = in_call(CallPhase::Connecting, crowd);
    let (mut screen, media) = call_window(cx, state);
    let tiles = ["You", "You · screen", "Ana", "Ana · screen", "Ben · muted"];
    for tile in tiles {
        assert!(
            screen.words().iter().any(|word| word == tile),
            "{tile}: {:#?}",
            screen.words()
        );
    }
    let watched = || {
        let watched = media.0.lock().expect("not poisoned");
        watched.clone()
    };
    let all = [
        Source::OwnCamera,
        Source::OwnScreen,
        Source::PeerCamera(vec![2]),
        Source::PeerScreen(vec![2]),
    ];
    assert_eq!(watched(), all);

    // Minimised or covered, nothing is watched, whatever happens in the call; shown again, everything is at once.
    screen
        .cx
        .simulate_visibility_change(WindowVisibility::Hidden);
    screen.draw();
    assert_eq!(watched(), []);
    screen
        .cx
        .simulate_visibility_change(WindowVisibility::Visible);
    screen.draw();
    assert_eq!(watched(), all);

    // Ana stops her camera and we our sharing; Ben leaves.
    screen.show(in_call(CallPhase::Connecting, |call| {
        crowd(call);
        call.screen = false;
        call.peers.truncate(1);
        call.peers[0].camera = false;
    }));
    screen.draw();
    assert_eq!(watched(), [Source::OwnCamera, Source::PeerScreen(vec![2])]);
    assert!(!screen.says("Ben"), "{:#?}", screen.words());
}

/// The speaker view gives its large place to a shared screen, else to who speaks, else to someone else.
#[gpui::test]
fn the_speaker_view_shows_what_matters_large(cx: &mut TestAppContext) {
    type Change = fn(&mut Call);
    let rows: [(&str, Change); 3] = [
        ("Ana · screen", |call| {
            call.peers = vec![peer(2, |p| p.screen = true), peer(3, |p| p.speaking = true)];
        }),
        ("Ben", |call| {
            call.peers = vec![peer(2, |_| {}), peer(3, |p| p.speaking = true)];
        }),
        ("Ana", |call| {
            call.peers = vec![peer(2, |_| {}), peer(3, |_| {})];
        }),
    ];
    for (large, change) in rows {
        let (mut screen, _media) = call_window(cx, in_call(CallPhase::Connecting, change));
        screen.click("Speaker view");
        let tallest = screen
            .nodes()
            .iter()
            .filter(|node| node.role() == gpui::accesskit::Role::Group)
            .filter_map(|node| Some((node.label()?.to_owned(), node.bounds()?)))
            .max_by(|a, b| (a.1.y1 - a.1.y0).total_cmp(&(b.1.y1 - b.1.y0)))
            .map(|(name, _)| name);
        assert_eq!(tallest.as_deref(), Some(large));
        screen.click("Grid view");
        assert!(screen.says("Speaker view"), "{large}");
        screen.close();
    }
}

#[gpui::test]
fn closing_the_window_leaves_the_call_first(cx: &mut TestAppContext) {
    let mut app = open(cx, in_call(CallPhase::Connecting, |_| {}), WIDE);
    let opened = app.cx.update(|_, cx| window::open(Engine::default(), cx));
    // Blocking on it would stop the executor it runs on.
    app.cx.run_until_parked();
    let handle = opened
        .now_or_never()
        .and_then(Result::ok)
        .expect("a window");
    let call = VisualTestContext::from_window(handle.into(), cx);
    call.run_until_parked();
    assert!(!call.simulate_close(), "stays until the call has gone");
    assert_eq!(app.taken(), [mine(OrgAction::EndCall)]);
    app.show(at(OrgPage::Home, |_| {}));
    assert!(call.simulate_close());
}

#[test]
fn each_phase_sounds_its_own_cue() {
    let active = CallPhase::Active { since: 0 };
    let failed = CallPhase::Failed(String::new());
    // What played last, the phase now, what plays.
    let rows = [
        (Cue::Silent, Some(&CallPhase::RingingIn), Cue::Ring),
        (Cue::Silent, Some(&CallPhase::RingingOut), Cue::Ringback),
        (Cue::Ring, Some(&CallPhase::Connecting), Cue::Quiet),
        (Cue::Quiet, Some(&active), Cue::Connected),
        (Cue::Connected, Some(&failed), Cue::Ended),
        (Cue::Connected, None, Cue::Ended),
        (Cue::Ring, None, Cue::Ended),
        (Cue::Ended, None, Cue::Ended),
        (Cue::Silent, None, Cue::Silent),
    ];
    for (last, phase, next) in rows {
        assert_eq!(last.after(phase), next, "{last:?} then {phase:?}");
    }
}

#[gpui::test]
fn reactions_are_sent_and_shown_with_who_sent_them(cx: &mut TestAppContext) {
    let reaction = |n: u8, from: u8, emoji: &str| CallReaction {
        id: Id([n; 16]),
        from: Id([from; 16]),
        emoji: emoji.into(),
    };
    let (mut screen, _media) = call_window(cx, in_call(CallPhase::Connecting, |_| {}));
    screen.click("🎉");
    assert_eq!(screen.taken(), [mine(OrgAction::ReactInCall("🎉".into()))]);
    screen.show(in_call(CallPhase::Connecting, |call| {
        call.reactions = vec![reaction(1, 1, "🎉"), reaction(2, 2, "👍")];
    }));
    screen.draw();
    assert!(screen.says("You 🎉   Ana 👍"), "{:#?}", screen.words());
}

#[gpui::test]
fn every_picture_can_be_captured_where_the_org_allows(cx: &mut TestAppContext) {
    let folder = captures().expect("a folder for pictures");
    let capture = |source| {
        let folder = folder.clone();
        mine(OrgAction::CaptureCall { source, folder })
    };
    let shared = |call: &mut Call| {
        call.peers = vec![peer(2, |p| p.screen = true), peer(3, |_| {})];
    };
    // The one picture there is: Ana's screen. Nobody's camera is on.
    let (mut screen, _media) = call_window(cx, in_call(CallPhase::Connecting, shared));
    screen.click("Capture");
    assert_eq!(screen.taken(), [capture(Source::PeerScreen(vec![2]))]);
    // And the last of two is one's own camera's, or the last peer's.
    screen.show(in_call(CallPhase::Connecting, |call| {
        call.camera = true;
        call.peers = vec![peer(2, |p| p.camera = true)];
    }));
    screen.draw();
    screen.click("Capture");
    assert_eq!(screen.taken(), [capture(Source::OwnCamera)]);
    screen.click_over("Capture");
    assert_eq!(screen.taken(), [capture(Source::PeerCamera(vec![2]))]);

    let mut forbidden = in_call(CallPhase::Connecting, shared);
    let mut policy = Policy::default();
    let set = policy.set(keys::CALLS_CAPTURE, Value::Flag(false));
    assert_eq!(set, Ok(()));
    std::sync::Arc::make_mut(&mut forbidden.accounts[0]).policy = Arc::new(policy);
    screen.show(forbidden);
    screen.draw();
    assert!(!screen.says("Capture"), "{:#?}", screen.words());
}

#[gpui::test]
fn devices_are_listed_on_request_and_chosen_in_the_settings(cx: &mut TestAppContext) {
    let listed = |cameras: &[&str]| {
        in_call(CallPhase::Connecting, |call| {
            call.devices = Devices {
                cameras: cameras.iter().map(|name| name.to_string()).collect(),
                microphones: vec!["Desk".into()],
                speakers: vec!["Speakers".into()],
                // A system that asks which screen itself.
                screens: Vec::new(),
            };
        })
    };
    let (mut screen, _media) = call_window(cx, in_call(CallPhase::Connecting, |_| {}));
    screen.click("Devices");
    assert_eq!(screen.taken(), [mine(OrgAction::RefreshCallDevices)]);
    screen.show(listed(&["Front", "Back"]));
    screen.draw();
    for (list, offered) in [
        ("Camera", true),
        ("Microphone", true),
        ("Speaker", true),
        ("Screen", false),
    ] {
        let shown = screen.words().iter().any(|word| word == list);
        assert_eq!(shown, offered, "{list}");
    }
    // The key pressed in the camera list, and the camera then kept.
    let chosen = |screen: &mut Screen, key: &str| {
        screen.click("Camera");
        screen.press(key);
        screen.press("enter");
        match screen.taken().as_slice() {
            [Action::ChangeSettings(settings)] => settings.call_devices.camera.clone(),
            other => panic!("{key}: {other:?}"),
        }
    };
    assert_eq!(chosen(&mut screen, "end"), Some("Back".into()));
    // Other cameras make another list.
    screen.show(listed(&["Front", "Back", "Document"]));
    screen.draw();
    assert_eq!(chosen(&mut screen, "end"), Some("Document".into()));
    let mut kept = listed(&["Front", "Back"]);
    kept.settings.call_devices.camera = Some("Back".into());
    screen.show(kept);
    screen.draw();
    assert_eq!(chosen(&mut screen, "home"), None, "the system's default");

    screen.click("Hide devices");
    assert!(!screen.says("Microphone"), "{:#?}", screen.words());
}

#[gpui::test]
fn when_a_call_ends_by_itself_is_said(cx: &mut TestAppContext) {
    let expires_at = 1_798_700_000_000;
    let active = CallPhase::Active { since: now_ms() };
    let rows = [
        (CallPhase::RingingIn, expires_at, Some("Stops ringing at")),
        (CallPhase::RingingOut, expires_at, Some("Stops ringing at")),
        (CallPhase::Connecting, expires_at, Some("Ends at")),
        (active.clone(), expires_at, Some("Ends at")),
        (active, 0, None),
        (CallPhase::Failed("No.".into()), expires_at, None),
    ];
    for (phase, expires_at, says) in rows {
        let state = in_call(phase.clone(), |call| call.expires_at = expires_at);
        let (mut screen, _media) = call_window(cx, state.clone());
        match says {
            Some(what) => {
                let words = format!("{what} {}", clock(expires_at));
                assert!(screen.says(&words), "{phase:?}: {:#?}", screen.words());
            }
            None => assert!(
                !screen.says("Ends at") && !screen.says("ringing at"),
                "{phase:?}"
            ),
        }
        screen.close();
        if phase == CallPhase::RingingIn {
            let mut app = open(cx, state, WIDE);
            assert!(app.says(&format!("Stops ringing at {}", clock(expires_at))));
            app.close();
        }
    }
}

#[gpui::test]
fn what_a_call_cannot_do_and_who_is_not_reached_is_said(cx: &mut TestAppContext) {
    let state = in_call(CallPhase::Connecting, |call| {
        call.peers = vec![peer(2, |p| p.connected = false), peer(3, |_| {})];
    });
    let (mut screen, _media) = call_window(cx, state);
    let words = screen.words();
    for tile in ["Ana · connecting", "Ben"] {
        assert!(words.iter().any(|word| word == tile), "{tile}: {words:#?}");
    }
    assert!(screen.says(SCREEN_SILENT));
    screen.show(in_call(CallPhase::Failed("No.".into()), |_| {}));
    screen.draw();
    assert!(!screen.says(SCREEN_SILENT), "nothing is shared any more");
}

#[gpui::test]
fn the_conversation_is_the_chat_beside_the_call(cx: &mut TestAppContext) {
    let (mut screen, _media) = call_window(cx, in_call(CallPhase::Connecting, |_| {}));
    assert!(!screen.says("Send again"));
    screen.click("Chat");
    assert!(
        screen.says("Send again"),
        "the messages: {:#?}",
        screen.words()
    );
    screen.taken();
    screen.type_text("hi");
    screen.press("enter");
    let sent = screen.taken();
    let send = |action: &Action| matches!(action, Action::Org(_, OrgAction::Send { text, .. }) if text == "hi");
    assert!(sent.iter().any(send), "{sent:?}");
    // Escape closes the panel; it must not send the main window anywhere.
    screen.press("escape");
    assert!(!screen.says("Send again"), "{:#?}", screen.words());
    assert_eq!(screen.taken(), []);
    screen.click("Chat");
    screen.click("Hide chat");
    assert!(!screen.says("Send again"));
}

/// Where a capture went, or why a switch was refused, is told in the window the person is looking at.
#[gpui::test]
fn what_happens_during_the_call_is_told_in_its_window(cx: &mut TestAppContext) {
    let (mut screen, _media) = call_window(cx, in_call(CallPhase::Connecting, |_| {}));
    assert!(
        !screen.says("Book Club"),
        "not what was said before the call"
    );
    let mut state = in_call(CallPhase::Connecting, |_| {});
    state.notices.push(Notice {
        id: 2,
        text: "Saved a picture and a clip: /tmp/call.png".into(),
        problem: false,
    });
    screen.show(state);
    screen.draw();
    assert!(screen.says("/tmp/call.png"), "{:#?}", screen.words());
    screen.click("Dismiss");
    assert_eq!(screen.taken(), [Action::DismissNotice(2)]);
}

/// A message read in the call window's chat is read: it rings nowhere else.
#[gpui::test]
fn what_is_read_beside_the_call_counts_as_watched(cx: &mut TestAppContext) {
    let general = Id([10; 16]);
    let unread = |count: u32| {
        let mut state = in_call(CallPhase::Connecting, |_| {});
        let account = Arc::make_mut(&mut state.accounts[0]);
        for c in account.conversations.iter_mut().filter(|c| c.id == general) {
            c.unread = count;
        }
        state
    };
    // The main window stands at the org, not in the conversation.
    let mut app = open(cx, unread(0), WIDE);
    let (mut call, _media) = call_window(cx, unread(0));
    let posted = |call: &mut Screen| call.cx.platform().shown_system_notifications().len();
    let read = mine(OrgAction::MarkRead(general));
    // What is done first, whether the message that follows rings, and whether the chat marks it read.
    type Before = fn(&mut Screen, &mut Screen);
    let rows: [(&str, Before, bool, bool); 4] = [
        ("no chat", |_, _| {}, true, false),
        ("chat open", |call, _| call.click("Chat"), false, true),
        (
            "another window in front",
            |_, app| app.cx.update(|window, _| window.activate_window()),
            true,
            false,
        ),
        (
            "chat closed again",
            |call, _| {
                call.cx.update(|window, _| window.activate_window());
                call.cx.run_until_parked();
                call.click("Hide chat");
            },
            true,
            false,
        ),
    ];
    for (count, (what, before, rings, marks)) in (1..).zip(rows) {
        before(&mut call, &mut app);
        call.draw();
        call.taken();
        let already = posted(&mut call);
        call.show(unread(count));
        call.draw();
        assert_eq!(posted(&mut call) > already, rings, "{what}");
        assert_eq!(call.taken().contains(&read), marks, "{what}");
    }
}

/// The window that is there for a call, followed as the call changes.
#[gpui::test]
fn the_call_window_comes_and_goes_with_the_call(cx: &mut TestAppContext) {
    let mut app = open(cx, at(OrgPage::Home, |_| {}), WIDE);
    // The sounds are asked for and not played: tests open no audio device.
    let cues: Rc<RefCell<Vec<Cue>>> = Default::default();
    let heard = cues.clone();
    app.cx.update(|_, cx| {
        follow(
            Engine::default(),
            move |cue, _| {
                heard.borrow_mut().push(cue);
                None
            },
            cx,
        );
    });
    let call = |phase, id: u8| in_call(phase, |call| call.id = Id([id; 16]));
    let none = || at(OrgPage::Home, |_| {});
    let active = CallPhase::Active { since: 1 };
    // The state, whether a call window is there then, whether it is the one of the row before, and the cue.
    let rows = [
        (none(), false, false, None),
        (call(CallPhase::RingingIn, 1), false, false, Some(Cue::Ring)),
        (
            call(CallPhase::Connecting, 1),
            true,
            false,
            Some(Cue::Quiet),
        ),
        (call(active.clone(), 1), true, true, Some(Cue::Connected)),
        (call(active, 2), true, false, None),
        (none(), false, false, Some(Cue::Ended)),
        (
            call(CallPhase::RingingOut, 3),
            true,
            false,
            Some(Cue::Ringback),
        ),
        (
            call(CallPhase::Failed("No answer.".into()), 3),
            true,
            true,
            Some(Cue::Ended),
        ),
        (none(), false, false, None),
    ];
    let mut before = None;
    for (row, (state, there, same, cue)) in rows.into_iter().enumerate() {
        cues.borrow_mut().clear();
        app.show(state);
        app.draw();
        let main = app.cx.update(|window, _| window.window_handle());
        let others: Vec<_> = app
            .cx
            .cx
            .windows()
            .into_iter()
            .filter(|window| *window != main)
            .collect();
        assert_eq!(others.len(), usize::from(there), "row {row}");
        let window = others.first().copied();
        assert_eq!(window.is_some() && window == before, same, "row {row}");
        before = window;
        assert_eq!(*cues.borrow(), Vec::from_iter(cue), "row {row}");
    }
}
