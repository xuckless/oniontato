//! The connection a home server keeps open to a relay.
//!
//! [`Client::connect`] dials out, claims `<name>.<relay domain>` with the server's key and then hands every public
//! connection to [`Client::accept`]. The bytes are exactly what the visitor sent: the home server does its own TLS, so
//! the relay never holds a key that could read them. A lost connection is dialled again by itself.

pub mod certs;
pub mod mux;
pub mod wire;

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

pub use oniontato_protocol::sign::Keys;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout};
use tokio_rustls::TlsConnector;
use tokio_util::sync::{CancellationToken, DropGuard};

pub use wire::Refusal;

/// Which relay to use, and as whom.
#[derive(Clone)]
pub struct TunnelConfig {
    /// The relay's origin: `https://relay.example.org`, with `:port` when it isn't 443.
    pub relay: String,
    /// The server's identity key. The name stays bound to it.
    pub server_key: Keys,
    /// The wanted label: `<name>.<relay domain>`.
    pub name: String,
}

impl std::fmt::Debug for TunnelConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TunnelConfig")
            .field("relay", &self.relay)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Everything that only tests and unusual setups change.
#[derive(Clone, Debug)]
pub struct Options {
    /// Trusted roots for the relay's certificate. `None`: the system's.
    pub roots: Option<Arc<RootCertStore>>,
    /// Dial this instead of resolving the relay's host name, which is still the one verified.
    pub dial: Option<SocketAddr>,
    /// The first wait before dialling again; it doubles up to `max_backoff`.
    pub min_backoff: Duration,
    pub max_backoff: Duration,
    /// The wait after the relay refused the name.
    pub refused_backoff: Duration,
    /// How often to ping. The connection counts as lost after three unanswered intervals.
    pub heartbeat: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            roots: None,
            dial: None,
            min_backoff: Duration::from_secs(1),
            max_backoff: Duration::from_secs(30),
            refused_backoff: Duration::from_secs(300),
            heartbeat: Duration::from_secs(20),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Connecting,
    /// Visitors reach this server at `https://<host>`.
    /// The relay's port is the visitors' port too.
    Online {
        host: String,
        port: u16,
    },
    /// The connection failed, with the cause in plain words. The name stays this server's; the client keeps trying.
    Problem {
        message: String,
    },
    /// The relay will not give this server the name. The client asks again, rarely.
    Refused {
        message: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Config(&'static str),
    #[error("can't reach the relay: {0}")]
    Io(#[from] io::Error),
    #[error("secure connection to the relay failed: {0}")]
    Tls(#[from] rustls::Error),
    #[error("{}", wire::explain(*.0))]
    Refused(Refusal),
    #[error("the relay stopped answering")]
    Lost,
    #[error("the tunnel is closed")]
    Closed,
}

pub type Result<T> = std::result::Result<T, Error>;

/// A visitor's connection, carried through the relay.
#[derive(Debug)]
pub struct TunnelStream(mux::MuxStream);

impl AsyncRead for TunnelStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl AsyncWrite for TunnelStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

type Accepted = (TunnelStream, SocketAddr);

/// A tunnel that stays up. Dropping it closes it.
#[derive(Debug)]
pub struct Client {
    incoming: Mutex<mpsc::Receiver<Accepted>>,
    status: watch::Receiver<Status>,
    _stop: DropGuard,
}

impl Client {
    /// Starts dialling in the background. Must be called inside a Tokio runtime. A bad configuration shows in
    /// [`Client::status`] and makes [`Client::accept`] fail.
    pub fn connect(config: TunnelConfig) -> Self {
        Self::connect_with(config, Options::default())
    }

    pub fn connect_with(config: TunnelConfig, options: Options) -> Self {
        let (incoming_tx, incoming_rx) = mpsc::channel(128);
        let (status_tx, status_rx) = watch::channel(Status::Connecting);
        let stop = CancellationToken::new();
        let stopped = stop.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = stopped.cancelled() => {}
                () = run(config, options, incoming_tx, status_tx) => {}
            }
        });
        Self {
            incoming: Mutex::new(incoming_rx),
            status: status_rx,
            _stop: stop.drop_guard(),
        }
    }

    /// The next visitor and their address. Waits across reconnects.
    pub async fn accept(&self) -> Result<(TunnelStream, SocketAddr)> {
        self.incoming.lock().await.recv().await.ok_or(Error::Closed)
    }

    pub fn status(&self) -> Status {
        self.status.borrow().clone()
    }

    /// For showing changes as they happen.
    pub fn status_changes(&self) -> watch::Receiver<Status> {
        self.status.clone()
    }
}

struct Relay {
    host: String,
    port: u16,
    name: ServerName<'static>,
}

fn parse_relay(origin: &str) -> Result<Relay> {
    const BAD: Error = Error::Config("the relay address must look like https://relay.example.org");
    let rest = origin.trim();
    let rest = rest
        .strip_prefix("https://")
        .unwrap_or(rest)
        .trim_end_matches('/');
    if rest.contains(['/', '@', '?', '#']) {
        return Err(BAD);
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((host, port)) if !port.contains(']') => (host, port.parse().map_err(|_| BAD)?),
        _ => (rest, 443),
    };
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let name = ServerName::try_from(host.clone()).map_err(|_| BAD)?;
    Ok(Relay { host, port, name })
}

async fn run(
    config: TunnelConfig,
    options: Options,
    incoming: mpsc::Sender<Accepted>,
    status: watch::Sender<Status>,
) {
    let problem = |error: &Error| {
        let message = error.to_string();
        status.send_replace(match error {
            Error::Refused(_) => Status::Refused { message },
            _ => Status::Problem { message },
        });
    };
    let prepared = parse_relay(&config.relay).and_then(|relay| {
        let roots = options.roots.clone().unwrap_or_else(|| {
            let mut roots = RootCertStore::empty();
            roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
            Arc::new(roots)
        });
        let mut tls = ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
        tls.alpn_protocols = vec![wire::ALPN.to_vec()];
        Ok((relay, Arc::new(tls)))
    });
    let (relay, tls) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => return problem(&error),
    };

