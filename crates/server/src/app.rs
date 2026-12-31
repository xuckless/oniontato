//! Everything a request needs: the database, the server's identity, who is connected.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use oniontato_admin_api::Direct;
use oniontato_policy::Policy;
use oniontato_protocol::{self as protocol, server_frame, sign};
use rusqlite::OptionalExtension;
use tokio::sync::{mpsc, watch};

use crate::approvals::Lobby;
use crate::bandwidth::{Pace, Pacer};
use crate::calls::Calls;
use crate::config::Config;
use crate::directory::Directory;
use crate::helper::Tunnels;
use crate::limits::{Limits, Rate};
use crate::linking::Links;
use crate::portmap::Portmap;
use crate::reach::Reachability;
use crate::stats::Stats;
use crate::tickets::Tickets;
use crate::{Db, Error, backup, orgs};

pub struct App {
    pub cfg: Config,
    pub db: Db,
    /// The server's identity: invites pin its id.
    pub key: sign::Keys,
    /// The server's place in the public directory, where apps look when every address has failed.
    pub directory: Directory,
    /// The ports the router keeps open for the server.
    pub portmap: Portmap,
    pub registry: Registry,
    pub limits: Limits,
    /// The folder of file chunks.
    pub blobs: PathBuf,
    pub started_at: i64,
    /// See `Session.restore_floor`.
    pub(crate) restore_floor: u64,
    /// Where backups are kept, as last chosen; None: in the data folder.
    pub(crate) backup_folder: RwLock<Option<String>>,
    /// The protocol versions spoken; tests of updates change it before anyone is served.
    pub versions: protocol::Versions,
    pub calls: Calls,
    pub stats: Stats,
    pub(crate) pacer: Pacer,
    /// The server's total bandwidth cap, shared by its connections and the calls it relays.
    pub(crate) total: Arc<Pace>,
    pub reach: RwLock<Reachability>,
    /// The tunnel the owner chose, and what may be run for it.
    pub tunnels: Tunnels,
    pub(crate) links: Links,
    pub(crate) lobby: Lobby,
    pub(crate) tickets: Tickets,
    pub(crate) policies: Arc<RwLock<HashMap<[u8; 16], Arc<Policy>>>>,
    /// Held while settings are read and sent out, so that the newest are sent last.
    pub(crate) publishing: tokio::sync::Mutex<()>,
    clock_offset_ms: AtomicI64,
    /// Set once, when the server is asked to stop. Whoever holds a receiver has something to end first.
    pub stopping: watch::Sender<bool>,
}

impl App {
    /// Opens (or makes) the database and blob folder in `data_dir`.
    pub async fn open(cfg: Config, data_dir: &Path) -> Result<Arc<Self>, Error> {
        std::fs::create_dir_all(data_dir)?;
        let db = Db::open(&data_dir.join("oniontato.db"))?;
        Self::new(cfg, db, data_dir.join("blobs"), Limits::default()).await
    }

    /// The server's identity key is made on the first start and kept in the database, so a backup holds it.
    ///
    /// A database just updated is judged here, before anyone can be let in: if the server can't work with it, what
    /// was there before comes back and nothing starts.
    pub async fn new(
        cfg: Config,
        db: Db,
        blobs: PathBuf,
        limits: Limits,
    ) -> Result<Arc<Self>, Error> {
        let Some(trial) = db.trial() else {
            return Self::build(cfg, db, blobs, limits).await;
        };
        let checked = async {
            same_key(&db, &trial.before()).await?;
            let app = Self::build(cfg, db.clone(), blobs, limits).await?;
            // It answers: what the dashboard asks first reads the orgs and who is in them.
            orgs::admin_list(&app).await?;
            Ok::<_, Error>(app)
        };
        match checked.await {
            Ok(app) => {
                db.passed(trial)?;
                Ok(app)
            }
            Err(why) => Err(db.failed(trial, why)),
        }
    }

