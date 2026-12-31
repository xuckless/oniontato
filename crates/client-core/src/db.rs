//! One SQLite file for each account. Every value is sealed with the storage key; row keys are ids and are not.

use std::{
    fs::File,
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};

use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce, aead::Aead, aead::Payload};
use oniontato_crypto::Core;
use oniontato_schema::{DAY_MS, Opened, Schema};
use rusqlite::{Connection, OptionalExtension, params};
use zeroize::Zeroizing;

use crate::ctx::Error;

const NONCE: usize = 24;

/// One step for each version of the database. Released steps never change: add one.
const STEPS: [(i64, &str); 1] = [(
    1,
    // Databases from before versions have these tables already.
    "CREATE TABLE IF NOT EXISTS meta (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS meta_ord ON meta (ord);
     CREATE TABLE IF NOT EXISTS crypto (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS crypto_ord ON crypto (ord);
     CREATE TABLE IF NOT EXISTS members (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS members_ord ON members (ord);
     CREATE TABLE IF NOT EXISTS conversations (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS conversations_ord ON conversations (ord);
     CREATE TABLE IF NOT EXISTS messages (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS messages_ord ON messages (ord);
     CREATE TABLE IF NOT EXISTS seqs (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS seqs_ord ON seqs (ord);
     CREATE TABLE IF NOT EXISTS outbox (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS outbox_ord ON outbox (ord);
     CREATE TABLE IF NOT EXISTS timers (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS timers_ord ON timers (ord);
     CREATE TABLE IF NOT EXISTS files (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS files_ord ON files (ord);
     CREATE TABLE IF NOT EXISTS local_files (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS local_files_ord ON local_files (ord);
     CREATE TABLE IF NOT EXISTS devices (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS devices_ord ON devices (ord);
     CREATE TABLE IF NOT EXISTS commits (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS commits_ord ON commits (ord);
     CREATE TABLE IF NOT EXISTS extra (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS extra_ord ON extra (ord);
     CREATE TABLE IF NOT EXISTS accepted (k BLOB PRIMARY KEY, ord INTEGER NOT NULL DEFAULT 0, v BLOB NOT NULL);
     CREATE INDEX IF NOT EXISTS accepted_ord ON accepted (ord);
",
)];
/// How long the copy made before an update stays at most: signing in with the updated database removes it.
const COPY_FOR_MS: i64 = 7 * DAY_MS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Table {
    /// Account facts, preferences and settings, by name.
    Meta,
    /// The crypto core's records, by their own keys.
    Crypto,
    Members,
    Conversations,
    /// `conversation || message key`, ordered by `sent_at`.
    Messages,
    /// `conversation || seq (big endian)` to the message key.
    Seqs,
    /// What the server has not accepted yet: key to `messages::Outgoing`, ordered by when it was written.
    Outbox,
    /// `conversation || message key`, ordered by when it disappears.
    Timers,
    /// File id to the protobuf `Attachment`, which holds the file's key.
    Files,
    /// File id to the path of the downloaded copy, as UTF-8.
    LocalFiles,
    /// Device id to the user id whose account key certified it.
    Devices,
    /// Conversation to the encoded `SendCommit` the server has not answered yet.
    Commits,
    /// For the feature modules.
    Extra,
    /// Actions taken on and not yet carried out, oldest first.
    Accepted,
}

impl Table {
    #[cfg(test)]
    const ALL: [Self; 14] = [
        Self::Meta,
        Self::Crypto,
        Self::Members,
        Self::Conversations,
        Self::Messages,
        Self::Seqs,
        Self::Outbox,
        Self::Timers,
        Self::Files,
        Self::LocalFiles,
        Self::Devices,
        Self::Commits,
        Self::Extra,
        Self::Accepted,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Meta => "meta",
            Self::Crypto => "crypto",
            Self::Members => "members",
            Self::Conversations => "conversations",
            Self::Messages => "messages",
            Self::Seqs => "seqs",
            Self::Outbox => "outbox",
            Self::Timers => "timers",
            Self::Files => "files",
            Self::LocalFiles => "local_files",
            Self::Devices => "devices",
            Self::Commits => "commits",
            Self::Extra => "extra",
            Self::Accepted => "accepted",
        }
    }
}

/// Clones share the connection.
#[derive(Clone)]
pub(crate) struct Db {
    conn: Arc<Mutex<Connection>>,
    cipher: Arc<XChaCha20Poly1305>,
    /// The lock on a database on disk: keeps another program from updating it while it is open.
    held: Arc<Mutex<Option<File>>>,
}

fn storage(error: impl std::fmt::Display) -> Error {
    Error::Storage(error.to_string())
}

impl Db {
    /// Brings an older database up to date first; a copy of it, sealed as it is, stays beside it for a while.
    pub(crate) fn open(path: &Path, key: &[u8; 32]) -> Result<Self, Error> {
        Self::open_with(path, key, &STEPS, env!("CARGO_PKG_VERSION"))
    }

    fn open_with(
        path: &Path,
        key: &[u8; 32],
        steps: &[(i64, &str)],
        program: &str,
    ) -> Result<Self, Error> {
        let schema = Schema {
            steps,
            program,
            beside: &[],
            keep: 1,
            keep_ms: COPY_FOR_MS,
        };
        let now = std::time::SystemTime::UNIX_EPOCH
            .elapsed()
            .map_or(0, |since| since.as_millis() as i64);
        let held = match oniontato_schema::open(path, &schema, now).map_err(storage)? {
            Opened::Ready(file) => file,
            // Its check has passed, and there is nothing else to ask of it.
            Opened::OnTrial(trial) => trial.passed().map_err(storage)?,
        };
        let conn = Connection::open(path).map_err(storage)?;
        Self::with(conn, key, Some(held))
    }

    /// For an account that leaves no trace: nothing of it reaches the disk, temporary tables included.
    pub(crate) fn in_memory(key: &[u8; 32]) -> Result<Self, Error> {
        let mut conn = Connection::open_in_memory().map_err(storage)?;
        conn.execute_batch("PRAGMA temp_store = MEMORY;")
            .map_err(storage)?;
        oniontato_schema::migrate(&mut conn, &STEPS).map_err(storage)?;
        Self::with(conn, key, None)
    }

    fn with(conn: Connection, key: &[u8; 32], held: Option<File>) -> Result<Self, Error> {
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
            .map_err(storage)?;
        // What waits to be sent is promised to the person, also through a power cut: the log is synced at every
        // commit, on macOS past the drive's own cache.
        conn.execute_batch(
            "PRAGMA secure_delete = ON; PRAGMA synchronous = FULL; PRAGMA fullfsync = ON;
             PRAGMA checkpoint_fullfsync = ON;",
        )
        .map_err(storage)?;
        let cipher = XChaCha20Poly1305::new_from_slice(key).map_err(storage)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            cipher: Arc::new(cipher),
            held: Arc::new(Mutex::new(held)),
        })
    }

    /// Lets go of a database's files, in every clone at once: Windows deletes nothing that is held, and a task asked
    /// to end has not ended yet. What still asks finds an empty database. One in memory has no files and stays.
    pub(crate) fn close(&self) {
        let held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if held.is_none() {
            return;
        }
        match Connection::open_in_memory() {
            Ok(empty) => drop(std::mem::replace(&mut *self.lock(), empty)),
            Err(error) => log::error!("closing a database: {error}"),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves SQLite itself consistent.
        self.conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn aad(table: Table, key: &[u8]) -> Vec<u8> {
        [table.name().as_bytes(), &[0], key].concat()
    }

    fn seal(&self, table: Table, key: &[u8], value: &[u8]) -> Result<Vec<u8>, Error> {
        let mut nonce = [0u8; NONCE];
        getrandom::getrandom(&mut nonce).map_err(storage)?;
        let aad = Self::aad(table, key);
        let sealed = self
            .cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: value,
                    aad: &aad,
                },
            )
            .map_err(|_| storage("could not seal a record"))?;
        Ok([nonce.as_slice(), &sealed].concat())
    }

    fn unseal(&self, table: Table, key: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
        let (nonce, body) = sealed
            .split_at_checked(NONCE)
            .ok_or_else(|| storage("a record is cut short"))?;
        let aad = Self::aad(table, key);
        self.cipher
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: body,
                    aad: &aad,
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| storage("a record does not open with this key"))
    }

    pub(crate) fn write(
        &self,
        table: Table,
        key: &[u8],
        ord: i64,
        value: &[u8],
    ) -> Result<(), Error> {
        let sealed = self.seal(table, key, value)?;
        let sql = format!(
            "INSERT INTO {} (k, ord, v) VALUES (?1, ?2, ?3) ON CONFLICT (k) DO UPDATE SET ord = ?2, v = ?3",
            table.name()
        );
        self.lock()
            .execute(&sql, params![key, ord, sealed])
            .map(drop)
            .map_err(storage)
    }

    /// Writes (`Some`) and removes (`None`) rows in one transaction, in order.
    pub(crate) fn apply(
        &self,
        table: Table,
        rows: impl IntoIterator<Item = (Vec<u8>, Option<Vec<u8>>)>,
    ) -> Result<(), Error> {
        let name = table.name();
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(storage)?;
        for (key, value) in rows {
            match value {
                Some(value) => tx.execute(
                    &format!("INSERT INTO {name} (k, v) VALUES (?1, ?2) ON CONFLICT (k) DO UPDATE SET v = ?2"),
                    params![key, self.seal(table, &key, &value)?],
                ),
                None => tx.execute(&format!("DELETE FROM {name} WHERE k = ?1"), params![key]),
            }
            .map_err(storage)?;
        }
        tx.commit().map_err(storage)
    }

    /// Stores what the crypto core changed, all or nothing. Hold the core until this returns, so saves keep its order.
    pub(crate) fn persist(&self, core: &mut Core) -> Result<(), Error> {
        core.persist(|m| {
            self.apply(
                Table::Crypto,
                m.into_iter().map(|m| (m.key.into_bytes(), m.value)),
            )
        })
    }

    pub(crate) fn remove(&self, table: Table, key: &[u8]) -> Result<(), Error> {
        let sql = format!("DELETE FROM {} WHERE k = ?1", table.name());
        self.lock()
            .execute(&sql, params![key])
            .map(drop)
            .map_err(storage)
    }

    /// Removes every row whose key starts with `prefix`.
    pub(crate) fn remove_prefix(&self, table: Table, prefix: &[u8]) -> Result<(), Error> {
        let sql = format!("DELETE FROM {} WHERE substr(k, 1, ?2) = ?1", table.name());
        self.lock()
            .execute(&sql, params![prefix, prefix.len() as i64])
            .map(drop)
            .map_err(storage)
    }

    pub(crate) fn read(&self, table: Table, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        let sql = format!("SELECT v FROM {} WHERE k = ?1", table.name());
        let sealed: Option<Vec<u8>> = self
            .lock()
            .query_row(&sql, params![key], |row| row.get(0))
            .optional()
            .map_err(storage)?;
        sealed
            .map(|sealed| self.unseal(table, key, &sealed).map(|v| v.to_vec()))
            .transpose()
    }

    fn rows(
        &self,
        table: Table,
        sql: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> Result<Vec<Row>, Error> {
        let raw: Vec<(Vec<u8>, Vec<u8>)> = {
            let conn = self.lock();
            let mut statement = conn.prepare(sql).map_err(storage)?;
            let rows = statement
                .query_map(args, |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(storage)?;
            rows.collect::<Result<_, _>>().map_err(storage)?
        };
        raw.into_iter()
            .map(|(key, sealed)| {
                let value = self.unseal(table, &key, &sealed)?.to_vec();
                Ok(Row { key, value })
            })
            .collect()
    }

    /// Every row, ordered by `ord`.
    pub(crate) fn scan(&self, table: Table) -> Result<Vec<Row>, Error> {
        self.rows(
            table,
            &format!("SELECT k, v FROM {} ORDER BY ord, rowid", table.name()),
            &[],
        )
    }

    /// The rows with keys from `from` to `to`, in key order.
    pub(crate) fn between(&self, table: Table, from: &[u8], to: &[u8]) -> Result<Vec<Row>, Error> {
        let sql = format!(
            "SELECT k, v FROM {} WHERE k BETWEEN ?1 AND ?2 ORDER BY k",
            table.name()
        );
        self.rows(table, &sql, &[&from, &to])
    }

    /// The smallest `ord` of a table.
    pub(crate) fn first(&self, table: Table) -> Result<Option<i64>, Error> {
        let sql = format!("SELECT min(ord) FROM {}", table.name());
        self.lock()
            .query_row(&sql, [], |row| row.get(0))
            .map_err(storage)
    }

    /// The newest `limit` rows under `prefix` with `ord < before`, oldest first, and whether older ones remain.
    pub(crate) fn page(
        &self,
        table: Table,
        prefix: &[u8],
        before: i64,
        limit: usize,
    ) -> Result<(Vec<Row>, bool), Error> {
        let sql = format!(
            "SELECT k, v FROM {} WHERE substr(k, 1, ?2) = ?1 AND ord < ?3 ORDER BY ord DESC, rowid DESC LIMIT ?4",
            table.name()
        );
        let len = prefix.len() as i64;
        let wanted = limit.saturating_add(1) as i64;
        let mut rows = self.rows(table, &sql, &[&prefix, &len, &before, &wanted])?;
        let more = rows.len() > limit;
        rows.truncate(limit);
        rows.reverse();
        Ok((rows, more))
    }
}

pub(crate) struct Row {
    pub key: Vec<u8>,
    pub value: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_sealed_and_bound_to_their_place() {
        let db = Db::in_memory(&[7; 32]).unwrap();
        db.write(Table::Meta, b"name", 0, b"potato").unwrap();
        assert_eq!(db.read(Table::Meta, b"name").unwrap().unwrap(), b"potato");

        let sealed: Vec<u8> = db
            .lock()
            .query_row("SELECT v FROM meta", [], |r| r.get(0))
            .unwrap();
        assert!(!sealed.windows(6).any(|w| w == b"potato"));

        // Moved to another key, it no longer opens.
        db.lock().execute("UPDATE meta SET k = x'00'", []).unwrap();
        assert!(db.read(Table::Meta, &[0]).is_err());
    }

    #[test]
    fn an_older_or_newer_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        // As it was before databases had versions: the tables and no number.
        let db = Db::open(&path, &[7; 32]).unwrap();
        db.write(Table::Meta, b"name", 0, b"potato").unwrap();
        db.lock()
            .execute_batch("PRAGMA user_version = 0; DROP TABLE ran_by;")
            .unwrap();
        drop(db);
        let next = [STEPS[0], (2, "ALTER TABLE meta ADD COLUMN w BLOB")];
        for (steps, program) in [(&STEPS[..], "1"), (&next[..], "2")] {
            let db = Db::open_with(&path, &[7; 32], steps, program).unwrap();
            let value = db.read(Table::Meta, b"name").unwrap();
            assert_eq!(value.unwrap(), b"potato", "{program}");
            for table in Table::ALL {
                db.scan(table).unwrap();
            }
        }
        // The one copy kept is from before the last update, sealed as the database is.
        let copies = oniontato_schema::folder(&path);
        let copy = std::fs::read_dir(&copies)
            .unwrap()
            .flatten()
            .find(|entry| entry.path().is_dir())
            .unwrap()
            .path()
            .join("a.db");
        let bytes = std::fs::read(&copy).unwrap();
        assert!(!bytes.windows(6).any(|w| w == b"potato"));
        assert_eq!(
            Db::open_with(&copy, &[7; 32], &STEPS, "1")
                .unwrap()
                .read(Table::Meta, b"name")
                .unwrap()
                .unwrap(),
            b"potato"
        );
        let refused = Db::open(&path, &[7; 32]).err().unwrap();
        assert!(refused.to_string().contains("newer version"), "{refused}");
    }

    #[test]
    fn a_commit_is_on_the_disk_before_it_counts() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("a.db"), &[7; 32]).unwrap();
        for (pragma, value) in [("synchronous", 2), ("fullfsync", 1)] {
            let sql = format!("PRAGMA {pragma}");
            let set: i64 = db.lock().query_row(&sql, [], |r| r.get(0)).unwrap();
            assert_eq!(set, value, "{pragma}");
        }
    }

    #[test]
    fn pages_go_backwards_from_the_newest() {
        let db = Db::in_memory(&[1; 32]).unwrap();
        for i in 0..5u8 {
            db.write(Table::Messages, &[b'a', i], i64::from(i), &[i])
                .unwrap();
        }
        db.write(Table::Messages, b"bz", 9, b"other").unwrap();
        let (rows, more) = db.page(Table::Messages, b"a", i64::MAX, 2).unwrap();
        assert_eq!(rows.iter().map(|r| r.value[0]).collect::<Vec<_>>(), [3, 4]);
        assert!(more);
        let (rows, more) = db.page(Table::Messages, b"a", 3, 10).unwrap();
        assert_eq!(rows.len(), 3);
        assert!(!more);
        for (from, to, wanted) in [(1, 3, vec![1, 2, 3]), (4, 9, vec![4]), (3, 2, vec![])] {
            let rows = db
                .between(Table::Messages, &[b'a', from], &[b'a', to])
                .unwrap();
            assert_eq!(rows.iter().map(|r| r.value[0]).collect::<Vec<_>>(), wanted);
        }
        db.remove_prefix(Table::Messages, b"a").unwrap();
        assert_eq!(db.scan(Table::Messages).unwrap().len(), 1);
        assert_eq!(db.first(Table::Messages).unwrap(), Some(9));
        assert_eq!(db.first(Table::Timers).unwrap(), None);
    }
}
