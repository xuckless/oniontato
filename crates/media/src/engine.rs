//! The mesh: one task owns every peer connection and takes [`Command`]s in order, so no caller blocks.
//!
//! What the pictures are follows the call: how many are in it, whether our screen is shared, whether we keep up (see
//! [`crate::ladder`]) and who looks. All of it changes on the senders, without a new negotiation.
//!
//! Each connection carries the same three tracks from the start (microphone, camera, screen). One that is off is
//! disabled: a microphone then sends silence, and a picture nothing at all, because its device is stopped. So nothing
//! is ever negotiated again. (Taking the track off its sender instead crashes in libwebrtc 0.5.2's bindings.)
//!
//! Every sender and receiver has a frame cryptor (AES-GCM, a few header bytes of each frame left readable for the
//! codec) on top of DTLS. libwebrtc 0.5.2's bindings leave its key at 128 bits.

use std::collections::HashMap;
use std::sync::{
    Arc, Mutex, MutexGuard, PoisonError,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use futures::StreamExt;
use libwebrtc::RtcError;
use libwebrtc::audio_track::RtcAudioTrack;
use libwebrtc::ice_candidate::IceCandidate;
use libwebrtc::media_stream_track::MediaStreamTrack;
use libwebrtc::native::frame_cryptor::{
    EncryptionAlgorithm, FrameCryptor, KeyDerivationAlgorithm, KeyProvider, KeyProviderOptions,
};
use libwebrtc::peer_connection::{
    AnswerOptions, OfferOptions, PeerConnection, PeerConnectionState, SignalingState,
};
use libwebrtc::peer_connection_factory::{
    IceServer, IceTransportsType, PeerConnectionFactory, RtcConfiguration,
    native::PeerConnectionFactoryExt,
};
use libwebrtc::rtp_parameters::DegradationPreference;
use libwebrtc::session_description::{SdpType, SessionDescription};
use libwebrtc::stats::{QualityLimitationReason, RtcStats};
use libwebrtc::video_frame::{
    I420Buffer, VideoBuffer, VideoFormatType, VideoFrame as VideoFrameOut, VideoRotation,
};
use libwebrtc::video_source::{VideoResolution, native::NativeVideoSource};
use libwebrtc::video_stream::native::NativeVideoStream;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use crate::capture::{self, Capture, Device, Shape};
use crate::ladder::{Load, Pace, Plan, Rung};
use crate::{
    Access, Ask, CallMedia, Chosen, DeviceKind, Devices, Error, LAST_KEY_OPENS, MediaConfig,
    MediaEvent, Signal, Source, VideoFrame, Watch, access,
};

#[derive(Clone, Copy)]
enum Track {
    Microphone,
    Camera,
    Screen,
}

/// The stream id each [`Track`] travels under, in the order the connections carry them.
const STREAMS: [&str; 3] = ["microphone", "camera", "screen"];
const LEVEL_EVERY: Duration = Duration::from_millis(200);
/// How often it is judged whether we keep up.
const PACE_EVERY: Duration = Duration::from_secs(1);
/// How long a new connection may take before it is tried again.
const FIRST_TRY: Duration = Duration::from_secs(10);
/// After the path to a peer is lost: the wait before each new try, and at last before giving up. A change of network
/// takes the signalling down too, so the first tries may go nowhere.
const RETRY: [Duration; 4] = [
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
];
/// Candidates held for a description that hasn't come; a connection has a dozen or so.
const HELD: usize = 256;
/// The key provider's name for our own key. A peer's is its device id in hex, which is never this.
const OURS: &str = "ours";
/// Keys the provider holds for each sender, and so how many epochs apart two share a place.
const KEY_RING: u64 = 16;

type Show = Arc<dyn Fn(VideoFrame) + Send + Sync>;
type OnEvent = Arc<dyn Fn(MediaEvent) + Send + Sync>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn failed(error: RtcError) -> Error {
    Error::Failed(error.message)
}

/// What every thread of one engine reaches: where events and pictures go.
#[derive(Default)]
pub(crate) struct Shared {
    on_event: Mutex<Option<OnEvent>>,
    viewers: Mutex<HashMap<Source, Vec<(u64, Show)>>>,
    next_viewer: AtomicU64,
}

impl Shared {
    pub(crate) fn emit(&self, event: MediaEvent) {
        // Cloned out so that the listener may call back in.
        let on_event = lock(&self.on_event).clone();
        if let Some(on_event) = on_event {
            on_event(event);
        }
    }

    fn watched(&self, source: &Source) -> bool {
        lock(&self.viewers)
            .get(source)
            .is_some_and(|list| !list.is_empty())
    }

    pub(crate) fn publish(&self, source: &Source, picture: &dyn VideoBuffer) {
        let viewers: Vec<Show> = match lock(&self.viewers).get(source) {
            Some(list) if !list.is_empty() => list.iter().map(|(_, show)| show.clone()).collect(),
            _ => return,
        };
        let (width, height) = (picture.width(), picture.height());
        let stride = width * 4;
        let mut bytes = vec![0; (stride * height) as usize];
        // libyuv's "ARGB" is B, G, R, A in memory.
        picture.to_argb(
            VideoFormatType::ARGB,
            &mut bytes,
            stride,
            width as i32,
            height as i32,
        );
        let frame = VideoFrame {
            width,
            height,
            stride: stride as usize,
            bytes: bytes.into(),
        };
        for show in viewers {
            show(frame.clone());
        }
    }
}

enum Command {
    Add {
        peer: Vec<u8>,
        offer: bool,
    },
    Key {
        sender: Option<Vec<u8>>,
        epoch: u64,
        key: [u8; 32],
    },
    Remove(Vec<u8>),
    Description(Vec<u8>, SessionDescription),
    Candidate(Vec<u8>, IceCandidate),
    State(Vec<u8>, PeerConnectionState),
    Remote(Vec<u8>, MediaStreamTrack, String),
    Restart(Vec<u8>),
    Switch(Track, bool),
    /// Someone began to watch: what we look at may be more.
    Look,
    /// Which of our camera and screen a peer shows.
    Shown(Vec<u8>, [bool; 2]),
    Choose(DeviceKind, Option<String>),
    /// Ask for the speaker or the microphone.
    Open(DeviceKind),
    /// The person answered.
    Asked(DeviceKind, bool),
    HangUp,
}

/// Candidates can't be added before the other side's description, so they wait for it.
enum Remote {
    Awaited(Vec<IceCandidate>),
    Known,
}

/// Whether media gets through. Down -> Up -> Down -> ..., and at the end of [`RETRY`] the peer is given up.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Path {
    Up,
    Down { tries: usize, next: Instant },
}

#[derive(Clone, Copy)]
enum PathEvent {
    State(PeerConnectionState),
    Tick,
}

#[derive(Debug, PartialEq)]
enum Effect {
    Nothing,
    Connected,
    Disconnected,
    Retry,
    GiveUp,
}

impl Path {
    fn on(self, event: PathEvent, now: Instant) -> (Path, Effect) {
        use PeerConnectionState as Pc;
        match (self, event) {
            (Path::Down { .. }, PathEvent::State(Pc::Connected)) => (Path::Up, Effect::Connected),
            (Path::Up, PathEvent::State(Pc::Disconnected | Pc::Failed)) => {
                let next = now + RETRY[0];
                (Path::Down { tries: 0, next }, Effect::Disconnected)
            }
            (Path::Down { tries, next }, PathEvent::Tick) if now >= next => {
                match RETRY.get(tries + 1) {
                    Some(wait) => (
                        Path::Down {
                            tries: tries + 1,
                            next: now + *wait,
                        },
                        Effect::Retry,
                    ),
                    None => (self, Effect::GiveUp),
                }
            }
            // A failure while down is what the next try is for; `Closed` is our own doing.
            (path, _) => (path, Effect::Nothing),
        }
    }
}

