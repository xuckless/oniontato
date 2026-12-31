//! Members of an org: the directory, profiles, roles and moderation.

use std::collections::HashSet;
use std::sync::Arc;

use oniontato_admin_api::{MemberChange, MemberRow, member_change};
use oniontato_policy::{Policy, keys};
use oniontato_protocol::{self as protocol, ModerationAction, Role, server_frame};
use rusqlite::{Connection, OptionalExtension, Row, ToSql, params};

use crate::app::App;
use crate::session::Session;
use crate::{Error, Reply, account, audit, conversations, devices, files, policy};

const ROLES: [(Role, &str); 5] = [
    (Role::Guest, "guest"),
    (Role::Member, "member"),
    (Role::Moderator, "moderator"),
    (Role::Admin, "admin"),
    (Role::Owner, "owner"),
];

/// The first bytes, and where the second mark sits, of PNG, JPEG and WebP.
const IMAGES: [(&[u8], usize, &[u8]); 3] = [
    (b"\x89PNG", 0, b"\x89PNG"),
    (b"\xff\xd8\xff", 0, b"\xff"),
    (b"RIFF", 8, b"WEBP"),
];
const AVATAR_MAX: usize = 512 * 1024;

pub(crate) fn role_from(value: i32) -> Role {
    ROLES
        .iter()
        .map(|(role, _)| *role)
        .find(|role| *role as i32 == value)
        .unwrap_or(Role::Guest)
}

pub(crate) fn role_name(role: Role) -> &'static str {
    ROLES
        .iter()
        .find(|(known, _)| *known == role)
        .map_or("guest", |(_, name)| name)
}

/// A role as a request names it.
pub(crate) fn given_role(value: i32) -> Result<Role, Error> {
    Role::try_from(value)
        .ok()
        .filter(|role| *role != Role::Unspecified)
        .ok_or_else(|| Error::bad_request("There is no such role."))
}

/// A display name, device name or org name.
pub(crate) fn valid_name(name: &str) -> Result<String, Error> {
    let name = name.trim();
    if (1..=64).contains(&name.chars().count()) && !name.chars().any(char::is_control) {
        Ok(name.to_owned())
    } else {
        Err(Error::bad_request("A name has from 1 to 64 characters."))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    Active,
    Suspended,
    Removed,
}

enum Change {
    Role(Role),
    Suspend,
    Restore,
    Kick,
    Ban(String),
    /// The member's own wish.
    Delete,
}

impl Standing {
    /// Every transition of a membership. None: there is no such member any more.
    fn after(self, change: &Change) -> Option<Self> {
        use Standing::{Active, Removed, Suspended};
        match (self, change) {
            (Active | Suspended, Change::Kick | Change::Ban(_) | Change::Delete)
            | (Removed, Change::Ban(_)) => Some(Removed),
            (Active | Suspended, Change::Suspend) => Some(Suspended),
            (Active | Suspended, Change::Restore) => Some(Active),
            (state @ (Active | Suspended), Change::Role(_)) => Some(state),
            (Removed, _) => None,
        }
    }
}

const COLUMNS: &str =
    "SELECT id, org_id, username, display_name, account_key, role, joined_at, last_seen_at,
     avatar_version, suspended, removed_at IS NOT NULL FROM users";

pub(crate) struct UserRow {
    pub id: [u8; 16],
    pub org: [u8; 16],
    pub username: String,
    pub display_name: String,
    pub account_key: Vec<u8>,
    pub role: Role,
    pub joined_at: i64,
    pub last_seen_at: i64,
    pub avatar_version: u32,
    pub suspended: bool,
    removed: bool,
}

impl UserRow {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            org: row.get(1)?,
            username: row.get(2)?,
            display_name: row.get(3)?,
            account_key: row.get(4)?,
            role: role_from(row.get(5)?),
            joined_at: row.get(6)?,
            last_seen_at: row.get(7)?,
            avatar_version: row.get(8)?,
            suspended: row.get(9)?,
            removed: row.get(10)?,
        })
    }

    fn standing(&self) -> Standing {
        match (self.removed, self.suspended) {
            (true, _) => Standing::Removed,
            (false, true) => Standing::Suspended,
            (false, false) => Standing::Active,
        }
    }

    pub(crate) fn wire(&self, app: &App) -> protocol::Member {
        let presence =
            policy::cached(app, self.org).is_none_or(|p| p.flag(keys::MESSAGES_PRESENCE));
        protocol::Member {
            user_id: self.id.to_vec().into(),
            username: self.username.clone(),
            display_name: self.display_name.clone(),
            account_key: self.account_key.clone().into(),
            role: self.role as i32,
            joined_at: self.joined_at,
            online: presence && app.registry.online(&self.id),
            last_seen_at: if presence { self.last_seen_at } else { 0 },
            avatar_version: self.avatar_version,
            suspended: self.suspended,
        }
    }
}

