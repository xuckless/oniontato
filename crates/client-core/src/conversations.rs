//! Conversations and members: what the server says, what only this device knows, and the MLS group behind each.

use std::{cmp::Ordering, time::Duration};

use oniontato_crypto::MemberDevice;
use oniontato_policy::keys;
use oniontato_protocol::{
    self as protocol, client_frame,
    prost::{Message as _, bytes::Bytes},
    sign,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    Id,
    action::OrgAction,
    ctx::{Ctx, Due, Error, random, reply},
    db::{Db, Table},
    event::Change,
    messages,
    state::{
        Aside, AsideKind, Conversation, ConversationKind, Member, Membership, Preview, Role, Trust,
    },
};

const MEMBERS_PAGE: u32 = 200;
/// How much each member adds to the span in which devices take their turn at a commit: about one turn each this far
/// apart, which has to be longer than it takes to hear of another's commit. Whoever makes a change doesn't wait.
const TURN_MS: u32 = 100;
/// The longest span, so that a large group whose devices are mostly away doesn't wait long for one that is here.
const TURNS_MS: u32 = 5000;
/// How long a commit or a welcome that should be on its way may take.
const PATIENCE: Duration = Duration::from_secs(30);
/// Far more than a conversation has.
const MOST_DEVICES: usize = 20_000;
/// As many as fit in one frame, with room to spare.
const KNOWN_KEYS: usize = 10_000;
/// By wire value, from `ROLE_GUEST` = 1.
const ROLES: [Role; 5] = [
    Role::Guest,
    Role::Member,
    Role::Moderator,
    Role::Admin,
    Role::Owner,
];
/// The same order as the protocol, from 1.
const KINDS: [ConversationKind; 3] = [
    ConversationKind::Direct,
    ConversationKind::Group,
    ConversationKind::Channel,
];

pub(crate) fn role(wire: i32) -> Role {
    usize::try_from(wire - 1)
        .ok()
        .and_then(|i| ROLES.get(i).copied())
        .unwrap_or_default()
}

fn kind(wire: i32) -> ConversationKind {
    usize::try_from(wire - 1)
        .ok()
        .and_then(|i| KINDS.get(i).copied())
        .unwrap_or_default()
}

#[derive(Serialize, Deserialize)]
pub(crate) struct StoredMember {
    pub wire: Vec<u8>,
    /// The id of the account key this person is held to: the first one seen, until the person here checks another. The server
    /// can't change it, so it can't pass off a device of its own as theirs.
    pub key: Vec<u8>,
    /// `key` was compared with them, out of band.
    pub verified: bool,
    /// Not in the org any more. Kept, or the server could bring them back with another key.
    pub removed: bool,
    /// The person here blocked them. Only this device and those linked from it afterwards know.
    pub blocked: bool,
}

impl StoredMember {
    pub(crate) fn view(&self) -> Option<Member> {
        let wire = protocol::Member::decode(self.wire.as_slice()).ok()?;
        Some(Member {
            id: Id::from_slice(&wire.user_id)?,
            role: role(wire.role),
            trust: match (wire.account_id == self.key, self.verified) {
                (false, _) => Trust::KeyChanged,
                (true, true) => Trust::Verified,
                (true, false) => Trust::Unverified,
            },
            username: wire.username,
            display_name: wire.display_name,
            online: wire.online,
            last_seen_at: wire.last_seen_at,
            suspended: wire.suspended,
            kit_used: wire.kit_used,
            custom_role: Id::from_slice(&wire.custom_role_id),
            leaves_at: (wire.leaves_at > 0).then_some(wire.leaves_at),
            blocked: self.blocked,
            ..Member::default()
        })
    }

    pub(crate) fn save(&self, db: &Db, user: &[u8]) -> Result<(), Error> {
        let bytes = serde_json::to_vec(self).map_err(|e| Error::Storage(e.to_string()))?;
        db.write(Table::Members, user, 0, &bytes)
    }
}

fn json<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(bytes).map_err(|e| Error::Storage(e.to_string()))
}

pub(crate) fn stored_member(db: &Db, user: &[u8]) -> Result<Option<StoredMember>, Error> {
    db.read(Table::Members, user)?.map(|b| json(&b)).transpose()
}

/// Stores a member as the server now describes them, held to the key they were first seen with.
pub(crate) fn keep_member(db: &Db, member: &protocol::Member) -> Result<Option<Member>, Error> {
    let old = stored_member(db, &member.user_id)?;
    let (key, verified, blocked) = old.map_or_else(
        || (member.account_id.to_vec(), false, false),
        |old| (old.key, old.verified, old.blocked),
    );
    let stored = StoredMember {
        wire: member.encode_to_vec(),
        key,
        verified,
        removed: false,
        blocked,
    };
    stored.save(db, &member.user_id)?;
    Ok(stored.view())
}

/// The keys this device holds members to, for a device being linked.
pub(crate) fn known_keys(db: &Db) -> Result<Vec<protocol::KnownKey>, Error> {
    db.scan(Table::Members)?
        .into_iter()
        .take(KNOWN_KEYS)
        .map(|row| {
            let stored: StoredMember = json(&row.value)?;
            Ok(protocol::KnownKey {
                user_id: row.key.into(),
                account_id: stored.key.into(),
                verified: stored.verified,
                blocked: stored.blocked,
            })
        })
        .collect()
}