/// A candidate line as others may see it when the device's address must stay hidden: only relayed ones, without the
/// address the relay saw. libwebrtc is told the same; this holds even if it is wrong.
fn hidden(candidate: &str) -> Option<String> {
    let words: Vec<&str> = candidate.split_whitespace().collect();
    let after = |key: &str| words.iter().position(|w| *w == key).map(|at| at + 1);
    if after("typ").and_then(|at| words.get(at)) != Some(&"relay") {
        return None;
    }
    let blanks = [(after("raddr"), "0.0.0.0"), (after("rport"), "0")];
    let shown = words.iter().enumerate().map(|(at, word)| {
        let blank = blanks.iter().find(|(place, _)| *place == Some(at));
        blank.map_or(*word, |(_, blank)| *blank)
    });
    Some(shown.collect::<Vec<_>>().join(" "))
}

/// [`hidden`] for every candidate inside a description.
fn hidden_description(sdp: &str) -> String {
    sdp.lines()
        .filter_map(|line| match line.strip_prefix("a=candidate:") {
            Some(_) => hidden(line),
            None => Some(line.to_owned()),
        })
        .map(|line| line + "\r\n")
        .collect()
}

/// What a picture may travel as, the first preferred: the free formats, then what only carries them. Everything else,
/// H.264 and H.265 above all, which patents cover, is struck from every description.
const PICTURES: [&str; 6] = ["VP8", "VP9", "AV1", "red", "ulpfec", "flexfec-03"];

/// One section of a description; one of pictures names only [`PICTURES`], in their order.
fn free(section: &[&str]) -> Vec<String> {
    let Some((first, rest)) = section.split_first() else {
        return Vec::new();
    };
    if !first.starts_with("m=video ") {
        return section.iter().map(|line| (*line).to_owned()).collect();
    }
    // "a=rtpmap:96 VP8/90000" names a payload type, "a=fmtp:97 apt=96" says which one a resend is of.
    let of = |line: &'_ str, key: &str| {
        let (payload, value) = line.strip_prefix(key)?.split_once(' ')?;
        Some((payload.to_owned(), value.to_owned()))
    };
    let names: HashMap<_, _> = rest.iter().filter_map(|l| of(l, "a=rtpmap:")).collect();
    let resends: HashMap<_, _> = rest.iter().filter_map(|l| of(l, "a=fmtp:")).collect();
    let name = |payload: &str| names.get(payload)?.split('/').next();
    // A resend goes where what it resends goes.
    let rank = |payload: &str| {
        let carried = match name(payload)? {
            "rtx" => name(resends.get(payload)?.strip_prefix("apt=")?)?,
            own => own,
        };
        PICTURES
            .iter()
            .position(|p| p.eq_ignore_ascii_case(carried))
    };
    let mut words = first.split(' ');
    let mut kept: Vec<&str> = words.by_ref().take(3).collect();
    let mut formats: Vec<_> = words.filter_map(|p| Some((rank(p)?, p))).collect();
    formats.sort_by_key(|(rank, _)| *rank);
    kept.extend(formats.into_iter().map(|(_, payload)| payload));
    let struck = |line: &str| {
        ["a=rtpmap:", "a=fmtp:", "a=rtcp-fb:"]
            .iter()
            .filter_map(|key| line.strip_prefix(key)?.split(' ').next())
            .any(|payload| payload != "*" && rank(payload).is_none())
    };
    std::iter::once(kept.join(" "))
        .chain(rest.iter().filter(|l| !struck(l)).map(|l| (*l).to_owned()))
        .collect()
}

/// A description without what we never negotiate, applied to those we make and those we are sent:
/// pictures that are not [`free`];
/// the loudness of each packet, which travels outside every encryption and tells whoever carries the call who speaks;
/// and a bitrate of sound that follows what is said, which tells it too.
fn private(sdp: &str) -> String {
    let lines: Vec<&str> = sdp.lines().collect();
    lines
        .chunk_by(|_, next| !next.starts_with("m="))
        .flat_map(free)
        .filter(|line| !(line.starts_with("a=extmap:") && line.ends_with(":ssrc-audio-level")))
        .map(|line| {
            // Only Opus knows this parameter.
            let opus = line.starts_with("a=fmtp:") && line.contains("useinbandfec");
            let steady = if opus && !line.contains("cbr=1") {
                ";cbr=1"
            } else {
                ""
            };
            format!("{line}{steady}\r\n")
        })
        .collect()
}

/// [`private`]; in tests it may be what an app from before did.
type Describes = fn(&str) -> String;

fn described(private: Describes, sdp: &str, kind: SdpType) -> Result<SessionDescription, Error> {
    SessionDescription::parse(&private(sdp), kind)
        .map_err(|_| Error::Failed("unreadable call signal".into()))
}

/// The frame cryptors of one connection, one for each of its senders and receivers, in their order.
#[derive(Default)]
struct Cryptors {
    sealing: Vec<FrameCryptor>,
    opening: Vec<FrameCryptor>,
}

fn participant(sender: Option<&[u8]>) -> String {
    sender.map_or_else(
        || OURS.to_owned(),
        |id| id.iter().map(|byte| format!("{byte:02x}")).collect(),
    )
}

/// Where the key of an epoch goes, and what each frame says of its key.
fn place(epoch: u64) -> i32 {
    (epoch % KEY_RING) as i32
}

/// The keys frames are sealed and opened with, shared by every connection.
struct Frames {
    factory: PeerConnectionFactory,
    keys: KeyProvider,
    /// The newest epoch each participant has a key for.
    epochs: HashMap<String, u64>,
    /// Keys that the next has replaced, and until when they open.
    retiring: Vec<(Instant, String, i32)>,
    /// Only tests send and take clear frames, to show that the others refuse them.
    encrypts: bool,
}

impl Frames {
    fn new(factory: PeerConnectionFactory, encrypts: bool) -> Self {
        let keys = KeyProvider::new(KeyProviderOptions {
            shared_key: false,
            // No key follows from the one before: each comes from the group.
            ratchet_window_size: 0,
            ratchet_salt: b"oniontato media".to_vec(),
            // A frame that doesn't open is dropped, however many there are.
            failure_tolerance: -1,
            key_ring_size: KEY_RING as i32,
            key_derivation_algorithm: KeyDerivationAlgorithm::HKDF,
        });
        Self {
            factory,
            keys,
            epochs: HashMap::new(),
            retiring: Vec::new(),
            encrypts,
        }
    }

    /// Where our own key is now. Before there is one, nothing is sealed there, and nothing is sent.
    fn ours(&self) -> i32 {
        self.epochs.get(OURS).map_or(0, |epoch| place(*epoch))
    }

    /// Gives every sender and receiver that has none yet its cryptor. Before anything flows: a frame passes through
    /// encrypted or not at all, in both directions.
    fn guard(&self, connection: &PeerConnection, peer: &[u8], cryptors: &mut Cryptors) {
        if !self.encrypts {
            return;
        }
        // Only our own tracks are sent; a sender without one has nothing to seal.
        let senders = connection.senders().into_iter();
        let senders = senders.filter(|sender| sender.track().is_some());
        for sender in senders.skip(cryptors.sealing.len()) {
            let cryptor = FrameCryptor::new_for_rtp_sender(
                &self.factory,
                OURS.to_owned(),
                EncryptionAlgorithm::AesGcm,
                self.keys.clone(),
                sender,
            );
            cryptor.set_key_index(self.ours());
            cryptor.set_enabled(true);
            cryptors.sealing.push(cryptor);
        }
        for receiver in connection
            .receivers()
            .into_iter()
            .skip(cryptors.opening.len())
        {
            let cryptor = FrameCryptor::new_for_rtp_receiver(
                &self.factory,
                participant(Some(peer)),
                EncryptionAlgorithm::AesGcm,
                self.keys.clone(),
                receiver,
            );
            cryptor.set_enabled(true);
            cryptors.opening.push(cryptor);
        }
    }

