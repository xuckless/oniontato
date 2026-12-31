//! The org's administration: devices, invites, join requests, its own roles, pictures and settings.

use std::sync::Arc;

use oniontato_policy::Policy;
use oniontato_protocol::{self as protocol, client_frame, server_frame};

use super::{FeatureEvent, tell};
use crate::{
    AccountId, Id,
    action::{OrgAction, Picture},
    conversations,
    ctx::{Ctx, Error, reply},
    join::{self, Facts},
    reducer,
    state::{AppState, CustomRole, Device, Invite, JoinRequest, OrgPage, Role},
};

pub(crate) enum Event {
    Devices(Vec<Device>),
    Invites(Vec<Invite>),
    InviteLink(String),
    OwnLink(String),
    JoinRequests(Vec<JoinRequest>),
    CustomRoles(Vec<CustomRole>),
}

pub(super) fn reduce(state: &mut AppState, account: AccountId, event: Event) {
    let Some(account) = reducer::account_mut(state, account) else {
        return;
    };
    match event {
        Event::Devices(devices) => account.devices = devices,
        Event::Invites(invites) => account.invites = invites,
        Event::InviteLink(link) => account.new_invite_link = Some(link),
        Event::OwnLink(link) => account.own_link = link,
        Event::JoinRequests(requests) => account.join_requests = requests,
        Event::CustomRoles(roles) => account.custom_roles = roles,
    }
}

fn join_requests(ctx: &Ctx, list: protocol::JoinRequests) {
    let requests = list
        .requests
        .into_iter()
        .filter_map(|r| {
            Some(JoinRequest {
                id: Id::from_slice(&r.request_id)?,
                member: Id::from_slice(&r.user_id),
                username: r.username,
                display_name: r.display_name,
                device_name: r.device_name,
                created_at: r.created_at,
                recovery: r.recovery,
            })
        })
        .collect();
    tell(ctx, FeatureEvent::Org(Event::JoinRequests(requests)));
}

fn custom_roles(ctx: &Ctx, list: protocol::CustomRoles) {
    let roles = list
        .roles
        .into_iter()
        .filter_map(|r| {
            Some(CustomRole {
                id: Id::from_slice(&r.role_id)?,
                base: conversations::role(r.base),
                name: r.name,
                grants: r.grants,
            })
        })
        .collect();
    tell(ctx, FeatureEvent::Org(Event::CustomRoles(roles)));
}

/// What the server pushes, or answers, of the org's administration. False: it was something else.
pub(super) fn on_push(ctx: &Ctx, body: &server_frame::Body) -> bool {
    match body {
        server_frame::Body::JoinRequests(list) => join_requests(ctx, list.clone()),
        server_frame::Body::CustomRoles(list) => custom_roles(ctx, list.clone()),
        _ => return false,
    }
    true
}

/// A request answered by a list that [`on_push`] reads too.
async fn ask(ctx: &Ctx, body: client_frame::Body) -> Result<(), Error> {
    let answer = ctx.conn.request(body).await?;
    match on_push(ctx, &answer) {
        true => Ok(()),
        false => Err(Error::Protocol),
    }
}

/// What isn't pushed until it changes: the org's roles, and for admins who waits.
pub(super) async fn signed_in(ctx: &Ctx, role: Role) -> Result<(), Error> {
    let roles = protocol::ListCustomRoles {};
    ask(ctx, client_frame::Body::ListCustomRoles(roles)).await?;
    if role >= Role::Admin {
        let requests = protocol::ListJoinRequests {};
        ask(ctx, client_frame::Body::ListJoinRequests(requests)).await?;
    }
    Ok(())
}

fn link(
    facts: &Facts,
    addresses: Vec<String>,
    code: String,
    directory: Option<protocol::Directory>,
) -> String {
    join::invite_link(&protocol::InviteLink {
        addresses,
        org: facts.org.clone(),
        code,
        server_key: facts.server_key.clone().into(),
        directory,
    })
}

/// The link without an invite: to ask to be let in by, or to link a device with.
fn open_link(facts: &Facts) -> String {
    let addresses = facts.addresses.clone();
    link(facts, addresses, String::new(), facts.link_directory())
}

pub(crate) async fn devices(ctx: &Ctx) -> Result<(), Error> {
    let body = client_frame::Body::ListDevices(protocol::ListDevices {});
    let list = reply!(ctx.conn.request(body).await?, Devices)?.devices;
    let devices = list
        .into_iter()
        .map(|d| Device {
            id: d.device_id.to_vec(),
            name: d.name,
            created_at: d.created_at,
            last_seen_at: d.last_seen_at,
            current: d.current,
            pending: d.pending,
            recovery: d.recovery,
        })
        .collect();
    tell(ctx, FeatureEvent::Org(Event::Devices(devices)));
    Ok(())
}

