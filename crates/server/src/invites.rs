//! Invites. The code is shown once; the database keeps its SHA-256.

use std::sync::Arc;

use oniontato_admin_api::{InviteRow, NewInvite};
use oniontato_policy::{HOUR_MS, Policy, keys};
use oniontato_protocol::{self as protocol, ErrorCode, Role, server_frame};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::app::{App, hex, random, unhex};
use crate::conversations::id16;
use crate::directory::{Holder, share};
use crate::members::{given_role, role_from};
use crate::session::{Session, hash_secret, new_secret};
use crate::{Error, Reply, audit, members, policy, reach};

pub fn hash_code(code: &str) -> [u8; 32] {
    hash_secret(code.trim())
}

pub(crate) fn invalid() -> Error {
    Error::new(
        ErrorCode::InviteInvalid,
        "This invite is not valid. It may be used up or expired.",
    )
}

/// Takes one use of the invite and returns the role it gives. Call inside the registration's transaction.
pub(crate) fn redeem(
    c: &Connection,
    org: [u8; 16],
    policy: &Policy,
    code_hash: [u8; 32],
    now: i64,
) -> Result<Role, Error> {
    let found: Option<([u8; 16], i32, Option<[u8; 16]>)> = c
        .query_row(
            "SELECT id, role, created_by FROM invites
             WHERE code_hash = ?1 AND org_id = ?2 AND revoked_at IS NULL AND expires_at > ?3 AND uses_left > 0",
            params![code_hash, org, now],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let (id, role, inviter) = found.ok_or_else(invalid)?;
    let role = role_from(role);
    if let Some(inviter) = inviter
        && !members::may_invite(c, org, policy, inviter, role, now)?
    {
        return Err(invalid());
    }
    c.execute(
        "UPDATE invites SET uses_left = uses_left - 1 WHERE id = ?1",
        [id],
    )?;
    Ok(role)
}

struct Stored {
    id: [u8; 16],
    created_by: String,
    created_at: i64,
    expires_at: i64,
    uses_left: u32,
    role: Role,
}

impl Stored {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            created_by: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
            created_at: row.get(2)?,
            expires_at: row.get(3)?,
            uses_left: row.get(4)?,
            role: role_from(row.get(5)?),
        })
    }

    fn wire(&self, code: String) -> protocol::Invite {
        protocol::Invite {
            invite_id: self.id.to_vec().into(),
            code,
            created_at: self.created_at,
            expires_at: self.expires_at,
            uses_left: self.uses_left,
            role: self.role as i32,
            created_by: self.created_by.clone(),
            ..protocol::Invite::default()
        }
    }

    fn row(&self) -> InviteRow {
        InviteRow {
            id: hex(&self.id),
            created_by: self.created_by.clone(),
            created_at: self.created_at,
            expires_at: self.expires_at,
            uses_left: self.uses_left,
            role: self.role as i32,
        }
    }
}

/// Invites that can still be redeemed, newest first. `by` narrows to one member's.
fn usable(
    c: &Connection,
    org: [u8; 16],
    by: Option<[u8; 16]>,
    now: i64,
) -> Result<Vec<Stored>, Error> {
    let mut statement = c.prepare(
        "SELECT i.id, u.username, i.created_at, i.expires_at, i.uses_left, i.role
         FROM invites i LEFT JOIN users u ON u.id = i.created_by
         WHERE i.org_id = ?1 AND (?2 IS NULL OR i.created_by = ?2)
           AND i.revoked_at IS NULL AND i.expires_at > ?3 AND i.uses_left > 0
         ORDER BY i.created_at DESC, i.id LIMIT 1000",
    )?;
    let rows = statement.query_map(params![org, by, now], Stored::read)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) struct New {
    pub ttl_hours: u32,
    pub uses: u32,
    pub role: Role,
}

/// Fills in the org's defaults and checks the limits. Zeros mean "the default".
fn terms(policy: &Policy, ttl_hours: u32, uses: u32, role: Option<Role>) -> Result<New, Error> {
    let or_default = |given: u32, key: &str| {
        if given == 0 {
            policy.number(key)
        } else {
            i64::from(given)
        }
    };
    let ttl = or_default(ttl_hours, keys::JOINING_INVITE_TTL_HOURS);
    let uses = or_default(uses, keys::JOINING_INVITE_USES);
    if !(1..=8760).contains(&ttl) {
        return Err(Error::bad_request(
            "An invite lasts from 1 hour to 365 days.",
        ));
    }
    if !(1..=1000).contains(&uses) {
        return Err(Error::bad_request("An invite has from 1 to 1000 uses."));
    }
    let role = role.unwrap_or_else(|| members::default_role(policy));
    members::check_guest(policy, role)?;
    Ok(New {
        ttl_hours: ttl as u32,
        uses: uses as u32,
        role,
    })
}

/// Stores a new invite and returns it with its code. `created_by` None is the dashboard.
pub(crate) fn insert(
    c: &Connection,
    org: [u8; 16],
    created_by: Option<[u8; 16]>,
    created_by_name: &str,
    New {
        ttl_hours,
        uses,
        role,
    }: New,
    now: i64,
) -> Result<(protocol::Invite, InviteRow), Error> {
    let code = new_secret::<20>()?;
    let stored = Stored {
        id: random()?,
        created_by: created_by_name.to_owned(),
        created_at: now,
        expires_at: now + i64::from(ttl_hours) * HOUR_MS,
        uses_left: uses,
        role,
    };
    c.execute(
        "INSERT INTO invites (id, org_id, code_hash, created_by, created_at, expires_at, uses_left, role)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![stored.id, org, hash_code(&code), created_by, now, stored.expires_at, uses, role as i32],
    )?;
    Ok((stored.wire(code), stored.row()))
}