    /// True: our own key has moved, and what seals must follow.
    fn set(&mut self, sender: Option<&[u8]>, epoch: u64, key: [u8; 32]) -> bool {
        let who = participant(sender);
        let last = self.epochs.insert(who.clone(), epoch);
        if last == Some(epoch) {
            return false;
        }
        let at = place(epoch);
        self.retiring
            .retain(|(_, of, old)| (of, *old) != (&who, at));
        if let Some(old) = last.map(place).filter(|old| *old != at) {
            let until = Instant::now() + LAST_KEY_OPENS;
            self.retiring.push((until, who.clone(), old));
        }
        self.keys.set_key(who, at, key.to_vec());
        sender.is_none()
    }

    /// Takes the keys whose time is over out of use. The provider can only replace one, so with one nobody knows.
    fn retire(&mut self, now: Instant) {
        self.retiring.retain(|(until, who, at)| {
            let mut unknown = [0; 32];
            // Without randomness it stays for the next try.
            let over = *until <= now && getrandom::getrandom(&mut unknown).is_ok();
            if over {
                self.keys.set_key(who.clone(), *at, unknown.to_vec());
            }
            !over
        });
    }
}

struct Peer {
    cryptors: Cryptors,
    connection: PeerConnection,
    /// Whether this side makes the offers.
    offers: bool,
    remote: Remote,
    path: Path,
    viewing: Vec<JoinHandle<()>>,
    /// Which of our camera and screen it shows: both, until it says.
    looks: [bool; 2],
    /// Which of its own we last said we show; None: to be said, on a new path too, as the last word may be lost.
    said: Option<[bool; 2]>,
}

impl Peer {
    /// Puts the plan on the camera's and the screen's senders: nothing is negotiated again.
    fn tune(&self, plan: Plan) {
        // In the order of [`STREAMS`], after the microphone.
        let senders = self.connection.senders().into_iter().skip(1);
        for ((sender, rung), looked) in senders.zip([plan.camera, plan.screen]).zip(self.looks) {
            let mut parameters = sender.parameters();
            for encoding in &mut parameters.encodings {
                encoding.active = looked;
                encoding.max_bitrate = Some(u64::from(rung.kbps) * 1000);
            }
            parameters.set_degradation_preference(match rung.sharp {
                true => DegradationPreference::MaintainResolution,
                false => DegradationPreference::MaintainFramerate,
            });
            if let Err(error) = sender.set_parameters(parameters) {
                log::warn!("a call picture keeps its settings: {}", error.message);
            }
        }
    }

    /// Whether the camera's picture gets out as planned; None: nothing to judge. Only a rung that is held to its size
    /// is judged: the others libwebrtc bends itself.
    async fn keeps_up(&self, rung: Rung) -> Option<bool> {
        if !rung.sharp || !self.looks[0] || self.path != Path::Up {
            return None;
        }
        // A connection that is closing has no numbers.
        let stats = self.connection.get_stats().await.ok()?;
        // The connections carry the places in [`STREAMS`] order.
        let camera = (Track::Camera as usize).to_string();
        stats.iter().find_map(|stat| match stat {
            RtcStats::OutboundRtp(s) if s.outbound.mid == camera => {
                // The line: what libwebrtc allots the encoder, which a quiet scene does not lower. It names no limit
                // for a line that is too small while the size is held.
                let short = s.outbound.target_bitrate < f64::from(rung.kbps) * 700.;
                // The computer: its own word, so that a camera that is slow in the dark does not count.
                let cpu = matches!(
                    s.outbound.quality_limitation_reason,
                    QualityLimitationReason::Cpu
                );
                let slow = cpu && s.outbound.frames_per_second < f64::from(rung.fps) * 0.6;
                Some(!(short || slow))
            }
            _ => None,
        })
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.connection.close();
        for task in &self.viewing {
            task.abort();
        }
    }
}

struct Mesh {
    private: Describes,
    factory: PeerConnectionFactory,
    frames: Frames,
    rtc: RtcConfiguration,
    hide_address: bool,
    /// The org's: height and frames each second, at most.
    caps: (u32, u32),
    /// What the camera and the screen capture for sending.
    shapes: [Shape; 2],
    load: Load,
    pace: Pace,
    judged: Instant,
    run: capture::Run,
    chosen: Chosen,
    tracks: [MediaStreamTrack; 3],
    /// What the person last switched on, said before the command for it is taken.
    wanted: Wanted,
    videos: [NativeVideoSource; 2],
    on: [bool; 3],
    captures: [Option<Capture>; 3],
    ask: Ask,
    open: OpenDevice,
    record: Record,
    /// Whether the microphone records now.
    recording: Arc<AtomicBool>,
    /// The speaker's and the microphone's. The camera's lives with its capture.
    access: HashMap<DeviceKind, Access>,
    peers: HashMap<Vec<u8>, Peer>,
    commands: UnboundedSender<Command>,
    shared: Arc<Shared>,
}

impl Mesh {
    async fn run(mut self, mut commands: UnboundedReceiver<Command>) {
        let mut levels = tokio::time::interval(LEVEL_EVERY);
        loop {
            tokio::select! {
                command = commands.recv() => match command {
                    None | Some(Command::HangUp) => break,
                    Some(command) => {
                        // What a peer sent can fail in ways the person can't help; the next try mends it.
                        let theirs = matches!(command, Command::Description(..) | Command::Candidate(..));
                        match self.take(command).await {
                            Ok(()) => {}
                            Err(error) if theirs => log::warn!("a call signal: {error}"),
                            Err(error) => {
                                self.shared.emit(MediaEvent::Problem { message: error.to_string() });
                            }
                        }
                    }
                },
                _ = levels.tick() => {
                    self.frames.retire(Instant::now());
                    self.levels().await;
                    self.judge().await;
                    self.look();
                    let peers: Vec<_> = self.peers.keys().cloned().collect();
                    for peer in peers {
                        self.step(&peer, PathEvent::Tick).await;
                    }
                }
            }
        }
        self.peers.clear();
        std::mem::take(&mut self.captures)
            .into_iter()
            .flatten()
            .for_each(Capture::end);
        if self.factory.is_platform_adm_active() {
            self.factory.release_platform_adm();
        }
    }

