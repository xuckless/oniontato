//! Real engines on this computer, with synthetic pictures and sound and no server between them.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::{
    Access, Ask, CallMedia, DeviceKind, Error, IceServer, LAST_KEY_OPENS, MediaConfig, MediaEvent,
    Signal, Source, Watch,
    engine::{clear, older},
    save, synthetic, synthetic_with,
};

const PATIENCE: Duration = Duration::from_secs(20);
const HEIGHT: u32 = 180;
const FPS: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Seen {
    Blue,
    Green,
    Red,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Fact {
    Connected,
    Heard,
    Camera(Seen),
    Screen(Seen),
}

enum News {
    Event(MediaEvent),
    Frame(Fact, u8, u32),
}

/// Packets, sound energy and pictures that have ever arrived, for the microphone, the camera and the screen.
type Arrived = [(u64, f64, u64); 3];

/// Engines numbered from 0, each other's only peers. Their signals are carried while something is waited for.
struct Mesh {
    engines: Vec<Option<Box<dyn CallMedia>>>,
    news: Receiver<(usize, News)>,
    /// (who, about whom, what).
    facts: HashSet<(usize, u8, Fact)>,
    signals: Vec<Signal>,
    /// (who, which device, where it stands), in order.
    access: Vec<(usize, DeviceKind, Access)>,
    /// (who, from whom).
    arrived: HashMap<(usize, u8), Arrived>,
    tallest: u32,
    /// The newest height of each picture: (who, from whom, the screen's).
    heights: HashMap<(usize, u8, bool), u32>,
    /// What is being looked at, by the same.
    watches: HashMap<(usize, u8, bool), Watch>,
    frames: Sender<(usize, News)>,
}

fn seen(bytes: &[u8]) -> Option<Seen> {
    // Compression shifts the colours a little.
    match bytes.get(..3)? {
        [200..=255, ..60, ..60] => Some(Seen::Blue),
        [..60, 200..=255, ..60] => Some(Seen::Green),
        [..60, ..60, 200..=255] => Some(Seen::Red),
        _ => None,
    }
}

/// The formats of a description's pictures, in the order it prefers them.
fn pictures(sdp: &str) -> Vec<&str> {
    let mut formats = Vec::new();
    for section in sdp.split("\nm=").filter(|s| s.starts_with("video ")) {
        let payloads = section.lines().next().unwrap().split(' ').skip(3);
        formats.extend(payloads.map(|payload| {
            let key = format!("a=rtpmap:{payload} ");
            let name = section.lines().find_map(|line| line.strip_prefix(&key));
            name.expect("a named format").split('/').next().unwrap()
        }));
    }
    formats
}

/// Both of the connection's pictures are offered or accepted as VP8 before all else, and as nothing patented.
fn only_free(sdp: &str) {
    let formats = pictures(sdp);
    assert_eq!(formats.first(), Some(&"VP8"), "{sdp}");
    let free = ["VP8", "VP9", "AV1", "rtx", "red", "ulpfec", "flexfec-03"];
    assert!(formats.iter().all(|f| free.contains(f)), "{formats:?}");
    assert!(!sdp.contains("H264") && !sdp.contains("H265"), "{sdp}");
}

type Start<'a> = &'a dyn Fn(MediaConfig) -> Result<Box<dyn CallMedia>, Error>;

/// The key of `sender`'s frames in `epoch`, as a group would give it out.
fn key(sender: usize, epoch: u64) -> [u8; 32] {
    [(sender as u64 + 16 * epoch) as u8 + 1; 32]
}

/// Keys for `count` engines, each holding every one's of epoch 0.
fn give_keys(engine: &dyn CallMedia, me: usize, count: usize) {
    for sender in 0..count {
        let of = [sender as u8];
        let of = (sender != me).then_some(&of[..]);
        engine.set_key(of, 0, &key(sender, 0)).unwrap();
    }
}

fn engine(
    me: usize,
    start: Start,
    config: MediaConfig,
    news: Sender<(usize, News)>,
) -> Box<dyn CallMedia> {
    let engine = start(config).unwrap();
    engine.events(Box::new(move |event| {
        let _ = news.send((me, News::Event(event)));
    }));
    engine
}

impl Mesh {
    fn new(count: usize, relay_only: bool) -> Self {
        Self::with(
            count,
            MediaConfig {
                relay_only,
                ..MediaConfig::default()
            },
        )
    }

    fn with(count: usize, config: MediaConfig) -> Self {
        Self::of(&vec![&synthetic as Start; count], config)
    }

    /// One engine for each of `starts`, every one a peer of every other.
    fn of(starts: &[Start], config: MediaConfig) -> Self {
        let mesh = Self::apart(starts, config);
        for me in 0..starts.len() {
            for peer in me + 1..starts.len() {
                mesh.connect(me, peer);
            }
        }
        mesh
    }

    /// Makes two of them peers.
    fn connect(&self, a: usize, b: usize) {
        for (me, peer) in [(a, b), (b, a)] {
            self.at(me).add_peer(&[peer as u8], me < peer).unwrap();
        }
    }

    /// One engine for each of `starts`, every one holding every key of epoch 0, none connected yet.
    fn apart(starts: &[Start], config: MediaConfig) -> Self {
        let count = starts.len();
        let (sender, news) = channel();
        // A config that names caps keeps them.
        let or = |named: u32, small: u32| if named == 0 { small } else { named };
        let config = MediaConfig {
            max_height: or(config.max_height, HEIGHT),
            max_fps: or(config.max_fps, FPS),
            ..config
        };
        let engines: Vec<_> = (0..count)
            .map(|me| Some(engine(me, starts[me], config.clone(), sender.clone())))
            .collect();
        for (me, engine) in engines.iter().flatten().enumerate() {
            give_keys(&**engine, me, count);
        }
        let mut mesh = Self {
            engines,
            news,
            facts: HashSet::new(),
            signals: Vec::new(),
            access: Vec::new(),
            arrived: HashMap::new(),
            tallest: 0,
            heights: HashMap::new(),
            watches: HashMap::new(),
            frames: sender,
        };
        for me in 0..count {
            for peer in (0..count as u8).filter(|peer| usize::from(*peer) != me) {
                mesh.look(me, peer, false);
                mesh.look(me, peer, true);
            }
        }
        mesh
    }

    /// `me` shows `peer`'s camera or screen from now on.
    fn look(&mut self, me: usize, peer: u8, screen: bool) {
        type Which = (fn(Vec<u8>) -> Source, fn(Seen) -> Fact);
        let (source, fact): Which = match screen {
            false => (Source::PeerCamera, Fact::Camera),
            true => (Source::PeerScreen, Fact::Screen),
        };
        let sender = self.frames.clone();
        let show = move |frame: crate::VideoFrame| {
            if let Some(seen) = seen(&frame.bytes) {
                let news = News::Frame(fact(seen), peer, frame.height);
                let _ = sender.send((me, news));
            }
        };
        let watch = self.at(me).watch(source(vec![peer]), Box::new(show));
        self.watches.insert((me, peer, screen), watch);
    }

    fn at(&self, who: usize) -> &dyn CallMedia {
        self.engines[who].as_deref().unwrap()
    }

    fn all(&self, act: impl Fn(&dyn CallMedia)) {
        self.engines.iter().flatten().for_each(|e| act(&**e));
    }

    /// Carries one piece of news and says what it was.
    fn carry(&mut self, until: Instant) -> Option<(usize, u8, Fact)> {
        let left = until.saturating_duration_since(Instant::now());
        let (me, news) = self.news.recv_timeout(left).ok()?;
        let fact = match news {
            News::Frame(fact, peer, height) => {
                self.tallest = self.tallest.max(height);
                let screen = matches!(fact, Fact::Screen(_));
                self.heights.insert((me, peer, screen), height);
                Some((me, peer, fact))
            }
            News::Event(MediaEvent::Signal { peer, signal }) => {
                self.signals.push(signal.clone());
                if let Some(to) = &self.engines[peer[0] as usize] {
                    // An engine that hung up takes no more.
                    let _ = to.signal(&[me as u8], signal);
                }
                None
            }
            News::Event(MediaEvent::Connected { peer }) => Some((me, peer[0], Fact::Connected)),
            News::Event(MediaEvent::Level {
                peer: Some(peer),
                level,
            }) if level > 0.05 => Some((me, peer[0], Fact::Heard)),
            News::Event(MediaEvent::Problem { message }) => panic!("{me}: {message}"),
            News::Event(MediaEvent::Received {
                peer,
                place,
                packets,
                energy,
                frames,
            }) => {
                self.arrived.entry((me, peer[0])).or_default()[place] = (packets, energy, frames);
                None
            }
            News::Event(MediaEvent::Device { kind, access }) => {
                self.access.push((me, kind, access));
                None
            }
            News::Event(_) => None,
        };
        self.facts.extend(fact.clone());
        Some(fact.unwrap_or((me, me as u8, Fact::Connected)))
    }

    /// Carries everything for `long`, then says what was learned.
    fn watched(&mut self, long: Duration) -> HashSet<(usize, u8, Fact)> {
        self.facts.clear();
        let until = Instant::now() + long;
        while self.carry(until).is_some() {}
        self.facts.clone()
    }

    /// Waits until every camera (or screen) that `who` gets from `of` is `lines` tall, then sees that it stays so.
    fn keeps(&mut self, who: &[usize], of: &[u8], screen: bool, lines: u32) {
        let wanted: Vec<_> = who
            .iter()
            .flat_map(|me| of.iter().map(move |peer| (*me, *peer, screen)))
            .filter(|(me, peer, _)| *me != usize::from(*peer))
            .collect();
        let are = |mesh: &Self| wanted.iter().all(|at| mesh.heights.get(at) == Some(&lines));
        let until = Instant::now() + PATIENCE;
        while !are(self) {
            assert!(self.carry(until).is_some(), "{lines}: {:?}", self.heights);
        }
        let until = Instant::now() + LOOK;
        while self.carry(until).is_some() {
            assert!(are(self), "{lines}: {:?}", self.heights);
        }
    }

    /// Whether `who` got any sound or picture from `of`.
    fn got(facts: &HashSet<(usize, u8, Fact)>, who: usize, of: u8) -> bool {
        facts
            .iter()
            .any(|(me, peer, fact)| (*me, *peer) == (who, of) && *fact != Fact::Connected)
    }

    /// Everyone talks and shows their camera.
    fn speak(&self) {
        self.all(|engine| {
            engine.set_microphone(true).unwrap();
            engine.set_camera(true).unwrap();
        });
    }

    /// Until every one of `who` knows every one of `facts` of every other.
    fn until(&mut self, who: &[usize], facts: &[Fact]) {
        let until = Instant::now() + PATIENCE;
        let wanted: HashSet<_> = who
            .iter()
            .flat_map(|me| {
                who.iter()
                    .filter(move |peer| *peer != me)
                    .map(move |p| (*me, *p))
            })
            .flat_map(|(me, peer)| facts.iter().map(move |f| (me, peer as u8, f.clone())))
            .collect();
        while !wanted.is_subset(&self.facts) {
            let missing = |mesh: &Self| wanted.difference(&mesh.facts).cloned().collect::<Vec<_>>();
            assert!(self.carry(until).is_some(), "missing {:?}", missing(self));
        }
    }
}

#[test]
fn two_people_hear_and_see_each_other_within_the_caps() {
    let mut mesh = Mesh::new(2, false);
    mesh.until(&[0, 1], &[Fact::Connected]);
    mesh.all(|engine| engine.set_microphone(true).unwrap());
    mesh.until(&[0, 1], &[Fact::Heard]);
    mesh.all(|engine| engine.set_camera(true).unwrap());
    mesh.until(&[0, 1], &[Fact::Camera(Seen::Blue)]);
    let described: Vec<&String> = mesh
        .signals
        .iter()
        .filter_map(|signal| match signal {
            Signal::Offer(sdp) | Signal::Answer(sdp) => Some(sdp),
            _ => None,
        })
        .collect();
    assert_eq!(described.len(), 2);
    for sdp in described {
        // Sound levels were seen above without it: they are measured on what has been opened.
        assert!(!sdp.contains("ssrc-audio-level"), "{sdp}");
        assert!(sdp.contains("cbr=1"), "{sdp}");
        only_free(sdp);
    }
    mesh.all(|engine| engine.set_screen(true).unwrap());
    mesh.until(&[0, 1], &[Fact::Screen(Seen::Green)]);
    // Neither picture ever came under the other's name.
    let wrong = [Fact::Camera(Seen::Green), Fact::Screen(Seen::Blue)];
    assert!(mesh.facts.iter().all(|(_, _, fact)| !wrong.contains(fact)));

    let (mut frames, began) = (0, Instant::now());
    let until = began + Duration::from_secs(2);
    while let Some(fact) = mesh.carry(until) {
        frames += u32::from(fact == (0, 1, Fact::Camera(Seen::Blue)));
    }
    assert!(frames > 0 && frames <= 2 * FPS + 2, "{frames} in 2 s");
    assert!(mesh.tallest <= HEIGHT, "{} lines", mesh.tallest);

    mesh.at(1)
        .choose(DeviceKind::Camera, Some("Test two".into()))
        .unwrap();
    mesh.until(&[1], &[]);
    let until = Instant::now() + PATIENCE;
    while mesh.carry(until).expect("the other camera") != (0, 1, Fact::Camera(Seen::Red)) {}
}

/// An app from before offers and accepts H.264, and puts it first: whichever side it is on, pictures still go both ways.
#[test]
fn an_app_that_offers_h264_first_still_gets_a_picture() {
    // Each row: who is the older one. 0 offers.
    for (name, starts, old) in [
        ("it offers", [&older as Start, &synthetic], 0),
        ("it answers", [&synthetic, &older], 1),
    ] {
        let mut mesh = Mesh::of(&starts, MediaConfig::default());
        mesh.speak();
        mesh.until(&[0, 1], &[Fact::Camera(Seen::Blue)]);
        let first = |of: fn(&Signal) -> Option<&String>| mesh.signals.iter().find_map(of).unwrap();
        let offer = first(|s| match s {
            Signal::Offer(sdp) => Some(sdp),
            _ => None,
        });
        let answer = first(|s| match s {
            Signal::Answer(sdp) => Some(sdp),
            _ => None,
        });
        let theirs = [offer, answer][old];
        only_free([offer, answer][1 - old]);
        // It did offer it: a library without H.264 has nothing to show here, and these two lines go with it.
        if old == 0 {
            assert_eq!(pictures(theirs)[0], "H264", "{name}: {theirs}");
        }
    }
}

/// Behind an HTTP tunnel the server's call port gets nothing through: whoever can reach each other still does, at once.
#[test]
fn a_call_port_that_never_answers_does_not_hold_up_a_direct_call() {
    // Bound and never read: what is sent there goes nowhere.
    let hole = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = hole.local_addr().unwrap();
    let began = Instant::now();
    let mut mesh = Mesh::with(
        2,
        MediaConfig {
            ice_servers: vec![
                IceServer {
                    urls: vec![format!("stun:{address}")],
                    ..IceServer::default()
                },
                IceServer {
                    urls: vec![
                        format!("turn:{address}?transport=udp"),
                        "turn:tunnel.invalid:3478?transport=udp".into(),
                    ],
                    username: "call:device".into(),
                    credential: "secret".into(),
                },
            ],
            ..MediaConfig::default()
        },
    );
    mesh.until(&[0, 1], &[Fact::Connected]);
    // Far below the time after which a connection is tried again.
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
}

#[test]
fn three_people_and_two_go_on_without_the_third() {
    let mut mesh = Mesh::new(3, false);
    mesh.all(|engine| {
        engine.set_microphone(true).unwrap();
        engine.set_camera(true).unwrap();
    });
    let all = [Fact::Connected, Fact::Heard, Fact::Camera(Seen::Blue)];
    mesh.until(&[0, 1, 2], &all);
    mesh.at(0).remove_peer(&[2]);
    mesh.at(1).remove_peer(&[2]);
    mesh.at(2).hang_up();
    let refused = mesh.at(2).set_camera(false);
    // The engine ends on its own thread; from then on it says so.
    let until = Instant::now() + PATIENCE;
    let mut refused = refused.is_err();
    while !refused {
        assert!(Instant::now() < until, "it hangs up");
        refused = mesh.at(2).set_camera(false).is_err();
        std::thread::yield_now();
    }
    mesh.engines[2] = None;
    // Fresh facts: the two still hear and see each other.
    mesh.facts.clear();
    mesh.until(&[0, 1], &all[1..]);
}

#[test]
fn a_hidden_device_offers_no_address() {
    let mut mesh = Mesh::new(2, true);
    let until = Instant::now() + Duration::from_secs(2);
    while mesh.carry(until).is_some() {}
    let texts: Vec<&str> = mesh
        .signals
        .iter()
        .filter_map(|signal| match signal {
            Signal::Offer(text) | Signal::Answer(text) => Some(&text[..]),
            Signal::Candidate { candidate, .. } => Some(&candidate[..]),
            Signal::Restart | Signal::Watching { .. } => None,
        })
        .collect();
    assert_eq!(texts.len(), 2, "an offer, an answer and no candidate");
    for text in texts {
        assert!(!text.contains("a=candidate"));
        // "Nowhere", and the session's own name, which libwebrtc always writes as this computer.
        let addresses = text.match_indices("IP4 ").map(|(at, _)| &text[at + 4..]);
        for address in addresses {
            assert!(address.starts_with("0.0.0.0") || address.starts_with("127.0.0.1"));
        }
        assert!(!text.contains("IP6"));
    }
    // And with nothing to relay through, nothing gets to the other: whatever is switched on, and looked at.
    switch(&mesh, 0, true);
    let got = arrived(&mut mesh, 1, 0);
    assert_eq!(got, Arrived::default(), "relayed only, without a relay");
    assert!(mesh.facts.is_empty(), "{:?}", mesh.facts);
}

/// What a call of each size sends arrives at that size, and follows people who come and go.
#[test]
#[cfg_attr(
    windows,
    ignore = "GitHub's Windows computers are too slow for six: they step down, as they should"
)]
fn the_picture_follows_how_many_there_are() {
    let starts: [Start; 6] = [&synthetic; 6];
    let config = MediaConfig {
        max_height: 1080,
        max_fps: 30,
        ..MediaConfig::default()
    };
    let mut mesh = Mesh::apart(&starts, config);
    mesh.all(|engine| engine.set_camera(true).unwrap());
    for a in 0..6 {
        for b in a + 1..6 {
            mesh.connect(a, b);
        }
    }
    let six = [0, 1, 2, 3, 4, 5];
    mesh.keeps(&[0, 1, 2, 3, 4, 5], &six, false, 360);

    // The screen keeps its size, and our camera gives up beside it.
    mesh.at(0).set_screen(true).unwrap();
    mesh.keeps(&[1, 2, 3, 4, 5], &[0], true, 1080);
    mesh.keeps(&[1, 2], &[0], false, 180);
    mesh.at(0).set_screen(false).unwrap();
    mesh.keeps(&[1, 2], &[0], false, 360);

    for gone in 2..6 {
        mesh.at(0).remove_peer(&[gone]);
        mesh.at(1).remove_peer(&[gone]);
        mesh.engines[usize::from(gone)] = None;
    }
    // Two are left to libwebrtc, which climbs in steps: past what a group sends, sooner or later.
    let until = Instant::now() + 3 * PATIENCE;
    let pair = [(0, 1, false), (1, 0, false)];
    while !pair.iter().all(|at| mesh.heights.get(at) > Some(&360)) {
        assert!(mesh.carry(until).is_some(), "{:?}", mesh.heights);
    }
}

