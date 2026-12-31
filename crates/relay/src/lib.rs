//! The relay: one TLS port for everything, told apart by the server name in the `ClientHello`.
//!
//! The relay's own domain is a home server registering a tunnel (see [`oniontato_tunnel::wire`]). `<name>.<domain>` is a
//! visitor: their bytes, the `ClientHello` included, go down that name's tunnel unread.

mod names;

use std::collections::HashMap;
use std::io::{self, Cursor};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub use names::Names;
use oniontato_tunnel::mux::{self, Opener};
use oniontato_tunnel::wire::{self, Refusal};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::Acceptor;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::{CancellationToken, DropGuard};

/// For the `ClientHello`, and again for a registration.
const HANDSHAKE: Duration = Duration::from_secs(10);
/// A tunnel that hasn't pinged for this long is gone.
const SILENT: Duration = Duration::from_secs(90);
const MINUTE: Duration = Duration::from_secs(60);
const DAY: Duration = Duration::from_secs(86_400);

#[derive(Clone, Debug, clap::Args)]
pub struct Limits {
    /// Home servers connected at once.
    #[arg(long, default_value_t = 1000)]
    pub max_tunnels: usize,
    /// TCP connections of any kind at once.
    #[arg(long, default_value_t = 10_000)]
    pub max_connections: usize,
    /// Visitors of one name at once.
    #[arg(long, default_value_t = 256)]
    pub name_connections: usize,
    /// New visitors of one name in a minute.
    #[arg(long, default_value_t = 600)]
    pub name_rate: u64,
    /// Bytes of one name in a day, both directions together.
    #[arg(long, default_value_t = 20_000_000_000)]
    pub name_daily_bytes: u64,
}

/// A count that starts over every period.
struct Window {
    since: Instant,
    used: u64,
}

impl Window {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            used: 0,
        }
    }

    /// Takes `amount` if it still fits under `limit`.
    fn take(&mut self, amount: u64, limit: u64, period: Duration) -> bool {
        if self.since.elapsed() >= period {
            *self = Self::new();
        }
        let fits = self.used.saturating_add(amount) <= limit;
        if fits {
            self.used += amount;
        }
        fits
    }
}

struct Session {
    id: u64,
    opener: Opener,
    /// Dropping the session closes its connection.
    _stop: DropGuard,
}

#[derive(Default)]
enum Link {
    #[default]
    Offline,
    Online(Session),
}

enum LinkEvent {
    Registered(Session),
    Closed(u64),
}

impl Link {
    fn on(self, event: LinkEvent) -> Self {
        match (self, event) {
            // The newest registration wins: the home server may have reconnected before the old link timed out.
            (_, LinkEvent::Registered(session)) => Self::Online(session),
            (Self::Online(session), LinkEvent::Closed(id)) if session.id == id => Self::Offline,
            (link, LinkEvent::Closed(_)) => link,
        }
    }
}

/// What the relay holds for a name since it started. Usage outlives reconnects.
struct Tunnel {
    link: Link,
    slots: Arc<Semaphore>,
    rate: Window,
    traffic: Window,
}

pub struct Relay {
    domain: String,
    tls: TlsAcceptor,
    names: Names,
    limits: Limits,
    tunnels: Mutex<HashMap<String, Tunnel>>,
    sessions: AtomicU64,
}

impl Relay {
    /// `chain` and `key` are the certificate of `domain` itself.
    pub fn new(
        domain: &str,
        chain: Vec<CertificateDer<'static>>,
        key: PrivateKeyDer<'static>,
        names: Names,
        limits: Limits,
    ) -> Result<Arc<Self>, rustls::Error> {
        let mut tls = ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(chain, key)?;
        tls.alpn_protocols = vec![wire::ALPN.to_vec()];
        Ok(Arc::new(Self {
            domain: domain.to_ascii_lowercase(),
            tls: TlsAcceptor::from(Arc::new(tls)),
            names,
            limits,
            tunnels: Mutex::default(),
            sessions: AtomicU64::new(0),
        }))
    }

