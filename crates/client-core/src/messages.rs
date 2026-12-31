//! Messages: written to disk first, then delivered from the outbox; incoming events; history; disappearing.

use std::{collections::BTreeSet, path::PathBuf, sync::Arc, time::Duration};

use oniontato_crypto::{Core, Received};
use oniontato_policy::{Policy, Said, keys};
use oniontato_protocol::{self as protocol, client_frame, content, event, prost::Message as _};
use serde::{Deserialize, Serialize};

use crate::{
    Id,
    action::OrgAction,
    client,
    conversations::{self, Chat, Standing},
    ctx::{Ctx, Due, Error, now, random, reply},
    db::{Row, Table},
    event::Change,
    features::files,
    state::{Aside, AsideKind, Body, CallOutcome, Delivery, File, Message, Older, Transfer},
};

const PAGE: usize = 50;
/// Later than any time, and leaves room to add one to it.
const UNSENT: i64 = 1 << 62;
/// As many rows as there are.
const ALL: usize = i64::MAX as usize - 1;
const TYPING_EVERY_MS: i64 = 3000;
/// When the server had a problem of its own.
const TRY_AGAIN: Duration = Duration::from_secs(5);
/// Messages whose time is up are looked for at least this often, in case the clock was changed.
const EXPIRY: Duration = Duration::from_secs(5);

/// A message's delivery: Sending -> Sent -> Read, or Sending -> Failed -> (retry) Sending.
#[derive(Clone, Serialize, Deserialize)]
enum Status {
    Sending,
    Sent,
    Read,
    Failed(String),
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Stored {
    seq: u64,
    sender: [u8; 16],
    sent_at: i64,
    /// Encoded `Content`; empty once deleted, or when it could not be decrypted.
    content: Vec<u8>,
    deleted: bool,
    edited: bool,
    reactions: Vec<(String, Vec<[u8; 16]>)>,
    status: Status,
    disappears_at: Option<i64>,
    /// Something this device noted itself, such as who joined; it is no message and has no number.
    note: Option<String>,
}

/// What waits in the outbox.
#[derive(Serialize, Deserialize)]
struct Outgoing {
    conversation: [u8; 16],
    content: Vec<u8>,
    /// The message this changes, as it was before: put back if the server refuses the change.
    before: Option<([u8; 16], Stored)>,
}

impl Stored {
    pub(crate) fn seq(&self) -> u64 {
        self.seq
    }

    pub(crate) fn sender(&self) -> Id {
        Id(self.sender)
    }

    fn new(sender: Id, seq: u64, sent_at: i64, content: Vec<u8>) -> Self {
        Self {
            seq,
            sender: sender.0,
            sent_at,
            content,
            deleted: false,
            edited: false,
            reactions: Vec::new(),
            status: Status::Sent,
            disappears_at: None,
            note: None,
        }
    }

    pub(crate) fn content(&self) -> protocol::Content {
        protocol::Content::decode(self.content.as_slice()).unwrap_or_default()
    }

    fn view(&self, ctx: &Ctx, key: Id, me: Id) -> Message {
        let content = self.content();
        let (mut reply_to, mut thread) = (None, None);
        let (mut mentions_me, mut forwarded) = (false, false);
        let body = match content.body {
            _ if let Some(note) = &self.note => Body::Note(note.clone()),
            _ if self.deleted => Body::Deleted,
            Some(content::Body::Text(text)) => {
                (reply_to, thread, forwarded) =
                    (text.reply_to_seq, text.thread_seq, text.forwarded);
                mentions_me = text.mentions_everyone || text.mentions.iter().any(|m| m[..] == me.0);
                let files = text
                    .attachments
                    .iter()
                    .filter_map(|a| file(ctx, a))
                    .collect();
                Body::Text {
                    text: text.text,
                    files,
                }
            }
            Some(content::Body::Call(call)) => Body::Call {
                video: call.video,
                end: call.end(),
                outcome: match call.missed {
                    true => CallOutcome::Missed,
                    false => CallOutcome::Ended {
                        duration_ms: call.duration_ms,
                    },
                },
            },
            _ => Body::Unreadable,
        };
        Message {
            key,
            seq: self.seq,
            sender: Id(self.sender),
            sent_at: self.sent_at,
            body,
            reply_to,
            thread,
            forwarded,
            edited: self.edited,
            reactions: self
                .reactions
                .iter()
                .map(|(e, who)| (e.clone(), who.iter().map(|w| Id(*w)).collect()))
                .collect(),
            delivery: match &self.status {
                Status::Sending => Delivery::Sending,
                Status::Sent => Delivery::Sent,
                Status::Read => Delivery::Read,
                Status::Failed(why) => Delivery::Failed(why.clone()),
            },
            disappears_at: self.disappears_at,
            mentions_me,
        }
    }

