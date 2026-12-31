//! How people get to this server: the listener, the tunnel to a relay, and the addresses that lead here.

use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::extract::connect_info::Connected;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::HeaderMap;
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::serve::{IncomingStream, Listener};
use oniontato_admin_api::server_config::Certificate;
use oniontato_admin_api::status::Reach;
use oniontato_protocol::address::{self, Span, on_tailnet};
use oniontato_protocol::{Ack, Addresses, server_frame};
use oniontato_tunnel::{Client, Options, Status, TunnelConfig};
use rusqlite::OptionalExtension;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};
use tokio_rustls::TlsAcceptor;

use crate::Error;
use crate::app::App;
use crate::bandwidth::{Pace, Paced};
use crate::config::Config;
use crate::tls::{self, CertHash};

const HANDSHAKE: Duration = Duration::from_secs(10);
/// Connections still in their handshake, at most.
const HANDSHAKES: usize = 256;
/// The first byte of a TLS connection: a handshake record.
const TLS_HANDSHAKE: u8 = 0x16;
/// How often the relay name is compared with the first org's short name.
const ORG_POLL: Duration = Duration::from_secs(1);

/// Everything that has a say in whether this server can be reached. Each reports on its own, so that one that works
/// does not hide one that does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The owner's domain, and its automatic certificate.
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
    /// The origin the relay gave, while the name is this server's.
    relay: Option<String>,
}

impl Default for Reachability {
    fn default() -> Self {
        Self {
            ways: std::array::from_fn(|_| Reach::LocalOnly(Ack {})),
            relay: None,
        }
    }
}

pub(crate) fn set(app: &App, way: Way, state: Reach) {
    app.reach
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .ways[way as usize] = state;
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

pub fn state(app: &App) -> Reach {
    let reach = app.reach.read().unwrap_or_else(PoisonError::into_inner);
    reach
        .ways
        .iter()
        .max_by_key(|way| weight(way))
        .cloned()
        .unwrap_or(Reach::LocalOnly(Ack {}))
}

/// Every address the owner or a relay gave this server, best first.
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
    let relay = app
        .reach
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .relay
        .clone();
    let mut known: Vec<String> = Vec::new();
    for origin in domain
        .into_iter()
        .chain(app.cfg.public_origins.iter().cloned())
        .chain(relay)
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

/// Takes the relay's origin, or none, and tells whoever is signed in when that changes where the server is.
fn relay_is(app: &App, origin: Option<String>) {
    let before = shareable(app);
    app.reach
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .relay = origin;
    let addresses = shareable(app);
    if addresses != before {
        app.registry
            .push_all(server_frame::Body::Addresses(Addresses { addresses }));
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

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

type Io = Box<dyn Stream>;

/// Who is on a connection and what they were served.
#[derive(Clone, Copy, Debug)]
struct Peer {
    address: SocketAddr,
    certificate: CertHash,
    /// Came through the relay's tunnel rather than to this server's own port.
    relayed: bool,
}

/// Marks a request that may not ask the admin API, whatever it shows: it came through the relay or a proxy, or from
/// another computer without TLS.
#[derive(Clone, Copy)]
pub struct NoAdmin;

type Sender = mpsc::Sender<(Io, Peer)>;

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
        Ok(self.local)
    }
}

impl Connected<IncomingStream<'_, Incoming>> for Peer {
    fn connect_info(stream: IncomingStream<'_, Incoming>) -> Self {
        *stream.remote_addr()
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
        };
    }
    let secured = peer.certificate != CertHash::default();
    Visit {
        address: peer.address,
        certificate: peer.certificate,
        // From whomever it comes, a forwarding header never opens anything: it only closes the admin API.
        admin: !peer.relayed && !forwards() && (own.is_loopback() || secured),
    }
}

