//! A connection that both ends can open and receive streams on: yamux over one TLS connection, run on one task, or
//! QUIC, which does so itself.

use std::future::{Future, poll_fn};
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio_util::compat::{FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};
use yamux::{Config, Connection, ConnectionError, Mode};

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// One stream of a connection, with Tokio's read and write traits.
pub type MuxStream = Box<dyn Io>;

/// What one end lets the other hold on a QUIC connection. A stream that isn't read fills its own window and no other:
/// the connection has none of its own.
const STREAM_WINDOW: u32 = 512 * 1024;

/// Both ends of a QUIC tunnel: how long silence may last, and how many streams the other side may have open at once.
pub fn transport(idle: Duration, streams: u32) -> quinn::TransportConfig {
    let mut transport = quinn::TransportConfig::default();
    transport
        // Out of range only for a silence of thousands of years: then none ends the connection.
        .max_idle_timeout(idle.try_into().ok())
        .stream_receive_window(STREAM_WINDOW.into())
        .max_concurrent_bidi_streams(streams.into())
        .max_concurrent_uni_streams(0_u8.into())
        .datagram_receive_buffer_size(None);
    transport
}

/// [`transport`] as both ends of an app's connection to its server have it. A stream may bring a chunk of a file whole
/// before it is read, and the connection several on the way at once.
pub fn app_transport(idle: Duration, streams: u32) -> quinn::TransportConfig {
    let mut transport = transport(idle, streams);
    transport
        .stream_receive_window((2 * 1024 * 1024_u32).into())
        .receive_window((16 * 1024 * 1024_u32).into());
    transport
}

/// What a QUIC endpoint that takes connections is told. `secret` is kept across restarts: with it, one that lost a
/// connection to a restart can still say so, by a stateless reset.
pub fn endpoint_config(secret: &[u8; 32]) -> quinn::EndpointConfig {
    let key = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, secret);
    let mut config = quinn::EndpointConfig::new(Arc::new(key));
    config.cid_generator(|| Box::new(Ids));
    config
}

/// Connection ids nothing is read into. The default ones are checked with a key of this run alone, so a restarted
/// server would drop what is still sent to the one before, instead of answering that it doesn't know it.
struct Ids;

/// The length of those.
const ID: usize = 8;

impl quinn::ConnectionIdGenerator for Ids {
    fn generate_cid(&mut self) -> quinn::ConnectionId {
        let mut id = [0; ID];
        // The system's randomness doesn't fail; were it to, the id would only be refused as taken.
        let _ = aws_lc_rs::rand::fill(&mut id);
        quinn::ConnectionId::new(&id)
    }

    fn cid_len(&self) -> usize {
        ID
    }

    fn cid_lifetime(&self) -> Option<Duration> {
        None
    }
}

/// A slot among `handshakes`, of which there are `most`, for this attempt; or nothing for it. Once half are taken, a
/// sender must first prove that the address it names is its own, so that made-up ones can't take the rest.
pub fn admit(
    incoming: quinn::Incoming,
    handshakes: &Arc<Semaphore>,
    most: usize,
) -> Option<(quinn::Incoming, OwnedSemaphorePermit)> {
    let crowded = handshakes.available_permits() <= most / 2;
    if crowded && !incoming.remote_address_validated() {
        // Fails only for one that has proven it already.
        let _ = incoming.retry();
        return None;
    }
    match Arc::clone(handshakes).try_acquire_owned() {
        Ok(slot) => Some((incoming, slot)),
        Err(_) => {
            incoming.ignore();
            None
        }
    }
}

/// One QUIC stream in both directions.
struct QuicStream {
    send: quinn::SendStream,
    recv: quinn::RecvStream,
    /// Held until the other side has all that was sent; see [`Inbound::drained`].
    busy: Option<mpsc::Sender<()>>,
}

impl Drop for QuicStream {
    fn drop(&mut self) {
        let Some(busy) = self.busy.take() else { return };
        // Finished already, or reset by the peer: nothing to wait for either way.
        let _ = self.send.finish();
        let delivered = self.send.stopped();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = delivered.await;
                drop(busy);
            });
        }
    }
}

impl AsyncRead for QuicStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        AsyncRead::poll_read(Pin::new(&mut self.recv), cx, buf)
    }
}

impl AsyncWrite for QuicStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        AsyncWrite::poll_write(Pin::new(&mut self.send), cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        AsyncWrite::poll_flush(Pin::new(&mut self.send), cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        AsyncWrite::poll_shutdown(Pin::new(&mut self.send), cx)
    }
}

/// The stream both directions of a QUIC stream make; `busy` when the end that drops it waits for delivery.
pub fn quic_stream(
    (send, recv): (quinn::SendStream, quinn::RecvStream),
    busy: Option<mpsc::Sender<()>>,
) -> MuxStream {
    Box::new(QuicStream { send, recv, busy })
}

type OpenRequest = oneshot::Sender<Result<yamux::Stream, ConnectionError>>;

/// Opens outbound streams on a connection that [`start`] or [`quic`] is running.
#[derive(Clone, Debug)]
pub enum Opener {
    Yamux(mpsc::Sender<OpenRequest>),
    Quic(quinn::Connection),
}