/// On a new device, what the linking one knew. The members show once the server lists them, held to these keys.
pub(crate) fn keep_known(db: &Db, known: Vec<protocol::KnownKey>) -> Result<(), Error> {
    for one in known {
        let wire = protocol::Member {
            user_id: one.user_id.clone(),
            account_id: one.account_id.clone(),
            ..Default::default()
        };
        let stored = StoredMember {
            wire: wire.encode_to_vec(),
            key: one.account_id.to_vec(),
            verified: one.verified,
            removed: true,
            blocked: one.blocked,
        };
        stored.save(db, &one.user_id)?;
    }
    Ok(())
}

pub(crate) fn blocked(db: &Db, user: Id) -> Result<bool, Error> {
    Ok(stored_member(db, &user.0)?.is_some_and(|stored| stored.blocked))
}

/// The other person of a direct conversation with someone blocked here.
pub(crate) fn blocked_direct(ctx: &Ctx, chat: &Chat) -> Result<bool, Error> {
    let wire = chat.wire();
    if wire.kind() != protocol::ConversationKind::Direct {
        return Ok(false);
    }
    for member in wire.member_ids.iter().filter_map(|m| Id::from_slice(m)) {
        if blocked(&ctx.db, member)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Takes what waits unread from someone just blocked out of their direct conversation's count.
pub(crate) fn quieten(ctx: &Ctx, member: Id) -> Result<(), Error> {
    for row in ctx.db.scan(Table::Conversations)? {
        let mut chat: Chat = json(&row.value)?;
        if let Some(id) = Id::from_slice(&row.key)
            && chat.wire().member_ids.iter().any(|m| m[..] == member.0)
            && blocked_direct(ctx, &chat)?
        {
            (chat.unread, chat.mentions) = (0, 0);
            chat.save(ctx, id)?;
        }
    }
    Ok(())
}

/// Nothing is said to someone blocked here; and with `security.key_change` on "block", nothing more where someone's
/// key is in doubt.
pub(crate) fn may_speak(ctx: &Ctx, conversation: Id) -> Result<(), Error> {
    let Some(me) = ctx.me() else { return Ok(()) };
    match Chat::load(&ctx.db, conversation) {
        Ok(chat) if blocked_direct(ctx, &chat)? => {
            return Err(Error::Invalid(
                "You blocked this person. Unblock them to write or call.",
            ));
        }
        // Nothing known of it yet, so nobody in it can have been blocked.
        Ok(chat) if chat.standing == Standing::Gone => {
            return Err(Error::Invalid(
                "The server no longer has this conversation. You can still read it here.",
            ));
        }
        Ok(_) | Err(Error::Invalid(_)) => {}
        Err(error) => return Err(error),
    }
    let doubted = || {
        let members = me.conversations.iter().find(|c| c.id == conversation);
        members.is_some_and(|c| {
            c.members
                .iter()
                .filter_map(|m| me.members.get(m))
                .any(|m| m.trust == Trust::KeyChanged)
        })
    };
    if me.policy.text(keys::SECURITY_KEY_CHANGE) == "block" && doubted() {
        return Err(Error::Invalid(
            "Someone's key here has changed. Compare safety numbers with them before writing.",
        ));
    }
    Ok(())
}

pub(crate) fn members(db: &Db) -> Result<Vec<Member>, Error> {
    Ok(db
        .scan(Table::Members)?
        .iter()
        .filter_map(|row| json::<StoredMember>(&row.value).ok())
        .filter(|stored| !stored.removed)
        .filter_map(|stored| stored.view())
        .collect())
}

pub(crate) fn members_changed(ctx: &Ctx, members: &[protocol::Member]) -> Result<(), Error> {
    let mut shown = Vec::with_capacity(members.len());
    for member in members {
        shown.extend(keep_member(&ctx.db, member)?);
    }
    ctx.emit.change(ctx.account, Change::Members(shown));
    Ok(())
}

/// Members by id: people one shares a conversation with are answered whatever the directory shows.
async fn fetch_these(ctx: &Ctx, user_ids: &[Bytes]) -> Result<Vec<protocol::Member>, Error> {
    let mut found = Vec::new();
    // The server refuses more than a page at once.
    for ids in user_ids.chunks(MEMBERS_PAGE as usize) {
        let list = protocol::ListMembers {
            user_ids: ids.to_vec(),
            ..Default::default()
        };
        let members = reply!(
            ctx.conn
                .request(client_frame::Body::ListMembers(list))
                .await?,
            Members
        )?
        .members;
        members_changed(ctx, &members)?;
        found.extend(members);
    }
    Ok(found)
}

/// Every member, page by page.
pub(crate) async fn fetch_members(ctx: &Ctx) -> Result<(), Error> {
    let mut after = Vec::new();
    let mut here = Vec::new();
    loop {
        let list = protocol::ListMembers {
            query: String::new(),
            limit: MEMBERS_PAGE,
            after_user_id: after.into(),
            ..Default::default()
        };
        let page = reply!(
            ctx.conn
                .request(client_frame::Body::ListMembers(list))
                .await?,
            Members
        )?;
        members_changed(ctx, &page.members)?;
        here.extend(page.members.iter().map(|m| Bytes::clone(&m.user_id)));
        match page.members.last() {
            Some(last) if page.more => after = last.user_id.to_vec(),
            _ => break,
        }
    }
    // Who was here before and isn't listed has left, unless the directory only hides them.
    let known: Vec<Bytes> = members(&ctx.db)?
        .iter()
        .map(|m| Bytes::from(m.id.0.to_vec()))
        .filter(|id| !here.contains(id))
        .collect();
    let found = fetch_these(ctx, &known).await?;
    for id in known
        .iter()
        .filter(|id| !found.iter().any(|m| m.user_id == **id))
    {
        member_removed(ctx, id)?;
    }
    Ok(())
}

pub(crate) fn member_removed(ctx: &Ctx, user: &[u8]) -> Result<(), Error> {
    if let Some(mut stored) = stored_member(&ctx.db, user)? {
        stored.removed = true;
        stored.save(&ctx.db, user)?;
    }
    if let Some(id) = Id::from_slice(user) {
        ctx.emit.change(ctx.account, Change::MemberRemoved(id));
    }
    Ok(())
}

/// Whether the server still has a conversation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Standing {
    #[default]
    Listed,
    /// It no longer does, and never said this person is out: what is here stays until they delete it.
    Gone,
}

/// How long a group from before a restore is left alone, so that the mail it can still open is read first.
const OLD_MAIL: Duration = Duration::from_secs(2);

/// What the server said at the last sign-in: see `Session.restore_floor`.
pub(crate) const RESTORE_FLOOR: &[u8] = b"restore_floor";

fn number(db: &Db, key: &[u8]) -> u64 {
    let stored = db.read(Table::Meta, key).ok().flatten();
    stored
        .and_then(|bytes| bytes.try_into().ok())
        .map_or(0, u64::from_be_bytes)
}

fn made_under(id: Id) -> Vec<u8> {
    [b"group_under".as_slice(), &id.0].concat()
}

/// Whether the group of a conversation was made under the restore floor in force. One that wasn't can still open
/// what was said under it, but says and commits nothing: the server started its groups over, and others may already
/// count the same numbers in a new one.
fn current(ctx: &Ctx, id: Id) -> bool {
    number(&ctx.db, &made_under(id)) == number(&ctx.db, RESTORE_FLOOR)
}

/// The epoch of the group that may be spoken in.
pub(crate) fn group_epoch(ctx: &Ctx, id: Id) -> Option<u64> {
    ctx.core().epoch(id.0).filter(|_| current(ctx, id))
}

/// A group was just made or welcomed to, by the event of this number if by one.
pub(crate) fn made_group(ctx: &Ctx, id: Id, event: Option<u64>) -> Result<(), Error> {
    let floor = number(&ctx.db, RESTORE_FLOOR);
    // A welcome from before the restore may still be waiting in the server's mail.
    if event.is_some_and(|event| event <= floor) {
        return Ok(());
    }
    ctx.db
        .write(Table::Meta, &made_under(id), 0, &floor.to_be_bytes())
}

fn gone(db: &Db, id: Id) -> bool {
    Chat::load(db, id).is_ok_and(|chat| chat.standing == Standing::Gone)
}

/// A conversation as stored: the server's description and what is ours alone.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Chat {
    wire: Vec<u8>,
    pub unread: u32,
    pub mentions: u32,
    pub muted: bool,
    /// Sender, text, time.
    pub last: Option<([u8; 16], String, i64)>,
    /// How far each other member has read.
    pub reads: Vec<([u8; 16], u64)>,
    /// Our messages up to this seq are marked as read by everyone.
    pub read_by_all: u64,
    /// The newest seq we have seen here.
    pub read_to: u64,
    /// The newest seq we sent a read receipt for.
    pub receipt_sent: u64,
    pub typed_at: i64,
    pub draft: String,
    /// An encrypted one with other members, none of whom has a device in the group yet: what is said waits.
    pub unreached: bool,
    /// The newest number there was when this device first heard of an encrypted conversation; 0 once something from
    /// before then turns out to be readable after all, or when there was nothing.
    pub before: u64,
    #[serde(default)]
    pub standing: Standing,
}

