//! Linking, files, search, calls, people and the org's administration: each module's effects, events and reducer.

use std::sync::Arc;

use oniontato_protocol::server_frame;

use crate::{
    AccountId,
    action::OrgAction,
    ctx::{Ctx, Error},
    event::Event,
    messages,
    state::{AppState, OrgPage, Role},
};

mod account;
pub(crate) mod calls;
pub(crate) mod files;
pub(crate) mod linking;
mod org;
mod people;
pub(crate) mod recovery;
mod reports;
mod search;

pub(crate) use org::devices;

pub(crate) enum FeatureEvent {
    Calls(calls::Event),
    Files(files::Event),
    Org(org::Event),
    People(people::Event),
    Reports(reports::Event),
    Search(search::Event),
}

fn tell(ctx: &Ctx, event: FeatureEvent) {
    ctx.emit.send(Event::Feature(ctx.account, event));
}

pub(crate) async fn handle(ctx: Arc<Ctx>, action: OrgAction) -> Result<(), Error> {
    use OrgAction as A;
    match action {
        A::Search(_) => search::handle(ctx, action).await,
        A::Forward {
            conversation,
            message,
            to,
        } => messages::forward(&ctx, conversation, message, to).await,
        A::Report { .. } | A::LoadReports | A::CloseReport(_) => reports::handle(ctx, action).await,
        A::Download { .. } | A::AutoDownload { .. } | A::CancelUpload { .. } => {
            files::handle(ctx, action).await
        }
        A::ExportAccount(path) => account::export(&ctx, &path).await,
        A::StartCall { .. }
        | A::AnswerCall { .. }
        | A::EndCall
        | A::SetMicrophone(_)
        | A::SetCamera(_)
        | A::SetScreen(_)
        | A::ReactInCall(_)
        | A::RefreshCallDevices
        | A::UseCallDevices
        | A::CaptureCall { .. } => calls::handle(ctx, action).await,
        A::Open(OrgPage::Home | OrgPage::People | OrgPage::Profile(_))
        | A::UpdateProfile { .. }
        | A::SetVerified { .. }
        | A::SetRole { .. }
        | A::SetCustomRole { .. }
        | A::Suspend { .. }
        | A::Kick(_)
        | A::Ban(_)
        | A::Block { .. } => people::handle(ctx, action).await,
        A::Open(OrgPage::Devices | OrgPage::Invites)
        | A::CreateInvite { .. }
        | A::RevokeInvite(_)
        | A::ShareLink
        | A::AnswerJoinRequest { .. }
        | A::SaveCustomRole { .. }
        | A::DeleteCustomRole(_)
        | A::SetOrgPicture { .. }
        | A::ChangePolicy(_)
        | A::RevokeDevice(_) => org::handle(ctx, action).await,
        _ => Ok(()),
    }
}

/// The pushes the features have. True: it was one of them.
pub(crate) async fn on_push(ctx: Arc<Ctx>, body: &server_frame::Body) -> Result<bool, Error> {
    if let server_frame::Body::Report(report) = body {
        reports::arrived(&ctx, report);
        return Ok(true);
    }
    if org::on_push(&ctx, body) || recovery::on_push(&ctx, body) {
        return Ok(true);
    }
    calls::on_push(ctx, body).await
}

/// What the features ask for after each sign-in; `role` is the person's own.
pub(crate) use calls::reached as calls_reached;

pub(crate) async fn signed_in(ctx: &Ctx, role: Role) -> Result<(), Error> {
    org::signed_in(ctx, role).await
}

pub(crate) fn reduce(state: &mut AppState, account: AccountId, event: FeatureEvent) {
    match event {
        FeatureEvent::Calls(event) => calls::reduce(state, account, event),
        FeatureEvent::Files(event) => files::reduce(state, account, event),
        FeatureEvent::Org(event) => org::reduce(state, account, event),
        FeatureEvent::People(event) => people::reduce(state, account, event),
        FeatureEvent::Reports(event) => reports::reduce(state, account, event),
        FeatureEvent::Search(event) => search::reduce(state, account, event),
    }
}
