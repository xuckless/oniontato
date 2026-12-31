//! How people get to this server: the listener, the tunnel to a relay, and the addresses that lead here.

use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

use axum::Router;
use axum::extract::connect_info::Connected;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::HeaderMap;
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use axum::serve::{IncomingStream, Listener};
use oniontato_admin_api::Direct;
use oniontato_admin_api::server_config::Certificate;
use oniontato_admin_api::status::Reach;
use oniontato_admin_api::tunnel_status::State as TunnelState;
use oniontato_admin_api::{Tunnel, TunnelStatus};
use oniontato_protocol::address::{self, Span, on_tailnet};
use oniontato_protocol::{Ack, Addresses, server_frame};
use oniontato_tunnel::{Client, Options, Status, TunnelConfig};
use rusqlite::OptionalExtension;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};
use tokio_rustls::TlsAcceptor;

use crate::Error;
use crate::app::{App, asked_to_stop, hex};
use crate::bandwidth::{Pace, Paced};
use crate::config::Config;
use crate::directory::{self, Holder};
use crate::helper::{self, Programs};
use crate::portmap::{self, Outcome};
use crate::quic;
use crate::stats::{self, Metered, Tag};
use crate::tls::{self, CertHash};

pub(crate) const HANDSHAKE: Duration = Duration::from_secs(10);
/// Connections still in their handshake, at most.
pub(crate) const HANDSHAKES: usize = 256;
/// The first byte of a TLS connection: a handshake record.
const TLS_HANDSHAKE: u8 = 0x16;
/// How often the relay name is compared with the first org's short name.
const ORG_POLL: Duration = Duration::from_secs(1);
/// What an address that leads here answers with.
const KEY_PATH: &str = "/v2/key";

/// Everything that has a say in whether this server can be reached. Each reports on its own, so that one that works
/// does not hide one that does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The owner's own addresses (a domain, a tunnel or proxy of theirs), and the domain's automatic certificate.
    Domain,
    DomainCertificate,
    /// The tunnel to a relay, and the automatic certificate for the name it gave.
    Relay,
    RelayCertificate,
}

impl Way {
    const COUNT: usize = 4;

    /// The next step when a certificate can't be had.
    pub(crate) fn certificate_advice(self) -> &'static str {
        match self {
            Self::Domain | Self::DomainCertificate => {
                "Check that the domain points here and that port 443 reaches this server."
            }
            Self::Relay | Self::RelayCertificate => {
                "Let's Encrypt reaches this server through the relay, which must answer on port 443."
            }
        }
    }
}

pub struct Reachability {
    ways: [Reach; Way::COUNT],
    /// The server takes QUIC.
    quic: bool,
    /// The outside address, while the router keeps a port open for it.
    router: Option<String>,
    /// The outside UDP port there that leads to QUIC, while the router keeps one open.
    router_quic: Option<u16>,
    /// This computer's address on its own network, while the router is the way: what people at home use.
    home: Option<String>,
    /// The origin the relay gave, while the name is this server's.
    relay: Option<String>,
    /// Addresses the owner gave since the start.
    added: Vec<String>,
    /// The owner's own addresses that led back here when last asked.
    led_here: Vec<String>,
    /// When an address was last asked whether it leads here.
    checked_at: Option<i64>,
    /// The tunnel the server runs a program for: its one state, and the address while it has one.
    tunnel: TunnelStatus,
}

impl Default for Reachability {
    fn default() -> Self {
        Self {
            ways: std::array::from_fn(|_| Reach::LocalOnly(Ack {})),
            quic: false,
            router: None,
            router_quic: None,
            home: None,
            relay: None,
            added: Vec::new(),
            led_here: Vec::new(),
            checked_at: None,
            tunnel: TunnelStatus {
                state: Some(TunnelState::Off(Ack {})),
                ..TunnelStatus::default()
            },
        }
    }
}

fn reading(app: &App) -> RwLockReadGuard<'_, Reachability> {
    app.reach.read().unwrap_or_else(PoisonError::into_inner)
}

fn writing(app: &App) -> RwLockWriteGuard<'_, Reachability> {
    app.reach.write().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn set(app: &App, way: Way, state: Reach) {
    writing(app).ways[way as usize] = state;
}

/// What one way says matters more than another's: a fault more than anything, being reachable more than not trying.
fn weight(reach: &Reach) -> u8 {
    match reach {
        Reach::LocalOnly(_) => 0,
        Reach::Online(_) => 1,
        Reach::Connecting(_) => 2,
        Reach::Problem(_) => 3,
    }
}

/// The tunnel's state, as the other ways in say theirs.
fn as_reach(tunnel: &TunnelStatus) -> Reach {
    match &tunnel.state {
        Some(TunnelState::Off(_)) | None => Reach::LocalOnly(Ack {}),
        Some(TunnelState::Starting(_)) => Reach::Connecting(Ack {}),
        Some(TunnelState::Online(_)) => Reach::Online(Ack {}),
        Some(TunnelState::Problem(message)) => Reach::Problem(message.clone()),
        Some(TunnelState::Visit(page)) => {
            Reach::Problem(format!("Open {page} to allow the tunnel."))
        }
    }
}

pub fn state(app: &App) -> Reach {
    let reach = reading(app);
    let tunnel = as_reach(&reach.tunnel);
    let router = match app.portmap.outcome() {
        Outcome::Asking => Reach::Connecting(Ack {}),
        Outcome::Opened { checked: true, .. } => Reach::Online(Ack {}),
        // Why there is no port is said by the router's own status; the tunnel takes over.
        _ => Reach::LocalOnly(Ack {}),
    };
    reach
        .ways
        .iter()
        .chain([&tunnel, &router])
        .max_by_key(|way| weight(way))
        .cloned()
        .unwrap_or(Reach::LocalOnly(Ack {}))
}

/// When an address was last asked whether it leads here.
pub(crate) fn checked_at(app: &App) -> Option<i64> {
    reading(app).checked_at
}

/// The relay's state, when the owner set one.
pub(crate) fn relay_state(app: &App) -> Option<Reach> {
    let relay = &reading(app).ways[Way::Relay as usize];
    app.cfg.relay.as_ref().map(|_| relay.clone())
}