impl Chat {
    pub(crate) fn load(db: &Db, id: Id) -> Result<Self, Error> {
        json(
            &db.read(Table::Conversations, &id.0)?
                .ok_or(Error::Invalid("That conversation is gone."))?,
        )
    }

    pub(crate) fn wire(&self) -> protocol::Conversation {
        protocol::Conversation::decode(self.wire.as_slice()).unwrap_or_default()
    }

    pub(crate) fn server_readable(&self) -> bool {
        self.wire().protection() == protocol::Protection::ServerReadable
    }

    pub(crate) fn store(&self, db: &Db, id: Id) -> Result<(), Error> {
        let bytes = serde_json::to_vec(self).map_err(|e| Error::Storage(e.to_string()))?;
        db.write(Table::Conversations, &id.0, 0, &bytes)
    }

    /// Stores and shows it.
    pub(crate) fn save(&self, ctx: &Ctx, id: Id) -> Result<(), Error> {
        self.store(&ctx.db, id)?;
        ctx.emit.change(
            ctx.account,
            Change::Conversation(Box::new(self.view(ctx, id))),
        );
        Ok(())
    }

    fn view(&self, ctx: &Ctx, id: Id) -> Conversation {
        let wire = self.wire();
        let server_readable = wire.protection() == protocol::Protection::ServerReadable;
        let membership = if self.standing == Standing::Gone {
            Membership::Gone
        } else if !wire.joined {
            Membership::NotJoined
        } else if !server_readable && group_epoch(ctx, id).unwrap_or(0) == 0 {
            Membership::WaitingForKeys
        } else {
            Membership::Joined
        };
        Conversation {
            id,
            kind: kind(wire.kind),
            server_readable,
            members: wire
                .member_ids
                .iter()
                .filter_map(|m| Id::from_slice(m))
                .collect(),
            membership,
            my_role: role(wire.my_role),
            // A direct one is titled from the other person, by the reducer.
            title: wire.name,
            topic: wire.topic,
            private: wire.private,
            announcement: wire.announcement,
            unread: self.unread,
            mentions: self.mentions,
            muted: self.muted,
            last_message: self.last.as_ref().map(|(sender, text, sent_at)| Preview {
                sender: Id(*sender),
                text: text.clone(),
                sent_at: *sent_at,
            }),
            disappear_after_ms: wire.disappear_after_ms,
            pinned: wire.pinned_seqs,
            draft: self.draft.clone(),
            unreached: self.unreached,
            missed_history: self.before > 0 && wire.joined,
            ..Conversation::default()
        }
    }
}

