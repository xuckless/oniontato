//! The server's entries in the public directory (the BitTorrent DHT): where it is reached, so that apps find it again
//! after its addresses changed. Each [`Holder`] has an entry of its own, under keys only they were given; whoever
//! loses the right is simply not posted for any more, and their last entry fades. Posted while the host lets people in.
//!
//! An entry is posted at once when it is new or the addresses changed, and then every [`AGAIN`], the entries spread
//! over that time. At most one post starts every [`PACE`]; after a failed one, nothing is for growing pauses, until the
//! addresses change.

use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use mainline::async_dht::AsyncDht;
use mainline::{Dht, MutableItem, SigningKey};
use oniontato_policy::DAY_MS;
use oniontato_protocol::directory::seal;
use oniontato_protocol::{self as protocol, DirectoryEntry, server_frame};
use rusqlite::{Connection, Row, params};
use sha2::{Digest, Sha512};
use tokio::task::JoinSet;
use tokio::time::{Instant, MissedTickBehavior, interval, timeout};

use crate::app::{App, random};
use crate::session::Session;
use crate::{Error, Reply, reach};

/// The network's nodes forget an entry after about two hours.
const AGAIN: Duration = Duration::from_secs(60 * 60);
/// One post starts this long after the one before, at the soonest.
const PACE: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(60);
const POST: Duration = Duration::from_secs(30);
/// One way into the network serves the posts of this long: a new one costs a look around, an old one starts to serve.
const NODE: Duration = Duration::from_secs(10 * 60);
/// Entries posted, at most.
const MOST: i64 = 1000;
/// A device that hasn't signed in for longer is not posted for.
const ACTIVE_MS: i64 = 90 * DAY_MS;

/// Who is posted for, the one place that says it: `?1` now, `?2` the earliest a device may have signed in, `?3` the
/// most entries. The org links first, then whoever was seen last. An org that keeps no "last seen" has 0 there, which
/// says nothing about its devices.
const HOLDERS: &str = "WITH standing AS (
        SELECT id, kit_directory, last_seen_at FROM users
        WHERE removed_at IS NULL AND suspended = 0 AND (leaves_at IS NULL OR leaves_at > ?1))
    SELECT kind, id, generation FROM (
        SELECT 'link' AS kind, id, link_generation AS generation, ?1 AS seen FROM orgs
        UNION ALL
        SELECT 'device', id, 0, max(last_seen_at, created_at) FROM devices
            WHERE revoked_at IS NULL AND user_id IN (SELECT id FROM standing)
            AND (last_seen_at = 0 OR max(last_seen_at, created_at) > ?2)
        UNION ALL
        SELECT 'device', device_id, 0, created_at FROM approvals
            WHERE user_id IS NULL OR user_id IN (SELECT id FROM standing)
        UNION ALL
        SELECT 'invite', id, 0, created_at FROM invites
            WHERE revoked_at IS NULL AND expires_at > ?1 AND uses_left > 0
            AND (created_by IS NULL OR created_by IN (SELECT id FROM standing))
        UNION ALL
        SELECT 'kit', id, 0, last_seen_at FROM standing WHERE kit_directory)
    ORDER BY kind = 'link' DESC, seen DESC, id LIMIT ?3";

/// Whoever has an entry of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Holder {
    /// An org's links without an invite, which change with its `link_generation`.
    Link([u8; 16], i64),
    Device([u8; 32]),
    Invite([u8; 16]),
    /// A member's recovery kit.
    Kit([u8; 16]),
}

impl Holder {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(match row.get::<_, String>(0)?.as_str() {
            "link" => Self::Link(row.get(1)?, row.get(2)?),
            "invite" => Self::Invite(row.get(1)?),
            "kit" => Self::Kit(row.get(1)?),
            _ => Self::Device(row.get(1)?),
        })
    }

    /// One of the two keys, out of the server's secret for it. Cut short, so that no key leads to another.
    fn key(&self, secret: &[u8; 32]) -> [u8; 32] {
        let (kind, id, generation): (&str, &[u8], i64) = match self {
            Self::Link(org, generation) => ("link", org, *generation),
            Self::Device(device) => ("device", device, 0),
            Self::Invite(invite) => ("invite", invite, 0),
            Self::Kit(user) => ("kit", user, 0),
        };
        let parts: [&[u8]; 5] = [
            b"oniontato-directory-holder-v1",
            secret,
            kind.as_bytes(),
            id,
            &generation.to_be_bytes(),
        ];
        let hash = parts.iter().fold(Sha512::new(), Digest::chain_update);
        let mut key = [0; 32];
        key.copy_from_slice(&hash.finalize()[..32]);
        key
    }
}