/// The addresses, the owner's and the tunnel's, that have led back here.
pub(crate) fn led_here(app: &App) -> Vec<String> {
    let reach = reading(app);
    let mut led = reach.led_here.clone();
    if matches!(reach.tunnel.state, Some(TunnelState::Online(_))) {
        led.push(reach.tunnel.address.clone());
    }
    if matches!(app.portmap.outcome(), Outcome::Opened { checked: true, .. }) {
        led.extend(reach.router.clone());
    }
    led
}

/// The tunnel as the dashboard shows it.
pub fn tunnel_status(app: &App) -> TunnelStatus {
    reading(app).tunnel.clone()
}

/// The owner's choice is now this one: nothing of the one before is true of it.
pub(crate) fn tunnel_chosen(app: &App, chosen: Tunnel) {
    let state = match chosen {
        Tunnel::None => TunnelState::Off(Ack {}),
        Tunnel::Cloudflare | Tunnel::Tailscale => TunnelState::Starting(Ack {}),
    };
    moves(app, |reach| {
        reach.tunnel = TunnelStatus {
            chosen: chosen as i32,
            state: Some(state),
            address: String::new(),
            address_changed: false,
        };
    });
}

// A program that is being replaced may still have a word to say: only the chosen one is listened to.

pub(crate) fn tunnel_state(app: &App, from: Tunnel, state: TunnelState) {
    let mut reach = writing(app);
    if reach.tunnel.chosen == from as i32 {
        // These two are what asking the tunnel's address found.
        if matches!(state, TunnelState::Online(_) | TunnelState::Problem(_)) {
            reach.checked_at = Some(app.now());
        }
        reach.tunnel.state = Some(state);
    }
}

/// The program is gone, and its address with it.
pub(crate) fn tunnel_ended(app: &App, from: Tunnel, problem: String) {
    moves(app, |reach| {
        if reach.tunnel.chosen == from as i32 {
            reach.tunnel.address.clear();
            reach.tunnel.state = Some(TunnelState::Problem(problem));
        }
    });
}

/// The program's address leads here from now on. Whether it is another than the last one is remembered across starts.
pub(crate) async fn tunnel_address(app: &App, from: Tunnel, origin: &str) {
    let new = origin.to_owned();
    let changed = app
        .db
        .write(move |c| {
            let before: Option<Vec<u8>> = c
                .query_row(
                    "SELECT value FROM meta WHERE key = 'tunnel_address'",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            c.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('tunnel_address', ?1)",
                [new.as_bytes()],
            )?;
            Ok(before.is_some_and(|before| before != new.as_bytes()))
        })
        .await
        .unwrap_or_else(|error| {
            log::warn!("the tunnel's address: {error}");
            false
        });
    moves(app, |reach| {
        if reach.tunnel.chosen == from as i32 {
            origin.clone_into(&mut reach.tunnel.address);
            reach.tunnel.address_changed |= changed;
        }
    });
}

/// Another address of the owner's own, from now on.
pub(crate) fn add_origin(app: &App, origin: String) {
    moves(app, |reach| {
        // Given again, it is asked again before it counts.
        reach.led_here.retain(|led| led != &origin);
        reach.added.push(origin);
    });
    app.tunnels.retest.notify_one();
}

/// Every address the owner, a relay or a tunnel gave this server, best first.
fn known(app: &App) -> Vec<String> {
    let port = app
        .cfg
        .listen
        .parse::<SocketAddr>()
        .map_or(443, |listen| listen.port());
    let domain = app
        .cfg
        .domain
        .as_ref()
        .map(|domain| match app.cfg.certificate {
            // Only a certificate of the owner's own says the public port is the one listened on.
            Some(Certificate::Files(_)) if port != 443 => format!("https://{domain}:{port}"),
            _ => format!("https://{domain}"),
        });
    let reach = reading(app);
    let tunnel = Some(reach.tunnel.address.clone()).filter(|address| !address.is_empty());
    let mut known: Vec<String> = Vec::new();
    for origin in domain
        .into_iter()
        .chain(app.cfg.public_origins.iter().cloned())
        .chain(reach.added.iter().cloned())
        .chain(reach.router.clone())
        .chain(reach.home.clone())
        .chain(reach.relay.clone())
        .chain(tunnel)
    {
        if !known.contains(&origin) {
            known.push(origin);
        }
    }
    known
}

/// The origins to put in an invite, best first.
pub fn addresses(app: &App) -> Vec<String> {
    let mut addresses = known(app);
    if addresses.is_empty() {
        let listen = app.cfg.listen.parse::<SocketAddr>();
        let port = listen.map_or(443, |listen| listen.port());
        addresses.push(format!("http://localhost:{port}"));
    }
    addresses
}

/// The UDP port that takes an app which dialled `origin`, if one does: the same number, where this server listens for
/// it. At the router's address, whatever number the router gave, and none while it gave none.
pub(crate) fn quic_port(app: &App, origin: &str) -> Option<u16> {
    let reach = reading(app);
    let router = reach.router.as_deref();
    if !reach.quic {
        return None;
    }
    if router.is_some_and(|router| router.eq_ignore_ascii_case(origin)) {
        return reach.router_quic;
    }
    let port = origin
        .rsplit_once(':')
        .and_then(|(_, port)| port.parse().ok());
    Some(port.unwrap_or(443))
}

/// Whether an app that dialled `origin` is somewhere this server answers: it signs no other address, so nobody can
/// pass it off at one of their own. This computer and a tailnet need no listing.
pub(crate) fn answers_at(app: &App, origin: &str) -> bool {
    address::span(origin).is_ok_and(|span| {
        span < Span::Anywhere
            || known(app)
                .iter()
                .any(|own| own.eq_ignore_ascii_case(origin))
    })
}

/// What signed-in apps are told to keep: never an address that only means something on this computer.
pub(crate) fn shareable(app: &App) -> Vec<String> {
    let mut shareable = known(app);
    shareable.retain(|origin| address::span(origin) != Ok(Span::Loopback));
    shareable
}