pub(crate) fn all(ctx: &Ctx) -> Result<Vec<Conversation>, Error> {
    ctx.db
        .scan(Table::Conversations)?
        .iter()
        .filter_map(|row| Some((Id::from_slice(&row.key)?, &row.value)))
        .map(|(id, value)| Ok(json::<Chat>(value)?.view(ctx, id)))
        .collect()
}

/// What a conversation is never changes, whatever the server says: it could otherwise make an encrypted one readable,
/// or put a third person into a direct one.
fn consistent(old: Option<&protocol::Conversation>, new: &protocol::Conversation) -> bool {
    use protocol::{ConversationKind::Channel, ConversationKind::Direct, Protection::E2ee};
    let direct = new.kind() == Direct;
    let same = old.is_none_or(|old| {
        old.kind == new.kind
            && old.protection == new.protection
            && (!direct
                || old.member_ids.len() < 2
                || new.member_ids.iter().all(|m| old.member_ids.contains(m)))
    });
    same && (new.protection() == E2ee || new.kind() == Channel)
        && (!direct || new.member_ids.len() <= 2)
}

/// Takes the server's description. The group is compared with it a little later, each device at its own moment: the
/// first one makes the commit, and the others find nothing left to do.
pub(crate) async fn upsert(ctx: &Ctx, wire: protocol::Conversation) -> Result<Id, Error> {
    let id = Id::from_slice(&wire.conversation_id).ok_or(Error::Protocol)?;
    let old = match Chat::load(&ctx.db, id) {
        Err(Error::Invalid(_)) => None,
        loaded => Some(loaded?),
    };
    if !consistent(old.as_ref().map(Chat::wire).as_ref(), &wire) {
        return Err(Error::Invalid(
            "The server tried to change what a conversation is. Nothing was sent.",
        ));
    }
    let before = old.as_ref().map(Chat::wire);
    let first = old.is_none();
    let mut chat = old.unwrap_or_default();
    if first && wire.protection() == protocol::Protection::E2ee {
        chat.before = wire.last_seq;
    }
    let repinned = chat.wire().pinned_seqs != wire.pinned_seqs;
    chat.wire = wire.encode_to_vec();
    // Listed again, say by a newer backup.
    chat.standing = Standing::Listed;
    messages::settle_reads(ctx, id, &mut chat)?;
    chat.save(ctx, id)?;
    if !wire.joined {
        ctx.crypto(|core| core.forget_group(id.0))?;
    } else if !chat.server_readable() {
        let old = ctx.core().epoch(id.0).is_some() && !current(ctx, id);
        let settle = if old { OLD_MAIL } else { Duration::ZERO };
        ctx.later(Due::Reconcile(id), turn(&wire)? + settle);
    }
    // After the group is seen to: a note is only a nicety, and must never keep someone who left in it.
    if let Some(before) = before
        && let Err(error) = note_joined(ctx, id, before, &wire).await
    {
        log::warn!("no note of who joined: {error}");
    }
    let pins = |aside: &Aside| aside.conversation == id && aside.kind == AsideKind::Pins;
    if repinned && ctx.me().and_then(|a| a.aside.as_ref().map(pins)) == Some(true) {
        messages::aside(ctx, id, AsideKind::Pins).await?;
    }
    Ok(id)
}

/// Says in a group or a channel who came while this person was in it to see them come, by the server's word.
async fn note_joined(
    ctx: &Ctx,
    id: Id,
    old: protocol::Conversation,
    new: &protocol::Conversation,
) -> Result<(), Error> {
    if !old.joined || !new.joined || new.kind() == protocol::ConversationKind::Direct {
        return Ok(());
    }
    let me = ctx.me().map(|me| me.me);
    let came = new.member_ids.iter();
    let came = came.filter(|m| !old.member_ids.contains(m) && Id::from_slice(m) != me);
    let mut unknown = Vec::new();
    for user in came.clone() {
        if stored_member(&ctx.db, user)?.is_none() {
            unknown.push(user.clone());
        }
    }
    if !unknown.is_empty() {
        fetch_these(ctx, &unknown).await?;
    }
    for user in came.filter_map(|user| Id::from_slice(user)) {
        let name = stored_member(&ctx.db, &user.0)?
            .and_then(|stored| stored.view())
            .map(|member| member.display_name);
        if let Some(name) = name {
            messages::note(ctx, id, user, format!("{name} joined"))?;
        }
    }
    Ok(())
}

/// This device's moment within a span that grows with the conversation.
fn turn(wire: &protocol::Conversation) -> Result<Duration, Error> {
    let members = (wire.member_ids.len() as u32).max(1);
    let span = TURN_MS.saturating_mul(members).min(TURNS_MS);
    Ok(Duration::from_millis(
        (u32::from_le_bytes(random()?) % span).into(),
    ))
}

