//! Calls between real clients and a real server. The media engine is a stand-in that only answers offers, so
//! "connected" means that sealed, signed signals crossed the server both ways. Real engines meet the real TURN server
//! at the end.

mod common;

use std::{
    fs,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use common::{PATIENCE, Person, Server, in_account};
use futures::StreamExt as _;
use oniontato_client_core::{
    AccountId, Action, AppState, Id, MediaEvents, MediaFactory,
    action::OrgAction,
    state::{
        Body, Call, CallEnd, CallOutcome, CallPhase, ConversationKind, Membership, OrgPage,
        Privacy, call_end_words,
    },
};
use oniontato_media::{
    Access, Ask, CallMedia, DeviceKind, Devices, Error, MediaConfig, MediaEvent, Signal, Source,
    VideoFrame, Watch, synthetic_with,
};
use oniontato_policy::{Value, keys};
use oniontato_server::{calls, turn};
use oniontato_tunnel::Options;
use tokio::runtime::Runtime;
use webrtc_util::Conn;

const RING_MS: i64 = calls::RING_MS;

/// Until `is`, which nothing announces.
async fn wait(what: &str, mut is: impl FnMut() -> bool) {
    let settled = async {
        while !is() {
            tokio::task::yield_now().await;
        }
    };
    let settled = tokio::time::timeout(PATIENCE, settled).await;
    settled.unwrap_or_else(|_| panic!("waited for: {what}"));
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A server with TURN and the calls' clock, on a runtime of its own so that it can be stopped with everything it
/// holds.
struct Host {
    server: Server,
    turn: Option<turn::Server>,
    runtime: Option<Runtime>,
}

impl Drop for Host {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl Host {
    async fn start() -> Self {
        let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let call_port = free.local_addr().unwrap().port();
        drop(free);
        Self::boot(move |config, _| config.0.call_port = call_port.into()).await
    }

    async fn boot(
        configure: impl FnOnce(&mut oniontato_server::config::Config, &Path) + Send + 'static,
    ) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let booted = runtime.spawn(async move {
            let server = Server::start_with(configure, Options::default()).await;
            let turn = turn::start(&server.app).await.unwrap();
            tokio::spawn(calls::run(server.app.clone()));
            (server, turn)
        });
        let (server, turn) = booted.await.unwrap();
        Self {
            server,
            turn: Some(turn),
            runtime: Some(runtime),
        }
    }

    /// Stops STUN and TURN, with every way open through it. The calls and their sockets stay.
    async fn stop_relay(&mut self) {
        self.turn.take().unwrap().close().await.unwrap();
    }

    async fn start_relay(&mut self) {
        let app = self.server.app.clone();
        let runtime = self.runtime.as_ref().unwrap();
        let started = runtime.spawn(async move {
            // The closed server lets go of the port a moment later.
            loop {
                match turn::start(&app).await {
                    Ok(turn) => return turn,
                    Err(_) => tokio::task::yield_now().await,
                }
            }
        });
        self.turn = Some(
            tokio::time::timeout(PATIENCE, started)
                .await
                .expect("the call port")
                .unwrap(),
        );
    }

    /// Stops the server with every connection it has, then starts it again on the same data and ports.
    async fn restart(&mut self) {
        let runtime = self.runtime.take().unwrap();
        tokio::task::spawn_blocking(move || runtime.shutdown_timeout(PATIENCE))
            .await
            .unwrap();
        self.turn = None;
        let (listen, call_port) = (
            self.server.app.cfg.listen.clone(),
            self.server.app.cfg.call_port,
        );
        let old = self.server.dir.path().to_owned();
        let new = Self::boot(move |config, dir| {
            copy(&old, dir);
            config.0.listen = listen;
            config.0.call_port = call_port;
        })
        .await;
        *self = new;
    }
}

/// What the stand-in engine was told.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Did {
    /// Whether it makes the offer.
    Add(bool),
    Remove,
    Offer,
    Answer,
    Candidate,
    Restart,
    /// Which of the camera and the screen the other shows.
    Watching(bool, bool),
    Microphone(bool),
    Camera(bool),
    Screen(bool),
    Choose(DeviceKind, Option<String>),
    HangUp,
}

/// What [`CallMedia::set_key`] was told: whose frames (None: its own), from which epoch, under what.
type FrameKey = (Option<Vec<u8>>, u64, [u8; 32]);

struct Engine {
    keys: Mutex<Vec<FrameKey>>,
    config: MediaConfig,
    events: MediaEvents,
    log: Mutex<Vec<Did>>,
    peers: Mutex<Vec<Vec<u8>>>,
    broken: bool,
    /// Its signals get through, but no way for sound and pictures is ever found.
    unreachable: bool,
}

impl Engine {
    fn did(&self, what: Did) {
        self.log.lock().unwrap().push(what);
    }

    fn has(&self, what: &Did) -> bool {
        self.log.lock().unwrap().contains(what)
    }

    /// The newest epoch and key it has for `sender`'s frames.
    fn key(&self, sender: Option<&[u8]>) -> Option<(u64, [u8; 32])> {
        let keys = self.keys.lock().unwrap();
        let newest = keys.iter().rev().find(|key| key.0.as_deref() == sender);
        newest.map(|(_, epoch, key)| (*epoch, *key))
    }

    fn peer(&self) -> Vec<u8> {
        self.peers.lock().unwrap().first().unwrap().clone()
    }

    fn emit(&self, event: MediaEvent) {
        (self.events)(event);
    }

    fn send(&self, peer: &[u8], signal: Signal) {
        self.emit(MediaEvent::Signal {
            peer: peer.to_vec(),
            signal,
        });
    }

    fn connected(&self, peer: &[u8]) {
        if self.unreachable {
            return;
        }
        self.emit(MediaEvent::Connected {
            peer: peer.to_vec(),
        });
    }
}

impl CallMedia for Engine {
    fn events(&self, _: Box<dyn Fn(MediaEvent) + Send + Sync>) {}

    fn add_peer(&self, peer: &[u8], offer: bool) -> Result<(), Error> {
        if self.broken {
            return Err(Error::Failed("no connection can be made".into()));
        }
        self.peers.lock().unwrap().push(peer.to_vec());
        self.did(Did::Add(offer));
        if offer {
            self.send(peer, Signal::Offer("offer".into()));
        }
        Ok(())
    }

    fn remove_peer(&self, peer: &[u8]) {
        self.peers.lock().unwrap().retain(|p| p != peer);
        self.did(Did::Remove);
    }

    fn set_key(&self, sender: Option<&[u8]>, epoch: u64, key: &[u8; 32]) -> Result<(), Error> {
        let sender = sender.map(<[u8]>::to_vec);
        self.keys.lock().unwrap().push((sender, epoch, *key));
        Ok(())
    }

    fn signal(&self, peer: &[u8], signal: Signal) -> Result<(), Error> {
        match signal {
            Signal::Offer(_) => {
                self.did(Did::Offer);
                self.send(peer, Signal::Answer("answer".into()));
                self.send(
                    peer,
                    Signal::Candidate {
                        candidate: "candidate".into(),
                        sdp_mid: "0".into(),
                        sdp_m_line_index: 0,
                    },
                );
                self.connected(peer);
            }
            Signal::Answer(_) => {
                self.did(Did::Answer);
                self.connected(peer);
            }
            Signal::Candidate { .. } => self.did(Did::Candidate),
            Signal::Restart => self.did(Did::Restart),
            Signal::Watching { camera, screen } => self.did(Did::Watching(camera, screen)),
        }
        Ok(())
    }

    fn set_microphone(&self, on: bool) -> Result<(), Error> {
        self.did(Did::Microphone(on));
        Ok(())
    }

    fn set_camera(&self, on: bool) -> Result<(), Error> {
        self.did(Did::Camera(on));
        Ok(())
    }

    fn set_screen(&self, on: bool) -> Result<(), Error> {
        self.did(Did::Screen(on));
        Ok(())
    }

    fn devices(&self) -> Devices {
        Devices {
            cameras: vec!["Front".into(), "Back".into()],
            ..Devices::default()
        }
    }

    fn choose(&self, kind: DeviceKind, name: Option<String>) -> Result<(), Error> {
        self.did(Did::Choose(kind, name));
        Ok(())
    }

    fn watch(&self, _: Source, show: Box<dyn Fn(VideoFrame) + Send + Sync>) -> Watch {
        show(VideoFrame {
            width: 4,
            height: 4,
            stride: 16,
            bytes: vec![200; 64].into(),
        });
        Watch(None)
    }

    fn hang_up(&self) {
        self.did(Did::HangUp);
    }
}

#[derive(Default)]
struct Engines {
    made: Mutex<Vec<Arc<Engine>>>,
    broken: AtomicBool,
    unreachable: AtomicBool,
}

impl Engines {
    fn factory(self: &Arc<Self>) -> MediaFactory {
        let engines = self.clone();
        Arc::new(move |config, events| {
            let engine = Arc::new(Engine {
                keys: Mutex::default(),
                config,
                events,
                log: Mutex::default(),
                peers: Mutex::default(),
                broken: engines.broken.load(Ordering::Relaxed),
                unreachable: engines.unreachable.load(Ordering::Relaxed),
            });
            engines.made.lock().unwrap().push(engine.clone());
            Ok(engine as Arc<dyn CallMedia>)
        })
    }

    /// The engine of the newest call.
    fn last(&self) -> Arc<Engine> {
        self.made.lock().unwrap().last().expect("an engine").clone()
    }

    fn count(&self) -> usize {
        self.made.lock().unwrap().len()
    }
}

/// A signed-in person with a stand-in engine.
struct Caller {
    person: Person,
    account: AccountId,
    engines: Arc<Engines>,
}

impl Caller {
    async fn join(name: &'static str, link: String) -> Self {
        let person = Person::new(name);
        let engines = Arc::new(Engines::default());
        person.client.media(engines.factory());
        let account = person.join(link).await;
        Self {
            person,
            account,
            engines,
        }
    }

    fn act(&self, action: OrgAction) {
        self.person.act(self.account, action);
    }

    fn call(&self, conversation: Id) {
        self.act(OrgAction::StartCall {
            conversation,
            video: false,
        });
    }

    fn answer(&self) {
        self.act(OrgAction::AnswerCall { video: false });
    }

    fn hang_up(&self) {
        self.act(OrgAction::EndCall);
    }

    async fn sees<T>(&self, what: &str, find: impl Fn(&Call) -> Option<T>) -> T {
        self.person.until(what, |s| find(s.call.as_ref()?)).await
    }

    async fn phase(&self, what: &str, is: impl Fn(&CallPhase) -> bool) -> Call {
        self.sees(what, |c| is(&c.phase).then(|| c.clone())).await
    }

    async fn ringing(&self) -> Call {
        self.phase("ringing", |p| *p == CallPhase::RingingIn).await
    }

    /// Connected to `peers` others.
    async fn talking(&self, peers: usize) -> Call {
        self.sees(&format!("talking to {peers}"), |c| {
            let connected = c.peers.iter().filter(|p| p.connected).count();
            (matches!(c.phase, CallPhase::Active { .. })
                && c.peers.len() == peers
                && connected == peers)
                .then(|| c.clone())
        })
        .await
    }

    async fn over(&self) {
        self.person
            .until("no call", |s| s.call.is_none().then_some(()))
            .await;
    }

    /// Sees that the call ended by itself and why, and closes it.
    async fn ended(&self, end: CallEnd) {
        let words = call_end_words(end).expect("an end nobody chose");
        self.phase(words, |p| *p == CallPhase::Failed(words.into()))
            .await;
        self.hang_up();
        self.over().await;
    }

    async fn told(&self, text: &str) {
        self.person
            .until(&format!("told {text:?}"), |s| {
                s.notices
                    .iter()
                    .any(|n| n.text.contains(text))
                    .then_some(())
            })
            .await;
    }

    fn times_told(&self, text: &str) -> usize {
        let state = self.person.client.state();
        state
            .notices
            .iter()
            .filter(|n| n.text.contains(text))
            .count()
    }

    fn open(&self, conversation: Id) {
        self.act(OrgAction::Open(OrgPage::Conversation(conversation)));
    }

    /// The calls written into the conversation, once there are `count`.
    async fn notes(&self, conversation: Id, count: usize) -> Vec<(CallOutcome, CallEnd)> {
        let notes = |s: &AppState| {
            let timeline = in_account(s, self.account)?.timelines.get(&conversation)?;
            let notes: Vec<(CallOutcome, CallEnd)> = timeline
                .messages
                .iter()
                .filter_map(|m| match m.body {
                    Body::Call { outcome, end, .. } => Some((outcome, end)),
                    _ => None,
                })
                .collect();
            Some(notes)
        };
        self.person
            .until(&format!("{count} call notes"), |s| {
                notes(s).filter(|n| n.len() >= count)
            })
            .await
    }

    async fn knows(&self, conversation: Id) {
        self.person
            .until("the conversation and its keys", |s| {
                in_account(s, self.account)?
                    .conversations
                    .iter()
                    .find(|c| c.id == conversation && c.membership == Membership::Joined)
                    .map(drop)
            })
            .await;
    }

    /// Changes org settings, and waits until this person's app has them.
    async fn set(&self, changes: &[(&str, Value)]) {
        let changes: Vec<(String, Value)> = changes
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect();
        self.act(OrgAction::ChangePolicy(changes.clone()));
        self.has(&changes).await;
    }

    async fn has(&self, changes: &[(String, Value)]) {
        self.person
            .until("the org's settings", |s| {
                let policy = &in_account(s, self.account)?.policy;
                changes
                    .iter()
                    .all(|(key, value)| match value {
                        Value::Flag(v) => policy.flag(key) == *v,
                        Value::Number(v) => policy.number(key) == *v,
                        Value::Text(v) => policy.text(key) == *v,
                    })
                    .then_some(())
            })
            .await;
    }

    async fn direct(&self, other: &Caller) -> Id {
        let id = self.person.member(self.account, other.person.name).await;
        self.act(OrgAction::OpenDirect(id));
        let direct = self
            .person
            .conversation(self.account, "the direct chat", |c| {
                c.kind == ConversationKind::Direct && c.members.contains(&id)
            })
            .await;
        // The other side can be welcomed before this one has heard that its own commit was taken.
        self.knows(direct).await;
        other.knows(direct).await;
        self.open(direct);
        other.open(direct);
        direct
    }

    async fn room(
        &self,
        kind: ConversationKind,
        name: &str,
        server_readable: bool,
        others: &[&Caller],
    ) -> Id {
        let mut members = Vec::new();
        for other in others {
            members.push(self.person.member(self.account, other.person.name).await);
        }
        self.act(OrgAction::CreateConversation {
            kind,
            name: name.into(),
            topic: String::new(),
            private: true,
            announcement: false,
            server_readable,
            members,
        });
        let room = self
            .person
            .conversation(self.account, name, |c| c.title == name)
            .await;
        if !server_readable {
            for other in others {
                other.knows(room).await;
            }
        }
        room
    }
}

/// An owner and members of one org.
async fn people(host: &Host, names: &[&'static str]) -> Vec<Caller> {
    let owner = host.server.org("home").await;
    let mut people = vec![Caller::join(names[0], owner).await];
    for name in &names[1..] {
        let invite = host.server.invite("home").await;
        people.push(Caller::join(name, invite).await);
    }
    people
}

async fn pair(host: &Host) -> (Caller, Caller, Id) {
    let mut both = people(host, &["ann", "ben"]).await.into_iter();
    let (ann, ben) = (both.next().unwrap(), both.next().unwrap());
    let direct = ann.direct(&ben).await;
    // Reached straight, with TURN running: nothing to warn of.
    let state = ann.person.client.state();
    assert!(!in_account(&state, ann.account).expect("ann").calls_may_fail);
    (ann, ben, direct)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_direct_call_rings_and_ends_in_every_way_with_one_note() {
    let host = Host::start().await;
    let (ann, ben, direct) = pair(&host).await;

    /// How a call ann starts goes.
    #[derive(Debug)]
    enum How {
        AnsweredThenCallerHangsUp,
        AnsweredThenCalleeHangsUp,
        Declined,
        Cancelled,
        RangOut,
        BothCall,
    }
    let rows = [
        How::AnsweredThenCallerHangsUp,
        How::AnsweredThenCalleeHangsUp,
        How::Declined,
        How::Cancelled,
        How::BothCall,
        // Last: it moves the server's clock, and a note carries the clock of whoever stamps it.
        How::RangOut,
    ];
    for (made, how) in rows.iter().enumerate() {
        ann.call(direct);
        let ringing = ben.ringing().await;
        assert!(ringing.expires_at > 0, "{how:?}");
        ann.phase("ringing out", |p| *p == CallPhase::RingingOut)
            .await;
        let answered = matches!(
            how,
            How::AnsweredThenCallerHangsUp | How::AnsweredThenCalleeHangsUp | How::BothCall
        );
        match how {
            How::AnsweredThenCallerHangsUp | How::AnsweredThenCalleeHangsUp => ben.answer(),
            // Calling back while it rings is an answer.
            How::BothCall => ben.call(direct),
            How::Declined => ben.hang_up(),
            How::Cancelled => ann.hang_up(),
            How::RangOut => host.server.app.advance_clock(RING_MS),
        }
        if answered {
            for (one, other) in [(&ann, &ben), (&ben, &ann)] {
                let call = one.talking(1).await;
                let them = one.person.member(one.account, other.person.name).await;
                assert_eq!(call.peers[0].user, them, "{how:?}");
                assert!(call.microphone && !call.camera, "{how:?}");
                wait("their state", || {
                    let engine = one.engines.last();
                    engine.has(&Did::Answer) || engine.has(&Did::Offer)
                })
                .await;
            }
            let (offers, answers) = (ann.engines.last(), ben.engines.last());
            assert_ne!(offers.has(&Did::Offer), answers.has(&Did::Offer), "{how:?}");
            match how {
                How::AnsweredThenCalleeHangsUp => ben.hang_up(),
                _ => ann.hang_up(),
            }
        }
        // Why it ended, where nobody who is told chose it.
        let end = match how {
            How::Declined => CallEnd::Declined,
            How::RangOut => CallEnd::NoAnswer,
            _ => CallEnd::HungUp,
        };
        match end {
            CallEnd::HungUp => ann.over().await,
            _ => ann.ended(end).await,
        }
        if end == CallEnd::NoAnswer {
            ben.told("Missed call: it rang until the time was up.")
                .await;
        }
        ben.over().await;
        for one in [&ann, &ben] {
            let notes = one.notes(direct, made + 1).await;
            assert_eq!(notes.len(), made + 1, "{how:?}: {notes:?}");
            let (last, why) = notes[made];
            assert_eq!(why, end, "{how:?}");
            assert_eq!(
                matches!(last, CallOutcome::Ended { .. }),
                answered,
                "{how:?}: {last:?}"
            );
        }
    }
    for engine in ann.engines.made.lock().unwrap().iter() {
        assert!(engine.has(&Did::HangUp), "no engine is left running");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_blocked_cannot_ring() {
    let host = Host::start().await;
    let (ann, ben, direct) = pair(&host).await;
    let ann_id = ben.person.member(ben.account, "ann").await;
    let block = |blocked| {
        ben.act(OrgAction::Block {
            member: ann_id,
            blocked,
        });
        ben.person.until("the block", move |s| {
            let member = in_account(s, ben.account)?.members.get(&ann_id)?;
            (member.blocked == blocked).then_some(())
        })
    };
    block(true).await;
    // Nothing is said to them either.
    ben.call(direct);
    ben.told("You blocked this person.").await;
    assert_eq!(ben.engines.count(), 0, "no call was started");

    ann.call(direct);
    ann.phase("ringing out", |p| *p == CallPhase::RingingOut)
        .await;
    // The server sends in order: what ann says now reaches ben after the call did.
    ann.person.say(ann.account, direct, "are you there");
    ben.open(direct);
    ben.person.reads(ben.account, direct, "are you there").await;
    assert!(ben.person.client.state().call.is_none(), "it didn't ring");
    ann.hang_up();
    ann.over().await;

    block(false).await;
    ann.call(direct);
    ben.ringing().await;
    ann.hang_up();
    ann.over().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tracks_devices_reactions_and_pictures() {
    let host = Host::start().await;
    let (ann, ben, direct) = pair(&host).await;
    ann.call(direct);
    ben.ringing().await;
    ben.answer();
    ann.talking(1).await;
    ben.talking(1).await;

    type Shows = fn(&Call) -> (bool, bool, bool);
    let mine: Shows = |c| (c.microphone, c.camera, c.screen);
    let theirs: Shows = |c| (c.peers[0].microphone, c.peers[0].camera, c.peers[0].screen);
    for (action, engine, wanted) in [
        (
            OrgAction::SetMicrophone(false),
            Did::Microphone(false),
            (false, false, false),
        ),
        (
            OrgAction::SetCamera(true),
            Did::Camera(true),
            (false, true, false),
        ),
        (
            OrgAction::SetScreen(true),
            Did::Screen(true),
            (false, true, true),
        ),
        (
            OrgAction::SetScreen(false),
            Did::Screen(false),
            (false, true, false),
        ),
        (
            OrgAction::SetMicrophone(true),
            Did::Microphone(true),
            (true, true, false),
        ),
    ] {
        ann.act(action);
        ann.sees("my own switch", |c| (mine(c) == wanted).then_some(()))
            .await;
        ben.sees("their switch", |c| (theirs(c) == wanted).then_some(()))
            .await;
        assert!(ann.engines.last().has(&engine), "{engine:?}");
    }

    // What the engine says on its own.
    let engine = ann.engines.last();
    let peer = engine.peer();
    engine.send(
        &peer,
        Signal::Watching {
            camera: false,
            screen: true,
        },
    );
    wait("ben's engine told what ann shows", || {
        ben.engines.last().has(&Did::Watching(false, true))
    })
    .await;
    engine.emit(MediaEvent::Stopped {
        source: Source::OwnCamera,
    });
    ben.sees("the camera gone", |c| (!c.peers[0].camera).then_some(()))
        .await;
    let peer = engine.peer();
    for (level, speaking) in [(0.5, true), (0.0, false)] {
        engine.emit(MediaEvent::Level {
            peer: Some(peer.clone()),
            level,
        });
        ann.sees("who speaks", |c| {
            (c.peers[0].speaking == speaking).then_some(())
        })
        .await;
    }
    engine.emit(MediaEvent::Disconnected { peer: peer.clone() });
    ann.sees("looking for them", |c| {
        (!c.peers[0].connected).then_some(())
    })
    .await;
    engine.connected(&peer);
    ann.talking(1).await;

    for (emoji, shown) in [
        ("\u{1F389}", true),
        ("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}", true),
        ("1\u{FE0F}\u{20E3}", true),
        ("#\u{20E3}", true),
        ("", false),
        ("a", false),
        ("1", false),
        ("hi\u{20E3}", false),
    ] {
        let refused = ann.times_told("A reaction is one emoji.");
        ann.act(OrgAction::ReactInCall(emoji.into()));
        if shown {
            for one in [&ann, &ben] {
                one.sees(emoji, |c| {
                    c.reactions.iter().any(|r| r.emoji == emoji).then_some(())
                })
                .await;
            }
        } else {
            ann.person
                .until("refused", |s| {
                    let notices = s.notices.iter();
                    let now = notices.filter(|n| n.text == "A reaction is one emoji.");
                    (now.count() > refused).then_some(())
                })
                .await;
        }
    }
    let from = ann.person.member(ann.account, "ann").await;
    ben.sees("who reacted", |c| {
        c.reactions.iter().all(|r| r.from == from).then_some(())
    })
    .await;
    // Each goes by itself.
    ben.sees("the reactions gone", |c| {
        c.reactions.is_empty().then_some(())
    })
    .await;

    ann.act(OrgAction::RefreshCallDevices);
    ann.sees("the cameras", |c| {
        (c.devices.cameras == ["Front", "Back"]).then_some(())
    })
    .await;
    let mut settings = ann.person.client.state().settings.clone();
    settings.call_devices.camera = Some("Back".into());
    ann.person.client.send(Action::ChangeSettings(settings));
    let chosen = Did::Choose(DeviceKind::Camera, Some("Back".into()));
    wait("the other camera", || engine.has(&chosen)).await;

    let folder = tempfile::tempdir().unwrap();
    let capture = |source: Source| OrgAction::CaptureCall {
        source,
        folder: folder.path().to_owned(),
    };
    const TOOK: &str = "ann took a picture of your camera.";
    ann.act(capture(Source::PeerCamera(engine.peer())));
    ben.told(TOOK).await;
    ann.told("Saved a picture and a clip").await;
    assert!(fs::read_dir(folder.path()).unwrap().count() >= 2);

    ann.set(&[(keys::CALLS_CAPTURE_NOTICE, Value::Flag(false))])
        .await;
    ann.act(capture(Source::PeerCamera(engine.peer())));
    wait("a second picture", || {
        ann.times_told("Saved a picture and a clip") == 2
    })
    .await;
    // Whatever was sent with the picture has arrived once a later switch has.
    ann.act(OrgAction::SetScreen(true));
    ben.sees("the later switch", |c| c.peers[0].screen.then_some(()))
        .await;
    assert_eq!(ben.times_told(TOOK), 1, "not told again");

    ann.set(&[(keys::CALLS_CAPTURE, Value::Flag(false))]).await;
    ann.act(capture(Source::PeerCamera(engine.peer())));
    ann.told("This org does not allow taking pictures of calls.")
        .await;
    assert_eq!(ann.times_told("Saved a picture and a clip"), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_org_settings_take_effect_and_refusals_are_in_words() {
    let host = Host::start().await;
    let mut all = people(&host, &["ann", "ben", "cat"]).await.into_iter();
    let [ann, ben, cat] = std::array::from_fn(|_| all.next().unwrap());
    let direct = ann.direct(&ben).await;
    let group = ann
        .room(ConversationKind::Group, "trio", false, &[&ben, &cat])
        .await;

    // Video caps and the route reach the engine as the org set them.
    ann.set(&[
        (keys::CALLS_MAX_VIDEO_HEIGHT, Value::Number(360)),
        (keys::CALLS_MAX_VIDEO_FPS, Value::Number(12)),
        (keys::CALLS_ROUTE, Value::Text("server".into())),
    ])
    .await;
    ann.call(direct);
    ben.ringing().await;
    ben.answer();
    for one in [&ann, &ben] {
        one.talking(1).await;
        let config = one.engines.last().config.clone();
        assert_eq!((config.max_height, config.max_fps), (360, 12));
        assert!(config.relay_only);
        let urls: Vec<&String> = config.ice_servers.iter().flat_map(|s| &s.urls).collect();
        let port = host.server.app.cfg.call_port;
        assert!(
            urls.contains(&&format!("turn:localhost:{port}?transport=udp")),
            "{urls:?}"
        );
    }
    ann.hang_up();
    ann.over().await;
    ben.over().await;

    // A person's own Private level does the same where the org allows direct calls.
    ann.set(&[(keys::CALLS_ROUTE, Value::Text("peer".into()))])
        .await;
    let mut settings = ben.person.client.state().settings.clone();
    settings.privacy = Privacy::Private;
    ben.person.client.send(Action::ChangeSettings(settings));
    ann.call(direct);
    ben.ringing().await;
    ben.answer();
    ann.talking(1).await;
    ben.talking(1).await;
    assert!(!ann.engines.last().config.relay_only);
    assert!(ben.engines.last().config.relay_only);
    ann.hang_up();
    ann.over().await;
    ben.over().await;

    /// Who is refused what, after the owner changed a setting.
    struct Refusal {
        setting: (&'static str, Value),
        back: Value,
        start: (usize, bool),
        in_direct: bool,
        words: &'static str,
    }
    let refusals = [
        Refusal {
            setting: (keys::CALLS_VOICE, Value::Flag(false)),
            back: Value::Flag(true),
            start: (1, false),
            in_direct: true,
            words: "Voice calls are turned off in this org.",
        },
        Refusal {
            setting: (keys::CALLS_VIDEO, Value::Flag(false)),
            back: Value::Flag(true),
            start: (1, true),
            in_direct: true,
            words: "Video calls are turned off in this org.",
        },
        Refusal {
            setting: (
                keys::CALLS_WHO_MAY_START_GROUP_CALLS,
                Value::Text("owner".into()),
            ),
            back: Value::Text("everyone".into()),
            start: (1, false),
            in_direct: false,
            words: "Your role may not start group calls in this org.",
        },
    ];
    let everyone = [&ann, &ben, &cat];
    for row in refusals {
        let (key, value) = row.setting;
        ann.set(&[(key, value.clone())]).await;
        let (who, video) = row.start;
        let caller = everyone[who];
        caller.has(&[(key.to_owned(), value)]).await;
        let engines = caller.engines.count();
        caller.act(OrgAction::StartCall {
            conversation: if row.in_direct { direct } else { group },
            video,
        });
        caller.told(row.words).await;
        assert_eq!(caller.engines.count(), engines, "{key}: nothing started");
        assert!(caller.person.client.state().call.is_none(), "{key}");
        ann.set(&[(key, row.back)]).await;
    }

    // Video and screen sharing are also refused inside a voice call.
    ann.set(&[
        (keys::CALLS_VIDEO, Value::Flag(false)),
        (keys::CALLS_SCREEN_SHARING, Value::Flag(false)),
    ])
    .await;
    ann.call(direct);
    ben.ringing().await;
    ben.answer();
    ann.talking(1).await;
    ben.talking(1).await;
    ben.has(&[(keys::CALLS_VIDEO.to_owned(), Value::Flag(false))])
        .await;
    ben.act(OrgAction::SetCamera(true));
    ben.told("This org does not allow video in calls.").await;
    ben.act(OrgAction::SetScreen(true));
    ben.told("This org does not allow screen sharing.").await;
    let engine = ben.engines.last();
    assert!(!engine.has(&Did::Camera(true)) && !engine.has(&Did::Screen(true)));
    ann.hang_up();
    ann.over().await;
    ben.over().await;

    // Room for two in a call, and for one call at once.
    ann.set(&[(keys::CALLS_MAX_PARTICIPANTS, Value::Number(2))])
        .await;
    ann.call(group);
    ben.ringing().await;
    cat.ringing().await;
    ben.answer();
    ben.talking(1).await;
    cat.answer();
    cat.told("This call is full.").await;
    ann.set(&[(keys::CALLS_MAX_CONCURRENT, Value::Number(1))])
        .await;
    cat.has(&[(keys::CALLS_MAX_CONCURRENT.to_owned(), Value::Number(1))])
        .await;
    let other = cat.person.member(cat.account, "ann").await;
    cat.act(OrgAction::OpenDirect(other));
    let cats = cat
        .person
        .conversation(cat.account, "cat and ann, with its keys", |c| {
            c.kind == ConversationKind::Direct && c.membership == Membership::Joined
        })
        .await;
    ann.knows(cats).await;
    cat.call(cats);
    cat.told("As many calls are running as this org allows.")
        .await;
    ann.hang_up();
    ben.hang_up();
    ann.over().await;
    ben.over().await;

    // The longest call ends it for everyone, and the org's value is the one that counts.
    ann.set(&[(keys::CALLS_MAX_DURATION_MS, Value::Number(60_000))])
        .await;
    ann.call(direct);
    ben.ringing().await;
    ben.answer();
    let call = ann.talking(1).await;
    ben.talking(1).await;
    assert!(call.expires_at > 0);
    let ends = ann
        .sees("when it ends", |c| {
            (c.expires_at >= host.server.app.now() + 50_000).then_some(c.expires_at)
        })
        .await;
    assert!(ends <= host.server.app.now() + 60_000);
    host.server.app.advance_clock(60_000);
    ann.ended(CallEnd::TooLong).await;
    ben.ended(CallEnd::TooLong).await;

    // A channel the server can read has no calls at all.
    ann.set(&[(keys::SECURITY_READABLE_CHANNELS, Value::Flag(true))])
        .await;
    let open = ann.room(ConversationKind::Channel, "open", true, &[]).await;
    ann.call(open);
    ann.told("Calls are always end-to-end encrypted, so a channel the server can read has none.")
        .await;
    assert!(ann.person.client.state().call.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_call_follows_who_is_in_the_conversation() {
    let host = Host::start().await;
    let mut all = people(&host, &["ann", "ben", "cat", "dan"])
        .await
        .into_iter();
    let [ann, ben, cat, dan] = std::array::from_fn(|_| all.next().unwrap());
    let group = ann
        .room(ConversationKind::Group, "trio", false, &[&ben, &cat])
        .await;
    for one in [&ann, &ben, &cat] {
        one.open(group);
    }

    ann.call(group);
    ben.ringing().await;
    cat.ringing().await;
    ben.answer();
    ann.talking(1).await;
    ben.talking(1).await;
    // It still rings for cat, who joins late.
    cat.ringing().await;
    cat.answer();
    for one in [&ann, &ben, &cat] {
        one.talking(2).await;
    }

    // A member added mid-call turns the group to a new epoch; signals follow it.
    let dan_id = ann.person.member(ann.account, "dan").await;
    ann.act(OrgAction::ChangeMembers {
        conversation: group,
        add: vec![dan_id],
        remove: Vec::new(),
    });
    dan.knows(group).await;
    ann.act(OrgAction::SetCamera(true));
    for one in [&ben, &cat] {
        let ann_id = one.person.member(one.account, "ann").await;
        one.sees("ann's camera in the new epoch", |c| {
            c.peers
                .iter()
                .any(|p| p.user == ann_id && p.camera)
                .then_some(())
        })
        .await;
    }
    dan.call(group);
    for one in [&ann, &ben, &cat, &dan] {
        one.talking(3).await;
    }

    // Someone leaves; the call goes on.
    dan.hang_up();
    dan.over().await;
    for one in [&ann, &ben, &cat] {
        one.talking(2).await;
        assert!(one.engines.last().has(&Did::Remove));
    }

    // Each device's frames are under a key of its own, which every other in the call was given.
    let ann_id = ben.person.member(ben.account, "ann").await;
    let ann_device = ben
        .sees("ann's device", |c| {
            let ann = c.peers.iter().find(|p| p.user == ann_id);
            ann.map(|p| p.device.clone())
        })
        .await;
    let before = ann.engines.last().key(None).unwrap();
    for one in [&ben, &cat] {
        wait("ann's key", || {
            one.engines.last().key(Some(&ann_device)) == Some(before)
        })
        .await;
    }
    assert_ne!(ben.engines.last().key(None).unwrap().1, before.1);

    // Removed from the group, then from the org.
    let cat_id = ann.person.member(ann.account, "cat").await;
    ann.act(OrgAction::ChangeMembers {
        conversation: group,
        add: Vec::new(),
        remove: vec![cat_id],
    });
    cat.over().await;
    assert!(cat.engines.last().has(&Did::HangUp));
    ann.talking(1).await;
    ben.talking(1).await;
    // Ann's frames move to a key of an epoch cat was never in, and ben's engine has it.
    wait("the next key", || {
        let next = ann.engines.last().key(None).unwrap();
        next.0 > before.0 && ben.engines.last().key(Some(&ann_device)) == Some(next)
    })
    .await;
    let next = ann.engines.last().key(None).unwrap();
    assert_ne!(next.1, before.1);
    let cats = cat.engines.last();
    assert!(cats.keys.lock().unwrap().iter().all(|key| key.2 != next.1));
    // The two who stay hear each other in the epoch without cat.
    ben.act(OrgAction::SetCamera(true));
    ann.sees("ben's camera", |c| c.peers[0].camera.then_some(()))
        .await;

    let ben_id = ann.person.member(ann.account, "ben").await;
    ann.act(OrgAction::Kick(ben_id));
    ann.sees("alone", |c| c.peers.is_empty().then_some(()))
        .await;
    // The server says nothing to someone it has put out: their app ends the call by itself.
    ben.over().await;
    wait("ben's engine let go", || {
        ben.engines.last().has(&Did::HangUp)
    })
    .await;
    ann.hang_up();
    ann.over().await;
    let notes = ann.notes(group, 1).await;
    assert_eq!(notes.len(), 1, "{notes:?}");
}

/// Lets the server's clock run past the grace it gives a lost device, until `is`. Not before the server has
/// seen the device go: the clock would run on to the call's longest, which ends it for another reason.
async fn time_passes(host: &Host, gone: Id, what: &str, is: impl Fn() -> bool) {
    let registry = &host.server.app.registry;
    wait("the server sees it gone", || !registry.online(&gone.0)).await;
    let passed = async {
        while !is() {
            host.server.app.advance_clock(calls::GRACE_MS);
            calls::sweep(&host.server.app).await.unwrap();
            tokio::task::yield_now().await;
        }
    };
    let passed = tokio::time::timeout(PATIENCE, passed).await;
    passed.unwrap_or_else(|_| panic!("waited for: {what}"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_vanishes_is_why_the_call_ends() {
    let host = Host::start().await;
    let (ann, mut ben, direct) = pair(&host).await;

    let ben_id = ann.person.member(ann.account, "ben").await;

    // In a call: ann is told why it ended, and so is the conversation.
    ann.call(direct);
    ben.ringing().await;
    ben.answer();
    ann.talking(1).await;
    ben.talking(1).await;
    ben.person.vanish();
    let why = call_end_words(CallEnd::ServerLost)
        .expect("words")
        .to_owned();
    let why = CallPhase::Failed(why);
    time_passes(&host, ben_id, "ann is told", || {
        let call = ann.person.client.state().call.clone();
        call.is_some_and(|c| c.phase == why)
    })
    .await;
    ann.ended(CallEnd::ServerLost).await;
    let notes = ann.notes(direct, 1).await;
    assert_eq!(notes[0].1, CallEnd::ServerLost);

    // While it rings: whoever is rung is told in the main window.
    ben.person.start();
    ben.person.client.media(ben.engines.factory());
    ben.knows(direct).await;
    ben.call(direct);
    ann.ringing().await;
    ben.person.vanish();
    let missed = "Missed call: the caller lost the connection.";
    time_passes(&host, ben_id, "ann hears of the missed call", || {
        let state = ann.person.client.state();
        state.notices.iter().any(|n| n.text == missed)
    })
    .await;
    ann.over().await;
}

/// Links a second device to `first`'s account.
async fn second_device(host: &Host, first: &Caller) -> Caller {
    let person = Person::new(first.person.name);
    let engines = Arc::new(Engines::default());
    person.client.media(engines.factory());
    let invite = host.server.invite("home").await;
    let account = common::link(&person, &first.person, first.account, invite).await;
    Caller {
        person,
        account,
        engines,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_is_in_a_call_with_one_device() {
    let host = Host::start().await;
    let (ann, ben, direct) = pair(&host).await;
    let laptop = second_device(&host, &ben).await;
    laptop.knows(direct).await;

    ann.call(direct);
    ben.ringing().await;
    laptop.ringing().await;
    laptop.answer();
    ben.over().await;
    ann.talking(1).await;
    laptop.talking(1).await;

    // Calling again from the other device moves the call there.
    ben.call(direct);
    ben.talking(1).await;
    laptop.over().await;
    laptop
        .told("The call goes on on another of your devices.")
        .await;
    ann.talking(1).await;
    ann.hang_up();
    ann.over().await;
    ben.over().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_goes_wrong_ends_the_call_and_says_so() {
    let host = Host::start().await;
    let (ann, ben, direct) = pair(&host).await;

    // The engine can't make a connection: ben leaves, sees why, once.
    ben.engines.broken.store(true, Ordering::Relaxed);
    ann.call(direct);
    ben.ringing().await;
    ben.answer();
    let failed = ben
        .phase("the reason", |p| matches!(p, CallPhase::Failed(_)))
        .await;
    assert_eq!(
        failed.phase,
        CallPhase::Failed("no connection can be made".into())
    );
    ann.ended(CallEnd::Failed).await;
    assert!(ben.engines.last().has(&Did::HangUp));
    ben.hang_up();
    ben.over().await;
    assert_eq!(ben.times_told("no connection can be made"), 0, "said once");
    ben.engines.broken.store(false, Ordering::Relaxed);

    // The path between the two is never found, or lost for good.
    for (number, (found, end)) in [(false, CallEnd::NoPath), (true, CallEnd::PathLost)]
        .into_iter()
        .enumerate()
    {
        for one in [&ann, &ben] {
            one.engines.unreachable.store(!found, Ordering::Relaxed);
        }
        ann.call(direct);
        ben.ringing().await;
        ben.answer();
        if found {
            ann.talking(1).await;
            ben.talking(1).await;
        } else {
            wait("signals both ways", || {
                ann.engines.count() > number && ann.engines.last().has(&Did::Answer)
                    || ben.engines.last().has(&Did::Answer)
            })
            .await;
            ann.phase("connecting", |p| *p == CallPhase::Connecting)
                .await;
        }
        let engine = ben.engines.last();
        wait("a peer", || !engine.peers.lock().unwrap().is_empty()).await;
        engine.emit(MediaEvent::Lost {
            peer: engine.peer(),
        });
        ben.ended(end).await;
        ann.ended(end).await;
    }
    for one in [&ann, &ben] {
        one.engines.unreachable.store(false, Ordering::Relaxed);
    }
}

/// Every place a call can stand against what can cut it off from outside. Hanging up, declining, ringing out,
/// another device and what the engine reports have their own tests.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_that_is_cut_off_leaves_nobody_hanging() {
    let mut host = Host::start().await;
    let (mut ann, mut ben, direct) = pair(&host).await;

    // Both call before either hears a ring: one call, and both are in it.
    ann.call(direct);
    ben.call(direct);
    ann.talking(1).await;
    ben.talking(1).await;
    ann.hang_up();
    ann.over().await;
    ben.over().await;

    #[derive(Clone, Copy, Debug)]
    enum Cut {
        CallerQuits,
        CalleeQuits,
        ServerRestarts,
    }
    /// What someone then has on the screen.
    #[derive(Clone, Copy, Debug)]
    enum Then {
        Nothing,
        Calling,
        Rung,
        SaysLost,
    }
    use Cut::*;
    use Then::*;
    // Whether it was answered, what happens, then the caller's screen and the callee's. Who quit is looked at once
    // back.
    let rows = [
        (false, CallerQuits, Nothing, Nothing),
        // Quitting while it rings declines nothing: it rings again, and on other devices it never stopped.
        (false, CalleeQuits, Calling, Rung),
        (false, ServerRestarts, SaysLost, Nothing),
        (true, CallerQuits, Nothing, Nothing),
        (true, CalleeQuits, Nothing, Nothing),
        (true, ServerRestarts, SaysLost, SaysLost),
    ];
    for row in rows {
        let (answered, cut, callers, callees) = row;
        ann.call(direct);
        ben.ringing().await;
        if answered {
            ben.answer();
            ann.talking(1).await;
            ben.talking(1).await;
        }
        let quitter = match cut {
            CallerQuits => Some((&mut ann, &ben, callees)),
            CalleeQuits => Some((&mut ben, &ann, callers)),
            ServerRestarts => {
                host.restart().await;
                None
            }
        };
        if let Some((quitter, other, sees)) = quitter {
            quitter.person.stop();
            // The one who stays learns of it at once, long before the server would give up waiting.
            if matches!(sees, Nothing) {
                other.over().await;
            }
            quitter.person.restart().await;
            quitter.person.client.media(quitter.engines.factory());
            quitter.knows(direct).await;
        }
        for (one, then) in [(&ann, callers), (&ben, callees)] {
            match then {
                Nothing => one.over().await,
                Calling => {
                    one.phase("still calling", |p| *p == CallPhase::RingingOut)
                        .await;
                }
                Rung => {
                    one.ringing().await;
                }
                SaysLost => {
                    let words = "The call ended while this device had no connection.";
                    one.phase(words, |p| *p == CallPhase::Failed(words.into()))
                        .await;
                    assert!(one.engines.last().has(&Did::HangUp), "{row:?}");
                    one.hang_up();
                    one.over().await;
                }
            }
        }
        if matches!(callers, Calling) {
            ann.hang_up();
            ann.over().await;
            ben.over().await;
        }
    }
    // And calls work again.
    ann.call(direct);
    ben.ringing().await;
    ben.answer();
    ann.talking(1).await;
    ben.talking(1).await;
}

/// A real engine with a test pattern and a tone, and what it asked to have sent.
struct Real {
    engine: Arc<dyn CallMedia>,
    sent: Arc<Mutex<Vec<Signal>>>,
}

#[derive(Default)]
struct Reals(Arc<Mutex<Vec<Arc<Real>>>>);

impl Reals {
    fn factory(&self) -> MediaFactory {
        self.asking(Arc::new(|_| true))
    }

    /// Engines whose person is asked about each device, as `ask` says.
    fn asking(&self, ask: Ask) -> MediaFactory {
        let made = self.0.clone();
        // The test's server is "localhost". libwebrtc has no loopback interface to reach that from, so it gets the
        // address this computer has on its network, as people elsewhere would. Asking sends nothing.
        let route = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
        route.connect("192.0.2.1:9").expect("a network interface");
        let host = route.local_addr().unwrap().ip().to_string();
        Arc::new(move |mut config, events| {
            for server in &mut config.ice_servers {
                for url in &mut server.urls {
                    *url = url.replace("localhost", &host);
                }
            }
            let engine: Arc<dyn CallMedia> = Arc::from(synthetic_with(config, ask.clone())?);
            let sent = Arc::new(Mutex::new(Vec::new()));
            let record = sent.clone();
            engine.events(Box::new(move |event| {
                if let MediaEvent::Signal { signal, .. } = &event {
                    record.lock().unwrap().push(signal.clone());
                }
                events(event);
            }));
            made.lock().unwrap().push(Arc::new(Real {
                engine: engine.clone(),
                sent,
            }));
            Ok(engine)
        })
    }

    fn last(&self) -> Arc<Real> {
        self.0.lock().unwrap().last().expect("an engine").clone()
    }
}

/// Every candidate line the engine asked to have sent.
fn candidates(sent: &[Signal]) -> Vec<String> {
    sent.iter()
        .flat_map(|signal| match signal {
            Signal::Offer(sdp) | Signal::Answer(sdp) => sdp
                .lines()
                .filter(|line| line.starts_with("a=candidate:"))
                .map(str::to_owned)
                .collect(),
            Signal::Candidate { candidate, .. } => vec![candidate.clone()],
            Signal::Restart | Signal::Watching { .. } => Vec::new(),
        })
        .collect()
}

/// Connections take libwebrtc seconds, and finding out that a path is gone takes longer.
async fn eventually(who: &Caller, what: &str, is: impl Fn(&Call) -> bool) {
    let mut changes = who.person.client.changes();
    let settled = async {
        while !who.person.client.state().call.as_ref().is_some_and(&is) {
            changes.next().await.expect("the client runs");
        }
    };
    let settled = tokio::time::timeout(Duration::from_secs(60), settled).await;
    let call = who.person.client.state().call.clone();
    settled.unwrap_or_else(|_| panic!("{} waited for: {what}\n{call:?}", who.person.name));
}

/// What a Mac does while it asks about the microphone: the question stays open for as long as the person likes. The
/// call connects and one can listen; the microphone joins when it may.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_does_not_wait_for_the_microphone_question() {
    let host = Host::start().await;
    let (ann, ben, direct) = pair(&host).await;
    // Who is asked (the caller or who answers), what they say first, and whether they mute while still asked.
    for (asked, first, mutes) in [
        (0, true, false),
        (1, true, false),
        (1, false, false),
        (0, true, true),
    ] {
        let name = format!("asked {asked}, saying {first}, muting: {mutes}");
        let (answer, answers) = std::sync::mpsc::channel::<bool>();
        let answers = Mutex::new(answers);
        let ask: Ask = Arc::new(move |kind| {
            kind != DeviceKind::Microphone || answers.lock().unwrap().recv().unwrap_or(false)
        });
        let engines = [Reals::default(), Reals::default()];
        for (at, who) in [&ann, &ben].into_iter().enumerate() {
            let factory = match at == asked {
                true => engines[at].asking(ask.clone()),
                false => engines[at].factory(),
            };
            who.person.client.media(factory);
        }
        let (slow, other) = match asked {
            0 => (&ann, &ben),
            _ => (&ben, &ann),
        };
        ann.call(direct);
        ben.ringing().await;
        ben.answer();
        eventually(slow, &format!("{name}: listening, still asked"), |c| {
            c.access.get(&DeviceKind::Microphone) == Some(&Access::Asking)
                && c.peers.len() == 1
                && c.peers.iter().all(|p| p.connected && p.speaking)
        })
        .await;
        eventually(other, &format!("{name}: connected"), |c| {
            matches!(c.phase, CallPhase::Active { .. })
        })
        .await;
        if mutes {
            slow.act(OrgAction::SetMicrophone(false));
            slow.sees("muted", |c| (!c.microphone).then_some(())).await;
        }
        answer.send(first).unwrap();
        if !first {
            eventually(slow, &format!("{name}: going on without"), |c| {
                !c.microphone && c.access.get(&DeviceKind::Microphone) == Some(&Access::Refused)
            })
            .await;
            eventually(other, &format!("{name}: told"), |c| {
                c.peers.iter().all(|p| p.connected && !p.microphone)
            })
            .await;
            // Switched on again: asked again, and this time allowed.
            slow.act(OrgAction::SetMicrophone(true));
            answer.send(true).unwrap();
        }
        // It joins when it is ready, unless it was muted meanwhile: then it stays off.
        eventually(slow, &format!("{name}: the microphone is in"), |c| {
            c.microphone != mutes && c.access.is_empty()
        })
        .await;
        eventually(other, &format!("{name}: heard"), |c| {
            c.peers
                .iter()
                .all(|p| p.speaking != mutes && p.microphone != mutes)
        })
        .await;
        ann.hang_up();
        ann.over().await;
        ben.over().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn real_engines_talk_through_the_relay_and_find_it_again() {
    let mut host = Host::start().await;
    let (ann, ben, direct) = pair(&host).await;
    let engines = [Reals::default(), Reals::default()];
    for (who, reals) in [&ann, &ben].into_iter().zip(&engines) {
        who.person.client.media(reals.factory());
    }
    // Every app then relays, and hands out nothing but relayed addresses.
    let settings = [
        (keys::CALLS_ROUTE, Value::Text("server".into())),
        (keys::CALLS_MAX_VIDEO_HEIGHT, Value::Number(180)),
    ];
    ann.set(&settings).await;
    ben.has(&settings.map(|(key, value)| (key.to_owned(), value)))
        .await;
    ann.call(direct);
    ben.ringing().await;
    ben.answer();
    let sounds = |c: &Call| c.peers.iter().all(|p| p.connected && p.speaking);
    for who in [&ann, &ben] {
        eventually(who, "connected, with sound arriving", |c| {
            c.peers.len() == 1 && sounds(c)
        })
        .await;
    }
    // Pictures arrive too.
    ann.act(OrgAction::SetCamera(true));
    let ben_engine = engines[1].last();
    let (seen, pictures) = std::sync::mpsc::channel();
    let ann_device = ben.sees("ann's device", |c| Some(c.peers[0].device.clone()));
    let watch = ben_engine.engine.watch(
        Source::PeerCamera(ann_device.await),
        Box::new(move |frame| {
            // Blue, B first.
            if frame.bytes[0] > 200 && frame.bytes[2] < 60 {
                let _ = seen.send(frame.height);
            }
        }),
    );
    let mut height = 0;
    wait("ann's picture", || {
        pictures.try_recv().is_ok_and(|lines| {
            height = lines;
            true
        })
    })
    .await;
    assert!(height <= 180, "{height} lines");
    drop(watch);
    // Nobody at ben looks any more: ann is told, over the same sealed signals.
    let looks = |camera: bool| move |signal: &Signal| matches!(signal, Signal::Watching { camera: shown, .. } if *shown == camera);
    wait("ben saying he looks no more", || {
        let sent = ben_engine.sent.lock().unwrap();
        sent.iter()
            .rev()
            .find(|s| looks(false)(s) || looks(true)(s))
            .is_some_and(looks(false))
    })
    .await;

    let relayed = |when: &str| {
        for reals in &engines {
            let real = reals.last();
            let lines = candidates(&real.sent.lock().unwrap());
            assert!(!lines.is_empty(), "{when}: no candidate");
            for line in lines {
                let words: Vec<&str> = line.split_whitespace().collect();
                assert_eq!(words[4], "192.0.2.1", "{when}: {line}");
                assert!(line.contains("typ relay"), "{when}: {line}");
            }
        }
    };
    relayed("at first");
    // What the server relayed of the call passed the call port both ways.
    let (sound, people) = counted(&host).await;
    assert!(sound.up > 0 && sound.down > 0, "{sound:?}");
    assert_eq!(people, 2);

    // The relay goes: both notice, and find a way again once it is back.
    let before: Vec<usize> = engines
        .iter()
        .map(|reals| reals.last().sent.lock().unwrap().len())
        .collect();
    host.stop_relay().await;
    for who in [&ann, &ben] {
        eventually(who, "the path gone", |c| {
            c.peers.iter().any(|p| !p.connected)
        })
        .await;
    }
    host.start_relay().await;
    for who in [&ann, &ben] {
        eventually(who, "connected again, with sound", |c| {
            c.peers.len() == 1 && sounds(c)
        })
        .await;
    }
    relayed("after the restart");
    let restarted = engines.iter().zip(before).any(|(reals, before)| {
        let sent = reals.last().sent.lock().unwrap().clone();
        sent[before..]
            .iter()
            .any(|signal| matches!(signal, Signal::Offer(_)))
    });
    assert!(restarted, "a new offer for a new path");
    ann.hang_up();
    ann.over().await;
    ben.over().await;
    wait("nobody left in a call", || {
        host.server.app.calls.active() == 0
    })
    .await;
    assert_eq!(counted(&host).await.1, 0);
}

/// The bytes of relayed calls the server has counted, and the people in a call.
async fn counted(host: &Host) -> (oniontato_admin_api::Flow, u32) {
    let live: oniontato_admin_api::Live = host
        .server
        .admin(reqwest::Method::GET, "live", oniontato_admin_api::Ack {})
        .await;
    let calls = oniontato_admin_api::Traffic::Calls as i32;
    let split = live.splits.iter().find(|s| s.traffic == calls);
    (split.and_then(|s| s.total).unwrap(), live.people_in_calls)
}

/// A way through the relay with the credentials the server gave this person's engine.
async fn way(
    host: &Host,
    engine: &Engine,
) -> (::turn::client::Client, Arc<dyn Conn + Send + Sync>) {
    let server = engine
        .config
        .ice_servers
        .iter()
        .find(|s| !s.username.is_empty())
        .expect("credentials for the relay");
    let address = format!("127.0.0.1:{}", host.server.app.cfg.call_port);
    let client = ::turn::client::Client::new(::turn::client::ClientConfig {
        stun_serv_addr: address.clone(),
        turn_serv_addr: address,
        username: server.username.clone(),
        password: server.credential.clone(),
        realm: "oniontato".into(),
        software: String::new(),
        rto_in_ms: 0,
        conn: Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap()),
        vnet: None,
    })
    .await
    .unwrap();
    client.listen().await.unwrap();
    let conn: Arc<dyn Conn + Send + Sync> = Arc::new(client.allocate().await.unwrap());
    (client, conn)
}

/// The next datagram.
async fn hears(conn: &dyn Conn) -> Vec<u8> {
    let mut buf = [0; 1500];
    let heard = tokio::time::timeout(PATIENCE, conn.recv_from(&mut buf));
    let (read, _) = heard.await.expect("a datagram").unwrap();
    buf[..read].to_vec()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relayed_call_gets_the_share_the_org_set() {
    const DATAGRAMS: usize = 40;
    let host = Host::start().await;
    let (ann, ben, direct) = pair(&host).await;
    // What gets through of 40 kB sent at once. The least an org can set is 12.5 kB each second.
    for (bits_per_second, through) in [(100_000, 8..=20), (20_000_000, DATAGRAMS..=DATAGRAMS)] {
        ann.set(&[(
            keys::CALLS_RELAY_BANDWIDTH_BPS,
            Value::Number(bits_per_second),
        )])
        .await;
        ann.call(direct);
        ben.ringing().await;
        ben.answer();
        ann.talking(1).await;
        ben.talking(1).await;
        let (_one, from) = way(&host, &ann.engines.last()).await;
        let (_other, to) = way(&host, &ben.engines.last()).await;
        // Each lets the other in.
        let (a, b) = (from.local_addr().unwrap(), to.local_addr().unwrap());
        from.send_to(b"in", b).await.unwrap();
        to.send_to(b"in", a).await.unwrap();
        assert_eq!(hears(&*from).await, b"in");

        for _ in 0..DATAGRAMS {
            from.send_to(&[7; 1000], b).await.unwrap();
        }
        let mut arrived = 0;
        // Asked again until it fits into what the call has left.
        let counted = async {
            loop {
                from.send_to(b"done", b).await.unwrap();
                let mut buf = [0; 1500];
                let next = tokio::time::timeout(Duration::from_millis(50), to.recv_from(&mut buf));
                if let Ok(heard) = next.await {
                    match &buf[..heard.unwrap().0] {
                        b"done" => return,
                        [7, ..] => arrived += 1,
                        _ => {}
                    }
                }
            }
        };
        tokio::time::timeout(PATIENCE, counted)
            .await
            .expect("the last word");
        assert!(
            through.contains(&arrived),
            "{bits_per_second} bit/s let {arrived} through"
        );
        ann.hang_up();
        ann.over().await;
        ben.over().await;
    }
}
