//! Reports: a member shows a message to those the org chose to receive them.

use std::sync::Arc;

use oniontato_policy::{Policy, keys};
use oniontato_protocol::{self as protocol, Protection, Role, server_frame};
use rusqlite::{OptionalExtension, Row, params};

use crate::app::{App, random};
use crate::conversations::{id16, joined};
use crate::limits::per_hour;
use crate::session::Session;
use crate::{Error, Reply, policy};

const REASON_MAX: usize = 1000;
const PER_HOUR: u32 = 30;
const MOST: u32 = 200;

/// The lowest role that receives reports.
fn receiver(policy: &Policy) -> Role {
    match policy.text(keys::MODERATION_REPORTS_TO).as_str() {
        "moderators" => Role::Moderator,
        _ => Role::Owner,
    }
}

fn read(row: &Row<'_>) -> rusqlite::Result<protocol::Report> {
    Ok(protocol::Report {
        report_id: row.get::<_, Vec<u8>>(0)?.into(),
        conversation_id: row.get::<_, Vec<u8>>(1)?.into(),
        seq: row.get::<_, i64>(2)?.cast_unsigned(),
        author_id: row.get::<_, Vec<u8>>(3)?.into(),
        reporter_id: row.get::<_, Vec<u8>>(4)?.into(),
        reason: row.get(5)?,
        text: row.get(6)?,
        created_at: row.get(7)?,
    })
}

pub async fn report_message(app: &Arc<App>, s: &Session, req: protocol::ReportMessage) -> Reply {
    app.rate("reports", &s.user, per_hour(PER_HOUR))?;
    let policy = policy::of(app, s.org).await?;
    let conversation = id16(&req.conversation_id)?;
    let claimed = id16(&req.author_id)?;
    let most = usize::try_from(policy.number(keys::MESSAGES_MAX_BYTES)).unwrap_or(usize::MAX);
    if req.reason.chars().count() > REASON_MAX || req.text.len() > most {
        return Err(Error::too_large("That report is too long."));
    }
    let text = match policy.flag(keys::MODERATION_REPORT_INCLUDES_MESSAGE) {
        true => req.text,
        false => String::new(),
    };
    let (org, user, now, lowest) = (s.org, s.user, app.now(), receiver(&policy));
    let id: [u8; 16] = random()?;
    let (report, receivers) = app
        .db
        .write(move |c| {
            let room = joined(c, conversation, user)?;
            let seq = room.message(req.seq)?;
            let author: [u8; 16] = match room.protection {
                Protection::ServerReadable => c
                    .query_row(
                        "SELECT sender_user_id FROM history WHERE conversation_id = ?1 AND seq = ?2",
                        params![conversation, seq],
                        |row| row.get(0),
                    )
                    .optional()?
                    .ok_or_else(|| Error::not_found("There is no such message."))?,
                _ => claimed,
            };
            let report = c.query_row(
                "INSERT INTO reports (id, org_id, conversation_id, seq, author_id, reporter_id, reason, text, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 RETURNING id, conversation_id, seq, author_id, reporter_id, reason, text, created_at",
                params![id, org, conversation, seq, author, user, req.reason, text, now],
                read,
            )?;
            let receivers: Vec<[u8; 16]> = c
                .prepare("SELECT id FROM users WHERE org_id = ?1 AND removed_at IS NULL AND role >= ?2")?
                .query_map(params![org, lowest as i32], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            Ok((report, receivers))
        })
        .await?;
    for user in receivers {
        app.registry
            .push_user(&user, server_frame::Body::Report(report.clone()));
    }
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

pub async fn list_reports(app: &Arc<App>, s: &Session, _req: protocol::ListReports) -> Reply {
    policy::require_role(s, receiver(&*policy::of(app, s.org).await?))?;
    let org = s.org;
    let reports = app
        .db
        .read(move |c| {
            let mut statement = c.prepare(
                "SELECT id, conversation_id, seq, author_id, reporter_id, reason, text, created_at FROM reports
                 WHERE org_id = ?1 ORDER BY created_at DESC, id LIMIT ?2",
            )?;
            let rows = statement.query_map(params![org, MOST], read)?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
        .await?;
    Ok(server_frame::Body::Reports(protocol::Reports { reports }))
}

pub async fn close_report(app: &Arc<App>, s: &Session, req: protocol::CloseReport) -> Reply {
    policy::require_role(s, receiver(&*policy::of(app, s.org).await?))?;
    let (id, org) = (id16(&req.report_id)?, s.org);
    app.db
        .write(move |c| {
            // Someone else may have closed it already.
            c.execute(
                "DELETE FROM reports WHERE id = ?1 AND org_id = ?2",
                params![id, org],
            )?;
            Ok(())
        })
        .await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}
