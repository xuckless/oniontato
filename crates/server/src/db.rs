//! One SQLite file (WAL), one connection, used from the blocking pool. `write` is one transaction.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use rusqlite::Connection;

use crate::Error;
use crate::stats::Recent;

/// Applied once, in order, when the database is new. Raise `SCHEMA_VERSION` and add a step to change it later.
const SCHEMA: [&str; 2] = [
    include_str!("schema/base.sql"),
    include_str!("schema/messaging.sql"),
];
const SCHEMA_VERSION: i64 = 1;

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    /// How long the latest writes took, waiting for the one before included.
    pub(crate) writes: Arc<Recent>,
}

impl Db {
    /// Opens or makes the database at `path`, readable by its owner only.
    pub fn open(path: &Path) -> Result<Self, Error> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .mode(0o600)
                .open(path)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::prepare(conn)
    }

    pub fn open_in_memory() -> Result<Self, Error> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut conn: Connection) -> Result<Self, Error> {
        conn.pragma_update(None, "foreign_keys", true)?;
        // What was answered must be on the disk when the power goes: FULL syncs the log at every commit, and on
        // macOS only a full sync gets it past the drive's own cache.
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "fullfsync", true)?;
        conn.pragma_update(None, "checkpoint_fullfsync", true)?;
        conn.pragma_update(None, "secure_delete", true)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(Error::internal("the database was made by a newer server"));
        }
        if version == 0 {
            let tx = conn.transaction()?;
            for step in SCHEMA {
                tx.execute_batch(step)?;
            }
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            writes: Arc::default(),
        })
    }

    pub async fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || f(&conn.lock().unwrap_or_else(PoisonError::into_inner)))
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
            let mut conn = conn.lock().unwrap_or_else(PoisonError::into_inner);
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