pub async fn create_invite(app: &Arc<App>, s: &Session, req: protocol::CreateInvite) -> Reply {
    policy::require_who(app, s, keys::JOINING_WHO_MAY_INVITE).await?;
    app.rate("invite", &s.user, app.limits.rates.invites)?;
    let asked = match req.role {
        0 => None,
        role => {
            Some(Role::try_from(role).map_err(|_| Error::bad_request("There is no such role."))?)
        }
    };
    let policy = policy::of(app, s.org).await?;
    let new = terms(&policy, req.ttl_hours, req.uses, asked)?;
    // Nobody hands out a role above their own, and ownership is only ever changed by SetRole.
    if new.role as i32 > s.role as i32 || new.role == Role::Owner {
        return Err(Error::forbidden(
            "You cannot invite someone with that role.",
        ));
    }
    let (org, user, username, now) = (s.org, s.user, s.username.clone(), app.now());
    let mut invite = app
        .db
        .write(move |c| {
            if let Some(most) = policy.limit(keys::JOINING_OPEN_INVITES_PER_MEMBER)
                && usable(c, org, Some(user), now)?.len() as u64 >= most
            {
                return Err(Error::policy(
                    keys::JOINING_OPEN_INVITES_PER_MEMBER,
                    "You have as many open invites as this org allows. Revoke one first.",
                ));
            }
            let (invite, _) = insert(c, org, Some(user), &username, new, now)?;
            audit::record(c, org, &username, "created an invite", now)?;
            Ok(invite)
        })
        .await?;
    invite.directory = id16(&invite.invite_id)
        .ok()
        .and_then(|id| share(app, &Holder::Invite(id)));
    invite.addresses = reach::addresses(app);
    invite.warning = reach::invite_warning(&invite.addresses)
        .unwrap_or_default()
        .to_owned();
    Ok(server_frame::Body::Invite(invite))
}

pub async fn list_invites(app: &Arc<App>, s: &Session, _req: protocol::ListInvites) -> Reply {
    let by = (s.role < Role::Admin).then_some(s.user);
    let (org, now) = (s.org, app.now());
    let invites = app.db.read(move |c| usable(c, org, by, now)).await?;
    let invites = invites
        .iter()
        .map(|invite| invite.wire(String::new()))
        .collect();
    Ok(server_frame::Body::Invites(protocol::Invites { invites }))
}

/// `by`: only this member's invites may be revoked.
async fn revoke(
    app: &App,
    org: [u8; 16],
    id: [u8; 16],
    by: Option<[u8; 16]>,
    actor: String,
) -> Result<(), Error> {
    let now = app.now();
    app.db
        .write(move |c| {
            let creator: Option<Option<[u8; 16]>> = c
                .query_row(
                    "SELECT created_by FROM invites WHERE id = ?1 AND org_id = ?2 AND revoked_at IS NULL",
                    params![id, org],
                    |row| row.get(0),
                )
                .optional()?;
            let creator = creator.ok_or_else(|| Error::not_found("There is no such invite."))?;
            if by.is_some() && creator != by {
                return Err(Error::forbidden("Only an admin can revoke someone else's invite."));
            }
            c.execute("UPDATE invites SET revoked_at = ?2 WHERE id = ?1", params![id, now])?;
            audit::record(c, org, &actor, "revoked an invite", now)
        })
        .await
}

pub async fn revoke_invite(app: &Arc<App>, s: &Session, req: protocol::RevokeInvite) -> Reply {
    let id = req
        .invite_id
        .as_ref()
        .try_into()
        .map_err(|_| Error::bad_request("The invite id must be 16 bytes."))?;
    let by = (s.role < Role::Admin).then_some(s.user);
    revoke(app, s.org, id, by, s.username.clone()).await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

/// An invite made from the dashboard, with its code and id. The dashboard may give any role, owner included.
pub async fn admin_create(
    app: &App,
    org: [u8; 16],
    new: NewInvite,
) -> Result<(InviteRow, protocol::Invite), Error> {
    let role = new.role.map(given_role).transpose()?;
    let terms = terms(
        &*policy::of(app, org).await?,
        new.ttl_hours.unwrap_or(0),
        new.uses.unwrap_or(0),
        role,
    )?;
    let now = app.now();
    app.db
        .write(move |c| {
            let (invite, row) = insert(c, org, None, "", terms, now)?;
            audit::record(c, org, "", "created an invite", now)?;
            Ok((row, invite))
        })
        .await
}

pub async fn admin_list(app: &App, org: [u8; 16]) -> Result<Vec<InviteRow>, Error> {
    let now = app.now();
    app.db
        .read(move |c| Ok(usable(c, org, None, now)?.iter().map(Stored::row).collect()))
        .await
}

pub async fn admin_revoke(app: &App, org: [u8; 16], id: &str) -> Result<(), Error> {
    let id = unhex(id).ok_or_else(|| Error::not_found("There is no such invite."))?;
    revoke(app, org, id, None, String::new()).await
}
