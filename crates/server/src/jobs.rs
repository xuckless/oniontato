//! What runs by the clock: retention, expiry and backups.

use std::sync::Arc;
use std::time::Duration;

use oniontato_policy::{DAY_MS, HOUR_MS, keys};
use oniontato_protocol as protocol;
use rusqlite::params;

use crate::app::App;
use crate::config::Config;
use crate::{Error, account, audit, backup, conversations, files, members, policy};

const EVERY: Duration = Duration::from_secs(60);
/// An upload not finished by then is given up.
const UNFINISHED_UPLOAD_MS: i64 = DAY_MS;

/// What members are told about the retention that is not their org's to set.
pub(crate) fn keeps(config: &Config) -> protocol::ServerKeeps {
    protocol::ServerKeeps {
        // Without a schedule, backups made by hand stay until newer ones push them out.
        backup_hours: config
            .backup_every_hours
            .saturating_mul(config.backup_keep.max(1)),
        unfinished_upload_hours: u32::try_from(UNFINISHED_UPLOAD_MS / HOUR_MS).unwrap_or(u32::MAX),
    }
}

/// What each retention setting, in days, deletes from one org (`?1`) once older than the cutoff (`?2`).
const RETENTION: [(&str, &str); 8] = [
    (
        keys::RETENTION_JOIN_REQUEST_DAYS,
        "DELETE FROM approvals WHERE org_id = ?1 AND created_at < ?2",
    ),
    (
        keys::RETENTION_UNDELIVERED_DAYS,
        "DELETE FROM mailbox WHERE created_at < ?2 AND device_id IN (SELECT id FROM devices WHERE org_id = ?1)",
    ),
    (
        keys::RETENTION_UNDELIVERED_DAYS,
        "DELETE FROM sent WHERE sent_at < ?2 AND device_id IN (SELECT id FROM devices WHERE org_id = ?1)",
    ),
    (
        keys::RETENTION_UNDELIVERED_DAYS,
        "DELETE FROM commits WHERE created_at < ?2 AND conversation_id IN (SELECT id FROM conversations WHERE org_id = ?1)",
    ),
    (
        keys::RETENTION_UNDELIVERED_DAYS,
        "DELETE FROM group_devices WHERE listed_at < ?2 AND conversation_id IN (SELECT id FROM conversations WHERE org_id = ?1)",
    ),
    // After that an app that was away keeps its copy and says the server no longer has it.
    (
        keys::RETENTION_AUDIT_LOG_DAYS,
        "DELETE FROM removals WHERE at < ?2 AND user_id IN (SELECT id FROM users WHERE org_id = ?1)",
    ),
    (
        keys::RETENTION_AUDIT_LOG_DAYS,
        "DELETE FROM reports WHERE created_at < ?2 AND org_id = ?1",
    ),
    (
        keys::RETENTION_READABLE_HISTORY_DAYS,
        "DELETE FROM history WHERE sent_at < ?2 AND conversation_id IN (SELECT id FROM conversations WHERE org_id = ?1)",
    ),
];

/// One round of everything.
pub async fn once(app: &Arc<App>) -> Result<(), Error> {
    let now = app.now();
    conversations::lose_devices(app).await?;
    app.db
        .write(move |c| {
            let orgs: Vec<[u8; 16]> = c
                .prepare("SELECT id FROM orgs")?
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            for org in orgs {
                let policy = policy::load(c, org)?;
                // The setting may have said to keep their data when they left.
                if policy.text(keys::RETENTION_ON_LEAVE) == "erase" {
                    let left: Vec<[u8; 16]> = c
                        .prepare(
                            "SELECT id FROM users WHERE org_id = ?1 AND removed_at IS NOT NULL",
                        )?
                        .query_map([org], |row| row.get(0))?
                        .collect::<Result<_, _>>()?;
                    for user in left {
                        account::erase(c, user)?;
                    }
                }
                for (key, delete) in RETENTION {
                    c.execute(delete, params![org, now - policy.number(key) * DAY_MS])?;
                }
                if !policy.flag(keys::RETENTION_LAST_SEEN) {
                    for table in ["users", "devices"] {
                        let forget =
                            format!("UPDATE {table} SET last_seen_at = 0 WHERE org_id = ?1");
                        c.execute(&forget, [org])?;
                    }
                }
            }
            c.execute("DELETE FROM history WHERE expires_at <= ?1", [now])?;
            // An upload that was never finished is given up after a day.
            c.execute(
                "DELETE FROM files WHERE expires_at <= ?1 OR (ready = 0 AND created_at <= ?2)",
                [now, now - UNFINISHED_UPLOAD_MS],
            )?;
            c.execute("DELETE FROM file_usage WHERE day < ?1", [now / DAY_MS])?;
            Ok(())
        })
        .await?;
    members::remove_expired_guests(app).await?;
    files::sweep(app).await?;
    audit::prune(app).await?;
    app.db.checkpoint().await?;
    backup::run_if_due(app).await
}

/// Removes what a server that was killed left half written. Only before this one serves or makes a backup, so that
/// nothing under way is taken for a leftover.
pub fn clean_up(app: &App) -> Result<(), Error> {
    backup::clean_up(app)?;
    for folder in std::fs::read_dir(&app.blobs)? {
        let folder = folder?;
        // What a file manager leaves there, like `.DS_Store`, isn't ours and stops nothing.
        if !folder.file_type()?.is_dir() {
            continue;
        }
        for part in std::fs::read_dir(folder.path())? {
            let part = part?.path();
            // A part is written as `number.random` and renamed to its number once it is all there.
            if part.extension().is_some() {
                std::fs::remove_file(part)?;
            }
        }
    }
    Ok(())
}

/// Runs [`once`] now and then every minute, for as long as the server runs.
pub async fn run(app: Arc<App>) {
    let mut tick = tokio::time::interval(EVERY);
    loop {
        tick.tick().await;
        if let Err(error) = once(&app).await {
            log::error!("{error}");
        }
    }
}
