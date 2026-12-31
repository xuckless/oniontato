//! How people get to this server: the listener, the tunnel to a relay, and the addresses that lead here.

use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::serve::{Listener, ListenerExt};
use oniontato_admin_api::server_config::Certificate;
use oniontato_admin_api::status::Reach;
use oniontato_protocol::Ack;
use oniontato_tunnel::{Client, Status, TunnelConfig};
use rusqlite::OptionalExtension;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::time::{sleep, timeout};
use tokio_rustls::TlsAcceptor;

use crate::app::App;
use crate::bandwidth::{Pace, Paced};
use crate::{Error, tls};

const HANDSHAKE: Duration = Duration::from_secs(10);
/// Connections still in their handshake, at most.
const HANDSHAKES: usize = 256;
/// The first byte of a TLS connection: a handshake record.
const TLS_HANDSHAKE: u8 = 0x16;

pub struct Reachability {
    pub state: Reach,
    /// The name the relay gave.
    pub relay_host: Option<String>,
}

impl Default for Reachability {
    fn default() -> Self {
        Self {
            state: Reach::LocalOnly(Ack {}),
            relay_host: None,
        }
    }
}

pub(crate) fn set(app: &App, state: Reach) {
    app.reach
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .state = state;
}

pub fn state(app: &App) -> Reach {
    app.reach
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .state
        .clone()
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
        .relay_host
        .clone();
    let mut addresses: Vec<String> = domain
        .into_iter()
        .chain(relay.map(|host| format!("https://{host}")))
        .collect();
    if addresses.is_empty() {
        addresses.push(format!("http://localhost:{port}"));
    }
    addresses
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

type Io = Box<dyn Stream>;
type Sender = mpsc::Sender<(Io, SocketAddr)>;

/// What the listener and the tunnel hand to axum.
struct Incoming {
    accepted: mpsc::Receiver<(Io, SocketAddr)>,
    local: SocketAddr,
    /// The total bandwidth cap, shared by every connection.
    cap: Arc<Pace>,
    bps: u64,
}

impl Listener for Incoming {
    type Io = Io;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Io, SocketAddr) {
        match self.accepted.recv().await {
            Some((io, address)) => (
                Box::new(Paced::new(io, self.cap.clone(), self.bps)),
                address,
            ),
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.local)
    }
}

/// Runs the handshake off the accept loop, so a slow visitor holds up nobody else.
fn hand_over(
    permit: OwnedSemaphorePermit,
    to: Sender,
    address: SocketAddr,
    handshake: impl Future<Output = io::Result<Io>> + Send + 'static,
) {
    tokio::spawn(async move {
        let _permit = permit;
        if let Ok(Ok(stream)) = timeout(HANDSHAKE, handshake).await {
            // Fails only when the server is stopping.
            let _ = to.send((stream, address)).await;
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
        hand_over(permit, to.clone(), address, async move {
            let mut first = [0];
            let plain = plain_for_all
                || (address.ip().is_loopback()
                    && tcp.peek(&mut first).await? > 0
                    && first[0] != TLS_HANDSHAKE);
            let stream: Io = if plain {
                Box::new(tcp)
            } else {
                let tls = tls.ok_or_else(|| io::Error::other("no certificate for this address"))?;
                Box::new(tls.accept(tcp).await?)
            };
            Ok::<_, io::Error>(stream)
        });
    }
}

/// The label asked of the relay is the first org's slug, so this waits for an org.
async fn relay_name(app: &App) -> String {
    loop {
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
        match slug {
            Ok(Some(slug)) => return slug,
            Ok(None) => {}
            Err(error) => log::warn!("relay name: {error}"),
        }
        sleep(Duration::from_secs(5)).await;
    }
}

async fn tunnel(app: Arc<App>, relay: String, slots: Arc<Semaphore>, to: Sender) {
    let name = relay_name(&app).await;
    let client = Client::connect(TunnelConfig {
        relay,
        server_key: app.key.signing_key().clone(),
        name,
    });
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
                    Status::Connecting => set(&app, Reach::Connecting(Ack {})),
                    Status::Problem { message } => set(&app, Reach::Problem(message)),
                    Status::Online { host } => {
                        if tls.is_none() {
                            match tls::acceptor(&app, Some(&host)) {
                                Ok(acceptor) => tls = acceptor,
                                Err(error) => return set(&app, Reach::Problem(error.to_string())),
                            }
                        }
                        let mut reach = app.reach.write().unwrap_or_else(PoisonError::into_inner);
                        *reach = Reachability { state: Reach::Online(Ack {}), relay_host: Some(host) };
                    }
                }
            }
            accepted = client.accept() => {
                let Ok((stream, mut address)) = accepted else { return };
                // The relay reports the visitor's address; it must never pass for this computer.
                if address.ip().is_loopback() {
                    address.set_ip(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
                }
                let (Some(tls), Ok(permit)) = (tls.clone(), Arc::clone(&slots).try_acquire_owned()) else { continue };
                hand_over(permit, to.clone(), address, async move {
                    let stream: Io = Box::new(tls.accept(stream).await?);
                    Ok::<_, io::Error>(stream)
                });
            }
        }
    }
}

/// Serves `router` on the configured address and, when set, through the relay.
pub async fn serve(app: Arc<App>, router: Router<()>) -> Result<(), Error> {
    let listener = TcpListener::bind(&app.cfg.listen).await?;
    let local = listener.local_addr()?;
    let tls = tls::acceptor(&app, app.cfg.domain.as_deref())?;
    match (&app.cfg.domain, &app.cfg.certificate) {
        (Some(_), Some(Certificate::Automatic(_))) => set(&app, Reach::Connecting(Ack {})),
        (Some(_), _) => set(&app, Reach::Online(Ack {})),
        (None, _) => {}
    }
    let (to, accepted) = mpsc::channel(64);
    let slots = Arc::new(Semaphore::new(HANDSHAKES));
    let plain_for_all = app.cfg.certificate.is_none() && app.cfg.plain_http_for_others;
    tokio::spawn(listen(
        listener,
        tls,
        plain_for_all,
        Arc::clone(&slots),
        to.clone(),
    ));
    if let Some(relay) = app.cfg.relay.clone() {
        tokio::spawn(tunnel(Arc::clone(&app), relay, slots, to));
    }
    log::info!("listening on {local}");
    // `tap_io` is what lets a listener of our own carry the visitor's address into `ConnectInfo`.
    let incoming = Incoming {
        accepted,
        local,
        cap: Arc::default(),
        bps: app.cfg.bandwidth_bps,
    }
    .tap_io(|_| {});
    axum::serve(
        incoming,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}
