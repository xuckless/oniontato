//! The server's entry in the public directory (the BitTorrent DHT): where it is reached, so that apps find it again
//! after its addresses changed. Posted while the host lets people in, and left to fade otherwise.
//!
//! Idle -> (a way in is open and has an address) -> Posted -> (every [`AGAIN`], or a new address) Posted; a failed
//! post is tried again after growing pauses; Posted -> (no way in) -> Idle, and the entry fades by itself.

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use mainline::async_dht::AsyncDht;
use mainline::{Dht, MutableItem, SigningKey};
use oniontato_protocol::directory::seal;
use oniontato_protocol::{self as protocol, DirectoryEntry};
use tokio::sync::Notify;
use tokio::time::{sleep, timeout};

use crate::app::{App, random};
use crate::reach;

/// The network's nodes forget an entry after about two hours.
const AGAIN: Duration = Duration::from_secs(60 * 60);
const RETRY: Duration = Duration::from_secs(60);
const POST: Duration = Duration::from_secs(30);

/// Which network to post in.
#[derive(Clone, Debug)]
pub enum Nodes {
    /// The public one, which anyone can join.
    Public,
    /// One a test made on this computer.
    At(Vec<String>),
}

pub struct Directory {
    /// Made for this alone: the seed the entry is signed with, and the key it is sealed with.
    signing: [u8; 32],
    reading: [u8; 32],
    /// The host's choice not to post, which would show the home address.
    private: AtomicBool,
    nodes: OnceLock<Nodes>,
    changed: Notify,
}

impl Directory {
    pub(crate) fn new(signing: [u8; 32], reading: [u8; 32], private: bool) -> Self {
        Self {
            signing,
            reading,
            private: AtomicBool::new(private),
            nodes: OnceLock::new(),
            changed: Notify::new(),
        }
    }

    /// Until this is said, nothing is posted.
    pub fn post_to(&self, nodes: Nodes) {
        // Said once; a second say is the same program's.
        let _ = self.nodes.set(nodes);
        self.changed();
    }

    pub(crate) fn keeps_private(&self) -> bool {
        self.private.load(Ordering::Relaxed)
    }

    /// From a click of the host's on; [`reach`] tells whoever it concerns.
    pub(crate) fn keep_private(&self, private: bool) {
        self.private.store(private, Ordering::Relaxed);
    }

    /// The addresses may be others now.
    pub(crate) fn changed(&self) {
        self.changed.notify_one();
    }

    fn public_key(&self) -> [u8; 32] {
        SigningKey::from_bytes(&self.signing)
            .verifying_key()
            .to_bytes()
    }
}

/// Whether the server is posted: the host lets people in, and hasn't chosen to keep the home address to themselves.
/// Posting shows that address to the network's computers, and to whoever reads the invite and asks near them.
fn posted(keep_private: bool, lets_people_in: bool) -> bool {
    lets_people_in && !keep_private
}

/// What invites and signed-in apps are given while the server is posted: where to look, and how to read it. Never
/// logged.
pub(crate) fn share(app: &App) -> Option<protocol::Directory> {
    posted(app.directory.keeps_private(), reach::lets_people_in(app)).then(|| protocol::Directory {
        key: app.directory.public_key().to_vec().into(),
        reading_key: app.directory.reading.to_vec().into(),
    })
}

/// A way into the network for one question or post, dropped after it so it never becomes a node that serves others.
fn join(nodes: &Nodes) -> Result<AsyncDht, String> {
    let mut dht = Dht::builder();
    if let Nodes::At(nodes) = nodes {
        dht.bootstrap(nodes).bind_address(Ipv4Addr::LOCALHOST);
    }
    let dht = dht.build().map_err(|error| error.to_string())?;
    Ok(dht.as_async())
}

/// The internet address the network's computers see this one at. Asked only where the server posts there anyway.
pub(crate) async fn seen(app: &App) -> Option<Ipv4Addr> {
    let nodes = app.directory.nodes.get();
    let dht = join(nodes.filter(|_| !app.directory.keeps_private())?).ok()?;
    timeout(POST, dht.bootstrapped()).await.ok()?;
    let seen = dht.info().await.public_address()?;
    Some(*seen.ip())
}

async fn post(app: &App, nodes: &Nodes, addresses: Vec<String>) -> Result<(), String> {
    let directory = &app.directory;
    let entry = DirectoryEntry {
        addresses,
        time: app.now(),
    };
    let nonce = random().map_err(|error| error.to_string())?;
    let sealed = seal(&directory.reading, &directory.public_key(), entry, nonce)
        .ok_or("the entry could not be sealed")?;
    let dht = join(nodes)?;
    let signer = SigningKey::from_bytes(&directory.signing);
    // Later posts carry higher numbers, also after a restart.
    let item = MutableItem::new(signer, &sealed, app.now() / 1000, None);
    timeout(POST, dht.put_mutable(item, None))
        .await
        .map_err(|_| "no answer in time")?
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub(crate) async fn run(app: Arc<App>) {
    let mut retry = RETRY;
    loop {
        let addresses = reach::shareable(&app);
        let wanted = share(&app).is_some() && !addresses.is_empty();
        let wait = match app.directory.nodes.get().filter(|_| wanted) {
            None => AGAIN,
            Some(nodes) => match post(&app, nodes, addresses).await {
                Ok(()) => {
                    retry = RETRY;
                    AGAIN
                }
                Err(error) => {
                    log::warn!("posting the server's addresses in the directory: {error}");
                    let wait = retry;
                    retry = (retry * 2).min(AGAIN);
                    wait
                }
            },
        };
        tokio::select! {
            () = sleep(wait) => {}
            () = app.directory.changed.notified() => retry = RETRY,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_is_posted_only_while_people_are_let_in_and_the_host_agrees() {
        for (keep_private, lets_people_in, expected) in [
            (false, true, true),
            (true, true, false),
            (false, false, false),
            (true, false, false),
        ] {
            let got = posted(keep_private, lets_people_in);
            assert_eq!(got, expected, "{keep_private} {lets_people_in}");
        }
    }
}