    /// Stores it with its indexes, and shows it.
    fn put(&self, ctx: &Ctx, conversation: Id, key: Id) -> Result<(), Error> {
        let row = place(conversation, key);
        let bytes = serde_json::to_vec(self).map_err(|e| Error::Storage(e.to_string()))?;
        // Pages are read by this; what the server hasn't accepted is after all it has.
        let unsent = self.seq == 0 && self.note.is_none();
        let order = self.sent_at + if unsent { UNSENT } else { 0 };
        ctx.db.write(Table::Messages, &row, order, &bytes)?;
        if self.seq > 0 {
            ctx.db
                .write(Table::Seqs, &numbered(conversation, self.seq), 0, &key.0)?;
        }
        if let Some(at) = self.disappears_at {
            ctx.db.write(Table::Timers, &row, at, &[])?;
        }
        if let Some(content::Body::Text(text)) = self.content().body {
            for attachment in text.attachments {
                ctx.db.write(
                    Table::Files,
                    &attachment.file_id,
                    0,
                    &attachment.encode_to_vec(),
                )?;
            }
        }
        let message = Box::new(self.view(ctx, key, me(ctx)));
        ctx.emit.change(
            ctx.account,
            Change::Message {
                conversation,
                message,
            },
        );
        Ok(())
    }
}

fn file(ctx: &Ctx, attachment: &protocol::Attachment) -> Option<File> {
    let id = Id::from_slice(&attachment.file_id)?;
    let local = ctx
        .db
        .read(Table::LocalFiles, &id.0)
        .ok()
        .flatten()
        .and_then(|p| String::from_utf8(p).ok());
    Some(File {
        id,
        name: attachment.name.clone(),
        mime: attachment.mime.clone(),
        size: attachment.size,
        width: attachment.width,
        height: attachment.height,
        // The sender chose it: one past the protocol's limit is not shown.
        thumbnail: (1..=files::picture::THUMBNAIL_MAX)
            .contains(&attachment.thumbnail.len())
            .then(|| attachment.thumbnail.to_vec().into()),
        transfer: local.map_or(Transfer::Remote, |path| {
            Transfer::Local(PathBuf::from(path))
        }),
    })
}

fn me(ctx: &Ctx) -> Id {
    ctx.me().map(|a| a.me).unwrap_or_default()
}

fn place(conversation: Id, key: Id) -> [u8; 32] {
    let mut row = [0; 32];
    row[..16].copy_from_slice(&conversation.0);
    row[16..].copy_from_slice(&key.0);
    row
}

fn numbered(conversation: Id, seq: u64) -> Vec<u8> {
    [&conversation.0[..], &seq.to_be_bytes()].concat()
}

fn read(ctx: &Ctx, conversation: Id, key: Id) -> Result<Stored, Error> {
    let bytes = ctx.db.read(Table::Messages, &place(conversation, key))?;
    let bytes = bytes.ok_or(Error::Invalid("That message is gone."))?;
    serde_json::from_slice(&bytes).map_err(|e| Error::Storage(e.to_string()))
}

/// A message as the interface sees it.
pub(crate) fn view(ctx: &Ctx, conversation: Id, key: Id) -> Result<Message, Error> {
    Ok(read(ctx, conversation, key)?.view(ctx, key, me(ctx)))
}

fn by_seq(ctx: &Ctx, conversation: Id, seq: u64) -> Result<Option<(Id, Stored)>, Error> {
    let Some(key) = ctx
        .db
        .read(Table::Seqs, &numbered(conversation, seq))?
        .and_then(|k| Id::from_slice(&k))
    else {
        return Ok(None);
    };
    match read(ctx, conversation, key) {
        // Its number stays known, so that it can't come back.
        Err(Error::Invalid(_)) => Ok(None),
        found => Ok(Some((key, found?))),
    }
}

/// The server's number for a message, which edits, reactions and pins name.
pub(crate) fn seq(ctx: &Ctx, conversation: Id, key: Id) -> Result<u64, Error> {
    Some(read(ctx, conversation, key)?.seq)
        .filter(|seq| *seq > 0)
        .ok_or(Error::Invalid("Wait until the message is sent."))
}

/// The messages numbered `from` to `to`, oldest first.
fn numbered_from(
    ctx: &Ctx,
    conversation: Id,
    from: u64,
    to: u64,
) -> Result<Vec<(Id, Stored)>, Error> {
    let rows = ctx.db.between(
        Table::Seqs,
        &numbered(conversation, from),
        &numbered(conversation, to),
    )?;
    let mut found = Vec::with_capacity(rows.len());
    for key in rows.iter().filter_map(|row| Id::from_slice(&row.value)) {
        match read(ctx, conversation, key) {
            Err(Error::Invalid(_)) => {}
            message => found.push((key, message?)),
        }
    }
    Ok(found)
}

/// The org's settings; the defaults while the account is loading.
fn policy(ctx: &Ctx) -> Arc<Policy> {
    ctx.me().map(|a| a.policy.clone()).unwrap_or_default()
}

/// A member's role and how long they have been here, as the server says.
fn standing(ctx: &Ctx, user: Id) -> Result<(protocol::Role, i64), Error> {
    let wire = conversations::stored_member(&ctx.db, &user.0)?
        .and_then(|stored| protocol::Member::decode(stored.wire.as_slice()).ok())
        .unwrap_or_default();
    Ok((wire.role(), ctx.server_now() - wire.joined_at))
}

/// Marks our messages as read once everyone else has read that far.
pub(crate) fn settle_reads(ctx: &Ctx, conversation: Id, chat: &mut Chat) -> Result<(), Error> {
    let me = me(ctx);
    let everyone = chat
        .wire()
        .member_ids
        .iter()
        .filter_map(|m| Id::from_slice(m))
        .filter(|m| *m != me)
        .map(|m| {
            let read = chat.reads.iter().find(|(who, _)| *who == m.0);
            read.map_or(0, |(_, seq)| *seq)
        })
        .min()
        .unwrap_or(0);
    if everyone <= chat.read_by_all {
        return Ok(());
    }
    for (key, mut message) in numbered_from(ctx, conversation, chat.read_by_all + 1, everyone)? {
        if message.sender == me.0 && matches!(message.status, Status::Sent) {
            message.status = Status::Read;
            message.put(ctx, conversation, key)?;
        }
    }
    chat.read_by_all = everyone;
    Ok(())
}

fn decoded(rows: Vec<Row>) -> impl Iterator<Item = (Id, Stored)> {
    rows.into_iter().filter_map(|row| {
        Some((
            Id::from_slice(row.key.get(16..)?)?,
            serde_json::from_slice(&row.value).ok()?,
        ))
    })
}

/// Writes down something this device noticed about a conversation, where it stands in time.
pub(crate) fn note(ctx: &Ctx, conversation: Id, about: Id, words: String) -> Result<(), Error> {
    let mut stored = Stored::new(about, 0, ctx.server_now(), Vec::new());
    stored.note = Some(words);
    stored.put(ctx, conversation, Id(random()?))
}

/// Removes the keys and the downloaded copies of a message's files.
fn drop_files(ctx: &Ctx, message: &Stored) -> Result<(), Error> {
    let Some(content::Body::Text(text)) = message.content().body else {
        return Ok(());
    };
    for attachment in text.attachments {
        if let Some(path) = ctx.db.read(Table::LocalFiles, &attachment.file_id)? {
            match std::fs::remove_file(String::from_utf8_lossy(&path).as_ref()) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error.into());
                }
                _ => ctx.db.remove(Table::LocalFiles, &attachment.file_id)?,
            }
        }
        ctx.db.remove(Table::Files, &attachment.file_id)?;
    }
    Ok(())
}

/// [`drop_files`] for a whole conversation, before its messages go.
pub(crate) fn forget_files(ctx: &Ctx, conversation: Id) -> Result<(), Error> {
    let (rows, _) = ctx
        .db
        .page(Table::Messages, &conversation.0, i64::MAX, ALL)?;
    decoded(rows).try_for_each(|(key, message)| {
        files::forget(ctx, key)?;
        drop_files(ctx, &message)
    })
}

fn erase(ctx: &Ctx, conversation: Id, key: Id) -> Result<(), Error> {
    let row = place(conversation, key);
    if ctx.db.read(Table::Messages, &row)?.is_some() {
        files::forget(ctx, key)?;
        drop_files(ctx, &read(ctx, conversation, key)?)?;
    }
    ctx.db.remove(Table::Messages, &row)?;
    ctx.db.remove(Table::Timers, &row)?;
    ctx.db.remove(Table::Outbox, &key.0)?;
    ctx.emit.change(
        ctx.account,
        Change::MessageRemoved {
            conversation,
            message: key,
        },
    );
    Ok(())
}

/// Drops what waits to go out to a conversation that is gone.
pub(crate) fn forget_outgoing(ctx: &Ctx, conversation: Id) -> Result<(), Error> {
    for row in ctx.db.scan(Table::Outbox)? {
        if outgoing(&row)?.conversation == conversation.0 {
            ctx.db.remove(Table::Outbox, &row.key)?;
        }
    }
    Ok(())
}

fn outgoing(row: &Row) -> Result<Outgoing, Error> {
    serde_json::from_slice(&row.value).map_err(|e| Error::Storage(e.to_string()))
}

/// The message that an edit, a deletion or a reaction names.
fn target(content: &protocol::Content) -> Option<u64> {
    match &content.body {
        Some(content::Body::Edit(edit)) => Some(edit.seq),
        Some(content::Body::Delete(delete)) => Some(delete.seq),
        Some(content::Body::Reaction(reaction)) => Some(reaction.seq),
        _ => None,
    }
}

/// Whether this only the author of the message it names may do.
fn authors_only(content: &protocol::Content) -> bool {
    matches!(
        content.body,
        Some(content::Body::Edit(_) | content::Body::Delete(_))
    )
}

