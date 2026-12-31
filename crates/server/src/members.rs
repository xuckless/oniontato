//! Members of an org: the directory, profiles, roles and moderation.

use std::collections::HashSet;
use std::sync::Arc;

use oniontato_admin_api::{MemberChange, MemberRow, member_change};
use oniontato_policy::{DAY_MS, Policy, keys};
use oniontato_protocol::{self as protocol, ErrorCode, ModerationAction, Role, server_frame, sign};
use rusqlite::{Connection, OptionalExtension, Row, ToSql, params};

use crate::app::{App, random};
use crate::session::Session;
use crate::{
    Error, Reply, account, approvals, audit, conversations, devices, files, policy, roles,
};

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
/// Members in one reply.
const MOST: usize = 300;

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

/// A picture of a known kind, within the limit.
pub(crate) fn check_picture(image: &[u8], most: usize) -> Result<(), Error> {
    if image.len() > most {
        return Err(Error::too_large(format!(
            "A picture here may be at most {} KiB.",
            most / 1024
        )));
    }
    let known = IMAGES.iter().any(|(head, at, mark)| {
        image.starts_with(head) && image.get(*at..).is_some_and(|rest| rest.starts_with(mark))
    });
    if known {
        Ok(())
    } else {
        Err(Error::bad_request("A picture must be PNG, JPEG or WebP."))
    }
}

/// The settings a custom role lets its members through, as stored.
pub(crate) fn grants(stored: &str) -> Vec<String> {
    let split = stored.split(',').filter(|grant| !grant.is_empty());
    split.map(str::to_owned).collect()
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
    /// And the custom role it comes from.
    Role(Role, Option<[u8; 16]>),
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
            (state @ (Active | Suspended), Change::Role(..)) => Some(state),
            (Removed, _) => None,
        }
    }
}

const COLUMNS: &str =
    "SELECT id, org_id, username, display_name, account_key, role, joined_at, last_seen_at,
     avatar_version, suspended, removed_at IS NOT NULL, custom_role, leaves_at, coalesce(grants, ''),
     suspended AND EXISTS (SELECT 1 FROM devices d WHERE d.user_id = users.id AND d.recovered_at IS NOT NULL)
     FROM users LEFT JOIN roles ON role_id = custom_role";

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
    /// Suspended, and a recovery kit was used on the account.
    pub kit_used: bool,
    pub custom_role: Option<[u8; 16]>,
    /// What it lets through besides `role`.
    pub grants: Vec<String>,
    /// Guests: when their time is over.
    pub leaves_at: Option<i64>,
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
            custom_role: row.get(11)?,
            leaves_at: row.get(12)?,
            grants: grants(&row.get::<_, String>(13)?),
            kit_used: row.get(14)?,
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
            account_id: sign::id(&self.account_key).to_vec().into(),
            role: self.role as i32,
            joined_at: self.joined_at,
            online: presence && app.registry.online(&self.id),
            last_seen_at: if presence { self.last_seen_at } else { 0 },
            avatar_version: self.avatar_version,
            suspended: self.suspended,
            custom_role_id: self
                .custom_role
                .map(|id| id.to_vec())
                .unwrap_or_default()
                .into(),
            leaves_at: self.leaves_at.unwrap_or(0),
            kit_used: self.kit_used,
        }
    }

    /// Whether they may still use the org now.
    pub(crate) fn check_standing(&self, now: i64) -> Result<(), Error> {
        if self.suspended {
            return Err(Error::forbidden("Your account is suspended."));
        }
        if self.leaves_at.is_some_and(|end| end <= now) {
            return Err(Error::forbidden("Your time as a guest is over."));
        }
        Ok(())
    }
}

/// Someone who joins, or the member a new device belongs to, as they presented themselves; the cert was checked.
pub(crate) struct Newcomer {
    pub username: String,
    pub display_name: String,
    pub account_key: Vec<u8>,
    pub device: [u8; 32],
    pub device_key: Vec<u8>,
    pub cert: Vec<u8>,
    pub device_name: String,
    pub platform: i32,
}

pub(crate) fn default_role(policy: &Policy) -> Role {
    match policy.text(keys::JOINING_DEFAULT_ROLE).as_str() {
        "guest" => Role::Guest,
        _ => Role::Member,
    }
}

pub(crate) fn check_guest(policy: &Policy, role: Role) -> Result<(), Error> {
    if role == Role::Guest && !policy.flag(keys::JOINING_GUESTS_ALLOWED) {
        return Err(Error::policy(
            keys::JOINING_GUESTS_ALLOWED,
            "This org takes no guests.",
        ));
    }
    Ok(())
}

/// When someone given this role now has to leave.
fn leaves_at(policy: &Policy, role: Role, now: i64) -> Option<i64> {
    (role == Role::Guest).then(|| now + policy.number(keys::JOINING_GUEST_TTL_DAYS) * DAY_MS)
}

