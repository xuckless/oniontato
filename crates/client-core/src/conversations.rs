//! Conversations and members: what the server says, what only this device knows, and the MLS group behind each.

use oniontato_crypto::MemberDevice;
use oniontato_policy::keys;
use oniontato_protocol::{
    self as protocol, client_frame,
    prost::{Message as _, bytes::Bytes},
};
use serde::{Deserialize, Serialize};

use crate::{
    Id,
    action::OrgAction,
    ctx::{Ctx, Error, reply},
    db::{Db, Table},
    event::Change,
    messages,
    state::{Conversation, ConversationKind, Member, Membership, Preview, Role, Trust},
};

const MEMBERS_PAGE: u32 = 200;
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
    /// The account key this person is held to: the first one seen, until the person here checks another. The server
    /// can't change it, so it can't pass off a device of its own as theirs.
    pub key: Vec<u8>,
    /// `key` was compared with them, out of band.
    pub verified: bool,
    /// Not in the org any more. Kept, or the server could bring them back with another key.
    pub removed: bool,
}

impl StoredMember {
    pub(crate) fn view(&self) -> Option<Member> {
        let wire = protocol::Member::decode(self.wire.as_slice()).ok()?;
        Some(Member {
            id: Id::from_slice(&wire.user_id)?,
            role: role(wire.role),
            trust: match (wire.account_key == self.key, self.verified) {
                (false, _) => Trust::KeyChanged,
                (true, true) => Trust::Verified,
                (true, false) => Trust::Unverified,
            },
            username: wire.username,
            display_name: wire.display_name,
            online: wire.online,
            last_seen_at: wire.last_seen_at,
            suspended: wire.suspended,
            custom_role: Id::from_slice(&wire.custom_role_id),
            leaves_at: (wire.leaves_at > 0).then_some(wire.leaves_at),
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
    let (key, verified) = old.map_or_else(
        || (member.account_key.to_vec(), false),
        |old| (old.key, old.verified),
    );
    let stored = StoredMember {
        wire: member.encode_to_vec(),
        key,
        verified,
        removed: false,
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
                account_key: stored.key.into(),
                verified: stored.verified,
            })
        })
        .collect()
}

/// On a new device, what the linking one knew. The members show once the server lists them, held to these keys.
pub(crate) fn keep_known(db: &Db, known: Vec<protocol::KnownKey>) -> Result<(), Error> {
    for one in known {
        let wire = protocol::Member {
            user_id: one.user_id.clone(),
            account_key: one.account_key.clone(),
            ..Default::default()
        };
        let stored = StoredMember {
            wire: wire.encode_to_vec(),
            key: one.account_key.to_vec(),
            verified: one.verified,
            removed: true,
        };
        stored.save(db, &one.user_id)?;
    }
    Ok(())
}