#[test]
fn what_nobody_looks_at_is_not_sent_and_is_back_when_looked_at() {
    let mut mesh = Mesh::new(2, false);
    switch(&mesh, 0, true);
    mesh.until(&[0, 1], &[Fact::Connected]);
    arriving(&mut mesh, 1, 0);
    mesh.watches.remove(&(1, 0, false));
    mesh.watched(SETTLED);
    let before = arrived(&mut mesh, 1, 0);
    let after = arrived(&mut mesh, 1, 0);
    assert_eq!(
        before[1].2, after[1].2,
        "the camera: {before:?} then {after:?}"
    );
    // The sound and the screen, which is still looked at, go on.
    assert!(
        after[0].1 > before[0].1 && after[2].2 > before[2].2,
        "{before:?} {after:?}"
    );

    mesh.facts.clear();
    let looked = Instant::now();
    mesh.look(1, 0, false);
    let until = looked + PATIENCE;
    while !mesh.facts.contains(&(1, 0, Fact::Camera(Seen::Blue))) {
        assert!(
            mesh.carry(until).is_some(),
            "the picture does not come back"
        );
    }
    let back = looked.elapsed();
    println!("the picture is back after {back:?}");
    assert!(back < Duration::from_secs(2), "{back:?}");
}

#[test]
fn a_still_and_a_clip_are_saved() {
    let folder = tempfile::tempdir().unwrap();
    let engine = synthetic(MediaConfig::default()).unwrap();
    // What the app records. Unoptimised, shrinking one of these pictures can take a good part of a second.
    let length = Duration::from_secs(3);
    let nothing = save(&*engine, Source::OwnCamera, length, folder.path(), "none");
    assert!(matches!(nothing, Err(Error::NotFound(_))));

    engine.set_camera(true).unwrap();
    let saved = save(&*engine, Source::OwnCamera, length, folder.path(), "ann").unwrap();
    let still = image::open(&saved.still).unwrap().into_rgba8();
    assert_eq!(still.dimensions(), (1920, 1080));
    let [red, green, blue, _] = still.get_pixel(0, 0).0;
    assert!(red < 60 && green < 60 && blue > 200);
    let file = std::io::BufReader::new(std::fs::File::open(&saved.clip).unwrap());
    let clip = image::codecs::gif::GifDecoder::new(file).unwrap();
    let frames = image::AnimationDecoder::into_frames(clip)
        .collect_frames()
        .unwrap();
    assert!(frames.len() > 1);
    let shown: Duration = frames.iter().map(|f| Duration::from(f.delay())).sum();
    // It starts with the first picture, a moment after it was asked for, and may run over by what one picture takes to
    // shrink, which unoptimised is long.
    assert!(shown > length / 2 && shown < 2 * length, "{shown:?}");
}