    async fn build(
        cfg: Config,
        db: Db,
        blobs: PathBuf,
        limits: Limits,
    ) -> Result<Arc<Self>, Error> {
        std::fs::create_dir_all(&blobs)?;
        let key = server_key(&db).await?;
        let directory = Directory::new(
            kept_secret(&db, "directory_key").await?,
            kept_secret(&db, "directory_reading_key").await?,
            cfg.keep_address_private,
        );
        let tunnels = Tunnels::new(cfg.tunnel());
        let restore_floor = backup::restore_floor(&db).await?;
        let backup_folder = RwLock::new(cfg.backup_folder.clone());
        let portmap = Portmap::new(cfg.direct() == Direct::Router);
        Ok(Arc::new(Self {
            restore_floor,
            backup_folder,
            cfg,
            db,
            key,
            directory,
            portmap,
            registry: Registry::default(),
            limits,
            blobs,
            started_at: system_ms(),
            versions: protocol::VERSIONS,
            calls: Calls::default(),
            stats: Stats::default(),
            pacer: Pacer::default(),
            total: Arc::default(),
            reach: RwLock::default(),
            tunnels,
            links: Links::default(),
            lobby: Lobby::default(),
            tickets: Tickets::default(),
            policies: Arc::default(),
            publishing: tokio::sync::Mutex::default(),
            clock_offset_ms: AtomicI64::new(0),
            stopping: watch::Sender::new(false),
        }))
    }

    /// Unix milliseconds. Everything that expires uses this, so tests can move it.
    pub fn now(&self) -> i64 {
        system_ms() + self.clock_offset_ms.load(Ordering::Relaxed)
    }

    /// Moves this server's clock, for tests of expiry.
    pub fn advance_clock(&self, ms: i64) {
        self.clock_offset_ms.fetch_add(ms, Ordering::Relaxed);
    }

    pub fn rate(&self, name: &'static str, key: &[u8], rate: Rate) -> Result<(), Error> {
        self.limits.check(name, key, rate, self.now())
    }
}

/// Completes once the server is stopping.
pub(crate) async fn asked_to_stop(stopping: &mut watch::Receiver<bool>) {
    // The server is gone only after that.
    let _ = stopping.wait_for(|stopping| *stopping).await;
}

pub fn system_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

pub fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes).map_err(Error::internal)?;
    Ok(bytes)
}

/// A secret of 32 random bytes as hex, made on first use in a file only its owner may read.
pub(crate) fn secret_file(path: &Path) -> Result<String, Error> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    match options.open(path) {
        Ok(mut file) => {
            let secret = hex(&random::<32>()?);
            file.write_all(secret.as_bytes())?;
            Ok(secret)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            Ok(std::fs::read_to_string(path)?.trim().to_owned())
        }
        Err(e) => Err(e.into()),
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    if text.len() != 2 * N || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(bytes)
}

const KEY: &str = "SELECT value FROM meta WHERE key = 'server_key'";

/// Whether the updated database still holds the key that invites pin: without it a new one would be made, and every
/// app would turn the server away.
async fn same_key(db: &Db, before: &Path) -> Result<(), Error> {
    let read = |c: &rusqlite::Connection| {
        Ok::<Option<Vec<u8>>, Error>(c.query_row(KEY, [], |row| row.get(0)).optional()?)
    };
    let had = read(&rusqlite::Connection::open(before)?)?;
    if had.is_some() && db.read(read).await? != had {
        return Err(Error::internal("the server's key is gone."));
    }
    Ok(())
}

/// Random bytes made at the first start and kept in the database, so a backup holds them.
async fn kept_secret<const N: usize>(db: &Db, name: &'static str) -> Result<[u8; N], Error> {
    let fresh: [u8; N] = random()?;
    db.write(move |c| {
        c.execute(
            "INSERT OR IGNORE INTO meta (key, value) VALUES (?1, ?2)",
            (name, &fresh[..]),
        )?;
        let secret: Option<[u8; N]> = c
            .query_row("SELECT value FROM meta WHERE key = ?1", [name], |row| {
                row.get(0)
            })
            .optional()?;
        secret.ok_or_else(|| Error::internal(format!("{name} is missing")))
    })
    .await
}

async fn server_key(db: &Db) -> Result<sign::Keys, Error> {
    let secret: [u8; sign::SEED] = kept_secret(db, "server_key").await?;
    sign::Keys::from_seed(&secret).ok_or_else(|| Error::internal("the server key is unusable"))
}

/// What a socket's writer is asked to do.
pub enum Outbound {
    Frame(Box<protocol::ServerFrame>),
    Close,
}

/// Frames waiting for one slow socket before it is dropped; the mailbox sends events again.
pub const QUEUE: usize = 256;