/// Whether the name, account and device can be taken into the org.
pub(crate) fn check_vacant(
    c: &Connection,
    org: [u8; 16],
    policy: &Policy,
    who: &Newcomer,
) -> Result<(), Error> {
    let reserved = policy.list(keys::JOINING_RESERVED_USERNAMES);
    let (taken, banned, known): (bool, bool, bool) = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM users WHERE org_id = ?1 AND username = ?2)
             OR EXISTS (SELECT 1 FROM approvals WHERE org_id = ?1 AND username = ?2 AND user_id IS NULL),
                EXISTS (SELECT 1 FROM bans WHERE org_id = ?1 AND account_key = ?3),
                EXISTS (SELECT 1 FROM users WHERE org_id = ?1 AND account_key = ?3 AND removed_at IS NULL)
             OR EXISTS (SELECT 1 FROM devices WHERE id = ?4)
             OR EXISTS (SELECT 1 FROM approvals WHERE device_id = ?4)",
        params![org, who.username, who.account_key, who.device],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if taken
        || reserved
            .iter()
            .any(|name| name.to_lowercase() == who.username)
    {
        return Err(Error::new(
            ErrorCode::UsernameTaken,
            "That username is taken.",
        ));
    }
    if banned {
        return Err(Error::forbidden("This account is banned from the org."));
    }
    if known {
        return Err(Error::conflict(
            "This account or device is already registered.",
        ));
    }
    Ok(())
}

/// Makes the member and their first device. Call inside the transaction that decided to let them in.
pub(crate) fn enroll(
    c: &Connection,
    org: [u8; 16],
    policy: &Policy,
    who: &Newcomer,
    role: Role,
    now: i64,
) -> Result<[u8; 16], Error> {
    check_vacant(c, org, policy, who)?;
    check_guest(policy, role)?;
    if let Some(most) = policy.limit(keys::JOINING_MAX_MEMBERS) {
        let members: i64 = c.query_row(
            "SELECT count(*) FROM users WHERE org_id = ?1 AND removed_at IS NULL",
            [org],
            |row| row.get(0),
        )?;
        if u64::try_from(members).unwrap_or(u64::MAX) >= most {
            return Err(Error::policy(
                keys::JOINING_MAX_MEMBERS,
                "This org is full.",
            ));
        }
    }
    let user: [u8; 16] = random()?;
    c.execute(
        "INSERT INTO users (id, org_id, username, display_name, account_key, role, leaves_at, joined_at, last_seen_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)",
        params![
            user,
            org,
            who.username,
            who.display_name,
            who.account_key,
            role as i32,
            leaves_at(policy, role, now),
            now
        ],
    )?;
    devices::insert(c, org, user, who, now)?;
    audit::record(c, org, &who.username, "joined", now)?;
    Ok(user)
}

/// The member whose account key this is, unless they were removed.
pub(crate) fn by_account(
    c: &Connection,
    org: [u8; 16],
    account_key: &[u8],
) -> Result<Option<UserRow>, Error> {
    Ok(select(
        c,
        org,
        "removed_at IS NULL AND account_key = ?2",
        &account_key,
    )?
    .pop())
}

pub(crate) fn banned(c: &Connection, org: [u8; 16], account_key: &[u8]) -> Result<bool, Error> {
    Ok(c.query_row(
        "SELECT EXISTS (SELECT 1 FROM bans WHERE org_id = ?1 AND account_key = ?2)",
        params![org, account_key],
        |row| row.get(0),
    )?)
}

/// The admins and owners who can act.
pub(crate) fn admins(c: &Connection, org: [u8; 16]) -> Result<Vec<[u8; 16]>, Error> {
    let filter = "removed_at IS NULL AND suspended = 0 AND role >= ?2";
    let admins = select(c, org, filter, &(Role::Admin as i32))?;
    Ok(admins.iter().map(|admin| admin.id).collect())
}

