//! Calls: who is in which, and the signals between them. Signals are sealed by the members; the server only carries
//! them. Calls live in memory: a restart ends them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use oniontato_policy::keys;
use oniontato_protocol::{self as protocol, ConversationKind, server_frame};

use crate::app::{App, hex, random, unhex};
use crate::conversations::{self, id16};
use crate::limits::per_minute;
use crate::session::Session;
use crate::turn::Bucket;
use crate::{Error, Reply, policy};

/// SDP and ICE are a few KiB.
const SIGNAL_MAX: usize = 64 * 1024;

#[derive(Default)]
pub struct Calls {
    active: Mutex<HashMap<[u8; 16], Call>>,
    /// "host:port" of STUN and TURN, once they run.
    relay: OnceLock<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Ringing,
    Talking,
}

#[derive(Clone)]
struct Peer {
    user: [u8; 16],
    device: [u8; 32],
    /// The TURN password, good while the peer is here.
    password: String,
}

enum Event {
    Join(Peer),
    Leave { user: [u8; 16], device: [u8; 32] },
}

#[derive(PartialEq, Eq)]
enum Outcome {
    Nothing,
    Changed,
    Ended,
}

#[derive(Clone)]
struct Call {
    org: [u8; 16],
    conversation: [u8; 16],
    kind: ConversationKind,
    video: bool,
    started_at: i64,
    started_by: [u8; 16],
    stage: Stage,
    peers: Vec<Peer>,
    bucket: Arc<Mutex<Bucket>>,
}

impl Call {
    fn has(&self, device: &[u8; 32]) -> bool {
        self.peers.iter().any(|peer| peer.device == *device)
    }

    /// Every transition of a call. An ended one is forgotten.
    fn on(&mut self, event: Event) -> Outcome {
        match (self.stage, event) {
            (_, Event::Join(peer)) => {
                if peer.user != self.started_by {
                    self.stage = Stage::Talking;
                }
                self.peers.retain(|other| other.device != peer.device);
                self.peers.push(peer);
                Outcome::Changed
            }
            (_, Event::Leave { device, .. }) if self.has(&device) => {
                self.peers.retain(|peer| peer.device != device);
                if self.peers.is_empty() {
                    Outcome::Ended
                } else {
                    Outcome::Changed
                }
            }
            // The person called declines.
            (Stage::Ringing, Event::Leave { user, .. })
                if self.kind == ConversationKind::Direct && user != self.started_by =>
            {
                self.peers.clear();
                Outcome::Ended
            }
            (_, Event::Leave { .. }) => Outcome::Nothing,
        }
    }

    /// The call as `device` sees it: only someone in it gets a way through the relay.
    fn wire(&self, id: [u8; 16], device: &[u8; 32], relay: Option<&String>) -> protocol::Call {
        let ice_servers = relay
            .zip(self.peers.iter().find(|peer| peer.device == *device))
            .map(|(address, peer)| {
                vec![
                    protocol::IceServer {
                        urls: vec![format!("stun:{address}")],
                        ..Default::default()
                    },
                    protocol::IceServer {
                        urls: vec![format!("turn:{address}?transport=udp")],
                        username: format!("{}:{}", hex(&id), hex(device)),
                        credential: peer.password.clone(),
                    },
                ]
            })
            .unwrap_or_default();
        protocol::Call {
            call_id: id.to_vec().into(),
            conversation_id: self.conversation.to_vec().into(),
            video: self.video,
            started_at: self.started_at,
            started_by: self.started_by.to_vec().into(),
            peers: self
                .peers
                .iter()
                .map(|peer| protocol::CallPeer {
                    user_id: peer.user.to_vec().into(),
                    device_id: peer.device.to_vec().into(),
                })
                .collect(),
            ice_servers,
            ringing: self.stage == Stage::Ringing && self.kind != ConversationKind::Channel,
        }
    }
}

