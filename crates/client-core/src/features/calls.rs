//! Calls: a mesh of peer connections. The server says who is in; signals are sealed with a key of the MLS group.

use std::sync::{Arc, PoisonError, Weak};

use oniontato_media::{CallMedia, IceServer, MediaConfig, MediaEvent, Signal};
use oniontato_policy::keys;
use oniontato_protocol::{
    self as protocol, MediaState, call_signal_content::Body as Sealed, client_frame, content,
    server_frame,
};
use tokio::sync::mpsc;

use super::{FeatureEvent, tell};
use crate::{
    AccountId, Id,
    action::OrgAction,
    conversations::Chat,
    ctx::{Ctx, Error, now, reply},
    messages,
    state::{AppState, Call, CallPeer, CallPhase, ConversationKind, Privacy},
};

/// A level above this counts as speaking.
const SPEAKING: f32 = 0.1;

/// The call this account is ringing with or in. None: no call.
pub(crate) struct Live {
    id: Id,
    conversation: Id,
    video: bool,
    stage: Stage,
}

enum Stage {
    Ringing,
    Joined {
        media: Arc<dyn CallMedia>,
        /// Our microphone, camera and screen.
        mine: MediaState,
        /// The other devices.
        peers: Vec<Vec<u8>>,
        /// When the first of them connected.
        since: Option<i64>,
    },
}

#[derive(Clone, Copy)]
enum Track {
    Microphone,
    Camera,
    Screen,
}

enum Input {
    Start { conversation: Id, video: bool },
    Answer { video: bool },
    End,
    Turn(Track, bool),
    Server(protocol::Call),
}

pub(crate) enum PeerChange {
    Connected(bool),
    Sending(MediaState),
    Speaking(bool),
}

pub(crate) enum Event {
    Show(Box<Call>),
    Phase(Id, CallPhase),
    Peers(Id, Vec<(Id, Vec<u8>)>),
    Peer(Id, Vec<u8>, PeerChange),
    Own(Id, MediaState),
    Ended(Id),
    /// The call going on in a conversation, joined or not.
    Active(Id, Option<Id>),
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
        Event::Phase(id, _)
        | Event::Peers(id, _)
        | Event::Peer(id, ..)
        | Event::Own(id, _)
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
        Event::Peers(_, wanted) => {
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
        Event::Show(_) | Event::Active(..) => {}
    }
}