/// Long enough for sound and pictures to show, were any getting through.
const LOOK: Duration = Duration::from_secs(3);

#[test]
fn frames_open_only_with_their_senders_key() {
    // Sixteen epochs on is the same place in the ring: the wrong key takes the right one's place at once.
    let wrong = |mesh: &Mesh| mesh.at(1).set_key(Some(&[0]), 16, &[99; 32]).unwrap();
    let unchanged = |_: &Mesh| {};
    // Each row: how 0 is made, what is done to the keys, and whether 0 still sees what 1 seals.
    for (name, first, change, read_back) in [
        (
            "1 holds a wrong key for 0",
            &synthetic as Start,
            wrong as fn(&Mesh),
            true,
        ),
        // It can't read sealed frames either: their sound decodes to noise, and no picture at all.
        ("0 sends clear frames", &clear, unchanged, false),
    ] {
        let mut mesh = Mesh::of(&[first, &synthetic], MediaConfig::default());
        change(&mesh);
        mesh.speak();
        mesh.until(&[0, 1], &[Fact::Connected]);
        let facts = mesh.watched(LOOK);
        assert!(!Mesh::got(&facts, 1, 0), "{name}: {facts:?}");
        let seen = facts.contains(&(0, 1, Fact::Camera(Seen::Blue)));
        assert_eq!(seen, read_back, "{name}: {facts:?}");
    }
}

