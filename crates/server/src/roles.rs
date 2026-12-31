//! The org's own roles: a base role, which says whom it outranks, and "who may" settings it is let through besides.

use std::sync::Arc;

use oniontato_policy::{GRANTS, keys};
use oniontato_protocol::{self as protocol, Role, server_frame};
use rusqlite::{Connection, OptionalExtension, params};

use crate::app::{App, random};
use crate::conversations::id16;
use crate::members::{role_from, valid_name};
use crate::session::Session;
use crate::{Error, Reply, audit, members, policy};

const MOST: i64 = 50;

fn missing() -> Error {
    Error::not_found("There is no such role.")
}

fn list(c: &Connection, org: [u8; 16]) -> Result<server_frame::Body, Error> {
    let mut statement = c.prepare(
        "SELECT role_id, title, base, grants FROM roles WHERE org = ?1 ORDER BY base DESC, title",
    )?;
    let rows = statement.query_map([org], |row| {
        Ok(protocol::CustomRole {
            role_id: row.get::<_, Vec<u8>>(0)?.into(),
            name: row.get(1)?,
            base: row.get(2)?,
            grants: members::grants(&row.get::<_, String>(3)?),
        })
    })?;
    Ok(server_frame::Body::CustomRoles(protocol::CustomRoles {
        roles: rows.collect::<Result<_, _>>()?,
    }))
}

/// The base of the org's role, for giving it to someone.
pub(crate) fn base(c: &Connection, org: [u8; 16], id: [u8; 16]) -> Result<Role, Error> {
    if !policy::load(c, org)?.flag(keys::CHANNELS_CUSTOM_ROLES) {
        return Err(Error::policy(
            keys::CHANNELS_CUSTOM_ROLES,
            "Custom roles are turned off in this org.",
        ));
    }
    let base = c
        .query_row(
            "SELECT base FROM roles WHERE role_id = ?1 AND org = ?2",
            params![id, org],
            |row| row.get(0),
        )
        .optional()?;
    base.map(role_from).ok_or_else(missing)
}

pub async fn list_custom_roles(
    app: &Arc<App>,
    s: &Session,
    _req: protocol::ListCustomRoles,
) -> Reply {
    let org = s.org;
    app.db.read(move |c| list(c, org)).await
}

/// Tells everyone about the roles, and about each of `users`, whose role may have changed with them.
async fn changed(app: &Arc<App>, org: [u8; 16], users: Vec<[u8; 16]>) -> Reply {
    let roles = app.db.read(move |c| list(c, org)).await?;
    app.registry.push_org(&org, roles.clone());
    for user in users {
        members::announce(app, org, user).await?;
    }
    Ok(roles)
}

fn holders(c: &Connection, role: [u8; 16]) -> Result<Vec<[u8; 16]>, Error> {
    let mut statement = c.prepare("SELECT id FROM users WHERE custom_role = ?1")?;
    let rows = statement.query_map([role], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub async fn save_custom_role(app: &Arc<App>, s: &Session, req: protocol::SaveCustomRole) -> Reply {
    policy::require_role(s, Role::Owner)?;
    policy::require_on(app, s.org, keys::CHANNELS_CUSTOM_ROLES).await?;
    let role = req.role.ok_or_else(missing)?;
    let (name, base) = (valid_name(&role.name)?, role.base());
    if !(Role::Guest..=Role::Admin).contains(&base) {
        return Err(Error::bad_request(
            "A custom role is built on guest, member, moderator or admin.",
        ));
    }
    if let Some(grant) = role.grants.iter().find(|g| !GRANTS.contains(&g.as_str())) {
        return Err(Error::policy(
            grant.clone(),
            "A custom role cannot be given this.",
        ));
    }
    let known = match role.role_id.is_empty() {
        true => None,
        false => Some(id16(&role.role_id)?),
    };
    let (org, owner, now) = (s.org, s.username.clone(), app.now());
    let users = app
        .db
        .write(move |c| {
            let (taken, held): (bool, i64) = c.query_row(
                "SELECT EXISTS (SELECT 1 FROM roles WHERE org = ?1 AND title = ?2 AND role_id IS NOT ?3),
                        (SELECT count(*) FROM roles WHERE org = ?1)",
                params![org, name, known],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            if taken {
                return Err(Error::conflict("There is already a role with that name."));
            }
            let grants = role.grants.join(",");
            match known {
                Some(id) => {
                    let found = c.execute(
                        "UPDATE roles SET title = ?3, base = ?4, grants = ?5 WHERE role_id = ?1 AND org = ?2",
                        params![id, org, name, base as i32, grants],
                    )?;
                    if found == 0 {
                        return Err(missing());
                    }
                    c.execute(
                        "UPDATE users SET role = ?2 WHERE custom_role = ?1",
                        params![id, base as i32],
                    )?;
                }
                None if held >= MOST => {
                    return Err(Error::quota("An org has at most 50 roles of its own."));
                }
                None => {
                    c.execute(
                        "INSERT INTO roles (role_id, org, title, base, grants) VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![random::<16>()?, org, name, base as i32, grants],
                    )?;
                }
            }
            audit::record(c, org, &owner, &format!("saved the role {name}"), now)?;
            known.map_or(Ok(Vec::new()), |id| holders(c, id))
        })
        .await?;
    changed(app, org, users).await
}

pub async fn delete_custom_role(
    app: &Arc<App>,
    s: &Session,
    req: protocol::DeleteCustomRole,
) -> Reply {
    policy::require_role(s, Role::Owner)?;
    let id = id16(&req.role_id)?;
    let (org, owner, now) = (s.org, s.username.clone(), app.now());
    let users = app
        .db
        .write(move |c| {
            let users = holders(c, id)?;
            let gone = c.execute(
                "DELETE FROM roles WHERE role_id = ?1 AND org = ?2",
                params![id, org],
            )?;
            if gone == 0 {
                return Err(missing());
            }
            audit::record(c, org, &owner, "deleted a role", now)?;
            Ok(users)
        })
        .await?;
    changed(app, org, users).await
}
