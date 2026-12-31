//! Members: their pictures, safety numbers and trust, one's own profile, roles and moderation.

use std::sync::Arc;

use oniontato_protocol::{self as protocol, ModerationAction, client_frame, prost::Message as _};

use super::{FeatureEvent, tell};
use crate::{
    AccountId, Id,
    action::OrgAction,
    conversations::{self, StoredMember},
    ctx::{Ctx, Error, reply},
    db::Table,
    reducer,
    state::{AppState, OrgPage, Trust},
};

pub(crate) enum Event {
    Avatar(Id, Option<Arc<[u8]>>),
    SafetyNumber(Id, String),
    Trust(Id, Trust),
    Blocked(Id, bool),
}

pub(super) fn reduce(state: &mut AppState, account: AccountId, event: Event) {
    let (Event::Avatar(id, _)
    | Event::SafetyNumber(id, _)
    | Event::Trust(id, _)
    | Event::Blocked(id, _)) = &event;
    let Some(member) = reducer::account_mut(state, account).and_then(|a| a.members.get_mut(id))
    else {
        return;
    };
    match event {
        Event::Avatar(_, image) => member.avatar = image,
        Event::SafetyNumber(_, number) => member.safety_number = Some(number),
        Event::Trust(_, trust) => member.trust = trust,
        Event::Blocked(_, blocked) => member.blocked = blocked,
    }
}

/// Shows a member's picture, fetching it when the kept copy is of another version.
async fn avatar(ctx: &Ctx, member: &protocol::Member) -> Result<(), Error> {
    let Some(id) = Id::from_slice(&member.user_id) else {
        return Ok(());
    };
    let at = [&b"avatar"[..], &id.0[..]].concat();
    let version = member.avatar_version.to_be_bytes();
    let image = if member.avatar_version == 0 {
        None
    } else if let Some(kept) = ctx
        .db
        .read(Table::Extra, &at)?
        .filter(|kept| kept.starts_with(&version))
    {
        Some(kept[version.len()..].into())
    } else {
        let get = protocol::GetAvatar {
            user_id: member.user_id.clone(),
        };
        let got = reply!(
            ctx.conn.request(client_frame::Body::GetAvatar(get)).await?,
            Avatar
        )?;
        ctx.db.write(
            Table::Extra,
            &at,
            0,
            &[&got.version.to_be_bytes()[..], &got.image].concat(),
        )?;
        Some(got.image.to_vec().into())
    };
    tell(ctx, FeatureEvent::People(Event::Avatar(id, image)));
    Ok(())
}

/// A member as the server now describes them.
async fn changed(ctx: &Ctx, body: client_frame::Body) -> Result<(), Error> {
    let member = reply!(ctx.conn.request(body).await?, Member)?;
    conversations::members_changed(ctx, std::slice::from_ref(&member))?;
    avatar(ctx, &member).await
}

async fn moderate(ctx: &Ctx, user: Id, action: ModerationAction) -> Result<(), Error> {
    let moderate = protocol::Moderate {
        user_id: user.0.to_vec().into(),
        action: action as i32,
        reason: String::new(),
    };
    ctx.conn
        .request(client_frame::Body::Moderate(moderate))
        .await?;
    Ok(())
}

pub(super) async fn handle(ctx: Arc<Ctx>, action: OrgAction) -> Result<(), Error> {
    match action {
        OrgAction::Open(OrgPage::Home | OrgPage::People) => {
            for member in conversations::members(&ctx.db)? {
                let Some(stored) = conversations::stored_member(&ctx.db, &member.id.0)? else {
                    continue;
                };
                let wire = protocol::Member::decode(stored.wire.as_slice())
                    .map_err(|_| Error::Protocol)?;
                avatar(&ctx, &wire).await?;
            }
        }
        OrgAction::Open(OrgPage::Profile(user)) => {
            let Some(stored) = conversations::stored_member(&ctx.db, &user.0)? else {
                return Ok(());
            };
            let wire =
                protocol::Member::decode(stored.wire.as_slice()).map_err(|_| Error::Protocol)?;
            if ctx.me().is_some_and(|a| a.me != user) {
                let number = ctx.core().safety_number(&wire.account_key)?;
                tell(
                    &ctx,
                    FeatureEvent::People(Event::SafetyNumber(user, number)),
                );
            }
            avatar(&ctx, &wire).await?;
        }
        OrgAction::Block { member, blocked } => {
            let mut stored: StoredMember = conversations::stored_member(&ctx.db, &member.0)?
                .ok_or(Error::Invalid("That member is gone."))?;
            stored.blocked = blocked;
            stored.save(&ctx.db, &member.0)?;
            tell(&ctx, FeatureEvent::People(Event::Blocked(member, blocked)));
            if blocked {
                conversations::quieten(&ctx, member)?;
            }
        }
        OrgAction::SetVerified { member, verified } => {
            let mut stored: StoredMember = conversations::stored_member(&ctx.db, &member.0)?
                .ok_or(Error::Invalid("That member is gone."))?;
            let wire =
                protocol::Member::decode(stored.wire.as_slice()).map_err(|_| Error::Protocol)?;
            let accepted = verified && stored.key != wire.account_key;
            if verified {
                // The server may have changed the key since the person looked.
                let number = ctx.core().safety_number(&wire.account_key)?;
                let shown = ctx
                    .me()
                    .and_then(|a| a.members.get(&member)?.safety_number.clone());
                if shown != Some(number) {
                    return Err(Error::Invalid(
                        "Open their profile and compare the safety number shown there first.",
                    ));
                }
                stored.key = wire.account_key.to_vec();
            }
            stored.verified = verified;
            stored.save(&ctx.db, &member.0)?;
            if let Some(view) = stored.view() {
                tell(&ctx, FeatureEvent::People(Event::Trust(member, view.trust)));
            }
            if accepted {
                // Signing in again brings the groups in line, now with their devices.
                ctx.conn.reconnect();
            }
        }
        OrgAction::UpdateProfile {
            display_name,
            avatar,
        } => {
            let update = protocol::UpdateProfile {
                display_name,
                avatar: avatar.map(Into::into),
            };
            changed(&ctx, client_frame::Body::UpdateProfile(update)).await?;
        }
        OrgAction::SetRole { member, role } => {
            // The wire counts roles from `ROLE_GUEST` = 1, in the same order.
            let set = protocol::SetRole {
                user_id: member.0.to_vec().into(),
                role: role as i32 + 1,
                ..Default::default()
            };
            changed(&ctx, client_frame::Body::SetRole(set)).await?;
        }
        OrgAction::SetCustomRole { member, role } => {
            let set = protocol::SetRole {
                user_id: member.0.to_vec().into(),
                custom_role_id: role.0.to_vec().into(),
                ..Default::default()
            };
            changed(&ctx, client_frame::Body::SetRole(set)).await?;
        }
        OrgAction::Suspend { member, suspended } => {
            let action = if suspended {
                ModerationAction::Suspend
            } else {
                ModerationAction::Restore
            };
            moderate(&ctx, member, action).await?;
        }
        OrgAction::Kick(member) => moderate(&ctx, member, ModerationAction::Kick).await?,
        OrgAction::Ban(member) => moderate(&ctx, member, ModerationAction::Ban).await?,
        _ => {}
    }
    Ok(())
}
