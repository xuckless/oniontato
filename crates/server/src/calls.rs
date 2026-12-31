//! Calls: who is in which, and the signals between them. Signals are sealed by the members; the server only carries
//! them. Calls live in memory: a restart ends them.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use oniontato_policy::keys;
use oniontato_protocol::{self as protocol, CallEnd, ConversationKind, Protection, server_frame};
use rusqlite::Connection;

use crate::app::{App, Registry, hex, unhex};
use crate::conversations::{self, id16};
use crate::limits::per_minute;
use crate::session::Session;
use crate::turn::{Bucket, Pass};
use crate::{Error, Reply, policy};

/// SDP and ICE are a few KiB.
const SIGNAL_MAX: usize = 64 * 1024;
/// How long a call rings before it counts as missed.
pub const RING_MS: i64 = 45_000;
/// How long a device whose connection dropped may take to come back: a change of network must not end its call.
pub const GRACE_MS: i64 = 20_000;
/// How often the clock is applied to the calls.
const SWEEP_EVERY: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Calls {
    active: Mutex<HashMap<[u8; 16], Call>>,
    /// "host:port" of STUN and TURN, once they run.
    relay: OnceLock<String>,
    /// The relay as it is reached from outside, while the router keeps a port open for it.
    outside: Mutex<Option<String>>,
}

/// Ringing -> Talking -> Ended, or Ringing -> Ended. A channel's call starts as Talking: channels don't ring.
#[derive(Clone)]
enum Stage {
    Ringing,
    Talking {
        answered_at: Option<i64>,
        /// A group's call goes on ringing with those who neither came nor declined, as long as it would have.
        ringing: bool,
    },
    Ended {
        answered_at: Option<i64>,
        at: i64,
        note_by: Option<[u8; 32]>,
        why: CallEnd,
    },
}

#[derive(Clone)]
struct Peer {
    user: [u8; 16],
    device: [u8; 32],
    pass: Arc<Pass>,
    /// Since when it has no connection to the server.
    gone: Option<i64>,
}

/// What changes a call. Every transition is an arm of [`Call::on`].
enum Event<'a> {
    Join(Peer),
    Leave {
        user: [u8; 16],
        device: [u8; 32],
    },
    /// The clock, with the devices that are connected and those that may be here at all.
    Sweep {
        online: &'a HashSet<[u8; 32]>,
        allowed: &'a [Listener],
    },
}

/// A device of the conversation, and whose it is.
type Listener = ([u8; 32], [u8; 16]);

#[derive(Clone)]
struct Call {
    org: [u8; 16],
    conversation: [u8; 16],
    kind: ConversationKind,
    video: bool,
    started_at: i64,
    started_by: [u8; 16],
    /// The org's longest call when this one started; 0: no limit.
    longest: i64,
    revision: u64,
    stage: Stage,
    /// Users whose devices stopped ringing.
    declined: Vec<[u8; 16]>,
    peers: Vec<Peer>,
    bucket: Arc<Mutex<Bucket>>,
}

impl Call {
    fn has(&self, device: &[u8; 32]) -> bool {
        self.peers.iter().any(|peer| peer.device == *device)
    }