/// Changes a message as an edit, a deletion or a reaction says, if its author and the org's settings allow it: the
/// sender's app should have asked, but this one checks.
fn amend(
    ctx: &Ctx,
    conversation: Id,
    by: &Stored,
    seq: u64,
    content: protocol::Content,
) -> Result<(), Error> {
    let Some((key, mut old)) = by_seq(ctx, conversation, seq)?.filter(|(_, m)| !m.deleted) else {
        return Ok(());
    };
    let said = Said {
        content: &content,
        role: protocol::Role::Unspecified,
        member_for_ms: i64::MAX,
        age_ms: by.sent_at - old.sent_at,
        readable: false,
    };
    if (authors_only(&content) && old.sender != by.sender) || policy(ctx).refuses(said).is_some() {
        return Ok(());
    }
    match content.body {
        Some(content::Body::Edit(edit)) => {
            let mut inner = old.content();
            let Some(content::Body::Text(text)) = &mut inner.body else {
                return Ok(());
            };
            text.text = edit.text;
            old.content = inner.encode_to_vec();
            old.edited = true;
        }
        Some(content::Body::Delete(_)) => {
            drop_files(ctx, &old)?;
            old.deleted = true;
            old.content.clear();
            old.reactions.clear();
        }
        Some(content::Body::Reaction(reaction)) => {
            let found = old
                .reactions
                .iter()
                .position(|(emoji, _)| *emoji == reaction.emoji);
            let at = found.unwrap_or_else(|| {
                old.reactions.push((reaction.emoji, Vec::new()));
                old.reactions.len() - 1
            });
            let who = &mut old.reactions[at].1;
            who.retain(|w| *w != by.sender);
            if !reaction.remove {
                who.push(by.sender);
            }
            old.reactions.retain(|(_, who)| !who.is_empty());
        }
        _ => {}
    }
    old.put(ctx, conversation, key)
}

/// Where something said comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    /// Written here, or just delivered.
    Live,
    /// Fetched because the person looks at older messages.
    History,
}

/// What the list of conversations shows of a message.
fn preview(content: &protocol::Content) -> String {
    match &content.body {
        Some(content::Body::Text(text)) => match text.attachments.first() {
            Some(attachment) if text.text.is_empty() => attachment.name.clone(),
            _ => text.text.clone(),
        },
        Some(content::Body::Call(_)) => "Call".to_owned(),
        _ => "Unreadable message".to_owned(),
    }
}

/// What one `Content` does to the conversation, ours or theirs. `message` is new: it takes `key` if it says something.
fn absorb(
    ctx: &Ctx,
    conversation: Id,
    key: Id,
    mut message: Stored,
    source: Source,
) -> Result<(), Error> {
    let (me, sender) = (me(ctx), Id(message.sender));
    let mut content = message.content();
    if let Some(seq) = target(&content) {
        return amend(ctx, conversation, &message, seq, content);
    }
    let mut chat = Chat::load(&ctx.db, conversation)?;
    if let Some(content::Body::Receipt(receipt)) = &content.body {
        if sender != me {
            match chat.reads.iter_mut().find(|(who, _)| *who == sender.0) {
                Some((_, read)) => *read = (*read).max(receipt.read_up_to_seq),
                None => chat.reads.push((sender.0, receipt.read_up_to_seq)),
            }
            settle_reads(ctx, conversation, &mut chat)?;
            chat.save(ctx, conversation)?;
        }
        return Ok(());
    }
    let policy = policy(ctx);
    content.disappear_after_ms = policy.timer(content.disappear_after_ms);
    let mut mentioned = false;
    if let Some(content::Body::Text(text)) = &mut content.body {
        text.mentions_everyone &= policy
            .who(keys::CHANNELS_WHO_MAY_MENTION_EVERYONE)
            .allows(standing(ctx, sender)?.0);
        message.edited = text.edited;
        mentioned = text.mentions_everyone || text.mentions.iter().any(|m| m[..] == me.0);
    }
    let shown = preview(&content);
    if content.body.is_some() {
        message.content = content.encode_to_vec();
    }
    // Ours start counting now, and so do those looked up. New ones from others do when they are first read.
    if content.disappear_after_ms > 0 && (sender == me || source == Source::History) {
        message.disappears_at = Some(now() + content.disappear_after_ms);
    }
    message.put(ctx, conversation, key)?;
    // Something from before this device first heard of the conversation reached it after all.
    if (1..=chat.before).contains(&message.seq) {
        chat.before = 0;
    }
    // What someone blocked here says is kept, and shows only on request: it moves and counts nothing.
    let blocked = conversations::blocked(&ctx.db, sender)?;
    if !blocked
        && chat
            .last
            .as_ref()
            .is_none_or(|last| last.2 <= message.sent_at)
    {
        chat.last = Some((sender.0, shown, message.sent_at));
    }
    if source == Source::Live && sender != me && !blocked {
        if let Some(content::Body::Text(text)) = &content.body {
            files::auto_download(ctx, conversation, key, &text.attachments);
        }
        chat.unread += 1;
        chat.mentions += u32::from(mentioned);
    }
    chat.save(ctx, conversation)
}

/// Refuses, in plain words and before anything is stored, what the org's settings or the conversation don't allow.
fn check(
    ctx: &Ctx,
    chat: &Chat,
    conversation: Id,
    content: &protocol::Content,
) -> Result<(), Error> {
    let me = me(ctx);
    let (role, member_for_ms) = standing(ctx, me)?;
    let named = match target(content) {
        Some(seq) => {
            let (_, message) =
                by_seq(ctx, conversation, seq)?.ok_or(Error::Invalid("That message is gone."))?;
            if authors_only(content) && message.sender != me.0 {
                return Err(Error::Invalid("You can only change your own messages."));
            }
            Some(message)
        }
        None => None,
    };
    let said = Said {
        content,
        role,
        member_for_ms,
        age_ms: named.map_or(0, |message| ctx.server_now() - message.sent_at),
        readable: chat.server_readable(),
    };
    if let Some(refusal) = policy(ctx).refuses(said) {
        return Err(Error::Invalid(refusal.message));
    }
    // The server can't tell a reaction from a message when both are encrypted.
    let reacts = matches!(content.body, Some(content::Body::Reaction(_)));
    let wire = chat.wire();
    if wire.announcement
        && role < protocol::Role::Moderator
        && wire.my_role() != protocol::Role::Owner
        && !(reacts && chat.server_readable())
    {
        return Err(Error::Invalid("Only moderators may post here."));
    }
    Ok(())
}

/// Encrypts or not, stores, delivers.
pub(crate) async fn send_content(
    ctx: &Ctx,
    conversation: Id,
    content: protocol::Content,
) -> Result<(), Error> {
    write_down(ctx, conversation, Id(random()?), content)?;
    flush(ctx).await
}

/// Sends a composed message with what it says now, unless it was deleted meanwhile.
pub(crate) async fn post(
    ctx: &Ctx,
    conversation: Id,
    key: Id,
    mut content: protocol::Content,
) -> Result<(), Error> {
    let Ok(mut message) = read(ctx, conversation, key) else {
        return Ok(());
    };
    // The files it was shown with until now.
    drop_files(ctx, &message)?;
    time(ctx, &Chat::load(&ctx.db, conversation)?, &mut content);
    message.content = content.encode_to_vec();
    message.status = Status::Sending;
    message.put(ctx, conversation, key)?;
    let outgoing = Outgoing {
        conversation: conversation.0,
        content: message.content,
        before: None,
    };
    queue(ctx, key, &outgoing)?;
    flush(ctx).await
}