#[test]
fn the_key_before_opens_only_for_a_while() {
    let mut mesh = Mesh::new(2, false);
    mesh.speak();
    let both = [Fact::Heard, Fact::Camera(Seen::Blue)];
    mesh.until(&[0, 1], &both);
    // Only the receiver has moved on: what still comes under the key before opens.
    let changed = Instant::now();
    mesh.at(1).set_key(Some(&[0]), 1, &key(0, 1)).unwrap();
    mesh.facts.clear();
    mesh.until(&[0, 1], &both);
    assert!(changed.elapsed() < LAST_KEY_OPENS, "too slow to tell");
    while mesh.carry(changed + LAST_KEY_OPENS + LOOK / 3).is_some() {}
    let facts = mesh.watched(LOOK);
    assert!(!Mesh::got(&facts, 1, 0), "{facts:?}");
    assert!(Mesh::got(&facts, 0, 1));
    // The sender follows.
    mesh.at(0).set_key(None, 1, &key(0, 1)).unwrap();
    mesh.facts.clear();
    mesh.until(&[0, 1], &both);
}

#[test]
fn one_left_out_of_a_new_epoch_gets_nothing_and_the_others_go_on() {
    let mut mesh = Mesh::new(3, false);
    mesh.speak();
    let both = [Fact::Heard, Fact::Camera(Seen::Blue)];
    mesh.until(&[0, 1, 2], &both);
    for me in 0..2 {
        mesh.at(me).set_key(None, 1, &key(me, 1)).unwrap();
        let other = 1 - me;
        mesh.at(me)
            .set_key(Some(&[other as u8]), 1, &key(other, 1))
            .unwrap();
    }
    // What was on its way has arrived, and been played, by then.
    mesh.watched(LOOK / 3);
    mesh.facts.clear();
    mesh.until(&[0, 1], &both);
    let facts = mesh.watched(LOOK);
    assert!(
        !Mesh::got(&facts, 2, 0) && !Mesh::got(&facts, 2, 1),
        "{facts:?}"
    );
}

