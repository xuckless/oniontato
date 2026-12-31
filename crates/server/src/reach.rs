//! How people get to this server: the listener, the tunnel to a relay, and the addresses that lead here.

use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::extract::connect_info::Connected;
use axum::extract::{ConnectInfo, Request};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::serve::{IncomingStream, Listener};
use oniontato_admin_api::server_config::Certificate;
use oniontato_admin_api::status::Reach;
use oniontato_protocol::Ack;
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

/// The origins to put in an invite, best first.
pub fn addresses(app: &App) -> Vec<String> {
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
    let mut addresses: Vec<String> = domain.into_iter().chain(relay).collect();
    if addresses.is_empty() {
        addresses.push(format!("http://localhost:{port}"));
    }
    addresses
}

/// What to say where an invite is made, when it is of no use to anyone else.
pub fn invite_warning(addresses: &[String]) -> Option<&'static str> {
    // Plain HTTP is only ever the fallback to this computer.
    addresses
        .iter()
        .all(|address| address.starts_with("http://"))
        .then_some(
            "This invite only works on the server's own computer, because the server has no public address right now. \
             Give it a domain or a relay (or wait for the relay to connect), then make a new invite.",
        )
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

/// Marks a request that came through the relay.
#[derive(Clone, Copy)]
pub(crate) struct Relayed;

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

/// Puts what is known of the connection where the handlers look for it.
async fn arrived(
    ConnectInfo(peer): ConnectInfo<Peer>,
    mut request: Request,
    next: Next,
) -> Response {
    request.extensions_mut().insert(ConnectInfo(peer.address));
    request.extensions_mut().insert(peer.certificate);
    if peer.relayed {
        request.extensions_mut().insert(Relayed);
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

/// Only this computer may speak plain HTTP (the dashboard does), unless the owner said others may.
async fn listen(
    listener: TcpListener,
    tls: Option<TlsAcceptor>,
    plain_for_all: bool,
    slots: Arc<Semaphore>,
    to: Sender,
) {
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
        hand_over(permit, to.clone(), address, false, async move {
            let mut first = [0];
            let plain = plain_for_all
                || (address.ip().is_loopback()
                    && tcp.peek(&mut first).await? > 0
                    && first[0] != TLS_HANDSHAKE);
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
                        app.reach.write().unwrap_or_else(PoisonError::into_inner).relay = None;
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
                        app.reach.write().unwrap_or_else(PoisonError::into_inner).relay = Some(origin);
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
            server_key: app.key.signing_key().clone(),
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
        app.reach
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .relay = None;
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
    let plain_for_all = app.cfg.certificate.is_none() && app.cfg.plain_http_for_others;
    // Dropping this future stops the listener and the tunnel with it.
    let mut ways = JoinSet::new();
    ways.spawn(listen(
        listener,
        tls,
        plain_for_all,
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
    let router = router.layer(middleware::from_fn(arrived));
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
    fn only_a_local_invite_is_warned_about() {
        for (addresses, warned) in [
            (&["http://localhost:8443"][..], true),
            (&["https://chat.example.org"][..], false),
            (&["https://potato.relay.example.org:8443"][..], false),
        ] {
            assert_eq!(
                invite_warning(
                    &addresses
                        .iter()
                        .map(|a| (*a).to_owned())
                        .collect::<Vec<_>>()
                )
                .is_some(),
                warned,
                "{addresses:?}"
            );
        }
    }
}
