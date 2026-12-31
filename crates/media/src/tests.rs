//! Real engines on this computer, with synthetic pictures and sound and no server between them.

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use crate::{
    CallMedia, DeviceKind, Error, IceServer, MediaConfig, MediaEvent, Signal, Source, Watch, save,
    synthetic,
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

/// Engines numbered from 0, each other's only peers. Their signals are carried while something is waited for.
struct Mesh {
    engines: Vec<Option<Box<dyn CallMedia>>>,
    news: Receiver<(usize, News)>,
    /// (who, about whom, what).
    facts: HashSet<(usize, u8, Fact)>,
    signals: Vec<Signal>,
    tallest: u32,
    _watches: Vec<Watch>,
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

fn engine(me: usize, config: MediaConfig, news: Sender<(usize, News)>) -> Box<dyn CallMedia> {
    let engine = synthetic(config).unwrap();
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
        let (sender, news) = channel();
        let config = MediaConfig {
            max_height: HEIGHT,
            max_fps: FPS,
            ..config
        };
        let engines: Vec<_> = (0..count)
            .map(|me| Some(engine(me, config.clone(), sender.clone())))
            .collect();
        let mut watches = Vec::new();
        for (me, engine) in engines.iter().flatten().enumerate() {
            for peer in (0..count).filter(|peer| *peer != me) {
                type Which = (fn(Vec<u8>) -> Source, fn(Seen) -> Fact);
                let sources: [Which; 2] = [
                    (Source::PeerCamera, Fact::Camera),
                    (Source::PeerScreen, Fact::Screen),
                ];
                for (source, fact) in sources {
                    let sender = sender.clone();
                    let show = move |frame: crate::VideoFrame| {
                        if let Some(seen) = seen(&frame.bytes) {
                            let news = News::Frame(fact(seen), peer as u8, frame.height);
                            let _ = sender.send((me, news));
                        }
                    };
                    watches.push(engine.watch(source(vec![peer as u8]), Box::new(show)));
                }
            }
        }
        for (me, engine) in engines.iter().flatten().enumerate() {
            for peer in (0..count).filter(|peer| *peer != me) {
                engine.add_peer(&[peer as u8], me < peer).unwrap();
            }
        }
        Self {
            engines,
            news,
            facts: HashSet::new(),
            signals: Vec::new(),
            tallest: 0,
            _watches: watches,
        }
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
            News::Event(_) => None,
        };
        self.facts.extend(fact.clone());
        Some(fact.unwrap_or((me, me as u8, Fact::Connected)))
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
            Signal::Restart => None,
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
