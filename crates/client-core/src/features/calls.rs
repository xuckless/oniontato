//! Calls: a mesh of peer connections. The server says who is in and when it ends; signals are sealed, and every frame
//! of sound and picture encrypted, with keys of the conversation's MLS group.

mod keys;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    pin::Pin,
    sync::{Arc, PoisonError, Weak},
    time::Duration,
};

use oniontato_media::{
    Access, CallMedia, Chosen, DeviceKind, Devices, IceServer, MediaConfig, MediaEvent, Signal,
    Source,
};
use oniontato_policy::keys as settings;
use oniontato_protocol::{
    self as protocol, CallEnd, MediaState, address, call_signal_content::Body as Sealed,
    client_frame, content, server_frame,
};
use tokio::sync::mpsc;

use super::{FeatureEvent, tell};
use crate::{
    AccountId, Id, MediaEvents,
    action::OrgAction,
    conversations::{self, Chat},
    ctx::{Ctx, Error, now, random, reply},
    event::Change,
    messages,
    state::{
        AppState, Call, CallPeer, CallPhase, CallReaction, ConversationKind, Membership, Privacy,
        call_end_words,
    },
};

pub(crate) use keys::{Keys, Numbers};

/// A level above this counts as speaking.
const SPEAKING: f32 = 0.1;
/// What the media engine says that we haven't got to. Loudness is left out from half of it on.
const EVENTS: usize = 1024;
const REACTION_SHOWS: Duration = Duration::from_secs(5);
const REACTIONS: usize = 50;
/// The longest emoji, with its joiners and colours, are below this many bytes.
const REACTION_BYTES: usize = 64;
const CLIP: Duration = Duration::from_secs(3);

/// The call this account is ringing with or in. None: no call.
pub(crate) struct Live {
    id: Id,
    conversation: Id,
    /// The newest of the server's descriptions we followed.
    revision: u64,
    stage: Stage,
}

enum Stage {
    Ringing,
    Joined(Joined),
}

struct Joined {
    media: Arc<dyn CallMedia>,
    chosen: Chosen,
    /// Our microphone, camera and screen.
    mine: MediaState,
    /// The other devices.
    peers: Vec<Vec<u8>>,
    link: Link,
}

/// Whether sound and pictures ever got through: never connecting and losing the way are told apart.
/// Never -> Made, at the first connection.
#[derive(Clone, Copy)]
enum Link {
    Never,
    Made,
}

impl Link {
    /// Why the call is over when the way to the only other one is given up.
    fn given_up(self) -> CallEnd {
        match self {
            Self::Never => CallEnd::NoPath,
            Self::Made => CallEnd::PathLost,
        }
    }
}

#[derive(Clone, Copy)]
enum Track {
    Microphone,
    Camera,
    Screen,
}

enum Input {
    Start {
        conversation: Id,
        video: bool,
    },
    Answer {
        video: bool,
    },
    End,
    Turn(Track, bool),
    React(String),
    Devices,
    Capture {
        source: Source,
        folder: PathBuf,
    },
    Server(protocol::Call),
    /// We signed in again: the server may have forgotten us, or the call.
    SignedIn,
    /// From the media engine of the call with this id.
    Media(Id, MediaChange),
}

enum MediaChange {
    Connected(Vec<u8>),
    Lost(Vec<u8>),
    Stopped(Track),
    Device(DeviceKind, Access),
}

pub(crate) enum PeerChange {
    Connected(bool),
    Sending(MediaState),
    Speaking(bool),
}

pub(crate) enum Event {
    Show(Box<Call>),
    Phase(Id, CallPhase),
    /// Who else is in it, and when it ends by itself.
    Peers(Id, Vec<(Id, Vec<u8>)>, i64),
    Peer(Id, Vec<u8>, PeerChange),
    Own(Id, MediaState),
    Devices(Id, Devices),
    Access(Id, DeviceKind, Access),
    Reaction(Id, CallReaction),
    ReactionOver(Id, Id),
    Ended(Id),
    /// The call going on in a conversation, joined or not.
    Active(Id, Option<Id>),
    /// We were away; the server says again what goes on.
    NoneActive,
}

pub(super) fn reduce(state: &mut AppState, account: AccountId, event: Event) {
    let id = match &event {
        Event::Show(call) => {
            if state
                .call
                .as_ref()
                .is_none_or(|c| c.id == call.id || matches!(c.phase, CallPhase::Failed(_)))
            {
                state.call = Some((**call).clone());
            }
            return;
        }
        Event::Active(conversation, active) => {
            let chat = crate::reducer::account_mut(state, account)
                .and_then(|a| a.conversations.iter_mut().find(|c| c.id == *conversation));
            if let Some(chat) = chat {
                chat.active_call = *active;
            }
            return;
        }
        Event::NoneActive => {
            if let Some(account) = crate::reducer::account_mut(state, account) {
                account
                    .conversations
                    .iter_mut()
                    .for_each(|c| c.active_call = None);
            }
            return;
        }
        Event::Phase(id, _)
        | Event::Peers(id, ..)
        | Event::Peer(id, ..)
        | Event::Own(id, _)
        | Event::Devices(id, _)
        | Event::Access(id, ..)
        | Event::Reaction(id, _)
        | Event::ReactionOver(id, _)
        | Event::Ended(id) => *id,
    };
    let Some(call) = state.call.as_mut().filter(|c| c.id == id) else {
        return;
    };
    match event {
        // Failed stays until the person ends it; an active call doesn't go back to connecting.
        Event::Phase(_, next) => match (&call.phase, next) {
            (CallPhase::Failed(_), _) | (CallPhase::Active { .. }, CallPhase::Connecting) => {}
            (_, next) => call.phase = next,
        },
        Event::Devices(_, devices) => call.devices = devices,
        Event::Access(_, kind, Access::Open) => {
            call.access.remove(&kind);
        }
        Event::Access(_, kind, access) => {
            call.access.insert(kind, access);
        }
        Event::Reaction(_, reaction) => {
            call.reactions.push(reaction);
            let extra = call.reactions.len().saturating_sub(REACTIONS);
            call.reactions.drain(..extra);
        }
        Event::ReactionOver(_, over) => call.reactions.retain(|r| r.id != over),
        Event::Peers(_, wanted, expires_at) => {
            call.expires_at = expires_at;
            call.peers = wanted
                .into_iter()
                .map(|(user, device)| {
                    let known = call.peers.iter().find(|p| p.device == device).cloned();
                    known.unwrap_or(CallPeer {
                        user,
                        device,
                        microphone: true,
                        ..CallPeer::default()
                    })
                })
                .collect();
        }
        Event::Peer(_, device, change) => {
            let Some(peer) = call.peers.iter_mut().find(|p| p.device == device) else {
                return;
            };
            match change {
                PeerChange::Connected(connected) => peer.connected = connected,
                PeerChange::Speaking(speaking) => peer.speaking = speaking,
                PeerChange::Sending(m) => {
                    (peer.microphone, peer.camera, peer.screen) = (m.microphone, m.camera, m.screen)
                }
            }
        }
        Event::Own(_, m) => {
            (call.microphone, call.camera, call.screen) = (m.microphone, m.camera, m.screen)
        }
        Event::Ended(_) => state.call = None,
        Event::Show(_) | Event::Active(..) | Event::NoneActive => {}
    }
}