pub(crate) fn sending(ctx: &Ctx, conversation: Id, key: Id) -> bool {
    matches!(read(ctx, conversation, key), Ok(m) if matches!(m.status, Status::Sending))
}

/// Shows an unsent message as being sent, or as failed for the reason given.
pub(crate) fn mark(
    ctx: &Ctx,
    conversation: Id,
    key: Id,
    failed: Option<String>,
) -> Result<(), Error> {
    let Ok(mut message) = read(ctx, conversation, key) else {
        return Ok(());
    };
    message.status = failed.map_or(Status::Sending, Status::Failed);
    message.put(ctx, conversation, key)
}

/// Shows what is said and puts it in the outbox. Doing this again for the same `key` changes nothing.
pub(crate) fn write_down(
    ctx: &Ctx,
    conversation: Id,
    key: Id,
    content: protocol::Content,
) -> Result<(), Error> {
    let before = match target(&content) {
        Some(seq) => by_seq(ctx, conversation, seq)?.map(|(key, message)| (key.0, message)),
        None => None,
    };
    let content = compose(ctx, conversation, key, content)?;
    queue(
        ctx,
        key,
        &Outgoing {
            conversation: conversation.0,
            content,
            before,
        },
    )
}

/// How long it stays, as the conversation and the org have it now.
fn time(ctx: &Ctx, chat: &Chat, content: &mut protocol::Content) {
    if matches!(
        content.body,
        Some(content::Body::Text(_) | content::Body::Call(_))
    ) {
        content.disappear_after_ms = policy(ctx).timer(chat.wire().disappear_after_ms);
    }
}

/// Shows what is said as being sent, if the org allows it, and returns its bytes.
pub(crate) fn compose(
    ctx: &Ctx,
    conversation: Id,
    key: Id,
    mut content: protocol::Content,
) -> Result<Vec<u8>, Error> {
    let chat = Chat::load(&ctx.db, conversation)?;
    time(ctx, &chat, &mut content);
    if !matches!(content.body, Some(content::Body::Receipt(_))) {
        check(ctx, &chat, conversation, &content)?;
    }
    let bytes = content.encode_to_vec();
    let mut message = Stored::new(me(ctx), 0, ctx.server_now(), bytes.clone());
    message.status = Status::Sending;
    absorb(ctx, conversation, key, message, Source::Live)?;
    Ok(bytes)
}

fn queue(ctx: &Ctx, key: Id, outgoing: &Outgoing) -> Result<(), Error> {
    let row = serde_json::to_vec(outgoing).map_err(|e| Error::Storage(e.to_string()))?;
    ctx.db.write(Table::Outbox, &key.0, now(), &row)
}

async fn deliver(
    ctx: &Ctx,
    conversation: Id,
    key: Id,
    bytes: &[u8],
) -> Result<Option<protocol::MessageAccepted>, Error> {
    let mut send = protocol::SendMessage {
        conversation_id: conversation.0.to_vec().into(),
        client_id: key.0.to_vec().into(),
        ..Default::default()
    };
    let chat = Chat::load(&ctx.db, conversation)?;
    if chat.server_readable() {
        send.plaintext = bytes.to_vec().into();
    } else {
        // The members changed: first the group follows, so that nobody who left can open this.
        let reconcile = Due::Reconcile(conversation);
        let due = ctx.due.borrow().contains_key(&reconcile);
        if due {
            ctx.later(reconcile, Duration::ZERO);
        }
        if due || chat.unreached {
            return Ok(None);
        }
        // Waits in the outbox until someone adds this device, and while a commit of ours has no answer.
        let settled = ctx.db.read(Table::Commits, &conversation.0)?.is_none();
        let Some(epoch) =
            conversations::group_epoch(ctx, conversation).filter(|e| settled && *e > 0)
        else {
            return Ok(None);
        };
        let content = protocol::Content::decode(bytes).map_err(|_| Error::Protocol)?;
        send.epoch = epoch;
        send.ciphertext = ctx
            .crypto(|core| {
                core.set_padding(ctx.me().is_none_or(|me| ctx.state().pads(&me)));
                core.encrypt(conversation.0, &content)
            })?
            .into();
    }
    let body = client_frame::Body::SendMessage(send);
    reply!(ctx.conn.request(body).await?, MessageAccepted).map(Some)
}

/// Sends what waits, oldest first. A conversation that has to wait doesn't hold up the others.
pub(crate) async fn flush(ctx: &Ctx) -> Result<(), Error> {
    use protocol::ErrorCode::{Internal, RateLimited, StaleEpoch};
    let _one_at_a_time = ctx.sending.lock().await;
    let mut waiting = BTreeSet::new();
    for row in ctx.db.scan(Table::Outbox)? {
        if !ctx.conn.online() {
            return Ok(());
        }
        let out = outgoing(&row)?;
        let (key, conversation) = (
            Id::from_slice(&row.key).ok_or(Error::Protocol)?,
            Id(out.conversation),
        );
        if waiting.contains(&conversation) {
            continue;
        }
        // What was queued before a key came into doubt doesn't go out after it.
        let sent = match conversations::may_speak(ctx, conversation) {
            Ok(()) => deliver(ctx, conversation, key, &out.content).await,
            Err(error) => Err(error),
        };
        let outcome = match sent {
            Ok(Some(accepted)) => Ok(accepted),
            // Until a commit or a welcome arrives; then this runs again.
            Ok(None) | Err(Error::Crypto(oniontato_crypto::Error::State(_))) => {
                waiting.insert(conversation);
                continue;
            }
            // The next connection sends it; the server knows it if only the answer was lost.
            Err(Error::Offline) => return Ok(()),
            Err(Error::Server(error)) if error.code() == StaleEpoch => {
                waiting.insert(conversation);
                continue;
            }
            Err(Error::Server(error)) if matches!(error.code(), RateLimited | Internal) => {
                let pause = u64::try_from(error.retry_after_ms).unwrap_or(0);
                ctx.later(Due::Flush, Duration::from_millis(pause).max(TRY_AGAIN));
                return Ok(());
            }
            Err(error) => Err(error),
        };
        ctx.db.remove(Table::Outbox, &key.0)?;
        // Only what says something has a message of its own.
        match (outcome, read(ctx, conversation, key)) {
            (Ok(accepted), Ok(mut message)) => {
                let mut chat = Chat::load(&ctx.db, conversation)?;
                let mine = (message.sender, message.sent_at);
                // If an earlier answer was lost, history may have brought it already, with what others did to it since.
                // It is one message, and stays where the person put it.
                let copy = by_seq(ctx, conversation, accepted.seq)?;
                if let Some((other, held)) = copy.filter(|(other, _)| *other != key) {
                    let row = place(conversation, other);
                    ctx.db.remove(Table::Messages, &row)?;
                    ctx.db.remove(Table::Timers, &row)?;
                    ctx.emit.change(
                        ctx.account,
                        Change::MessageRemoved {
                            conversation,
                            message: other,
                        },
                    );
                    message = held;
                }
                (message.seq, message.sent_at) = (accepted.seq, accepted.sent_at);
                // The preview goes by the server's time too.
                if chat
                    .last
                    .as_ref()
                    .is_some_and(|last| (last.0, last.2) == mine || last.2 <= accepted.sent_at)
                {
                    chat.last = Some((mine.0, preview(&message.content()), accepted.sent_at));
                    chat.save(ctx, conversation)?;
                }
                // Their receipt may have overtaken our answer.
                message.status = match accepted.seq <= chat.read_by_all {
                    true => Status::Read,
                    false => Status::Sent,
                };
                message.put(ctx, conversation, key)?;
            }
            (Err(error), Ok(mut message)) => {
                message.status = Status::Failed(error.to_string());
                message.put(ctx, conversation, key)?;
            }
            (Ok(_), Err(_)) => {}
            (Err(error), Err(_)) => {
                if let Some((key, before)) = out.before {
                    before.put(ctx, conversation, Id(key))?;
                }
                ctx.emit.problem(error);
            }
        }
    }
    Ok(())
}