    let mut backoff = options.min_backoff;
    while !incoming.is_closed() {
        let started = Instant::now();
        let Err(error) = connected(&config, &options, &relay, &tls, &incoming, &status).await;
        log::info!("tunnel down: {error}");
        problem(&error);
        // A connection that lasted a while starts the backoff over.
        if started.elapsed() > options.max_backoff {
            backoff = options.min_backoff;
        }
        let wait = match error {
            Error::Refused(
                Refusal::NameTaken | Refusal::Revoked | Refusal::BadName | Refusal::Version,
            ) => options.refused_backoff,
            _ => backoff,
        };
        tokio::time::sleep(jitter(wait)).await;
        backoff = (backoff * 2).min(options.max_backoff);
    }
}

/// Between half and all of `wait`, so many servers don't return in step.
fn jitter(wait: Duration) -> Duration {
    let mut byte = [0];
    // Without randomness the wait is just not spread.
    if getrandom::getrandom(&mut byte).is_err() {
        return wait;
    }
    wait / 2 + wait / 2 * u32::from(byte[0]) / 255
}

/// One connection to the relay, until it fails.
async fn connected(
    config: &TunnelConfig,
    options: &Options,
    relay: &Relay,
    tls: &Arc<ClientConfig>,
    incoming: &mpsc::Sender<Accepted>,
    status: &watch::Sender<Status>,
) -> Result<std::convert::Infallible> {
    let dead = options.heartbeat * 3;
    let (stream, host) = timeout(dead, register(config, options, relay, tls))
        .await
        .map_err(|_| Error::Lost)??;

    let (opener, mut inbound, driver) =
        mux::start(stream, yamux::Config::default(), yamux::Mode::Client);
    // Holds the driver and the header readers; dropping it closes the connection.
    let mut tasks = JoinSet::new();
    let (lost_tx, mut lost_rx) = mpsc::channel::<()>(1);
    tasks.spawn(async move {
        driver.await;
        let _ = lost_tx.send(()).await;
    });

    let mut control = opener.open().await.map_err(|_| Error::Lost)?;
    control.write_all(&[wire::PING]).await?;
    let (mut control_read, mut control_write) = tokio::io::split(control);
    let mut ping = tokio::time::interval_at(Instant::now() + options.heartbeat, options.heartbeat);
    let mut deadline = Instant::now() + dead;
    let mut byte = [0];
    loop {
        tokio::select! {
            _ = lost_rx.recv() => return Err(Error::Lost),
            () = tokio::time::sleep_until(deadline) => return Err(Error::Lost),
            _ = ping.tick() => {
                timeout(options.heartbeat, control_write.write_all(&[wire::PING])).await.map_err(|_| Error::Lost)??;
            }
            // Reading one byte is cancel safe.
            read = control_read.read(&mut byte) => match (read?, byte[0]) {
                (0, _) => return Err(Error::Lost),
                (_, wire::REVOKED) => return Err(Error::Refused(Refusal::Revoked)),
                _ => {
                    deadline = Instant::now() + dead;
                    // The relay answers a ping only once it sends visitors this way: now the name is reachable.
                    status.send_if_modified(|status| {
                        let new = !matches!(status, Status::Online { .. });
                        if new {
                            *status = Status::Online { host: host.clone(), port: relay.port };
                        }
                        new
                    });
                }
            },
            Some(mut stream) = inbound.next() => {
                let incoming = incoming.clone();
                tasks.spawn(async move {
                    if let Ok(Ok(peer)) = timeout(dead, wire::read_peer(&mut stream)).await {
                        // A full queue means the server isn't keeping up; the visitor is turned away.
                        let _ = incoming.try_send((TunnelStream(stream), peer));
                    }
                });
            }
            // Keeps finished readers from piling up.
            Some(_) = tasks.join_next() => {}
        }
    }
}

