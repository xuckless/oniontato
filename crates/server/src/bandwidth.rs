//! Speed limits: each limited stream of bytes books its time on a clock and waits for it.

use std::collections::HashMap;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::{Instant, Sleep, sleep_until};

/// The most one write of a capped connection takes, so that connections take turns.
const SLICE: usize = 16 * 1024;

/// Until when one limit is used up.
pub struct Pace(Mutex<Instant>);

impl Default for Pace {
    fn default() -> Self {
        Self(Mutex::new(Instant::now()))
    }
}

impl Pace {
    /// Books `bytes` at `bps` bits per second, after what is booked already: when they will have passed.
    pub(crate) fn book(&self, bytes: usize, bps: u64) -> Instant {
        let takes = Duration::from_secs_f64(bytes as f64 * 8.0 / bps as f64);
        let mut until = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *until = (*until).max(Instant::now()) + takes;
        *until
    }
}

/// A member, and the setting that limits them.
type Limit = ([u8; 16], &'static str);

/// One clock for each member and direction.
#[derive(Default)]
pub(crate) struct Pacer(Mutex<HashMap<Limit, Arc<Pace>>>);

impl Pacer {
    /// Waits for `bytes` of one member at `bps`; 0 means no limit.
    pub(crate) async fn wait(&self, user: [u8; 16], key: &'static str, bytes: usize, bps: u64) {
        if bps == 0 {
            return;
        }
        let pace = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry((user, key))
            .or_default()
            .clone();
        sleep_until(pace.book(bytes, bps)).await;
    }
}

type Wait = Option<Pin<Box<Sleep>>>;

/// A connection under the server's total cap: after moving bytes it waits for their time before moving more.
pub(crate) struct Paced<S> {
    inner: S,
    pace: Arc<Pace>,
    bps: u64,
    read: Wait,
    write: Wait,
}

impl<S> Paced<S> {
    /// `bps` 0 means no limit.
    pub(crate) fn new(inner: S, pace: Arc<Pace>, bps: u64) -> Self {
        Self {
            inner,
            pace,
            bps,
            read: None,
            write: None,
        }
    }
}

fn waited(wait: &mut Wait, cx: &mut Context<'_>) -> Poll<()> {
    if let Some(sleep) = wait {
        ready!(sleep.as_mut().poll(cx));
        *wait = None;
    }
    Poll::Ready(())
}

impl<S: AsyncRead + Unpin> AsyncRead for Paced<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(waited(&mut this.read, cx));
        let before = buf.filled().len();
        ready!(Pin::new(&mut this.inner).poll_read(cx, buf))?;
        let read = buf.filled().len() - before;
        if this.bps > 0 && read > 0 {
            this.read = Some(Box::pin(sleep_until(this.pace.book(read, this.bps))));
        }
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Paced<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        ready!(waited(&mut this.write, cx));
        let most = if this.bps > 0 { SLICE } else { buf.len() };
        let written =
            ready!(Pin::new(&mut this.inner).poll_write(cx, &buf[..buf.len().min(most)]))?;
        if this.bps > 0 {
            this.write = Some(Box::pin(sleep_until(this.pace.book(written, this.bps))));
        }
        Poll::Ready(Ok(written))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}