impl Calls {
    fn active_calls(&self) -> MutexGuard<'_, HashMap<[u8; 16], Call>> {
        self.active.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn active(&self) -> u32 {
        u32::try_from(self.active_calls().len()).unwrap_or(u32::MAX)
    }

    pub(crate) fn offer_relay(&self, address: String) {
        // STUN and TURN start once; a second start keeps the first address.
        let _ = self.relay.set(address);
    }

    /// The password and bandwidth of the TURN user "call:device".
    pub(crate) fn credential(&self, username: &str) -> Option<(String, Arc<Mutex<Bucket>>)> {
        let (call, device) = username.split_once(':')?;
        let device = unhex::<32>(device)?;
        let active = self.active_calls();
        let call = active.get(&unhex::<16>(call)?)?;
        let peer = call.peers.iter().find(|peer| peer.device == device)?;
        Some((peer.password.clone(), Arc::clone(&call.bucket)))
    }

    /// The call, if it is one of this org.
    fn find(&self, org: [u8; 16], id: [u8; 16]) -> Option<Call> {
        self.active_calls()
            .get(&id)
            .filter(|call| call.org == org)
            .cloned()
    }

    /// Applies an event and forgets the call if that ended it.
    fn apply(&self, id: [u8; 16], event: Event) -> Option<(Outcome, Call)> {
        let mut active = self.active_calls();
        let call = active.get_mut(&id)?;
        let outcome = call.on(event);
        let now = call.clone();
        if outcome == Outcome::Ended {
            active.remove(&id);
        }
        Some((outcome, now))
    }
}

fn no_call() -> Error {
    Error::not_found("There is no such call.")
}

/// The conversation's kind, for someone in it.
async fn member(
    app: &App,
    user: [u8; 16],
    conversation: [u8; 16],
) -> Result<ConversationKind, Error> {
    app.db
        .read(move |c| Ok(conversations::joined(c, conversation, user)?.kind))
        .await
}

/// Tells every device of the conversation how the call now stands; `last` is what an ended call was.
async fn announce(app: &App, id: [u8; 16], last: Call) -> Result<(), Error> {
    let conversation = last.conversation;
    let devices = app
        .db
        .read(move |c| conversations::audience(c, conversation))
        .await?;
    // Read again under the lock, so that a later change is never overtaken by this one.
    let active = app.calls.active_calls();
    let call = active.get(&id).unwrap_or(&last);
    for device in devices {
        app.registry.push_device(
            &device,
            server_frame::Body::Call(call.wire(id, &device, app.calls.relay.get())),
        );
    }
    Ok(())
}

fn peer(s: &Session) -> Result<Peer, Error> {
    Ok(Peer {
        user: s.user,
        device: s.device,
        password: hex(&random::<16>()?),
    })
}

pub async fn start_call(app: &Arc<App>, s: &Session, req: protocol::StartCall) -> Reply {
    app.rate("call", &s.user, per_minute(30))?;
    let conversation = id16(&req.conversation_id)?;
    let kind = member(app, s.user, conversation).await?;
    policy::require_on(
        app,
        s.org,
        if req.video {
            keys::CALLS_VIDEO
        } else {
            keys::CALLS_VOICE
        },
    )
    .await?;
    if kind != ConversationKind::Direct {
        policy::require_who(app, s, keys::CALLS_WHO_MAY_START_GROUP_CALLS).await?;
    }
    let policy = policy::of(app, s.org).await?;
    let (id, started) = {
        let mut active = app.calls.active_calls();
        if let Some((id, call)) = active
            .iter()
            .find(|(_, call)| call.conversation == conversation)
        {
            return Ok(server_frame::Body::Call(call.wire(
                *id,
                &s.device,
                app.calls.relay.get(),
            )));
        }
        let running = active.values().filter(|call| call.org == s.org).count();
        if running as i64 >= policy.number(keys::CALLS_MAX_CONCURRENT) {
            return Err(Error::policy(
                keys::CALLS_MAX_CONCURRENT,
                "As many calls are running as this org allows.",
            ));
        }
        let call = Call {
            org: s.org,
            conversation,
            kind,
            video: req.video,
            started_at: app.now(),
            started_by: s.user,
            // Channels don't ring.
            stage: if kind == ConversationKind::Channel {
                Stage::Talking
            } else {
                Stage::Ringing
            },
            peers: vec![peer(s)?],
            bucket: Bucket::new(policy.number(keys::CALLS_RELAY_BANDWIDTH_BPS)),
        };
        let id = random()?;
        active.insert(id, call.clone());
        (id, call)
    };
    let reply = started.wire(id, &s.device, app.calls.relay.get());
    announce(app, id, started).await?;
    Ok(server_frame::Body::Call(reply))
}