/// Runs a call that checks leaves against the server's list, fetching the list if it turns out to be old. A commit or
/// welcome from before this device heard of a change names devices that have gone since: those the server says were
/// listed are admitted, and taken out again at once, before anything more is encrypted.
async fn listed<T>(
    ctx: &Ctx,
    conversation: Id,
    call: impl Fn(&mut Core) -> oniontato_crypto::Result<T>,
) -> Result<T, Error> {
    let unlisted = |result: &Result<T, Error>| {
        matches!(
            result,
            Err(Error::Crypto(oniontato_crypto::Error::Unlisted))
        )
    };
    let result = ctx.crypto(&call);
    if !unlisted(&result) {
        return result;
    }
    let list = conversations::devices(ctx, conversation).await?;
    let result = ctx.crypto(&call);
    if !unlisted(&result) {
        return result;
    }
    let once_listed = [list.devices, list.former].concat();
    ctx.crypto(|core| core.set_devices(conversation.0, &once_listed))?;
    ctx.later(Due::Reconcile(conversation), Duration::ZERO);
    ctx.crypto(&call)
}

async fn incoming(ctx: &Ctx, event: protocol::Event, source: Source) -> Result<(), Error> {
    let Some(body) = event.body else {
        return Ok(());
    };
    let conversation = Id::from_slice(&event.conversation_id).unwrap_or_default();
    let sender = Id::from_slice(&event.sender_user_id).unwrap_or_default();
    // Our own echo, or history we hold already: MLS can't open a message twice.
    let known = event.seq > 0
        && ctx
            .db
            .read(Table::Seqs, &numbered(conversation, event.seq))?
            .is_some();
    let said = |sender, content| Stored::new(sender, event.seq, event.sent_at, content);
    if matches!(
        body,
        event::Body::MlsMessage(_) | event::Body::MlsCommit(_) | event::Body::MlsWelcome(_)
    ) {
        // Whether our own commit won decides which epoch these are for.
        match conversations::settle(ctx, conversation).await {
            Err(error @ (Error::Offline | Error::Storage(_))) => return Err(error),
            Err(error) => log::warn!("a commit was refused: {error}"),
            Ok(()) => {}
        }
    }
    let readable = || Chat::load(&ctx.db, conversation).map(|chat| chat.server_readable());
    match body {
        event::Body::MlsMessage(_) | event::Body::Readable(_) if known => {}
        // What was still on its way when we left.
        event::Body::MlsMessage(_) | event::Body::Readable(_)
            if ctx
                .db
                .read(Table::Conversations, &conversation.0)?
                .is_none() => {}
        // In an encrypted conversation it could only come from the server itself.
        event::Body::Readable(_) if !readable()? => return Err(Error::Protocol),
        event::Body::MlsMessage(bytes) => {
            let (sender, content) = match listed(ctx, conversation, |core| {
                core.decrypt(conversation.0, &bytes)
            })
            .await
            {
                // Who signed it wrote it, whoever the server says did.
                Ok(Received::Content { content, device_id }) => {
                    let author = ctx
                        .db
                        .read(Table::Devices, &device_id)?
                        .and_then(|user| Id::from_slice(&user));
                    (author.ok_or(Error::Protocol)?, content.encode_to_vec())
                }
                Ok(Received::Commit { .. }) => return Ok(()),
                Err(Error::Crypto(error)) => {
                    log::warn!("a message did not open: {error}");
                    // It may be of an epoch this device never heard of.
                    ctx.later(Due::Reconcile(conversation), Duration::ZERO);
                    (sender, Vec::new())
                }
                Err(error) => return Err(error),
            };
            absorb(
                ctx,
                conversation,
                Id(random()?),
                said(sender, content),
                source,
            )?;
        }
        event::Body::Readable(bytes) => {
            absorb(
                ctx,
                conversation,
                Id(random()?),
                said(sender, bytes.to_vec()),
                source,
            )?;
        }
        // Made before anyone added this device; its welcome is of a later epoch.
        event::Body::MlsCommit(_) if ctx.core().epoch(conversation.0).is_none() => {}
        event::Body::MlsCommit(bytes) => {
            listed(ctx, conversation, |core| {
                core.decrypt(conversation.0, &bytes)
            })
            .await?;
            conversations::caught_up(ctx, conversation)?;
        }
        event::Body::MlsWelcome(bytes) => {
            listed(ctx, conversation, |core| core.join(&bytes, conversation.0)).await?;
            conversations::made_group(ctx, conversation, Some(event.event_id))?;
            // No longer waiting for keys.
            if let Ok(chat) = Chat::load(&ctx.db, conversation) {
                chat.save(ctx, conversation)?;
                conversations::caught_up(ctx, conversation)?;
            }
        }
        event::Body::RemovedSeq(seq) => {
            if let Some((key, _)) = by_seq(ctx, conversation, seq)? {
                erase(ctx, conversation, key)?;
            }
        }
        event::Body::Conversation(wire) => {
            conversations::upsert(ctx, wire).await?;
        }
        event::Body::LeftConversation(id) => {
            conversations::remove(ctx, Id::from_slice(&id).ok_or(Error::Protocol)?)?;
        }
    }
    Ok(())
}

/// A push of events: each is applied, then they are acknowledged together.
pub(crate) async fn apply(ctx: &Ctx, events: Vec<protocol::Event>) -> Result<(), Error> {
    let stored = ctx.db.read(Table::Meta, b"last_event")?;
    let mut done = stored
        .and_then(|b| b.try_into().ok())
        .map_or(0, u64::from_be_bytes);
    for event in events {
        let id = event.event_id;
        if id > done {
            match incoming(ctx, event, Source::Live).await {
                Ok(()) => {}
                // It comes again after the reconnect.
                Err(error @ (Error::Offline | Error::Storage(_))) => return Err(error),
                Err(error) => log::warn!("an event could not be applied: {error}"),
            }
            done = id;
            ctx.db
                .write(Table::Meta, b"last_event", 0, &done.to_be_bytes())?;
        }
    }
    ctx.conn
        .request(client_frame::Body::AckEvents(protocol::AckEvents {
            up_to: done,
        }))
        .await?;
    // A commit among them may let a refused message go out.
    flush(ctx).await
}

/// The messages before `before`, oldest first, and whether more can be had.
fn page(ctx: &Ctx, conversation: Id, before: i64) -> Result<(Vec<Message>, Older), Error> {
    let (rows, more) = ctx
        .db
        .page(Table::Messages, &conversation.0, before, PAGE)?;
    let me = me(ctx);
    let mut messages: Vec<_> = decoded(rows)
        .map(|(key, stored)| stored.view(ctx, key, me))
        .collect();
    messages.sort_by_key(Message::order);
    // A server-readable channel has history we may not hold.
    let more = more || Chat::load(&ctx.db, conversation)?.server_readable();
    Ok((messages, if more { Older::Available } else { Older::None }))
}