/// The chosen devices as kept on disk: camera, microphone, speaker, screen.
pub(crate) fn chosen_bytes(chosen: &Chosen) -> Result<Vec<u8>, Error> {
    let list = [
        &chosen.camera,
        &chosen.microphone,
        &chosen.speaker,
        &chosen.screen,
    ];
    serde_json::to_vec(&list).map_err(|e| Error::Storage(e.to_string()))
}

pub(crate) fn chosen(bytes: &[u8]) -> Result<Chosen, Error> {
    let [camera, microphone, speaker, screen] =
        serde_json::from_slice(bytes).map_err(|e| Error::Storage(e.to_string()))?;
    Ok(Chosen {
        camera,
        microphone,
        speaker,
        screen,
    })
}

fn say(ctx: &Ctx, event: Event) {
    tell(ctx, FeatureEvent::Calls(event));
}

fn notice(ctx: &Ctx, text: String) {
    ctx.emit.send(crate::event::Event::Notice {
        text,
        problem: false,
    });
}

fn mine(ctx: &Ctx) -> Result<(Id, Vec<u8>), Error> {
    let identity = ctx
        .core()
        .identity()?
        .ok_or(Error::Invalid("This device has no account."))?;
    Ok((
        Id::from_slice(&identity.user_id).ok_or(Error::Protocol)?,
        identity.device_id,
    ))
}

fn flag(ctx: &Ctx, key: &str) -> bool {
    ctx.me().is_some_and(|a| a.policy.flag(key))
}

fn shown(ctx: &Ctx, live: &Live, video: bool, phase: CallPhase, expires_at: i64) -> Event {
    Event::Show(Box::new(Call {
        account: ctx.account,
        conversation: live.conversation,
        id: live.id,
        phase,
        video,
        microphone: false,
        camera: false,
        screen: false,
        peers: Vec::new(),
        expires_at,
        reactions: Vec::new(),
        devices: Devices::default(),
        access: HashMap::new(),
    }))
}

fn direct(ctx: &Ctx, conversation: Id) -> bool {
    ctx.me().is_some_and(|a| {
        a.conversations
            .iter()
            .any(|c| c.id == conversation && c.kind == ConversationKind::Direct)
    })
}

async fn join(ctx: &Ctx, id: Id) -> Result<protocol::Call, Error> {
    let join = protocol::JoinCall {
        call_id: id.0.to_vec().into(),
    };
    reply!(
        ctx.conn.request(client_frame::Body::JoinCall(join)).await?,
        Call
    )
}

async fn leave(ctx: &Ctx, id: Id) -> Result<(), Error> {
    let leave = protocol::LeaveCall {
        call_id: id.0.to_vec().into(),
    };
    match ctx.conn.request(client_frame::Body::LeaveCall(leave)).await {
        // When we are back the server says we are still in, and is told again.
        Ok(_) | Err(Error::Offline) => Ok(()),
        Err(error) => Err(error),
    }
}

/// Signs and seals one signal to one device of the call. Nobody waits for it: a signal that gets lost is mended by the media
/// engine's next try, and by saying our state again once connected.
fn send(ctx: &Ctx, to: &[u8], body: Sealed) -> Result<(), Error> {
    let from = mine(ctx)?.1;
    let content = protocol::CallSignalContent {
        body: Some(body),
        sequence: ctx.call_numbers().next(now()),
    };
    let core = ctx.core();
    let signal = match ctx.call_keys().as_ref() {
        Some(keys) => keys.seal(&core, &from, to, &content)?,
        // The call has ended.
        None => return Ok(()),
    };
    ctx.conn.notify(client_frame::Body::CallSignal(signal));
    Ok(())
}

