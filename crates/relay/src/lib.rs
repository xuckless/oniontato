//! The relay: one TLS port for everything, told apart by the server name in the `ClientHello`.
//!
//! The relay's own domain is a home server registering a tunnel (see [`oniontato_tunnel::wire`]). `<name>.<domain>` is a
//! visitor: their bytes, the `ClientHello` included, go down that name's tunnel unread.

mod names;

use std::collections::HashMap;
use std::io::{self, Cursor};
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub use names::Names;
use oniontato_tunnel::mux::{self, Opener};
use oniontato_tunnel::wire::{self, Refusal};
use rustls::ServerConfig;
use rustls::server::{Acceptor, ResolvesServerCert};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore};
use tokio::task::JoinSet;
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::{CancellationToken, DropGuard};

/// For the `ClientHello`, and again for a registration.
const HANDSHAKE: Duration = Duration::from_secs(10);
/// A tunnel that hasn't pinged for this long is gone.
const SILENT: Duration = Duration::from_secs(90);
const MINUTE: Duration = Duration::from_secs(60);
const DAY: Duration = Duration::from_secs(86_400);
/// The largest `ClientHello` kept, record headers included. A post-quantum one is about 2 KiB.
const MAX_HELLO: usize = 16 * 1024;
/// A name's traffic is written down this often, so a restart forgets less than this.
const SAVE_EVERY: u64 = 1024 * 1024;
/// Above this many addresses, those with nothing open are forgotten.
const ADDRESSES: usize = 100_000;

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
    /// TCP connections from one address at once. An IPv6 `/64` counts as one address.
    #[arg(long, default_value_t = 512)]
    pub address_connections: u32,
    /// Registrations from one address in a minute.
    #[arg(long, default_value_t = 30)]
    pub address_registrations: u64,
    /// New names one address may take in a day.
    #[arg(long, default_value_t = 5)]
    pub address_names: u64,
    /// Seconds a visitor's connection may carry nothing.
    #[arg(long, default_value_t = 600)]
    pub visitor_idle: u64,
}

impl Default for Limits {
    fn default() -> Self {
        #[derive(clap::Parser)]
        struct Defaults {
            #[command(flatten)]
            limits: Limits,
        }
        <Defaults as clap::Parser>::parse_from([""]).limits
    }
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

/// The bytes a name has carried on one UTC day. Kept on disk, so a restart does not start the day over.
struct Traffic {
    day: u64,
    used: u64,
    saved: u64,
}

fn today() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() / DAY.as_secs())
}

impl Traffic {
    fn read(names: &Names, name: &str, day: u64) -> Self {
        let used = names.traffic(name, day).unwrap_or_else(|error| {
            log::error!("name database: {error}");
            0
        });
        Self {
            day,
            used,
            saved: used,
        }
    }

    fn save(&mut self, names: &Names, name: &str) {
        if self.used != self.saved {
            match names.save_traffic(name, self.day, self.used) {
                Ok(()) => self.saved = self.used,
                Err(error) => log::error!("name database: {error}"),
            }
        }
    }
}

/// What the relay holds for a name since it started. Usage outlives reconnects.
struct Tunnel {
    link: Link,
    slots: Arc<Semaphore>,
    rate: Window,
    traffic: Traffic,
}

/// What one source address holds and has used.
struct Source {
    connections: u32,
    registrations: Window,
    names: Window,
}

/// An IPv6 host has a whole `/64` to pick addresses from, so the `/64` is what gets counted.
fn source(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(v6) => Ipv6Addr::from(u128::from(v6) & !u128::from(u64::MAX)).into(),
        v4 => v4,
    }
}

/// One of an address's connections, given back when dropped.
struct Held<'a> {
    relay: &'a Relay,
    address: IpAddr,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if let Some(found) = self.relay.sources().get_mut(&self.address) {
            found.connections -= 1;
        }
    }
}

pub struct Relay {
    domain: String,
    tls: TlsAcceptor,
    names: Names,
    limits: Limits,
    tunnels: Mutex<HashMap<String, Tunnel>>,
    sources: Mutex<HashMap<IpAddr, Source>>,
    sessions: AtomicU64,
}