/// The origins that lead here and can't carry a call: a tunnel's or a relay's, which pass on the app's traffic and
/// nothing over UDP. Without STUN and TURN, every one.
pub(crate) fn no_call_help(app: &App) -> Vec<String> {
    if !app.calls.relays() {
        return known(app);
    }
    let reach = reading(app);
    let tunnel = Some(reach.tunnel.address.clone()).filter(|address| !address.is_empty());
    reach.relay.clone().into_iter().chain(tunnel).collect()
}

/// Whether the host lets people anywhere in by a way the server keeps open: only then is it posted in the directory.
pub(crate) fn lets_people_in(app: &App) -> bool {
    app.portmap.wanted() || reading(app).tunnel.chosen != Tunnel::None as i32
}

/// Who may connect straight to a server under its own certificate, as the last click or else the settings say.
pub(crate) fn direct(app: &App) -> Direct {
    match (app.portmap.wanted(), app.cfg.direct()) {
        (true, _) => Direct::Router,
        (false, Direct::Home) => Direct::Home,
        (false, Direct::Off | Direct::Router) => Direct::Off,
    }
}

/// The host chose whether to be posted in the directory.
pub(crate) fn keep_private(app: &App, private: bool) {
    moves(app, |_| app.directory.keep_private(private));
}

/// Changes where the server is, and tells whoever is signed in when that changes what they should keep.
fn moves(app: &App, change: impl FnOnce(&mut Reachability)) {
    let told = || (shareable(app), directory::offered(app));
    let before = told();
    change(&mut writing(app));
    if told() != before {
        tell(app);
    }
}

/// Tells each signed-in device where the server is, with its own place in the directory.
pub(crate) fn tell(app: &App) {
    let (addresses, no_call_help) = (shareable(app), no_call_help(app));
    app.registry.push_devices(|org, device| {
        Some(server_frame::Body::Addresses(Addresses {
            addresses: addresses.clone(),
            no_call_help: no_call_help.clone(),
            directory: directory::share(app, &Holder::Device(*device)),
            link_directory: directory::share(app, &app.directory.link(*org)),
        }))
    });
}

/// Takes the outside address the router opened, with its port for QUIC, and the one on the home network, or none.
pub(crate) fn router_is(app: &App, outside: Option<(String, Option<u16>)>, home: Option<String>) {
    let (outside, quic) =
        outside.map_or_else(Default::default, |(origin, quic)| (Some(origin), quic));
    moves(app, |reach| {
        (reach.router, reach.router_quic, reach.home) = (outside, quic, home);
    });
}

/// Takes the relay's origin, or none.
fn relay_is(app: &App, origin: Option<String>) {
    moves(app, |reach| reach.relay = origin);
}

/// The server's id, to whoever asks: it is in every invite. An address that answers with it leads here.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route(
        KEY_PATH,
        get(|State(app): State<Arc<App>>| async move { hex(&app.key.id()) }),
    )
}

/// The client an address is asked with: no redirects, and not for long.
pub(crate) fn asker(programs: &Programs) -> Result<reqwest::Client, String> {
    helper::client(programs)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(HANDSHAKE)
        .build()
        .map_err(|error| error.to_string())
}

/// Whether this very server answers at `origin`, which is one of those it announces itself.
pub(crate) async fn leads_here(
    http: &reqwest::Client,
    origin: &str,
    key: &[u8; 32],
) -> Result<(), &'static str> {
    let ours = hex(key);
    let mut answer = http
        .get(format!("{origin}{KEY_PATH}"))
        .send()
        .await
        .map_err(|error| match error.is_timeout() {
            true => "it didn't answer in time",
            false => "no connection could be made",
        })?;
    if !answer.status().is_success() {
        return Err("something else answers there");
    }
    let mut said = Vec::new();
    while let Some(chunk) = answer.chunk().await.map_err(|_| "the answer broke off")? {
        said.extend_from_slice(&chunk);
        if said.len() > ours.len() {
            break;
        }
    }
    (said == ours.as_bytes())
        .then_some(())
        .ok_or("something else answers there")
}

/// The owner's own addresses that reach further than this computer.
fn own(app: &App) -> Vec<String> {
    let theirs = {
        let reach = reading(app);
        [
            reach.router.clone(),
            reach.home.clone(),
            reach.relay.clone(),
            Some(reach.tunnel.address.clone()),
        ]
    };
    let mut own = shareable(app);
    own.retain(|origin| !theirs.iter().flatten().any(|other| other == origin));
    own
}

/// Says the owner's own addresses work only once one of them has led back here.
async fn test_own(app: Arc<App>) {
    let mut failures = 0;
    loop {
        let origins = own(&app);
        if origins.is_empty() {
            set(&app, Way::Domain, Reach::LocalOnly(Ack {}));
            app.tunnels.retest.notified().await;
            continue;
        }
        let programs = app.tunnels.programs();
        let http = match asker(programs) {
            Ok(http) => http,
            Err(error) => return log::error!("{error}"),
        };
        let (mut led, mut problem) = (Vec::new(), None);
        for origin in origins {
            match leads_here(&http, &origin, &app.key.id()).await {
                Ok(()) => led.push(origin),
                Err(why) => {
                    problem.get_or_insert(format!(
                        "{origin} can't be reached from this computer: {why}. Check the address and what stands in \
                         front of the server. Some home routers don't let a computer reach itself; try it from a \
                         phone off your Wi-Fi."
                    ));
                }
            }
        }
        let reached = !led.is_empty();
        {
            let mut reach = writing(&app);
            (reach.led_here, reach.checked_at) = (led, Some(app.now()));
        }
        // While one of them does not answer, it is asked again soon.
        failures = if problem.is_some() { failures + 1 } else { 0 };
        let patient = failures >= helper::PATIENT;
        match problem {
            _ if reached => set(&app, Way::Domain, Reach::Online(Ack {})),
            Some(problem) if patient => set(&app, Way::Domain, Reach::Problem(problem)),
            _ => set(&app, Way::Domain, Reach::Connecting(Ack {})),
        }
        let pause = match failures {
            0 => programs.pause * helper::PATIENT,
            _ if patient => programs.pause * helper::PATIENT,
            _ => programs.pause,
        };
        tokio::select! {
            () = sleep(pause) => {}
            () = app.tunnels.retest.notified() => failures = 0,
        }
    }
}

