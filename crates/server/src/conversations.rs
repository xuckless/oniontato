//! Conversations and who is in them. Every change of membership is pushed, so that devices can reconcile the group.

use std::sync::Arc;

use oniontato_admin_api::{ChannelRow, NewChannel};
use oniontato_policy::{DAY_MS, Policy, keys};
use oniontato_protocol::{
    self as protocol, ConversationKind as Kind, ErrorCode, Event, Protection, Role,
    conversation_devices, event, server_frame,
};
use rusqlite::{Connection, Row, ToSql, params};

use crate::app::{App, hex, random};
use crate::limits::per_hour;
use crate::mailbox::{self, Post};
use crate::members::{role_from, valid_name};
use crate::session::Session;
use crate::{Error, Reply, audit, keys as key_packages, policy};

const TOPIC_MAX: usize = 500;
const REJOINS_PER_HOUR: u32 = 60;

pub(crate) fn id16(bytes: &[u8]) -> Result<[u8; 16], Error> {
    bytes
        .try_into()
        .map_err(|_| Error::bad_request("An id must be 16 bytes."))
}

fn missing() -> Error {
    Error::not_found("There is no such conversation.")
}

#[derive(Clone, Copy)]
enum Op {
    Update,
    Add,
    Remove,
    Delete,
    Pin,
}

#[derive(Clone, Copy)]
enum Right {
    Anyone,
    /// Who made it, and moderators.
    Moderators,
    /// Who made it, and admins.
    Managers,
    Nobody,
}

/// What members of each kind may do, in the order of [`Op`]. Leaving is always allowed.
const RIGHTS: [(Kind, [Right; 5]); 3] = [
    (
        Kind::Direct,
        [
            Right::Anyone,
            Right::Nobody,
            Right::Nobody,
            Right::Anyone,
            Right::Anyone,
        ],
    ),
    (
        Kind::Group,
        [
            Right::Anyone,
            Right::Anyone,
            Right::Managers,
            Right::Managers,
            Right::Anyone,
        ],
    ),
    (
        Kind::Channel,
        [
            Right::Managers,
            Right::Managers,
            Right::Managers,
            Right::Managers,
            Right::Moderators,
        ],
    ),
];

const COLUMNS: &str =
    "SELECT id, org_id, kind, protection, name, topic, private, announcement, disappear_after_ms,
     epoch, last_seq, created_at, created_by FROM conversations";

pub(crate) struct Room {
    pub id: [u8; 16],
    pub org: [u8; 16],
    pub kind: Kind,
    pub protection: Protection,
    pub name: String,
    pub topic: String,
    pub private: bool,
    pub announcement: bool,
    pub disappear_after_ms: i64,
    pub epoch: i64,
    pub last_seq: i64,
    pub created_at: i64,
    pub created_by: Option<[u8; 16]>,
}

impl Room {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            org: row.get(1)?,
            kind: Kind::try_from(row.get::<_, i32>(2)?).unwrap_or_default(),
            protection: Protection::try_from(row.get::<_, i32>(3)?).unwrap_or_default(),
            name: row.get(4)?,
            topic: row.get(5)?,
            private: row.get(6)?,
            announcement: row.get(7)?,
            disappear_after_ms: row.get(8)?,
            epoch: row.get(9)?,
            last_seq: row.get(10)?,
            created_at: row.get(11)?,
            created_by: row.get(12)?,
        })
    }

    pub(crate) fn may_post(&self, user: [u8; 16], role: Role) -> bool {
        !self.announcement || role >= Role::Moderator || self.created_by == Some(user)
    }

    /// A message's number, if the conversation got that far.
    pub(crate) fn message(&self, seq: u64) -> Result<i64, Error> {
        i64::try_from(seq)
            .ok()
            .filter(|seq| (1..=self.last_seq).contains(seq))
            .ok_or_else(|| Error::not_found("There is no such message."))
    }

    fn permit(&self, s: &Session, op: Op) -> Result<(), Error> {
        let right = RIGHTS
            .iter()
            .find(|(kind, _)| *kind == self.kind)
            .map_or(Right::Nobody, |(_, row)| row[op as usize]);
        let allowed = match right {
            Right::Anyone => true,
            Right::Moderators => self.created_by == Some(s.user) || s.role >= Role::Moderator,
            Right::Managers => self.created_by == Some(s.user) || s.role >= Role::Admin,
            Right::Nobody => false,
        };
        if allowed {
            Ok(())
        } else {
            Err(Error::forbidden(
                "You may not do this in this conversation.",
            ))
        }
    }

    fn wire(&self, c: &Connection, viewer: [u8; 16]) -> Result<protocol::Conversation, Error> {
        let members = member_ids(c, self.id)?;
        let my_role = if self.created_by == Some(viewer) && self.kind != Kind::Direct {
            Role::Owner
        } else {
            role_from(
                c.query_row("SELECT role FROM users WHERE id = ?1", [viewer], |row| {
                    row.get(0)
                })?,
            )
        };
        Ok(protocol::Conversation {
            conversation_id: self.id.to_vec().into(),
            kind: self.kind as i32,
            protection: self.protection as i32,
            name: self.name.clone(),
            topic: self.topic.clone(),
            private: self.private,
            announcement: self.announcement,
            joined: members.contains(&viewer),
            member_ids: members.iter().map(|id| id.to_vec().into()).collect(),
            epoch: self.epoch.cast_unsigned(),
            last_seq: self.last_seq.cast_unsigned(),
            created_at: self.created_at,
            disappear_after_ms: self.disappear_after_ms,
            my_role: my_role as i32,
            pinned_seqs: pins(c, self.id)?,
        })
    }
}