/// A commit or a welcome was applied: a check that waited for it can go ahead, and someone may have been reached.
pub(crate) fn caught_up(ctx: &Ctx, id: Id) -> Result<(), Error> {
    let chat = Chat::load(&ctx.db, id)?;
    let waited = ctx.cancel(Due::Rejoin(id));
    if waited || chat.unreached {
        ctx.later(Due::Reconcile(id), turn(&chat.wire())?);
    }
    Ok(())
}

pub(crate) fn remove(ctx: &Ctx, id: Id) -> Result<(), Error> {
    ctx.db.remove(Table::Conversations, &id.0)?;
    ctx.db.remove(Table::Commits, &id.0)?;
    messages::forget_files(ctx, id)?;
    for table in [Table::Messages, Table::Seqs, Table::Timers] {
        ctx.db.remove_prefix(table, &id.0)?;
    }
    messages::forget_outgoing(ctx, id)?;
    ctx.crypto(|core| core.forget_group(id.0))?;
    ctx.emit
        .change(ctx.account, Change::ConversationRemoved(id));
    Ok(())
}

/// Takes the server's list. Only its word that this person is out removes anything: one it merely doesn't list is
/// one it doesn't know, and stays to be read.
pub(crate) async fn sync(ctx: &Ctx) -> Result<(), Error> {
    let body = client_frame::Body::ListConversations(protocol::ListConversations {});
    let reply = reply!(ctx.conn.request(body).await?, Conversations)?;
    for row in ctx.db.scan(Table::Conversations)? {
        let Some(id) = Id::from_slice(&row.key) else {
            continue;
        };
        let mut chat: Chat = json(&row.value)?;
        let listed = reply
            .conversations
            .iter()
            .any(|c| c.conversation_id[..] == row.key[..]);
        let joined = chat.wire().joined;
        let out = reply.removed_ids.iter().any(|r| r[..] == row.key[..]);
        // A public channel never joined is a line in the directory, with nothing of this person's in it.
        let entry_only = !joined && chat.last.is_none() && chat.standing == Standing::Listed;
        if (out && (joined || !listed)) || (!listed && entry_only) {
            remove(ctx, id)?;
        } else if !listed {
            ctx.cancel(Due::Reconcile(id));
            ctx.cancel(Due::Rejoin(id));
            chat.standing = Standing::Gone;
            chat.save(ctx, id)?;
        }
    }
    for conversation in reply.conversations {
        // One broken group must not stop the others.
        match upsert(ctx, conversation).await {
            // The next connection starts over.
            Err(error @ (Error::Offline | Error::Storage(_))) => return Err(error),
            Err(error) => log::warn!("catching up on a conversation: {error}"),
            Ok(_) => {}
        }
    }
    Ok(())
}

/// Whether the account key the server names for this device's owner is the one we hold them to. None: a member we
/// don't know yet.
fn owner_known(
    ctx: &Ctx,
    own_key: &[u8],
    me: Id,
    device: &MemberDevice,
) -> Result<Option<bool>, Error> {
    if device.user_id[..] == me.0 {
        return Ok(Some(device.account_key[..] == *own_key));
    }
    let Some(stored) = stored_member(&ctx.db, &device.user_id)? else {
        return Ok(None);
    };
    let pinned = stored.key[..] == sign::id(&device.account_key);
    Ok((!stored.removed).then_some(pinned))
}

/// The server's whole device list, however many replies it takes. The epoch is the first reply's: should it move on
/// meanwhile, a commit made from this list is refused and made again.
async fn all_devices(ctx: &Ctx, id: Id) -> Result<protocol::ConversationDevices, Error> {
    let mut get = protocol::GetConversationDevices {
        conversation_id: id.0.to_vec().into(),
        after: Default::default(),
    };
    let mut all = None::<protocol::ConversationDevices>;
    loop {
        let page = reply!(
            ctx.conn
                .request(client_frame::Body::GetConversationDevices(get.clone()))
                .await?,
            ConversationDevices
        )?;
        let last = page
            .devices
            .iter()
            .chain(&page.former)
            .filter_map(|one| one.device.as_ref())
            .map(|device| device.device_id.clone())
            .max();
        let more = page.more;
        match &mut all {
            Some(all) => {
                all.devices.extend(page.devices);
                all.former.extend(page.former);
            }
            None => all = Some(page),
        }
        let all_len = all.as_ref().map_or(0, |all| all.devices.len());
        match last {
            // Ids only go up, and the list has an end: a server can't keep this going.
            Some(last) if more && last > get.after && all_len < MOST_DEVICES => get.after = last,
            _ => return all.ok_or(Error::Protocol),
        }
    }
}