    /// Applies an event and says whether anything changed.
    fn on(&mut self, event: Event, now: i64) -> bool {
        let changed = match event {
            _ if matches!(self.stage, Stage::Ended { .. }) => false,
            Event::Join(peer) => {
                if peer.user != self.started_by {
                    self.stage = Stage::Talking {
                        answered_at: self.answered_at().or(Some(now)),
                        ringing: self.kind == ConversationKind::Group && self.rings(),
                    };
                }
                match self.peers.iter_mut().find(|p| p.device == peer.device) {
                    // It lost its connection for a while. Its relay credentials stay good.
                    Some(back) => back.gone = None,
                    None => {
                        // A person is in a call with one device: joining on another moves the call there.
                        self.peers.retain(|other| other.user != peer.user);
                        self.peers.push(peer);
                    }
                }
                true
            }
            Event::Leave { device, .. } if self.has(&device) => {
                let over = self.ends_with_a_peer();
                self.peers.retain(|peer| peer.device != device);
                if over || self.peers.is_empty() {
                    self.end(now, Some(device), CallEnd::HungUp);
                }
                true
            }
            // Someone who is called declines.
            Event::Leave { user, .. }
                if self.rings() && user != self.started_by && !self.declined.contains(&user) =>
            {
                self.declined.push(user);
                if self.kind == ConversationKind::Direct {
                    let caller = self.peers.first().map(|peer| peer.device);
                    self.end(now, caller, CallEnd::Declined);
                }
                true
            }
            Event::Leave { .. } => false,
            Event::Sweep { online, allowed } => {
                let before = self.peers.len();
                let mut removed = false;
                self.peers.retain_mut(|peer| {
                    peer.gone = (!online.contains(&peer.device)).then(|| peer.gone.unwrap_or(now));
                    let may = allowed.iter().any(|(device, _)| *device == peer.device);
                    removed |= !may;
                    may && peer.gone.is_none_or(|since| now - since < GRACE_MS)
                });
                let left = self.peers.len();
                let expires = self.expires_at();
                let dropped = left == 0 || (left < before && self.ends_with_a_peer());
                let over = dropped || (expires > 0 && now >= expires);
                if over {
                    let why = match (dropped, removed) {
                        (true, true) => CallEnd::Removed,
                        (true, false) => CallEnd::ServerLost,
                        (false, _) if matches!(self.stage, Stage::Ringing) => CallEnd::NoAnswer,
                        (false, _) => CallEnd::TooLong,
                    };
                    let writer = self.peers.iter().find(|peer| peer.gone.is_none());
                    let writer = writer.map(|peer| peer.device);
                    self.end(now, writer, why);
                }
                let mut rang_out = false;
                if let Stage::Talking { ringing, .. } = &mut self.stage
                    && now - self.started_at >= RING_MS
                {
                    rang_out = std::mem::take(ringing);
                }
                over || left < before || rang_out
            }
        };
        self.revision += u64::from(changed);
        changed
    }

    fn rings(&self) -> bool {
        matches!(
            self.stage,
            Stage::Ringing | Stage::Talking { ringing: true, .. }
        )
    }

    /// Only a group's or a channel's call goes on when somebody leaves, and only once it was answered.
    fn ends_with_a_peer(&self) -> bool {
        matches!(self.stage, Stage::Ringing) || self.kind == ConversationKind::Direct
    }

    fn end(&mut self, at: i64, note_by: Option<[u8; 32]>, why: CallEnd) {
        self.stage = Stage::Ended {
            answered_at: self.answered_at(),
            at,
            note_by,
            why,
        };
        // Their ways through the relay close with them.
        self.peers.clear();
    }

    fn answered_at(&self) -> Option<i64> {
        match self.stage {
            Stage::Ringing => None,
            Stage::Talking { answered_at, .. } | Stage::Ended { answered_at, .. } => answered_at,
        }
    }

    fn expires_at(&self) -> i64 {
        match self.stage {
            Stage::Ringing => self.started_at + RING_MS,
            Stage::Talking { .. } if self.longest > 0 => self.started_at + self.longest,
            Stage::Talking { .. } | Stage::Ended { .. } => 0,
        }
    }

