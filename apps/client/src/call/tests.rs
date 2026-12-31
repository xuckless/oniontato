//! The banner and the call window in every phase, with several people and pictures.

use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use oniontato_client_core::{
    Action, AppState, Id,
    action::OrgAction,
    state::{Call, CallPeer, CallPhase, OrgPage},
};
use oniontato_media::{CallMedia, Error, MediaEvent, Signal, Source, VideoFrame, Watch};
use oniontato_ui_kit::text::now_ms;
use parallax::gpui::{self, TestAppContext, VisualTestContext};

use super::{Cue, Engine, window};
use crate::{
    app_tests::{at, home},
    testing::{Screen, WIDE, open, open_view},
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
