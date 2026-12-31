//! QUIC from apps, on the UDP port with the TCP port's number. Every stream goes where a TCP connection goes, so what
//! holds for one holds for the other: routes, limits, the bandwidth cap, the counting.
//!
//! A connection: Handshaking (a slot of its own) -> Open -> (no stream for a while | the app left) gone,
//! or (the server stops) Draining: no new streams, what is under way arrives -> gone.
//! Its address may change on the way: whoever judges one asks for the current one.

use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use oniontato_protocol::QUIC_ALPN;
use oniontato_tunnel::{LAST_WORDS, mux};
use quinn::udp::{RecvMeta, Transmit};
use quinn::{AsyncUdpSocket, Runtime as _, TokioRuntime, UdpPoller};
use rusqlite::params;
use rustls::ServerConfig;
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::Error;
use crate::app::{App, asked_to_stop, random};
use crate::reach::{self, HANDSHAKE, HANDSHAKES, Peer, Sender};
use crate::stats::{self, Metered, Tag};
use crate::tls;

/// Connections at once, from all addresses together.
const CONNECTIONS: usize = 1024;
/// Requests one app has under way at once: its socket and the files it moves.
const STREAMS: u32 = 16;
/// A connection with no stream for this long is closed.
const UNUSED: Duration = Duration::from_secs(10);
/// How long silence may last. The app keeps a connection it wants alive.
const SILENCE: Duration = Duration::from_secs(30);
/// What one stream and one connection may send before the server has read it: a chunk of a file whole, and several on
/// the way at once.
const STREAM_WINDOW: u32 = 2 * 1024 * 1024;
const WINDOW: u32 = 16 * 1024 * 1024;

/// The UDP socket, deaf to whoever may not connect: they are not answered at all, not even to say what they got wrong.
struct Gate {
    socket: Arc<dyn AsyncUdpSocket>,
    app: Arc<App>,
}

impl std::fmt::Debug for Gate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Gate")
    }
}

impl AsyncUdpSocket for Gate {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        Arc::clone(&self.socket).create_io_poller()
    }

    fn try_send(&self, transmit: &Transmit) -> io::Result<()> {
        self.socket.try_send(transmit)
    }

    fn poll_recv(
        &self,
        cx: &mut Context,
        bufs: &mut [io::IoSliceMut<'_>],
        meta: &mut [RecvMeta],
    ) -> Poll<io::Result<usize>> {
        let read = ready!(self.socket.poll_recv(cx, bufs, meta))?;
        let direct = reach::direct(&self.app);
        for datagrams in meta.iter_mut().take(read) {
            if !reach::may_use_tls(&self.app.cfg, direct, datagrams.addr.ip()) {
                datagrams.len = 0;
            }
        }
        Poll::Ready(Ok(read))
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    fn max_transmit_segments(&self) -> usize {
        self.socket.max_transmit_segments()
    }

    fn max_receive_segments(&self) -> usize {
        self.socket.max_receive_segments()
    }

    fn may_fragment(&self) -> bool {
        self.socket.may_fragment()
    }
}

/// What both ends of an app's connection are allowed, from this end.
fn transport() -> Arc<quinn::TransportConfig> {
    let mut transport = mux::transport(SILENCE, STREAMS);
    transport
        .stream_receive_window(STREAM_WINDOW.into())
        .receive_window(WINDOW.into());
    Arc::new(transport)
}

/// The server's TLS as QUIC takes it. No early data and no tickets, as over TCP.
fn crypto(mut tls: ServerConfig) -> Option<quinn::ServerConfig> {
    tls.alpn_protocols = vec![QUIC_ALPN.to_vec()];
    let crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls).ok()?;
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(crypto));
    config
        .transport_config(transport())
        .max_incoming(2 * HANDSHAKES);
    Some(config)
}

async fn reset_secret(app: &App) -> Result<[u8; 32], Error> {
    let drawn: [u8; 32] = random()?;
    app.db
        .write(move |c| {
            c.execute(
                "INSERT OR IGNORE INTO secret (one, value) VALUES (1, ?1)",
                params![drawn],
            )?;
            Ok(c.query_row("SELECT value FROM secret", [], |row| row.get(0))?)
        })
        .await
}

