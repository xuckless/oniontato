//! Backups: one file each, holding a consistent copy of the database, the file chunks and the settings, sealed with a
//! key that the owner can keep elsewhere.
//!
//! A backup is `MAGIC, sealed (0 or 1), 16 random bytes`, then blocks of `last (0 or 1), length, body`. A sealed body is
//! a nonce and XChaCha20-Poly1305 bound to the header, the block's number and `last`, so that no block can be changed,
//! moved, dropped or taken from another backup. The blocks' contents are entries of `path length, path, size, bytes`;
//! the first says what the backup is of.
//!
//! A folder the owner chose holds [`MARKER`]: without it the folder is taken to be missing, so that nothing is written
//! into the empty place an unplugged disk leaves behind.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::PoisonError;

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use oniontato_admin_api::prost::Message as _;
use oniontato_admin_api::{BackupHealth, BackupInfo, BackupPlace, BackupRow};
use oniontato_schema::persist;
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::app::{App, hex, random, secret_file, system_ms, unhex};
use crate::{Db, Error, db, disk, reach};

const PREFIX: &str = "oniontato-";
const SUFFIX: &str = ".backup";
const MAGIC: &[u8; 5] = b"OTBK1";
const HEADER: usize = MAGIC.len() + 1 + 16;
const BLOCK: usize = 64 * 1024;
const NONCE: usize = 24;
/// What sealing adds to a block.
const SEALING: usize = NONCE + 16;
const DATABASE: &str = "oniontato.db";
const SETTINGS: &str = "server.json";
const KEY_FILE: &str = "backup.key";
const MANIFEST: &str = "manifest";
const MARKER: &str = "oniontato-backups-here";
/// The line of the emergency kit that holds the key.
const KIT_KEY: &str = "Backup key:";
/// How old a key package a restore keeps may be, and how many of a device's.
const PACKAGE_MS: i64 = 60 * oniontato_policy::DAY_MS;
const PACKAGES_KEPT: i64 = 5;
/// Jumped over on a restore: clients remember numbers that the server gave out after the backup was made.
const RESTORE_GAP: i64 = 1 << 32;

/// The key that seals this server's backups, made on first use.
pub fn key(data_dir: &Path) -> Result<[u8; 32], Error> {
    read_key(&secret_file(&data_dir.join(KEY_FILE))?)
}

/// A key as `backup-key` prints it, or the emergency kit that holds one.
pub fn read_key(text: &str) -> Result<[u8; 32], Error> {
    let key = text
        .lines()
        .find_map(|line| line.trim().strip_prefix(KIT_KEY))
        .unwrap_or(text);
    unhex(key.trim())
        .ok_or_else(|| Error::bad_request("That is not a backup key or emergency kit."))
}

fn chosen(app: &App) -> Option<PathBuf> {
    let chosen = app
        .backup_folder
        .read()
        .unwrap_or_else(PoisonError::into_inner);
    chosen.as_ref().map(PathBuf::from)
}

fn folder(app: &App) -> PathBuf {
    chosen(app).unwrap_or_else(|| Path::new(&app.cfg.data_dir).join("backups"))
}

/// Marks `folder` as the one chosen, making it if need be. Only when the owner chooses it.
fn claim(folder: &Path) -> Result<(), Error> {
    let made = std::fs::create_dir_all(folder).and_then(|()| File::create(folder.join(MARKER)));
    made.map(drop)
        .map_err(|e| Error::bad_request(format!("Backups can't be written to that folder: {e}")))
}

/// Keeps backups in `chosen` from now on.
pub(crate) fn choose(app: &App, chosen: Option<String>) -> Result<(), Error> {
    if let Some(folder) = &chosen {
        claim(Path::new(folder))?;
    }
    *app.backup_folder
        .write()
        .unwrap_or_else(PoisonError::into_inner) = chosen;
    Ok(())
}

