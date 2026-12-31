//! The org's administration: devices, invites and settings.

use std::sync::Arc;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use oniontato_policy::Policy;
use oniontato_protocol::{self as protocol, client_frame, prost::Message as _};

use super::{FeatureEvent, tell};
use crate::{
    AccountId, Id,
    action::OrgAction,
    conversations,
    ctx::{Ctx, Error, reply},
    join::{self, Facts},
    reducer,
    state::{AppState, Device, Invite, OrgPage},
};

pub(crate) enum Event {
    Devices(Vec<Device>),
    Invites(Vec<Invite>),
    InviteLink(String),
}

pub(super) fn reduce(state: &mut AppState, account: AccountId, event: Event) {
    let Some(account) = reducer::account_mut(state, account) else {
        return;
    };
    match event {
        Event::Devices(devices) => account.devices = devices,
        Event::Invites(invites) => account.invites = invites,
        Event::InviteLink(link) => account.new_invite_link = Some(link),
    }
}

async fn devices(ctx: &Ctx) -> Result<(), Error> {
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
        OrgAction::Open(OrgPage::Devices) => devices(&ctx).await?,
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
            let link = protocol::InviteLink {
                // The server knows where it can be reached today; the addresses joined with may be stale.
                addresses: if invite.addresses.is_empty() {
                    facts.addresses
                } else {
                    invite.addresses
                },
                org: facts.org,
                code: invite.code,
                server_key: facts.server_key.into(),
            };
            let link = format!(
                "{}{}",
                join::INVITE_PREFIX,
                URL_SAFE_NO_PAD.encode(link.encode_to_vec())
            );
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
            let policy = reply!(
                ctx.conn.request(client_frame::Body::SetPolicy(set)).await?,
                Policy
            )?;
            join::set_policy(&ctx, policy.settings)?;
        }
        _ => {}
    }
    Ok(())
}
