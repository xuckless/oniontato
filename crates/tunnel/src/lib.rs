//! The connection a home server keeps open to a relay.
//!
//! [`Client::connect`] dials out, claims `<name>.<relay domain>` with the server's key and then hands every public
//! connection to [`Client::accept`]. The bytes are exactly what the visitor sent: the home server does its own TLS, so
//! the relay never holds a key that could read them. A lost connection is dialled again by itself.
//!
//! The connection is QUIC where UDP gets through, so that one visitor's lost packet holds up no other, and else TLS
//! over TCP. Only the handshakes are raced: one of them registers.
//! Dialling -> (QUIC, or TCP after [`Options::head_start`]) Registering -> Online -> (lost) Dialling.
//! A QUIC connection that dies of silence makes the next attempt TCP alone, once.

pub mod certs;
pub mod mux;
pub mod wire;

use mux::Carrier;

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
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
use tokio::task::{JoinHandle, JoinSet};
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
    /// How long QUIC has before TCP is tried beside it. None: TCP alone.
    pub head_start: Option<Duration>,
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
            head_start: Some(Duration::from_secs(2)),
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
pub struct TunnelStream(mux::MuxStream);

impl std::fmt::Debug for TunnelStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TunnelStream")
    }
}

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

/// How long either end of a tunnel, stopping, waits for what it has sent to arrive.
pub const LAST_WORDS: Duration = Duration::from_secs(1);