    async fn take(&mut self, command: Command) -> Result<(), Error> {
        match command {
            Command::Add { peer, offer } => self.add(peer, offer).await?,
            Command::Key { sender, epoch, key } => {
                if self.frames.set(sender.as_deref(), epoch, key) {
                    let at = self.frames.ours();
                    for cryptor in self.peers.values().flat_map(|peer| &peer.cryptors.sealing) {
                        cryptor.set_key_index(at);
                    }
                }
            }
            Command::Remove(peer) => {
                self.peers.remove(&peer);
                self.retune();
            }
            Command::Description(id, description) => self.describe(id, description).await?,
            Command::Candidate(id, candidate) => {
                let Some(peer) = self.peers.get_mut(&id) else {
                    return Ok(());
                };
                match &mut peer.remote {
                    Remote::Awaited(held) if held.len() < HELD => held.push(candidate),
                    Remote::Awaited(_) => {}
                    Remote::Known => {
                        peer.connection
                            .add_ice_candidate(candidate)
                            .await
                            .map_err(failed)?;
                    }
                }
            }
            Command::State(id, state) => self.step(&id, PathEvent::State(state)).await,
            Command::Restart(id) => {
                if self.peers.get(&id).is_some_and(|peer| peer.offers) {
                    self.offer(&id, true).await?;
                }
            }
            Command::Remote(id, MediaStreamTrack::Video(track), stream) => {
                let Some(peer) = self.peers.get_mut(&id) else {
                    return Ok(());
                };
                let source = if stream == STREAMS[Track::Screen as usize] {
                    Source::PeerScreen(id)
                } else {
                    Source::PeerCamera(id)
                };
                let shared = self.shared.clone();
                peer.viewing.push(tokio::spawn(async move {
                    let mut frames = NativeVideoStream::new(track);
                    while let Some(frame) = frames.next().await {
                        shared.publish(&source, frame.buffer.as_ref());
                    }
                }));
            }
            // Sound plays by itself through the audio device.
            Command::Remote(_, MediaStreamTrack::Audio(_), _) => {}
            Command::Switch(track, on) => {
                self.switch(track, on);
                self.retune();
            }
            Command::Look => self.look(),
            Command::Shown(id, looks) => {
                let plan = self.plan();
                if let Some(peer) = self.peers.get_mut(&id) {
                    peer.looks = looks;
                    peer.tune(plan);
                }
            }
            Command::Choose(kind, name) => self.choose(kind, name),
            Command::Open(kind) => self.ask_for(kind),
            Command::Asked(kind, allowed) => self.asked(kind, allowed),
            Command::HangUp => {}
        }
        Ok(())
    }

    fn plan(&self) -> Plan {
        self.load.plan(self.pace.down, self.caps)
    }

    /// Makes every picture what the call calls for now.
    fn retune(&mut self) {
        let load = Load {
            others: self.peers.len(),
            relayed: self.hide_address,
            sharing: self.on[Track::Screen as usize],
        };
        if load != self.load {
            let lighter = load.lighter_than(self.load);
            self.pace = self.pace.changed(lighter, load.room(), Instant::now());
            self.load = load;
        }
        let plan = self.plan();
        for (shape, rung) in self.shapes.iter().zip([plan.camera, plan.screen]) {
            *lock(shape) = rung;
        }
        for peer in self.peers.values() {
            peer.tune(plan);
        }
    }