    pub async fn serve(self: Arc<Self>, listener: TcpListener) {
        let slots = Arc::new(Semaphore::new(self.limits.max_connections));
        // The semaphore is never closed, so this only ends with the task.
        while let Ok(slot) = Arc::clone(&slots).acquire_owned().await {
            match listener.accept().await {
                Ok((tcp, peer)) => {
                    let relay = Arc::clone(&self);
                    tokio::spawn(async move {
                        let _slot = slot;
                        if let Err(error) = relay.handle(tcp, peer).await {
                            log::debug!("connection ended: {error}");
                        }
                    });
                }
                Err(error) => {
                    // Usually out of file descriptors: give connections time to close.
                    log::warn!("accept failed: {error}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }

    async fn handle(&self, mut tcp: TcpStream, peer: SocketAddr) -> anyhow::Result<()> {
        tcp.set_nodelay(true)?;
        let (server_name, seen) = timeout(HANDSHAKE, async {
            let mut acceptor = Acceptor::default();
            let mut seen = Vec::new();
            let mut chunk = [0; 4096];
            loop {
                let read = tcp.read(&mut chunk).await?;
                anyhow::ensure!(read > 0, "closed before the ClientHello");
                seen.extend_from_slice(&chunk[..read]);
                let mut rest = &chunk[..read];
                while !rest.is_empty() {
                    acceptor.read_tls(&mut rest)?;
                    if let Some(accepted) = acceptor.accept().map_err(|(error, _)| error)? {
                        let name = accepted
                            .client_hello()
                            .server_name()
                            .map(str::to_ascii_lowercase);
                        return Ok((name.unwrap_or_default(), seen));
                    }
                }
            }
        })
        .await??;

        // What was read to find the name is replayed to whoever handles the connection.
        let (read, write) = tcp.into_split();
        let io = tokio::io::join(Cursor::new(seen).chain(read), write);
        if server_name == self.domain {
            return self.tunnel(io).await;
        }
        match server_name
            .strip_suffix(&self.domain)
            .and_then(|rest| rest.strip_suffix('.'))
        {
            Some(name) => self.visitor(name, io, peer).await,
            None => Ok(()),
        }
    }

    /// A home server's connection, from registration until it is lost, replaced or revoked.
    async fn tunnel<T>(&self, io: T) -> anyhow::Result<()>
    where
        T: AsyncRead + AsyncWrite + Unpin + Send,
    {
        let (mut stream, register) = timeout(HANDSHAKE, async {
            let mut stream = self.tls.accept(io).await?;
            let register: wire::Register = wire::read_message(&mut stream).await?;
            io::Result::Ok((stream, register))
        })
        .await??;
        let exported =
            stream
                .get_ref()
                .1
                .export_keying_material([0u8; 32], wire::EXPORTER_LABEL, None)?;
        let name = register.name.as_str();
        let refusal = if register.version != wire::VERSION {
            Some(Refusal::Version)
        } else if !register.verify(&exported) {
            Some(Refusal::BadSignature)
        } else if !(2..=32).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || name.starts_with('-')
            || name.ends_with('-')
        {
            Some(Refusal::BadName)
        } else if self
            .tunnels()
            .iter()
            .filter(|(other, t)| *other != name && matches!(t.link, Link::Online(_)))
            .count()
            >= self.limits.max_tunnels
        {
            Some(Refusal::Limit)
        } else {
            self.names.claim(name, &register.key)?
        };
        let answer = match refusal {
            Some(reason) => wire::Answer::Refused { reason },
            None => wire::Answer::Accepted {
                host: format!("{name}.{}", self.domain),
            },
        };
        timeout(HANDSHAKE, wire::write_message(&mut stream, &answer)).await??;
        if refusal.is_some() {
            stream.shutdown().await?;
            return Ok(());
        }

        let (opener, mut inbound, driver) =
            mux::start(stream, yamux::Config::default(), yamux::Mode::Server);
        let stop = CancellationToken::new();
        let id = self.sessions.fetch_add(1, Ordering::Relaxed);
        self.link(
            name,
            LinkEvent::Registered(Session {
                id,
                opener,
                _stop: stop.clone().drop_guard(),
            }),
        );
        log::info!("{name} is online");
        let control = async {
            let Ok(Some(mut control)) = timeout(SILENT, inbound.next()).await else {
                return;
            };
            let mut byte = [0];
            while let Ok(Ok(1)) = timeout(SILENT, control.read(&mut byte)).await {
                // Every ping rechecks the name, so the operator's revocation reaches a running tunnel.
                let reply = match self.names.claim(name, &register.key) {
                    Ok(Some(_)) => wire::REVOKED,
                    Ok(None) => wire::PONG,
                    Err(error) => {
                        log::error!("name database: {error}");
                        wire::PONG
                    }
                };
                if control.write_all(&[reply]).await.is_err() || control.flush().await.is_err() {
                    return;
                }
                if reply == wire::REVOKED {
                    // The home server hangs up once it has read this; closing first could lose it.
                    let _ = timeout(HANDSHAKE, control.read(&mut byte)).await;
                    return;
                }
            }
        };
        tokio::select! {
            () = driver => {}
            () = control => {}
            () = stop.cancelled() => {}
        }
        self.link(name, LinkEvent::Closed(id));
        log::info!("{name}: a connection closed");
        Ok(())
    }

    async fn visitor<T>(&self, name: &str, io: T, peer: SocketAddr) -> anyhow::Result<()>
    where
        T: AsyncRead + AsyncWrite + Unpin,
    {
        let (opener, _slot) = {
            let mut tunnels = self.tunnels();
            let Some(tunnel) = tunnels.get_mut(name) else {
                return Ok(());
            };
            let Link::Online(session) = &tunnel.link else {
                return Ok(());
            };
            let Ok(slot) = Arc::clone(&tunnel.slots).try_acquire_owned() else {
                return Ok(());
            };
            if !tunnel.rate.take(1, self.limits.name_rate, MINUTE) {
                return Ok(());
            }
            (session.opener.clone(), slot)
        };
        let mut stream = timeout(HANDSHAKE, opener.open()).await??;
        wire::write_peer(&mut stream, peer).await?;
        let (visitor_read, visitor_write) = tokio::io::split(io);
        let (home_read, home_write) = tokio::io::split(stream);
        tokio::try_join!(
            self.pump(name, visitor_read, home_write),
            self.pump(name, home_read, visitor_write)
        )?;
        Ok(())
    }

    /// One direction of a visitor's connection, counted against the name's traffic.
    async fn pump(
        &self,
        name: &str,
        mut from: impl AsyncRead + Unpin,
        mut to: impl AsyncWrite + Unpin,
    ) -> io::Result<()> {
        let mut buffer = vec![0; 16 * 1024];
        loop {
            let read = from.read(&mut buffer).await?;
            if read == 0 {
                return to.shutdown().await;
            }
            let allowed = self.tunnels().get_mut(name).is_some_and(|t| {
                t.traffic
                    .take(read as u64, self.limits.name_daily_bytes, DAY)
            });
            if !allowed {
                return Err(io::Error::other("the name's daily traffic is used up"));
            }
            to.write_all(&buffer[..read]).await?;
            to.flush().await?;
        }
    }

    fn link(&self, name: &str, event: LinkEvent) {
        let mut tunnels = self.tunnels();
        let tunnel = tunnels.entry(name.to_owned()).or_insert_with(|| Tunnel {
            link: Link::Offline,
            slots: Arc::new(Semaphore::new(self.limits.name_connections)),
            rate: Window::new(),
            traffic: Window::new(),
        });
        tunnel.link = std::mem::take(&mut tunnel.link).on(event);
    }

    fn tunnels(&self) -> MutexGuard<'_, HashMap<String, Tunnel>> {
        self.tunnels.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