/// A tunnel that stays up. Dropping it closes it.
#[derive(Debug)]
pub struct Client {
    incoming: Mutex<mpsc::Receiver<Accepted>>,
    status: watch::Receiver<Status>,
    closing: CancellationToken,
    task: JoinHandle<()>,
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
        let closing = CancellationToken::new();
        let asked = closing.clone();
        let task = tokio::spawn(async move {
            tokio::select! {
                () = stopped.cancelled() => {}
                () = run(config, options, incoming_tx, status_tx, asked) => {}
            }
        });
        Self {
            incoming: Mutex::new(incoming_rx),
            status: status_rx,
            closing,
            task,
            _stop: stop.drop_guard(),
        }
    }

    /// Closes it, once what the visitors' streams sent has arrived. Drop them first: it waits for them, shortly.
    pub async fn close(mut self) {
        self.closing.cancel();
        // Whoever was never accepted is turned away, so that nobody waits for them.
        self.incoming.get_mut().close();
        while self.incoming.get_mut().try_recv().is_ok() {}
        // An error means the task is gone already.
        let _ = (&mut self.task).await;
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
    closing: CancellationToken,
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

    let quic = match quinn::crypto::rustls::QuicClientConfig::try_from(tls.as_ref().clone()) {
        Ok(crypto) => Arc::new(crypto),
        Err(_) => return problem(&Error::Config("this system can't make a QUIC connection")),
    };
    let mut link = Link {
        config,
        options,
        relay,
        tls,
        quic,
        incoming,
        status: &status,
        closing: closing.clone(),
    };

    let mut backoff = link.options.min_backoff;
    let mut head_start = link.options.head_start;
    while !link.incoming.is_closed() && !closing.is_cancelled() {
        let started = Instant::now();
        let mut over = None;
        let Err(error) = link.connected(head_start, &mut over).await;
        if closing.is_cancelled() {
            break;
        }
        log::info!("tunnel down: {error}");
        problem(&error);
        // TCP next, once, after QUIC on which nothing came through any more: still open then, or closed by this end
        // for want of an answer, rather than ended by the relay.
        let silent = matches!(error, Error::Lost | Error::Io(_))
            && over.is_some_and(|quic| {
                use quinn::ConnectionError::{LocallyClosed, TimedOut};
                matches!(quic.close_reason(), None | Some(TimedOut | LocallyClosed))
            });
        head_start = link.options.head_start.filter(|_| !silent);
        // A connection that lasted a while starts the backoff over.
        if started.elapsed() > link.options.max_backoff {
            backoff = link.options.min_backoff;
        }
        let wait = match error {
            Error::Refused(
                Refusal::NameTaken | Refusal::Revoked | Refusal::BadName | Refusal::Version,
            ) => link.options.refused_backoff,
            _ => backoff,
        };
        tokio::select! {
            () = closing.cancelled() => {}
            () = tokio::time::sleep(jitter(wait)) => {}
        }
        backoff = (backoff * 2).min(link.options.max_backoff);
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

/// What every connection to the relay is made with.
struct Link<'a> {
    config: TunnelConfig,
    options: Options,
    relay: Relay,
    tls: Arc<ClientConfig>,
    quic: Arc<quinn::crypto::rustls::QuicClientConfig>,
    incoming: mpsc::Sender<Accepted>,
    status: &'a watch::Sender<Status>,
    closing: CancellationToken,
}

/// The connection that won, not yet registered.
struct Dialled {
    carrier: Carrier,
    /// What the server key signs, so that the registration holds on this connection alone.
    exported: [u8; 32],
    /// Of a QUIC connection, with the socket it lives on.
    quic: Option<(quinn::Endpoint, quinn::Connection)>,
}

/// Streams the relay may have open here at once: its visitors of one name, and room beyond.
const VISITORS: u32 = 1024;

impl Link<'_> {
    /// One connection to the relay, until it fails. `over` is told of a QUIC connection that was used.
    async fn connected(
        &mut self,
        head_start: Option<Duration>,
        over: &mut Option<quinn::Connection>,
    ) -> Result<std::convert::Infallible> {
        let heartbeat = self.options.heartbeat;
        let dead = heartbeat * 3;
        let patience = dead + head_start.unwrap_or_default();
        let registered = timeout(patience, async {
            let Dialled {
                mut carrier,
                exported,
                quic,
            } = self.dial(head_start).await?;
            let endpoint = quic.map(|(endpoint, connection)| {
                *over = Some(connection.clone());
                (endpoint, connection)
            });
            let host = self.register(carrier.hello(), &exported).await?;
            Ok::<_, Error>((carrier, endpoint, host))
        });
        let (carrier, endpoint, host) = tokio::select! {
            () = self.closing.cancelled() => return Err(Error::Closed),
            registered = registered => registered.map_err(|_| Error::Lost)??,
        };

        let (opener, mut inbound, driver, control) =
            carrier.streams(yamux::Config::default(), yamux::Mode::Client);
        // Holds the driver and the header readers; dropping it closes the connection.
        let mut tasks = JoinSet::new();
        let (lost_tx, mut lost_rx) = mpsc::channel::<()>(1);
        tasks.spawn(async move {
            driver.await;
            let _ = lost_tx.send(()).await;
        });

        let mut control = match control {
            Some(control) => control,
            None => opener.open().await.map_err(|_| Error::Lost)?,
        };
        control.write_all(&[wire::PING]).await?;
        let (mut control_read, mut control_write) = tokio::io::split(control);
        let mut ping = tokio::time::interval_at(Instant::now() + heartbeat, heartbeat);
        let mut deadline = Instant::now() + dead;
        let mut byte = [0];
        loop {
            tokio::select! {
                _ = lost_rx.recv() => return Err(Error::Lost),
                () = tokio::time::sleep_until(deadline) => return Err(Error::Lost),
                () = self.closing.cancelled() => {
                    let _ = timeout(LAST_WORDS, inbound.drained()).await;
                    if let Some((endpoint, connection)) = endpoint {
                        connection.close(0_u8.into(), b"stopping");
                        let _ = timeout(LAST_WORDS, endpoint.wait_idle()).await;
                    }
                    return Err(Error::Closed);
                }
                _ = ping.tick() => {
                    timeout(heartbeat, control_write.write_all(&[wire::PING])).await.map_err(|_| Error::Lost)??;
                }
                // Reading one byte is cancel safe.
                read = control_read.read(&mut byte) => match (read?, byte[0]) {
                    (0, _) => return Err(Error::Lost),
                    (_, wire::REVOKED) => return Err(Error::Refused(Refusal::Revoked)),
                    _ => {
                        deadline = Instant::now() + dead;
                        // The relay answers a ping only once it sends visitors this way: now the name is reachable.
                        self.status.send_if_modified(|status| {
                            let new = !matches!(status, Status::Online { .. });
                            if new {
                                *status = Status::Online { host: host.clone(), port: self.relay.port };
                            }
                            new
                        });
                    }
                },
                Some(mut stream) = inbound.next() => {
                    let incoming = self.incoming.clone();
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

    /// QUIC first; TCP beside it once QUIC has had its head start or has failed. The first through wins.
    async fn dial(&self, head_start: Option<Duration>) -> Result<Dialled> {
        let Some(head_start) = head_start else {
            return self.tcp().await;
        };
        let quic = self.quic();
        tokio::pin!(quic);
        match timeout(head_start, &mut quic).await {
            Ok(Ok(dialled)) => Ok(dialled),
            Ok(Err(_)) => self.tcp().await,
            Err(_) => {
                let tcp = self.tcp();
                tokio::pin!(tcp);
                // Whichever ends first and failed leaves the other, which has not ended.
                tokio::select! {
                    quic = &mut quic => match quic {
                        Ok(dialled) => Ok(dialled),
                        Err(_) => tcp.await,
                    },
                    tcp = &mut tcp => match tcp {
                        Ok(dialled) => Ok(dialled),
                        Err(error) => quic.await.map_err(|_| error),
                    },
                }
            }
        }
    }

    async fn tcp(&self) -> Result<Dialled> {
        let tcp = match self.options.dial {
            Some(address) => TcpStream::connect(address).await?,
            None => TcpStream::connect((self.relay.host.as_str(), self.relay.port)).await?,
        };
        tcp.set_nodelay(true)?;
        let stream = TlsConnector::from(Arc::clone(&self.tls))
            .connect(self.relay.name.clone(), tcp)
            .await?;
        let exported =
            stream
                .get_ref()
                .1
                .export_keying_material([0u8; 32], wire::EXPORTER_LABEL, None)?;
        Ok(Dialled {
            carrier: Carrier::Tcp(Box::new(stream)),
            exported,
            quic: None,
        })
    }

    /// The same port number as the TCP one, at the first address the name has.
    async fn quic(&self) -> Result<Dialled> {
        let relay = match self.options.dial {
            Some(address) => address,
            None => tokio::net::lookup_host((self.relay.host.as_str(), self.relay.port))
                .await?
                .next()
                .ok_or(Error::Config("the relay's name has no address"))?,
        };
        let any: IpAddr = match relay {
            SocketAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
            SocketAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
        };
        let endpoint = quinn::Endpoint::client((any, 0).into())?;
        let heartbeat = self.options.heartbeat;
        let mut transport = mux::transport(heartbeat * 3, VISITORS);
        // Home routers forget a UDP way after half a minute of quiet, some sooner.
        transport.keep_alive_interval(Some(heartbeat / 2));
        let mut config = quinn::ClientConfig::new(self.quic.clone());
        config.transport_config(Arc::new(transport));
        let connection = endpoint
            .connect_with(config, relay, &self.relay.host)
            .map_err(io::Error::other)?
            .await
            .map_err(io::Error::from)?;
        let mut exported = [0; 32];
        connection
            .export_keying_material(&mut exported, wire::EXPORTER_LABEL, &[])
            .map_err(|_| Error::Lost)?;
        let control = connection.open_bi().await.map_err(io::Error::from)?;
        Ok(Dialled {
            carrier: Carrier::Quic(connection.clone(), mux::quic_stream(control, None)),
            exported,
            quic: Some((endpoint, connection)),
        })
    }

    /// Asks for the name. The answer is the host visitors reach this server at.
    async fn register(&self, stream: &mut mux::MuxStream, exported: &[u8; 32]) -> Result<String> {
        let register = wire::register(&self.config.server_key, &self.config.name, exported)
            .ok_or(Error::Config("the server key could not sign"))?;
        wire::write_message(stream, &register).await?;
        match wire::read_message::<wire::TunnelAnswer>(stream)
            .await?
            .result
        {
            Some(wire::Answered::Host(host)) => Ok(host),
            Some(wire::Answered::Refusal(reason)) => Err(Error::Refused(
                Refusal::try_from(reason).unwrap_or(Refusal::Unspecified),
            )),
            None => Err(Error::Lost),
        }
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