pub(crate) fn holders(c: &Connection, now: i64) -> Result<Vec<Holder>, Error> {
    let mut statement = c.prepare_cached(HOLDERS)?;
    let rows = statement.query_map(params![now, now - ACTIVE_MS, MOST], Holder::read)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Which network to post in.
#[derive(Clone, Debug)]
pub enum Nodes {
    /// The public one, which anyone can join.
    Public,
    /// One a test made on this computer.
    At(Vec<String>),
}

pub struct Directory {
    /// Made for this alone: what each entry's signing seed and reading key are made of.
    signing: [u8; 32],
    reading: [u8; 32],
    /// The host's choice not to post, which would show the home address.
    private: AtomicBool,
    nodes: OnceLock<Nodes>,
    /// Each org's `link_generation`, as last read.
    links: RwLock<HashMap<[u8; 16], i64>>,
}

impl Directory {
    pub(crate) fn new(signing: [u8; 32], reading: [u8; 32], private: bool) -> Self {
        Self {
            signing,
            reading,
            private: AtomicBool::new(private),
            nodes: OnceLock::new(),
            links: RwLock::default(),
        }
    }

    /// Until this is said, nothing is posted.
    pub fn post_to(&self, nodes: Nodes) {
        // Said once; a second say is the same program's.
        let _ = self.nodes.set(nodes);
    }

    pub(crate) fn keeps_private(&self) -> bool {
        self.private.load(Ordering::Relaxed)
    }

    /// From a click of the host's on; [`reach`] tells whoever it concerns.
    pub(crate) fn keep_private(&self, private: bool) {
        self.private.store(private, Ordering::Relaxed);
    }

    pub(crate) fn link(&self, org: [u8; 16]) -> Holder {
        let links = self.links.read().unwrap_or_else(PoisonError::into_inner);
        Holder::Link(org, links.get(&org).copied().unwrap_or(0))
    }

    /// Takes the generations just read. True: a link's key is another than the apps were told.
    fn relinked(&self, holders: &[Holder]) -> bool {
        let mut links = self.links.write().unwrap_or_else(PoisonError::into_inner);
        holders.iter().fold(false, |changed, holder| match holder {
            Holder::Link(org, generation) => {
                changed | (links.insert(*org, *generation).unwrap_or(0) != *generation)
            }
            _ => changed,
        })
    }
}

/// Whether the server is posted: the host lets people in, and hasn't chosen to keep the home address to themselves.
/// Posting shows that address to the network's computers, and to whoever reads the invite and asks near them.
fn posted(keep_private: bool, lets_people_in: bool) -> bool {
    lets_people_in && !keep_private
}

pub(crate) fn offered(app: &App) -> bool {
    posted(app.directory.keeps_private(), reach::lets_people_in(app))
}

/// What a holder is given while the server is posted: where to look, and how to read it. Never logged.
pub(crate) fn share(app: &App, holder: &Holder) -> Option<protocol::Directory> {
    let signer = SigningKey::from_bytes(&holder.key(&app.directory.signing));
    offered(app).then(|| protocol::Directory {
        key: signer.verifying_key().to_bytes().to_vec().into(),
        reading_key: holder.key(&app.directory.reading).to_vec().into(),
    })
}

/// Answers `GetKitDirectory`: from now on the member has an entry for their kit.
pub(crate) async fn kit(app: &App, s: &Session) -> Reply {
    let user = s.user;
    app.db
        .write(move |c| {
            c.execute("UPDATE users SET kit_directory = 1 WHERE id = ?1", [user])?;
            Ok(())
        })
        .await?;
    let kit = share(app, &Holder::Kit(user)).unwrap_or_default();
    Ok(server_frame::Body::KitDirectory(kit))
}

/// A way into the network, dropped before long so it never becomes a node that serves others.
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

async fn post(
    app: Arc<App>,
    dht: AsyncDht,
    holder: Holder,
    addresses: Vec<String>,
) -> Result<(), String> {
    let signer = SigningKey::from_bytes(&holder.key(&app.directory.signing));
    let entry = DirectoryEntry {
        addresses,
        time: app.now(),
    };
    let nonce = random().map_err(|error| error.to_string())?;
    let reading = holder.key(&app.directory.reading);
    let sealed = seal(&reading, &signer.verifying_key().to_bytes(), entry, nonce)
        .ok_or("the entry could not be sealed")?;
    // Later posts carry higher numbers, also after a restart.
    let item = MutableItem::new(signer, &sealed, app.now() / 1000, None);
    timeout(POST, dht.put_mutable(item, None))
        .await
        .map_err(|_| "no answer in time")?
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Which entries were posted, and when, since the addresses became what they are.
#[derive(Default)]
struct Round {
    addresses: Vec<String>,
    at: HashMap<Holder, Instant>,
    /// After a failure: until when nothing is posted, and how long that pause is.
    pause: Option<(Instant, Duration)>,
}

impl Round {
    /// Whose entry to post now, noted as posted: the first one not posted with these addresses, else the one posted
    /// longest ago once its turn has come, the turns spread over [`AGAIN`].
    fn next(&mut self, wanted: &[Holder], addresses: &[String], now: Instant) -> Option<Holder> {
        if self.addresses != addresses {
            *self = Self {
                addresses: addresses.to_vec(),
                ..Self::default()
            };
        }
        if self.pause.is_some_and(|(until, _)| now < until) {
            return None;
        }
        // Whoever stopped being wanted is new if they come back.
        let kept: HashSet<&Holder> = wanted.iter().collect();
        self.at.retain(|holder, _| kept.contains(holder));
        let due = wanted
            .iter()
            .find(|holder| !self.at.contains_key(holder))
            .or_else(|| {
                let turn = AGAIN.checked_div(u32::try_from(wanted.len()).ok()?)?;
                let waited = now.duration_since(*self.at.values().max()?);
                let oldest = wanted.iter().min_by_key(|holder| self.at.get(holder));
                oldest.filter(|_| waited >= turn)
            })
            .copied()?;
        self.at.insert(due, now);
        Some(due)
    }

    /// Its entry is due again after a pause. Posts that were under way together fail together: they make one pause.
    fn failed(&mut self, holder: &Holder, now: Instant) {
        self.at.remove(holder);
        self.pause = match self.pause {
            Some((until, _)) if now < until => return,
            Some((_, pause)) => Some((pause * 2).min(AGAIN)),
            None => Some(RETRY),
        }
        .map(|pause| (now + pause, pause));
    }
}

pub(crate) async fn run(app: Arc<App>) {
    let mut round = Round::default();
    let mut node: Option<(AsyncDht, Instant)> = None;
    let mut posting = JoinSet::new();
    let mut tick = interval(PACE);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            Some(done) = posting.join_next() => {
                match done {
                    Ok((_, Ok(()))) => round.pause = None,
                    Ok((holder, Err(error))) => {
                        log::warn!("posting the server's addresses in the directory: {error}");
                        round.failed(&holder, Instant::now());
                        // One made while offline knows nobody.
                        node = None;
                    }
                    Err(error) => log::warn!("posting in the directory: {error}"),
                }
                continue;
            }
        }
        if !offered(&app) {
            (round, node) = (Round::default(), None);
            continue;
        }
        let now = app.now();
        let wanted = match app.db.read(move |c| holders(c, now)).await {
            Ok(wanted) => wanted,
            Err(error) => {
                log::warn!("reading who the directory is for: {error}");
                continue;
            }
        };
        if app.directory.relinked(&wanted) {
            reach::tell(&app);
        }
        let addresses = reach::shareable(&app);
        let anywhere = !addresses.is_empty();
        let Some(nodes) = app.directory.nodes.get().filter(|_| anywhere) else {
            continue;
        };
        let Some(holder) = round.next(&wanted, &addresses, Instant::now()) else {
            continue;
        };
        let dht = match &node {
            Some((dht, since)) if since.elapsed() < NODE => Ok(dht.clone()),
            _ => join(nodes).inspect(|dht| node = Some((dht.clone(), Instant::now()))),
        };
        let app = Arc::clone(&app);
        posting.spawn(async move {
            let posted = match dht {
                Ok(dht) => post(app, dht, holder, addresses).await,
                Err(error) => Err(error),
            };
            (holder, posted)
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::db::STEPS;

    const NOW: i64 = 1_800_000_000_000;

    /// Two orgs, and one row for every way of being or not being posted. A blob id is its number, repeated.
    const PEOPLE: &str = "
        INSERT INTO orgs (id, slug, name, created_at) VALUES (id16(1), 'a', 'A', 0), (id16(2), 'b', 'B', 0);
        INSERT INTO users (id, org_id, username, display_name, account_key, role, joined_at, last_seen_at,
                           suspended, removed_at, leaves_at, kit_directory) VALUES
            (id16(10), id16(1), 'ann', '', x'', 1, 0, ?1, 0, NULL, NULL, 1),
            (id16(11), id16(1), 'removed', '', x'', 1, 0, ?1, 0, 5, NULL, 1),
            (id16(12), id16(1), 'banned', '', x'', 1, 0, ?1, 0, 5, NULL, 0),
            (id16(13), id16(1), 'suspended', '', x'', 1, 0, ?1, 1, NULL, NULL, 1),
            (id16(14), id16(1), 'guest_gone', '', x'', 1, 0, ?1, 0, NULL, ?1 - 1, 0),
            (id16(15), id16(2), 'ann', '', x'', 1, 0, ?1, 0, NULL, NULL, 0),
            (id16(16), id16(2), 'removed_from_b', '', x'', 1, 0, ?1, 0, 5, NULL, 0);
        INSERT INTO devices (id, user_id, org_id, key, cert, name, platform, created_at, last_seen_at, revoked_at)
        VALUES
            (id32(20), id16(10), id16(1), x'', x'', '', 1, 0, ?1, NULL),
            (id32(21), id16(10), id16(1), x'', x'', '', 1, 0, ?1, 5),
            (id32(22), id16(10), id16(1), x'', x'', '', 1, 0, ?1 - 91 * 86400000, NULL),
            (id32(23), id16(10), id16(1), x'', x'', '', 1, 0, 0, NULL),
            (id32(24), id16(11), id16(1), x'', x'', '', 1, 0, ?1, 5),
            (id32(25), id16(12), id16(1), x'', x'', '', 1, 0, ?1, 5),
            (id32(26), id16(13), id16(1), x'', x'', '', 1, 0, ?1, NULL),
            (id32(27), id16(14), id16(1), x'', x'', '', 1, 0, ?1, NULL),
            (id32(28), id16(15), id16(2), x'', x'', '', 1, 0, ?1, NULL);
        INSERT INTO approvals (id, org_id, user_id, username, display_name, account_key, device_id, device_key, cert,
                               device_name, platform, created_at) VALUES
            (id16(30), id16(1), NULL, 'new', '', x'', id32(30), x'', x'', '', 1, ?1),
            (id16(31), id16(1), id16(10), 'ann', '', x'', id32(31), x'', x'', '', 1, ?1),
            (id16(32), id16(1), id16(13), 'suspended', '', x'', id32(32), x'', x'', '', 1, ?1);
        INSERT INTO invites (id, org_id, code_hash, created_by, created_at, expires_at, uses_left, role, revoked_at)
        VALUES
            (id16(40), id16(1), x'40', id16(10), 0, ?1 + 1, 1, 1, NULL),
            (id16(41), id16(1), x'41', id16(10), 0, ?1 + 1, 0, 1, NULL),
            (id16(42), id16(1), x'42', id16(10), 0, ?1, 1, 1, NULL),
            (id16(43), id16(1), x'43', id16(10), 0, ?1 + 1, 1, 1, 5),
            (id16(44), id16(1), x'44', id16(11), 0, ?1 + 1, 1, 1, NULL),
            (id16(45), id16(1), x'45', NULL, 0, ?1 + 1, 1, 1, NULL);";

    /// `id16(7)` and `id32(7)` as the blobs they stand for.
    fn ids(sql: &str) -> String {
        (0..100_u8).fold(sql.to_owned(), |sql, n| {
            let byte = format!("{n:02x}");
            sql.replace(&format!("id16({n})"), &format!("x'{}'", byte.repeat(16)))
                .replace(&format!("id32({n})"), &format!("x'{}'", byte.repeat(32)))
        })
    }

    fn database(path: &Path) -> Connection {
        let mut c = Connection::open(path).unwrap();
        oniontato_schema::migrate(&mut c, &STEPS).unwrap();
        for statement in PEOPLE.split(';').filter(|s| !s.trim().is_empty()) {
            let now: &[i64] = if statement.contains("?1") {
                &[NOW]
            } else {
                &[]
            };
            c.execute(&ids(statement), rusqlite::params_from_iter(now))
                .unwrap();
        }
        c
    }

    #[test]
    fn one_query_says_who_is_posted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let c = database(&path);
        let device = |n| Holder::Device([n; 32]);
        let invite = |n| Holder::Invite([n; 16]);
        let kit = |n| Holder::Kit([n; 16]);
        // Posted as things are, and after the same data came back from a backup.
        let rows = [
            ("a member's device", device(20), true, true),
            ("revoked", device(21), false, false),
            ("not seen for 91 days", device(22), false, false),
            ("its org keeps no last seen", device(23), true, true),
            ("of a removed member", device(24), false, false),
            ("of a banned one", device(25), false, false),
            ("of a suspended one", device(26), false, false),
            ("of a guest whose time is over", device(27), false, false),
            ("the same person in another org", device(28), true, true),
            ("a newcomer waiting", device(30), true, true),
            ("a member's new device waiting", device(31), true, true),
            ("waiting, of a suspended member", device(32), false, false),
            ("an open invite", invite(40), true, false),
            ("used up", invite(41), false, false),
            ("expired", invite(42), false, false),
            ("revoked invite", invite(43), false, false),
            ("made by someone removed", invite(44), false, false),
            ("made on the dashboard", invite(45), true, false),
            ("a kit", kit(10), true, true),
            ("a kit of a removed member", kit(11), false, false),
            ("a kit of a suspended one", kit(13), false, false),
            ("no kit was made", kit(15), false, false),
            ("an org's links", Holder::Link([1; 16], 0), true, true),
            ("the other org's", Holder::Link([2; 16], 0), true, true),
        ];
        let posted = holders(&c, NOW).unwrap();
        drop(c);
        crate::backup::roll_back(&path).unwrap();
        let restored = holders(&Connection::open(&path).unwrap(), NOW).unwrap();
        for (name, holder, now, after_restore) in rows {
            assert_eq!(posted.contains(&holder), now, "{name}");
            assert_eq!(
                restored.contains(&holder),
                after_restore,
                "restored: {name}"
            );
        }
    }

    #[test]
    fn a_link_key_changes_whenever_someone_loses_access() {
        let c = database(Path::new(":memory:"));
        // What happens, and org a's generation after it.
        let rows = [
            ("nothing", "", 0),
            (
                "a device signed out",
                "UPDATE devices SET revoked_at = 9 WHERE id = id32(20)",
                1,
            ),
            (
                "it stays signed out",
                "UPDATE devices SET revoked_at = 10 WHERE id = id32(20)",
                1,
            ),
            (
                "a member suspended",
                "UPDATE users SET suspended = 1 WHERE id = id16(10)",
                2,
            ),
            (
                "and restored",
                "UPDATE users SET suspended = 0 WHERE id = id16(10)",
                2,
            ),
            (
                "a member removed",
                "UPDATE users SET removed_at = 9 WHERE id = id16(10)",
                3,
            ),
            (
                "another org's",
                "UPDATE users SET removed_at = 9 WHERE id = id16(15)",
                3,
            ),
        ];
        for (name, happens, generation) in rows {
            c.execute_batch(&ids(happens)).unwrap();
            let links = holders(&c, NOW).unwrap();
            assert!(links.contains(&Holder::Link([1; 16], generation)), "{name}");
        }
    }

    #[test]
    fn no_more_than_the_most_are_posted_those_seen_last() {
        let c = database(Path::new(":memory:"));
        for n in 0..MOST {
            let mut id = [0; 32];
            id[..8].copy_from_slice(&n.to_be_bytes());
            let sql = "INSERT INTO devices (id, user_id, org_id, key, cert, name, platform, created_at, last_seen_at)
                       VALUES (?1, id16(10), id16(1), x'', x'', '', 1, 0, ?2)";
            c.execute(&ids(sql), params![id, NOW - 1000 - n]).unwrap();
        }
        let posted = holders(&c, NOW).unwrap();
        assert_eq!(posted.len() as i64, MOST);
        assert_eq!(posted[0], Holder::Link([1; 16], 0), "links come first");
        assert!(posted.contains(&Holder::Device([20; 32])), "seen last");
        let mut oldest = [0; 32];
        oldest[..8].copy_from_slice(&(MOST - 1).to_be_bytes());
        assert!(!posted.contains(&Holder::Device(oldest)));
    }

    #[test]
    fn every_holder_has_keys_of_its_own() {
        let holders = [
            Holder::Link([1; 16], 0),
            Holder::Link([1; 16], 1),
            Holder::Invite([1; 16]),
            Holder::Kit([1; 16]),
            Holder::Device([1; 32]),
        ];
        let keys: HashSet<[u8; 32]> = holders
            .iter()
            .flat_map(|holder| [holder.key(&[2; 32]), holder.key(&[3; 32])])
            .collect();
        assert_eq!(keys.len(), 2 * holders.len());
    }

    #[test]
    fn entries_are_posted_at_once_when_new_or_moved_and_else_spread_over_the_hour() {
        let [a, b, c] = [1, 2, 3].map(|n| Holder::Device([n; 32]));
        let start = Instant::now();
        let mut round = Round::default();
        // Seconds since the start, who is wanted, the address, and who is posted then.
        type Row<'a> = (&'a str, u64, &'a [Holder], &'a str, Option<Holder>);
        let rows: [Row<'_>; 13] = [
            ("the first", 0, &[a, b], "x", Some(a)),
            ("then the next", 1, &[a, b], "x", Some(b)),
            ("all are posted", 2, &[a, b], "x", None),
            ("a new one at once", 3, &[a, b, c], "x", Some(c)),
            ("a turn is a third of the hour", 1202, &[a, b, c], "x", None),
            ("the longest ago first", 1203, &[a, b, c], "x", Some(a)),
            ("one turn at a time", 1204, &[a, b, c], "x", None),
            ("then the next oldest", 2403, &[a, b, c], "x", Some(b)),
            ("moved: from the start", 2404, &[a, b, c], "y", Some(a)),
            ("and on", 2405, &[a, b, c], "y", Some(b)),
            ("one lost its place", 2406, &[a, c], "y", Some(c)),
            ("and is new when back", 2407, &[a, b, c], "y", Some(b)),
            ("nobody", 9000, &[], "y", None),
        ];
        for (name, second, wanted, address, posted) in rows {
            let at = start + Duration::from_secs(second);
            let next = round.next(wanted, &[address.to_owned()], at);
            assert_eq!(next, posted, "{name}");
        }
    }

    #[test]
    fn posts_that_fail_together_make_one_pause_and_a_new_address_ends_it() {
        let [a, b] = [1, 2].map(|n| Holder::Device([n; 32]));
        let start = Instant::now();
        let mut round = Round::default();
        let next = |round: &mut Round, second, address: &str| {
            let at = start + Duration::from_secs(second);
            round.next(&[a, b], &[address.to_owned()], at)
        };
        assert_eq!(next(&mut round, 0, "x"), Some(a));
        assert_eq!(next(&mut round, 1, "x"), Some(b));
        for holder in [a, b] {
            round.failed(&holder, start + Duration::from_secs(30));
        }
        assert_eq!(next(&mut round, 89, "x"), None);
        assert_eq!(next(&mut round, 90, "x"), Some(a));
        round.failed(&a, start + Duration::from_secs(100));
        assert_eq!(next(&mut round, 219, "x"), None, "twice as long");
        assert_eq!(next(&mut round, 220, "x"), Some(a));
        round.failed(&a, start + Duration::from_secs(230));
        assert_eq!(next(&mut round, 231, "y"), Some(a), "moved");
    }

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