/// Shows the newest page.
pub(crate) fn open(ctx: &Ctx, conversation: Id) -> Result<(), Error> {
    let (messages, older) = page(ctx, conversation, i64::MAX)?;
    ctx.emit.change(
        ctx.account,
        Change::Timeline {
            conversation,
            messages,
            older,
        },
    );
    Ok(())
}

/// Where a page ends: the time and number of its oldest message.
type Cursor = (i64, u64);

fn cursor(messages: &[Message]) -> Option<Cursor> {
    let said = messages.iter().find(|m| !matches!(m.body, Body::Note(_)));
    said.map(|m| (m.sent_at, m.seq))
}

/// Shows the page before `oldest`. Returns the new oldest and whether there is more.
async fn older(
    ctx: &Ctx,
    conversation: Id,
    oldest: Option<Cursor>,
) -> Result<(Option<Cursor>, Older), Error> {
    // Messages of the same millisecond may be on both sides of the edge; they are shown once.
    let before = oldest.map_or(i64::MAX, |(sent_at, _)| sent_at.saturating_add(1));
    let (mut messages, mut more) = page(ctx, conversation, before)?;
    let mut failed = None;
    let chat = Chat::load(&ctx.db, conversation)?;
    if messages.len() < PAGE
        && chat.server_readable()
        && chat.standing == Standing::Listed
        && ctx.conn.online()
    {
        match history(
            ctx,
            conversation,
            oldest.map_or(0, |(_, seq)| seq),
            Source::History,
        )
        .await
        {
            Ok((_, left)) => {
                messages = page(ctx, conversation, before)?.0;
                if !left && messages.len() < PAGE {
                    more = Older::None;
                }
            }
            Err(error) => failed = Some(error),
        }
    }
    let cursor = cursor(&messages).or(oldest);
    ctx.emit.change(
        ctx.account,
        Change::Older {
            conversation,
            messages,
            older: more,
        },
    );
    failed.map_or(Ok((cursor, more)), Err)
}

/// Fetches a page of a server-readable channel. Returns its oldest number and whether the server has more.
async fn history(
    ctx: &Ctx,
    conversation: Id,
    before_seq: u64,
    source: Source,
) -> Result<(Option<u64>, bool), Error> {
    let get = protocol::GetHistory {
        conversation_id: conversation.0.to_vec().into(),
        before_seq,
        limit: PAGE as u32,
    };
    let page = reply!(
        ctx.conn
            .request(client_frame::Body::GetHistory(get))
            .await?,
        History
    )?;
    let oldest = page.events.last().map(|event| event.seq);
    // Newest first on the wire.
    for event in page.events.into_iter().rev() {
        incoming(ctx, event, source).await?;
    }
    Ok((oldest, page.more))
}

/// One message of a server-readable channel, only to look at: storing it would leave a gap before it.
async fn look_up(ctx: &Ctx, conversation: Id, seq: u64) -> Result<Option<(Id, Stored)>, Error> {
    let get = protocol::GetHistory {
        conversation_id: conversation.0.to_vec().into(),
        before_seq: seq + 1,
        limit: 1,
    };
    let page = reply!(
        ctx.conn
            .request(client_frame::Body::GetHistory(get))
            .await?,
        History
    )?;
    let Some(event) = page.events.into_iter().find(|event| event.seq == seq) else {
        return Ok(None);
    };
    let (Some(sender), Some(event::Body::Readable(bytes))) =
        (Id::from_slice(&event.sender_user_id), event.body)
    else {
        return Err(Error::Protocol);
    };
    let found = Stored::new(sender, event.seq, event.sent_at, bytes.to_vec());
    Ok(Some((Id(random()?), found)))
}

/// Everything newer than what this device holds of a server-readable channel, if the server's newest, `last`, is. With
/// nothing held, only the newest page, which counts as history.
pub(crate) async fn fetch_missed(ctx: &Ctx, conversation: Id, last: u64) -> Result<(), Error> {
    let held = ctx
        .db
        .between(
            Table::Seqs,
            &numbered(conversation, 0),
            &numbered(conversation, u64::MAX),
        )?
        .last()
        .and_then(|row| row.key.get(16..)?.try_into().ok())
        .map_or(0, u64::from_be_bytes);
    if last <= held {
        return Ok(());
    }
    if held == 0 {
        history(ctx, conversation, 0, Source::History).await?;
        return Ok(());
    }
    let mut before = 0;
    while let (Some(oldest), true) = history(ctx, conversation, before, Source::Live).await?
        && oldest > held
    {
        before = oldest;
    }
    Ok(())
}

/// Loads older pages until the message is shown, or there are no more.
async fn show(ctx: &Ctx, conversation: Id, seq: u64) -> Result<(), Error> {
    open(ctx, conversation)?;
    let mut oldest = cursor(&page(ctx, conversation, i64::MAX)?.0);
    // Numbers grow with time; 0 is one that isn't sent yet.
    while oldest.is_none_or(|(_, reached)| reached == 0 || reached > seq) {
        let (next, more) = older(ctx, conversation, oldest).await?;
        if more != Older::Available || next == oldest {
            break;
        }
        oldest = next;
    }
    Ok(())
}

/// Shows the pins or a thread beside the conversation.
pub(crate) async fn aside(ctx: &Ctx, conversation: Id, kind: AsideKind) -> Result<(), Error> {
    let me = me(ctx);
    let messages = match kind {
        AsideKind::Pins => {
            let mut pins = Vec::new();
            let chat = Chat::load(&ctx.db, conversation)?;
            for seq in chat.wire().pinned_seqs {
                let held = by_seq(ctx, conversation, seq)?;
                let found = match held {
                    None if chat.server_readable() && ctx.conn.online() => {
                        look_up(ctx, conversation, seq).await?
                    }
                    held => held,
                };
                pins.extend(found.map(|(key, stored)| stored.view(ctx, key, me)));
            }
            pins
        }
        AsideKind::Thread(root) => {
            let rows = ctx
                .db
                .page(Table::Messages, &conversation.0, i64::MAX, ALL)?
                .0;
            decoded(rows)
                .map(|(key, stored)| stored.view(ctx, key, me))
                .filter(|m| m.seq == root || m.thread == Some(root))
                .collect()
        }
    };
    ctx.emit.change(
        ctx.account,
        Change::Aside(Aside {
            conversation,
            kind,
            messages,
        }),
    );
    Ok(())
}