fn missing(folder: &Path) -> Error {
    Error::bad_request(format!(
        "The backup folder {} is missing. Plug its disk in, or choose another folder. (If this is the right folder, \
         make an empty file in it named {MARKER}.)",
        folder.display()
    ))
}

fn place(app: &App) -> BackupPlace {
    match chosen(app) {
        Some(folder) if !folder.join(MARKER).is_file() => BackupPlace::Missing,
        Some(folder) if !disk::shared(&folder, Path::new(&app.cfg.data_dir)) => {
            BackupPlace::OtherDisk
        }
        _ => BackupPlace::SameDisk,
    }
}

/// What the overview and the Backups page show.
pub(crate) async fn health(app: &App) -> Result<BackupHealth, Error> {
    let kept = app
        .db
        .read(|c| {
            let saved: Option<Vec<u8>> = c
                .query_row("SELECT value FROM meta WHERE key = 'kit_saved'", [], |r| {
                    r.get(0)
                })
                .optional()?;
            Ok(saved)
        })
        .await?;
    let kit_saved = !app.cfg.backup_encrypted
        || kept.is_some_and(|kept| {
            key(Path::new(&app.cfg.data_dir))
                .is_ok_and(|key| kept == Sha256::digest(key).as_slice())
        });
    Ok(BackupHealth {
        place: place(app) as i32,
        folder: folder(app).to_string_lossy().into_owned(),
        kit_saved,
    })
}

/// When the newest backup was made, for the health check; a chosen folder that is gone is an error.
pub(crate) async fn last_at(app: &App) -> Result<Option<i64>, Error> {
    match place(app) {
        BackupPlace::Missing => Err(missing(&folder(app))),
        BackupPlace::SameDisk | BackupPlace::OtherDisk => {
            Ok(list(app).await?.first().map(|last| last.at))
        }
    }
}

/// The emergency kit: a secret, never logged.
pub(crate) fn kit(app: &App) -> Result<String, Error> {
    let key = hex(&key(Path::new(&app.cfg.data_dir))?);
    let addresses = match reach::addresses(app).join(", ") {
        none if none.is_empty() => "none yet".to_owned(),
        some => some,
    };
    Ok(format!(
        "Oniontato emergency kit

This file is a secret. Whoever has it can read your server's backups. Keep it away from the
server's computer: on a USB stick, in a password manager, or printed.

{KIT_KEY} {key}

Server address: {addresses}
Backups are kept in: {}

To restore on any computer:
1. Get a backup file (its name ends in {SUFFIX}).
2. Install the Oniontato dashboard. On its first screen choose \"Restore from a backup\",
   then the backup file, then this file.
Without the dashboard:
   oniontato-server restore BACKUP --key THIS_FILE --data-dir AN_EMPTY_FOLDER

A backup brings back the server as it was when it was made. What changed since is not in it.
",
        folder(app).display()
    ))
}

/// Remembers that the kit of the key in use was saved.
pub(crate) async fn kit_saved(app: &App) -> Result<(), Error> {
    let print = Sha256::digest(key(Path::new(&app.cfg.data_dir))?).to_vec();
    app.db
        .write(move |c| {
            c.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('kit_saved', ?1)",
                [print],
            )?;
            Ok(())
        })
        .await
}

/// The bytes in a file or folder. What can't be read counts as nothing.
pub(crate) fn size(path: &Path) -> u64 {
    match std::fs::read_dir(path) {
        Ok(entries) => entries.flatten().map(|entry| size(&entry.path())).sum(),
        Err(_) => std::fs::metadata(path).map_or(0, |meta| meta.len()),
    }
}

/// A new file that only its owner may read.
fn private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