/// With `security.key_change` on "block", nothing more is said where someone's key is in doubt.
pub(crate) fn may_speak(ctx: &Ctx, conversation: Id) -> Result<(), Error> {
    let Some(me) = ctx.me() else { return Ok(()) };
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
    // The server refuses more than 500 at once.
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
    pub reads: std::collections::BTreeMap<[u8; 16], u64>,
    /// The newest seq we sent a read receipt for.
    pub receipt_sent: u64,
    pub typed_at: i64,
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

    /// Stores and shows it.
    pub(crate) fn save(&self, ctx: &Ctx, id: Id) -> Result<(), Error> {
        let bytes = serde_json::to_vec(self).map_err(|e| Error::Storage(e.to_string()))?;
        ctx.db.write(Table::Conversations, &id.0, 0, &bytes)?;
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
        } else if !server_readable && ctx.core().epoch(id.0).is_none() {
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

/// Takes the server's description, then brings the MLS group in line with it.
pub(crate) async fn upsert(ctx: &Ctx, wire: protocol::Conversation) -> Result<Id, Error> {
    let id = Id::from_slice(&wire.conversation_id).ok_or(Error::Protocol)?;
    let old = Chat::load(&ctx.db, id).ok();
    if !consistent(old.as_ref().map(Chat::wire).as_ref(), &wire) {
        return Err(Error::Invalid(
            "The server tried to change what a conversation is. Nothing was sent.",
        ));
    }
    let mut chat = old.unwrap_or_default();
    chat.wire = wire.encode_to_vec();
    chat.save(ctx, id)?;
    reconcile(ctx, id).await?;
    Ok(id)
}

pub(crate) fn remove(ctx: &Ctx, id: Id) -> Result<(), Error> {
    ctx.db.remove(Table::Conversations, &id.0)?;
    ctx.db.remove(Table::Commits, &id.0)?;
    messages::forget_files(ctx, id)?;
    for table in [Table::Messages, Table::Seqs, Table::Timers] {
        ctx.db.remove_prefix(table, &id.0)?;
    }
    for row in ctx.db.scan(Table::Outbox)? {
        if row.value.starts_with(&id.0) {
            ctx.db.remove(Table::Outbox, &row.key)?;
        }
    }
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
            Err(Error::Offline) => return Err(Error::Offline),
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
    Ok((!stored.removed).then_some(stored.key[..] == device.account_key[..]))
}

/// The devices the server lists, each checked to belong to a member as we know them: otherwise the server could put a
/// device of its own into the group. Remembers whose they are, which is how a message's sender is known.
pub(crate) async fn devices(ctx: &Ctx, id: Id) -> Result<protocol::ConversationDevices, Error> {
    let get = protocol::GetConversationDevices {
        conversation_id: id.0.to_vec().into(),
    };
    let list = reply!(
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
    // Everyone listed must be shown in the conversation, so nobody listens in unseen.
    let shown = Chat::load(&ctx.db, id)?.wire().member_ids;
    // Someone who just joined may be listed before we hear of them.
    let mut unknown = Vec::new();
    for device in &list.devices {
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
    // Only now: the certs are checked against these account keys.
    ctx.crypto(|core| core.set_devices(id.0, &list.devices))?;
    for device in &list.devices {
        let cert = device.device.as_ref().ok_or(Error::Protocol)?;
        ctx.db
            .write(Table::Devices, &cert.device_id, 0, &device.user_id)?;
    }
    Ok(list)
}

/// Sends the stored commit and settles it. Without an answer it stays stored, and is sent again before anything else
/// is done with the group: the server gives the same answer to the same commit.
async fn settle(ctx: &Ctx, id: Id) -> Result<(), Error> {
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
            // The winner's commit arrives as an event.
            Some(error).filter(|error| error.code() != Some(protocol::ErrorCode::StaleEpoch))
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
    settle(ctx, id).await?;
    let list = devices(ctx, id).await?;
    if ctx.core().epoch(id.0).is_none() {
        // Someone else holds the group: their welcome is on its way.
        if list.epoch != 0 {
            return Ok(());
        }
        ctx.crypto(|core| core.create_group(id.0))?;
    }
    let missing = ctx.core().missing_devices(id.0, &list.devices)?;
    let mut packages = Vec::new();
    if !missing.is_empty() {
        let claim = protocol::ClaimKeyPackages {
            conversation_id: id.0.to_vec().into(),
            device_ids: missing.into_iter().map(Into::into).collect(),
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
    let Some(pending) = ctx.crypto(|core| core.reconcile(id.0, &list.devices, &packages))? else {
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
    };
    ctx.db
        .write(Table::Commits, &id.0, 0, &commit.encode_to_vec())?;
    settle(ctx, id).await?;
    // It may have stopped waiting for keys.
    Chat::load(&ctx.db, id)?.save(ctx, id)
}

fn ids(list: &[Id]) -> Vec<Bytes> {
    list.iter().map(|id| id.0.to_vec().into()).collect()
}

/// A request answered by the conversation as it now is.
async fn change(ctx: &Ctx, body: client_frame::Body) -> Result<Id, Error> {
    let conversation = reply!(ctx.conn.request(body).await?, Conversation)?;
    upsert(ctx, conversation).await
}

pub(crate) async fn handle(ctx: &Ctx, action: OrgAction) -> Result<(), Error> {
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
            remove(ctx, conversation)?;
        }
        OrgAction::DeleteConversation(conversation) => {
            let delete = protocol::DeleteConversation {
                conversation_id: id(conversation),
            };
            ctx.conn
                .request(client_frame::Body::DeleteConversation(delete))
                .await?;
            remove(ctx, conversation)?;
        }
        OrgAction::Mute {
            conversation,
            muted,
        } => {
            let mut chat = Chat::load(&ctx.db, conversation)?;
            chat.muted = muted;
            chat.save(ctx, conversation)?;
        }
        _ => {}
    }
    Ok(())
}