/// Puts what is known of the visitor where the handlers look for it.
async fn arrived(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    mut request: Request,
    next: Next,
) -> Response {
    let visit = visit(peer, app.cfg.named_proxy(), request.headers());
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
    relayed: bool,
    handshake: impl Future<Output = io::Result<(Io, CertHash)>> + Send + 'static,
) {
    tokio::spawn(async move {
        let _permit = permit;
        if let Ok(Ok((stream, certificate))) = timeout(HANDSHAKE, handshake).await {
            let peer = Peer {
                address,
                certificate,
                relayed,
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

/// Others may speak plain HTTP only as [`may_be_plain`] says, unless the owner opened it to all of them.
async fn listen(
    app: Arc<App>,
    listener: TcpListener,
    tls: Option<TlsAcceptor>,
    slots: Arc<Semaphore>,
    to: Sender,
) {
    let plain_for_all = app.cfg.certificate.is_none() && app.cfg.plain_http_for_others;
    while let Ok(permit) = Arc::clone(&slots).acquire_owned().await {
        let (tcp, address) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(error) => {
                log::warn!("accept: {error}");
                sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let tls = tls.clone();
        let local = tcp.local_addr().map(|local| local.ip());
        let trusted = local.is_ok_and(|local| may_be_plain(&app.cfg, address.ip(), local));
        hand_over(permit, to.clone(), address, false, async move {
            let mut first = [0];
            let plain = plain_for_all
                || (trusted && tcp.peek(&mut first).await? > 0 && first[0] != TLS_HANDSHAKE);
            Ok(if plain {
                (Box::new(tcp) as Io, CertHash::default())
            } else {
                let tls = tls.ok_or_else(|| io::Error::other("no certificate for this address"))?;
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
                let (Some(tls), Ok(permit)) = (tls.clone(), Arc::clone(slots).try_acquire_owned()) else { continue };
                hand_over(permit, to.clone(), visitor_address(address), true, async move {
                    let (stream, certificate) = tls::accept(&tls, stream).await?;
                    Ok((Box::new(stream) as Io, certificate))
                });
            }
        }
    }
}

/// Keeps a tunnel under the first org's name, following it when that changes.
async fn tunnel(app: Arc<App>, relay: String, options: Options, slots: Arc<Semaphore>, to: Sender) {
    loop {
        let Some(name) = relay_name(&app).await else {
            let message =
                "The relay address is named after your first org. Make an org to get one."
                    .to_owned();
            set(&app, Way::Relay, Reach::Problem(message));
            sleep(ORG_POLL).await;
            continue;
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
        }
        relay_is(&app, None);
        set(&app, Way::RelayCertificate, Reach::LocalOnly(Ack {}));
    }
}

/// Serves `router` on the configured address and, when set, through the relay.
pub async fn serve(app: Arc<App>, router: Router<()>) -> Result<(), Error> {
    serve_with(app, router, Options::default()).await
}

/// [`serve`], with the tunnel's options chosen by code: tests trust their own relay this way.
pub async fn serve_with(app: Arc<App>, router: Router<()>, options: Options) -> Result<(), Error> {
    let listener = TcpListener::bind(&app.cfg.listen).await?;
    let local = listener.local_addr()?;
    let domain = app.cfg.domain.as_deref();
    if domain.is_some() {
        set(&app, Way::Domain, Reach::Online(Ack {}));
    }
    let tls = tls::acceptor(&app, domain, Way::DomainCertificate)?;
    let (to, accepted) = mpsc::channel(64);
    let slots = Arc::new(Semaphore::new(HANDSHAKES));
    // Dropping this future stops the listener and the tunnel with it.
    let mut ways = JoinSet::new();
    ways.spawn(listen(
        Arc::clone(&app),
        listener,
        tls,
        Arc::clone(&slots),
        to.clone(),
    ));
    if let Some(relay) = app.cfg.relay.clone() {
        ways.spawn(tunnel(Arc::clone(&app), relay, options, slots, to));
    }
    log::info!("listening on {local}");
    let local = Peer {
        address: local,
        certificate: CertHash::default(),
        relayed: false,
    };
    let router = router.layer(middleware::from_fn_with_state(Arc::clone(&app), arrived));
    axum::serve(
        Incoming {
            accepted,
            local,
            cap: Arc::clone(&app.total),
            bps: app.cfg.bandwidth_bps,
        },
        router.into_make_service_with_connect_info::<Peer>(),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
                address: from.parse().expect("an address"),
                certificate: OURS,
                relayed,
            };
            let expected = Visit {
                address: judged.parse().expect("an address"),
                certificate: if certificate {
                    OURS
                } else {
                    CertHash::default()
                },
                admin,
            };
            assert_eq!(visit(peer, Some(proxy), &headers), expected, "{name}");
        }
        // Without TLS here, only this computer may ask.
        for (from, admin) in [("127.0.0.1:5", true), ("100.64.0.9:5", false)] {
            let peer = Peer {
                address: from.parse().expect("an address"),
                certificate: CertHash::default(),
                relayed: false,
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
