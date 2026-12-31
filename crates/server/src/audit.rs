//! What admins changed, and (when the org asks for it) who connected from where.

use std::net::IpAddr;

use oniontato_admin_api::AuditRow;
use oniontato_policy::{DAY_MS, keys};
use rusqlite::{Connection, params};

use crate::app::App;
use crate::{Error, policy};

/// Writes an audit entry, if the org keeps a log. Call it inside the change's transaction. An empty `who` is the
/// server owner, from the dashboard.
pub(crate) fn record(
    c: &Connection,
    org: [u8; 16],
    who: &str,
    what: &str,
    now: i64,
) -> Result<(), Error> {
    if !policy::load(c, org)?.flag(keys::RETENTION_AUDIT_LOG) {
        return Ok(());
    }
    let who = if who.is_empty() { "server owner" } else { who };
    c.execute(
        "INSERT INTO audit_log (org_id, at, who, what) VALUES (?1, ?2, ?3, ?4)",
        params![org, now, who, what],
    )?;
    Ok(())
}

pub(crate) fn access(
    c: &Connection,
    org: [u8; 16],
    device: [u8; 32],
    address: IpAddr,
    now: i64,
) -> Result<(), Error> {
    if policy::load(c, org)?.flag(keys::RETENTION_ACCESS_LOG) {
        c.execute(
            "INSERT INTO access_log (org_id, at, address, device_id) VALUES (?1, ?2, ?3, ?4)",
            params![org, now, address.to_string(), device],
        )?;
    }
    Ok(())
}

/// Newest first, older than entry `before`.
pub async fn list(
    app: &App,
    org: [u8; 16],
    before: Option<u64>,
    limit: u32,
) -> Result<Vec<AuditRow>, Error> {
    let before = before
        .and_then(|id| i64::try_from(id).ok())
        .unwrap_or(i64::MAX);
    app.db
        .read(move |c| {
            let mut statement = c.prepare(
                "SELECT id, at, who, what FROM audit_log WHERE org_id = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3",
            )?;
            let rows = statement.query_map(params![org, before, limit.min(500)], |row| {
                Ok(AuditRow {
                    id: u64::try_from(row.get::<_, i64>(0)?).unwrap_or_default(),
                    at: row.get(1)?,
                    who: row.get(2)?,
                    what: row.get(3)?,
                })
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
        .await
}

/// Drops what the org's retention settings no longer keep, and sessions and invites that can't be used any more.
pub async fn prune(app: &App) -> Result<(), Error> {
    let now = app.now();
    app.db
        .write(move |c| {
            let orgs: Vec<[u8; 16]> = c
                .prepare("SELECT id FROM orgs")?
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            for org in orgs {
                let policy = policy::load(c, org)?;
                for (table, key) in [
                    ("audit_log", keys::RETENTION_AUDIT_LOG_DAYS),
                    ("access_log", keys::RETENTION_ACCESS_LOG_DAYS),
                ] {
                    let oldest = now - policy.number(key) * DAY_MS;
                    c.execute(
                        &format!("DELETE FROM {table} WHERE org_id = ?1 AND at < ?2"),
                        params![org, oldest],
                    )?;
                }
            }
            c.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now])?;
            // One that can't be used any more tells nothing the audit log doesn't.
            c.execute(
                "DELETE FROM invites WHERE expires_at <= ?1 OR revoked_at IS NOT NULL OR uses_left = 0",
                [now],
            )?;
            Ok(())
        })
        .await
}