/// What the media engine says, and signals whose key has come, until the call drops the engine. The context is held
/// weakly: the call lives inside it.
fn listen(
    ctx: Weak<Ctx>,
    id: Id,
    mut events: mpsc::Receiver<MediaEvent>,
) -> Pin<Box<dyn Future<Output = ()> + Send>> {
    // Boxed with its type named: what it hears can start the next call, which listens again.
    Box::pin(async move {
        let Some(new_key) = ctx.upgrade().map(|ctx| ctx.new_call_key.clone()) else {
            return;
        };
        let mut speaking: HashSet<Vec<u8>> = HashSet::new();
        loop {
            let event = tokio::select! {
                event = events.recv() => match event {
                    Some(event) => Some(event),
                    None => return,
                },
                () = new_key.notified() => None,
            };
            let Some(ctx) = ctx.upgrade() else { return };
            let result = match event {
                None => signalled(&ctx, None).await,
                Some(MediaEvent::Signal { peer, signal }) => {
                    let body = match signal {
                        Signal::Offer(sdp) => Sealed::Offer(sdp),
                        Signal::Answer(sdp) => Sealed::Answer(sdp),
                        Signal::Restart => Sealed::Restart(true),
                        Signal::Watching { camera, screen } => {
                            Sealed::Watching(protocol::Watching { camera, screen })
                        }
                        Signal::Candidate {
                            candidate,
                            sdp_mid,
                            sdp_m_line_index,
                        } => Sealed::Candidate(protocol::IceCandidate {
                            candidate,
                            sdp_mid,
                            sdp_m_line_index,
                        }),
                    };
                    send(&ctx, &peer, body)
                }
                Some(MediaEvent::Connected { peer }) => {
                    step(&ctx, Input::Media(id, MediaChange::Connected(peer))).await
                }
                Some(MediaEvent::Disconnected { peer }) => {
                    say(&ctx, Event::Peer(id, peer, PeerChange::Connected(false)));
                    Ok(())
                }
                Some(MediaEvent::Lost { peer }) => {
                    step(&ctx, Input::Media(id, MediaChange::Lost(peer))).await
                }
                Some(MediaEvent::Device { kind, access }) => {
                    step(&ctx, Input::Media(id, MediaChange::Device(kind, access))).await
                }
                Some(MediaEvent::Stopped { source }) => {
                    let track = match source {
                        Source::OwnScreen => Track::Screen,
                        _ => Track::Camera,
                    };
                    step(&ctx, Input::Media(id, MediaChange::Stopped(track))).await
                }
                Some(MediaEvent::Level {
                    peer: Some(peer),
                    level,
                }) => {
                    let speaks = level > SPEAKING;
                    let changed = if speaks {
                        speaking.insert(peer.clone())
                    } else {
                        speaking.remove(&peer)
                    };
                    if changed {
                        say(&ctx, Event::Peer(id, peer, PeerChange::Speaking(speaks)));
                    }
                    Ok(())
                }
                Some(MediaEvent::Level { peer: None, .. }) => Ok(()),
                Some(MediaEvent::Problem { message }) => {
                    ctx.emit.problem(message);
                    Ok(())
                }
            };
            if let Err(error) = result {
                log::warn!("call: {error}");
            }
        }
    })
}

/// Where to find the server's STUN and TURN. The server leaves the host out when it has no domain: then it is where we
/// reached it. So too on a tailnet, which carries calls, whatever public name the server has.
fn with_host(url: &str, address: &str) -> String {
    let host = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = host.split('/').next().unwrap_or_default();
    // A port follows the last colon, unless that is inside an IPv6 address.
    let host = match host.rsplit_once(':') {
        Some((name, port)) if !port.contains(']') => name,
        _ => host,
    };
    let parts = url.split_once(':').and_then(|(scheme, rest)| {
        let (named, port) = rest.rsplit_once(':')?;
        Some((scheme, named, port))
    });
    match parts {
        Some((scheme, named, port))
            if named.is_empty() || address::span(address) == Ok(address::Span::Tailnet) =>
        {
            format!("{scheme}:{host}:{port}")
        }
        _ => url.to_owned(),
    }
}

/// Starts the media engine for a call the server has us in.
async fn connect(
    ctx: &Arc<Ctx>,
    call: &protocol::Call,
    id: Id,
    video: bool,
) -> Result<Joined, Error> {
    let factory = ctx
        .media
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let factory = factory.ok_or(oniontato_media::Error::NotAvailable("call media"))?;
    let (policy, state) = (
        ctx.me().map(|a| a.policy.clone()).unwrap_or_default(),
        ctx.state(),
    );
    // The person's privacy level or the org's, whichever is stricter; or the org's route for calls.
    let relay_only = ctx
        .me()
        .is_some_and(|me| state.privacy(&me) == Privacy::Private)
        || policy.text(settings::CALLS_ROUTE) == "server";
    if relay_only && call.ice_servers.is_empty() {
        return Err(Error::Invalid(
            "This call would have to go through the server, which can't carry calls now.",
        ));
    }
    let address = ctx.conn.address();
    let number = |key| u32::try_from(policy.number(key)).unwrap_or(u32::MAX);
    let config = MediaConfig {
        ice_servers: call
            .ice_servers
            .iter()
            .map(|s| IceServer {
                urls: s.urls.iter().map(|url| with_host(url, &address)).collect(),
                username: s.username.clone(),
                credential: s.credential.clone(),
            })
            .collect(),
        relay_only,
        max_height: number(settings::CALLS_MAX_VIDEO_HEIGHT),
        max_fps: number(settings::CALLS_MAX_VIDEO_FPS),
        chosen: state.settings.call_devices.clone(),
    };
    let chosen = config.chosen.clone();
    let (sender, events) = mpsc::channel(EVENTS);
    let report: MediaEvents = Arc::new(move |event| {
        if matches!(event, MediaEvent::Level { .. }) && sender.capacity() < EVENTS / 2 {
            return;
        }
        // Closed once the call is over. A signal lost because we are that far behind is mended by the next try.
        if let Err(mpsc::error::TrySendError::Full(_)) = sender.try_send(event) {
            log::warn!("call media says more than can be followed");
        }
    });
    // Starting libwebrtc takes a moment, and everything else runs on this thread. No device is waited for.
    let media = tokio::task::spawn_blocking(move || factory(config, report))
        .await
        .map_err(|_| oniontato_media::Error::Failed("the media engine did not start".into()))??;
    // Someone without a microphone or camera still hears and sees the others.
    let turned_on = |result: Result<(), oniontato_media::Error>| match result {
        Ok(()) => true,
        Err(error) => {
            ctx.emit.problem(error);
            false
        }
    };
    let mine = MediaState {
        microphone: turned_on(media.set_microphone(true)),
        camera: video && turned_on(media.set_camera(true)),
        screen: false,
    };
    tokio::spawn(listen(Arc::downgrade(ctx), id, events));
    Ok(Joined {
        media,
        chosen,
        mine,
        peers: Vec::new(),
        link: Link::Never,
    })
}

/// Gives the engine the frame keys of the group's epoch: ours, and those of each device in `peers`. One it has already
/// changes nothing.
fn arm(
    ctx: &Ctx,
    conversation: Id,
    call: Id,
    media: &dyn CallMedia,
    peers: &[Vec<u8>],
) -> Result<(), Error> {
    let me = mine(ctx)?.1;
    let core = ctx.core();
    let theirs = peers.iter().map(|peer| (Some(&peer[..]), &peer[..]));
    for (sender, device) in std::iter::once((None, &me[..])).chain(theirs) {
        let (epoch, key) = core.media_key(conversation.0, call.0, device)?;
        media.set_key(sender, epoch, &key)?;
    }
    Ok(())
}

