//! The mesh: one task owns every peer connection and takes [`Command`]s in order, so no caller blocks.
//!
//! Each connection carries the same three tracks from the start (microphone, camera, screen). Turning one on or off
//! swaps the sender's track, so nothing is ever negotiated again.

use std::collections::HashMap;
use std::sync::{
    Arc, Mutex, MutexGuard, PoisonError,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

use futures::StreamExt;
use libwebrtc::RtcError;
use libwebrtc::ice_candidate::IceCandidate;
use libwebrtc::media_stream_track::MediaStreamTrack;
use libwebrtc::peer_connection::{
    AnswerOptions, OfferOptions, PeerConnection, PeerConnectionState,
};
use libwebrtc::peer_connection_factory::{
    IceServer, IceTransportsType, PeerConnectionFactory, RtcConfiguration,
    native::PeerConnectionFactoryExt,
};
use libwebrtc::rtp_sender::RtpSender;
use libwebrtc::session_description::{SdpType, SessionDescription};
use libwebrtc::stats::RtcStats;
use libwebrtc::video_frame::{VideoBuffer, VideoFormatType};
use libwebrtc::video_source::{VideoResolution, native::NativeVideoSource};
use libwebrtc::video_stream::native::NativeVideoStream;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use crate::capture::{self, Capture, Device};
use crate::{CallMedia, Error, MediaConfig, MediaEvent, Signal, Source, VideoFrame, Watch};

#[derive(Clone, Copy)]
enum Track {
    Microphone,
    Camera,
    Screen,
}

/// The stream id each [`Track`] travels under, in the order the connections carry them.
const STREAMS: [&str; 3] = ["microphone", "camera", "screen"];
const LEVEL_EVERY: Duration = Duration::from_millis(200);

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
    Add { peer: Vec<u8>, offer: bool },
    Remove(Vec<u8>),
    Description(Vec<u8>, SessionDescription),
    Candidate(Vec<u8>, IceCandidate),
    State(Vec<u8>, PeerConnectionState),
    Remote(Vec<u8>, MediaStreamTrack, String),
    Switch(Track, bool),
    HangUp,
}

/// Where one connection is. Candidates can't be added before the other side's description, so they wait for it.
enum Link {
    Waiting(Vec<IceCandidate>),
    Described,
    Connected,
}

enum LinkEvent {
    Description,
    Candidate(IceCandidate),
    State(PeerConnectionState),
}

enum Effect {
    Nothing,
    Add(Vec<IceCandidate>),
    Up,
    Down,
}

impl Link {
    fn on(self, event: LinkEvent) -> (Link, Effect) {
        use PeerConnectionState as Pc;
        match (self, event) {
            (Link::Waiting(mut held), LinkEvent::Candidate(c)) => {
                held.push(c);
                (Link::Waiting(held), Effect::Nothing)
            }
            (Link::Waiting(held), LinkEvent::Description) => (Link::Described, Effect::Add(held)),
            (link, LinkEvent::Candidate(c)) => (link, Effect::Add(vec![c])),
            (Link::Described, LinkEvent::State(Pc::Connected)) => (Link::Connected, Effect::Up),
            (Link::Connected, LinkEvent::State(Pc::Disconnected | Pc::Failed | Pc::Closed)) => {
                (Link::Described, Effect::Down)
            }
            // Never got through.
            (link, LinkEvent::State(Pc::Failed)) => (link, Effect::Down),
            (link, _) => (link, Effect::Nothing),
        }
    }
}