pub async fn join_call(app: &Arc<App>, s: &Session, req: protocol::JoinCall) -> Reply {
    app.rate("call", &s.user, per_minute(30))?;
    let id = id16(&req.call_id)?;
    let call = app.calls.find(s.org, id).ok_or_else(no_call)?;
    member(app, s.user, call.conversation).await?;
    let most = policy::of(app, s.org)
        .await?
        .number(keys::CALLS_MAX_PARTICIPANTS);
    let joined = {
        let mut active = app.calls.active_calls();
        let call = active.get_mut(&id).ok_or_else(no_call)?;
        if !call.has(&s.device) && call.peers.len() as i64 >= most {
            return Err(Error::policy(
                keys::CALLS_MAX_PARTICIPANTS,
                "This call is full.",
            ));
        }
        call.on(Event::Join(peer(s)?));
        call.clone()
    };
    let reply = joined.wire(id, &s.device, app.calls.relay.get());
    announce(app, id, joined).await?;
    Ok(server_frame::Body::Call(reply))
}

pub async fn leave_call(app: &Arc<App>, s: &Session, req: protocol::LeaveCall) -> Reply {
    let id = id16(&req.call_id)?;
    // Leaving a call that has ended is already done.
    if let Some(call) = app.calls.find(s.org, id) {
        member(app, s.user, call.conversation).await?;
        if let Some((outcome, call)) = app.calls.apply(
            id,
            Event::Leave {
                user: s.user,
                device: s.device,
            },
        ) && outcome != Outcome::Nothing
        {
            announce(app, id, call).await?;
        }
    }
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

pub async fn call_signal(app: &Arc<App>, s: &Session, req: protocol::CallSignal) -> Reply {
    app.rate("signal", &s.user, per_minute(600))?;
    if req.sealed.len() > SIGNAL_MAX {
        return Err(Error::too_large("A call signal may be at most 64 KiB."));
    }
    let id = id16(&req.call_id)?;
    let to: [u8; 32] = req
        .device_id
        .as_ref()
        .try_into()
        .map_err(|_| Error::bad_request("The device id must be 32 bytes."))?;
    let call = app
        .calls
        .find(s.org, id)
        .filter(|call| call.has(&s.device) && call.has(&to))
        .ok_or_else(no_call)?;
    member(app, s.user, call.conversation).await?;
    let signal = protocol::CallSignal {
        call_id: req.call_id,
        device_id: s.device.to_vec().into(),
        sealed: req.sealed,
    };
    app.registry
        .push_device(&to, server_frame::Body::CallSignal(signal));
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

/// The device's last socket closed: it is out of every call it was in.
pub(crate) async fn device_left(app: &App, device: &[u8; 32]) {
    let held: Vec<([u8; 16], [u8; 16])> = app
        .calls
        .active_calls()
        .iter()
        .filter_map(|(id, call)| {
            Some((
                *id,
                call.peers.iter().find(|peer| peer.device == *device)?.user,
            ))
        })
        .collect();
    for (id, user) in held {
        if let Some((_, call)) = app.calls.apply(
            id,
            Event::Leave {
                user,
                device: *device,
            },
        ) && let Err(error) = announce(app, id, call).await
        {
            log::error!("{error}");
        }
    }
}
