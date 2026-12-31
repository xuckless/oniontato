//! One's own account: what the server holds about it, taking it along, and erasing it.

use std::sync::Arc;

use oniontato_policy::keys;
use oniontato_protocol::prost::Message as _;
use oniontato_protocol::{self as protocol, MAX_FRAME, account_data as export, server_frame};
use rusqlite::{Connection, Row};

use crate::app::App;
use crate::limits::per_minute;
use crate::members::{self, role_from};
use crate::session::Session;
use crate::{Error, Reply, policy};

/// Erases what the server holds of a member who left. The row stays, so that the username stays taken.
pub(crate) fn erase(c: &Connection, user: [u8; 16]) -> Result<(), Error> {
    for sql in [
        "DELETE FROM files WHERE user_id = ?1",
        "DELETE FROM pins WHERE (conversation_id, seq) IN (SELECT conversation_id, seq FROM history WHERE sender_user_id = ?1)",
        "DELETE FROM history WHERE sender_user_id = ?1",
        "DELETE FROM history_reactions WHERE user_id = ?1",
        "DELETE FROM reports WHERE reporter_id = ?1",
        // A report about them stays for the moderators, without what they wrote.
        "UPDATE reports SET text = '' WHERE author_id = ?1",
        "DELETE FROM file_usage WHERE user_id = ?1",
        "DELETE FROM mailbox WHERE device_id IN (SELECT id FROM devices WHERE user_id = ?1)",
        "DELETE FROM sent WHERE device_id IN (SELECT id FROM devices WHERE user_id = ?1)",
        "UPDATE devices SET name = '', last_seen_at = 0 WHERE user_id = ?1",
        "UPDATE users SET display_name = '', avatar = NULL, custom_role = NULL, leaves_at = NULL, last_seen_at = 0
         WHERE id = ?1",
    ] {
        c.execute(sql, [user])?;
    }
    Ok(())
}

/// One frame's worth of the records: those after the ones already sent, as far as there is room.
struct Page {
    skip: u64,
    room: usize,
    taken: usize,
    more: bool,
}

impl Page {
    /// Adds what `sql` finds for the user. A page takes at least one record, so that the export always advances.
    fn fill<T: prost::Message>(
        &mut self,
        c: &Connection,
        sql: &str,
        user: [u8; 16],
        read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
        into: &mut Vec<T>,
    ) -> Result<(), Error> {
        if self.more {
            return Ok(());
        }
        let mut statement = c.prepare(sql)?;
        for record in statement.query_map([user], read)? {
            let record = record?;
            if self.skip > 0 {
                self.skip -= 1;
                continue;
            }
            // With its tag and length.
            let size = record.encoded_len() + 8;
            if size > self.room && self.taken > 0 {
                self.more = true;
                return Ok(());
            }
            self.room = self.room.saturating_sub(size);
            self.taken += 1;
            into.push(record);
        }
        Ok(())
    }
}