impl Opener {
    /// The peer learns of the stream with its first write.
    pub async fn open(&self) -> io::Result<MuxStream> {
        let gone = || io::Error::from(io::ErrorKind::ConnectionAborted);
        match self {
            Self::Yamux(requests) => {
                let (reply, answer) = oneshot::channel();
                requests.send(reply).await.map_err(|_| gone())?;
                let stream = answer
                    .await
                    .map_err(|_| gone())?
                    .map_err(io::Error::other)?;
                Ok(Box::new(stream.compat()))
            }
            Self::Quic(connection) => Ok(quic_stream(connection.open_bi().await?, None)),
        }
    }
}

/// Streams the peer opened.
#[derive(Debug)]
pub enum Inbound {
    /// Ones that arrive while the queue is full are reset.
    Yamux(mpsc::Receiver<yamux::Stream>),
    Quic {
        connection: quinn::Connection,
        busy: mpsc::Sender<()>,
        idle: mpsc::Receiver<()>,
    },
}

impl Inbound {
    /// `None` once the connection is gone. Safe to drop while waiting.
    pub async fn next(&mut self) -> Option<MuxStream> {
        match self {
            Self::Yamux(streams) => {
                let stream = streams.recv().await?;
                Some(Box::new(stream.compat()))
            }
            Self::Quic {
                connection, busy, ..
            } => {
                let stream = connection.accept_bi().await.ok()?;
                Some(quic_stream(stream, Some(busy.clone())))
            }
        }
    }

    /// Returns once every stream handed out has been dropped and, on QUIC, the peer has what was sent on it. A closing
    /// QUIC connection would throw the rest away.
    pub async fn drained(self) {
        if let Self::Quic { busy, mut idle, .. } = self {
            drop(busy);
            idle.recv().await;
        }
    }
}

/// Closes the QUIC connection with the future that stands for it, as dropping a yamux driver closes its own.
struct Closing(quinn::Connection);

impl Drop for Closing {
    fn drop(&mut self) {
        // Closing a connection that died would overwrite why it did.
        if self.0.close_reason().is_none() {
            self.0.close(0_u8.into(), b"");
        }
    }
}

/// [`start`] for a QUIC connection.
pub fn quic(connection: quinn::Connection) -> (Opener, Inbound, impl Future<Output = ()> + Send) {
    let (busy, idle) = mpsc::channel(1);
    let closing = Closing(connection.clone());
    let inbound = Inbound::Quic {
        connection: connection.clone(),
        busy,
        idle,
    };
    (Opener::Quic(connection), inbound, async move {
        closing.0.closed().await;
    })
}

/// The returned future does all the connection's work and ends when the connection does. Nothing moves unless it is
/// polled; dropping it closes the connection and fails every stream.
pub fn start<T>(
    io: T,
    config: Config,
    mode: Mode,
) -> (Opener, Inbound, impl Future<Output = ()> + Send)
where
    T: AsyncRead + AsyncWrite + Unpin + Send,
{
    let mut connection = Connection::new(io.compat(), config, mode);
    let (open_tx, mut open_rx) = mpsc::channel::<OpenRequest>(64);
    let (inbound_tx, inbound_rx) = mpsc::channel(256);
    let mut waiting: Option<OpenRequest> = None;
    let driver = poll_fn(move |cx| {
        loop {
            if waiting.is_none()
                && let Poll::Ready(Some(request)) = open_rx.poll_recv(cx)
            {
                waiting = Some(request);
            }
            if waiting.is_some()
                && let Poll::Ready(result) = connection.poll_new_outbound(cx)
            {
                if let Some(request) = waiting.take() {
                    // The caller may have given up; the stream is then dropped and reset.
                    let _ = request.send(result);
                }
                continue;
            }
            match connection.poll_next_inbound(cx) {
                Poll::Ready(Some(Ok(stream))) => {
                    let _ = inbound_tx.try_send(stream);
                }
                Poll::Ready(Some(Err(error))) => {
                    log::debug!("tunnel connection ended: {error}");
                    return Poll::Ready(());
                }
                Poll::Ready(None) => return Poll::Ready(()),
                Poll::Pending => return Poll::Pending,
            }
        }
    });
    (Opener::Yamux(open_tx), Inbound::Yamux(inbound_rx), driver)
}

/// What a home server registers over, and what runs afterwards.
pub enum Carrier {
    /// TLS over TCP: yamux follows the registration on the same connection.
    Tcp(MuxStream),
    /// QUIC: the stream of the registration stays the control stream.
    Quic(quinn::Connection, MuxStream),
}

/// The connection's work; see [`start`].
pub type Driver = Pin<Box<dyn Future<Output = ()> + Send>>;

impl Carrier {
    /// Where the registration is said and answered.
    pub fn hello(&mut self) -> &mut MuxStream {
        match self {
            Self::Tcp(stream) | Self::Quic(_, stream) => stream,
        }
    }

    /// The streams, once registered. The control stream is here already, or still to be made: the home server opens
    /// it, the relay takes it.
    pub fn streams(
        self,
        config: Config,
        mode: Mode,
    ) -> (Opener, Inbound, Driver, Option<MuxStream>) {
        match self {
            Self::Tcp(stream) => {
                let (opener, inbound, driver) = start(stream, config, mode);
                (opener, inbound, Box::pin(driver), None)
            }
            Self::Quic(connection, control) => {
                let (opener, inbound, driver) = quic(connection);
                (opener, inbound, Box::pin(driver), Some(control))
            }
        }
    }
}
