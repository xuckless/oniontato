//! One's own account: what the server holds about it, taking it along, and erasing it.

use std::sync::Arc;

use oniontato_policy::keys;
use oniontato_protocol::prost::Message as _;
use oniontato_protocol::{self as protocol, MAX_FRAME, account_data as export, server_frame};
use rusqlite::{Connection, Params, Row};

use crate::app::App;
use crate::limits::per_minute;
use crate::members::{self, role_from};
use crate::session::Session;
use crate::{Error, Reply, policy};

/// Erases what the server holds of a member who left. The row stays, so that the username stays taken.
pub(crate) fn erase(c: &Connection, user: [u8; 16]) -> Result<(), Error> {
    for sql in [
        "DELETE FROM files WHERE user_id = ?1",
        "DELETE FROM history WHERE sender_user_id = ?1",
        "DELETE FROM file_usage WHERE user_id = ?1",
        "DELETE FROM mailbox WHERE device_id IN (SELECT id FROM devices WHERE user_id = ?1)",
        "DELETE FROM sent WHERE device_id IN (SELECT id FROM devices WHERE user_id = ?1)",
        "UPDATE devices SET name = '', last_seen_at = 0 WHERE user_id = ?1",
        "UPDATE users SET display_name = '', avatar = NULL, last_seen_at = 0 WHERE id = ?1",
    ] {
        c.execute(sql, [user])?;
    }
    Ok(())
}

fn rows<T>(
    c: &Connection,
    sql: &str,
    params: impl Params,
    read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>, Error> {
    Ok(c.prepare(sql)?
        .query_map(params, read)?
        .collect::<Result<_, _>>()?)
}

/// Messages in server-readable channels are all the server can read; the rest is only on people's devices.
fn holdings(c: &Connection, user: [u8; 16]) -> Result<protocol::AccountData, Error> {
    let mut all = c.query_row(
        "SELECT o.name, u.username, u.display_name, u.role, u.joined_at, u.last_seen_at, u.avatar
         FROM users u JOIN orgs o ON o.id = u.org_id WHERE u.id = ?1",
        [user],
        |row| {
            Ok(protocol::AccountData {
                org: row.get(0)?,
                username: row.get(1)?,
                display_name: row.get(2)?,
                role: role_from(row.get(3)?) as i32,
                joined_at: row.get(4)?,
                last_seen_at: row.get(5)?,
                avatar: row.get::<_, Option<Vec<u8>>>(6)?.unwrap_or_default().into(),
                ..Default::default()
            })
        },
    )?;
    all.devices = rows(
        c,
        "SELECT name, created_at, last_seen_at, coalesce(revoked_at, 0) FROM devices WHERE user_id = ?1",
        [user],
        |row| {
            Ok(export::Device {
                name: row.get(0)?,
                created_at: row.get(1)?,
                last_seen_at: row.get(2)?,
                revoked_at: row.get(3)?,
            })
        },
    )?;
    all.conversations = rows(
        c,
        "SELECT c.id, c.name FROM conversations c JOIN conversation_members m ON m.conversation_id = c.id
         WHERE m.user_id = ?1",
        [user],
        |row| {
            Ok(export::Conversation {
                id: row.get::<_, [u8; 16]>(0)?.to_vec().into(),
                name: row.get(1)?,
            })
        },
    )?;
    all.files = rows(
        c,
        "SELECT conversation_id, size, created_at, expires_at FROM files WHERE user_id = ?1",
        [user],
        |row| {
            Ok(export::File {
                conversation_id: row.get::<_, [u8; 16]>(0)?.to_vec().into(),
                stored_bytes: row.get::<_, i64>(1)?.cast_unsigned(),
                created_at: row.get(2)?,
                expires_at: row.get(3)?,
            })
        },
    )?;
    all.readable_messages = rows(
        c,
        "SELECT conversation_id, sent_at, content FROM history WHERE sender_user_id = ?1 ORDER BY sent_at",
        [user],
        |row| {
            Ok(export::Message {
                conversation_id: row.get::<_, [u8; 16]>(0)?.to_vec().into(),
                sent_at: row.get(1)?,
                content: row.get::<_, Vec<u8>>(2)?.into(),
            })
        },
    )?;
    all.access_log = rows(
        c,
        "SELECT at, address FROM access_log WHERE device_id IN (SELECT id FROM devices WHERE user_id = ?1) ORDER BY at",
        [user],
        |row| {
            Ok(export::Access {
                at: row.get(0)?,
                address: row.get(1)?,
            })
        },
    )?;
    Ok(all)
}

pub async fn export_account(app: &Arc<App>, s: &Session, _: protocol::ExportAccount) -> Reply {
    policy::require_on(app, s.org, keys::RETENTION_MEMBER_EXPORT).await?;
    app.rate("export", &s.user, per_minute(3))?;
    let user = s.user;
    let data = app.db.read(move |c| holdings(c, user)).await?;
    // Room for the frame around it.
    if data.encoded_len() > MAX_FRAME - 1024 {
        return Err(Error::too_large(
            "There is too much data to send at once. Ask the server's owner for it.",
        ));
    }
    Ok(server_frame::Body::AccountData(data))
}

pub async fn delete_account(app: &Arc<App>, s: &Session, _: protocol::DeleteAccount) -> Reply {
    policy::require_on(app, s.org, keys::RETENTION_MEMBER_DELETE).await?;
    members::delete_self(app, s).await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}