/// What to say of an invite whose addresses reach no further than this.
const SHORT_OF_EVERYONE: [(Span, &str); 2] = [
    (
        Span::Loopback,
        "This invite only works on the server's own computer, because the server has no public address right now. \
         Give it a domain, a public address or a relay (or wait for the relay to connect), then make a new invite.",
    ),
    (
        Span::Tailnet,
        "This invite only works for people on your tailnet, because the server has no public address.",
    ),
];

/// What to say where an invite is made, when not everyone can use it.
pub fn invite_warning(addresses: &[String]) -> Option<&'static str> {
    let furthest = addresses
        .iter()
        .filter_map(|origin| address::span(origin).ok())
        .max()
        .unwrap_or(Span::Loopback);
    SHORT_OF_EVERYONE
        .iter()
        .find(|(span, _)| *span == furthest)
        .map(|(_, warning)| *warning)
}

pub(crate) trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

pub(crate) type Io = Box<dyn Stream>;

/// Who is on a connection and what they were served.
#[derive(Clone, Debug)]
pub(crate) struct Peer {
    /// What the bytes of this connection count as.
    pub(crate) tag: Tag,
    pub(crate) address: SocketAddr,
    pub(crate) certificate: CertHash,
    /// Came through the relay's tunnel rather than to this server's own port.
    pub(crate) relayed: bool,
    /// The connection this is a stream of. Its address can change, and `address` is what it was.
    pub(crate) quic: Option<quinn::Connection>,
}

/// How a visitor's connection stands to this server.
#[derive(Clone, Debug, Default)]
pub(crate) struct Door {
    /// Straight from the app under this server's own certificate: what QUIC is offered to.
    pub(crate) straight: bool,
    pub(crate) moving: Option<quinn::Connection>,
}

/// Marks a request that may not ask the admin API, whatever it shows: it came through the relay or a proxy, or from
/// another computer without TLS.
#[derive(Clone, Copy)]
pub struct NoAdmin;

pub(crate) type Sender = mpsc::Sender<(Io, Peer)>;

/// What the listener and the tunnel hand to axum.
struct Incoming {
    accepted: mpsc::Receiver<(Io, Peer)>,
    local: Peer,
    /// The total bandwidth cap, shared by every connection.
    cap: Arc<Pace>,
    bps: u64,
}

impl Listener for Incoming {
    type Io = Io;
    type Addr = Peer;

    async fn accept(&mut self) -> (Io, Peer) {
        match self.accepted.recv().await {
            Some((io, peer)) => (Box::new(Paced::new(io, self.cap.clone(), self.bps)), peer),
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<Peer> {
        Ok(self.local.clone())
    }
}

impl Connected<IncomingStream<'_, Incoming>> for Peer {
    fn connect_info(stream: IncomingStream<'_, Incoming>) -> Self {
        stream.remote_addr().clone()
    }
}

/// Headers that something between the visitor and this server adds.
const FORWARDED: [&str; 7] = [
    "x-forwarded-for",
    "x-forwarded-host",
    "x-forwarded-proto",
    "x-real-ip",
    "forwarded",
    "via",
    "cf-connecting-ip",
];

/// How one request is judged.
#[derive(Debug, PartialEq, Eq)]
struct Visit {
    /// What limits, the access log and the address lists go by.
    address: SocketAddr,
    /// What `Challenge` signs: nothing when the visitor's TLS ends before this server.
    certificate: CertHash,
    admin: bool,
    /// From the app itself under this server's own certificate: whom QUIC is offered to.
    straight: bool,
}

/// The one place that decides who a visitor is. A proxy is this computer when it says it forwards, or the address the
/// owner named; only its own last word counts, for earlier entries are the visitor's. Nobody else's headers say who
/// they are.
fn visit(peer: Peer, proxy: Option<IpAddr>, headers: &HeaderMap) -> Visit {
    let own = peer.address.ip().to_canonical();
    let forwards = || FORWARDED.iter().any(|name| headers.contains_key(*name));
    if !peer.relayed && (proxy == Some(own) || own.is_loopback() && forwards()) {
        let said = headers
            .get_all("x-forwarded-for")
            .iter()
            .next_back()
            .and_then(|value| value.to_str().ok()?.rsplit(',').next())
            .and_then(|entry| {
                let entry = entry.trim();
                let bare = || entry.trim_matches(['[', ']']).parse::<IpAddr>().ok();
                let with_port = entry.parse::<SocketAddr>().ok();
                with_port.or_else(|| bare().map(|ip| SocketAddr::new(ip, 0)))
            })
            // Unreadable: still somebody else, never this computer.
            .unwrap_or(SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), 0));
        return Visit {
            address: visitor_address(said),
            certificate: CertHash::default(),
            admin: false,
            straight: false,
        };
    }
    let secured = peer.certificate != CertHash::default();
    Visit {
        address: peer.address,
        certificate: peer.certificate,
        // From whomever it comes, a forwarding header never opens anything: it only closes the admin API.
        // Nor over QUIC, which the dashboard doesn't speak.
        admin: !peer.relayed
            && peer.quic.is_none()
            && !forwards()
            && (own.is_loopback() || secured),
        straight: !peer.relayed && secured,
    }
}

/// Puts what is known of the visitor where the handlers look for it.
async fn arrived(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    mut request: Request,
    next: Next,
) -> Response {
    let visit = visit(peer.clone(), app.cfg.named_proxy(), request.headers());
    // A proxy's word replaced the address: it came through a tunnel or a proxy.
    let way = match (peer.relayed, visit.address == peer.address) {
        (true, _) => stats::Way::Relay,
        (false, true) => stats::Way::Direct,
        (false, false) => stats::Way::Tunnel,
    };
    peer.tag.request(way, visit.admin, request.uri().path());
    request.extensions_mut().insert(Door {
        straight: visit.straight,
        // Behind a proxy, the connection is the proxy's and not the visitor's.
        moving: peer.quic.filter(|_| visit.address == peer.address),
    });
    request.extensions_mut().insert(ConnectInfo(visit.address));
    request.extensions_mut().insert(visit.certificate);
    if !visit.admin {
        request.extensions_mut().insert(NoAdmin);
    }
    next.run(request).await
}