async fn register(
    config: &TunnelConfig,
    options: &Options,
    relay: &Relay,
    tls: &Arc<ClientConfig>,
) -> Result<(tokio_rustls::client::TlsStream<TcpStream>, String)> {
    let tcp = match options.dial {
        Some(address) => TcpStream::connect(address).await?,
        None => TcpStream::connect((relay.host.as_str(), relay.port)).await?,
    };
    tcp.set_nodelay(true)?;
    let mut stream = TlsConnector::from(Arc::clone(tls))
        .connect(relay.name.clone(), tcp)
        .await?;
    let exported =
        stream
            .get_ref()
            .1
            .export_keying_material([0u8; 32], wire::EXPORTER_LABEL, None)?;
    let register = wire::register(&config.server_key, &config.name, &exported)
        .ok_or(Error::Config("the server key could not sign"))?;
    wire::write_message(&mut stream, &register).await?;
    match wire::read_message::<wire::TunnelAnswer>(&mut stream)
        .await?
        .result
    {
        Some(wire::Answered::Host(host)) => Ok((stream, host)),
        Some(wire::Answered::Refusal(reason)) => Err(Error::Refused(
            Refusal::try_from(reason).unwrap_or(Refusal::Unspecified),
        )),
        None => Err(Error::Lost),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_origins() -> Result<()> {
        for (origin, host, port) in [
            ("https://relay.example.org", "relay.example.org", 443),
            ("https://relay.example.org:8443/", "relay.example.org", 8443),
            ("relay.test:9", "relay.test", 9),
            ("https://[::1]:7000", "::1", 7000),
        ] {
            let relay = parse_relay(origin)?;
            assert_eq!((relay.host.as_str(), relay.port), (host, port), "{origin}");
        }
        for bad in [
            "",
            "https://",
            "https://a/b",
            "https://user@host",
            "host:notaport",
        ] {
            assert!(parse_relay(bad).is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn jitter_stays_in_range() {
        let wait = Duration::from_secs(10);
        for _ in 0..100 {
            let waited = jitter(wait);
            assert!(waited >= wait / 2 && waited <= wait);
        }
    }

    #[tokio::test]
    async fn a_bad_address_is_reported() {
        let client = Client::connect(TunnelConfig {
            relay: "https://not a host".into(),
            server_key: Keys::from_seed(&[1; 64]).unwrap(),
            name: "potato".into(),
        });
        assert!(matches!(client.accept().await, Err(Error::Closed)));
        assert!(matches!(client.status(), Status::Problem { .. }));
    }
}