/// Past what was still on its way when something was switched off.
const SETTLED: Duration = Duration::from_secs(1);

/// Carries until `who`'s `kind` says `access`.
fn until_access(mesh: &mut Mesh, wanted: (usize, DeviceKind, Access)) {
    let until = Instant::now() + PATIENCE;
    while !mesh.access.contains(&wanted) {
        assert!(mesh.carry(until).is_some(), "{wanted:?}: {:?}", mesh.access);
    }
}

/// Engine 0 is asked about one device and the person takes their time; engine 1 is not asked. Returns both, and where
/// the answers go.
fn asked_about(kind: DeviceKind) -> (Mesh, Sender<bool>) {
    let (answer, answers) = channel();
    let answers = Mutex::new(answers);
    let ask: Ask =
        Arc::new(move |asked| asked != kind || answers.lock().unwrap().recv().unwrap_or(false));
    let slow = move |config| synthetic_with(config, ask.clone());
    let mesh = Mesh::of(&[&slow, &synthetic], MediaConfig::default());
    mesh.speak();
    (mesh, answer)
}

#[test]
fn a_call_connects_while_a_device_is_asked_about_and_the_device_joins_later() {
    // Each row: the device 0 is asked about, and the place 1 gets nothing in until the answer is yes.
    for (kind, held_back) in [
        (DeviceKind::Microphone, Some(0)),
        (DeviceKind::Camera, Some(1)),
        (DeviceKind::Speaker, None),
    ] {
        let (mut mesh, answer) = asked_about(kind);
        until_access(&mut mesh, (0, kind, Access::Asking));
        mesh.until(&[0, 1], &[Fact::Connected]);
        // 0 hears and sees 1 meanwhile.
        let both = [Fact::Heard, Fact::Camera(Seen::Blue)];
        let until = Instant::now() + PATIENCE;
        while !both.iter().all(|f| mesh.facts.contains(&(0, 1, f.clone()))) {
            assert!(mesh.carry(until).is_some(), "{kind:?}: {:?}", mesh.facts);
        }
        if let Some(place) = held_back {
            let got = arrived(&mut mesh, 1, 0);
            assert_eq!(got[place], (0, 0., 0), "{kind:?}: {got:?}");
        }
        answer.send(true).unwrap();
        until_access(&mut mesh, (0, kind, Access::Open));
        mesh.until(&[0, 1], &both);
    }
}