fn damaged(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// The blocks of one backup, written or read in order.
struct Blocks {
    cipher: Option<XChaCha20Poly1305>,
    header: [u8; HEADER],
    number: u64,
}

impl Blocks {
    fn new(header: [u8; HEADER], key: Option<[u8; 32]>) -> Self {
        Self {
            cipher: key.map(|key| XChaCha20Poly1305::new(&key.into())),
            header,
            number: 0,
        }
    }

    /// What the next block is bound to.
    fn bound(&mut self, last: bool) -> Vec<u8> {
        let number = self.number.to_be_bytes();
        self.number += 1;
        [&self.header[..], &number, &[u8::from(last)]].concat()
    }
}

struct Sealer<W> {
    out: W,
    blocks: Blocks,
    waiting: Vec<u8>,
}

impl<W: Write> Sealer<W> {
    fn new(mut out: W, key: Option<[u8; 32]>) -> Result<Self, Error> {
        let mut header = [0; HEADER];
        header[..5].copy_from_slice(MAGIC);
        header[5] = u8::from(key.is_some());
        header[6..].copy_from_slice(&random::<16>()?);
        out.write_all(&header)?;
        Ok(Self {
            out,
            blocks: Blocks::new(header, key),
            waiting: Vec::new(),
        })
    }

    fn block(&mut self, len: usize, last: bool) -> io::Result<()> {
        let plain: Vec<u8> = self.waiting.drain(..len).collect();
        let bound = self.blocks.bound(last);
        let body = match &self.blocks.cipher {
            Some(cipher) => {
                let nonce = random::<NONCE>().map_err(io::Error::other)?;
                let payload = Payload {
                    msg: &plain,
                    aad: &bound,
                };
                let sealed = cipher
                    .encrypt(XNonce::from_slice(&nonce), payload)
                    .map_err(|_| io::Error::other("the backup could not be sealed"))?;
                [&nonce[..], &sealed].concat()
            }
            None => plain,
        };
        self.out.write_all(&[u8::from(last)])?;
        self.out.write_all(&(body.len() as u32).to_be_bytes())?;
        self.out.write_all(&body)
    }

    fn finish(mut self) -> Result<W, Error> {
        self.block(self.waiting.len(), true)?;
        Ok(self.out)
    }

    /// One file of the server, by its path in the data folder.
    fn file(&mut self, name: &str, path: &Path) -> Result<(), Error> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        self.entry(name, size, file)
    }

    fn entry(&mut self, name: &str, size: u64, from: impl Read) -> Result<(), Error> {
        self.write_all(&(name.len() as u16).to_be_bytes())?;
        self.write_all(name.as_bytes())?;
        self.write_all(&size.to_be_bytes())?;
        if io::copy(&mut from.take(size), self)? != size {
            return Err(Error::internal("a file changed while it was backed up"));
        }
        Ok(())
    }
}

impl<W: Write> Write for Sealer<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.waiting.extend_from_slice(bytes);
        while self.waiting.len() > BLOCK {
            self.block(BLOCK, false)?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

struct Opener<R> {
    from: R,
    blocks: Blocks,
    ready: io::Cursor<Vec<u8>>,
    done: bool,
}

impl<R: Read> Opener<R> {
    fn new(mut from: R, key: Option<[u8; 32]>) -> Result<Self, Error> {
        let mut header = [0; HEADER];
        if from.read_exact(&mut header).is_err() || &header[..5] != MAGIC {
            return Err(Error::bad_request("That file is not an Oniontato backup."));
        }
        let key = match (header[5], key) {
            (0, None) => None,
            // Whoever can write where backups are kept could have put one of their own in its place.
            (0, Some(_)) => {
                return Err(Error::bad_request(
                    "This backup is not encrypted, so the key can't show that it is yours. If you trust it, restore it \
                     without --key.",
                ));
            }
            (_, Some(key)) => Some(key),
            (_, None) => {
                return Err(Error::bad_request(
                    "This backup is encrypted: give its key with --key.",
                ));
            }
        };
        Ok(Self {
            from,
            blocks: Blocks::new(header, key),
            ready: io::Cursor::default(),
            done: false,
        })
    }

    fn next_block(&mut self) -> io::Result<Vec<u8>> {
        let cut = |_| damaged("the backup is cut short");
        let mut head = [0; 5];
        self.from.read_exact(&mut head).map_err(cut)?;
        let last = head[0] == 1;
        let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        if len > BLOCK + SEALING {
            return Err(damaged("the backup is damaged"));
        }
        let mut body = vec![0; len];
        self.from.read_exact(&mut body).map_err(cut)?;
        let bound = self.blocks.bound(last);
        self.done = last;
        let Some(cipher) = &self.blocks.cipher else {
            return Ok(body);
        };
        let (nonce, sealed) = body
            .split_at_checked(NONCE)
            .ok_or_else(|| damaged("the backup is damaged"))?;
        let payload = Payload {
            msg: sealed,
            aad: &bound,
        };
        cipher
            .decrypt(XNonce::from_slice(nonce), payload)
            .map_err(|_| damaged("the key is wrong, or the backup was changed"))
    }
}

impl<R: Read> Read for Opener<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let n = self.ready.read(buf)?;
            if n > 0 || self.done || buf.is_empty() {
                return Ok(n);
            }
            self.ready = io::Cursor::new(self.next_block()?);
        }
    }
}