    /// The call as one device sees it: only someone in it gets a way through the relay.
    fn wire(&self, id: [u8; 16], (device, user): Listener, relays: &[String]) -> protocol::Call {
        let ice_servers = self
            .peers
            .iter()
            .find(|peer| peer.device == device)
            .filter(|_| !relays.is_empty())
            .map(|peer| {
                let urls = |url: fn(&String) -> String| relays.iter().map(url).collect();
                vec![
                    protocol::IceServer {
                        urls: urls(|address| format!("stun:{address}")),
                        ..Default::default()
                    },
                    protocol::IceServer {
                        urls: urls(|address| format!("turn:{address}?transport=udp")),
                        username: format!("{}:{}", hex(&id), hex(&device)),
                        credential: peer.pass.password.clone(),
                    },
                ]
            })
            .unwrap_or_default();
        let (ended_at, note_by, end) = match &self.stage {
            Stage::Ended {
                at, note_by, why, ..
            } => (*at, note_by.map(|by| by.to_vec()), *why),
            _ => (0, None, CallEnd::default()),
        };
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
            ringing: self.rings() && !self.declined.contains(&user),
            answered_at: self.answered_at().unwrap_or(0),
            ended_at,
            note_by: note_by.unwrap_or_default().into(),
            expires_at: self.expires_at(),
            revision: self.revision,
            end: end.into(),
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

    /// How many people are in a call.
    pub(crate) fn people(&self) -> u32 {
        let calls = self.active_calls();
        let users: HashSet<[u8; 16]> = calls
            .values()
            .flat_map(|call| call.peers.iter().map(|peer| peer.user))
            .collect();
        users.len() as u32
    }

    /// Whether calls can be relayed here.
    pub(crate) fn relays(&self) -> bool {
        self.relay.get().is_some()
    }

    pub(crate) fn offer_relay(&self, address: String) {
        // STUN and TURN start once; a second start keeps the first address.
        let _ = self.relay.set(address);
    }

    pub(crate) fn outside_relay(&self, address: Option<String>) {
        *self.outside.lock().unwrap_or_else(PoisonError::into_inner) = address;
    }

    /// Where the relay is reached: from home, and from outside if the router lets it. None before it started.
    pub fn relay_addresses(&self) -> Vec<String> {
        let Some(relay) = self.relay.get() else {
            return Vec::new();
        };
        let outside = self.outside.lock().unwrap_or_else(PoisonError::into_inner);
        std::iter::once(relay)
            .chain(outside.as_ref())
            .cloned()
            .collect()
    }

    /// What the TURN user "call:device" may use, while it is in the call.
    pub(crate) fn pass(&self, username: &str) -> Option<Arc<Pass>> {
        let (call, device) = username.split_once(':')?;
        let device = unhex::<32>(device)?;
        let active = self.active_calls();
        let call = active.get(&unhex::<16>(call)?)?;
        let peer = call.peers.iter().find(|peer| peer.device == device)?;
        Some(Arc::clone(&peer.pass))
    }

    /// The call, if it is one of this org.
    fn find(&self, org: [u8; 16], id: [u8; 16]) -> Option<Call> {
        self.active_calls()
            .get(&id)
            .filter(|call| call.org == org)
            .cloned()
    }

    /// Sends `devices` the call as it stands now; `last` is how it stood when there was cause to tell.
    fn tell(
        &self,
        registry: &Registry,
        id: [u8; 16],
        last: &Call,
        mut devices: Vec<Listener>,
        out: &[Listener],
    ) {
        // Read again under the lock, so that a later change is never overtaken by this one.
        let active = self.active_calls();
        let call = active.get(&id).unwrap_or_else(|| {
            // It ended meanwhile, and its end is told to every device of the conversation: `last` would undo that
            // there. Only those put out of the call are not reached by it.
            if !matches!(last.stage, Stage::Ended { .. }) {
                devices.retain(|device| out.contains(device));
            }
            last
        });
        for device in devices {
            registry.push_device(
                &device.0,
                server_frame::Body::Call(call.wire(id, device, &self.relay_addresses())),
            );
        }
    }

    /// Applies an event, and forgets the call if that ended it. The call as it now is, if it changed.
    fn apply(&self, id: [u8; 16], event: Event, now: i64) -> Option<Call> {
        let mut active = self.active_calls();
        let call = active.get_mut(&id)?;
        let changed = call.on(event, now);
        let is = call.clone();
        if matches!(is.stage, Stage::Ended { .. }) {
            active.remove(&id);
        }
        changed.then_some(is)
    }
}

fn no_call() -> Error {
    Error::not_found("There is no such call.")
}

/// Every device that may be in the conversation's calls: of members in good standing.
fn listeners(c: &Connection, conversation: [u8; 16]) -> Result<Vec<Listener>, Error> {
    let mut statement = c.prepare_cached(
        "SELECT d.id, u.id FROM conversation_members m
         JOIN users u ON u.id = m.user_id JOIN devices d ON d.user_id = u.id
         WHERE m.conversation_id = ?1 AND d.revoked_at IS NULL AND u.suspended = 0 AND u.removed_at IS NULL",
    )?;
    let rows = statement.query_map([conversation], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Tells every device of the conversation, and those that were just put out of the call, how it now stands; `last` is
/// what an ended call was.
async fn announce(app: &App, id: [u8; 16], last: Call, out: Vec<Listener>) -> Result<(), Error> {
    let conversation = last.conversation;
    let mut devices = app.db.read(move |c| listeners(c, conversation)).await?;
    devices.extend(out.iter().copied());
    devices.sort_unstable();
    devices.dedup();
    app.calls.tell(&app.registry, id, &last, devices, &out);
    Ok(())
}

/// A device signed in: the calls going on in its conversations.
pub(crate) async fn greet(app: &App, s: &Session) -> Result<(), Error> {
    let calls: Vec<([u8; 16], Call)> = app
        .calls
        .active_calls()
        .iter()
        .filter(|(_, call)| call.org == s.org)
        .map(|(id, call)| (*id, call.clone()))
        .collect();
    let me = (s.device, s.user);
    for (id, call) in calls {
        let conversation = call.conversation;
        if app
            .db
            .read(move |c| listeners(c, conversation))
            .await?
            .contains(&me)
        {
            app.calls.tell(&app.registry, id, &call, vec![me], &[]);
        }
    }
    Ok(())
}

/// Applies the clock, lost connections and lost memberships to every call.
pub async fn sweep(app: &App) -> Result<(), Error> {
    let running: Vec<([u8; 16], Call)> = app
        .calls
        .active_calls()
        .iter()
        .map(|(id, call)| (*id, call.clone()))
        .collect();
    for (id, before) in running {
        let conversation = before.conversation;
        let allowed = app.db.read(move |c| listeners(c, conversation)).await?;
        let online = before
            .peers
            .iter()
            .map(|peer| peer.device)
            .filter(|device| app.registry.device_online(device))
            .collect();
        let event = Event::Sweep {
            online: &online,
            allowed: &allowed,
        };
        if let Some(call) = app.calls.apply(id, event, app.now()) {
            let out = before
                .peers
                .iter()
                .filter(|peer| !call.has(&peer.device))
                .map(|peer| (peer.device, peer.user))
                .collect();
            announce(app, id, call, out).await?;
        }
    }
    Ok(())
}

/// Runs [`sweep`] for as long as the server runs.
pub async fn run(app: Arc<App>) {
    let mut tick = tokio::time::interval(SWEEP_EVERY);
    loop {
        tick.tick().await;
        if let Err(error) = sweep(&app).await {
            log::error!("{error}");
        }
    }
}

pub async fn start_call(app: &Arc<App>, s: &Session, req: protocol::StartCall) -> Reply {
    app.rate("call", &s.user, per_minute(30))?;
    let conversation = id16(&req.conversation_id)?;
    let user = s.user;
    let (kind, protection) = app
        .db
        .read(move |c| {
            let room = conversations::joined(c, conversation, user)?;
            Ok((room.kind, room.protection))
        })
        .await?;
    if protection == Protection::ServerReadable {
        return Err(Error::bad_request(
            "Calls are always end-to-end encrypted, so a channel the server can read has none.",
        ));
    }
    let (switch, off) = if req.video {
        (keys::CALLS_VIDEO, "Video calls are turned off in this org.")
    } else {
        (keys::CALLS_VOICE, "Voice calls are turned off in this org.")
    };
    let policy = policy::of(app, s.org).await?;
    if !policy.flag(switch) {
        return Err(Error::policy(switch, off));
    }
    let may_start = kind == ConversationKind::Direct
        || policy
            .who(keys::CALLS_WHO_MAY_START_GROUP_CALLS)
            .allows(s.role);
    let me = (s.device, s.user);
    let (id, started) = {
        let mut active = app.calls.active_calls();
        if let Some((id, call)) = active
            .iter()
            .find(|(_, call)| call.conversation == conversation)
        {
            return Ok(server_frame::Body::Call(call.wire(
                *id,
                me,
                &app.calls.relay_addresses(),
            )));
        }
        if !may_start {
            return Err(Error::policy(
                keys::CALLS_WHO_MAY_START_GROUP_CALLS,
                "Your role may not start group calls in this org.",
            ));
        }
        let running = active.values().filter(|call| call.org == s.org).count();
        if running as i64 >= policy.number(keys::CALLS_MAX_CONCURRENT) {
            return Err(Error::policy(
                keys::CALLS_MAX_CONCURRENT,
                "As many calls are running as this org allows.",
            ));
        }
        let id = crate::app::random()?;
        let bucket = Bucket::new(policy.number(keys::CALLS_RELAY_BANDWIDTH_BPS));
        let call = Call {
            org: s.org,
            conversation,
            kind,
            video: req.video,
            started_at: app.now(),
            started_by: s.user,
            longest: policy.number(keys::CALLS_MAX_DURATION_MS),
            revision: 1,
            stage: if kind == ConversationKind::Channel {
                Stage::Talking {
                    answered_at: None,
                    ringing: false,
                }
            } else {
                Stage::Ringing
            },
            declined: Vec::new(),
            peers: vec![Peer {
                user: s.user,
                device: s.device,
                pass: Pass::new(id, &bucket)?,
                gone: None,
            }],
            bucket,
        };
        active.insert(id, call.clone());
        (id, call)
    };
    let reply = started.wire(id, me, &app.calls.relay_addresses());
    announce(app, id, started, Vec::new()).await?;
    Ok(server_frame::Body::Call(reply))
}

pub async fn join_call(app: &Arc<App>, s: &Session, req: protocol::JoinCall) -> Reply {
    app.rate("call", &s.user, per_minute(30))?;
    let id = id16(&req.call_id)?;
    let call = app.calls.find(s.org, id).ok_or_else(no_call)?;
    let (user, me) = (s.user, (s.device, s.user));
    app.db
        .read(move |c| conversations::joined(c, call.conversation, user).map(drop))
        .await?;
    let most = policy::of(app, s.org)
        .await?
        .number(keys::CALLS_MAX_PARTICIPANTS);
    let (joined, reply) = {
        let mut active = app.calls.active_calls();
        let call = active.get_mut(&id).ok_or_else(no_call)?;
        let others = call.peers.iter().filter(|peer| peer.user != s.user).count();
        if others as i64 >= most {
            return Err(Error::policy(
                keys::CALLS_MAX_PARTICIPANTS,
                "This call is full.",
            ));
        }
        let peer = Peer {
            user: s.user,
            device: s.device,
            pass: Pass::new(id, &call.bucket)?,
            gone: None,
        };
        call.on(Event::Join(peer), app.now());
        (
            call.clone(),
            call.wire(id, me, &app.calls.relay_addresses()),
        )
    };
    announce(app, id, joined, Vec::new()).await?;
    Ok(server_frame::Body::Call(reply))
}

pub async fn leave_call(app: &Arc<App>, s: &Session, req: protocol::LeaveCall) -> Reply {
    let id = id16(&req.call_id)?;
    // Leaving a call that has ended is already done.
    if let Some(call) = app.calls.find(s.org, id) {
        let user = s.user;
        app.db
            .read(move |c| conversations::joined(c, call.conversation, user).map(drop))
            .await?;
        let event = Event::Leave {
            user,
            device: s.device,
        };
        if let Some(call) = app.calls.apply(id, event, app.now()) {
            announce(app, id, call, Vec::new()).await?;
        }
    }
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

pub async fn call_signal(app: &Arc<App>, s: &Session, req: protocol::CallSignal) -> Reply {
    app.rate("signal", &s.user, per_minute(1200))?;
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
    let user = s.user;
    app.db
        .read(move |c| conversations::joined(c, call.conversation, user).map(drop))
        .await?;
    let signal = protocol::CallSignal {
        call_id: req.call_id,
        device_id: s.device.to_vec().into(),
        sealed: req.sealed,
        epoch: req.epoch,
    };
    app.registry
        .push_device(&to, server_frame::Body::CallSignal(signal));
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

#[cfg(test)]
impl Calls {
    /// A call that `devices` are in, each of a user of its own, for tests of the relay. Returns their credentials.
    pub(crate) fn with(
        &self,
        id: [u8; 16],
        bits_per_second: i64,
        devices: &[[u8; 32]],
    ) -> Vec<(String, String)> {
        let bucket = Bucket::new(bits_per_second);
        let mut call = tests::call(ConversationKind::Channel, &bucket);
        call.peers = devices
            .iter()
            .map(|device| tests::peer(id, device[0], device[0], &bucket))
            .collect();
        let credentials = call.peers.iter().map(|peer| {
            (
                format!("{}:{}", hex(&id), hex(&peer.device)),
                peer.pass.password.clone(),
            )
        });
        let credentials = credentials.collect();
        self.active_calls().insert(id, call);
        credentials
    }

    pub(crate) fn drop_out(&self, id: [u8; 16], device: [u8; 32]) {
        let user = [device[0]; 16];
        self.apply(id, Event::Leave { user, device }, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ConversationKind::{Channel, Direct, Group};
    use tokio::sync::mpsc;

    const LONGEST: i64 = 600_000;

    pub(super) fn peer(call: [u8; 16], user: u8, device: u8, bucket: &Arc<Mutex<Bucket>>) -> Peer {
        Peer {
            user: [user; 16],
            device: [device; 32],
            pass: Pass::new(call, bucket).unwrap(),
            gone: None,
        }
    }

    /// Started by user 1 on device 1.
    pub(super) fn call(kind: ConversationKind, bucket: &Arc<Mutex<Bucket>>) -> Call {
        Call {
            org: [0; 16],
            conversation: [0; 16],
            kind,
            video: false,
            started_at: 0,
            started_by: [1; 16],
            longest: LONGEST,
            revision: 1,
            stage: if kind == Channel {
                Stage::Talking {
                    answered_at: None,
                    ringing: false,
                }
            } else {
                Stage::Ringing
            },
            declined: Vec::new(),
            peers: vec![peer([0; 16], 1, 1, bucket)],
            bucket: Arc::clone(bucket),
        }
    }

    /// A user on a device, or the clock with the devices online and those still in the conversation.
    enum Do {
        Join(u8, u8),
        Leave(u8, u8),
        Clock(i64, &'static [u8], &'static [u8]),
    }

    /// The call in one line: its stage, then who is in it, or who writes the note.
    fn line(call: &Call) -> String {
        let devices: Vec<u8> = call.peers.iter().map(|peer| peer.device[0]).collect();
        match &call.stage {
            Stage::Ringing if call.declined.is_empty() => format!("ringing {devices:?}"),
            Stage::Ringing => format!("ringing {devices:?} -{}", call.declined.len()),
            Stage::Talking {
                answered_at: None, ..
            } => format!("open {devices:?}"),
            Stage::Talking { ringing: true, .. } => format!("talking {devices:?}, ringing"),
            Stage::Talking { .. } => format!("talking {devices:?}"),
            Stage::Ended {
                answered_at,
                note_by,
                why,
                ..
            } => format!(
                "{} by {}, {why:?}",
                answered_at.map_or("missed", |_| "ended"),
                note_by.map_or(0, |device| device[0])
            ),
        }
    }

    /// What is told of a call is read from the database first: the call may have ended meanwhile, and every
    /// device has been told so. A device must not then hear that it still goes on.
    #[test]
    fn a_call_that_has_ended_is_never_told_of_as_running() {
        let (calls, registry) = (Calls::default(), Registry::default());
        let (id, device) = ([1; 16], [2; 32]);
        calls.with(id, 1_000_000, &[device]);
        let running = calls.active_calls()[&id].clone();
        // A device of the conversation, and one that was put out of the call.
        let (member, put_out) = (([3; 32], [3; 16]), ([4; 32], [4; 16]));
        let mut queues = [member, put_out].map(|(device, user)| {
            let (tx, queue) = mpsc::channel(8);
            registry.add([0; 16], user, device, tx);
            queue
        });
        for (ended, heard) in [(false, [true, true]), (true, [false, true])] {
            if ended {
                calls.drop_out(id, device);
            }
            calls.tell(&registry, id, &running, vec![member, put_out], &[put_out]);
            let got = queues.each_mut().map(|queue| queue.try_recv().is_ok());
            assert_eq!(got, heard, "ended: {ended}");
        }
    }

    #[test]
    fn the_relay_is_named_from_home_and_from_outside() {
        let calls = Calls::default();
        calls.outside_relay(Some("203.0.113.5:3478".into()));
        assert!(
            calls.relay_addresses().is_empty(),
            "none before the relay started"
        );
        calls.offer_relay(":3478".into());
        assert_eq!(calls.relay_addresses(), [":3478", "203.0.113.5:3478"]);
        calls.outside_relay(None);
        assert_eq!(calls.relay_addresses(), [":3478"]);
    }

    #[test]
    fn every_way_a_call_goes() {
        use Do::{Clock, Join, Leave};
        const ALL: &[u8] = &[1, 2, 3, 4];
        let rows: &[(&str, ConversationKind, &[Do], &str)] = &[
            ("rings", Direct, &[], "ringing [1]"),
            ("a channel does not ring", Channel, &[], "open [1]"),
            ("answered", Direct, &[Join(2, 2)], "talking [1, 2]"),
            (
                "the caller's other device joins: still ringing",
                Direct,
                &[Join(1, 4)],
                "ringing [4]",
            ),
            (
                "answered on two devices: the last one has it",
                Direct,
                &[Join(2, 2), Join(2, 3)],
                "talking [1, 3]",
            ),
            (
                "the device that lost it leaves: nothing",
                Direct,
                &[Join(2, 2), Join(2, 3), Leave(2, 2)],
                "talking [1, 3]",
            ),
            (
                "joining twice is once",
                Direct,
                &[Join(2, 2), Join(2, 2)],
                "talking [1, 2]",
            ),
            ("declined", Direct, &[Leave(2, 2)], "missed by 1, Declined"),
            ("cancelled", Direct, &[Leave(1, 1)], "missed by 1, HungUp"),
            (
                "cancelled in a group",
                Group,
                &[Leave(1, 1)],
                "missed by 1, HungUp",
            ),
            (
                "one of a group declines",
                Group,
                &[Leave(2, 2)],
                "ringing [1] -1",
            ),
            (
                "twice is once",
                Group,
                &[Leave(2, 2), Leave(2, 3)],
                "ringing [1] -1",
            ),
            (
                "the caller's other device can't decline",
                Direct,
                &[Leave(1, 4)],
                "ringing [1]",
            ),
            (
                "hung up",
                Direct,
                &[Join(2, 2), Leave(1, 1)],
                "ended by 1, HungUp",
            ),
            (
                "a group goes on",
                Group,
                &[Join(2, 2), Leave(1, 1)],
                "talking [2], ringing",
            ),
            (
                "a group stops ringing when its time is up",
                Group,
                &[Join(2, 2), Clock(RING_MS, ALL, ALL)],
                "talking [1, 2]",
            ),
            (
                "late decliners of a group are heard",
                Group,
                &[Join(2, 2), Leave(3, 3), Leave(3, 3)],
                "talking [1, 2], ringing",
            ),
            (
                "until the last leaves",
                Group,
                &[Join(2, 2), Leave(1, 1), Leave(2, 2)],
                "ended by 2, HungUp",
            ),
            (
                "a channel with nobody else",
                Channel,
                &[Leave(1, 1)],
                "missed by 1, HungUp",
            ),
            (
                "just before it rang out",
                Direct,
                &[Clock(RING_MS - 1, ALL, ALL)],
                "ringing [1]",
            ),
            (
                "rang out",
                Direct,
                &[Clock(RING_MS, ALL, ALL)],
                "missed by 1, NoAnswer",
            ),
            (
                "rang out in a group",
                Group,
                &[Clock(RING_MS, ALL, ALL)],
                "missed by 1, NoAnswer",
            ),
            (
                "answered calls don't ring out",
                Direct,
                &[Join(2, 2), Clock(RING_MS, ALL, ALL)],
                "talking [1, 2]",
            ),
            (
                "the longest call",
                Group,
                &[Join(2, 2), Clock(LONGEST, ALL, ALL)],
                "ended by 1, TooLong",
            ),
            (
                "the longest call, in an empty channel",
                Channel,
                &[Clock(LONGEST, ALL, ALL)],
                "missed by 1, TooLong",
            ),
            (
                "a lost connection may come back",
                Direct,
                &[
                    Join(2, 2),
                    Clock(0, &[1], ALL),
                    Clock(GRACE_MS - 1, &[1], ALL),
                ],
                "talking [1, 2]",
            ),
            (
                "and does",
                Direct,
                &[
                    Join(2, 2),
                    Clock(0, &[1], ALL),
                    Clock(9, ALL, ALL),
                    Clock(GRACE_MS, &[1], ALL),
                ],
                "talking [1, 2]",
            ),
            (
                "or not",
                Direct,
                &[Join(2, 2), Clock(0, &[1], ALL), Clock(GRACE_MS, &[1], ALL)],
                "ended by 1, ServerLost",
            ),
            (
                "or not, in a group",
                Group,
                &[
                    Join(2, 2),
                    Join(3, 3),
                    Clock(0, &[1, 3], ALL),
                    Clock(GRACE_MS, &[1, 3], ALL),
                ],
                "talking [1, 3], ringing",
            ),
            (
                "the caller is lost while it rings",
                Direct,
                &[Clock(0, &[], ALL), Clock(GRACE_MS, &[], ALL)],
                "missed by 0, ServerLost",
            ),
            (
                "everyone is lost",
                Group,
                &[Join(2, 2), Clock(0, &[], ALL), Clock(GRACE_MS, &[], ALL)],
                "ended by 0, ServerLost",
            ),
            (
                "removed from the conversation",
                Group,
                &[Join(2, 2), Join(3, 3), Clock(0, ALL, &[1, 3])],
                "talking [1, 3], ringing",
            ),
            (
                "removed from the org, one to one",
                Direct,
                &[Join(2, 2), Clock(0, ALL, &[1])],
                "ended by 1, Removed",
            ),
            (
                "what has ended stays so",
                Direct,
                &[Leave(1, 1), Join(2, 2), Clock(1, ALL, ALL)],
                "missed by 1, HungUp",
            ),
        ];
        let bucket = Bucket::new(1);
        for (name, kind, steps, expected) in rows {
            let mut call = call(*kind, &bucket);
            for step in *steps {
                let (before, was) = (line(&call), call.revision);
                let changed = match *step {
                    Join(user, device) => {
                        call.on(Event::Join(peer([0; 16], user, device, &bucket)), 5)
                    }
                    Leave(user, device) => call.on(
                        Event::Leave {
                            user: [user; 16],
                            device: [device; 32],
                        },
                        5,
                    ),
                    Clock(now, online, allowed) => call.on(
                        Event::Sweep {
                            online: &online.iter().map(|d| [*d; 32]).collect(),
                            allowed: &allowed
                                .iter()
                                .map(|d| ([*d; 32], [0; 16]))
                                .collect::<Vec<_>>(),
                        },
                        now,
                    ),
                };
                assert!(changed || line(&call) == before, "{name}: a silent change");
                assert_eq!(call.revision, was + u64::from(changed), "{name}");
            }
            assert_eq!(line(&call), *expected, "{name}");
        }
    }

    #[test]
    fn a_connection_that_comes_back_keeps_its_way_through_the_relay() {
        let bucket = Bucket::new(1);
        let mut call = call(Direct, &bucket);
        let first = call.peers[0].pass.password.clone();
        call.on(Event::Join(peer([0; 16], 1, 1, &bucket)), 5);
        assert_eq!(call.peers[0].pass.password, first);
    }
}