struct Peer {
    org: [u8; 16],
    user: [u8; 16],
    device: [u8; 32],
    tx: mpsc::Sender<Outbound>,
}

/// The signed-in sockets.
#[derive(Default)]
pub struct Registry {
    peers: Mutex<HashMap<u64, Peer>>,
    next: AtomicU64,
}

impl Registry {
    fn peers(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Peer>> {
        self.peers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers a signed-in socket; the id takes it out again.
    pub fn add(
        &self,
        org: [u8; 16],
        user: [u8; 16],
        device: [u8; 32],
        tx: mpsc::Sender<Outbound>,
    ) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.peers().insert(
            id,
            Peer {
                org,
                user,
                device,
                tx,
            },
        );
        id
    }

    pub fn remove(&self, id: u64) {
        self.peers().remove(&id);
    }

    /// Sends each peer what `frame` makes for it, or nothing.
    fn push_each(&self, frame: impl Fn(&Peer) -> Option<server_frame::Body>) {
        // A full or closed queue drops the peer: its socket ends and the client reconnects.
        self.peers().retain(|_, peer| {
            frame(peer).is_none_or(|body| {
                let frame = protocol::ServerFrame {
                    request_id: 0,
                    body: Some(body),
                };
                peer.tx.try_send(Outbound::Frame(Box::new(frame))).is_ok()
            })
        });
    }

    fn push_where(&self, body: &server_frame::Body, matches: impl Fn(&Peer) -> bool) {
        self.push_each(|peer| matches(peer).then(|| body.clone()));
    }

    /// What differs between devices: `frame` is given each signed-in one's org and id.
    pub(crate) fn push_devices(
        &self,
        frame: impl Fn(&[u8; 16], &[u8; 32]) -> Option<server_frame::Body>,
    ) {
        self.push_each(|peer| frame(&peer.org, &peer.device));
    }

    pub fn push_device(&self, device: &[u8; 32], body: server_frame::Body) {
        self.push_where(&body, |peer| peer.device == *device);
    }

    pub fn push_user(&self, user: &[u8; 16], body: server_frame::Body) {
        self.push_where(&body, |peer| peer.user == *user);
    }

    pub fn push_org(&self, org: &[u8; 16], body: server_frame::Body) {
        self.push_where(&body, |peer| peer.org == *org);
    }

    /// Whether any device of the user is connected.
    pub fn online(&self, user: &[u8; 16]) -> bool {
        self.peers().values().any(|peer| peer.user == *user)
    }

    pub fn device_online(&self, device: &[u8; 32]) -> bool {
        self.peers().values().any(|peer| peer.device == *device)
    }

    pub fn online_users(&self, org: &[u8; 16]) -> u32 {
        let mut users: Vec<[u8; 16]> = self
            .peers()
            .values()
            .filter(|p| p.org == *org)
            .map(|p| p.user)
            .collect();
        users.sort_unstable();
        users.dedup();
        u32::try_from(users.len()).unwrap_or(u32::MAX)
    }

    pub fn online_devices(&self) -> u32 {
        let mut devices: Vec<[u8; 32]> = self.peers().values().map(|p| p.device).collect();
        devices.sort_unstable();
        devices.dedup();
        u32::try_from(devices.len()).unwrap_or(u32::MAX)
    }

    fn close_where(&self, matches: impl Fn(&Peer) -> bool) {
        self.peers().retain(|_, peer| {
            if !matches(peer) {
                return true;
            }
            // If the queue is full, dropping the sender ends the socket anyway.
            let _ = peer.tx.try_send(Outbound::Close);
            false
        });
    }

    /// Closes one socket after what is already queued for it.
    pub(crate) fn close(&self, id: u64) {
        if let Some(peer) = self.peers().get(&id) {
            let _ = peer.tx.try_send(Outbound::Close);
        }
    }

    /// Closes the device's sockets after what is already queued for them.
    pub fn close_device(&self, device: &[u8; 32]) {
        self.close_where(|peer| peer.device == *device);
    }

    pub fn close_user(&self, user: &[u8; 16]) {
        self.close_where(|peer| peer.user == *user);
    }

    pub fn close_org(&self, org: &[u8; 16]) {
        self.close_where(|peer| peer.org == *org);
    }
}
