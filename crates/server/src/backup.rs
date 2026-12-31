//! Backups: one file each, holding a consistent copy of the database, the file chunks and the settings, sealed with a
//! key that the owner can keep elsewhere.
//!
//! A backup is `MAGIC, sealed (0 or 1), 16 random bytes`, then blocks of `last (0 or 1), length, body`. A sealed body is
//! a nonce and XChaCha20-Poly1305 bound to the header, the block's number and `last`, so that no block can be changed,
//! moved, dropped or taken from another backup. The blocks' contents are entries of `path length, path, size, bytes`.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use oniontato_admin_api::BackupRow;

use crate::app::{App, hex, random, secret_file, unhex};
use crate::{Error, db};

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
/// Jumped over on a restore: clients remember numbers that the server gave out after the backup was made.
const RESTORE_GAP: i64 = 1 << 32;

/// The key that seals this server's backups, made on first use.
pub fn key(data_dir: &Path) -> Result<[u8; 32], Error> {
    read_key(&secret_file(&data_dir.join(KEY_FILE))?)
}

/// A key as `backup-key` prints it.
pub fn read_key(text: &str) -> Result<[u8; 32], Error> {
    unhex(text.trim()).ok_or_else(|| Error::bad_request("That is not a backup key."))
}

fn folder(app: &App) -> PathBuf {
    match &app.cfg.backup_folder {
        Some(folder) => PathBuf::from(folder),
        None => Path::new(&app.cfg.data_dir).join("backups"),
    }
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
    fn entry(&mut self, name: &str, path: &Path) -> Result<(), Error> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        self.write_all(&(name.len() as u16).to_be_bytes())?;
        self.write_all(name.as_bytes())?;
        self.write_all(&size.to_be_bytes())?;
        if io::copy(&mut file.take(size), self)? != size {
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

/// Writes every entry of a backup under `into`, then readies the database for clients that have seen later times.
fn unpack(mut from: impl Read, into: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(into.join("blobs"))?;
    loop {
        let mut len = [0; 2];
        if from.read(&mut len[..1])? == 0 {
            break;
        }
        from.read_exact(&mut len[1..])?;
        let mut name = vec![0; usize::from(u16::from_be_bytes(len))];
        from.read_exact(&mut name)?;
        let name = String::from_utf8(name)
            .ok()
            .filter(|name| expected(name))
            .ok_or_else(|| damaged("the backup holds something unexpected"))?;
        let mut size = [0; 8];
        from.read_exact(&mut size)?;
        let size = u64::from_be_bytes(size);
        let path = into.join(name);
        std::fs::create_dir_all(path.parent().unwrap_or(into))?;
        if io::copy(&mut (&mut from).take(size), &mut private(&path)?)? != size {
            return Err(damaged("the backup is cut short").into());
        }
    }
    let db = rusqlite::Connection::open(into.join(DATABASE))?;
    db.execute(
        "INSERT INTO sqlite_sequence (name, seq) SELECT 'mailbox', 0
         WHERE NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'mailbox')",
        [],
    )?;
    for jump in [
        "UPDATE sqlite_sequence SET seq = seq + ?1 WHERE name = 'mailbox'",
        "UPDATE conversations SET last_seq = last_seq + ?1",
    ] {
        db.execute(jump, [RESTORE_GAP])?;
    }
    Ok(())
}

/// Puts a backup into the empty folder `data_dir`. The server must not be running on that folder.
pub fn restore(backup: &Path, key: Option<[u8; 32]>, data_dir: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(data_dir)?;
    if std::fs::read_dir(data_dir)?.next().is_some() {
        return Err(Error::bad_request("Restore into an empty folder."));
    }
    let from = Opener::new(io::BufReader::new(File::open(backup)?), key)?;
    // Built beside its place and moved in once all of it has been read and checked.
    let staging = data_dir.join("restoring");
    if let Err(error) = unpack(from, &staging) {
        std::fs::remove_dir_all(&staging)?;
        return Err(error);
    }
    for entry in std::fs::read_dir(&staging)? {
        let entry = entry?;
        std::fs::rename(entry.path(), data_dir.join(entry.file_name()))?;
    }
    std::fs::remove_dir(staging)?;
    // Backups made from here on open with the same key.
    if let Some(key) = key {
        private(&data_dir.join(KEY_FILE))?.write_all(hex(&key).as_bytes())?;
    }
    Ok(())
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
    key: Option<[u8; 32]>,
    into: &Path,
) -> Result<(), Error> {
    let mut out = Sealer::new(io::BufWriter::new(private(into)?), key)?;
    out.entry(DATABASE, database)?;
    let settings = data_dir.join(SETTINGS);
    if settings.exists() {
        out.entry(SETTINGS, &settings)?;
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
                out.entry(&name, &chunk.path())?;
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
    std::fs::create_dir_all(&folder)?;
    let key = app
        .cfg
        .backup_encrypted
        .then(|| key(&data_dir))
        .transpose()?;
    // The plain copy of the database stays in the data folder, never where backups go.
    let database = data_dir.join(format!("backup-{}.db", hex(&random::<8>()?)));
    let copy = database.to_string_lossy().into_owned();
    app.db
        .read(move |c| {
            c.execute("VACUUM INTO ?1", [copy])?;
            Ok(())
        })
        .await?;
    let blobs = app.blobs.clone();
    let keep = app.cfg.backup_keep.max(1) as usize;
    tokio::task::spawn_blocking(move || {
        let partial = folder.join(format!("{file}.partial"));
        let done = folder.join(&file);
        let packed = pack(&data_dir, &blobs, &database, key, &partial);
        std::fs::remove_file(&database)?;
        if let Err(error) = packed {
            // It may not have been made.
            let _ = std::fs::remove_file(&partial);
            return Err(error);
        }
        std::fs::rename(partial, &done)?;
        for old in rows(&folder)?.into_iter().skip(keep) {
            std::fs::remove_file(folder.join(old.file))?;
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