/// Makes the peer connections those the server lists. The smaller device id makes the offer.
fn mesh(ctx: &Ctx, id: Id, joined: &mut Joined, call: &protocol::Call) -> Result<(), Error> {
    let me = mine(ctx)?.1;
    let others: Vec<_> = call
        .peers
        .iter()
        .filter(|p| p.device_id[..] != me[..])
        // Whose device it is: as this device checked for itself, where it has.
        .filter_map(|p| {
            let user = owner(ctx, &p.device_id).or_else(|| Id::from_slice(&p.user_id))?;
            Some((user, p.device_id.to_vec()))
        })
        .collect();
    let wanted: Vec<Vec<u8>> = others.iter().map(|(_, device)| device.clone()).collect();
    say(ctx, Event::Peers(id, others, call.expires_at));
    for gone in joined.peers.iter().filter(|p| !wanted.contains(p)) {
        joined.media.remove_peer(gone);
    }
    let conversation = Id::from_slice(&call.conversation_id).ok_or(Error::Protocol)?;
    arm(ctx, conversation, id, &*joined.media, &wanted)?;
    for new in wanted.iter().filter(|p| !joined.peers.contains(p)) {
        joined.media.add_peer(new, me < *new)?;
    }
    joined.peers = wanted;
    Ok(())
}

/// Lets go of the call on this device: no engine, no keys.
fn finish(ctx: &Ctx, live: Live) {
    if let Stage::Joined(joined) = live.stage {
        joined.media.hang_up();
    }
    *ctx.call_keys() = None;
    say(ctx, Event::Ended(live.id));
}

/// Keeps why the call ends, for its line in the chat.
fn because(ctx: &Ctx, call: Id, end: CallEnd) {
    *ctx.call_why.lock().unwrap_or_else(PoisonError::into_inner) = Some((call, end));
}

/// Why this call ends: what the server saw, else what a device said.
fn end_of(ctx: &Ctx, id: Id, call: &protocol::Call) -> CallEnd {
    let told = *ctx.call_why.lock().unwrap_or_else(PoisonError::into_inner);
    match (call.end(), told) {
        (CallEnd::HungUp, Some((of, end))) if of == id => end,
        (seen, _) => seen,
    }
}

/// Tells devices why this one is about to leave a call that nobody chose to.
fn give_up(ctx: &Ctx, peers: &[Vec<u8>], end: CallEnd) {
    for peer in peers {
        // They see the call end either way.
        if let Err(error) = send(ctx, peer, Sealed::GaveUp(end.into())) {
            log::warn!("call signal: {error}");
        }
    }
}

/// [`finish`], but the call stays on the screen with what went wrong until the person closes it. The others are told
/// that nobody chose this.
async fn fail(ctx: &Ctx, live: Live, end: CallEnd, why: String) -> Result<(), Error> {
    let id = live.id;
    because(ctx, id, end);
    if let Stage::Joined(joined) = live.stage {
        give_up(ctx, &joined.peers, end);
        joined.media.hang_up();
    }
    *ctx.call_keys() = None;
    say(ctx, Event::Phase(id, CallPhase::Failed(why)));
    leave(ctx, id).await
}

/// We are in the server's call: keys, media, then the mesh. All of it or none: when something fails we leave, and the
/// call shows why.
async fn enter(ctx: &Arc<Ctx>, call: protocol::Call, video: bool) -> Result<Option<Live>, Error> {
    let id = Id::from_slice(&call.call_id).ok_or(Error::Protocol)?;
    let conversation = Id::from_slice(&call.conversation_id).ok_or(Error::Protocol)?;
    let me = mine(ctx)?.1;
    let alone = call.peers.iter().all(|p| p.device_id[..] == me[..]);
    let phase = match (alone, call.ringing) {
        (true, true) => CallPhase::RingingOut,
        // In a channel people come when they like.
        (true, false) => CallPhase::Active { since: now() },
        (false, _) => CallPhase::Connecting,
    };
    let mut live = Live {
        id,
        conversation,
        revision: call.revision,
        stage: Stage::Ringing,
    };
    say(ctx, shown(ctx, &live, call.video, phase, call.expires_at));
    // The core's lock ends with this statement: what follows takes it again.
    let keys = Keys::new(&ctx.core(), conversation, id);
    let entered = match keys {
        Ok(keys) => {
            *ctx.call_keys() = Some(keys);
            let video = video && flag(ctx, settings::CALLS_VIDEO);
            match connect(ctx, &call, id, video).await {
                Ok(mut joined) => {
                    say(ctx, Event::Own(id, joined.mine));
                    let meshed = mesh(ctx, id, &mut joined, &call);
                    live.stage = Stage::Joined(joined);
                    meshed
                }
                Err(error) => Err(error),
            }
        }
        Err(error) => Err(error),
    };
    match entered {
        Ok(()) => Ok(Some(live)),
        // The call shows why.
        Err(error) => {
            // No connection is made yet: those to tell are whoever the server has in the call.
            let others = call.peers.iter().map(|p| p.device_id.to_vec());
            let others: Vec<_> = others.filter(|device| *device != me).collect();
            give_up(ctx, &others, CallEnd::Failed);
            let why = error.to_string();
            fail(ctx, live, CallEnd::Failed, why).await.map(|()| None)
        }
    }
}

/// The server chose this device to write the call into the conversation.
async fn write_note(ctx: &Ctx, conversation: Id, call: &protocol::Call) -> Result<(), Error> {
    let note = protocol::CallNote {
        video: call.video,
        end: end_of(
            ctx,
            Id::from_slice(&call.call_id).ok_or(Error::Protocol)?,
            call,
        )
        .into(),
        duration_ms: match call.answered_at {
            0 => 0,
            answered_at => call.ended_at - answered_at,
        },
        missed: call.answered_at == 0,
    };
    let content = protocol::Content {
        body: Some(content::Body::Call(note)),
        disappear_after_ms: Chat::load(&ctx.db, conversation)?.wire().disappear_after_ms,
        ..Default::default()
    };
    messages::send_content(ctx, conversation, content).await
}