/// Runs the handshake off the accept loop, so a slow visitor holds up nobody else.
fn hand_over(
    permit: OwnedSemaphorePermit,
    to: Sender,
    address: SocketAddr,
    tag: Tag,
    relayed: bool,
    handshake: impl Future<Output = io::Result<(Io, CertHash)>> + Send + 'static,
) {
    tokio::spawn(async move {
        let _permit = permit;
        if let Ok(Ok((stream, certificate))) = timeout(HANDSHAKE, handshake).await {
            let peer = Peer {
                tag,
                address,
                certificate,
                relayed,
                quic: None,
            };
            // Fails only when the server is stopping.
            let _ = to.send((stream, peer)).await;
        }
    });
}

/// Whether a connection from `from`, arriving at `to`, may go without TLS: this computer (the dashboard does), the
/// named proxy, and a tailnet, which encrypts by itself, when the owner gave it as a way in.
fn may_be_plain(cfg: &Config, from: IpAddr, to: IpAddr) -> bool {
    let from = from.to_canonical();
    let tailnet_named = || {
        let mut origins = cfg.public_origins.iter();
        origins.any(|origin| address::span(origin) == Ok(Span::Tailnet))
    };
    from.is_loopback()
        || cfg.named_proxy() == Some(from)
        || on_tailnet(from) && on_tailnet(to) && tailnet_named()
}

/// Whether TLS is spoken with `from` on the server's own port. Under the certificate the server made itself, other
/// computers come in only once the owner chose a way that needs them; what has a certificate of the owner's, and this
/// computer and the named proxy, always do.
pub(crate) fn may_use_tls(cfg: &Config, direct: Direct, from: IpAddr) -> bool {
    let from = from.to_canonical();
    !tls::serves_own_certificate(cfg)
        || from.is_loopback()
        || cfg.named_proxy() == Some(from)
        || direct != Direct::Off
}

/// Others may speak plain HTTP only as [`may_be_plain`] says, unless the owner opened it to all of them.
async fn listen(
    app: Arc<App>,
    listener: TcpListener,
    tls: Option<TlsAcceptor>,
    slots: Arc<Semaphore>,
    to: Sender,
) {
    let plain_for_all = app.cfg.certificate.is_none() && app.cfg.plain_http_for_others;
    let mut stopping = app.stopping.subscribe();
    while let Ok(permit) = Arc::clone(&slots).acquire_owned().await {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            // Nothing new from here on: the port closes.
            () = asked_to_stop(&mut stopping) => return,
        };
        let (tcp, address) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                log::warn!("accept: {error}");
                sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let tls = tls
            .clone()
            .filter(|_| may_use_tls(&app.cfg, direct(&app), address.ip()));
        let turned_away = Arc::clone(&app);
        let local = tcp.local_addr().map(|local| local.ip());
        let trusted = local.is_ok_and(|local| may_be_plain(&app.cfg, address.ip(), local));
        let tag = Tag::new(stats::Way::Direct);
        let (traffic, counted) = (Arc::clone(&app.stats.traffic), tag.clone());
        hand_over(permit, to.clone(), address, tag, false, async move {
            let mut first = [0];
            // Whoever starts TLS gets it, also where plain HTTP would be taken.
            let plain = (plain_for_all || trusted)
                && tcp.peek(&mut first).await? > 0
                && first[0] != TLS_HANDSHAKE;
            let tcp = Metered::new(tcp, traffic, counted);
            Ok(if plain {
                (Box::new(tcp) as Io, CertHash::default())
            } else {
                let tls = tls.ok_or_else(|| {
                    turned_away.limits.refused.fetch_add(1, Ordering::Relaxed);
                    io::Error::other("no certificate for this address")
                })?;
                let (stream, certificate) = tls::accept(&tls, tcp).await?;
                (Box::new(stream) as Io, certificate)
            })
        });
    }
}

/// The address a relay reports, in its plain form and never one that means this computer: limits go by it.
fn visitor_address(reported: SocketAddr) -> SocketAddr {
    let ip = reported.ip().to_canonical();
    let ip = if ip.is_loopback() {
        IpAddr::V4(Ipv4Addr::UNSPECIFIED)
    } else {
        ip
    };
    SocketAddr::new(ip, reported.port())
}