#[test]
fn a_refused_microphone_is_asked_for_again_when_it_is_switched_on() {
    let (mut mesh, answer) = asked_about(DeviceKind::Microphone);
    let microphone = |access| (0, DeviceKind::Microphone, access);
    answer.send(false).unwrap();
    until_access(&mut mesh, microphone(Access::Refused));
    mesh.until(&[0, 1], &[Fact::Connected]);
    let got = arrived(&mut mesh, 1, 0);
    assert_eq!(got[0], (0, 0., 0), "refused: {got:?}");
    mesh.access.clear();
    mesh.at(0).set_microphone(false).unwrap();
    mesh.at(0).set_microphone(true).unwrap();
    until_access(&mut mesh, microphone(Access::Asking));
    answer.send(true).unwrap();
    until_access(&mut mesh, microphone(Access::Open));
    mesh.until(&[0, 1], &[Fact::Heard]);
}

/// Switches the microphone, the camera and the screen.
fn switch(mesh: &Mesh, who: usize, on: bool) {
    mesh.at(who).set_microphone(on).unwrap();
    mesh.at(who).set_camera(on).unwrap();
    mesh.at(who).set_screen(on).unwrap();
}

/// What `who` ever got from `of`, having listened for a while.
fn arrived(mesh: &mut Mesh, who: usize, of: u8) -> Arrived {
    mesh.watched(LOOK / 2);
    *mesh.arrived.entry((who, of)).or_default()
}