async fn mark_read(ctx: &Ctx, conversation: Id) -> Result<(), Error> {
    let me = me(ctx);
    let mut chat = Chat::load(&ctx.db, conversation)?;
    let unseen = numbered_from(ctx, conversation, chat.read_to + 1, u64::MAX)?;
    if unseen.is_empty() && chat.unread == 0 {
        return Ok(());
    }
    let mut newest = 0;
    for (key, mut message) in unseen {
        chat.read_to = message.seq;
        if message.sender == me.0 {
            continue;
        }
        newest = message.seq;
        let after = message.content().disappear_after_ms;
        if after > 0 && message.disappears_at.is_none() {
            message.disappears_at = Some(now() + after);
            message.put(ctx, conversation, key)?;
        }
    }
    (chat.unread, chat.mentions) = (0, 0);
    let policy = policy(ctx);
    let wanted = match policy.text(keys::MESSAGES_READ_RECEIPTS).as_str() {
        "off" => false,
        "on" => true,
        _ => ctx.state().settings.read_receipts,
    };
    // Where the server counts every message, a receipt would take the place of one.
    let wire = chat.wire();
    let counted = wire.kind() == protocol::ConversationKind::Channel
        && !chat.server_readable()
        && (wire.announcement || policy.number(keys::MESSAGES_SLOW_MODE_MS) > 0);
    // A receipt says something too.
    let tell = wanted
        && !counted
        && newest > chat.receipt_sent
        && conversations::may_speak(ctx, conversation).is_ok();
    if tell {
        chat.receipt_sent = newest;
    }
    chat.save(ctx, conversation)?;
    if tell {
        let receipt = protocol::Receipt {
            read_up_to_seq: newest,
        };
        say(ctx, conversation, content::Body::Receipt(receipt)).await?;
    }
    Ok(())
}

/// A text message as typed, with who it mentions. It is no longer a draft.
pub(crate) fn text(
    ctx: &Ctx,
    conversation: Id,
    text: String,
    reply_to: Option<u64>,
    attachments: Vec<protocol::Attachment>,
) -> Result<protocol::Content, Error> {
    let named: Vec<&str> = text
        .split_whitespace()
        .filter_map(|word| word.strip_prefix('@'))
        .map(|name| name.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '_'))
        .collect();
    let mentions = ctx.me().map_or_else(Vec::new, |a| {
        let members = a
            .members
            .values()
            .filter(|m| named.contains(&m.username.as_str()));
        members.map(|m| m.id.0.to_vec().into()).collect()
    });
    let mentions_everyone = named.contains(&"everyone")
        && policy(ctx)
            .who(keys::CHANNELS_WHO_MAY_MENTION_EVERYONE)
            .allows(standing(ctx, me(ctx))?.0);
    let mut chat = Chat::load(&ctx.db, conversation)?;
    if !chat.draft.is_empty() {
        chat.draft.clear();
        chat.store(&ctx.db, conversation)?;
    }
    let text = protocol::Text {
        text,
        reply_to_seq: reply_to,
        attachments,
        mentions,
        mentions_everyone,
        ..Default::default()
    };
    Ok(protocol::Content {
        body: Some(content::Body::Text(text)),
        ..Default::default()
    })
}

async fn say(ctx: &Ctx, conversation: Id, body: content::Body) -> Result<(), Error> {
    send_content(
        ctx,
        conversation,
        protocol::Content {
            body: Some(body),
            ..Default::default()
        },
    )
    .await
}

/// Whether the action is on disk from the moment the client takes it until what it does is, so that it is carried out
/// whatever ends the app. Name it here and handle it in [`keep`].
pub(crate) fn lasting(action: &OrgAction) -> bool {
    matches!(
        action,
        OrgAction::Send { .. }
            | OrgAction::SendInThread { .. }
            | OrgAction::Edit { .. }
            | OrgAction::Delete { .. }
            | OrgAction::SetDraft { .. }
    )
}

/// Writes a lasting action down. The key returned is also that of the message it sends.
pub(crate) fn accept(ctx: &Ctx, action: &OrgAction) -> Result<Id, Error> {
    let key = Id(random()?);
    let row = serde_json::to_vec(action).map_err(|e| Error::Storage(e.to_string()))?;
    ctx.db.write(Table::Accepted, &key.0, 0, &row)?;
    Ok(key)
}

fn done(ctx: &Ctx, key: Id) -> Result<(), Error> {
    ctx.db.remove(Table::Accepted, &key.0)
}

