//! Looking a server up in the public directory (the BitTorrent DHT), which only happens when every address it was
//! known by has failed. What is found is only where to ask next: the server's own key decides who answers.

use std::time::Duration;

use mainline::Dht;
use oniontato_protocol::{self as protocol, directory::open};
use tokio::time::{Instant, timeout};

use crate::ctx::now;

const LOOK: Duration = Duration::from_secs(15);
const FIRST_PAUSE: Duration = Duration::from_secs(30);
const LONGEST_PAUSE: Duration = Duration::from_secs(30 * 60);

/// When the directory may be asked again: at once the first time, then after pauses that double.
pub(crate) struct Looks {
    next: Instant,
    pause: Duration,
}

impl Default for Looks {
    fn default() -> Self {
        Self {
            next: Instant::now(),
            pause: FIRST_PAUSE,
        }
    }
}

impl Looks {
    /// Whether to look now; if so, the next time moves on.
    pub(crate) fn due(&mut self) -> bool {
        let now = Instant::now();
        let due = now >= self.next;
        if due {
            self.next = now + self.pause;
            self.pause = (self.pause * 2).min(LONGEST_PAUSE);
        }
        due
    }
}

/// Whether this device has any network but itself. Nothing is sent: the address is one reserved for documentation,
/// and connecting a datagram socket only picks a route.
pub(crate) fn online() -> bool {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|socket| socket.connect("192.0.2.1:9"))
        .is_ok()
}

#[cfg(any(test, feature = "test-roots"))]
static TEST_NODES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Look-ups in this process start at these nodes, of a network a test made.
#[cfg(feature = "test-roots")]
pub fn use_test_directory(nodes: &[String]) {
    TEST_NODES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .extend_from_slice(nodes);
}

/// A node that only asks and serves nothing, dropped after one look-up. A build for tests asks only a network a test
/// made: without one there is none.
fn node() -> Option<Dht> {
    #[allow(unused_mut)]
    let mut node = Dht::builder();
    #[cfg(any(test, feature = "test-roots"))]
    {
        let nodes = TEST_NODES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if nodes.is_empty() {
            return None;
        }
        node.bootstrap(&nodes)
            .bind_address(std::net::Ipv4Addr::LOCALHOST);
    }
    node.build()
        .inspect_err(|error| log::warn!("the directory can't be asked: {error}"))
        .ok()
}

/// The addresses the directory has for this server, if it has a good entry.
pub(crate) async fn look(directory: &protocol::Directory) -> Vec<String> {
    let found = async {
        let key: [u8; 32] = directory.key.as_ref().try_into().ok()?;
        let asking = node()?.as_async();
        let item = timeout(LOOK, asking.get_mutable_most_recent(&key, None))
            .await
            .ok()??;
        open(&directory.reading_key, &key, item.value(), now())
    };
    found.await.map_or_else(Vec::new, |entry| entry.addresses)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn the_directory_is_asked_at_once_and_then_ever_more_rarely() {
        let mut looks = Looks::default();
        // Seconds since the start, and whether it is asked then.
        let rows = [
            (0, true),
            (1, false),
            (29, false),
            (30, true),
            (31, false),
            (89, false),
            (90, true),
            (209, false),
            (210, true),
        ];
        let start = Instant::now();
        for (at, asked) in rows {
            tokio::time::advance(start + Duration::from_secs(at) - Instant::now()).await;
            assert_eq!(looks.due(), asked, "{at} s");
        }
        // The pause stops growing.
        for _ in 0..10 {
            tokio::time::advance(LONGEST_PAUSE).await;
            assert!(looks.due());
        }
    }
}