async fn invites(ctx: &Ctx) -> Result<(), Error> {
    let body = client_frame::Body::ListInvites(protocol::ListInvites {});
    let list = reply!(ctx.conn.request(body).await?, Invites)?.invites;
    let invites = list
        .into_iter()
        .filter_map(|i| {
            Some(Invite {
                id: Id::from_slice(&i.invite_id)?,
                role: conversations::role(i.role),
                created_by: i.created_by,
                expires_at: i.expires_at,
                uses_left: i.uses_left,
            })
        })
        .collect();
    tell(ctx, FeatureEvent::Org(Event::Invites(invites)));
    Ok(())
}

pub(super) async fn handle(ctx: Arc<Ctx>, action: OrgAction) -> Result<(), Error> {
    match action {
        OrgAction::Open(OrgPage::Devices) => {
            let facts = Facts::load(&ctx.db)?;
            let own = open_link(&facts);
            tell(&ctx, FeatureEvent::Org(Event::OwnLink(own)));
            devices(&ctx).await?;
        }
        OrgAction::Open(OrgPage::Invites) => invites(&ctx).await?,
        OrgAction::RevokeDevice(device) => {
            let revoke = protocol::RevokeDevice {
                device_id: device.into(),
            };
            ctx.conn
                .request(client_frame::Body::RevokeDevice(revoke))
                .await?;
            devices(&ctx).await?;
        }
        OrgAction::CreateInvite {
            ttl_hours,
            uses,
            role,
        } => {
            let create = protocol::CreateInvite {
                ttl_hours: ttl_hours.unwrap_or(0),
                uses: uses.unwrap_or(0),
                // Zero is the org's default; the wire counts roles from 1.
                role: role.map_or(0, |role| role as i32 + 1),
            };
            let invite = reply!(
                ctx.conn
                    .request(client_frame::Body::CreateInvite(create))
                    .await?,
                Invite
            )?;
            let facts = Facts::load(&ctx.db)?;
            // The server knows where it can be reached today; the addresses joined with may be stale.
            let addresses = match invite.addresses.is_empty() {
                true => facts.addresses.clone(),
                false => invite.addresses,
            };
            // The invite's own keys, never this device's: whoever gets the link would keep them. A server that
            // gives no link keys gives none for invites either, and has the one directory for all.
            let directory = invite.directory.or_else(|| {
                let old = facts.link_directory.is_empty();
                facts.directory().filter(|_| old)
            });
            let link = link(&facts, addresses, invite.code, directory);
            if !invite.warning.is_empty() {
                ctx.emit.problem(invite.warning);
            }
            tell(&ctx, FeatureEvent::Org(Event::InviteLink(link)));
            invites(&ctx).await?;
        }
        OrgAction::RevokeInvite(id) => {
            let revoke = protocol::RevokeInvite {
                invite_id: id.0.to_vec().into(),
            };
            ctx.conn
                .request(client_frame::Body::RevokeInvite(revoke))
                .await?;
            invites(&ctx).await?;
        }
        OrgAction::ChangePolicy(changes) => {
            let mut wanted = Policy::default();
            wanted.values.extend(changes);
            let set = protocol::SetPolicy {
                settings: wanted.to_wire(),
            };
            // Everyone is sent the new settings, this app too, in the order they were made. The reply isn't in that
            // order: an older push could come after it.
            reply!(
                ctx.conn.request(client_frame::Body::SetPolicy(set)).await?,
                Policy
            )?;
        }
        OrgAction::ShareLink => {
            let facts = Facts::load(&ctx.db)?;
            let link = open_link(&facts);
            tell(&ctx, FeatureEvent::Org(Event::InviteLink(link)));
        }
        OrgAction::AnswerJoinRequest { request, accept } => {
            let answer = protocol::AnswerJoinRequest {
                request_id: request.0.to_vec().into(),
                accept,
            };
            ask(&ctx, client_frame::Body::AnswerJoinRequest(answer)).await?;
        }
        OrgAction::SaveCustomRole {
            role,
            name,
            base,
            grants,
        } => {
            let save = protocol::SaveCustomRole {
                role: Some(protocol::CustomRole {
                    role_id: role.map(|id| id.0.to_vec()).unwrap_or_default().into(),
                    name,
                    // The wire counts roles from `ROLE_GUEST` = 1, in the same order.
                    base: base as i32 + 1,
                    grants,
                }),
            };
            ask(&ctx, client_frame::Body::SaveCustomRole(save)).await?;
        }
        OrgAction::DeleteCustomRole(role) => {
            let delete = protocol::DeleteCustomRole {
                role_id: role.0.to_vec().into(),
            };
            ask(&ctx, client_frame::Body::DeleteCustomRole(delete)).await?;
        }
        OrgAction::SetOrgPicture { picture, image } => {
            let picture = match picture {
                Picture::Icon => protocol::OrgPicture::Icon,
                Picture::Banner => protocol::OrgPicture::Banner,
            };
            let set = protocol::SetOrgPicture {
                picture: picture as i32,
                image: image.into(),
            };
            let body = client_frame::Body::SetOrgPicture(set);
            reply!(ctx.conn.request(body).await?, Policy)?;
        }
        _ => {}
    }
    Ok(())
}
