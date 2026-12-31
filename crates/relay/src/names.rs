//! Which server key holds which name, and what the operator has revoked.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use oniontato_tunnel::wire::Refusal;
use rusqlite::{Connection, OptionalExtension, Result, params};

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS names (name TEXT PRIMARY KEY, key BLOB, revoked INTEGER NOT NULL DEFAULT 0);
    CREATE TABLE IF NOT EXISTS blocked (key BLOB PRIMARY KEY);
";

/// Safe to open while a relay is running: that is how the operator revokes.
pub struct Names(Mutex<Connection>);

impl Names {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(SCHEMA)?;
        Ok(Self(Mutex::new(db)))
    }

    /// First come, first served. `None`: `key` holds `name`.
    pub fn claim(&self, name: &str, key: &[u8; 32]) -> Result<Option<Refusal>> {
        let db = self.db();
        db.execute(
            "INSERT OR IGNORE INTO names (name, key)
             SELECT ?1, ?2 WHERE NOT EXISTS (SELECT 1 FROM blocked WHERE key = ?2)",
            params![name, key],
        )?;
        let row = db
            .query_row(
                "SELECT revoked OR EXISTS (SELECT 1 FROM blocked WHERE key = ?2), key IS ?2
                 FROM names WHERE name = ?1",
                params![name, key],
                |row| Ok((row.get::<_, bool>(0)?, row.get::<_, bool>(1)?)),
            )
            .optional()?;
        // No row after the insert means the key is blocked.
        Ok(match row {
            None | Some((true, _)) => Some(Refusal::Revoked),
            Some((false, false)) => Some(Refusal::NameTaken),
            Some((false, true)) => None,
        })
    }

    /// Takes `name` out of use. With `server`, the key holding it can't claim any other name either.
    pub fn revoke(&self, name: &str, server: bool) -> Result<()> {
        let db = self.db();
        db.execute(
            "INSERT INTO names (name, revoked) VALUES (?1, 1) ON CONFLICT (name) DO UPDATE SET revoked = 1",
            [name],
        )?;
        if server {
            db.execute(
                "INSERT OR IGNORE INTO blocked SELECT key FROM names WHERE name = ?1 AND key IS NOT NULL",
                [name],
            )?;
        }
        Ok(())
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
