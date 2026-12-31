//! Runs a yamux connection on one task, so both ends can open and receive streams through channels.

use std::future::{Future, poll_fn};
use std::task::Poll;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot};
use tokio_util::compat::{Compat, FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};
use yamux::{Config, Connection, ConnectionError, Mode};

/// One stream of a connection, with Tokio's read and write traits.
pub type MuxStream = Compat<yamux::Stream>;

type OpenRequest = oneshot::Sender<Result<yamux::Stream, ConnectionError>>;

/// Opens outbound streams on a connection that [`start`] is running.
#[derive(Clone, Debug)]
pub struct Opener(mpsc::Sender<OpenRequest>);

impl Opener {
    /// The peer learns of the stream with its first write.
    pub async fn open(&self) -> Result<MuxStream, ConnectionError> {
        let (reply, answer) = oneshot::channel();
        self.0
            .send(reply)
            .await
            .map_err(|_| ConnectionError::Closed)?;
        let stream = answer.await.map_err(|_| ConnectionError::Closed)??;
        Ok(stream.compat())
    }
}

/// Streams the peer opened. Ones that arrive while the queue is full are reset.
#[derive(Debug)]
pub struct Inbound(mpsc::Receiver<yamux::Stream>);

impl Inbound {
    /// `None` once the connection is gone.
    pub async fn next(&mut self) -> Option<MuxStream> {
        self.0.recv().await.map(FuturesAsyncReadCompatExt::compat)
    }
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
    (Opener(open_tx), Inbound(inbound_rx), driver)
}