/// The devices the server lists, each checked to belong to a member as we know them: otherwise the server could put a
/// device of its own into the group. Remembers whose they are, which is how a message's sender is known.
pub(crate) async fn devices(ctx: &Ctx, id: Id) -> Result<protocol::ConversationDevices, Error> {
    let mut list = all_devices(ctx, id).await?;
    let identity = ctx
        .core()
        .identity()?
        .ok_or(Error::Invalid("This device has no account."))?;
    let me = Id::from_slice(&identity.user_id).ok_or(Error::Protocol)?;
    let check = |device| owner_known(ctx, &identity.account_key, me, device);
    // Everyone listed must be shown in the conversation, so nobody listens in unseen.
    let shown = Chat::load(&ctx.db, id)?.wire().member_ids;
    // Someone who just joined may be listed before we hear of them.
    let mut unknown = Vec::new();
    for device in list.devices.iter().chain(&list.former) {
        if check(device)?.is_none() {
            unknown.push(device.user_id.clone());
        }
    }
    if !unknown.is_empty() {
        unknown.dedup();
        fetch_these(ctx, &unknown).await?;
    }
    let mut listed = std::collections::BTreeSet::new();
    for device in &list.devices {
        let device_id = &device.device.as_ref().ok_or(Error::Protocol)?.device_id;
        let owner = ctx.db.read(Table::Devices, device_id)?;
        if check(device)? != Some(true)
            || !shown.contains(&device.user_id)
            // A device is one person's, for good.
            || !listed.insert(device_id)
            || owner.is_some_and(|owner| owner[..] != device.user_id[..])
        {
            return Err(Error::Invalid(
                "The server listed a device that does not belong to a member as this device knows them. It was kept out.",
            ));
        }
    }
    // Those gone from the list are held to the same: the key this device first saw their owner with, one owner for
    // good, and not listed twice. The core checks the cert as it takes it; the current list replaces what it takes here.
    let mut former = Vec::with_capacity(list.former.len());
    for device in std::mem::take(&mut list.former) {
        let pinned = match device.user_id[..] == me.0 {
            true => device.account_key == identity.account_key,
            false => stored_member(&ctx.db, &device.user_id)?
                .is_some_and(|stored| stored.key[..] == sign::id(&device.account_key)),
        };
        let device_id = &device.device.as_ref().ok_or(Error::Protocol)?.device_id;
        let owner = ctx.db.read(Table::Devices, device_id)?;
        let one = std::slice::from_ref(&device);
        if pinned
            && owner.is_none_or(|owner| owner[..] == device.user_id[..])
            && !listed.contains(device_id)
            && ctx.core().set_devices(id.0, one).is_ok()
        {
            former.push(device);
        }
    }
    drop(listed);
    list.former = former;
    note_recovered(ctx, id, me, &list.devices)?;
    // Only now: the certs are checked against these account keys.
    ctx.crypto(|core| core.set_devices(id.0, &list.devices))?;
    for device in list.devices.iter().chain(&list.former) {
        let cert = device.device.as_ref().ok_or(Error::Protocol)?;
        ctx.db
            .write(Table::Devices, &cert.device_id, 0, &device.user_id)?;
    }
    Ok(list)
}

/// Says in a direct conversation, once, that the other person, whose safety number was compared, is on a device that
/// came with a recovery kit: by the server's word.
fn note_recovered(ctx: &Ctx, id: Id, me: Id, devices: &[MemberDevice]) -> Result<(), Error> {
    if Chat::load(&ctx.db, id)?.wire().kind() != protocol::ConversationKind::Direct {
        return Ok(());
    }
    for device in devices
        .iter()
        .filter(|d| d.recovery && d.user_id[..] != me.0)
    {
        let Some(cert) = &device.device else { continue };
        let key = [b"recovered".as_slice(), &cert.device_id].concat();
        let verified = stored_member(&ctx.db, &device.user_id)?.filter(|stored| stored.verified);
        if let Some(member) = verified.and_then(|stored| stored.view())
            && ctx.db.read(Table::Extra, &key)?.is_none()
        {
            let words = format!(
                "{} signed in on a new device with a recovery kit",
                member.display_name
            );
            messages::note(ctx, id, member.id, words)?;
            ctx.db.write(Table::Extra, &key, 0, &[])?;
        }
    }
    Ok(())
}

/// Sends the stored commit and settles it. Without an answer it stays stored, and is sent again before anything else
/// is done with the group: the server gives the same answer to the same commit.
pub(crate) async fn settle(ctx: &Ctx, id: Id) -> Result<(), Error> {
    let Some(bytes) = ctx.db.read(Table::Commits, &id.0)? else {
        return Ok(());
    };
    // One made before the server's data went back is for a group that is dead.
    if !current(ctx, id) {
        ctx.crypto(|core| core.commit_refused(id.0))?;
        return ctx.db.remove(Table::Commits, &id.0);
    }
    let commit = protocol::SendCommit::decode(bytes.as_slice()).map_err(|_| Error::Protocol)?;
    let refused = match ctx
        .conn
        .request(client_frame::Body::SendCommit(commit))
        .await
    {
        Ok(_) => {
            ctx.crypto(|core| core.commit_accepted(id.0))?;
            None
        }
        Err(error) if error.code().is_none() => return Err(error),
        Err(error) => {
            ctx.crypto(|core| core.commit_refused(id.0))?;
            // Another commit won and arrives as an event, or the members changed meanwhile.
            let again = matches!(
                error.code(),
                Some(protocol::ErrorCode::StaleEpoch | protocol::ErrorCode::Conflict)
            );
            if again {
                let wait = turn(&Chat::load(&ctx.db, id)?.wire())?;
                ctx.later(Due::Reconcile(id), wait);
            }
            if again { None } else { Some(error) }
        }
    };
    ctx.db.remove(Table::Commits, &id.0)?;
    refused.map_or(Ok(()), Err)
}