/// Starts a call, or joins the one that goes on in the conversation.
async fn start(ctx: &Arc<Ctx>, conversation: Id, video: bool) -> Result<Option<Live>, Error> {
    let chat = ctx.me().and_then(|a| {
        a.conversations
            .iter()
            .find(|c| c.id == conversation)
            .cloned()
    });
    let chat = chat.ok_or(Error::Invalid("That conversation is gone."))?;
    if chat.server_readable {
        return Err(Error::Invalid(
            "Calls are always end-to-end encrypted, so a channel the server can read has none.",
        ));
    }
    if chat.membership == Membership::Gone {
        return Err(Error::Invalid(
            "The server no longer has this conversation.",
        ));
    }
    if chat.membership == Membership::WaitingForKeys {
        return Err(Error::Invalid(
            "This device is still waiting for this conversation's keys.",
        ));
    }
    let start = protocol::StartCall {
        conversation_id: conversation.0.to_vec().into(),
        video,
    };
    let call = reply!(
        ctx.conn
            .request(client_frame::Body::StartCall(start))
            .await?,
        Call
    )?;
    let id = Id::from_slice(&call.call_id).ok_or(Error::Protocol)?;
    let me = mine(ctx)?.1;
    let ours = |p: &protocol::CallPeer| p.device_id[..] == me[..];
    let call = match (call.peers.iter().any(ours), call.peers.iter().all(ours)) {
        (true, true) => call,
        // We were in it and it broke off: the others must see us go before we come again.
        (true, false) => {
            leave(ctx, id).await?;
            join(ctx, id).await?
        }
        // A call already going on is returned without us in it.
        (false, _) => join(ctx, id).await?,
    };
    enter(ctx, call, video).await
}

/// The call's lifecycle: none -> Ringing -> Joined -> none, or none -> Joined (we start or join one). The lock is held
/// across requests, so pushes and signals wait for the step they follow.
async fn step(ctx: &Arc<Ctx>, input: Input) -> Result<(), Error> {
    let mut slot = ctx.call.lock().await;
    let elsewhere = ctx
        .state()
        .call
        .as_ref()
        .is_some_and(|c| c.account != ctx.account && !matches!(c.phase, CallPhase::Failed(_)));
    let input = match (&*slot, input) {
        // Two people call each other at once, or one calls back while it rings: that is an answer.
        (
            Some(Live {
                conversation: ringing,
                stage: Stage::Ringing,
                ..
            }),
            Input::Start {
                conversation,
                video,
            },
        ) if *ringing == conversation => Input::Answer { video },
        (_, input) => input,
    };
    match (slot.take(), input) {
        (
            None,
            Input::Start {
                conversation,
                video,
            },
        ) if !elsewhere => *slot = start(ctx, conversation, video).await?,
        (live, Input::Start { .. }) => {
            *slot = live;
            return Err(Error::Invalid("Leave the call you are in first."));
        }
        (
            Some(Live {
                id,
                stage: Stage::Ringing,
                ..
            }),
            Input::Answer { video },
        ) => match join(ctx, id).await {
            Ok(call) => *slot = enter(ctx, call, video).await?,
            Err(error) => {
                say(ctx, Event::Ended(id));
                return Err(error);
            }
        },
        (Some(live), Input::End) => {
            let id = live.id;
            finish(ctx, live);
            // Telling the server can take as long as being offline does; the call is over here already.
            drop(slot);
            leave(ctx, id).await?;
        }
        // A call that failed has nothing behind it but its message.
        (None, Input::End) => {
            if let Some(call) = ctx
                .state()
                .call
                .as_ref()
                .filter(|c| c.account == ctx.account)
            {
                say(ctx, Event::Ended(call.id));
            }
        }
        (Some(mut live), Input::Turn(track, on)) => {
            let result = turn(ctx, &mut live, track, on);
            *slot = Some(live);
            result?;
        }
        (Some(live), Input::React(emoji)) => {
            let result = react(ctx, &live, emoji);
            *slot = Some(live);
            result?;
        }
        (Some(live), Input::Capture { source, folder }) => {
            let result = capture(ctx, &live, source, folder);
            *slot = Some(live);
            result?;
        }
        (Some(mut live), Input::Devices) => {
            let result = use_devices(ctx, &mut live);
            *slot = Some(live);
            result?;
        }
        (live, Input::Server(call)) => {
            *slot = live;
            let conversation = follow(ctx, &mut slot, &call, elsewhere).await?;
            drop(slot);
            if !call.note_by.is_empty() && call.note_by[..] == mine(ctx)?.1[..] {
                write_note(ctx, conversation, &call).await?;
            }
        }
        (live, Input::SignedIn) => {
            say(ctx, Event::NoneActive);
            match live {
                // If it still rings, the server says so again.
                Some(live) if matches!(live.stage, Stage::Ringing) => finish(ctx, live),
                Some(live) => match join(ctx, live.id).await {
                    Ok(call) => {
                        *slot = Some(live);
                        follow(ctx, &mut slot, &call, elsewhere).await?;
                    }
                    // The next sign-in asks again.
                    Err(Error::Offline) => *slot = Some(live),
                    Err(_) => {
                        let why = "The call ended while this device had no connection.";
                        fail(ctx, live, CallEnd::ServerLost, why.into()).await?;
                    }
                },
                None => {}
            }
        }
        (Some(live), Input::Media(id, change)) if live.id == id => {
            *slot = media_changed(ctx, live, change).await?;
        }
        // Nothing to answer, to switch or to react to.
        (
            live,
            Input::Answer { .. }
            | Input::Turn(..)
            | Input::React(_)
            | Input::Capture { .. }
            | Input::Devices
            | Input::Media(..),
        ) => *slot = live,
    }
    Ok(())
}

/// How a call that is over for this device leaves it.
enum After {
    /// The call goes from the screen, perhaps with a word to the person.
    Gone(Option<&'static str>),
    /// It ended by itself: the call stays on the screen and says why.
    Shown(String),
    /// Something went wrong here: we leave, and it stays on the screen.
    Failed(String),
}

/// What is said of a call that rang here and ended by itself.
fn missed(end: CallEnd) -> Option<&'static str> {
    match end {
        CallEnd::NoAnswer => Some("Missed call: it rang until the time was up."),
        CallEnd::ServerLost => Some("Missed call: the caller lost the connection."),
        _ => None,
    }
}

