//! One SQLite file (WAL), one connection, used from the blocking pool. `write` is one transaction.
//!
//! Opening brings an older database up to date (see `oniontato_schema`): copied first, and on trial until the server
//! has checked itself, before anyone is let in.

use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use oniontato_schema::{DAY_MS, Opened, Schema, Trial};
use rusqlite::Connection;

use crate::Error;
use crate::app::system_ms;
use crate::stats::Recent;

/// The schema, one step for each version of it. Released steps never change: add one.
pub const STEPS: [(i64, &str); 5] = [
    (
        1,
        concat!(
            include_str!("schema/base.sql"),
            include_str!("schema/messaging.sql")
        ),
    ),
    (2, include_str!("schema/removals.sql")),
    (3, include_str!("schema/recovery.sql")),
    (4, include_str!("schema/quic.sql")),
    (5, include_str!("schema/directory.sql")),
];
/// Copies made before updates that stay, and for how long at most.
pub(crate) const COPIES: usize = 2;
pub(crate) const COPIES_FOR_MS: i64 = 7 * DAY_MS;

/// What holds the file while it is open.
enum Held {
    /// In memory, or closed.
    Nothing,
    Ready(#[allow(dead_code)] File),
    OnTrial(Trial),
}

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    held: Arc<Mutex<Held>>,
    /// How long the latest writes took, waiting for the one before included.
    pub(crate) writes: Arc<Recent>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Db {
    /// Opens or makes the database at `path`, readable by its owner only.
    pub fn open(path: &Path) -> Result<Self, Error> {
        Self::open_with(path, &STEPS)
    }

    /// [`Db::open`] as a server with these steps would: for tests of updates.
    pub fn open_with(path: &Path, steps: &[(i64, &str)]) -> Result<Self, Error> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .mode(0o600)
                .open(path)?;
        }
        let schema = Schema {
            steps,
            program: env!("CARGO_PKG_VERSION"),
            beside: &[crate::config::FILE],
            keep: COPIES,
            keep_ms: COPIES_FOR_MS,
        };
        let opened = oniontato_schema::open(path, &schema, system_ms())?;
        let held = match opened {
            Opened::Ready(file) => Held::Ready(file),
            Opened::OnTrial(trial) => Held::OnTrial(trial),
        };
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::prepare(conn, held)
    }

    pub fn open_in_memory() -> Result<Self, Error> {
        let mut conn = Connection::open_in_memory()?;
        oniontato_schema::migrate(&mut conn, &STEPS)?;
        Self::prepare(conn, Held::Nothing)
    }

    fn prepare(conn: Connection, held: Held) -> Result<Self, Error> {
        conn.pragma_update(None, "foreign_keys", true)?;
        // What was answered must be on the disk when the power goes: FULL syncs the log at every commit, and on
        // macOS only a full sync gets it past the drive's own cache.
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "fullfsync", true)?;
        conn.pragma_update(None, "checkpoint_fullfsync", true)?;
        conn.pragma_update(None, "secure_delete", true)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            held: Arc::new(Mutex::new(held)),
            writes: Arc::default(),
        })
    }

    /// Lets go of the file, as the death of this process would: for tests, which crash a server whose memory stays.
    pub fn let_go(&self) {
        if let Err(error) = self.close() {
            log::error!("closing the database: {error}");
        }
        *lock(&self.held) = Held::Nothing;
    }

    /// Closes the database for every clone: Windows neither replaces nor deletes a file that is held. What still asks
    /// finds an empty database.
    fn close(&self) -> rusqlite::Result<()> {
        *lock(&self.conn) = Connection::open_in_memory()?;
        Ok(())
    }

    /// The update waiting to be judged, if opening made one. Judge it with [`Db::passed`] or [`Db::failed`].
    pub(crate) fn trial(&self) -> Option<Trial> {
        let mut held = lock(&self.held);
        match std::mem::replace(&mut *held, Held::Nothing) {
            Held::OnTrial(trial) => Some(trial),
            other => {
                *held = other;
                None
            }
        }
    }

    pub(crate) fn passed(&self, trial: Trial) -> Result<(), Error> {
        *lock(&self.held) = Held::Ready(trial.passed()?);
        Ok(())
    }

    /// Closes the database and puts back what was there before the update.
    pub(crate) fn failed(&self, trial: Trial, why: Error) -> Error {
        // Without closing it nothing may be put back; the next start does it.
        if self.close().is_err() {
            return why;
        }
        trial.failed(why).into()
    }

    pub async fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || f(&lock(&conn)))
            .await
            .map_err(Error::internal)?
    }

    /// Writes the log back into the database and empties it. With `secure_delete`, what was deleted is then in neither.
    pub async fn checkpoint(&self) -> Result<(), Error> {
        self.read(|c| Ok(c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?))
            .await
    }

    /// Runs `f` in one transaction: an error rolls everything back.
    pub async fn write<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let conn = Arc::clone(&self.conn);
        let (writes, asked) = (Arc::clone(&self.writes), Instant::now());
        tokio::task::spawn_blocking(move || {
            let mut conn = lock(&conn);
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let value = f(&tx)?;
            tx.commit()?;
            writes.add(asked.elapsed());
            Ok(value)
        })
        .await
        .map_err(Error::internal)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_commit_is_on_the_disk_before_it_counts() {
        let dir = tempfile::tempdir().expect("a folder");
        let db = Db::open(&dir.path().join("a.db")).expect("opened");
        for (pragma, value) in [("synchronous", 2), ("fullfsync", 1)] {
            let sql = format!("PRAGMA {pragma}");
            let set = db.read(move |c| Ok(c.query_row(&sql, [], |r| r.get::<_, i64>(0))?));
            assert_eq!(set.await.expect("read"), value, "{pragma}");
        }
    }
}