/// Whether an entry may be written where its name says.
fn expected(name: &str) -> bool {
    let parts: Vec<&str> = name.split('/').collect();
    match parts[..] {
        [DATABASE | SETTINGS] => true,
        ["blobs", file, index] => unhex::<16>(file).is_some() && index.parse::<u32>().is_ok(),
        _ => false,
    }
}

/// Reads every entry of a backup, giving each to `take`, which reads all of it.
fn entries(
    mut from: impl Read,
    mut take: impl FnMut(&str, &mut dyn Read) -> Result<u64, Error>,
) -> Result<(), Error> {
    loop {
        let mut len = [0; 2];
        if from.read(&mut len[..1])? == 0 {
            return Ok(());
        }
        from.read_exact(&mut len[1..])?;
        let mut name = vec![0; usize::from(u16::from_be_bytes(len))];
        from.read_exact(&mut name)?;
        let name = String::from_utf8(name)
            .ok()
            .filter(|name| name == MANIFEST || expected(name))
            .ok_or_else(|| damaged("the backup holds something unexpected"))?;
        let mut size = [0; 8];
        from.read_exact(&mut size)?;
        let size = u64::from_be_bytes(size);
        if take(&name, &mut (&mut from).take(size))? != size {
            return Err(damaged("the backup is cut short").into());
        }
    }
}

fn open(backup: &Path, key: Option<[u8; 32]>) -> Result<Opener<io::BufReader<File>>, Error> {
    Opener::new(io::BufReader::new(File::open(backup)?), key)
}

/// What a backup is of, after reading and checking all of it. Nothing is written.
pub fn inspect(backup: &Path, key: Option<[u8; 32]>) -> Result<BackupInfo, Error> {
    let mut info = BackupInfo::default();
    entries(open(backup, key)?, |name, from| {
        if name != MANIFEST {
            return Ok(io::copy(from, &mut io::sink())?);
        }
        let mut bytes = Vec::new();
        from.read_to_end(&mut bytes)?;
        info =
            BackupInfo::decode(bytes.as_slice()).map_err(|_| damaged("the backup is damaged"))?;
        Ok(bytes.len() as u64)
    })?;
    if i64::from(info.schema) > db::STEPS[db::STEPS.len() - 1].0 {
        return Err(Error::bad_request(
            "This backup was made by a newer server. Update this one first; nothing was changed.",
        ));
    }
    Ok(info)
}

/// What a data folder is restored over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occupied {
    /// Only an empty folder will do.
    Refuse,
    /// What is there is kept, under a dated name beside it.
    PutAside,
}