    /// Steps down or up when most connections have fallen behind or caught up: the line and the computer are ours,
    /// one slow receiver is not.
    async fn judge(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.judged) < PACE_EVERY || !self.on[Track::Camera as usize] {
            return;
        }
        self.judged = now;
        let rung = self.plan().camera;
        let (mut behind, mut all) = (0, 0);
        for peer in self.peers.values() {
            if let Some(keeps_up) = peer.keeps_up(rung).await {
                behind += usize::from(!keeps_up);
                all += 1;
            }
        }
        let down = self.pace.down;
        // Nothing sharp to judge is a call that keeps up: that is how a step up is tried again.
        self.pace = self.pace.on(behind * 2 <= all, self.load.room(), now);
        if self.pace.down != down {
            self.retune();
        }
    }

    /// Tells each peer which of its pictures are shown here, when that has changed.
    fn look(&mut self) {
        let mut news = Vec::new();
        for (id, peer) in &mut self.peers {
            let shows = [
                Source::PeerCamera(id.clone()),
                Source::PeerScreen(id.clone()),
            ]
            .map(|source| self.shared.watched(&source));
            if peer.path == Path::Up && peer.said != Some(shows) {
                peer.said = Some(shows);
                news.push((id.clone(), shows));
            }
        }
        for (id, [camera, screen]) in news {
            self.signal(&id, Signal::Watching { camera, screen });
        }
    }

    fn signal(&self, peer: &[u8], signal: Signal) {
        let signal = match signal {
            Signal::Offer(sdp) if self.hide_address => Signal::Offer(hidden_description(&sdp)),
            Signal::Answer(sdp) if self.hide_address => Signal::Answer(hidden_description(&sdp)),
            other => other,
        };
        self.shared.emit(MediaEvent::Signal {
            peer: peer.to_vec(),
            signal,
        });
    }

    /// `restart`: with new candidates, because the old path is lost.
    async fn offer(&self, id: &[u8], restart: bool) -> Result<(), Error> {
        let Some(peer) = self.peers.get(id) else {
            return Ok(());
        };
        // `None`: the default, `Some(false)`, would stop us receiving.
        let options = OfferOptions {
            ice_restart: restart,
            offer_to_receive_audio: None,
            offer_to_receive_video: None,
        };
        let offer = peer
            .connection
            .create_offer(options)
            .await
            .map_err(failed)?;
        let sdp = (self.private)(&offer.to_string());
        peer.connection
            .set_local_description(described(self.private, &sdp, SdpType::Offer)?)
            .await
            .map_err(failed)?;
        self.signal(id, Signal::Offer(sdp));
        Ok(())
    }

    async fn describe(
        &mut self,
        id: Vec<u8>,
        description: SessionDescription,
    ) -> Result<(), Error> {
        let Some(peer) = self.peers.get_mut(&id) else {
            return Ok(());
        };
        let offered = description.sdp_type() == SdpType::Offer;
        // Only one side offers, and an answer to an offer that was made again has come too late.
        let awaited = peer.connection.signaling_state() == SignalingState::HaveLocalOffer;
        if offered == peer.offers || (!offered && !awaited) {
            return Ok(());
        }
        peer.connection
            .set_remote_description(description)
            .await
            .map_err(failed)?;
        // Before we answer, so before anything can arrive, also on tracks we didn't ask for.
        self.frames.guard(&peer.connection, &id, &mut peer.cryptors);
        if offered {
            // Only now: `add_track` takes over the transceivers the offer made.
            if matches!(peer.remote, Remote::Awaited(_)) {
                Self::attach(&peer.connection, &self.tracks)?;
                self.frames.guard(&peer.connection, &id, &mut peer.cryptors);
            }
            let answer = peer
                .connection
                .create_answer(AnswerOptions::default())
                .await
                .map_err(failed)?;
            let sdp = (self.private)(&answer.to_string());
            peer.connection
                .set_local_description(described(self.private, &sdp, SdpType::Answer)?)
                .await
                .map_err(failed)?;
            self.signal(&id, Signal::Answer(sdp));
        }
        let Some(peer) = self.peers.get_mut(&id) else {
            return Ok(());
        };
        if let Remote::Awaited(held) = std::mem::replace(&mut peer.remote, Remote::Known) {
            for candidate in held {
                peer.connection
                    .add_ice_candidate(candidate)
                    .await
                    .map_err(failed)?;
            }
        }
        // The senders are there now.
        self.retune();
        Ok(())
    }

    async fn add(&mut self, id: Vec<u8>, offer: bool) -> Result<(), Error> {
        if self.peers.contains_key(&id) {
            return Ok(());
        }
        let connection = self
            .factory
            .create_peer_connection(self.rtc.clone())
            .map_err(failed)?;
        let (shared, peer, hide) = (self.shared.clone(), id.clone(), self.hide_address);
        connection.on_ice_candidate(Some(Box::new(move |c: IceCandidate| {
            let line = c.candidate();
            let Some(candidate) = (if hide { hidden(&line) } else { Some(line) }) else {
                return;
            };
            let signal = Signal::Candidate {
                candidate,
                sdp_mid: c.sdp_mid(),
                sdp_m_line_index: c.sdp_mline_index(),
            };
            shared.emit(MediaEvent::Signal {
                peer: peer.clone(),
                signal,
            });
        })));
        let (commands, peer) = (self.commands.clone(), id.clone());
        connection.on_connection_state_change(Some(Box::new(move |state| {
            let _ = commands.send(Command::State(peer.clone(), state));
        })));
        let (commands, peer) = (self.commands.clone(), id.clone());
        connection.on_track(Some(Box::new(move |event| {
            let stream = event.streams.first().map(|s| s.id()).unwrap_or_default();
            let _ = commands.send(Command::Remote(peer.clone(), event.track, stream));
        })));
        let mut new = Peer {
            cryptors: Cryptors::default(),
            connection,
            offers: offer,
            remote: Remote::Awaited(Vec::new()),
            path: Path::Down {
                tries: 0,
                next: Instant::now() + FIRST_TRY,
            },
            viewing: Vec::new(),
            looks: [true; 2],
            said: None,
        };
        if offer {
            Self::attach(&new.connection, &self.tracks)?;
            self.frames.guard(&new.connection, &id, &mut new.cryptors);
        }
        self.peers.insert(id.clone(), new);
        if offer {
            self.offer(&id, false).await?;
        }
        Ok(())
    }

    /// Once for each connection, in [`STREAMS`] order.
    fn attach(connection: &PeerConnection, tracks: &[MediaStreamTrack; 3]) -> Result<(), Error> {
        for (track, stream) in tracks.iter().zip(STREAMS) {
            connection
                .add_track(track.clone(), &[stream])
                .map_err(failed)?;
        }
        Ok(())
    }

    fn switch(&mut self, track: Track, on: bool) {
        let slot = track as usize;
        if matches!(track, Track::Microphone) && on {
            self.ask_for(DeviceKind::Microphone);
        }
        if self.on[slot] != on {
            self.on[slot] = on;
            self.enable(track);
            self.capture(track);
        }
    }

    /// A track sends what it is switched on for, and a microphone only once it is open.
    ///
    /// Muting alone is not enough for sound: libwebrtc sends the first frame of a muted track of each new connection,
    /// fading it out only at its end, and then silence for as long as it is fed. So an off microphone does not record
    /// at all, and its senders get nothing. A picture's device is stopped by [`Mesh::capture`].
    fn enable(&mut self, track: Track) {
        let slot = track as usize;
        let microphone = matches!(track, Track::Microphone);
        let open = !microphone || self.access.get(&DeviceKind::Microphone) == Some(&Access::Open);
        let all = self.wanted.clone();
        let wanted = || all[slot].load(Ordering::SeqCst);
        let sends = self.on[slot] && open && wanted();
        // Recording stops before the track is muted, and starts after it is unmuted.
        if microphone && !sends {
            self.record(false);
        }
        self.tracks[slot].set_enabled(sends);
        // Switched off in between: that was before this, and must win.
        if !wanted() {
            self.tracks[slot].set_enabled(false);
        }
        if microphone && sends {
            self.record(true);
        }
    }

    /// Starts or stops recording. Starting takes a moment, so it is said before and after.
    fn record(&mut self, on: bool) {
        if self.recording.swap(on, Ordering::Relaxed) == on {
            return;
        }
        let kind = DeviceKind::Microphone;
        if on {
            let access = Access::Opening;
            self.shared.emit(MediaEvent::Device { kind, access });
        }
        let started = (self.record)(&self.factory, on);
        match (on, started) {
            (true, true) => self.became(kind, Access::Open),
            (true, false) => {
                self.recording.store(false, Ordering::Relaxed);
                self.became(kind, Access::Missing);
            }
            (false, _) => {}
        }
    }

    /// Asks on a thread of its own, unless that is under way or done.
    fn ask_for(&mut self, kind: DeviceKind) {
        if matches!(self.access.get(&kind), Some(Access::Asking | Access::Open)) {
            return;
        }
        self.became(kind, Access::Asking);
        let (ask, commands) = (self.ask.clone(), self.commands.clone());
        std::thread::spawn(move || {
            let allowed = ask(kind);
            // The call may be over by now.
            let _ = commands.send(Command::Asked(kind, allowed));
        });
    }

    fn asked(&mut self, kind: DeviceKind, allowed: bool) {
        let access = if !allowed {
            Access::Refused
        } else if (self.open)(&self.factory, kind, self.chosen.of(kind).as_ref()) {
            Access::Open
        } else {
            Access::Missing
        };
        self.became(kind, access);
        self.enable(Track::Microphone);
    }

    fn became(&mut self, kind: DeviceKind, access: Access) {
        self.access.insert(kind, access);
        self.shared.emit(MediaEvent::Device { kind, access });
    }

    /// Starts or stops the device behind a picture, as `on` says. The microphone is the audio device's own.
    fn capture(&mut self, track: Track) {
        let (device, video, name) = match track {
            Track::Microphone => return,
            Track::Camera => (Device::Camera, &self.videos[0], &self.chosen.camera),
            Track::Screen => (Device::Screen, &self.videos[1], &self.chosen.screen),
        };
        let slot = track as usize;
        // The old one goes first: many cameras open only once.
        self.captures[slot] = None;
        self.captures[slot] = self.on[slot].then(|| {
            capture::start(
                self.run,
                device,
                name.clone(),
                video.clone(),
                (self.caps.0, self.shapes[slot - 1].clone()),
                self.shared.clone(),
                self.ask.clone(),
            )
        });
    }

    fn choose(&mut self, kind: DeviceKind, name: Option<String>) {
        *self.chosen.of(kind) = name;
        match kind {
            DeviceKind::Camera => self.capture(Track::Camera),
            DeviceKind::Screen => self.capture(Track::Screen),
            DeviceKind::Microphone => listen_with(&self.factory, self.chosen.microphone.as_ref()),
            DeviceKind::Speaker => speak_with(&self.factory, self.chosen.speaker.as_ref()),
        }
    }

    async fn step(&mut self, id: &[u8], event: PathEvent) {
        let Some(peer) = self.peers.get_mut(id) else {
            return;
        };
        let (path, effect) = peer.path.on(event, Instant::now());
        peer.path = path;
        let peer = id.to_vec();
        match effect {
            Effect::Nothing => {}
            Effect::Connected => {
                if let Some(of) = self.peers.get_mut(id) {
                    of.said = None;
                }
                self.shared.emit(MediaEvent::Connected { peer });
            }
            Effect::Disconnected => self.shared.emit(MediaEvent::Disconnected { peer }),
            Effect::Retry if self.peers[id].offers => {
                if let Err(error) = self.offer(id, true).await {
                    log::warn!("looking for another path: {error}");
                }
            }
            Effect::Retry => self.signal(id, Signal::Restart),
            Effect::GiveUp => {
                self.peers.remove(id);
                self.shared.emit(MediaEvent::Lost { peer });
            }
        }
    }

    #[cfg(test)]
    fn received(&self, peer: &[u8], stats: &libwebrtc::stats::InboundRtpStats) {
        // The connections carry the places in [`STREAMS`] order.
        let Ok(place) = stats.inbound.mid.parse() else {
            return;
        };
        self.shared.emit(MediaEvent::Received {
            peer: peer.to_vec(),
            place,
            packets: stats.received.packets_received,
            energy: stats.inbound.total_audio_energy,
            frames: stats.inbound.frames_received,
        });
    }

    /// Each peer's loudness, and ours, which every connection measures alike.
    async fn levels(&self) {
        let mut own = None;
        for (id, peer) in &self.peers {
            // A connection that is closing has no numbers; the next tick asks again.
            let Ok(stats) = peer.connection.get_stats().await else {
                continue;
            };
            for stat in stats {
                match stat {
                    #[cfg(test)]
                    RtcStats::InboundRtp(ref s) if s.stream.kind == "video" => {
                        self.received(id, s);
                    }
                    RtcStats::InboundRtp(s) if s.stream.kind == "audio" => {
                        #[cfg(test)]
                        self.received(id, &s);
                        let level = s.inbound.audio_level as f32;
                        self.shared.emit(MediaEvent::Level {
                            peer: Some(id.clone()),
                            level,
                        });
                    }
                    RtcStats::MediaSource(s) if s.source.kind == "audio" => {
                        own = Some(s.audio.audio_level as f32)
                    }
                    _ => {}
                }
            }
        }
        if let Some(level) = own {
            let level = if self.on[Track::Microphone as usize] {
                level
            } else {
                0.0
            };
            self.shared.emit(MediaEvent::Level { peer: None, level });
        }
    }
}