/// Whether the member who made an invite could still make it: one who left or was demoted leaves no way in behind.
pub(crate) fn may_invite(
    c: &Connection,
    org: [u8; 16],
    policy: &Policy,
    inviter: [u8; 16],
    role: Role,
    now: i64,
) -> Result<bool, Error> {
    let inviter = find(c, org, inviter)?;
    Ok(!inviter.removed
        && inviter.check_standing(now).is_ok()
        && inviter.role >= role
        && policy.allows(keys::JOINING_WHO_MAY_INVITE, inviter.role, &inviter.grants))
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

pub(crate) fn find(c: &Connection, org: [u8; 16], user: [u8; 16]) -> Result<UserRow, Error> {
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

/// Whom the viewer may see; None is everyone. Sharing a conversation goes both ways, and always shows the others:
/// their names and keys are needed there. `browsing` is the directory itself.
fn visible(
    c: &Connection,
    policy: &Policy,
    viewer: [u8; 16],
    role: Role,
    browsing: bool,
) -> Result<Option<HashSet<[u8; 16]>>, Error> {
    let directory = policy.text(keys::JOINING_DIRECTORY_VISIBILITY);
    if directory == "all" || role >= Role::Admin {
        return Ok(None);
    }
    let shared = directory == "shared_channels" || !browsing;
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
            let mut audience = visible(c, &policy::load(c, org)?, user, Role::Member, false)?;
            if let Some(seen) = &mut audience {
                seen.extend(admins(c, org)?);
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
        limit => limit.min(MOST as u32),
    } as usize;
    // Asked for by id, all of them are answered.
    let limit = limit.max(req.user_ids.len());
    if req.user_ids.len() > MOST {
        return Err(Error::too_large("At most 300 members at once."));
    }
    let (org, viewer, role) = (s.org, s.user, s.role);
    let mut rows = app
        .db
        .read(move |c| {
            let browsing = req.user_ids.is_empty();
            let seen = visible(c, &policy::load(c, org)?, viewer, role, browsing)?;
            let query = req.query.to_lowercase();
            let mut rows = select(
                c,
                org,
                "removed_at IS NULL AND id > ?2",
                &req.after_user_id.to_vec(),
            )?;
            rows.retain(|row| {
                seen.as_ref().is_none_or(|seen| seen.contains(&row.id))
                    && (browsing || req.user_ids.iter().any(|id| id[..] == row.id))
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
            if visible(c, &policy::load(c, org)?, viewer, role, false)?.is_some_and(|seen| !seen.contains(&user)) {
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
        check_picture(image, AVATAR_MAX)?;
    }
    for (key, asked) in [
        (keys::JOINING_CHANGE_DISPLAY_NAME, name.is_some()),
        (keys::JOINING_CHANGE_AVATAR, req.avatar.is_some()),
    ] {
        // Admins may always.
        if asked && s.role < Role::Admin {
            policy::require_on(app, s.org, key).await?;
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
    let own = target.id == actor.user;
    let allowed = match change {
        // Stepping down is one's own choice; nobody else touches their equals.
        Change::Role(role, _) if own => *role < actor.role,
        Change::Role(role, _) => {
            actor.role >= Role::Admin && *role <= actor.role && target.role < actor.role
        }
        Change::Delete => target.id == actor.user,
        _ if !policy.flag(keys::MODERATION_ACTIONS) => {
            return Err(Error::policy(
                keys::MODERATION_ACTIONS,
                "Moderation is turned off in this org.",
            ));
        }
        _ => actor.role >= Role::Moderator && target.role < actor.role && !own,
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
            let policy = policy::load(c, org)?;
            permit(&policy, actor.as_ref(), &row, &change)?;
            let stays_owner = matches!(change, Change::Role(Role::Owner, _) | Change::Restore);
            if row.role == Role::Owner && !stays_owner {
                let owners = select(c, org, "removed_at IS NULL AND suspended = 0 AND role = ?2", &(Role::Owner as i32))?;
                if owners.iter().all(|owner| owner.id == target) {
                    return Err(Error::conflict("An org needs an owner. Make someone else an owner first."));
                }
            }
            let done: String = match &change {
                Change::Role(role, custom) => {
                    check_guest(&policy, *role)?;
                    c.execute(
                        "UPDATE users SET role = ?2, custom_role = ?3, leaves_at = ?4 WHERE id = ?1",
                        params![target, *role as i32, custom, leaves_at(&policy, *role, now)],
                    )?;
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
                approvals::withdraw(c, target, None)?;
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
    let org = s.org;
    let change = if req.custom_role_id.is_empty() {
        Change::Role(given_role(req.role)?, None)
    } else {
        let id = conversations::id16(&req.custom_role_id)?;
        let base = app.db.read(move |c| roles::base(c, org, id)).await?;
        Change::Role(base, Some(id))
    };
    apply(app, org, Some(s), target, change).await?;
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

/// Guests whose time is over leave, like anyone who is removed.
pub async fn remove_expired_guests(app: &Arc<App>) -> Result<(), Error> {
    let now = app.now();
    let expired: Vec<([u8; 16], [u8; 16])> = app
        .db
        .read(move |c| {
            let mut statement = c.prepare(
                "SELECT org_id, id FROM users WHERE removed_at IS NULL AND leaves_at <= ?1",
            )?;
            let rows = statement.query_map([now], |row| Ok((row.get(0)?, row.get(1)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
        .await?;
    for (org, guest) in expired {
        apply(app, org, None, guest, Change::Kick).await?;
    }
    Ok(())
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
                        kit_used: user.kit_used,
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
        Some(member_change::Change::SetRole(role)) => Change::Role(given_role(role)?, None),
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