impl Relay {
    /// `certificate` is that of `domain` itself.
    pub fn new(
        domain: &str,
        certificate: Arc<dyn ResolvesServerCert>,
        names: Names,
        limits: Limits,
    ) -> Result<Arc<Self>, rustls::Error> {
        let mut tls = ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_cert_resolver(certificate);
        tls.alpn_protocols = vec![wire::ALPN.to_vec()];
        Ok(Arc::new(Self {
            domain: domain.to_ascii_lowercase(),
            tls: TlsAcceptor::from(Arc::new(tls)),
            names,
            limits,
            tunnels: Mutex::default(),
            sources: Mutex::default(),
            sessions: AtomicU64::new(0),
        }))
    }

    pub async fn serve(self: Arc<Self>, listener: TcpListener) {
        let slots = Arc::new(Semaphore::new(self.limits.max_connections));
        // Dropping this future closes every connection with it.
        let mut connections = JoinSet::new();
        // The semaphore is never closed, so this only ends with the task.
        while let Ok(slot) = Arc::clone(&slots).acquire_owned().await {
            match listener.accept().await {
                Ok((tcp, peer)) => {
                    let relay = Arc::clone(&self);
                    while connections.try_join_next().is_some() {}
                    connections.spawn(async move {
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
        let address = source(peer.ip());
        let _held = self.hold(address)?;
        let (server_name, seen) = timeout(HANDSHAKE, async {
            let mut acceptor = Acceptor::default();
            let mut seen = Vec::new();
            let mut chunk = [0; 4096];
            loop {
                let read = tcp.read(&mut chunk).await?;
                anyhow::ensure!(read > 0, "closed before the ClientHello");
                seen.extend_from_slice(&chunk[..read]);
                anyhow::ensure!(seen.len() <= MAX_HELLO, "the ClientHello is too large");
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
            return self.tunnel(io, address).await;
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
    async fn tunnel<T>(&self, io: T, address: IpAddr) -> anyhow::Result<()>
    where
        T: AsyncRead + AsyncWrite + Unpin + Send,
    {
        let (mut stream, register) = timeout(HANDSHAKE, async {
            let mut stream = self.tls.accept(io).await?;
            let register: wire::TunnelRegister = wire::read_message(&mut stream).await?;
            io::Result::Ok((stream, register))
        })
        .await??;
        let exported =
            stream
                .get_ref()
                .1
                .export_keying_material([0u8; 32], wire::EXPORTER_LABEL, None)?;
        let name = register.name.as_str();
        let limits = &self.limits;
        // The key is proven by the signature; without it there is nothing to claim a name with.
        let verdict = if register.version != wire::VERSION {
            Err(Refusal::Version)
        } else if !self.charge(address, |from| {
            from.registrations
                .take(1, limits.address_registrations, MINUTE)
        }) {
            Err(Refusal::Limit)
        } else if let Some(key) = wire::verify(&register, &exported) {
            let online = self
                .tunnels()
                .iter()
                .filter(|(other, t)| *other != name && matches!(t.link, Link::Online(_)))
                .count();
            let refusal = if online >= limits.max_tunnels {
                Some(Refusal::Limit)
            } else {
                self.names.claim(name, &key, || {
                    self.charge(address, |from| {
                        from.names.take(1, limits.address_names, DAY)
                    })
                })?
            };
            refusal.map_or(Ok(key), Err)
        } else {
            Err(Refusal::BadSignature)
        };
        let answer = wire::TunnelAnswer {
            result: Some(match verdict {
                Ok(_) => wire::Answered::Host(format!("{name}.{}", self.domain)),
                Err(reason) => wire::Answered::Refusal(reason.into()),
            }),
        };
        timeout(HANDSHAKE, wire::write_message(&mut stream, &answer)).await??;
        let Ok(key) = verdict else {
            stream.shutdown().await?;
            return Ok(());
        };

        let (opener, mut inbound, driver) =
            mux::start(stream, self.multiplexing(), yamux::Mode::Server);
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
            // A home server has no reason to open another stream; dropping one resets it and frees what it sent.
            let extra = async { while inbound.next().await.is_some() {} };
            let pings = async {
                let mut byte = [0];
                while let Ok(Ok(1)) = timeout(SILENT, control.read(&mut byte)).await {
                    // Every ping rechecks the name, so the operator's revocation reaches a running tunnel.
                    let reply = match self.names.claim(name, &key, || true) {
                        Ok(Some(_)) => wire::REVOKED,
                        Ok(None) => wire::PONG,
                        Err(error) => {
                            log::error!("name database: {error}");
                            wire::PONG
                        }
                    };
                    if control.write_all(&[reply]).await.is_err() || control.flush().await.is_err()
                    {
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
                () = pings => {}
                () = extra => {}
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
        let moved = Notify::new();
        let idle = Duration::from_secs(self.limits.visitor_idle);
        let result = tokio::select! {
            result = async {
                tokio::try_join!(
                    self.pump(name, &moved, visitor_read, home_write),
                    self.pump(name, &moved, home_read, visitor_write)
                )
            } => result.map(drop),
            () = async { while timeout(idle, moved.notified()).await.is_ok() {} } => {
                Err(io::Error::other("idle for too long"))
            }
        };
        if let Some(tunnel) = self.tunnels().get_mut(name) {
            tunnel.traffic.save(&self.names, name);
        }
        Ok(result?)
    }

    /// One direction of a visitor's connection, counted against the name's traffic.
    async fn pump(
        &self,
        name: &str,
        moved: &Notify,
        mut from: impl AsyncRead + Unpin,
        mut to: impl AsyncWrite + Unpin,
    ) -> io::Result<()> {
        let mut buffer = vec![0; 16 * 1024];
        loop {
            let read = from.read(&mut buffer).await?;
            if read == 0 {
                return to.shutdown().await;
            }
            if !self.count(name, read as u64) {
                return Err(io::Error::other("the name's daily traffic is used up"));
            }
            moved.notify_one();
            to.write_all(&buffer[..read]).await?;
            to.flush().await?;
            moved.notify_one();
        }
    }

    /// Takes `bytes` from the name's day, if they still fit.
    fn count(&self, name: &str, bytes: u64) -> bool {
        let mut tunnels = self.tunnels();
        let Some(tunnel) = tunnels.get_mut(name) else {
            return false;
        };
        let traffic = &mut tunnel.traffic;
        let day = today();
        if traffic.day != day {
            *traffic = Traffic::read(&self.names, name, day);
        }
        let used = traffic.used.saturating_add(bytes);
        if used > self.limits.name_daily_bytes {
            traffic.save(&self.names, name);
            return false;
        }
        traffic.used = used;
        if used - traffic.saved >= SAVE_EVERY {
            traffic.save(&self.names, name);
        }
        true
    }

    /// The streams and buffers one home server can make the relay hold.
    fn multiplexing(&self) -> yamux::Config {
        // Room beyond the visitors for the control stream and for streams that are still being closed.
        let streams = self.limits.name_connections.saturating_add(16);
        let mut config = yamux::Config::default();
        config.set_max_connection_receive_window(None);
        config.set_max_num_streams(streams);
        // Each stream's first window, and a shared margin for the ones that move a lot to grow into.
        let window = streams
            .saturating_mul(yamux::DEFAULT_CREDIT as usize)
            .saturating_add(16 * 1024 * 1024);
        config.set_max_connection_receive_window(Some(window));
        config
    }

    fn hold(&self, address: IpAddr) -> anyhow::Result<Held<'_>> {
        let held = self.charge(address, |from| {
            let fits = from.connections < self.limits.address_connections;
            from.connections += u32::from(fits);
            fits
        });
        anyhow::ensure!(held, "too many connections from one address");
        Ok(Held {
            relay: self,
            address,
        })
    }

    fn charge(&self, address: IpAddr, take: impl FnOnce(&mut Source) -> bool) -> bool {
        let mut sources = self.sources();
        if sources.len() >= ADDRESSES {
            sources.retain(|_, from| from.connections > 0 || from.names.used > 0);
        }
        take(sources.entry(address).or_insert_with(|| Source {
            connections: 0,
            registrations: Window::new(),
            names: Window::new(),
        }))
    }

    fn sources(&self) -> MutexGuard<'_, HashMap<IpAddr, Source>> {
        self.sources.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn link(&self, name: &str, event: LinkEvent) {
        let mut tunnels = self.tunnels();
        let tunnel = tunnels.entry(name.to_owned()).or_insert_with(|| Tunnel {
            link: Link::Offline,
            slots: Arc::new(Semaphore::new(self.limits.name_connections)),
            rate: Window::new(),
            traffic: Traffic::read(&self.names, name, today()),
        });
        tunnel.link = std::mem::take(&mut tunnel.link).on(event);
    }

    fn tunnels(&self) -> MutexGuard<'_, HashMap<String, Tunnel>> {
        self.tunnels.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