fn microphones(factory: &PeerConnectionFactory) -> Vec<String> {
    let count = factory.recording_devices().max(0) as u16;
    capture::numbered((0..count).map(|at| factory.recording_device_name(at)))
}

fn speakers(factory: &PeerConnectionFactory) -> Vec<String> {
    let count = factory.playout_devices().max(0) as u16;
    capture::numbered((0..count).map(|at| factory.playout_device_name(at)))
}

/// The audio device takes another microphone only while it is stopped.
fn listen_with(factory: &PeerConnectionFactory, name: Option<&String>) {
    let at = capture::position(&microphones(factory), name).unwrap_or(0);
    let running = factory.recording_is_initialized();
    if running {
        factory.stop_recording();
    }
    factory.set_recording_device(at as u16);
    if running {
        factory.init_recording();
        factory.start_recording();
    }
}

/// [`listen_with`], for the other direction.
fn speak_with(factory: &PeerConnectionFactory, name: Option<&String>) {
    let at = capture::position(&speakers(factory), name).unwrap_or(0);
    let running = factory.playout_is_initialized();
    if running {
        factory.stop_playout();
    }
    factory.set_playout_device(at as u16);
    if running {
        factory.init_playout();
        factory.start_playout();
    }
}

/// Starts or stops the microphone's recording. False: it did not start.
type Record = fn(&PeerConnectionFactory, bool) -> bool;

/// Puts an allowed device to use. False: there is none.
type OpenDevice = fn(&PeerConnectionFactory, DeviceKind, Option<&String>) -> bool;

/// What stands behind a call's tracks: this computer's devices, or in tests stand-ins.
struct Backing {
    run: capture::Run,
    /// False only in tests.
    encrypts: bool,
    private: Describes,
    open: OpenDevice,
    record: Record,
    /// Made inside the engine's runtime. A stand-in makes sound only while the flag says it records.
    microphone: fn(&PeerConnectionFactory, Arc<AtomicBool>) -> RtcAudioTrack,
    devices: fn(&PeerConnectionFactory) -> Devices,
}

const REAL: Backing = Backing {
    run: capture::real,
    encrypts: true,
    private,
    // The system's microphone and speakers, with libwebrtc's echo cancellation. Until they are opened here, libwebrtc
    // plays and records nothing, and connecting waits for neither.
    open: |factory, kind, chosen| {
        if !factory.is_platform_adm_active() && !factory.acquire_platform_adm() {
            return false;
        }
        match kind {
            DeviceKind::Speaker => {
                speak_with(factory, chosen);
                factory.set_adm_playout_enabled(true);
                factory.playout_devices() > 0
            }
            DeviceKind::Microphone => {
                listen_with(factory, chosen);
                factory.recording_devices() > 0
            }
            DeviceKind::Camera | DeviceKind::Screen => true,
        }
    },
    record: |factory, on| {
        // Off: the device stops, the system no longer shows it in use, and libwebrtc can't start it again for a new
        // connection.
        factory.set_adm_recording_enabled(on);
        // libwebrtc asked for recording while it was off, and won't ask again.
        !on || factory.init_recording() && factory.start_recording()
    },
    microphone: |factory, _| factory.create_device_audio_track(STREAMS[0]),
    devices: |factory| {
        let (cameras, screens) = capture::names();
        Devices {
            cameras,
            microphones: microphones(factory),
            speakers: speakers(factory),
            screens,
        }
    },
};

#[cfg(any(test, feature = "synthetic"))]
const SYNTHETIC: Backing = Backing {
    run: crate::synthetic::pictures,
    encrypts: true,
    private,
    open: |_, _, _| true,
    record: |_, _| true,
    microphone: |factory, recording| {
        factory.create_audio_track(STREAMS[0], crate::synthetic::tone(recording))
    },
    devices: |_| Devices {
        cameras: crate::synthetic::names(),
        microphones: crate::synthetic::names(),
        speakers: crate::synthetic::names(),
        screens: crate::synthetic::names(),
    },
};

/// Whether each [`Track`] is to be sent.
type Wanted = Arc<[AtomicBool; 3]>;