/// How our call goes on now that the server describes one, ours or not. Returns the described call's conversation.
/// The call leaves its place only when it ends.
async fn follow(
    ctx: &Arc<Ctx>,
    slot: &mut Option<Live>,
    call: &protocol::Call,
    elsewhere: bool,
) -> Result<Id, Error> {
    let id = Id::from_slice(&call.call_id).ok_or(Error::Protocol)?;
    let conversation = Id::from_slice(&call.conversation_id).ok_or(Error::Protocol)?;
    let (me, device) = mine(ctx)?;
    let over = call.peers.is_empty();
    let ours = call.peers.iter().any(|p| p.user_id[..] == me.0);
    let listed = call.peers.iter().any(|p| p.device_id[..] == device[..]);
    if slot
        .as_ref()
        .is_some_and(|live| live.id == id && call.revision < live.revision)
    {
        return Ok(conversation);
    }
    say(ctx, Event::Active(conversation, (!over).then_some(id)));
    match slot {
        // This device was in it when the app ended.
        None if listed => leave(ctx, id).await?,
        // Someone blocked here doesn't ring; nothing is sent, so they can't tell it from nobody answering.
        None if call.ringing
            && !ours
            && !elsewhere
            && call.started_by[..] != me.0
            && !Id::from_slice(&call.started_by)
                .map_or(Ok(false), |by| conversations::blocked(&ctx.db, by))? =>
        {
            let live = Live {
                id,
                conversation,
                revision: call.revision,
                stage: Stage::Ringing,
            };
            let phase = CallPhase::RingingIn;
            say(ctx, shown(ctx, &live, call.video, phase, call.expires_at));
            *slot = Some(live);
        }
        Some(live) if live.id == id => {
            live.revision = call.revision;
            // What becomes of the call on this device, when it is over for it.
            let end = match &mut live.stage {
                Stage::Ringing if call.ringing && !ours => None,
                // Declined or answered on another of our devices, or cancelled: chosen. Else it is said.
                Stage::Ringing => Some(After::Gone(over.then(|| missed(call.end())).flatten())),
                Stage::Joined(_) if over => Some(match call_end_words(end_of(ctx, id, call)) {
                    Some(why) => After::Shown(why.into()),
                    None => After::Gone(None),
                }),
                Stage::Joined(_) if !listed => Some(After::Gone(Some(match ours {
                    true => "The call goes on on another of your devices.",
                    false => "You are no longer in the call.",
                }))),
                Stage::Joined(joined) => match mesh(ctx, id, joined, call) {
                    Ok(()) => {
                        if !joined.peers.is_empty() {
                            say(ctx, Event::Phase(id, CallPhase::Connecting));
                        }
                        None
                    }
                    Err(error) => Some(After::Failed(error.to_string())),
                },
            };
            if let Some(end) = end
                && let Some(live) = slot.take()
            {
                match end {
                    After::Gone(why) => {
                        finish(ctx, live);
                        if let Some(why) = why {
                            notice(ctx, why.into());
                        }
                    }
                    // The server's call is over: nothing to leave, and the window keeps saying why.
                    After::Shown(why) => {
                        if let Stage::Joined(joined) = live.stage {
                            joined.media.hang_up();
                        }
                        *ctx.call_keys() = None;
                        say(ctx, Event::Phase(id, CallPhase::Failed(why)));
                    }
                    After::Failed(why) => fail(ctx, live, CallEnd::Failed, why).await?,
                }
            }
        }
        _ => {}
    }
    Ok(conversation)
}

async fn media_changed(
    ctx: &Arc<Ctx>,
    mut live: Live,
    change: MediaChange,
) -> Result<Option<Live>, Error> {
    let id = live.id;
    let Stage::Joined(joined) = &mut live.stage else {
        return Ok(Some(live));
    };
    match change {
        MediaChange::Connected(peer) => {
            joined.link = Link::Made;
            say(ctx, Event::Phase(id, CallPhase::Active { since: now() }));
            say(
                ctx,
                Event::Peer(id, peer.clone(), PeerChange::Connected(true)),
            );
            // An error must not take the call away with it: `live` goes back to its place.
            if let Err(error) = send(ctx, &peer, Sealed::Media(joined.mine)) {
                log::warn!("call signal: {error}");
            }
        }
        MediaChange::Lost(peer) => {
            // Without the server either, it is this device that lost its network.
            if direct(ctx, live.conversation) || !ctx.conn.online() {
                let end = joined.link.given_up();
                let why = call_end_words(end).unwrap_or_default();
                return fail(ctx, live, end, why.into()).await.map(|()| None);
            }
            // In a group they may come back: the server's next word on the call connects them again.
            joined.peers.retain(|p| *p != peer);
        }
        MediaChange::Stopped(track) => switch_off(ctx, &mut live, track),
        MediaChange::Device(kind, access) => {
            say(ctx, Event::Access(id, kind, access));
            // The call goes on without it, and the others are told.
            let track = match kind {
                DeviceKind::Microphone => Some(Track::Microphone),
                DeviceKind::Camera => Some(Track::Camera),
                DeviceKind::Speaker | DeviceKind::Screen => None,
            };
            let lost = matches!(access, Access::Refused | Access::Missing);
            if let Some(track) = track.filter(|_| lost) {
                switch_off(ctx, &mut live, track);
            }
        }
    }
    Ok(Some(live))
}

/// [`turn`] off, for a device that gave up by itself.
fn switch_off(ctx: &Ctx, live: &mut Live, track: Track) {
    if let Err(error) = turn(ctx, live, track, false) {
        ctx.emit.problem(error);
    }
}