/// Writes every entry of a backup under `into`, then readies the database for clients that have seen later times.
fn unpack(from: impl Read, into: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(into.join("blobs"))?;
    entries(from, |name, from| {
        if name == MANIFEST {
            return Ok(io::copy(from, &mut io::sink())?);
        }
        let path = into.join(name);
        std::fs::create_dir_all(path.parent().unwrap_or(into))?;
        Ok(io::copy(from, &mut private(&path)?)?)
    })?;
    roll_back(&into.join(DATABASE))
}

/// What a server that goes back in time has to do for clients that did not.
pub(crate) fn roll_back(database: &Path) -> Result<(), Error> {
    let mut db = rusqlite::Connection::open(database)?;
    db.execute_batch("PRAGMA foreign_keys = OFF")?;
    oniontato_schema::migrate(&mut db, &db::STEPS)?;
    db.execute(
        "INSERT INTO sqlite_sequence (name, seq) SELECT 'mailbox', 0
         WHERE NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'mailbox')",
        [],
    )?;
    // Past everything given out since the backup, also after restoring it a second time: the clock only moves on.
    let now = system_ms();
    let floor: i64 = db.query_row(
        "UPDATE sqlite_sequence SET seq = max(seq + ?1, ?2) WHERE name = 'mailbox' RETURNING seq",
        [RESTORE_GAP, now << 20],
        |row| row.get(0),
    )?;
    db.execute(
        "UPDATE conversations SET last_seq = max(last_seq + ?1, ?2), epoch = 0",
        [RESTORE_GAP, now << 20],
    )?;
    db.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES ('restore_floor', ?1)",
        [floor],
    )?;
    db.execute(
        "UPDATE invites SET revoked_at = ?1 WHERE revoked_at IS NULL",
        params![now],
    )?;
    // Of the key packages, the ones handed out since the backup are used up, and one past its life would spoil the
    // whole commit it is in. The newest few are the likeliest to be good: they let a member who isn't back yet into
    // the new groups. Each app swaps its own for fresh ones when it signs in.
    db.execute(
        "DELETE FROM key_packages WHERE id NOT IN (SELECT id FROM
         (SELECT id, row_number() OVER (PARTITION BY device_id ORDER BY id DESC) AS place FROM key_packages
          WHERE claimed_conversation IS NULL AND created_at >= ?1) WHERE place <= ?2)",
        [now - PACKAGE_MS, PACKAGES_KEPT],
    )?;
    for forget in [
        // Signed out since, or not: every device proves itself again.
        "DELETE FROM sessions",
        // The groups start over (`epoch = 0` above); no commit of an old one is answered for.
        "DELETE FROM commits",
        "DELETE FROM lost_devices",
        // Said before the backup, they could be untrue again by now. What is not listed is kept, not deleted.
        "DELETE FROM removals",
    ] {
        db.execute(forget, [])?;
    }
    Ok(())
}