struct Engine {
    private: Describes,
    tracks: [MediaStreamTrack; 3],
    wanted: Wanted,
    devices: fn(&PeerConnectionFactory) -> Devices,
    factory: PeerConnectionFactory,
    commands: UnboundedSender<Command>,
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// A call's media. `max_height` and `max_fps` of 0 mean 1080 and 30.
pub fn engine(config: MediaConfig) -> Result<Box<dyn CallMedia>, Error> {
    Ok(Box::new(start(config, REAL, Arc::new(access::ask))?))
}

/// [`engine`] with a test pattern and a tone in place of this computer's devices, and no sound played.
#[cfg(any(test, feature = "synthetic"))]
pub fn synthetic(config: MediaConfig) -> Result<Box<dyn CallMedia>, Error> {
    synthetic_with(config, Arc::new(|_| true))
}

/// [`synthetic`] whose devices the person is asked about, as `ask` says: for tests of an answer that is slow or no.
#[cfg(any(test, feature = "synthetic"))]
pub fn synthetic_with(config: MediaConfig, ask: Ask) -> Result<Box<dyn CallMedia>, Error> {
    Ok(Box::new(start(config, SYNTHETIC, ask)?))
}

/// [`synthetic`] as an app from before codecs were chosen: what libwebrtc offers by itself, with H.264 put first.
#[cfg(test)]
pub(crate) fn older(config: MediaConfig) -> Result<Box<dyn CallMedia>, Error> {
    fn h264_first(sdp: &str) -> String {
        let h264: Vec<&str> = sdp
            .lines()
            .filter_map(|l| l.strip_prefix("a=rtpmap:")?.strip_suffix(" H264/90000"))
            .collect();
        sdp.lines()
            .map(|line| {
                let mut words: Vec<&str> = line.split(' ').collect();
                if line.starts_with("m=video ") {
                    words[3..].sort_by_key(|payload| !h264.contains(payload));
                }
                words.join(" ") + "\r\n"
            })
            .collect()
    }
    let older = Backing {
        private: h264_first,
        ..SYNTHETIC
    };
    Ok(Box::new(start(config, older, Arc::new(|_| true))?))
}

/// [`synthetic`] without frame encryption, as an engine that doesn't know it would be.
#[cfg(test)]
pub(crate) fn clear(config: MediaConfig) -> Result<Box<dyn CallMedia>, Error> {
    let clear = Backing {
        encrypts: false,
        ..SYNTHETIC
    };
    Ok(Box::new(start(config, clear, Arc::new(|_| true))?))
}

fn start(config: MediaConfig, backing: Backing, ask: Ask) -> Result<Engine, Error> {
    // libwebrtc has its own threads; these only turn frames into pictures to show.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .map_err(|e| Error::Failed(e.to_string()))?;
    // libwebrtc's video sources spawn a task when they are made.
    let entered = runtime.enter();
    let factory = PeerConnectionFactory::default();
    let recording = Arc::new(AtomicBool::new(false));
    let microphone = (backing.microphone)(&factory, recording.clone());
    let mut rtc = RtcConfiguration::default();
    rtc.ice_servers = config
        .ice_servers
        .into_iter()
        .map(|s| IceServer {
            urls: s.urls,
            username: s.username,
            password: s.credential,
        })
        .collect();
    if config.relay_only {
        rtc.ice_transport_type = IceTransportsType::Relay;
    }
    let videos = [false, true].map(|screencast| {
        NativeVideoSource::new(
            VideoResolution {
                width: 1280,
                height: 720,
            },
            screencast,
        )
    });
    // Until its first picture a source sends black ones by itself; after this one it doesn't.
    for video in &videos {
        let black = I420Buffer::new_black(2, 2);
        video.capture_frame(&VideoFrameOut::new(VideoRotation::VideoRotation0, black));
    }
    let tracks: [MediaStreamTrack; 3] = [
        microphone.into(),
        factory
            .create_video_track(STREAMS[1], videos[0].clone())
            .into(),
        factory
            .create_video_track(STREAMS[2], videos[1].clone())
            .into(),
    ];
    for track in &tracks {
        track.set_enabled(false);
    }
    drop(entered);

    let (commands, inbox) = unbounded_channel();
    let shared = Arc::new(Shared::default());
    let or = |value: u32, fallback: u32| if value == 0 { fallback } else { value };
    let caps = (or(config.max_height, 1080), or(config.max_fps, 30));
    let load = Load {
        relayed: config.relay_only,
        ..Load::default()
    };
    let plan = load.plan(0, caps);
    let wanted = Wanted::default();
    let mesh = Mesh {
        private: backing.private,
        frames: Frames::new(factory.clone(), backing.encrypts),
        factory: factory.clone(),
        rtc,
        hide_address: config.relay_only,
        caps,
        shapes: [plan.camera, plan.screen].map(|rung| Arc::new(Mutex::new(rung))),
        load,
        pace: Pace::new(Instant::now()),
        judged: Instant::now(),
        run: backing.run,
        chosen: config.chosen,
        tracks: tracks.clone(),
        wanted: wanted.clone(),
        videos,
        on: [false; 3],
        captures: Default::default(),
        ask,
        open: backing.open,
        record: backing.record,
        recording,
        access: HashMap::new(),
        peers: HashMap::new(),
        commands: commands.clone(),
        shared: shared.clone(),
    };
    let thread = std::thread::Builder::new()
        .name("call-media".into())
        .spawn(move || runtime.block_on(mesh.run(inbox)))
        .map_err(|e| Error::Failed(e.to_string()))?;
    Ok(Engine {
        private: backing.private,
        tracks,
        wanted,
        devices: backing.devices,
        factory,
        commands,
        shared,
        thread: Some(thread),
    })
}

impl Engine {
    fn send(&self, command: Command) -> Result<(), Error> {
        self.commands
            .send(command)
            .map_err(|_| Error::Failed("the call has ended".into()))
    }

    /// Off holds from here on, however much the mesh has to do before it takes the command.
    fn switch(&self, track: Track, on: bool) -> Result<(), Error> {
        let slot = track as usize;
        self.wanted[slot].store(on, Ordering::SeqCst);
        if !on {
            self.tracks[slot].set_enabled(false);
        }
        self.send(Command::Switch(track, on))
    }
}

impl CallMedia for Engine {
    fn events(&self, on_event: Box<dyn Fn(MediaEvent) + Send + Sync>) {
        *lock(&self.shared.on_event) = Some(on_event.into());
        // The speaker first, so that one can listen while the microphone is asked about. Nothing to open once the
        // call has ended.
        for kind in [DeviceKind::Speaker, DeviceKind::Microphone] {
            let _ = self.send(Command::Open(kind));
        }
    }

    fn add_peer(&self, peer: &[u8], offer: bool) -> Result<(), Error> {
        self.send(Command::Add {
            peer: peer.to_vec(),
            offer,
        })
    }

    fn remove_peer(&self, peer: &[u8]) {
        // Nothing to remove once the call has ended.
        let _ = self.send(Command::Remove(peer.to_vec()));
    }

    fn signal(&self, peer: &[u8], signal: Signal) -> Result<(), Error> {
        let peer = peer.to_vec();
        let unreadable = |_| Error::Failed("unreadable call signal".into());
        self.send(match signal {
            Signal::Restart => Command::Restart(peer),
            Signal::Watching { camera, screen } => Command::Shown(peer, [camera, screen]),
            Signal::Offer(sdp) => {
                Command::Description(peer, described(self.private, &sdp, SdpType::Offer)?)
            }
            Signal::Answer(sdp) => {
                Command::Description(peer, described(self.private, &sdp, SdpType::Answer)?)
            }
            Signal::Candidate {
                candidate,
                sdp_mid,
                sdp_m_line_index,
            } => Command::Candidate(
                peer,
                IceCandidate::parse(&sdp_mid, sdp_m_line_index, &candidate).map_err(unreadable)?,
            ),
        })
    }

    fn set_key(&self, sender: Option<&[u8]>, epoch: u64, key: &[u8; 32]) -> Result<(), Error> {
        self.send(Command::Key {
            sender: sender.map(<[u8]>::to_vec),
            epoch,
            key: *key,
        })
    }

    fn set_microphone(&self, on: bool) -> Result<(), Error> {
        self.switch(Track::Microphone, on)
    }

    fn set_camera(&self, on: bool) -> Result<(), Error> {
        self.switch(Track::Camera, on)
    }

    fn set_screen(&self, on: bool) -> Result<(), Error> {
        self.switch(Track::Screen, on)
    }

    fn devices(&self) -> Devices {
        (self.devices)(&self.factory)
    }

    fn choose(&self, kind: DeviceKind, name: Option<String>) -> Result<(), Error> {
        self.send(Command::Choose(kind, name))
    }

    fn watch(&self, source: Source, show: Box<dyn Fn(VideoFrame) + Send + Sync>) -> Watch {
        let id = self.shared.next_viewer.fetch_add(1, Ordering::Relaxed);
        lock(&self.shared.viewers)
            .entry(source.clone())
            .or_default()
            .push((id, show.into()));
        // At once: the picture is wanted back quickly. Nothing to tell once the call has ended.
        let _ = self.send(Command::Look);
        let shared = self.shared.clone();
        Watch(Some(Box::new(move || {
            if let Some(list) = lock(&shared.viewers).get_mut(&source) {
                list.retain(|(viewer, _)| *viewer != id);
            }
        })))
    }