/// Rows of the org matching `filter`, a clause over `?1` (the org) and `?2`.
fn select(
    c: &Connection,
    org: [u8; 16],
    filter: &str,
    value: &dyn ToSql,
) -> Result<Vec<UserRow>, Error> {
    let mut statement = c.prepare(&format!(
        "{COLUMNS} WHERE org_id = ?1 AND {filter} ORDER BY id"
    ))?;
    let rows = statement.query_map(params![org, value], UserRow::read)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn find(c: &Connection, org: [u8; 16], user: [u8; 16]) -> Result<UserRow, Error> {
    select(c, org, "id = ?2", &user)?
        .pop()
        .ok_or_else(|| Error::not_found("There is no such member."))
}

pub(crate) fn by_device(c: &Connection, device: &[u8; 32]) -> Result<Option<UserRow>, Error> {
    let sql = format!(
        "{COLUMNS} WHERE removed_at IS NULL AND id = (SELECT user_id FROM devices WHERE id = ?1)"
    );
    Ok(c.query_row(&sql, [device], UserRow::read).optional()?)
}

/// Whom the viewer may see in the directory; None is everyone. Sharing a conversation goes both ways.
fn visible(
    c: &Connection,
    policy: &Policy,
    viewer: [u8; 16],
    role: Role,
) -> Result<Option<HashSet<[u8; 16]>>, Error> {
    let shared = match policy.text(keys::JOINING_DIRECTORY_VISIBILITY).as_str() {
        "all" => return Ok(None),
        "shared_channels" => true,
        _ => false,
    };
    if role >= Role::Admin {
        return Ok(None);
    }
    let mut seen: HashSet<[u8; 16]> = if shared {
        conversations::peers(c, viewer)?.into_iter().collect()
    } else {
        HashSet::new()
    };
    seen.insert(viewer);
    Ok(Some(seen))
}

/// Pushes a member as they now are to everyone who may see them.
pub(crate) async fn announce(app: &Arc<App>, org: [u8; 16], user: [u8; 16]) -> Result<(), Error> {
    let (row, audience) = app
        .db
        .read(move |c| {
            let row = find(c, org, user)?;
            let mut audience = visible(c, &policy::load(c, org)?, user, Role::Member)?;
            if let Some(seen) = &mut audience {
                seen.extend(
                    select(c, org, "role >= ?2", &(Role::Admin as i32))?
                        .iter()
                        .map(|admin| admin.id),
                );
            }
            Ok((row, audience))
        })
        .await?;
    if row.removed {
        return Ok(());
    }
    let body = server_frame::Body::Member(row.wire(app));
    match audience {
        None => app.registry.push_org(&org, body),
        Some(users) => users
            .iter()
            .for_each(|user| app.registry.push_user(user, body.clone())),
    }
    Ok(())
}

pub async fn list_members(app: &Arc<App>, s: &Session, req: protocol::ListMembers) -> Reply {
    if !req.query.is_empty() {
        app.rate("search", &s.user, app.limits.rates.search)?;
    }
    let limit = match req.limit {
        0 => 100,
        limit => limit.min(500),
    } as usize;
    let (org, viewer, role) = (s.org, s.user, s.role);
    let mut rows = app
        .db
        .read(move |c| {
            let seen = visible(c, &policy::load(c, org)?, viewer, role)?;
            let query = req.query.to_lowercase();
            let mut rows = select(
                c,
                org,
                "removed_at IS NULL AND id > ?2",
                &req.after_user_id.to_vec(),
            )?;
            rows.retain(|row| {
                seen.as_ref().is_none_or(|seen| seen.contains(&row.id))
                    && (row.username.contains(&query)
                        || row.display_name.to_lowercase().contains(&query))
            });
            Ok(rows)
        })
        .await?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let members = rows.iter().map(|row| row.wire(app)).collect();
    Ok(server_frame::Body::Members(protocol::Members {
        members,
        more,
    }))
}

pub async fn get_avatar(app: &Arc<App>, s: &Session, req: protocol::GetAvatar) -> Reply {
    let user: [u8; 16] = req
        .user_id
        .as_ref()
        .try_into()
        .map_err(|_| Error::bad_request("The user id must be 16 bytes."))?;
    let (org, viewer, role) = (s.org, s.user, s.role);
    let (version, image) = app
        .db
        .read(move |c| {
            if visible(c, &policy::load(c, org)?, viewer, role)?.is_some_and(|seen| !seen.contains(&user)) {
                return Err(Error::not_found("There is no such member."));
            }
            c.query_row(
                "SELECT avatar_version, avatar FROM users WHERE id = ?1 AND org_id = ?2 AND removed_at IS NULL",
                params![user, org],
                |row| Ok((row.get(0)?, row.get::<_, Option<Vec<u8>>>(1)?.unwrap_or_default())),
            )
            .optional()?
            .ok_or_else(|| Error::not_found("There is no such member."))
        })
        .await?;
    Ok(server_frame::Body::Avatar(protocol::Avatar {
        user_id: req.user_id,
        version,
        image: image.into(),
    }))
}

pub async fn update_profile(app: &Arc<App>, s: &Session, req: protocol::UpdateProfile) -> Reply {
    app.rate("profile", &s.user, app.limits.rates.profile)?;
    let name = req.display_name.as_deref().map(valid_name).transpose()?;
    // An empty avatar removes it.
    if let Some(image) = req.avatar.as_deref().filter(|image| !image.is_empty()) {
        if image.len() > AVATAR_MAX {
            return Err(Error::too_large("A picture may be at most 512 KiB."));
        }
        let known = IMAGES.iter().any(|(head, at, mark)| {
            image.starts_with(head) && image.get(*at..).is_some_and(|rest| rest.starts_with(mark))
        });
        if !known {
            return Err(Error::bad_request("A picture must be PNG, JPEG or WebP."));
        }
    }
    let (org, user) = (s.org, s.user);
    let row = app
        .db
        .write(move |c| {
            if let Some(name) = name {
                c.execute("UPDATE users SET display_name = ?2 WHERE id = ?1", params![user, name])?;
            }
            if let Some(image) = req.avatar {
                c.execute(
                    "UPDATE users SET avatar = ?2, avatar_version = CASE WHEN ?2 IS NULL THEN 0 ELSE avatar_version + 1 END
                     WHERE id = ?1",
                    params![user, (!image.is_empty()).then(|| image.to_vec())],
                )?;
            }
            find(c, org, user)
        })
        .await?;
    announce(app, org, user).await?;
    Ok(server_frame::Body::Member(row.wire(app)))
}

/// Who may do what to whom. `actor` is None for the server owner, from the dashboard.
fn permit(
    policy: &Policy,
    actor: Option<&Session>,
    target: &UserRow,
    change: &Change,
) -> Result<(), Error> {
    let Some(actor) = actor else { return Ok(()) };
    let owner = actor.role == Role::Owner;
    let allowed = match change {
        Change::Role(role) => {
            actor.role >= Role::Admin && *role <= actor.role && (owner || target.role < actor.role)
        }
        Change::Delete => target.id == actor.user,
        _ if !policy.flag(keys::MODERATION_ACTIONS) => {
            return Err(Error::policy(
                keys::MODERATION_ACTIONS,
                "Moderation is turned off in this org.",
            ));
        }
        _ => actor.role >= Role::Moderator && target.role < actor.role && target.id != actor.user,
    };
    if allowed {
        Ok(())
    } else {
        Err(Error::forbidden("Your role does not allow this."))
    }
}

/// Leaves the org for good, at the member's own wish.
pub(crate) async fn delete_self(app: &Arc<App>, s: &Session) -> Result<(), Error> {
    apply(app, s.org, Some(s), s.user, Change::Delete).await
}

/// Every change of a role or a standing, from a member or the dashboard.
async fn apply(
    app: &Arc<App>,
    org: [u8; 16],
    actor: Option<&Session>,
    target: [u8; 16],
    change: Change,
) -> Result<(), Error> {
    let actor = actor.cloned();
    let now = app.now();
    let next = app
        .db
        .write(move |c| {
            let row = find(c, org, target)?;
            let next = row.standing().after(&change).ok_or_else(|| Error::not_found("There is no such member."))?;
            permit(&policy::load(c, org)?, actor.as_ref(), &row, &change)?;
            let stays_owner = matches!(change, Change::Role(Role::Owner) | Change::Restore);
            if row.role == Role::Owner && !stays_owner {
                let owners = select(c, org, "removed_at IS NULL AND suspended = 0 AND role = ?2", &(Role::Owner as i32))?;
                if owners.iter().all(|owner| owner.id == target) {
                    return Err(Error::conflict("An org needs an owner. Make someone else an owner first."));
                }
            }
            let done: String = match &change {
                Change::Role(role) => {
                    c.execute("UPDATE users SET role = ?2 WHERE id = ?1", params![target, *role as i32])?;
                    format!("made {} {}", row.username, role_name(*role))
                }
                Change::Suspend => format!("suspended {}", row.username),
                Change::Restore => format!("restored {}", row.username),
                Change::Kick => format!("removed {}", row.username),
                Change::Delete => format!("{} deleted their account", row.username),
                Change::Ban(reason) => {
                    c.execute(
                        "INSERT OR REPLACE INTO bans (org_id, account_key, reason, created_at) VALUES (?1, ?2, ?3, ?4)",
                        params![org, row.account_key, reason, now],
                    )?;
                    format!("banned {}", row.username)
                }
            };
            c.execute(
                "UPDATE users SET suspended = ?2, removed_at = CASE WHEN ?3 THEN coalesce(removed_at, ?4) END WHERE id = ?1",
                params![target, next == Standing::Suspended, next == Standing::Removed, now],
            )?;
            if next == Standing::Removed {
                devices::revoke(c, target, None, now)?;
                if matches!(change, Change::Delete) || policy::load(c, org)?.text(keys::RETENTION_ON_LEAVE) == "erase" {
                    account::erase(c, target)?;
                }
            }
            let who = actor.as_ref().map_or("", |actor| actor.username.as_str());
            audit::record(c, org, who, &done, now)?;
            Ok(next)
        })
        .await?;
    if next != Standing::Active {
        app.registry.close_user(&target);
    }
    if next == Standing::Removed {
        app.registry.push_org(
            &org,
            server_frame::Body::MemberRemoved(target.to_vec().into()),
        );
        conversations::member_removed(app, org, target).await
    } else {
        announce(app, org, target).await
    }
}

pub async fn set_role(app: &Arc<App>, s: &Session, req: protocol::SetRole) -> Reply {
    let target = req
        .user_id
        .as_ref()
        .try_into()
        .map_err(|_| Error::bad_request("The user id must be 16 bytes."))?;
    let role = given_role(req.role)?;
    apply(app, s.org, Some(s), target, Change::Role(role)).await?;
    let org = s.org;
    let row = app.db.read(move |c| find(c, org, target)).await?;
    Ok(server_frame::Body::Member(row.wire(app)))
}

/// What a member or the dashboard asks for, as a change.
fn moderation(action: ModerationAction, reason: String) -> Result<Change, Error> {
    Ok(match action {
        ModerationAction::Suspend => Change::Suspend,
        ModerationAction::Restore => Change::Restore,
        ModerationAction::Kick => Change::Kick,
        ModerationAction::Ban => Change::Ban(reason),
        ModerationAction::Unspecified => {
            return Err(Error::bad_request("There is no such action."));
        }
    })
}

pub async fn moderate(app: &Arc<App>, s: &Session, req: protocol::Moderate) -> Reply {
    let target = req
        .user_id
        .as_ref()
        .try_into()
        .map_err(|_| Error::bad_request("The user id must be 16 bytes."))?;
    let change = moderation(req.action(), req.reason.chars().take(500).collect())?;
    apply(app, s.org, Some(s), target, change).await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

/// Every member still in the org, or the one called `username` (removed ones too).
async fn rows(
    app: &Arc<App>,
    org: [u8; 16],
    username: Option<String>,
) -> Result<Vec<MemberRow>, Error> {
    let online = Arc::clone(app);
    app.db
        .read(move |c| {
            let users = match &username {
                Some(name) => select(c, org, "username = ?2", name)?,
                None => select(c, org, "?2 AND removed_at IS NULL", &true)?,
            };
            users
                .into_iter()
                .map(|user| {
                    let devices = c.query_row(
                        "SELECT count(*) FROM devices WHERE user_id = ?1 AND revoked_at IS NULL",
                        [user.id],
                        |row| row.get(0),
                    )?;
                    Ok(MemberRow {
                        online: online.registry.online(&user.id),
                        role: user.role as i32,
                        storage_used: files::storage_used(c, org, Some(user.id))?,
                        username: user.username,
                        display_name: user.display_name,
                        joined_at: user.joined_at,
                        last_seen_at: user.last_seen_at,
                        suspended: user.suspended,
                        devices,
                    })
                })
                .collect()
        })
        .await
}

pub async fn admin_list(app: &Arc<App>, org: [u8; 16]) -> Result<Vec<MemberRow>, Error> {
    rows(app, org, None).await
}

pub async fn admin_change(
    app: &Arc<App>,
    org: [u8; 16],
    username: &str,
    change: MemberChange,
) -> Result<MemberRow, Error> {
    let change = match change.change {
        Some(member_change::Change::SetRole(role)) => Change::Role(given_role(role)?),
        Some(member_change::Change::Moderate(action)) => moderation(
            ModerationAction::try_from(action).unwrap_or_default(),
            String::new(),
        )?,
        None => return Err(Error::bad_request("There is no such action.")),
    };
    let name = username.to_owned();
    let target = app
        .db
        .read(move |c| {
            Ok(select(c, org, "username = ?2", &name)?
                .pop()
                .map(|user| user.id))
        })
        .await?
        .ok_or_else(|| Error::not_found("There is no such member."))?;
    apply(app, org, None, target, change).await?;
    let row = rows(app, org, Some(username.to_owned())).await?.pop();
    row.ok_or_else(|| Error::not_found("There is no such member."))
}