/// What a lasting action does on this device. Returns whether it left something in the outbox. Never waits.
fn keep(ctx: &Ctx, key: Id, action: OrgAction) -> Result<bool, Error> {
    let say = |conversation, body| {
        let content = protocol::Content {
            body: Some(body),
            ..Default::default()
        };
        write_down(ctx, conversation, key, content)
    };
    match action {
        OrgAction::Send {
            conversation,
            text,
            reply_to,
            files: paths,
        } if !paths.is_empty() => {
            files::keep(ctx, key, conversation, text, reply_to, false, paths)?;
            return Ok(false);
        }
        OrgAction::Send {
            conversation,
            text: written,
            reply_to,
            ..
        } => {
            let content = text(ctx, conversation, written, reply_to, Vec::new())?;
            write_down(ctx, conversation, key, content)?;
        }
        OrgAction::SendInThread {
            conversation,
            thread,
            text: written,
        } => {
            let mut content = text(ctx, conversation, written, None, Vec::new())?;
            if let Some(content::Body::Text(text)) = &mut content.body {
                text.thread_seq = Some(thread);
            }
            write_down(ctx, conversation, key, content)?;
        }
        OrgAction::Edit {
            conversation,
            message,
            text,
        } => {
            let seq = seq(ctx, conversation, message)?;
            let edit = protocol::Edit { seq, text };
            say(conversation, content::Body::Edit(edit))?;
        }
        OrgAction::Delete {
            conversation,
            message,
        } => {
            let seq = read(ctx, conversation, message)?.seq;
            if seq == 0 {
                erase(ctx, conversation, message)?;
                return Ok(false);
            }
            say(
                conversation,
                content::Body::Delete(protocol::Delete { seq }),
            )?;
        }
        OrgAction::SetDraft { conversation, text } => {
            let mut chat = Chat::load(&ctx.db, conversation)?;
            let typing = !text.is_empty()
                && !conversations::blocked_direct(ctx, &chat)?
                && now() - chat.typed_at >= TYPING_EVERY_MS
                && policy(ctx).flag(keys::MESSAGES_TYPING_INDICATORS);
            if typing {
                chat.typed_at = now();
            }
            // The interface has the draft already.
            chat.draft = text;
            chat.store(&ctx.db, conversation)?;
            if typing {
                let typing = protocol::Typing {
                    conversation_id: conversation.0.to_vec().into(),
                    user_id: me(ctx).0.to_vec().into(),
                };
                ctx.conn.notify(client_frame::Body::Typing(typing));
            }
            return Ok(false);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// [`keep`], after which the action is no longer waiting; a refused one isn't either, the person hears why.
fn settle_action(ctx: &Ctx, key: Id, action: OrgAction) -> Result<bool, Error> {
    // Refused here whichever way it came: just typed, or left from before the app closed.
    let kept = client::allowed(ctx, &action).and_then(|()| keep(ctx, key, action));
    done(ctx, key)?;
    kept
}

/// Carries out an action that [`accept`] wrote down.
pub(crate) async fn carry_out(ctx: &Arc<Ctx>, key: Id, action: OrgAction) -> Result<(), Error> {
    if settle_action(ctx, key, action)? {
        flush(ctx).await?;
    } else if files::pending(ctx, key) {
        files::start(ctx, key);
    }
    Ok(())
}

/// Carries out what was accepted and not done when the app last ended, telling `taken` about each action in order.
/// What has files to upload starts once there is a connection.
pub(crate) fn resume(ctx: &Ctx, mut taken: impl FnMut(&OrgAction)) -> Result<(), Error> {
    for row in ctx.db.scan(Table::Accepted)? {
        let key = Id::from_slice(&row.key).ok_or(Error::Protocol)?;
        let action: OrgAction =
            serde_json::from_slice(&row.value).map_err(|e| Error::Storage(e.to_string()))?;
        taken(&action);
        if let Err(error) = settle_action(ctx, key, action) {
            ctx.emit.problem(error);
        }
    }
    Ok(())
}

pub(crate) async fn handle(ctx: &Ctx, action: OrgAction) -> Result<(), Error> {
    match action {
        OrgAction::Retry {
            conversation,
            message: key,
        } => {
            let mut message = read(ctx, conversation, key)?;
            if matches!(message.status, Status::Failed(_)) {
                message.status = Status::Sending;
                message.put(ctx, conversation, key)?;
                queue(
                    ctx,
                    key,
                    &Outgoing {
                        conversation: conversation.0,
                        content: message.content,
                        before: None,
                    },
                )?;
                flush(ctx).await?;
            }
        }
        OrgAction::Remove {
            conversation,
            message: key,
        } => {
            if !ctx.conn.online() {
                return Err(Error::Offline);
            }
            let seq = seq(ctx, conversation, key)?;
            let remove = protocol::RemoveMessage {
                conversation_id: conversation.0.to_vec().into(),
                seq,
            };
            ctx.conn
                .request(client_frame::Body::RemoveMessage(remove))
                .await?;
            erase(ctx, conversation, key)?;
        }
        OrgAction::React {
            conversation,
            message,
            emoji,
        } => {
            let seq = seq(ctx, conversation, message)?;
            let message = read(ctx, conversation, message)?;
            let mine = me(ctx).0;
            let remove = message
                .reactions
                .iter()
                .any(|(e, who)| *e == emoji && who.contains(&mine));
            let reaction = protocol::Reaction { seq, emoji, remove };
            say(ctx, conversation, content::Body::Reaction(reaction)).await?;
        }
        OrgAction::OpenAside { conversation, kind } => aside(ctx, conversation, kind).await?,
        OrgAction::ShowMessage { conversation, seq } => show(ctx, conversation, seq).await?,
        OrgAction::LoadOlder(conversation) => {
            let account = ctx.me();
            let timeline = account
                .as_ref()
                .and_then(|a| a.timelines.get(&conversation));
            let oldest = timeline.and_then(|t| cursor(&t.messages));
            older(ctx, conversation, oldest).await?;
        }
        OrgAction::MarkRead(conversation) => mark_read(ctx, conversation).await?,
        _ => {}
    }
    Ok(())
}

/// Sends a copy of a message to another conversation. Its files are uploaded again, since they belong to the
/// conversation they were sent in.
pub(crate) async fn forward(ctx: &Arc<Ctx>, from: Id, message: Id, to: Id) -> Result<(), Error> {
    let Some(content::Body::Text(original)) = read(ctx, from, message)?.content().body else {
        return Err(Error::Invalid("This message can't be forwarded."));
    };
    let downloaded = |attachment: &protocol::Attachment| {
        ctx.db
            .read(Table::LocalFiles, &attachment.file_id)?
            .and_then(|path| String::from_utf8(path).ok())
            .map(PathBuf::from)
            .ok_or(Error::Invalid(
                "Download the message's files before you forward it.",
            ))
    };
    let paths = original
        .attachments
        .iter()
        .map(downloaded)
        .collect::<Result<Vec<_>, _>>()?;
    if !paths.is_empty() {
        let key = Id(random()?);
        files::keep(ctx, key, to, original.text, None, true, paths)?;
        files::start(ctx, key);
        return Ok(());
    }
    let copy = protocol::Content {
        body: Some(content::Body::Text(protocol::Text {
            text: original.text,
            forwarded: true,
            ..Default::default()
        })),
        ..Default::default()
    };
    send_content(ctx, to, copy).await
}

/// How long until a message's time is up.
pub(crate) fn next_expiry(ctx: &Ctx) -> Duration {
    let next = ctx.db.first(Table::Timers).ok().flatten();
    let left = next.map_or(0, |at| u64::try_from(at - now()).unwrap_or(0));
    match next {
        Some(_) => Duration::from_millis(left).min(EXPIRY),
        None => EXPIRY,
    }
}

/// Removes messages whose time is up.
pub(crate) fn expire(ctx: &Ctx) -> Result<(), Error> {
    for row in ctx.db.page(Table::Timers, &[], now() + 1, ALL)?.0 {
        let ids = row
            .key
            .split_at_checked(16)
            .and_then(|(c, k)| Some((Id::from_slice(c)?, Id::from_slice(k)?)));
        if let Some((conversation, key)) = ids {
            erase(ctx, conversation, key)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use tokio::sync::{mpsc, watch};

    use super::*;
    use crate::{AccountId, db::Db, event::Emit, net::Conn};

    /// A member who changed their app can sign an edit of anyone's message, and the server can't see it: the reader's
    /// app is what refuses.
    #[test]
    fn only_the_author_changes_a_message() {
        let key = [7; 32];
        let (queue, _taken) = mpsc::unbounded_channel();
        let ctx = Ctx {
            account: AccountId([0; 16]),
            conn: Conn::new().0,
            db: Db::in_memory(&key).unwrap(),
            core: Arc::new(std::sync::Mutex::new(Core::open(&key, Vec::new()).unwrap())),
            emit: Emit(queue),
            http: crate::trust::http(),
            dir: PathBuf::new(),
            media: Arc::default(),
            states: watch::channel(Arc::default()).1,
            sending: Default::default(),
            due: Default::default(),
            call: Default::default(),
            call_keys: Default::default(),
            call_numbers: Default::default(),
            call_why: Default::default(),
            new_call_key: Default::default(),
            transfers: Default::default(),
        };
        let [ann, cat, conversation] = [Id([1; 16]), Id([2; 16]), Id([3; 16])];
        let content = |body| protocol::Content {
            body: Some(body),
            ..Default::default()
        };
        let edit = || {
            content::Body::Edit(protocol::Edit {
                seq: 1,
                text: "onion".into(),
            })
        };
        let delete = || content::Body::Delete(protocol::Delete { seq: 1 });
        let reaction = content::Body::Reaction(protocol::Reaction {
            seq: 1,
            emoji: "+".into(),
            remove: false,
        });
        let rows = [
            ("the author edits", ann, edit(), Some("onion"), 0),
            ("another edits", cat, edit(), Some("onoin"), 0),
            ("the author deletes", ann, delete(), None, 0),
            ("another deletes", cat, delete(), Some("onoin"), 0),
            ("another reacts", cat, reaction, Some("onoin"), 1),
        ];
        for (name, by, change, left, reactions) in rows {
            let message = Id(random().unwrap());
            let said = content(content::Body::Text(protocol::Text {
                text: "onoin".into(),
                ..Default::default()
            }));
            let original = Stored::new(ann, 1, 10, said.encode_to_vec());
            original.put(&ctx, conversation, message).unwrap();
            let by = Stored::new(by, 2, 20, Vec::new());
            amend(&ctx, conversation, &by, 1, content(change)).unwrap();
            let seen = view(&ctx, conversation, message).unwrap();
            let text = match &seen.body {
                Body::Text { text, .. } => Some(text.as_str()),
                _ => None,
            };
            assert_eq!((text, seen.reactions.len()), (left, reactions), "{name}");
        }
    }
}