/// Makes the group's leaves the devices the server lists. The server accepts one commit for each epoch.
pub(crate) async fn reconcile(ctx: &Ctx, id: Id) -> Result<(), Error> {
    let chat = Chat::load(&ctx.db, id)?;
    if chat.server_readable() || !chat.wire().joined || chat.standing == Standing::Gone {
        return Ok(());
    }
    ctx.cancel(Due::Reconcile(id));
    settle(ctx, id).await?;
    let list = devices(ctx, id).await?;
    // A new group starts at 0, and so does one that everybody left.
    let epoch = group_epoch(ctx, id);
    match epoch.unwrap_or(0).cmp(&list.epoch) {
        // Others are ahead. Their commits or a welcome are on the way; see `caught_up`.
        Ordering::Less => {
            ctx.later(Due::Rejoin(id), PATIENCE);
            return Ok(());
        }
        Ordering::Equal if epoch.is_some() => {}
        // No group to speak in, or one ahead of the server: one from before a restore goes here.
        Ordering::Equal | Ordering::Greater => {
            ctx.crypto(|core| core.forget_group(id.0))?;
            ctx.crypto(|core| core.create_group(id.0))?;
            made_group(ctx, id, None)?;
        }
    }
    // The others have to take this device out first; then they add it again.
    if !listed(ctx, &list)? {
        return Ok(());
    }
    let missing = ctx.core().missing_devices(id.0, &list.devices)?;
    let mut packages = Vec::new();
    if !missing.is_empty() {
        let claim = protocol::ClaimKeyPackages {
            conversation_id: id.0.to_vec().into(),
            device_ids: missing.iter().cloned().map(Into::into).collect(),
        };
        let body = client_frame::Body::ClaimKeyPackages(claim);
        let claimed = reply!(ctx.conn.request(body).await?, ClaimedKeyPackages)?;
        packages.extend(
            claimed
                .packages
                .into_iter()
                .map(|p| (p.device_id.to_vec(), p.key_package.to_vec())),
        );
    }
    let pending = ctx.crypto(|core| core.reconcile(id.0, &list.devices, &packages))?;
    let me = ctx.core().identity()?.map(|identity| identity.user_id);
    // Of the other people's devices: whether each is in the group, or can be added now.
    let mut reached = Vec::new();
    for one in &list.devices {
        if let Some(device) = &one.device
            && Some(&one.user_id[..]) != me.as_deref()
        {
            let id = device.device_id.to_vec();
            reached.push(!missing.contains(&id) || packages.iter().any(|(added, _)| *added == id));
        }
    }
    let mut chat = Chat::load(&ctx.db, id)?;
    // Were something said now, nobody else could ever read it.
    chat.unreached = chat.wire().member_ids.len() > 1 && !reached.contains(&true);
    chat.store(&ctx.db, id)?;
    let Some(pending) = pending else {
        return Ok(());
    };
    let commit = protocol::SendCommit {
        conversation_id: id.0.to_vec().into(),
        epoch: pending.epoch,
        commit: pending.commit.into(),
        welcome: pending.welcome.into(),
        welcome_device_ids: pending
            .welcome_device_ids
            .into_iter()
            .map(Into::into)
            .collect(),
        devices_sha256: print(&list).into(),
    };
    ctx.db
        .write(Table::Commits, &id.0, 0, &commit.encode_to_vec())?;
    settle(ctx, id).await?;
    // It may have stopped waiting for keys.
    Chat::load(&ctx.db, id)?.save(ctx, id)
}

fn listed(ctx: &Ctx, list: &protocol::ConversationDevices) -> Result<bool, Error> {
    let own = ctx.core().identity()?.map(|identity| identity.device_id);
    let mut devices = list.devices.iter().filter_map(|one| one.device.as_ref());
    Ok(devices.any(|device| Some(&device.device_id[..]) == own.as_deref()))
}

/// Tells the server which list a commit was made for.
fn print(list: &protocol::ConversationDevices) -> Vec<u8> {
    let mut ids: Vec<_> = list
        .devices
        .iter()
        .filter_map(|one| Some(&one.device.as_ref()?.device_id))
        .collect();
    ids.sort_unstable();
    ids.into_iter()
        .fold(Sha256::new(), |hash, id| hash.chain_update(id))
        .finalize()
        .to_vec()
}

/// Asks to be added again, if this device still can't follow its group.
pub(crate) async fn rejoin(ctx: &Ctx, id: Id) -> Result<(), Error> {
    let list = devices(ctx, id).await?;
    let behind = group_epoch(ctx, id).unwrap_or(0) < list.epoch;
    if !behind || !listed(ctx, &list)? {
        return Ok(());
    }
    let rejoin = protocol::RejoinGroup {
        conversation_id: id.0.to_vec().into(),
    };
    ctx.conn
        .request(client_frame::Body::RejoinGroup(rejoin))
        .await?;
    ctx.crypto(|core| core.forget_group(id.0))?;
    Chat::load(&ctx.db, id)?.save(ctx, id)
}

fn ids(list: &[Id]) -> Vec<Bytes> {
    list.iter().map(|id| id.0.to_vec().into()).collect()
}

/// A request answered by the conversation as it now is.
async fn change(ctx: &Ctx, body: client_frame::Body) -> Result<Id, Error> {
    let conversation = reply!(ctx.conn.request(body).await?, Conversation)?;
    let id = upsert(ctx, conversation).await?;
    // Whoever makes a change also makes its commit, at once.
    reconcile(ctx, id).await?;
    Ok(id)
}