fn say(ctx: &Ctx, event: Event) {
    tell(ctx, FeatureEvent::Calls(event));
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

fn shown(ctx: &Ctx, id: Id, conversation: Id, video: bool, phase: CallPhase) -> Event {
    Event::Show(Box::new(Call {
        account: ctx.account,
        conversation,
        id,
        phase,
        video,
        microphone: true,
        camera: video,
        screen: false,
        peers: Vec::new(),
    }))
}

fn direct(ctx: &Ctx, conversation: Id) -> bool {
    ctx.me().is_some_and(|a| {
        a.conversations
            .iter()
            .any(|c| c.id == conversation && c.kind == ConversationKind::Direct)
    })
}

async fn leave(ctx: &Ctx, id: Id) -> Result<(), Error> {
    let leave = protocol::LeaveCall {
        call_id: id.0.to_vec().into(),
    };
    ctx.conn
        .request(client_frame::Body::LeaveCall(leave))
        .await?;
    Ok(())
}

/// Seals one signal to one device of the call.
async fn send(ctx: &Ctx, id: Id, conversation: Id, to: &[u8], body: Sealed) -> Result<(), Error> {
    let from = mine(ctx)?.1;
    let key = ctx.core().call_key(conversation.0, id.0)?;
    let sealed = key.seal(&from, to, &protocol::CallSignalContent { body: Some(body) })?;
    let signal = protocol::CallSignal {
        call_id: id.0.to_vec().into(),
        device_id: to.to_vec().into(),
        sealed: sealed.into(),
    };
    ctx.conn
        .request(client_frame::Body::CallSignal(signal))
        .await?;
    Ok(())
}

/// What the media engine says, until the call drops it. The context is held weakly: the call lives inside it.
async fn listen(
    ctx: Weak<Ctx>,
    id: Id,
    conversation: Id,
    mut events: mpsc::UnboundedReceiver<MediaEvent>,
) {
    while let Some(event) = events.recv().await {
        let Some(ctx) = ctx.upgrade() else { return };
        let change = |peer, change| say(&ctx, Event::Peer(id, peer, change));
        let result = match event {
            MediaEvent::Signal { peer, signal } => {
                let body = match signal {
                    Signal::Offer(sdp) => Sealed::Offer(sdp),
                    Signal::Answer(sdp) => Sealed::Answer(sdp),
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
                send(&ctx, id, conversation, &peer, body).await
            }
            MediaEvent::Connected { peer } => {
                change(peer.clone(), PeerChange::Connected(true));
                let ours = match ctx.call.lock().await.as_mut() {
                    Some(Live {
                        id: live,
                        stage: Stage::Joined { mine, since, .. },
                        ..
                    }) if *live == id => {
                        if since.is_none() {
                            *since = Some(now());
                            say(&ctx, Event::Phase(id, CallPhase::Active { since: now() }));
                        }
                        Some(*mine)
                    }
                    _ => None,
                };
                match ours {
                    Some(ours) => send(&ctx, id, conversation, &peer, Sealed::Media(ours)).await,
                    None => Ok(()),
                }
            }
            MediaEvent::Disconnected { peer } => {
                change(peer, PeerChange::Connected(false));
                Ok(())
            }
            MediaEvent::Level {
                peer: Some(peer),
                level,
            } => {
                change(peer, PeerChange::Speaking(level > SPEAKING));
                Ok(())
            }
            MediaEvent::Level { peer: None, .. } => Ok(()),
            MediaEvent::Problem { message } => {
                ctx.emit.problem(message);
                Ok(())
            }
        };
        if let Err(error) = result {
            log::warn!("call signalling: {error}");
        }
    }
}

/// Starts the media engine for a call the server has us in.
fn connect(
    ctx: &Arc<Ctx>,
    call: &protocol::Call,
    id: Id,
    conversation: Id,
    video: bool,
) -> Result<Stage, Error> {
    let factory = ctx
        .media
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let factory = factory.ok_or(oniontato_media::Error::NotAvailable("call media"))?;
    let policy = ctx.me().map(|a| a.policy.clone()).unwrap_or_default();
    let config = MediaConfig {
        ice_servers: call
            .ice_servers
            .iter()
            .map(|s| IceServer {
                urls: s.urls.clone(),
                username: s.username.clone(),
                credential: s.credential.clone(),
            })
            .collect(),
        relay_only: ctx
            .me()
            .is_some_and(|me| ctx.state().privacy(&me) == Privacy::Private)
            || policy.text(keys::CALLS_ROUTE) == "server",
        max_height: u32::try_from(policy.number(keys::CALLS_MAX_VIDEO_HEIGHT)).unwrap_or(u32::MAX),
        max_fps: u32::try_from(policy.number(keys::CALLS_MAX_VIDEO_FPS)).unwrap_or(u32::MAX),
    };
    let (sender, events) = mpsc::unbounded_channel();
    let media = factory(
        config,
        Arc::new(move |event| {
            // Nobody listens once the call is over.
            let _ = sender.send(event);
        }),
    )?;
    media.set_microphone(true)?;
    if video {
        media.set_camera(true)?;
    }
    tokio::spawn(listen(Arc::downgrade(ctx), id, conversation, events));
    let mine = MediaState {
        microphone: true,
        camera: video,
        screen: false,
    };
    Ok(Stage::Joined {
        media,
        mine,
        peers: Vec::new(),
        since: None,
    })
}

/// Makes the peer connections those the server lists. The smaller device id makes the offer.
fn mesh(ctx: &Ctx, live: &mut Live, call: &protocol::Call) -> Result<(), Error> {
    let Stage::Joined { media, peers, .. } = &mut live.stage else {
        return Ok(());
    };
    let me = mine(ctx)?.1;
    let others: Vec<_> = call
        .peers
        .iter()
        .filter(|p| p.device_id[..] != me[..])
        .filter_map(|p| Some((Id::from_slice(&p.user_id)?, p.device_id.to_vec())))
        .collect();
    let wanted: Vec<Vec<u8>> = others.iter().map(|(_, device)| device.clone()).collect();
    say(ctx, Event::Peers(live.id, others));
    peers
        .iter()
        .filter(|p| !wanted.contains(p))
        .for_each(|gone| media.remove_peer(gone));
    for new in wanted.iter().filter(|p| !peers.contains(p)) {
        media.add_peer(new, me < *new)?;
    }
    *peers = wanted;
    Ok(())
}

/// We are in the server's call: media, then the mesh. When that fails, we leave and the call shows why.
async fn enter(ctx: &Arc<Ctx>, call: protocol::Call, video: bool) -> Result<Option<Live>, Error> {
    let id = Id::from_slice(&call.call_id).ok_or(Error::Protocol)?;
    let conversation = Id::from_slice(&call.conversation_id).ok_or(Error::Protocol)?;
    let me = mine(ctx)?.1;
    let alone = call.peers.iter().all(|p| p.device_id[..] == me[..]);
    let phase = if alone && call.ringing {
        CallPhase::RingingOut
    } else {
        CallPhase::Connecting
    };
    say(ctx, shown(ctx, id, conversation, video, phase));
    let connected = connect(ctx, &call, id, conversation, video).and_then(|stage| {
        let mut live = Live {
            id,
            conversation,
            video,
            stage,
        };
        mesh(ctx, &mut live, &call)?;
        Ok(live)
    });
    match connected {
        Ok(live) => Ok(Some(live)),
        Err(error) => {
            say(ctx, Event::Phase(id, CallPhase::Failed(error.to_string())));
            leave(ctx, id).await?;
            Err(error)
        }
    }
}

async fn join(ctx: &Arc<Ctx>, id: protocol::prost::bytes::Bytes) -> Result<protocol::Call, Error> {
    let join = protocol::JoinCall { call_id: id };
    reply!(
        ctx.conn.request(client_frame::Body::JoinCall(join)).await?,
        Call
    )
}

/// Ends our part. Whoever is last to leave writes the call into the conversation.
async fn finish(ctx: &Ctx, live: Live) -> Result<(), Error> {
    say(ctx, Event::Ended(live.id));
    let Stage::Joined {
        media,
        peers,
        since,
        ..
    } = live.stage
    else {
        return Ok(());
    };
    media.hang_up();
    if !peers.is_empty() {
        return Ok(());
    }
    let note = protocol::CallNote {
        video: live.video,
        duration_ms: since.map_or(0, |since| now() - since),
        missed: since.is_none(),
    };
    let content = protocol::Content {
        body: Some(content::Body::Call(note)),
        disappear_after_ms: Chat::load(&ctx.db, live.conversation)?
            .wire()
            .disappear_after_ms,
        ..Default::default()
    };
    messages::send_content(ctx, live.conversation, content).await
}

/// The call's lifecycle: none -> Ringing -> Joined -> none, or none -> Joined (we start or join one). The lock is held
/// across requests, so pushes and signals wait for the step they follow.
async fn step(ctx: &Arc<Ctx>, input: Input) -> Result<(), Error> {
    let mut slot = ctx.call.lock().await;
    let elsewhere = ctx
        .state()
        .call
        .as_ref()
        .is_some_and(|c| !matches!(c.phase, CallPhase::Failed(_)));
    match (slot.take(), input) {
        (
            None,
            Input::Start {
                conversation,
                video,
            },
        ) if !elsewhere => {
            let start = protocol::StartCall {
                conversation_id: conversation.0.to_vec().into(),
                video,
            };
            let mut call = reply!(
                ctx.conn
                    .request(client_frame::Body::StartCall(start))
                    .await?,
                Call
            )?;
            let me = mine(ctx)?.1;
            // A call already going on is returned without us in it.
            if !call.peers.iter().any(|p| p.device_id[..] == me[..]) {
                call = join(ctx, call.call_id).await?;
            }
            *slot = enter(ctx, call, video).await?;
        }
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
        ) => match join(ctx, id.0.to_vec().into()).await {
            Ok(call) => *slot = enter(ctx, call, video).await?,
            Err(error) => {
                say(ctx, Event::Ended(id));
                return Err(error);
            }
        },
        (Some(live), Input::End) => {
            let id = live.id;
            let left = leave(ctx, id).await;
            finish(ctx, live).await?;
            left?;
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
            let result = turn(ctx, &mut live, track, on).await;
            *slot = Some(live);
            result?;
        }
        (live, Input::Server(call)) => {
            let id = Id::from_slice(&call.call_id).ok_or(Error::Protocol)?;
            let conversation = Id::from_slice(&call.conversation_id).ok_or(Error::Protocol)?;
            let over = call.peers.is_empty();
            say(ctx, Event::Active(conversation, (!over).then_some(id)));
            let me = mine(ctx)?.0;
            let ours = call.peers.iter().any(|p| p.user_id[..] == me.0);
            match live {
                None if call.ringing
                    && !ours
                    && !over
                    && !elsewhere
                    && call.started_by[..] != me.0 =>
                {
                    say(
                        ctx,
                        shown(ctx, id, conversation, call.video, CallPhase::RingingIn),
                    );
                    *slot = Some(Live {
                        id,
                        conversation,
                        video: call.video,
                        stage: Stage::Ringing,
                    });
                }
                // Over, or answered on another of our devices.
                Some(live)
                    if live.id == id && matches!(live.stage, Stage::Ringing) && (over || ours) =>
                {
                    say(ctx, Event::Ended(id));
                }
                Some(live) if live.id == id && over => finish(ctx, live).await?,
                Some(mut live) if live.id == id => {
                    let had =
                        matches!(&live.stage, Stage::Joined { peers, .. } if !peers.is_empty());
                    mesh(ctx, &mut live, &call)?;
                    match &live.stage {
                        // The other person hung up.
                        Stage::Joined { peers, .. }
                            if had && peers.is_empty() && direct(ctx, conversation) =>
                        {
                            let left = leave(ctx, id).await;
                            finish(ctx, live).await?;
                            left?;
                        }
                        Stage::Joined { peers, .. } => {
                            if !peers.is_empty() {
                                say(ctx, Event::Phase(id, CallPhase::Connecting));
                            }
                            *slot = Some(live);
                        }
                        Stage::Ringing => *slot = Some(live),
                    }
                }
                other => *slot = other,
            }
        }
        // Nothing to answer or to switch.
        (live, Input::Answer { .. } | Input::Turn(..)) => *slot = live,
    }
    Ok(())
}

/// Switches one of our tracks and tells the others.
async fn turn(ctx: &Ctx, live: &mut Live, track: Track, on: bool) -> Result<(), Error> {
    let Stage::Joined {
        media, mine, peers, ..
    } = &mut live.stage
    else {
        return Ok(());
    };
    match track {
        Track::Microphone => {
            media.set_microphone(on)?;
            mine.microphone = on;
        }
        Track::Camera => {
            media.set_camera(on)?;
            mine.camera = on;
        }
        Track::Screen => {
            if on
                && !ctx
                    .me()
                    .is_some_and(|a| a.policy.flag(keys::CALLS_SCREEN_SHARING))
            {
                return Err(Error::Invalid("This org does not allow screen sharing."));
            }
            media.set_screen(on)?;
            mine.screen = on;
        }
    }
    say(ctx, Event::Own(live.id, *mine));
    for peer in peers.iter() {
        send(ctx, live.id, live.conversation, peer, Sealed::Media(*mine)).await?;
    }
    Ok(())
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
        _ => return Ok(()),
    };
    step(&ctx, input).await
}