/// See `Session.restore_floor`.
pub(crate) async fn restore_floor(db: &Db) -> Result<u64, Error> {
    db.read(|c| {
        let floor: Option<i64> = c
            .query_row(
                "SELECT value FROM meta WHERE key = 'restore_floor'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(floor.unwrap_or(0).cast_unsigned())
    })
    .await
}

/// `path` with `suffix` on its last name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.components().as_path().as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Puts a backup into the folder `data_dir`; returns where what was there went. The server must not run on it.
/// Nothing is touched until all of the backup has been read and checked.
pub fn restore(
    backup: &Path,
    key: Option<[u8; 32]>,
    data_dir: &Path,
    occupied: Occupied,
) -> Result<Option<PathBuf>, Error> {
    let taken = match std::fs::read_dir(data_dir) {
        Ok(mut entries) => entries.next().is_some(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e.into()),
    };
    if taken && occupied == Occupied::Refuse {
        return Err(Error::bad_request(
            "Restore into an empty folder, or put what is there aside with --put-aside.",
        ));
    }
    if oniontato_schema::in_use(&data_dir.join(DATABASE)) {
        return Err(Error::bad_request(
            "A server is running on that folder. Stop it first.",
        ));
    }
    inspect(backup, key)?;
    // Built beside its place, or inside it when it is empty, where it may be a disk of its own.
    let staging = match taken {
        true => beside(data_dir, ".restoring"),
        false => data_dir.join("restoring"),
    };
    // Only a restore that was cut off leaves one.
    match persist(|| std::fs::remove_dir_all(&staging)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    // From here on the file stays open: it may be inside the folder that is about to move.
    let built = open(backup, key)
        .and_then(|from| unpack(from, &staging))
        .and_then(|()| {
            // Backups made from here on open with the same key.
            if let Some(key) = key {
                private(&staging.join(KEY_FILE))?.write_all(hex(&key).as_bytes())?;
            }
            Ok(())
        });
    if let Err(error) = built {
        std::fs::remove_dir_all(&staging)?;
        return Err(error);
    }
    if !taken {
        // The database last: until it is there, this is no server.
        let mut names: Vec<_> = std::fs::read_dir(&staging)?
            .map(|entry| Ok(entry?.file_name()))
            .collect::<io::Result<_>>()?;
        names.sort_by_key(|name| name == DATABASE);
        for name in names {
            persist(|| std::fs::rename(staging.join(&name), data_dir.join(&name)))?;
        }
        std::fs::remove_dir(staging)?;
        return Ok(None);
    }
    let date = jiff::Timestamp::from_millisecond(system_ms())
        .map_err(Error::internal)?
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .strftime("-before-restore-%Y-%m-%d-%H%M%S")
        .to_string();
    let aside = beside(data_dir, &date);
    persist(|| std::fs::rename(data_dir, &aside))?;
    if let Err(error) = persist(|| std::fs::rename(&staging, data_dir)) {
        persist(|| std::fs::rename(&aside, data_dir))?;
        persist(|| std::fs::remove_dir_all(&staging))?;
        return Err(error.into());
    }
    Ok(Some(aside))
}

/// Finished backups, newest first.
fn rows(folder: &Path) -> Result<Vec<BackupRow>, Error> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut rows: Vec<BackupRow> = entries
        .flatten()
        .filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            let at = file
                .strip_prefix(PREFIX)?
                .strip_suffix(SUFFIX)?
                .parse()
                .ok()?;
            Some(BackupRow {
                at,
                size: size(&entry.path()),
                file,
            })
        })
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.at));
    Ok(rows)
}

pub async fn list(app: &App) -> Result<Vec<BackupRow>, Error> {
    let folder = folder(app);
    tokio::task::spawn_blocking(move || rows(&folder))
        .await
        .map_err(Error::internal)?
}

/// Writes the archive of a copy of the database and of the chunks on disk now.
fn pack(
    data_dir: &Path,
    blobs: &Path,
    database: &Path,
    info: &BackupInfo,
    key: Option<[u8; 32]>,
    into: &Path,
) -> Result<(), Error> {
    let mut out = Sealer::new(io::BufWriter::new(private(into)?), key)?;
    let info = info.encode_to_vec();
    out.entry(MANIFEST, info.len() as u64, info.as_slice())?;
    out.file(DATABASE, database)?;
    let settings = data_dir.join(SETTINGS);
    if settings.exists() {
        out.file(SETTINGS, &settings)?;
    }
    for folder in std::fs::read_dir(blobs)? {
        let folder = folder?;
        // A file that expired meanwhile is no longer part of the server.
        let Ok(chunks) = std::fs::read_dir(folder.path()) else {
            continue;
        };
        for chunk in chunks {
            let chunk = chunk?;
            let name = format!(
                "blobs/{}/{}",
                folder.file_name().to_string_lossy(),
                chunk.file_name().to_string_lossy()
            );
            // Parts still being written have other names.
            if expected(&name) && chunk.path().exists() {
                out.file(&name, &chunk.path())?;
            }
        }
    }
    let file = out.finish()?.into_inner().map_err(Error::internal)?;
    file.sync_all()?;
    Ok(())
}

