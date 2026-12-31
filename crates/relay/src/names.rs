//! Which server key holds which name, and what the operator has revoked.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use oniontato_tunnel::wire::Refusal;
use rusqlite::{Connection, OptionalExtension, Result, params};

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS names (name TEXT PRIMARY KEY, key BLOB, revoked INTEGER NOT NULL DEFAULT 0);
    CREATE TABLE IF NOT EXISTS blocked (key BLOB PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS traffic (name TEXT PRIMARY KEY, day INTEGER NOT NULL, bytes INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS secret (one INTEGER PRIMARY KEY CHECK (one = 1), value BLOB NOT NULL);
";

/// Labels that mean something on a domain of their own, or would pass for the relay's operator.
const RESERVED: &[&str] = &[
    "abuse",
    "admin",
    "api",
    "autoconfig",
    "autodiscover",
    "ftp",
    "imap",
    "localhost",
    "mail",
    "ns",
    "ns1",
    "ns2",
    "oniontato",
    "pop",
    "postmaster",
    "relay",
    "root",
    "security",
    "smtp",
    "status",
    "support",
    "webmail",
    "wpad",
    "www",
];

/// One DNS label in lowercase that is not reserved. `xn--` labels are refused: they display as other letters.
fn allowed(name: &str) -> bool {
    (2..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.starts_with("xn--")
        && !RESERVED.contains(&name)
}

/// Safe to open while a relay is running: that is how the operator revokes.
pub struct Names(Mutex<Connection>);

impl Names {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(SCHEMA)?;
        Ok(Self(Mutex::new(db)))
    }

    /// What QUIC stateless resets are made with: drawn once and kept, so that a restarted relay can still say that it
    /// no longer knows a connection. Who reads it can end a tunnel, not read one.
    pub fn reset_secret(&self) -> Result<[u8; 32]> {
        let mut drawn = [0; 32];
        aws_lc_rs::rand::fill(&mut drawn)
            .map_err(|_| rusqlite::Error::ToSqlConversionFailure("no randomness".into()))?;
        let db = self.db();
        db.execute(
            "INSERT OR IGNORE INTO secret (one, value) VALUES (1, ?1)",
            [drawn],
        )?;
        db.query_row("SELECT value FROM secret", [], |row| row.get(0))
    }

    /// First come, first served. `None`: `key` holds `name`. `may_take` is asked before a free name is taken.
    pub fn claim(
        &self,
        name: &str,
        key: &[u8; 32],
        may_take: impl FnOnce() -> bool,
    ) -> Result<Option<Refusal>> {
        if !allowed(name) {
            return Ok(Some(Refusal::BadName));
        }
        let db = self.db();
        let held = db
            .query_row(
                "SELECT revoked, key IS ?2 FROM names WHERE name = ?1",
                params![name, key],
                |row| Ok((row.get::<_, bool>(0)?, row.get::<_, bool>(1)?)),
            )
            .optional()?;
        let blocked: bool = db.query_row(
            "SELECT EXISTS (SELECT 1 FROM blocked WHERE key = ?1)",
            [key],
            |row| row.get(0),
        )?;
        Ok(match held {
            _ if blocked => Some(Refusal::Revoked),
            Some((true, _)) => Some(Refusal::Revoked),
            Some((false, false)) => Some(Refusal::NameTaken),
            Some((false, true)) => None,
            None if !may_take() => Some(Refusal::Limit),
            None => {
                db.execute(
                    "INSERT INTO names (name, key) VALUES (?1, ?2)",
                    params![name, key],
                )?;
                None
            }
        })
    }

    /// The bytes counted for `name` on `day`.
    pub fn traffic(&self, name: &str, day: u64) -> Result<u64> {
        let bytes = self
            .db()
            .query_row(
                "SELECT bytes FROM traffic WHERE name = ?1 AND day = ?2",
                params![name, day.cast_signed()],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        Ok(bytes.map_or(0, i64::cast_unsigned))
    }

    pub fn save_traffic(&self, name: &str, day: u64, bytes: u64) -> Result<()> {
        self.db().execute(
            "INSERT INTO traffic (name, day, bytes) VALUES (?1, ?2, ?3)
             ON CONFLICT (name) DO UPDATE SET day = ?2, bytes = ?3",
            params![name, day.cast_signed(), bytes.cast_signed()],
        )?;
        Ok(())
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