/// Nothing has ever arrived at `who` from `of`: not a packet of sound, not a picture.
fn nothing(mesh: &mut Mesh, who: usize, of: u8, when: &str) {
    mesh.until(&[who, usize::from(of)], &[Fact::Connected]);
    let got = arrived(mesh, who, of);
    let [microphone, camera, screen] = got;
    assert_eq!((microphone.0, microphone.1), (0, 0.), "{when}: {got:?}");
    assert_eq!((camera.2, screen.2), (0, 0), "{when}: {got:?}");
}

/// What was arriving stops: once what was on its way is there, no more sound or pictures come. A slow computer plays
/// what is on its way for longer; that the sender is quiet at once is tested in the engine.
fn stopped(mesh: &mut Mesh, who: usize, of: u8, when: &str) {
    let sound_and_pictures = |got: Arrived| (got[0].1, got[1].2, got[2].2);
    let until = Instant::now() + PATIENCE;
    mesh.watched(SETTLED);
    let mut before = arrived(mesh, who, of);
    loop {
        let after = arrived(mesh, who, of);
        if sound_and_pictures(before) == sound_and_pictures(after) {
            return;
        }
        assert!(Instant::now() < until, "{when}: {before:?} then {after:?}");
        before = after;
    }
}

/// What is switched on arrives: sound, and both pictures.
fn arriving(mesh: &mut Mesh, who: usize, of: u8) {
    let before = arrived(mesh, who, of);
    let after = arrived(mesh, who, of);
    assert!(
        after[0].1 > before[0].1 && after[1].2 > before[1].2 && after[2].2 > before[2].2,
        "{before:?} then {after:?}"
    );
}