/// Switches one of our tracks and tells the others.
fn turn(ctx: &Ctx, live: &mut Live, track: Track, on: bool) -> Result<(), Error> {
    let Stage::Joined(joined) = &mut live.stage else {
        return Ok(());
    };
    type Set = fn(&dyn CallMedia, bool) -> Result<(), oniontato_media::Error>;
    let mine = &mut joined.mine;
    // What the org may forbid, how it says so, the engine's switch and ours.
    let (forbidden, set, is): (Option<(&str, &str)>, Set, &mut bool) = match track {
        Track::Microphone => (None, |m, on| m.set_microphone(on), &mut mine.microphone),
        Track::Camera => (
            Some((
                settings::CALLS_VIDEO,
                "This org does not allow video in calls.",
            )),
            |m, on| m.set_camera(on),
            &mut mine.camera,
        ),
        Track::Screen => (
            Some((
                settings::CALLS_SCREEN_SHARING,
                "This org does not allow screen sharing.",
            )),
            |m, on| m.set_screen(on),
            &mut mine.screen,
        ),
    };
    if let Some((_, why)) = forbidden.filter(|(key, _)| on && !flag(ctx, key)) {
        return Err(Error::Invalid(why));
    }
    set(&*joined.media, on)?;
    *is = on;
    say(ctx, Event::Own(live.id, joined.mine));
    for peer in &joined.peers {
        send(ctx, peer, Sealed::Media(joined.mine))?;
    }
    Ok(())
}

/// Shows an emoji for a moment.
fn show_reaction(ctx: &Arc<Ctx>, call: Id, from: Id, emoji: String) -> Result<(), Error> {
    // A keycap is the one emoji made from a digit.
    let keycap = emoji.strip_suffix('\u{20E3}').is_some_and(|base| {
        let base = base.trim_end_matches('\u{FE0F}');
        base.len() == 1 && base.starts_with(|c: char| c.is_ascii_digit() || "#*".contains(c))
    });
    if emoji.is_empty()
        || emoji.len() > REACTION_BYTES
        || !keycap && emoji.chars().any(char::is_alphanumeric)
    {
        return Err(Error::Invalid("A reaction is one emoji."));
    }
    let id = Id(random()?);
    say(ctx, Event::Reaction(call, CallReaction { id, from, emoji }));
    let ctx = ctx.clone();
    tokio::spawn(async move {
        tokio::time::sleep(REACTION_SHOWS).await;
        say(&ctx, Event::ReactionOver(call, id));
    });
    Ok(())
}

fn react(ctx: &Arc<Ctx>, live: &Live, emoji: String) -> Result<(), Error> {
    let Stage::Joined(joined) = &live.stage else {
        return Ok(());
    };
    show_reaction(ctx, live.id, mine(ctx)?.0, emoji.clone())?;
    for peer in &joined.peers {
        send(ctx, peer, Sealed::Reaction(emoji.clone()))?;
    }
    Ok(())
}

/// Takes a picture of someone in the call, telling them first if the org wants that.
fn capture(ctx: &Arc<Ctx>, live: &Live, source: Source, folder: PathBuf) -> Result<(), Error> {
    let Stage::Joined(joined) = &live.stage else {
        return Ok(());
    };
    if !flag(ctx, settings::CALLS_CAPTURE) {
        return Err(Error::Invalid(
            "This org does not allow taking pictures of calls.",
        ));
    }
    let captured = match &source {
        Source::PeerCamera(peer) => Some((peer, false)),
        Source::PeerScreen(peer) => Some((peer, true)),
        Source::OwnCamera | Source::OwnScreen => None,
    };
    if let Some((peer, screen)) = captured.filter(|_| flag(ctx, settings::CALLS_CAPTURE_NOTICE)) {
        // They could not be told.
        if !ctx.conn.online() {
            return Err(Error::Offline);
        }
        send(ctx, peer, Sealed::Captured(protocol::Captured { screen }))?;
    }
    let (ctx, media) = (ctx.clone(), joined.media.clone());
    let name = format!("call-{}", now());
    tokio::task::spawn_blocking(move || {
        match oniontato_media::save(&*media, source, CLIP, &folder, &name) {
            Ok(saved) => notice(
                &ctx,
                format!("Saved a picture and a clip: {}", saved.still.display()),
            ),
            Err(error) => ctx.emit.problem(error),
        }
    });
    Ok(())
}

/// Lists the devices there are, and switches to those now chosen.
fn use_devices(ctx: &Ctx, live: &mut Live) -> Result<(), Error> {
    let Stage::Joined(joined) = &mut live.stage else {
        return Ok(());
    };
    let mut wanted = ctx.state().settings.call_devices.clone();
    for kind in [
        DeviceKind::Camera,
        DeviceKind::Microphone,
        DeviceKind::Speaker,
        DeviceKind::Screen,
    ] {
        let name = wanted.of(kind).clone();
        if *joined.chosen.of(kind) != name {
            joined.media.choose(kind, name.clone())?;
            *joined.chosen.of(kind) = name;
        }
    }
    Ok(())
}

async fn refresh_devices(ctx: Arc<Ctx>) {
    let live = match ctx.call.lock().await.as_ref() {
        Some(Live {
            id,
            stage: Stage::Joined(joined),
            ..
        }) => (*id, joined.media.clone()),
        _ => return,
    };
    let (id, media) = live;
    // Asking the system blocks.
    tokio::task::spawn_blocking(move || say(&ctx, Event::Devices(id, media.devices())));
}

pub(super) async fn handle(ctx: Arc<Ctx>, action: OrgAction) -> Result<(), Error> {
    let input = match action {
        OrgAction::StartCall {
            conversation,
            video,
        } => Input::Start {
            conversation,
            video,
        },
        OrgAction::AnswerCall { video } => Input::Answer { video },
        OrgAction::EndCall => Input::End,
        OrgAction::SetMicrophone(on) => Input::Turn(Track::Microphone, on),
        OrgAction::SetCamera(on) => Input::Turn(Track::Camera, on),
        OrgAction::SetScreen(on) => Input::Turn(Track::Screen, on),
        OrgAction::ReactInCall(emoji) => Input::React(emoji),
        OrgAction::UseCallDevices => Input::Devices,
        OrgAction::CaptureCall { source, folder } => Input::Capture { source, folder },
        OrgAction::RefreshCallDevices => {
            refresh_devices(ctx).await;
            return Ok(());
        }
        _ => return Ok(()),
    };
    step(&ctx, input).await
}

