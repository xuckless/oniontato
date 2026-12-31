//! Conversations and members: what the server says, what only this device knows, and the MLS group behind each.

use std::{cmp::Ordering, time::Duration};

use oniontato_crypto::MemberDevice;
use oniontato_policy::keys;
use oniontato_protocol::{self as protocol, client_frame, prost::Message as _};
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
    pub key_changed: bool,
    #[serde(default)]
    pub verified: bool,
}

impl StoredMember {
    pub(crate) fn view(&self) -> Option<Member> {
        let wire = protocol::Member::decode(self.wire.as_slice()).ok()?;
        Some(Member {
            id: Id::from_slice(&wire.user_id)?,
            role: role(wire.role),
            username: wire.username,
            display_name: wire.display_name,
            online: wire.online,
            last_seen_at: wire.last_seen_at,
            suspended: wire.suspended,
            trust: match (self.key_changed, self.verified) {
                (true, _) => Trust::KeyChanged,
                (false, true) => Trust::Verified,
                (false, false) => Trust::Unverified,
            },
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

/// Stores a member, remembering if their account key ever changed; a change ends their verification.
pub(crate) fn keep_member(db: &Db, member: &protocol::Member) -> Result<Option<Member>, Error> {
    let old = stored_member(db, &member.user_id)?;
    let changed = old.as_ref().is_some_and(|old| {
        protocol::Member::decode(old.wire.as_slice())
            .is_ok_and(|w| w.account_key != member.account_key)
    });
    let stored = StoredMember {
        wire: member.encode_to_vec(),
        key_changed: changed || old.as_ref().is_some_and(|old| old.key_changed),
        verified: !changed && old.is_some_and(|old| old.verified),
    };
    stored.save(db, &member.user_id)?;
    Ok(stored.view())
}

pub(crate) fn members(db: &Db) -> Result<Vec<Member>, Error> {
    Ok(db
        .scan(Table::Members)?
        .iter()
        .filter_map(|row| json::<StoredMember>(&row.value).ok()?.view())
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

/// Every member, page by page.
pub(crate) async fn fetch_members(ctx: &Ctx) -> Result<(), Error> {
    let mut after = Vec::new();
    loop {
        let list = protocol::ListMembers {
            query: String::new(),
            limit: MEMBERS_PAGE,
            after_user_id: after.into(),
        };
        let page = reply!(
            ctx.conn
                .request(client_frame::Body::ListMembers(list))
                .await?,
            Members
        )?;
        members_changed(ctx, &page.members)?;
        match page.members.last() {
            Some(last) if page.more => after = last.user_id.to_vec(),
            _ => return Ok(()),
        }
    }
}

pub(crate) fn member_removed(ctx: &Ctx, user: &[u8]) -> Result<(), Error> {
    ctx.db.remove(Table::Members, user)?;
    if let Some(id) = Id::from_slice(user) {
        ctx.emit.change(ctx.account, Change::MemberRemoved(id));
    }
    Ok(())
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
        let membership = if !wire.joined {
            Membership::NotJoined
        } else if !server_readable && ctx.core().epoch(id.0).unwrap_or(0) == 0 {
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

/// Takes the server's description. The group is compared with it a little later, each device at its own moment: the
/// first one makes the commit, and the others find nothing left to do.
pub(crate) async fn upsert(ctx: &Ctx, wire: protocol::Conversation) -> Result<Id, Error> {
    let id = Id::from_slice(&wire.conversation_id).ok_or(Error::Protocol)?;
    let mut chat = match Chat::load(&ctx.db, id) {
        Err(Error::Invalid(_)) => Chat::default(),
        loaded => loaded?,
    };
    let repinned = chat.wire().pinned_seqs != wire.pinned_seqs;
    chat.wire = wire.encode_to_vec();
    messages::settle_reads(ctx, id, &mut chat)?;
    chat.save(ctx, id)?;
    if !wire.joined {
        ctx.crypto(|core| core.forget_group(id.0))?;
    } else if !chat.server_readable() {
        ctx.later(Due::Reconcile(id), turn(&wire)?);
    }
    let pins = |aside: &Aside| aside.conversation == id && aside.kind == AsideKind::Pins;
    if repinned && ctx.me().and_then(|a| a.aside.as_ref().map(pins)) == Some(true) {
        messages::aside(ctx, id, AsideKind::Pins).await?;
    }
    Ok(id)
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

/// The server's list replaces ours.
pub(crate) async fn sync(ctx: &Ctx) -> Result<(), Error> {
    let body = client_frame::Body::ListConversations(protocol::ListConversations {});
    let list = reply!(ctx.conn.request(body).await?, Conversations)?.conversations;
    for row in ctx.db.scan(Table::Conversations)? {
        if !list.iter().any(|c| c.conversation_id[..] == row.key[..])
            && let Some(id) = Id::from_slice(&row.key)
        {
            remove(ctx, id)?;
        }
    }
    for conversation in list {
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

/// Whether the account key the server names for this device's owner is the one we hold for them. A key that changed may
/// go on as the org's setting says. None: a member we don't know yet.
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
    let known = protocol::Member::decode(stored.wire.as_slice())
        .is_ok_and(|m| m.account_key == device.account_key);
    let blocked = stored.key_changed
        && ctx
            .me()
            .is_some_and(|a| a.policy.text(keys::SECURITY_KEY_CHANGE) == "block");
    Ok(Some(known && !blocked))
}

/// The devices the server lists, each checked to belong to a member as we know them: otherwise the server could put a
/// device of its own into the group. Remembers whose they are, which is how a message's sender is known.
pub(crate) async fn devices(ctx: &Ctx, id: Id) -> Result<protocol::ConversationDevices, Error> {
    let get = protocol::GetConversationDevices {
        conversation_id: id.0.to_vec().into(),
    };
    let mut list = reply!(
        ctx.conn
            .request(client_frame::Body::GetConversationDevices(get))
            .await?,
        ConversationDevices
    )?;
    let identity = ctx
        .core()
        .identity()?
        .ok_or(Error::Invalid("This device has no account."))?;
    let me = Id::from_slice(&identity.user_id).ok_or(Error::Protocol)?;
    let check = |device| owner_known(ctx, &identity.account_key, me, device);
    // Someone who just joined may be listed before we hear of them.
    if list
        .devices
        .iter()
        .map(check)
        .collect::<Result<Vec<_>, _>>()?
        .contains(&None)
    {
        fetch_members(ctx).await?;
    }
    for device in &list.devices {
        if check(device)? != Some(true) {
            return Err(Error::Invalid(
                "A member's key is not the one this device knows. Compare safety numbers.",
            ));
        }
    }
    // Those gone from the list are admitted only with a cert that verifies, which the core checks as it takes it, and
    // under the same keys. The current list replaces what it takes here.
    let mut former = Vec::with_capacity(list.former.len());
    for device in std::mem::take(&mut list.former) {
        let one = std::slice::from_ref(&device);
        let certified = ctx.core().set_devices(id.0, one).is_ok();
        if certified && owner_known(ctx, &identity.account_key, me, &device)? != Some(false) {
            former.push(device);
        }
    }
    list.former = former;
    // Only now: the certs are checked against these account keys.
    ctx.crypto(|core| core.set_devices(id.0, &list.devices))?;
    // The current owner of a device is written last, and wins.
    for device in list.former.iter().chain(&list.devices) {
        let cert = device.device.as_ref().ok_or(Error::Protocol)?;
        ctx.db
            .write(Table::Devices, &cert.device_id, 0, &device.user_id)?;
    }
    Ok(list)
}

/// Sends the stored commit and settles it. Without an answer it stays stored, and is sent again before anything else
/// is done with the group: the server gives the same answer to the same commit.
pub(crate) async fn settle(ctx: &Ctx, id: Id) -> Result<(), Error> {
    let Some(bytes) = ctx.db.read(Table::Commits, &id.0)? else {
        return Ok(());
    };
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
    if chat.server_readable() || !chat.wire().joined {
        return Ok(());
    }
    ctx.cancel(Due::Reconcile(id));
    settle(ctx, id).await?;
    let list = devices(ctx, id).await?;
    // A new group starts at 0, and so does one that everybody left.
    let epoch = ctx.core().epoch(id.0);
    match epoch.unwrap_or(0).cmp(&list.epoch) {
        // Others are ahead. Their commits or a welcome are on the way; see `caught_up`.
        Ordering::Less => {
            ctx.later(Due::Rejoin(id), PATIENCE);
            return Ok(());
        }
        Ordering::Greater => {
            ctx.crypto(|core| core.forget_group(id.0))?;
            ctx.crypto(|core| core.create_group(id.0))?;
        }
        Ordering::Equal if epoch.is_none() => ctx.crypto(|core| core.create_group(id.0))?,
        Ordering::Equal => {}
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
    let behind = ctx.core().epoch(id.0).unwrap_or(0) < list.epoch;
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

fn ids(list: &[Id]) -> Vec<protocol::prost::bytes::Bytes> {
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
    // Muting is ours alone; everything else needs the server, and waiting for it would hold up the queue.
    if !ctx.conn.online() && !matches!(action, OrgAction::Mute { .. }) {
        return Err(Error::Offline);
    }
    let id = |id: Id| protocol::prost::bytes::Bytes::from(id.0.to_vec());
    let open = |conversation| {
        ctx.emit.change(ctx.account, Change::Open(conversation));
        messages::open(ctx, conversation)
    };
    match action {
        OrgAction::OpenDirect(user) => {
            let existing = ctx.me().and_then(|me| {
                let direct = |c: &&Conversation| {
                    c.kind == ConversationKind::Direct && c.members.contains(&user)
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
                    change(ctx, client_frame::Body::CreateConversation(create)).await?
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