/// Messages in server-readable channels are all the server can read; the rest is only on people's devices.
fn holdings(c: &Connection, user: [u8; 16], skip: u64) -> Result<protocol::AccountData, Error> {
    // The first page says who this is about.
    let mut all = if skip > 0 {
        protocol::AccountData::default()
    } else {
        c.query_row(
        "SELECT o.name, u.username, u.display_name, u.role, u.joined_at, u.last_seen_at, u.avatar,
                r.title, u.leaves_at
         FROM users u JOIN orgs o ON o.id = u.org_id LEFT JOIN roles r ON r.role_id = u.custom_role WHERE u.id = ?1",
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
                custom_role: row.get::<_, Option<String>>(7)?.unwrap_or_default(),
                leaves_at: row.get::<_, Option<i64>>(8)?.unwrap_or_default(),
                ..Default::default()
            })
        },
    )?
    };
    let mut page = Page {
        skip,
        // Room for the frame around it.
        room: (MAX_FRAME - 1024).saturating_sub(all.encoded_len()),
        taken: 0,
        more: false,
    };
    page.fill(
        c,
        "SELECT name, created_at, last_seen_at, coalesce(revoked_at, 0) FROM devices WHERE user_id = ?1 ORDER BY created_at, id",
        user,
        |row| {
            Ok(export::Device {
                name: row.get(0)?,
                created_at: row.get(1)?,
                last_seen_at: row.get(2)?,
                revoked_at: row.get(3)?,
            })
        },
        &mut all.devices,
    )?;
    page.fill(
        c,
        "SELECT c.id, c.name FROM conversations c JOIN conversation_members m ON m.conversation_id = c.id
         WHERE m.user_id = ?1 ORDER BY c.id",
        user,
        |row| {
            Ok(export::Conversation {
                id: row.get::<_, [u8; 16]>(0)?.to_vec().into(),
                name: row.get(1)?,
            })
        },
        &mut all.conversations,
    )?;
    page.fill(
        c,
        "SELECT conversation_id, size, created_at, expires_at FROM files WHERE user_id = ?1 ORDER BY created_at, id",
        user,
        |row| {
            Ok(export::File {
                conversation_id: row.get::<_, [u8; 16]>(0)?.to_vec().into(),
                stored_bytes: row.get::<_, i64>(1)?.cast_unsigned(),
                created_at: row.get(2)?,
                expires_at: row.get(3)?,
            })
        },
        &mut all.files,
    )?;
    page.fill(
        c,
        "SELECT conversation_id, sent_at, content FROM history WHERE sender_user_id = ?1 ORDER BY sent_at, rowid",
        user,
        |row| {
            Ok(export::Message {
                conversation_id: row.get::<_, [u8; 16]>(0)?.to_vec().into(),
                sent_at: row.get(1)?,
                content: row.get::<_, Vec<u8>>(2)?.into(),
            })
        },
        &mut all.readable_messages,
    )?;
    page.fill(
        c,
        "SELECT at, address FROM access_log WHERE device_id IN (SELECT id FROM devices WHERE user_id = ?1) ORDER BY at, rowid",
        user,
        |row| {
            Ok(export::Access {
                at: row.get(0)?,
                address: row.get(1)?,
            })
        },
        &mut all.access_log,
    )?;
    page.fill(
        c,
        "SELECT conversation_id, seq, emoji, sent_at FROM history_reactions WHERE user_id = ?1 ORDER BY sent_at, rowid",
        user,
        |row| {
            Ok(export::Reaction {
                conversation_id: row.get::<_, [u8; 16]>(0)?.to_vec().into(),
                seq: row.get::<_, i64>(1)?.cast_unsigned(),
                emoji: row.get(2)?,
                sent_at: row.get(3)?,
            })
        },
        &mut all.reactions,
    )?;
    // What they wrote themselves: a reported message is someone else's.
    page.fill(
        c,
        "SELECT conversation_id, seq, reason, created_at FROM reports WHERE reporter_id = ?1 ORDER BY created_at, id",
        user,
        |row| {
            Ok(export::Reported {
                conversation_id: row.get::<_, [u8; 16]>(0)?.to_vec().into(),
                seq: row.get::<_, i64>(1)?.cast_unsigned(),
                reason: row.get(2)?,
                created_at: row.get(3)?,
            })
        },
        &mut all.reports,
    )?;
    // Devices an admin has yet to approve.
    page.fill(
        c,
        "SELECT device_name, created_at FROM approvals WHERE user_id = ?1 ORDER BY created_at, id",
        user,
        |row| {
            Ok(export::Device {
                name: row.get(0)?,
                created_at: row.get(1)?,
                ..Default::default()
            })
        },
        &mut all.waiting_devices,
    )?;
    all.more = page.more;
    Ok(all)
}

pub async fn export_account(app: &Arc<App>, s: &Session, req: protocol::ExportAccount) -> Reply {
    policy::require_on(app, s.org, keys::RETENTION_MEMBER_EXPORT).await?;
    // Counted once for an export, not for each of its pages; those count as requests.
    if req.skip == 0 {
        app.rate("export", &s.user, per_minute(3))?;
    }
    let user = s.user;
    let data = app.db.read(move |c| holdings(c, user, req.skip)).await?;
    Ok(server_frame::Body::AccountData(data))
}

pub async fn delete_account(app: &Arc<App>, s: &Session, _: protocol::DeleteAccount) -> Reply {
    policy::require_on(app, s.org, keys::RETENTION_MEMBER_DELETE).await?;
    members::delete_self(app, s).await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}