/// The endpoint on `udp`, serving under `tls`.
pub(crate) async fn endpoint(
    app: &Arc<App>,
    udp: UdpSocket,
    tls: &ServerConfig,
) -> Result<quinn::Endpoint, Error> {
    let config =
        crypto(tls.clone()).ok_or_else(|| Error::internal("this system can't serve QUIC"))?;
    let gate = Gate {
        socket: TokioRuntime.wrap_udp_socket(udp)?,
        app: Arc::clone(app),
    };
    Ok(quinn::Endpoint::new_with_abstract_socket(
        mux::endpoint_config(&reset_secret(app).await?),
        Some(config),
        Arc::new(gate),
        Arc::new(TokioRuntime),
    )?)
}

/// Takes connections until `closing` is dropped, which is once nothing is left to say on any.
pub(crate) async fn run(
    app: Arc<App>,
    endpoint: quinn::Endpoint,
    tls: Arc<ServerConfig>,
    to: Sender,
    mut closing: oneshot::Receiver<()>,
) {
    let handshakes = Arc::new(Semaphore::new(HANDSHAKES));
    let open = Arc::new(Semaphore::new(CONNECTIONS));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            _ = &mut closing => break,
            Some(incoming) = endpoint.accept() => {
                if *app.stopping.borrow() {
                    incoming.ignore();
                    continue;
                }
                let Some((incoming, slot)) = mux::admit(incoming, &handshakes, HANDSHAKES) else {
                    continue;
                };
                let Ok(one) = Arc::clone(&open).try_acquire_owned() else {
                    incoming.ignore();
                    continue;
                };
                let (app, tls, to) = (Arc::clone(&app), Arc::clone(&tls), to.clone());
                connections.spawn(async move {
                    let _one = one;
                    let address = incoming.remote_address().ip();
                    let Ok(_held) = app.limits.connect_quic(address) else {
                        return incoming.ignore();
                    };
                    let (tls, served) = tls::noting(&tls);
                    let Some(config) = crypto(tls) else { return };
                    let Ok(accepting) = incoming.accept_with(Arc::new(config)) else {
                        return;
                    };
                    let Ok(Ok(connection)) = timeout(HANDSHAKE, accepting).await else {
                        return;
                    };
                    drop(slot);
                    let certificate = served.get().copied().unwrap_or_default();
                    carry(&app, connection, certificate, &to).await;
                });
            }
            Some(_) = connections.join_next() => {}
        }
    }
    // Each has drained by now, or is about to.
    let _ = timeout(LAST_WORDS, async {
        while connections.join_next().await.is_some() {}
    })
    .await;
    endpoint.close(0_u8.into(), b"stopping");
    let _ = timeout(LAST_WORDS, endpoint.wait_idle()).await;
}

/// One connection's streams, each handed on as a TCP connection is.
async fn carry(
    app: &Arc<App>,
    connection: quinn::Connection,
    certificate: tls::CertHash,
    to: &Sender,
) {
    // Held by every stream that is out.
    let (out, mut back) = mpsc::channel::<()>(1);
    let mut stopping = app.stopping.subscribe();
    loop {
        let stream = tokio::select! {
            () = asked_to_stop(&mut stopping) => break,
            stream = timeout(UNUSED, connection.accept_bi()) => stream,
        };
        let stream = match stream {
            Ok(Ok(stream)) => stream,
            Ok(Err(_)) => return,
            // Only this task's own is left: nothing is under way.
            Err(_) if out.strong_count() == 1 => {
                return connection.close(0_u8.into(), b"unused");
            }
            Err(_) => continue,
        };
        let tag = Tag::new(stats::Way::Direct);
        let stream = mux::quic_stream(stream, Some(out.clone()));
        let stream = Metered::new(stream, Arc::clone(&app.stats.traffic), tag.clone());
        let peer = Peer {
            tag,
            address: connection.remote_address(),
            certificate,
            relayed: false,
            quic: Some(connection.clone()),
        };
        // Fails only when the server is past listening.
        if to.send((Box::new(stream), peer)).await.is_err() {
            break;
        }
    }
    drop(out);
    let _ = timeout(LAST_WORDS, back.recv()).await;
}