struct Peer {
    connection: PeerConnection,
    link: Link,
    /// In [`STREAMS`] order; empty until the tracks are attached.
    senders: Vec<RtpSender>,
    viewing: Vec<JoinHandle<()>>,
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
    factory: PeerConnectionFactory,
    rtc: RtcConfiguration,
    max_height: u32,
    max_fps: u32,
    tracks: [MediaStreamTrack; 3],
    videos: [NativeVideoSource; 2],
    on: [bool; 3],
    captures: [Option<Capture>; 3],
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
                        if let Err(error) = self.take(command).await {
                            self.shared.emit(MediaEvent::Problem { message: error.to_string() });
                        }
                    }
                },
                _ = levels.tick() => self.levels().await,
            }
        }
        self.peers.clear();
        self.captures = Default::default();
        self.factory.release_platform_adm();
    }

    async fn take(&mut self, command: Command) -> Result<(), Error> {
        match command {
            Command::Add { peer, offer } => self.add(peer, offer).await?,
            Command::Remove(peer) => {
                self.peers.remove(&peer);
            }
            Command::Description(id, description) => {
                let Some(peer) = self.peers.get_mut(&id) else {
                    return Ok(());
                };
                let offered = description.sdp_type() == SdpType::Offer;
                peer.connection
                    .set_remote_description(description)
                    .await
                    .map_err(failed)?;
                if offered {
                    // Only now: `add_track` takes over the transceivers the offer made.
                    Self::attach(peer, &self.tracks, self.on)?;
                    let answer = peer
                        .connection
                        .create_answer(AnswerOptions::default())
                        .await
                        .map_err(failed)?;
                    let sdp = answer.to_string();
                    peer.connection
                        .set_local_description(answer)
                        .await
                        .map_err(failed)?;
                    self.shared.emit(MediaEvent::Signal {
                        peer: id.clone(),
                        signal: Signal::Answer(sdp),
                    });
                }
                self.step(&id, LinkEvent::Description).await?;
            }
            Command::Candidate(peer, candidate) => {
                self.step(&peer, LinkEvent::Candidate(candidate)).await?
            }
            Command::State(peer, state) => self.step(&peer, LinkEvent::State(state)).await?,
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
            Command::Switch(track, on) => self.switch(track, on)?,
            Command::HangUp => {}
        }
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
        let (shared, peer) = (self.shared.clone(), id.clone());
        connection.on_ice_candidate(Some(Box::new(move |c: IceCandidate| {
            let signal = Signal::Candidate {
                candidate: c.candidate(),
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
            connection,
            link: Link::Waiting(Vec::new()),
            senders: Vec::new(),
            viewing: Vec::new(),
        };
        if offer {
            Self::attach(&mut new, &self.tracks, self.on)?;
            // `None`: the default, `Some(false)`, would stop us receiving.
            let options = OfferOptions {
                ice_restart: false,
                offer_to_receive_audio: None,
                offer_to_receive_video: None,
            };
            let description = new.connection.create_offer(options).await.map_err(failed)?;
            let sdp = description.to_string();
            new.connection
                .set_local_description(description)
                .await
                .map_err(failed)?;
            self.shared.emit(MediaEvent::Signal {
                peer: id.clone(),
                signal: Signal::Offer(sdp),
            });
        }
        self.peers.insert(id, new);
        Ok(())
    }

    fn attach(peer: &mut Peer, tracks: &[MediaStreamTrack; 3], on: [bool; 3]) -> Result<(), Error> {
        if !peer.senders.is_empty() {
            return Ok(());
        }
        // All three are added before any is taken off again, or a later one would reuse its place.
        for (track, stream) in tracks.iter().zip(STREAMS) {
            peer.senders.push(
                peer.connection
                    .add_track(track.clone(), &[stream])
                    .map_err(failed)?,
            );
        }
        for (sender, _) in peer.senders.iter().zip(on).filter(|(_, on)| !on) {
            sender.set_track(None).map_err(failed)?;
        }
        Ok(())
    }

    fn switch(&mut self, track: Track, on: bool) -> Result<(), Error> {
        let slot = track as usize;
        if self.on[slot] == on {
            return Ok(());
        }
        self.on[slot] = on;
        let device = match track {
            Track::Microphone => None,
            Track::Camera => Some((Device::Camera, &self.videos[0])),
            Track::Screen => Some((Device::Screen, &self.videos[1])),
        };
        self.captures[slot] = device.filter(|_| on).map(|(device, video)| {
            capture::start(
                device,
                video.clone(),
                self.max_height,
                self.max_fps,
                self.shared.clone(),
            )
        });
        for peer in self.peers.values() {
            if let Some(sender) = peer.senders.get(slot) {
                sender
                    .set_track(on.then(|| self.tracks[slot].clone()))
                    .map_err(failed)?;
            }
        }
        Ok(())
    }

    async fn step(&mut self, id: &[u8], event: LinkEvent) -> Result<(), Error> {
        let Some(peer) = self.peers.get_mut(id) else {
            return Ok(());
        };
        let link = std::mem::replace(&mut peer.link, Link::Described);
        let (link, effect) = link.on(event);
        peer.link = link;
        match effect {
            Effect::Nothing => {}
            Effect::Add(candidates) => {
                for candidate in candidates {
                    peer.connection
                        .add_ice_candidate(candidate)
                        .await
                        .map_err(failed)?;
                }
            }
            Effect::Up => self
                .shared
                .emit(MediaEvent::Connected { peer: id.to_vec() }),
            Effect::Down => self
                .shared
                .emit(MediaEvent::Disconnected { peer: id.to_vec() }),
        }
        Ok(())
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
                    RtcStats::InboundRtp(s) if s.stream.kind == "audio" => {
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

struct Engine {
    factory: PeerConnectionFactory,
    commands: UnboundedSender<Command>,
    shared: Arc<Shared>,
}

/// A call's media. `max_height` and `max_fps` of 0 mean 1080 and 30.
pub fn engine(config: MediaConfig) -> Result<Box<dyn CallMedia>, Error> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::Failed(e.to_string()))?;
    // libwebrtc's video sources spawn a task when they are made.
    let entered = runtime.enter();
    let factory = PeerConnectionFactory::default();
    // The system's microphone and speakers, with libwebrtc's echo cancellation. Without them a call still shows video.
    if factory.acquire_platform_adm() {
        factory.set_adm_recording_enabled(true);
        factory.set_adm_playout_enabled(true);
    }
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
    let tracks = [
        factory.create_device_audio_track(STREAMS[0]).into(),
        factory
            .create_video_track(STREAMS[1], videos[0].clone())
            .into(),
        factory
            .create_video_track(STREAMS[2], videos[1].clone())
            .into(),
    ];
    drop(entered);

    let (commands, inbox) = unbounded_channel();
    let shared = Arc::new(Shared::default());
    let or = |value: u32, fallback: u32| if value == 0 { fallback } else { value };
    let mesh = Mesh {
        factory: factory.clone(),
        rtc,
        max_height: or(config.max_height, 1080),
        max_fps: or(config.max_fps, 30),
        tracks,
        videos,
        on: [false; 3],
        captures: Default::default(),
        peers: HashMap::new(),
        commands: commands.clone(),
        shared: shared.clone(),
    };
    std::thread::Builder::new()
        .name("call-media".into())
        .spawn(move || runtime.block_on(mesh.run(inbox)))
        .map_err(|e| Error::Failed(e.to_string()))?;
    Ok(Box::new(Engine {
        factory,
        commands,
        shared,
    }))
}

impl Engine {
    fn send(&self, command: Command) -> Result<(), Error> {
        self.commands
            .send(command)
            .map_err(|_| Error::Failed("the call has ended".into()))
    }
}

impl CallMedia for Engine {
    fn events(&self, on_event: Box<dyn Fn(MediaEvent) + Send + Sync>) {
        *lock(&self.shared.on_event) = Some(on_event.into());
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
            Signal::Offer(sdp) => Command::Description(
                peer,
                SessionDescription::parse(&sdp, SdpType::Offer).map_err(unreadable)?,
            ),
            Signal::Answer(sdp) => Command::Description(
                peer,
                SessionDescription::parse(&sdp, SdpType::Answer).map_err(unreadable)?,
            ),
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

    fn set_microphone(&self, on: bool) -> Result<(), Error> {
        if on && self.factory.recording_devices() <= 0 {
            return Err(Error::NotFound("microphone"));
        }
        self.send(Command::Switch(Track::Microphone, on))
    }

    fn set_camera(&self, on: bool) -> Result<(), Error> {
        self.send(Command::Switch(Track::Camera, on))
    }

    fn set_screen(&self, on: bool) -> Result<(), Error> {
        self.send(Command::Switch(Track::Screen, on))
    }

    fn watch(&self, source: Source, show: Box<dyn Fn(VideoFrame) + Send + Sync>) -> Watch {
        let id = self.shared.next_viewer.fetch_add(1, Ordering::Relaxed);
        lock(&self.shared.viewers)
            .entry(source.clone())
            .or_default()
            .push((id, show.into()));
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
    }
}