/// Makes a backup now, while the server runs, and drops the oldest beyond the number kept.
pub async fn run(app: &App) -> Result<BackupRow, Error> {
    let folder = folder(app);
    let data_dir = PathBuf::from(&app.cfg.data_dir);
    let at = app.now();
    let file = format!("{PREFIX}{at}{SUFFIX}");
    // One the owner chose is never made again: its disk may be unplugged.
    match place(app) {
        BackupPlace::Missing => return Err(missing(&folder)),
        BackupPlace::SameDisk | BackupPlace::OtherDisk => std::fs::create_dir_all(&folder)?,
    }
    let key = app
        .cfg
        .backup_encrypted
        .then(|| key(&data_dir))
        .transpose()?;
    // The plain copy of the database stays in the data folder, never where backups go.
    let database = data_dir.join(format!("backup-{}.db", hex(&random::<8>()?)));
    let copy = database.to_string_lossy().into_owned();
    let orgs = app
        .db
        .read(move |c| {
            c.execute("VACUUM INTO ?1", [copy])?;
            let orgs = c
                .prepare("SELECT name FROM orgs ORDER BY name")?
                .query_map([], |row| row.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            Ok(orgs)
        })
        .await?;
    let info = BackupInfo {
        at,
        schema: db::STEPS[db::STEPS.len() - 1].0 as u32,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        orgs,
    };
    let blobs = app.blobs.clone();
    let keep = app.cfg.backup_keep.max(1) as usize;
    tokio::task::spawn_blocking(move || {
        let partial = folder.join(format!("{file}.partial"));
        let done = folder.join(&file);
        let packed = pack(&data_dir, &blobs, &database, &info, key, &partial);
        persist(|| std::fs::remove_file(&database))?;
        if let Err(error) = packed {
            // It may not have been made.
            let _ = std::fs::remove_file(&partial);
            return Err(error);
        }
        persist(|| std::fs::rename(&partial, &done))?;
        for old in rows(&folder)?.into_iter().skip(keep) {
            persist(|| std::fs::remove_file(folder.join(&old.file)))?;
        }
        Ok(BackupRow {
            at,
            size: size(&done),
            file,
        })
    })
    .await
    .map_err(Error::internal)?
}

/// Removes what a backup cut off by a crash left behind: a plain copy of the database, or half an archive.
pub fn clean_up(app: &App) -> Result<(), Error> {
    for (folder, prefix, suffix) in [
        (PathBuf::from(&app.cfg.data_dir), "backup-", ".db"),
        (folder(app), PREFIX, ".partial"),
    ] {
        // There may be no backup folder yet.
        for entry in std::fs::read_dir(folder).into_iter().flatten() {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(prefix) && name.ends_with(suffix) {
                std::fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(())
}

/// Makes the backup the schedule asks for, if one is due. 0 hours turns the schedule off.
pub async fn run_if_due(app: &App) -> Result<(), Error> {
    // The copies made before updates hold what was deleted since: none stays longer than members are told backups do.
    let told = i64::from(crate::jobs::keeps(&app.cfg).backup_hours) * oniontato_policy::HOUR_MS;
    let longest = match told {
        0 => db::COPIES_FOR_MS,
        told => told.min(db::COPIES_FOR_MS),
    };
    let database = Path::new(&app.cfg.data_dir).join(DATABASE);
    oniontato_schema::expire(&database, db::COPIES, longest, app.now())?;
    let every = i64::from(app.cfg.backup_every_hours) * oniontato_policy::HOUR_MS;
    if every > 0
        && list(app)
            .await?
            .first()
            .is_none_or(|last| app.now() - last.at >= every)
    {
        run(app).await?;
    }
    Ok(())
}