    fn hang_up(&self) {
        // Already ended is what was asked for.
        let _ = self.send(Command::HangUp);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.hang_up();
        capture::wait_for(self.thread.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_path_is_looked_for_and_then_given_up() {
        use Effect::{Connected, Disconnected, GiveUp, Nothing, Retry};
        use PathEvent::{State, Tick};
        use PeerConnectionState as Pc;
        let start = Instant::now();
        // Each row: seconds since the start, the event, what follows from it.
        type Row = (u64, PathEvent, Effect);
        let run = |name: &str, path: Path, rows: &[Row]| {
            rows.iter().fold(path, |path, (at, event, wanted)| {
                let (path, effect) = path.on(*event, start + Duration::from_secs(*at));
                assert_eq!(effect, *wanted, "{name}, at {at} s");
                path
            });
        };
        let new = Path::Down {
            tries: 0,
            next: start + FIRST_TRY,
        };
        run(
            "never connects",
            new,
            &[
                (1, State(Pc::Connecting), Nothing),
                (9, Tick, Nothing),
                (10, Tick, Retry),
                (11, State(Pc::Failed), Nothing),
                (13, Tick, Nothing),
                (14, Tick, Retry),
                (22, Tick, Retry),
                (37, Tick, Nothing),
                (38, Tick, GiveUp),
            ],
        );
        run(
            "is lost and found",
            new,
            &[
                (1, State(Pc::Connected), Connected),
                (60, Tick, Nothing),
                (61, State(Pc::Disconnected), Disconnected),
                (62, Tick, Nothing),
                (63, Tick, Retry),
                (64, State(Pc::Connected), Connected),
                (90, Tick, Nothing),
                (91, State(Pc::Failed), Disconnected),
                (93, Tick, Retry),
                (97, Tick, Retry),
                (105, Tick, Retry),
                (121, Tick, GiveUp),
            ],
        );
        run(
            "is closed by us",
            Path::Up,
            &[(1, State(Pc::Closed), Nothing)],
        );
    }

    /// Nobody waits for the call's other work to be rid of their microphone.
    #[test]
    fn switched_off_holds_before_the_command_is_taken() {
        let engine = start(MediaConfig::default(), SYNTHETIC, Arc::new(|_| true)).unwrap();
        engine.events(Box::new(|_| {}));
        for (slot, track) in engine.tracks.iter().enumerate() {
            let which = [Track::Microphone, Track::Camera, Track::Screen][slot];
            for _ in 0..20 {
                engine.switch(which, true).unwrap();
                let until = Instant::now() + Duration::from_secs(20);
                while !track.enabled() {
                    assert!(Instant::now() < until, "never on");
                    std::thread::sleep(Duration::from_millis(1));
                }
                engine.switch(which, false).unwrap();
                assert!(!track.enabled(), "{slot}");
                // On and off faster than the call takes them.
                engine.switch(which, true).unwrap();
                engine.switch(which, false).unwrap();
                assert!(!track.enabled(), "{slot}");
            }
        }
    }

    #[test]
    fn a_description_tells_nothing_about_the_sound() {
        let sent = "v=0\r\na=extmap:1 urn:ietf:params:rtp-hdrext:ssrc-audio-level\r\na=extmap:2 urn:ietf:params:rtp-hdrext:sdes:mid\r\n\
                    a=fmtp:111 minptime=10;useinbandfec=1\r\na=fmtp:97 apt=96\r\n";
        let wanted = "v=0\r\na=extmap:2 urn:ietf:params:rtp-hdrext:sdes:mid\r\n\
                      a=fmtp:111 minptime=10;useinbandfec=1;cbr=1\r\na=fmtp:97 apt=96\r\n";
        assert_eq!(private(sent), wanted);
        assert_eq!(private(wanted), wanted);
    }

    #[test]
    fn a_description_names_only_free_pictures() {
        // Each row: what is offered, and what of it is left.
        for (name, sent, wanted) in [
            (
                "patented first",
                "m=audio 9 RTP 111 8\r\na=rtpmap:111 opus/48000/2\r\na=rtpmap:8 PCMA/8000\r\n\
                 m=video 9 RTP 103 104 49 50 45 98 96 97 119 120 121 47\r\nc=IN IP4 0.0.0.0\r\n\
                 a=rtpmap:103 H264/90000\r\na=rtcp-fb:103 nack\r\na=fmtp:103 packetization-mode=1\r\n\
                 a=rtpmap:104 rtx/90000\r\na=fmtp:104 apt=103\r\na=rtpmap:49 H265/90000\r\n\
                 a=rtpmap:50 rtx/90000\r\na=fmtp:50 apt=49\r\na=rtpmap:45 AV1/90000\r\n\
                 a=rtpmap:98 VP9/90000\r\na=rtpmap:96 VP8/90000\r\na=rtcp-fb:96 nack\r\n\
                 a=rtpmap:97 rtx/90000\r\na=fmtp:97 apt=96\r\na=rtpmap:119 red/90000\r\n\
                 a=rtpmap:120 rtx/90000\r\na=fmtp:120 apt=119\r\na=rtpmap:121 ulpfec/90000\r\n\
                 a=rtpmap:47 flexfec-03/90000\r\na=rtcp-fb:* transport-cc\r\n",
                "m=audio 9 RTP 111 8\r\na=rtpmap:111 opus/48000/2\r\na=rtpmap:8 PCMA/8000\r\n\
                 m=video 9 RTP 96 97 98 45 119 120 121 47\r\nc=IN IP4 0.0.0.0\r\n\
                 a=rtpmap:45 AV1/90000\r\n\
                 a=rtpmap:98 VP9/90000\r\na=rtpmap:96 VP8/90000\r\na=rtcp-fb:96 nack\r\n\
                 a=rtpmap:97 rtx/90000\r\na=fmtp:97 apt=96\r\na=rtpmap:119 red/90000\r\n\
                 a=rtpmap:120 rtx/90000\r\na=fmtp:120 apt=119\r\na=rtpmap:121 ulpfec/90000\r\n\
                 a=rtpmap:47 flexfec-03/90000\r\na=rtcp-fb:* transport-cc\r\n",
            ),
            (
                "a format nothing names, and a resend of nothing",
                "m=video 9 RTP 99 97 96\r\na=rtpmap:96 VP8/90000\r\na=rtpmap:97 rtx/90000\r\n",
                "m=video 9 RTP 96\r\na=rtpmap:96 VP8/90000\r\n",
            ),
        ] {
            assert_eq!(private(sent), wanted, "{name}");
            assert_eq!(private(wanted), wanted, "{name}, again");
        }
    }

    #[test]
    fn a_hidden_address_stays_hidden() {
        let relayed = "candidate:7 1 udp 41885695 192.0.2.1 40000 typ relay raddr 0.0.0.0 rport 0 generation 0";
        for (name, line, shown) in [
            (
                "host",
                "candidate:1 1 udp 2122260223 192.168.1.5 5000 typ host generation 0",
                None,
            ),
            (
                "ipv6 host",
                "candidate:1 1 udp 2122260223 2001:db8::5 5000 typ host",
                None,
            ),
            (
                "tcp host",
                "candidate:1 1 tcp 1518280447 192.168.1.5 9 typ host tcptype active",
                None,
            ),
            (
                "reflexive",
                "candidate:2 1 udp 1686052607 203.0.113.9 5000 typ srflx raddr 192.168.1.5 rport 5000",
                None,
            ),
            (
                "peer reflexive",
                "candidate:2 1 udp 1 203.0.113.9 5000 typ prflx raddr 192.168.1.5 rport 5000",
                None,
            ),
            ("relayed", relayed, Some(relayed)),
            (
                "relayed, saying what the relay saw",
                "candidate:7 1 udp 41885695 192.0.2.1 40000 typ relay raddr 203.0.113.9 rport 5000 generation 0",
                Some(relayed),
            ),
            ("nonsense", "typ", None),
        ] {
            assert_eq!(hidden(line).as_deref(), shown, "{name}");
        }
        let sdp = format!(
            "v=0\r\nm=audio 9\r\na=candidate:1 1 udp 1 192.168.1.5 5 typ host\r\na={relayed}\r\na=end\r\n"
        );
        assert_eq!(
            hidden_description(&sdp),
            format!("v=0\r\nm=audio 9\r\na={relayed}\r\na=end\r\n")
        );
    }
}