/// The label asked of the relay: the first org's short name.
async fn relay_name(app: &App) -> Option<String> {
    let slug = app
        .db
        .read(|c| {
            Ok(c.query_row(
                "SELECT slug FROM orgs ORDER BY created_at, slug LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?)
        })
        .await;
    slug.unwrap_or_else(|error| {
        log::warn!("relay name: {error}");
        None
    })
}

/// Holds the tunnel for one name, until the tunnel ends for good.
async fn relayed(app: &Arc<App>, client: &Client, name: &str, slots: &Arc<Semaphore>, to: &Sender) {
    let mut changes = client.status_changes();
    changes.mark_changed();
    let mut tls: Option<TlsAcceptor> = None;
    loop {
        tokio::select! {
            changed = changes.changed() => {
                if changed.is_err() {
                    return;
                }
                let status = changes.borrow_and_update().clone();
                match status {
                    Status::Connecting => set(app, Way::Relay, Reach::Connecting(Ack {})),
                    Status::Problem { message } => {
                        let message = format!(
                            "The relay is not reachable: {message}. Check the relay address and this computer's \
                             internet connection; the server keeps trying."
                        );
                        set(app, Way::Relay, Reach::Problem(message));
                    }
                    Status::Refused { message } => {
                        let message = format!("The relay refused the name “{name}”: {message}.");
                        relay_is(app, None);
                        set(app, Way::Relay, Reach::Problem(message));
                    }
                    Status::Online { host, port } => {
                        if tls.is_none() {
                            match tls::acceptor(app, Some(&host), Way::RelayCertificate) {
                                Ok(acceptor) => tls = acceptor,
                                Err(error) => {
                                    set(app, Way::Relay, Reach::Problem(error.to_string()));
                                    continue;
                                }
                            }
                        }
                        let origin = match port {
                            443 => format!("https://{host}"),
                            port => format!("https://{host}:{port}"),
                        };
                        relay_is(app, Some(origin));
                        set(app, Way::Relay, Reach::Online(Ack {}));
                    }
                }
            }
            accepted = client.accept() => {
                let Ok((stream, address)) = accepted else { return };
                if *app.stopping.borrow() {
                    continue;
                }
                let (Some(tls), Ok(permit)) = (tls.clone(), Arc::clone(slots).try_acquire_owned()) else { continue };
                let tag = Tag::new(stats::Way::Relay);
                let stream = Metered::new(stream, Arc::clone(&app.stats.traffic), tag.clone());
                hand_over(permit, to.clone(), visitor_address(address), tag, true, async move {
                    let (stream, certificate) = tls::accept(&tls, stream).await?;
                    Ok((Box::new(stream) as Io, certificate))
                });
            }
        }
    }
}

/// Keeps a tunnel under the first org's name, following it when that changes, until `closing` is dropped.
async fn tunnel(
    app: Arc<App>,
    relay: String,
    options: Options,
    slots: Arc<Semaphore>,
    to: Sender,
    mut closing: oneshot::Receiver<()>,
) {
    loop {
        let Some(name) = relay_name(&app).await else {
            let message =
                "The relay address is named after your first org. Make an org to get one."
                    .to_owned();
            set(&app, Way::Relay, Reach::Problem(message));
            tokio::select! {
                () = sleep(ORG_POLL) => continue,
                _ = &mut closing => return,
            }
        };
        set(&app, Way::Relay, Reach::Connecting(Ack {}));
        let config = TunnelConfig {
            relay: relay.clone(),
            server_key: app.key.clone(),
            name: name.clone(),
        };
        let client = Client::connect_with(config, options.clone());
        let renamed = async {
            while relay_name(&app).await.as_ref() == Some(&name) {
                sleep(ORG_POLL).await;
            }
        };
        tokio::select! {
            () = relayed(&app, &client, &name, &slots, &to) => return,
            () = renamed => {}
            _ = &mut closing => return client.close().await,
        }
        relay_is(&app, None);
        set(&app, Way::RelayCertificate, Reach::LocalOnly(Ack {}));
    }
}

/// Serves `router` on the configured address and, when set, through the relay.
pub async fn serve(app: Arc<App>, router: Router<()>) -> Result<(), Error> {
    serve_with(app, router, Options::default()).await
}

/// [`serve`], with the tunnel's options chosen by code: tests trust their own relay this way. Returns once
/// [`App::stopping`] was set and every request under way was answered and every socket closed.
pub async fn serve_with(app: Arc<App>, router: Router<()>, options: Options) -> Result<(), Error> {
    let listener = TcpListener::bind(&app.cfg.listen).await?;
    serve_on(app, listener, router, options).await
}

/// [`serve_with`] on a socket that is bound already, so that whoever bound it knows its port: tests take one the
/// system gives them.
pub async fn serve_on(
    app: Arc<App>,
    listener: TcpListener,
    router: Router<()>,
    options: Options,
) -> Result<(), Error> {
    let local = listener.local_addr()?;
    let domain = app.cfg.domain.as_deref();
    let tls = tls::acceptor(&app, domain, Way::DomainCertificate)?;
    let (to, accepted) = mpsc::channel(64);
    let slots = Arc::new(Semaphore::new(HANDSHAKES));
    // Closed like the tunnel to a relay, once nothing is left to say on it.
    let (close_quic, closing_quic) = oneshot::channel();
    let mut quic_way = JoinSet::new();
    if let Some(tls) = tls.as_ref().map(|acceptor| Arc::clone(acceptor.config())) {
        // Without UDP, as where something else holds the port, apps come over TCP alone.
        let endpoint = match std::net::UdpSocket::bind(local) {
            Ok(udp) => quic::endpoint(&app, udp, &tls).await,
            Err(error) => Err(error.into()),
        };
        match endpoint {
            Ok(endpoint) => {
                writing(&app).quic = true;
                let way = quic::run(Arc::clone(&app), endpoint, tls, to.clone(), closing_quic);
                quic_way.spawn(way);
            }
            Err(error) => log::warn!("no QUIC on UDP port {}: {error}", local.port()),
        }
    }
    // Dropping this future stops the listener and the tunnel with it.
    let mut ways = JoinSet::new();
    ways.spawn(listen(
        Arc::clone(&app),
        listener,
        tls,
        Arc::clone(&slots),
        to.clone(),
    ));
    ways.spawn(helper::run(Arc::clone(&app), local));
    ways.spawn(stats::run(Arc::clone(&app)));
    ways.spawn(test_own(Arc::clone(&app)));
    ways.spawn(directory::run(Arc::clone(&app)));
    let quic = reading(&app).quic;
    ways.spawn(portmap::run(Arc::clone(&app), local.port(), quic));
    // Apart from the other ways: it is closed, not dropped, when the server stops.
    let (close_relay, closing) = oneshot::channel();
    let mut relay_way = JoinSet::new();
    if let Some(relay) = app.cfg.relay.clone() {
        relay_way.spawn(tunnel(Arc::clone(&app), relay, options, slots, to, closing));
    }
    log::info!("listening on port {}", local.port());
    let local = Peer {
        tag: Tag::new(stats::Way::Direct),
        address: local,
        certificate: CertHash::default(),
        relayed: false,
        quic: None,
    };
    let router = router.layer(middleware::from_fn_with_state(Arc::clone(&app), arrived));
    let mut stopping = app.stopping.subscribe();
    axum::serve(
        Incoming {
            accepted,
            local,
            cap: Arc::clone(&app.total),
            bps: app.cfg.bandwidth_bps,
        },
        router.into_make_service_with_connect_info::<Peer>(),
    )
    .with_graceful_shutdown(async move { asked_to_stop(&mut stopping).await })
    .await?;
    // The tunnel to a relay carries sockets until they are closed, so it ends with them.
    app.stopping.closed().await;
    drop((close_relay, close_quic));
    while relay_way.join_next().await.is_some() {}
    while quic_way.join_next().await.is_some() {}
    Ok(())
}

#[cfg(test)]
mod tests {
    use oniontato_admin_api::{AutomaticCertificate, CertificateFiles};

    use super::*;

    #[tokio::test]
    async fn quic_is_offered_only_on_a_port_it_can_be_reached_on() {
        const ROUTER: &str = "https://198.51.100.4:8443";
        let dir = tempfile::tempdir().expect("a folder");
        let cfg = Config::load(dir.path()).expect("settings");
        let app = App::open(cfg, dir.path()).await.expect("opened");
        assert_eq!(quic_port(&app, "https://192.0.2.1:8443"), None, "no UDP");
        writing(&app).quic = true;
        writing(&app).router = Some(ROUTER.into());
        let rows = [
            ("https://192.0.2.1:8443", Some(8443)),
            ("https://[2001:db8::7]:9000", Some(9000)),
            ("https://chat.example.com", Some(443)),
            ("https://[2001:db8::7]", Some(443)),
            // The router keeps no UDP port open for it.
            (ROUTER, None),
        ];
        for (origin, port) in rows {
            assert_eq!(quic_port(&app, origin), port, "{origin}");
        }
        writing(&app).router_quic = Some(50_000);
        assert_eq!(
            quic_port(&app, ROUTER),
            Some(50_000),
            "as the router gave it"
        );
    }

    #[tokio::test]
    async fn only_the_chosen_tunnel_is_listened_to() {
        let dir = tempfile::tempdir().expect("a folder");
        let cfg = Config::load(dir.path()).expect("settings");
        let app = App::open(cfg, dir.path()).await.expect("opened");
        tunnel_chosen(&app, Tunnel::Tailscale);
        // Late words of the one that was chosen before.
        tunnel_address(&app, Tunnel::Cloudflare, "https://old.example").await;
        tunnel_state(&app, Tunnel::Cloudflare, TunnelState::Online(Ack {}));
        tunnel_ended(&app, Tunnel::Cloudflare, "gone".into());
        let status = tunnel_status(&app);
        assert_eq!(status.state, Some(TunnelState::Starting(Ack {})));
        assert_eq!(status.address, "");
    }

    #[test]
    fn the_server_s_own_certificate_answers_others_only_when_chosen() {
        let files = || {
            Some(Certificate::Files(CertificateFiles {
                cert: "c.pem".into(),
                key: "k.pem".into(),
            }))
        };
        let automatic = || Some(Certificate::Automatic(AutomaticCertificate::default()));
        let domain = Some("chat.example.org");
        // The certificate, the domain, what the owner chose, who connects, whether TLS is spoken.
        let rows = [
            (None, None, Direct::Off, "203.0.113.5", false),
            (None, None, Direct::Off, "192.168.1.9", false),
            (None, None, Direct::Off, "127.0.0.1", true),
            (None, None, Direct::Off, "::ffff:127.0.0.1", true),
            (None, None, Direct::Off, "172.18.0.5", true),
            (None, None, Direct::Home, "192.168.1.9", true),
            (None, None, Direct::Router, "203.0.113.5", true),
            (None, domain, Direct::Off, "203.0.113.5", false),
            (automatic(), None, Direct::Off, "203.0.113.5", false),
            (automatic(), domain, Direct::Off, "203.0.113.5", true),
            (files(), None, Direct::Off, "203.0.113.5", true),
        ];
        for (certificate, domain, direct, from, spoken) in rows {
            let mut config = Config::default();
            config.0.certificate = certificate;
            config.0.domain = domain.map(str::to_owned);
            config.0.direct = direct as i32;
            config.0.proxy = Some("172.18.0.5".into());
            let answer = may_use_tls(&config, config.direct(), from.parse().unwrap());
            assert_eq!(answer, spoken, "{:?} {from}", config.0);
        }
    }

    #[test]
    fn a_relayed_address_never_passes_for_this_computer() {
        for (reported, taken) in [
            ("127.0.0.1:9", "0.0.0.0:9"),
            ("127.9.9.9:9", "0.0.0.0:9"),
            ("[::1]:9", "0.0.0.0:9"),
            ("[::ffff:127.0.0.1]:9", "0.0.0.0:9"),
            ("[::ffff:203.0.113.5]:9", "203.0.113.5:9"),
            ("203.0.113.5:9", "203.0.113.5:9"),
            ("192.168.1.2:9", "192.168.1.2:9"),
            ("[2001:db8::7]:9", "[2001:db8::7]:9"),
        ] {
            let address = visitor_address(reported.parse().expect("an address"));
            assert_eq!(address, taken.parse().expect("an address"), "{reported}");
            assert!(!address.ip().to_canonical().is_loopback(), "{reported}");
        }
    }

    #[test]
    fn only_a_proxy_that_is_believed_says_who_is_visiting() {
        const OURS: CertHash = CertHash([1; 32]);
        const XFF: &str = "x-forwarded-for";
        let proxy: IpAddr = "172.18.0.5".parse().expect("an address");
        // Peer, relayed, headers, then: the address judged by, whether it keeps the certificate, the admin API.
        type Row = (
            &'static str,
            &'static str,
            bool,
            &'static [(&'static str, &'static str)],
            &'static str,
            bool,
            bool,
        );
        let rows: [Row; 18] = [
            (
                "this computer",
                "127.0.0.1:5",
                false,
                &[],
                "127.0.0.1:5",
                true,
                true,
            ),
            (
                "this computer, v6",
                "[::1]:5",
                false,
                &[],
                "[::1]:5",
                true,
                true,
            ),
            (
                "another computer",
                "203.0.113.9:5",
                false,
                &[],
                "203.0.113.9:5",
                true,
                true,
            ),
            (
                "another computer that claims to forward",
                "203.0.113.9:5",
                false,
                &[(XFF, "127.0.0.1"), ("x-forwarded-proto", "https")],
                "203.0.113.9:5",
                true,
                false,
            ),
            (
                "a proxy here",
                "127.0.0.1:5",
                false,
                &[(XFF, "198.51.100.7")],
                "198.51.100.7:0",
                false,
                false,
            ),
            (
                "its last word, not the visitor's",
                "127.0.0.1:5",
                false,
                &[(XFF, "127.0.0.1, 198.51.100.7")],
                "198.51.100.7:0",
                false,
                false,
            ),
            (
                "the last of two lines",
                "127.0.0.1:5",
                false,
                &[(XFF, "192.0.2.1"), (XFF, "198.51.100.7")],
                "198.51.100.7:0",
                false,
                false,
            ),
            (
                "a port and brackets",
                "[::1]:5",
                false,
                &[(XFF, "[2001:db8::7]:443")],
                "[2001:db8::7]:443",
                false,
                false,
            ),
            (
                "brackets alone",
                "127.0.0.1:5",
                false,
                &[(XFF, "[2001:db8::7]")],
                "[2001:db8::7]:0",
                false,
                false,
            ),
            (
                "claims this computer",
                "127.0.0.1:5",
                false,
                &[(XFF, "::1")],
                "0.0.0.0:0",
                false,
                false,
            ),
            (
                "unreadable",
                "127.0.0.1:5",
                false,
                &[(XFF, "somebody")],
                "0.0.0.0:0",
                false,
                false,
            ),
            (
                "forwards without saying whom",
                "127.0.0.1:5",
                false,
                &[("x-forwarded-proto", "https")],
                "0.0.0.0:0",
                false,
                false,
            ),
            (
                "Cloudflare's own header is not taken",
                "127.0.0.1:5",
                false,
                &[("cf-connecting-ip", "198.51.100.7")],
                "0.0.0.0:0",
                false,
                false,
            ),
            (
                "the named proxy",
                "172.18.0.5:5",
                false,
                &[(XFF, "198.51.100.7")],
                "198.51.100.7:0",
                false,
                false,
            ),
            (
                "the named proxy, v4 in v6",
                "[::ffff:172.18.0.5]:5",
                false,
                &[(XFF, "198.51.100.7")],
                "198.51.100.7:0",
                false,
                false,
            ),
            (
                "the named proxy saying nothing",
                "172.18.0.5:5",
                false,
                &[],
                "0.0.0.0:0",
                false,
                false,
            ),
            (
                "its neighbour",
                "172.18.0.6:5",
                false,
                &[(XFF, "198.51.100.7")],
                "172.18.0.6:5",
                true,
                false,
            ),
            (
                "through the relay",
                "203.0.113.9:5",
                true,
                &[(XFF, "127.0.0.1")],
                "203.0.113.9:5",
                true,
                false,
            ),
        ];
        for (name, from, relayed, sent, judged, certificate, admin) in rows {
            let mut headers = HeaderMap::new();
            for (header, value) in sent {
                headers.append(*header, value.parse().expect("a header"));
            }
            let peer = Peer {
                tag: Tag::new(stats::Way::Direct),
                address: from.parse().expect("an address"),
                certificate: OURS,
                relayed,
                quic: None,
            };
            let expected = Visit {
                address: judged.parse().expect("an address"),
                certificate: if certificate {
                    OURS
                } else {
                    CertHash::default()
                },
                admin,
                straight: certificate && !relayed,
            };
            assert_eq!(visit(peer, Some(proxy), &headers), expected, "{name}");
        }
        // Without TLS here, only this computer may ask.
        for (from, admin) in [("127.0.0.1:5", true), ("100.64.0.9:5", false)] {
            let peer = Peer {
                tag: Tag::new(stats::Way::Direct),
                address: from.parse().expect("an address"),
                certificate: CertHash::default(),
                relayed: false,
                quic: None,
            };
            assert_eq!(visit(peer, None, &HeaderMap::new()).admin, admin, "{from}");
        }
    }

    #[test]
    fn plain_http_is_taken_only_where_nobody_is_on_the_way() {
        let cfg = |proxy: Option<&str>, origins: &[&str]| {
            let mut config = Config::default();
            config.0.proxy = proxy.map(str::to_owned);
            config.0.public_origins = origins.iter().map(|o| (*o).to_owned()).collect();
            config
        };
        let tailnet = cfg(None, &["http://box.tail1234.ts.net:8443"]);
        let proxy = cfg(Some("172.18.0.5"), &["https://chat.example.com"]);
        let ip = |text: &str| text.parse::<IpAddr>().expect("an address");
        for (name, config, from, to, plain) in [
            ("this computer", &proxy, "127.0.0.1", "127.0.0.1", true),
            ("the proxy", &proxy, "172.18.0.5", "172.18.0.2", true),
            ("its neighbour", &proxy, "172.18.0.6", "172.18.0.2", false),
            ("a tailnet", &tailnet, "100.64.0.9", "100.64.0.1", true),
            (
                "a tailnet, v6",
                &tailnet,
                "fd7a:115c:a1e0::9",
                "fd7a:115c:a1e0::1",
                true,
            ),
            (
                "a tailnet nobody named",
                &proxy,
                "100.64.0.9",
                "100.64.0.1",
                false,
            ),
            (
                "from a tailnet's range to elsewhere",
                &tailnet,
                "100.64.0.9",
                "192.168.1.2",
                false,
            ),
            ("the network", &tailnet, "192.168.1.9", "192.168.1.2", false),
        ] {
            assert_eq!(may_be_plain(config, ip(from), ip(to)), plain, "{name}");
        }
    }

    #[test]
    fn the_worst_news_is_shown() {
        let problem = Reach::Problem("x".into());
        let ordered = [
            Reach::LocalOnly(Ack {}),
            Reach::Online(Ack {}),
            Reach::Connecting(Ack {}),
            problem,
        ];
        for pair in ordered.windows(2) {
            assert!(weight(&pair[0]) < weight(&pair[1]), "{pair:?}");
        }
    }

    #[test]
    fn an_invite_that_not_everyone_can_use_is_warned_about() {
        let [(_, local), (_, tailnet)] = SHORT_OF_EVERYONE;
        for (addresses, warned) in [
            (&["http://localhost:8443"][..], Some(local)),
            (&["https://chat.example.org"][..], None),
            (&["https://potato.relay.example.org:8443"][..], None),
            (&["http://box.tail1234.ts.net:8443"][..], Some(tailnet)),
            (
                &["http://localhost:8443", "http://100.64.0.1"][..],
                Some(tailnet),
            ),
            (&["http://100.64.0.1", "https://chat.example.org"][..], None),
        ] {
            let addresses: Vec<String> = addresses.iter().map(|a| (*a).to_owned()).collect();
            assert_eq!(invite_warning(&addresses), warned, "{addresses:?}");
        }
    }
}