/// Conversations matching `filter`, a clause over `?1` and `?2`.
fn select(c: &Connection, filter: &str, a: &dyn ToSql, b: &dyn ToSql) -> Result<Vec<Room>, Error> {
    let mut statement = c.prepare(&format!("{COLUMNS} WHERE {filter} ORDER BY created_at, id"))?;
    let rows = statement.query_map(params![a, b], Room::read)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The conversation, if the user is in it. To anyone else it does not exist.
pub(crate) fn joined(
    c: &Connection,
    conversation: [u8; 16],
    user: [u8; 16],
) -> Result<Room, Error> {
    let filter =
        "id = ?1 AND id IN (SELECT conversation_id FROM conversation_members WHERE user_id = ?2)";
    select(c, filter, &conversation, &user)?
        .pop()
        .ok_or_else(missing)
}

/// The user's conversations.
fn of_user(c: &Connection, org: [u8; 16], user: [u8; 16]) -> Result<Vec<Room>, Error> {
    let filter = "org_id = ?1 AND id IN (SELECT conversation_id FROM conversation_members WHERE user_id = ?2)";
    select(c, filter, &org, &user)
}

fn member_ids(c: &Connection, conversation: [u8; 16]) -> Result<Vec<[u8; 16]>, Error> {
    let mut statement = c.prepare_cached(
        "SELECT user_id FROM conversation_members WHERE conversation_id = ?1 ORDER BY user_id",
    )?;
    let rows = statement.query_map([conversation], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Newest pin first.
fn pins(c: &Connection, conversation: [u8; 16]) -> Result<Vec<u64>, Error> {
    let mut statement = c.prepare_cached(
        "SELECT seq FROM pins WHERE conversation_id = ?1 ORDER BY pinned_at DESC, seq DESC",
    )?;
    let rows = statement.query_map([conversation], |row| {
        Ok(row.get::<_, i64>(0)?.cast_unsigned())
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// How long the user has been in the org.
pub(crate) fn member_for(c: &Connection, user: [u8; 16], now: i64) -> Result<i64, Error> {
    let joined_at: i64 =
        c.query_row("SELECT joined_at FROM users WHERE id = ?1", [user], |row| {
            row.get(0)
        })?;
    Ok(now - joined_at)
}

fn devices_of(c: &Connection, user: [u8; 16]) -> Result<Vec<[u8; 32]>, Error> {
    let mut statement =
        c.prepare_cached("SELECT id FROM devices WHERE user_id = ?1 AND revoked_at IS NULL")?;
    let rows = statement.query_map([user], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Every active device of every member.
pub(crate) fn audience(c: &Connection, conversation: [u8; 16]) -> Result<Vec<[u8; 32]>, Error> {
    let mut devices = Vec::new();
    for user in member_ids(c, conversation)? {
        devices.extend(devices_of(c, user)?);
    }
    Ok(devices)
}

/// [`audience`], for a member who asks.
pub(crate) fn member_devices(
    c: &Connection,
    conversation: [u8; 16],
    user: [u8; 16],
) -> Result<Vec<[u8; 32]>, Error> {
    joined(c, conversation, user)?;
    audience(c, conversation)
}

/// Everyone who shares a conversation with the user.
pub(crate) fn peers(c: &Connection, user: [u8; 16]) -> Result<Vec<[u8; 16]>, Error> {
    let mut statement = c.prepare(
        "SELECT DISTINCT them.user_id FROM conversation_members me
         JOIN conversation_members them ON them.conversation_id = me.conversation_id
         WHERE me.user_id = ?1 AND them.user_id <> ?1",
    )?;
    let rows = statement.query_map([user], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Whether the org lets these two write to each other directly.
pub(crate) fn check_direct(
    c: &Connection,
    policy: &Policy,
    a: [u8; 16],
    b: [u8; 16],
) -> Result<(), Error> {
    let allowed = match policy.text(keys::CHANNELS_DIRECT_MESSAGES).as_str() {
        "everyone" => true,
        "shared_channels" => c.query_row(
            "SELECT EXISTS (SELECT 1 FROM conversations WHERE kind = ?3
             AND id IN (SELECT conversation_id FROM conversation_members WHERE user_id = ?1)
             AND id IN (SELECT conversation_id FROM conversation_members WHERE user_id = ?2))",
            params![a, b, Kind::Channel as i32],
            |row| row.get(0),
        )?,
        _ => false,
    };
    if allowed {
        Ok(())
    } else {
        Err(Error::policy(
            keys::CHANNELS_DIRECT_MESSAGES,
            "This org does not allow this direct message.",
        ))
    }
}

fn count(c: &Connection, org: [u8; 16], kind: Kind) -> Result<u32, Error> {
    Ok(c.query_row(
        "SELECT count(*) FROM conversations WHERE org_id = ?1 AND kind = ?2",
        params![org, kind as i32],
        |row| row.get(0),
    )?)
}

pub(crate) fn channel_count(c: &Connection, org: [u8; 16]) -> Result<u32, Error> {
    count(c, org, Kind::Channel)
}

/// The conversation as each member now sees it, for all their devices.
fn changed(c: &Connection, conversation: [u8; 16], now: i64) -> Result<Vec<Post>, Error> {
    let Some(room) = select(c, "id = ?1 AND ?2", &conversation, &true)?.pop() else {
        return Ok(Vec::new());
    };
    member_ids(c, conversation)?
        .into_iter()
        .map(|user| {
            Ok(Post {
                devices: devices_of(c, user)?,
                event: Event {
                    conversation_id: conversation.to_vec().into(),
                    sent_at: now,
                    body: Some(event::Body::Conversation(room.wire(c, user)?)),
                    ..Default::default()
                },
            })
        })
        .collect()
}

/// Tells these devices that the conversation is gone for them.
fn left(conversation: [u8; 16], devices: Vec<[u8; 32]>, now: i64) -> Post {
    let id: oniontato_protocol::prost::bytes::Bytes = conversation.to_vec().into();
    Post {
        devices,
        event: Event {
            conversation_id: id.clone(),
            sent_at: now,
            body: Some(event::Body::LeftConversation(id)),
            ..Default::default()
        },
    }
}

/// Puts an active member of the org into the conversation.
fn add(c: &Connection, room: &Room, user: [u8; 16]) -> Result<(), Error> {
    let known: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM users WHERE id = ?1 AND org_id = ?2 AND removed_at IS NULL)",
        params![user, room.org],
        |row| row.get(0),
    )?;
    if !known {
        return Err(Error::not_found("There is no such member."));
    }
    c.execute(
        "INSERT OR IGNORE INTO conversation_members (conversation_id, user_id) VALUES (?1, ?2)",
        params![room.id, user],
    )?;
    c.execute(
        "DELETE FROM removals WHERE conversation_id = ?1 AND user_id = ?2",
        params![room.id, user],
    )?;
    Ok(())
}

/// Writes down that a member is out, for the apps that were away when it happened.
fn removed(c: &Connection, conversation: [u8; 16], user: [u8; 16], now: i64) -> Result<(), Error> {
    c.execute(
        "INSERT OR REPLACE INTO removals (conversation_id, user_id, at) VALUES (?1, ?2, ?3)",
        params![conversation, user, now],
    )?;
    Ok(())
}

/// Takes a user out. An empty direct or group chat ends; an empty channel starts a new group for whoever comes next.
fn remove(c: &Connection, room: &Room, user: [u8; 16], now: i64) -> Result<Vec<Post>, Error> {
    let devices = devices_of(c, user)?;
    let gone = c.execute(
        "DELETE FROM conversation_members WHERE conversation_id = ?1 AND user_id = ?2",
        params![room.id, user],
    )?;
    if gone == 0 {
        return Ok(Vec::new());
    }
    removed(c, room.id, user, now)?;
    if member_ids(c, room.id)?.is_empty() {
        if room.kind == Kind::Channel {
            start_over(c, room.id)?;
        } else {
            c.execute("DELETE FROM conversations WHERE id = ?1", [room.id])?;
            key_packages::spend(c, room.id, i64::MAX)?;
        }
    } else if room.epoch > 0 {
        lose(c, room.id, &devices)?;
    }
    let mut posts = changed(c, room.id, now)?;
    posts.push(left(room.id, devices, now));
    Ok(posts)
}

fn check_group_size(c: &Connection, policy: &Policy, room: &Room) -> Result<(), Error> {
    let most = policy.number(keys::CHANNELS_MAX_GROUP_MEMBERS);
    if room.kind == Kind::Group
        && i64::try_from(member_ids(c, room.id)?.len()).unwrap_or(i64::MAX) > most
    {
        return Err(Error::policy(
            keys::CHANNELS_MAX_GROUP_MEMBERS,
            "This group chat would have too many people.",
        ));
    }
    Ok(())
}

fn channel_named(c: &Connection, org: [u8; 16], name: &str) -> Result<Option<Room>, Error> {
    // SQLite's lower() only knows ASCII, so the names are compared here.
    let channels = select(
        c,
        "org_id = ?1 AND kind = ?2",
        &org,
        &(Kind::Channel as i32),
    )?;
    Ok(channels
        .into_iter()
        .find(|room| room.name.to_lowercase() == name.to_lowercase()))
}

/// How many of each kind an org may have; 0 is no limit.
const CAPS: [(Kind, &str, &str); 2] = [
    (
        Kind::Channel,
        keys::CHANNELS_MAX_CHANNELS,
        "This org has as many channels as it allows.",
    ),
    (
        Kind::Group,
        keys::CHANNELS_MAX_GROUPS,
        "This org has as many group chats as it allows.",
    ),
];

fn insert(
    c: &Connection,
    policy: &Policy,
    room: &Room,
    direct_key: Option<&[u8]>,
) -> Result<(), Error> {
    for (_, key, message) in CAPS.into_iter().filter(|(kind, ..)| *kind == room.kind) {
        if let Some(most) = policy.limit(key)
            && u64::from(count(c, room.org, room.kind)?) >= most
        {
            return Err(Error::policy(key, message));
        }
    }
    if room.kind == Kind::Channel && channel_named(c, room.org, &room.name)?.is_some() {
        return Err(Error::conflict(
            "There is already a channel with that name.",
        ));
    }
    c.execute(
        "INSERT INTO conversations (id, org_id, kind, protection, name, topic, private, announcement, created_at,
                                    created_by, direct_key)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            room.id,
            room.org,
            room.kind as i32,
            room.protection as i32,
            room.name,
            room.topic,
            room.private,
            room.announcement,
            room.created_at,
            room.created_by,
            direct_key
        ],
    )?;
    Ok(())
}

fn valid_topic(topic: &str) -> Result<String, Error> {
    let topic = topic.trim();
    if topic.chars().count() <= TOPIC_MAX {
        Ok(topic.to_owned())
    } else {
        Err(Error::too_large("A topic has at most 500 characters."))
    }
}

pub async fn list_conversations(
    app: &Arc<App>,
    s: &Session,
    _req: protocol::ListConversations,
) -> Reply {
    let (org, user) = (s.org, s.user);
    let (conversations, removed_ids) = app
        .db
        .read(move |c| {
            let filter = "org_id = ?1 AND (id IN (SELECT conversation_id FROM conversation_members WHERE user_id = ?2)";
            let public = format!("{filter} OR (kind = {} AND private = 0))", Kind::Channel as i32);
            let listed = select(c, &public, &org, &user)?.iter().map(|room| room.wire(c, user)).collect::<Result<Vec<_>, Error>>()?;
            let removed = c
                .prepare("SELECT conversation_id FROM removals WHERE user_id = ?1")?
                .query_map([user], |row| Ok(row.get::<_, Vec<u8>>(0)?.into()))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok((listed, removed))
        })
        .await?;
    Ok(server_frame::Body::Conversations(protocol::Conversations {
        conversations,
        removed_ids,
    }))
}

pub async fn create_conversation(
    app: &Arc<App>,
    s: &Session,
    req: protocol::CreateConversation,
) -> Reply {
    let kind = Kind::try_from(req.kind)
        .ok()
        .filter(|kind| *kind != Kind::Unspecified)
        .ok_or_else(|| Error::bad_request("There is no such kind of conversation."))?;
    let protection = match Protection::try_from(req.protection) {
        Ok(Protection::Unspecified | Protection::E2ee) => Protection::E2ee,
        Ok(Protection::ServerReadable) if kind == Kind::Channel => Protection::ServerReadable,
        _ => {
            return Err(Error::bad_request(
                "Direct and group chats are always encrypted.",
            ));
        }
    };
    match kind {
        Kind::Group => policy::require_who(app, s, keys::CHANNELS_WHO_MAY_CREATE_GROUPS).await?,
        Kind::Channel => policy::require_who(app, s, keys::CHANNELS_WHO_MAY_CREATE).await?,
        Kind::Direct | Kind::Unspecified => {}
    }
    if protection == Protection::ServerReadable {
        policy::require_on(app, s.org, keys::SECURITY_READABLE_CHANNELS).await?;
        policy::require_who(app, s, keys::SECURITY_WHO_MAY_CREATE_READABLE).await?;
    }
    let channel = kind == Kind::Channel;
    if channel && req.private {
        policy::require_on(app, s.org, keys::CHANNELS_PRIVATE_ALLOWED).await?;
    }
    if channel && req.announcement {
        policy::require_on(app, s.org, keys::CHANNELS_ANNOUNCEMENTS_ALLOWED).await?;
    }
    let mut others = req
        .member_ids
        .iter()
        .map(|id| id16(id))
        .collect::<Result<Vec<_>, _>>()?;
    others.retain(|id| *id != s.user);
    others.sort_unstable();
    others.dedup();
    let name = match kind {
        Kind::Channel => valid_name(&req.name)?,
        Kind::Group if !req.name.trim().is_empty() => valid_name(&req.name)?,
        _ => String::new(),
    };
    let room = Room {
        id: random()?,
        org: s.org,
        kind,
        protection,
        name,
        topic: if kind == Kind::Direct {
            String::new()
        } else {
            valid_topic(&req.topic)?
        },
        private: !channel || req.private,
        announcement: channel && req.announcement,
        disappear_after_ms: 0,
        epoch: 0,
        last_seq: 0,
        created_at: app.now(),
        created_by: Some(s.user),
    };
    let (user, username) = (s.user, s.username.clone());
    let conversation = mailbox::commit(app, move |c| {
        let policy = policy::load(c, room.org)?;
        let mut room = room;
        let mut direct_key = None;
        if room.kind == Kind::Direct {
            let &[other] = others.as_slice() else {
                return Err(Error::bad_request(
                    "A direct chat has exactly one other person.",
                ));
            };
            check_direct(c, &policy, user, other)?;
            let key = [user.min(other), user.max(other)].concat();
            if let Some(old) = select(c, "direct_key = ?1 AND ?2", &key, &true)?.pop() {
                room = old;
            }
            direct_key = Some(key);
        }
        if select(c, "id = ?1 AND ?2", &room.id, &true)?.is_empty() {
            insert(c, &policy, &room, direct_key.as_deref())?;
            if room.kind == Kind::Channel {
                audit::record(c, room.org, &username, "created a channel", room.created_at)?;
            }
        }
        for member in others.iter().chain([&user]) {
            add(c, &room, *member)?;
        }
        check_group_size(c, &policy, &room)?;
        Ok((room.wire(c, user)?, changed(c, room.id, room.created_at)?))
    })
    .await?;
    Ok(server_frame::Body::Conversation(conversation))
}

pub async fn update_conversation(
    app: &Arc<App>,
    s: &Session,
    req: protocol::UpdateConversation,
) -> Reply {
    let conversation = id16(&req.conversation_id)?;
    let name = req.name.as_deref().map(valid_name).transpose()?;
    let topic = req.topic.as_deref().map(valid_topic).transpose()?;
    let policy = policy::of(app, s.org).await?;
    if req
        .disappear_after_ms
        .is_some_and(|ms| policy.timer(ms) != ms)
    {
        return Err(Error::policy(
            keys::MESSAGES_DISAPPEARING,
            "This org doesn't allow that disappearing timer.",
        ));
    }
    let (s, now) = (s.clone(), app.now());
    let conversation = mailbox::commit(app, move |c| {
        let room = joined(c, conversation, s.user)?;
        room.permit(&s, Op::Update)?;
        if req.announcement == Some(true)
            && !room.announcement
            && !policy.flag(keys::CHANNELS_ANNOUNCEMENTS_ALLOWED)
        {
            return Err(Error::policy(
                keys::CHANNELS_ANNOUNCEMENTS_ALLOWED,
                "This is turned off in this org.",
            ));
        }
        if room.kind == Kind::Channel
            && let Some(name) = &name
            && channel_named(c, room.org, name)?.is_some_and(|other| other.id != room.id)
        {
            return Err(Error::conflict("There is already a channel with that name."));
        }
        c.execute(
            "UPDATE conversations SET name = coalesce(?2, name), topic = coalesce(?3, topic),
             announcement = coalesce(?4, announcement), disappear_after_ms = coalesce(?5, disappear_after_ms)
             WHERE id = ?1",
            params![
                room.id,
                name,
                topic,
                req.announcement.filter(|_| room.kind == Kind::Channel),
                req.disappear_after_ms
            ],
        )?;
        Ok((joined(c, conversation, s.user)?.wire(c, s.user)?, changed(c, conversation, now)?))
    })
    .await?;
    Ok(server_frame::Body::Conversation(conversation))
}

pub async fn change_members(app: &Arc<App>, s: &Session, req: protocol::ChangeMembers) -> Reply {
    let conversation = id16(&req.conversation_id)?;
    let ids = |list: &[oniontato_protocol::prost::bytes::Bytes]| {
        list.iter()
            .map(|id| id16(id))
            .collect::<Result<Vec<_>, _>>()
    };
    let (added, removed) = (ids(&req.add)?, ids(&req.remove)?);
    let (s, now) = (s.clone(), app.now());
    let conversation = mailbox::commit(app, move |c| {
        let room = joined(c, conversation, s.user)?;
        for (wanted, op) in [(&added, Op::Add), (&removed, Op::Remove)] {
            if !wanted.is_empty() {
                room.permit(&s, op)?;
            }
        }
        for user in &added {
            add(c, &room, *user)?;
        }
        check_group_size(c, &policy::load(c, s.org)?, &room)?;
        let mut posts = Vec::new();
        for user in removed {
            posts.extend(remove(c, &room, user, now)?);
        }
        let reply = room.wire(c, s.user)?;
        posts.extend(changed(c, room.id, now)?);
        Ok((reply, posts))
    })
    .await?;
    Ok(server_frame::Body::Conversation(conversation))
}

pub async fn join_channel(app: &Arc<App>, s: &Session, req: protocol::JoinChannel) -> Reply {
    let conversation = id16(&req.conversation_id)?;
    let (org, user, now) = (s.org, s.user, app.now());
    let conversation = mailbox::commit(app, move |c| {
        let room = select(c, "id = ?1 AND org_id = ?2", &conversation, &org)?
            .pop()
            .ok_or_else(missing)?;
        if room.kind != Kind::Channel || (room.private && !member_ids(c, room.id)?.contains(&user))
        {
            return Err(missing());
        }
        add(c, &room, user)?;
        Ok((room.wire(c, user)?, changed(c, room.id, now)?))
    })
    .await?;
    Ok(server_frame::Body::Conversation(conversation))
}

pub async fn leave_conversation(
    app: &Arc<App>,
    s: &Session,
    req: protocol::LeaveConversation,
) -> Reply {
    let conversation = id16(&req.conversation_id)?;
    let (user, now) = (s.user, app.now());
    mailbox::commit(app, move |c| {
        let room = joined(c, conversation, user)?;
        Ok(((), remove(c, &room, user, now)?))
    })
    .await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

pub async fn delete_conversation(
    app: &Arc<App>,
    s: &Session,
    req: protocol::DeleteConversation,
) -> Reply {
    let conversation = id16(&req.conversation_id)?;
    let (s, now) = (s.clone(), app.now());
    mailbox::commit(app, move |c| {
        let room = joined(c, conversation, s.user)?;
        room.permit(&s, Op::Delete)?;
        let gone = left(room.id, audience(c, room.id)?, now);
        for member in member_ids(c, room.id)? {
            removed(c, room.id, member, now)?;
        }
        c.execute("DELETE FROM conversations WHERE id = ?1", [room.id])?;
        key_packages::spend(c, room.id, i64::MAX)?;
        if room.kind == Kind::Channel {
            audit::record(c, room.org, &s.username, "deleted a channel", now)?;
        }
        Ok(((), vec![gone]))
    })
    .await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

pub async fn pin_message(app: &Arc<App>, s: &Session, req: protocol::PinMessage) -> Reply {
    let conversation = id16(&req.conversation_id)?;
    let (s, now) = (s.clone(), app.now());
    let conversation = mailbox::commit(app, move |c| {
        let room = joined(c, conversation, s.user)?;
        room.permit(&s, Op::Pin)?;
        let seq = room.message(req.seq)?;
        if req.pinned {
            c.execute(
                "INSERT OR IGNORE INTO pins (conversation_id, seq, pinned_at) VALUES (?1, ?2, ?3)",
                params![room.id, seq, now],
            )?;
            let most = policy::load(c, s.org)?.number(keys::MESSAGES_PINS_PER_CHANNEL);
            if i64::try_from(pins(c, room.id)?.len()).unwrap_or(i64::MAX) > most {
                return Err(Error::policy(
                    keys::MESSAGES_PINS_PER_CHANNEL,
                    "This conversation has as many pins as the org allows.",
                ));
            }
        } else {
            c.execute(
                "DELETE FROM pins WHERE conversation_id = ?1 AND seq = ?2",
                params![room.id, seq],
            )?;
        }
        Ok((room.wire(c, s.user)?, changed(c, room.id, now)?))
    })
    .await?;
    Ok(server_frame::Body::Conversation(conversation))
}

/// Devices in one reply: each takes about 7 KB with its account's key, its own and the cert.
const DEVICES_PAGE: usize = 100;

/// The devices of the current members (0), and those no longer listed that an accepted commit was made for (1), in
/// device id order from after `?2`.
const DEVICES: &str = "SELECT * FROM (
    SELECT u.id, u.account_key, d.id AS device, d.cert, d.key, 0, d.recovered_at IS NOT NULL FROM conversation_members m
    JOIN users u ON u.id = m.user_id JOIN devices d ON d.user_id = u.id
    WHERE m.conversation_id = ?1 AND d.revoked_at IS NULL AND NOT EXISTS
        (SELECT 1 FROM lost_devices l WHERE l.conversation_id = ?1 AND l.device_id = d.id)
    UNION ALL
    SELECT u.id, u.account_key, d.id, d.cert, d.key, 1, d.recovered_at IS NOT NULL FROM group_devices g
    JOIN devices d ON d.id = g.device_id JOIN users u ON u.id = d.user_id
    WHERE g.conversation_id = ?1 AND (d.revoked_at IS NOT NULL OR NOT EXISTS
        (SELECT 1 FROM conversation_members m WHERE m.conversation_id = ?1 AND m.user_id = u.id)
        OR EXISTS (SELECT 1 FROM lost_devices l WHERE l.conversation_id = ?1 AND l.device_id = d.id))
) WHERE device > ?2 ORDER BY device LIMIT ?3";

/// One page: the listed, the former, and whether there are more.
type DevicePage = (
    Vec<conversation_devices::One>,
    Vec<conversation_devices::One>,
    bool,
);

fn devices_listed(
    c: &Connection,
    conversation: [u8; 16],
    after: &[u8],
) -> Result<DevicePage, Error> {
    let mut statement = c.prepare_cached(DEVICES)?;
    let asked = i64::try_from(DEVICES_PAGE + 1).unwrap_or(i64::MAX);
    let mut rows = statement.query(params![conversation, after, asked])?;
    let (mut listed, mut former, mut taken) = (Vec::new(), Vec::new(), 0);
    while let Some(row) = rows.next()? {
        if taken == DEVICES_PAGE {
            return Ok((listed, former, true));
        }
        taken += 1;
        let one = conversation_devices::One {
            user_id: row.get::<_, Vec<u8>>(0)?.into(),
            account_key: row.get::<_, Vec<u8>>(1)?.into(),
            device: Some(protocol::DeviceCert {
                device_id: row.get::<_, Vec<u8>>(2)?.into(),
                cert: row.get::<_, Vec<u8>>(3)?.into(),
                key: row.get::<_, Vec<u8>>(4)?.into(),
            }),
            recovery: row.get(6)?,
        };
        match row.get(5)? {
            false => listed.push(one),
            true => former.push(one),
        }
    }
    Ok((listed, former, false))
}

pub async fn get_conversation_devices(
    app: &Arc<App>,
    s: &Session,
    req: protocol::GetConversationDevices,
) -> Reply {
    let conversation = id16(&req.conversation_id)?;
    let user = s.user;
    let after = req.after;
    let (epoch, (devices, former, more)) = app
        .db
        .read(move |c| {
            let epoch = joined(c, conversation, user)?.epoch;
            Ok((epoch, devices_listed(c, conversation, &after)?))
        })
        .await?;
    Ok(server_frame::Body::ConversationDevices(
        protocol::ConversationDevices {
            conversation_id: req.conversation_id,
            devices,
            epoch: epoch.cast_unsigned(),
            former,
            more,
        },
    ))
}

/// A new member joins the org's default channels; a missing one is made.
pub(crate) async fn member_joined(app: &App, org: [u8; 16], user: [u8; 16]) -> Result<(), Error> {
    let now = app.now();
    mailbox::commit(app, move |c| {
        let mut posts = Vec::new();
        let policy = policy::load(c, org)?;
        for name in policy.list(keys::CHANNELS_DEFAULT_CHANNELS) {
            let room = match channel_named(c, org, &name)? {
                Some(room) => room,
                None => {
                    let room = Room {
                        id: random()?,
                        org,
                        kind: Kind::Channel,
                        protection: Protection::E2ee,
                        name: valid_name(&name)?,
                        topic: String::new(),
                        private: false,
                        announcement: false,
                        disappear_after_ms: 0,
                        epoch: 0,
                        last_seq: 0,
                        created_at: now,
                        created_by: None,
                    };
                    match insert(c, &policy, &room, None) {
                        // No room for another channel: joining goes on without it.
                        Err(error) if error.code() == ErrorCode::Policy => continue,
                        result => result?,
                    }
                    room
                }
            };
            add(c, &room, user)?;
            posts.extend(changed(c, room.id, now)?);
        }
        Ok(((), posts))
    })
    .await
}

pub(crate) async fn member_removed(app: &App, org: [u8; 16], user: [u8; 16]) -> Result<(), Error> {
    let now = app.now();
    mailbox::commit(app, move |c| {
        let mut posts = Vec::new();
        for room in of_user(c, org, user)? {
            posts.extend(remove(c, &room, user, now)?);
        }
        Ok(((), posts))
    })
    .await
}

/// A device was linked or revoked: every group the user is in must be reconciled.
pub(crate) async fn devices_changed(app: &App, org: [u8; 16], user: [u8; 16]) -> Result<(), Error> {
    let now = app.now();
    mailbox::commit(app, move |c| {
        c.execute(
            "DELETE FROM mailbox WHERE device_id IN (SELECT id FROM devices WHERE user_id = ?1 AND revoked_at IS NOT NULL)",
            [user],
        )?;
        let mut posts = Vec::new();
        for room in of_user(c, org, user)? {
            posts.extend(changed(c, room.id, now)?);
        }
        Ok(((), posts))
    })
    .await
}

/// Nobody holds the group's keys any more: the next device makes a new one.
fn start_over(c: &Connection, conversation: [u8; 16]) -> Result<(), Error> {
    for sql in [
        "UPDATE conversations SET epoch = 0 WHERE id = ?1",
        "DELETE FROM commits WHERE conversation_id = ?1",
        "DELETE FROM lost_devices WHERE conversation_id = ?1",
        "DELETE FROM mailbox WHERE conversation_id = ?1 AND seq = -1",
    ] {
        c.execute(sql, [conversation])?;
    }
    key_packages::spend(c, conversation, i64::MAX)
}

/// These devices need to be taken out of the group before they can be in it again.
fn lose(c: &Connection, conversation: [u8; 16], devices: &[[u8; 32]]) -> Result<(), Error> {
    for sql in [
        "INSERT OR IGNORE INTO lost_devices (conversation_id, device_id) VALUES (?1, ?2)",
        "DELETE FROM mailbox WHERE conversation_id = ?1 AND device_id = ?2 AND seq = -1",
    ] {
        for device in devices {
            c.execute(sql, params![conversation, device])?;
        }
    }
    if listed(c, conversation)?.is_empty() {
        start_over(c, conversation)?;
    }
    Ok(())
}

/// The devices that a commit must make the group's leaves, sorted.
pub(crate) fn listed(c: &Connection, conversation: [u8; 16]) -> Result<Vec<[u8; 32]>, Error> {
    let mut statement = c.prepare_cached(
        "SELECT d.id FROM conversation_members m JOIN devices d ON d.user_id = m.user_id
         WHERE m.conversation_id = ?1 AND d.revoked_at IS NULL AND d.id NOT IN
         (SELECT device_id FROM lost_devices WHERE conversation_id = ?1) ORDER BY d.id",
    )?;
    let rows = statement.query_map([conversation], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub async fn rejoin_group(app: &Arc<App>, s: &Session, req: protocol::RejoinGroup) -> Reply {
    app.rate("rejoin", &s.device, per_hour(REJOINS_PER_HOUR))?;
    let conversation = id16(&req.conversation_id)?;
    let (user, device, now) = (s.user, s.device, app.now());
    mailbox::commit(app, move |c| {
        let room = joined(c, conversation, user)?;
        lose(c, room.id, &[device])?;
        Ok(((), changed(c, room.id, now)?))
    })
    .await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

/// Devices whose commits or welcomes are about to be deleted undelivered can't follow their groups any more. The others
/// are told to take them out; [`found_again`] then has them added anew.
pub(crate) async fn lose_devices(app: &App) -> Result<(), Error> {
    let now = app.now();
    mailbox::commit(app, move |c| {
        let orgs: Vec<[u8; 16]> = c
            .prepare("SELECT id FROM orgs")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        let mut posts = Vec::new();
        for org in orgs {
            let days = policy::load(c, org)?.number(keys::RETENTION_UNDELIVERED_DAYS);
            let lost: Vec<([u8; 16], [u8; 32])> = c
                .prepare(
                    "SELECT DISTINCT m.conversation_id, m.device_id FROM mailbox m
                     JOIN conversations v ON v.id = m.conversation_id
                     WHERE m.seq = -1 AND m.created_at < ?1 AND v.org_id = ?2 ORDER BY 1",
                )?
                .query_map(params![now - days * DAY_MS, org], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect::<Result<_, _>>()?;
            for (conversation, device) in &lost {
                lose(c, *conversation, &[*device])?;
            }
            let mut rooms: Vec<[u8; 16]> = lost.into_iter().map(|(room, _)| room).collect();
            rooms.dedup();
            for room in rooms {
                posts.extend(changed(c, room, now)?);
            }
        }
        Ok(((), posts))
    })
    .await
}

/// After a commit: those left out by [`lose`] have no leaf now and may be added again.
pub(crate) fn found_again(
    c: &Connection,
    conversation: [u8; 16],
    now: i64,
) -> Result<Vec<Post>, Error> {
    let found = c.execute(
        "DELETE FROM lost_devices WHERE conversation_id = ?1",
        [conversation],
    )?;
    if found == 0 {
        return Ok(Vec::new());
    }
    changed(c, conversation, now)
}

fn channel_row(c: &Connection, room: &Room) -> Result<ChannelRow, Error> {
    Ok(ChannelRow {
        id: hex(&room.id),
        name: room.name.clone(),
        topic: room.topic.clone(),
        private: room.private,
        announcement: room.announcement,
        server_readable: room.protection == Protection::ServerReadable,
        members: u32::try_from(member_ids(c, room.id)?.len()).unwrap_or(u32::MAX),
    })
}

pub async fn admin_list(app: &App, org: [u8; 16]) -> Result<Vec<ChannelRow>, Error> {
    app.db
        .read(move |c| {
            let channels = select(
                c,
                "org_id = ?1 AND kind = ?2",
                &org,
                &(Kind::Channel as i32),
            )?;
            channels.iter().map(|room| channel_row(c, room)).collect()
        })
        .await
}

pub async fn admin_create(app: &App, org: [u8; 16], new: NewChannel) -> Result<ChannelRow, Error> {
    if new.server_readable {
        policy::require_on(app, org, keys::SECURITY_READABLE_CHANNELS).await?;
    }
    if new.private {
        policy::require_on(app, org, keys::CHANNELS_PRIVATE_ALLOWED).await?;
    }
    if new.announcement {
        policy::require_on(app, org, keys::CHANNELS_ANNOUNCEMENTS_ALLOWED).await?;
    }
    let room = Room {
        id: random()?,
        org,
        kind: Kind::Channel,
        protection: if new.server_readable {
            Protection::ServerReadable
        } else {
            Protection::E2ee
        },
        name: valid_name(&new.name)?,
        topic: valid_topic(&new.topic)?,
        private: new.private,
        announcement: new.announcement,
        disappear_after_ms: 0,
        epoch: 0,
        last_seq: 0,
        created_at: app.now(),
        created_by: None,
    };
    app.db
        .write(move |c| {
            insert(c, &policy::load(c, org)?, &room, None)?;
            audit::record(c, org, "", "created a channel", room.created_at)?;
            channel_row(c, &room)
        })
        .await
}