pub(crate) async fn handle(ctx: &Ctx, action: OrgAction) -> Result<(), Error> {
    // What the server no longer has is left or deleted here, online or not.
    if let OrgAction::Leave(conversation) | OrgAction::DeleteConversation(conversation) = action
        && gone(&ctx.db, conversation)
    {
        return remove(ctx, conversation);
    }
    // Muting is ours alone; everything else needs the server, and waiting for it would hold up the queue.
    if !ctx.conn.online() && !matches!(action, OrgAction::Mute { .. }) {
        return Err(Error::Offline);
    }
    let id = |id: Id| Bytes::from(id.0.to_vec());
    let open = |conversation| {
        ctx.emit.change(ctx.account, Change::Open(conversation));
        messages::open(ctx, conversation)
    };
    match action {
        OrgAction::OpenDirect(user) => {
            let existing = ctx.me().and_then(|me| {
                let direct = |c: &&Conversation| {
                    c.kind == ConversationKind::Direct
                        && c.membership != Membership::Gone
                        && c.members.contains(&user)
                };
                me.conversations.iter().find(direct).map(|c| c.id)
            });
            let found = match existing {
                Some(found) => found,
                None => {
                    let create = protocol::CreateConversation {
                        kind: protocol::ConversationKind::Direct as i32,
                        protection: protocol::Protection::E2ee as i32,
                        member_ids: ids(&[user]),
                        ..Default::default()
                    };
                    let conversation = reply!(
                        ctx.conn
                            .request(client_frame::Body::CreateConversation(create))
                            .await?,
                        Conversation
                    )?;
                    // It opens under this person's name: it must be theirs.
                    if conversation.kind() != protocol::ConversationKind::Direct
                        || !conversation.member_ids.iter().any(|m| m[..] == user.0)
                    {
                        return Err(Error::Protocol);
                    }
                    upsert(ctx, conversation).await?
                }
            };
            open(found)?;
        }
        OrgAction::CreateConversation {
            kind,
            name,
            topic,
            private,
            announcement,
            server_readable,
            members,
        } => {
            let protection = match server_readable {
                true => protocol::Protection::ServerReadable,
                false => protocol::Protection::E2ee,
            };
            let create = protocol::CreateConversation {
                kind: KINDS
                    .iter()
                    .position(|k| *k == kind)
                    .map_or(0, |i| i as i32 + 1),
                protection: protection as i32,
                name,
                topic,
                private,
                announcement,
                member_ids: ids(&members),
            };
            let made = change(ctx, client_frame::Body::CreateConversation(create)).await?;
            open(made)?;
        }
        OrgAction::UpdateConversation {
            conversation,
            name,
            topic,
            announcement,
            disappear_after_ms,
        } => {
            let update = protocol::UpdateConversation {
                conversation_id: id(conversation),
                name,
                topic,
                announcement,
                disappear_after_ms,
            };
            change(ctx, client_frame::Body::UpdateConversation(update)).await?;
        }
        OrgAction::ChangeMembers {
            conversation,
            add,
            remove,
        } => {
            let members = protocol::ChangeMembers {
                conversation_id: id(conversation),
                add: ids(&add),
                remove: ids(&remove),
            };
            change(ctx, client_frame::Body::ChangeMembers(members)).await?;
        }
        OrgAction::JoinChannel(conversation) => {
            let join = protocol::JoinChannel {
                conversation_id: id(conversation),
            };
            change(ctx, client_frame::Body::JoinChannel(join)).await?;
        }
        OrgAction::Leave(conversation) => {
            let leave = protocol::LeaveConversation {
                conversation_id: id(conversation),
            };
            ctx.conn
                .request(client_frame::Body::LeaveConversation(leave))
                .await?;
            // The server's event removes it here, in order with everything else about it.
        }
        OrgAction::DeleteConversation(conversation) => {
            let delete = protocol::DeleteConversation {
                conversation_id: id(conversation),
            };
            ctx.conn
                .request(client_frame::Body::DeleteConversation(delete))
                .await?;
        }
        OrgAction::Mute {
            conversation,
            muted,
        } => {
            let mut chat = Chat::load(&ctx.db, conversation)?;
            chat.muted = muted;
            chat.save(ctx, conversation)?;
        }
        OrgAction::Pin {
            conversation,
            message,
            pinned,
        } => {
            let pin = protocol::PinMessage {
                conversation_id: id(conversation),
                seq: messages::seq(ctx, conversation, message)?,
                pinned,
            };
            let wire = reply!(
                ctx.conn
                    .request(client_frame::Body::PinMessage(pin))
                    .await?,
                Conversation
            )?;
            upsert(ctx, wire).await?;
        }
        _ => {}
    }
    // What waited for a commit can go out.
    messages::flush(ctx).await
}

/// Fetches what the server's readable channels have that this device doesn't: what was still undelivered when the org's
/// time for it ran out comes no other way. A device signing in for the first time fetches nothing; history is on demand.
pub(crate) async fn catch_up(ctx: &Ctx) -> Result<(), Error> {
    if ctx.db.read(Table::Meta, b"been_online")?.is_none() {
        return ctx.db.write(Table::Meta, b"been_online", 0, &[]);
    }
    for conversation in ctx
        .me()
        .map(|a| a.conversations.clone())
        .unwrap_or_default()
    {
        if conversation.server_readable && conversation.membership == Membership::Joined {
            let last = Chat::load(&ctx.db, conversation.id)?.wire().last_seq;
            messages::fetch_missed(ctx, conversation.id, last).await?;
        }
    }
    Ok(())
}