/// The server says which of its addresses can't carry calls: is the one in use among them?
pub(crate) fn reached(ctx: &Ctx, no_call_help: &[String]) {
    let address = ctx.conn.address();
    let may = no_call_help
        .iter()
        .any(|origin| origin.eq_ignore_ascii_case(&address));
    ctx.emit.change(ctx.account, Change::CallsMayFail(may));
}

/// After every sign-in, before anything the server pushes.
pub(crate) async fn connected(ctx: &Arc<Ctx>) {
    if let Err(error) = step(ctx, Input::SignedIn).await {
        log::warn!("call: {error}");
    }
}

/// Takes the signals that waited for a key which has now come, then `new`: in the order they came, which their
/// numbers rely on.
async fn signalled(ctx: &Arc<Ctx>, new: Option<&protocol::CallSignal>) -> Result<(), Error> {
    let slot = ctx.call.lock().await;
    let Some(Live {
        id,
        conversation,
        stage: Stage::Joined(joined),
        ..
    }) = slot.as_ref()
    else {
        return Ok(());
    };
    // Without a signal: the group moved to a new epoch.
    if new.is_none() {
        arm(ctx, *conversation, *id, &*joined.media, &joined.peers)?;
    }
    let held = ctx.call_keys().as_mut().map(|keys| keys.held(now()));
    for signal in held.unwrap_or_default().iter().chain(new) {
        if let Err(error) = take(ctx, *id, joined, signal) {
            log::warn!("call signal: {error}");
        }
    }
    Ok(())
}

/// Acts on one signal, if a device of the call signed it for here and it wasn't taken before.
fn take(
    ctx: &Arc<Ctx>,
    id: Id,
    joined: &Joined,
    signal: &protocol::CallSignal,
) -> Result<(), Error> {
    let from = &signal.device_id[..];
    if signal.call_id[..] != id.0 || !joined.peers.iter().any(|peer| peer == from) {
        return Ok(());
    }
    let me = mine(ctx)?.1;
    let opened = {
        let core = ctx.core();
        match ctx.call_keys().as_mut() {
            Some(keys) => keys.open(&core, &me, signal, now())?,
            None => None,
        }
    };
    let Some(content) = opened else {
        return Ok(());
    };
    if !ctx.call_numbers().take(id, from, content.sequence) {
        return Err(Error::Invalid("a call signal came a second time"));
    }
    let signal = match content.body {
        Some(Sealed::Offer(sdp)) => Signal::Offer(sdp),
        Some(Sealed::Answer(sdp)) => Signal::Answer(sdp),
        Some(Sealed::Restart(_)) => Signal::Restart,
        Some(Sealed::Watching(w)) => Signal::Watching {
            camera: w.camera,
            screen: w.screen,
        },
        Some(Sealed::Candidate(c)) => Signal::Candidate {
            candidate: c.candidate,
            sdp_mid: c.sdp_mid,
            sdp_m_line_index: c.sdp_m_line_index,
        },
        Some(Sealed::Media(sending)) => {
            say(
                ctx,
                Event::Peer(id, from.to_vec(), PeerChange::Sending(sending)),
            );
            return Ok(());
        }
        Some(Sealed::Reaction(emoji)) => {
            return show_reaction(ctx, id, owner(ctx, from).unwrap_or_default(), emoji);
        }
        Some(Sealed::Captured(captured)) => {
            let who = ctx.me().and_then(|a| {
                let member = a.members.get(&owner(ctx, from)?)?;
                Some(member.display_name.clone())
            });
            let what = if captured.screen { "screen" } else { "camera" };
            let who = who.unwrap_or_else(|| "Someone".into());
            notice(ctx, format!("{who} took a picture of your {what}."));
            return Ok(());
        }
        Some(Sealed::GaveUp(end)) => {
            because(ctx, id, CallEnd::try_from(end).unwrap_or(CallEnd::Failed));
            return Ok(());
        }
        None => return Err(Error::Protocol),
    };
    Ok(joined.media.signal(from, signal)?)
}

/// Whose device it is, as the group's own list has it.
fn owner(ctx: &Ctx, device: &[u8]) -> Option<Id> {
    let user = ctx.db.read(crate::db::Table::Devices, device);
    user.ok().flatten().and_then(|user| Id::from_slice(&user))
}

pub(super) async fn on_push(ctx: Arc<Ctx>, body: &server_frame::Body) -> Result<bool, Error> {
    match body {
        server_frame::Body::Call(call) => step(&ctx, Input::Server(call.clone())).await?,
        server_frame::Body::CallSignal(signal) => signalled(&ctx, Some(signal)).await?,
        _ => return Ok(false),
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_without_a_host_is_where_the_server_is() {
        for (url, address, wanted) in [
            (
                "stun::3478",
                "https://chat.example.com",
                "stun:chat.example.com:3478",
            ),
            (
                "turn::3478?transport=udp",
                "http://192.168.1.5:8443",
                "turn:192.168.1.5:3478?transport=udp",
            ),
            (
                "stun::3478",
                "http://[2001:db8::5]:8443",
                "stun:[2001:db8::5]:3478",
            ),
            (
                "stun::3478",
                "https://[2001:db8::5]",
                "stun:[2001:db8::5]:3478",
            ),
            (
                "stun:other.example:3478",
                "https://chat.example.com",
                "stun:other.example:3478",
            ),
            // A tailnet carries calls; the name the server has elsewhere may not.
            (
                "turn:chat.example.com:3478?transport=udp",
                "http://100.64.0.1:8443",
                "turn:100.64.0.1:3478?transport=udp",
            ),
            (
                "stun:chat.example.com:3478",
                "http://box.tail1234.ts.net:8443",
                "stun:box.tail1234.ts.net:3478",
            ),
        ] {
            assert_eq!(with_host(url, address), wanted);
        }
    }

    #[test]
    fn the_chosen_devices_are_kept() {
        let kept = Chosen {
            camera: Some("Front".into()),
            screen: Some("Left \"wide\"".into()),
            ..Chosen::default()
        };
        assert_eq!(chosen(&chosen_bytes(&kept).unwrap()).unwrap(), kept);
    }
}
