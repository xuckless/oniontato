//! Looking a server up in the public directory (the BitTorrent DHT), which only happens when every address it was
//! known by has failed. What is found is only where to ask next: the server's own key decides who answers.

use std::time::{Duration, SystemTime};

use mainline::Dht;
use oniontato_protocol::{self as protocol, directory::open};
use tokio::time::timeout;

use crate::ctx::now;

const LOOK: Duration = Duration::from_secs(15);
const FIRST_PAUSE: Duration = Duration::from_secs(30);
const LONGEST_PAUSE: Duration = Duration::from_secs(30 * 60);

/// When the directory may be asked again: at once the first time, then after pauses that double. By the wall clock,
/// so that time asleep counts.
pub(crate) struct Looks {
    looked: Option<SystemTime>,
    /// How long after `looked` the next look waits.
    pause: Duration,
}

impl Default for Looks {
    fn default() -> Self {
        Self {
            looked: None,
            pause: FIRST_PAUSE,
        }
    }
}

impl Looks {
    /// Whether to look at `now`; if so, the next pause starts.
    pub(crate) fn due(&mut self, now: SystemTime) -> bool {
        match self.looked.map(|at| now.duration_since(at)) {
            None => {}
            Some(Ok(waited)) if waited < self.pause => return false,
            Some(Ok(_)) => self.pause = (self.pause * 2).min(LONGEST_PAUSE),
            // The clock was set back, which must not stretch the pause.
            Some(Err(_)) => {}
        }
        self.looked = Some(now);
        true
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

    #[test]
    fn the_directory_is_asked_at_once_and_then_ever_more_rarely() {
        let mut looks = Looks::default();
        // The wall clock, in seconds, and whether the directory is asked then.
        let rows = [
            ("the first time", 1000, true),
            ("right after", 1001, false),
            ("just before the pause ends", 1029, false),
            ("after 30 s", 1030, true),
            ("then it waits 60 s", 1089, false),
            ("after 60 s", 1090, true),
            ("then 120 s", 1209, false),
            ("after 120 s", 1210, true),
            ("asleep for an hour", 4810, true),
            ("right after waking", 4811, false),
            ("the clock set back", 100, true),
            ("and it goes on from there", 101, false),
        ];
        for (name, at, asked) in rows {
            let now = SystemTime::UNIX_EPOCH + Duration::from_secs(at);
            assert_eq!(looks.due(now), asked, "{name}");
        }
        // The pause stops growing.
        let mut now = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        for _ in 0..10 {
            assert!(looks.due(now));
            now += LONGEST_PAUSE;
        }
    }
}