async fn signalled(ctx: &Ctx, signal: &protocol::CallSignal) -> Result<(), Error> {
    let slot = ctx.call.lock().await;
    let Some(Live {
        id,
        conversation,
        stage: Stage::Joined { media, .. },
        ..
    }) = slot.as_ref()
    else {
        return Ok(());
    };
    if signal.call_id[..] != id.0 {
        return Ok(());
    }
    let (from, to) = (&signal.device_id[..], mine(ctx)?.1);
    let key = ctx.core().call_key(conversation.0, id.0)?;
    let signal = match key.open(from, &to, &signal.sealed)?.body {
        Some(Sealed::Offer(sdp)) => Signal::Offer(sdp),
        Some(Sealed::Answer(sdp)) => Signal::Answer(sdp),
        Some(Sealed::Candidate(c)) => Signal::Candidate {
            candidate: c.candidate,
            sdp_mid: c.sdp_mid,
            sdp_m_line_index: c.sdp_m_line_index,
        },
        Some(Sealed::Media(sending)) => {
            say(
                ctx,
                Event::Peer(*id, from.to_vec(), PeerChange::Sending(sending)),
            );
            return Ok(());
        }
        None => return Err(Error::Protocol),
    };
    Ok(media.signal(from, signal)?)
}

pub(super) async fn on_push(ctx: Arc<Ctx>, body: &server_frame::Body) -> Result<bool, Error> {
    match body {
        server_frame::Body::Call(call) => step(&ctx, Input::Server(call.clone())).await?,
        server_frame::Body::CallSignal(signal) => signalled(&ctx, signal).await?,
        _ => return Ok(false),
    }
    Ok(true)
}
