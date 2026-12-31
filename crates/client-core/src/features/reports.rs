//! Reports: showing a message to those who moderate, and their list.

use std::sync::Arc;

use oniontato_policy::keys;
use oniontato_protocol::{self as protocol, client_frame};

use super::{FeatureEvent, tell};
use crate::{
    AccountId, Id,
    action::OrgAction,
    ctx::{Ctx, Error, reply},
    messages, reducer,
    state::{AppState, Body, Report},
};

pub(crate) enum Event {
    All(Vec<Report>),
    New(Report),
    Closed(Id),
}

pub(super) fn reduce(state: &mut AppState, account: AccountId, event: Event) {
    let Some(account) = reducer::account_mut(state, account) else {
        return;
    };
    match event {
        Event::All(reports) => account.reports = reports,
        Event::New(report) => account.reports.insert(0, report),
        Event::Closed(id) => account.reports.retain(|report| report.id != id),
    }
}

fn view(wire: &protocol::Report) -> Option<Report> {
    Some(Report {
        id: Id::from_slice(&wire.report_id)?,
        conversation: Id::from_slice(&wire.conversation_id)?,
        seq: wire.seq,
        author: Id::from_slice(&wire.author_id)?,
        reporter: Id::from_slice(&wire.reporter_id)?,
        reason: wire.reason.clone(),
        text: wire.text.clone(),
        created_at: wire.created_at,
    })
}

pub(super) fn arrived(ctx: &Ctx, wire: &protocol::Report) {
    if let Some(report) = view(wire) {
        tell(ctx, FeatureEvent::Reports(Event::New(report)));
    }
}

pub(super) async fn handle(ctx: Arc<Ctx>, action: OrgAction) -> Result<(), Error> {
    match action {
        OrgAction::Report {
            conversation,
            message,
            reason,
            include_text,
        } => {
            let seq = messages::seq(&ctx, conversation, message)?;
            let message = messages::view(&ctx, conversation, message)?;
            let include = include_text
                && ctx
                    .me()
                    .is_some_and(|a| a.policy.flag(keys::MODERATION_REPORT_INCLUDES_MESSAGE));
            let report = protocol::ReportMessage {
                conversation_id: conversation.0.to_vec().into(),
                seq,
                author_id: message.sender.0.to_vec().into(),
                reason,
                text: match message.body {
                    Body::Text { text, .. } if include => text,
                    _ => String::new(),
                },
            };
            ctx.conn
                .request(client_frame::Body::ReportMessage(report))
                .await?;
        }
        OrgAction::LoadReports => {
            let list = client_frame::Body::ListReports(protocol::ListReports {});
            let reports = reply!(ctx.conn.request(list).await?, Reports)?.reports;
            let reports = reports.iter().filter_map(view).collect();
            tell(&ctx, FeatureEvent::Reports(Event::All(reports)));
        }
        OrgAction::CloseReport(id) => {
            let close = protocol::CloseReport {
                report_id: id.0.to_vec().into(),
            };
            ctx.conn
                .request(client_frame::Body::CloseReport(close))
                .await?;
            tell(&ctx, FeatureEvent::Reports(Event::Closed(id)));
        }
        _ => {}
    }
    Ok(())
}