/// Off is how every track is born and what it goes back to: the other side gets nothing of it, from the first packet on.
#[test]
fn nothing_leaves_before_it_is_switched_on() {
    let pair = || Mesh::apart(&[&synthetic, &synthetic], MediaConfig::default());

    let mut mesh = pair();
    mesh.connect(0, 1);
    nothing(&mut mesh, 1, 0, "never switched on");

    let mut mesh = pair();
    switch(&mesh, 0, true);
    switch(&mesh, 0, false);
    mesh.connect(0, 1);
    nothing(&mut mesh, 1, 0, "switched off before connecting");
}

#[test]
fn nothing_leaves_after_it_is_switched_off() {
    let starts: [Start; 3] = [&synthetic; 3];
    let mut mesh = Mesh::apart(&starts, MediaConfig::default());
    mesh.connect(0, 1);
    switch(&mesh, 0, true);
    mesh.until(&[0, 1], &[Fact::Connected]);
    arriving(&mut mesh, 1, 0);

    switch(&mesh, 0, false);
    stopped(&mut mesh, 1, 0, "switched off");

    mesh.connect(0, 2);
    mesh.connect(1, 2);
    nothing(&mut mesh, 2, 0, "off, then a third person joins");

    // As after a change of network.
    mesh.at(0).signal(&[1], Signal::Restart).unwrap();
    stopped(&mut mesh, 1, 0, "off, then a new path");

    switch(&mesh, 0, true);
    arriving(&mut mesh, 1, 0);
    arriving(&mut mesh, 2, 0);
    switch(&mesh, 0, false);
    stopped(&mut mesh, 2, 0, "off again");
}

#[test]
fn a_microphone_switched_off_while_it_is_asked_about_stays_off() {
    let (mut mesh, answer) = asked_about(DeviceKind::Microphone);
    until_access(&mut mesh, (0, DeviceKind::Microphone, Access::Asking));
    switch(&mesh, 0, false);
    answer.send(true).unwrap();
    until_access(&mut mesh, (0, DeviceKind::Microphone, Access::Open));
    mesh.until(&[0, 1], &[Fact::Connected]);
    stopped(&mut mesh, 1, 0, "muted while asked about");
    let got = arrived(&mut mesh, 1, 0);
    assert_eq!(got[0].1, 0., "muted while asked about: {got:?}");
}

#[test]
fn a_microphone_says_when_it_is_turning_on_and_when_it_is_on() {
    let mut mesh = Mesh::new(2, false);
    let microphone = |access| (0, DeviceKind::Microphone, access);
    until_access(&mut mesh, microphone(Access::Open));
    for turn in 1..=2 {
        mesh.access.clear();
        mesh.at(0).set_microphone(true).unwrap();
        until_access(&mut mesh, microphone(Access::Open));
        let said: Vec<_> = mesh
            .access
            .iter()
            .filter(|(who, kind, _)| (*who, *kind) == (0, DeviceKind::Microphone))
            .map(|(_, _, access)| *access)
            .collect();
        assert_eq!(said, [Access::Opening, Access::Open], "time {turn}");
        mesh.at(0).set_microphone(false).unwrap();
    }
}
