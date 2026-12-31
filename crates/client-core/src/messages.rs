//! Messages: written to disk first, then delivered from the outbox; incoming events; history; disappearing.

use std::path::PathBuf;

use oniontato_crypto::{Core, Received};
use oniontato_policy::keys;
use oniontato_protocol::{self as protocol, client_frame, content, event, prost::Message as _};
use serde::{Deserialize, Serialize};

use crate::{
    Id,
    action::OrgAction,
    conversations::{self, Chat},
    ctx::{Ctx, Error, now, random, reply},
    db::{Row, Table},
    event::Change,
    features::files,
    state::{Body, CallOutcome, Delivery, File, Message, Older, Transfer},
};

const PAGE: usize = 50;
/// How many of the newest messages receipts and reading look at.
const RECENT: usize = 200;
const TYPING_EVERY_MS: i64 = 3000;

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
}

impl Stored {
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
        }
    }

    pub(crate) fn content(&self) -> protocol::Content {
        protocol::Content::decode(self.content.as_slice()).unwrap_or_default()
    }

    fn view(&self, ctx: &Ctx, key: Id, me: Id) -> Message {
        let content = self.content();
        let mut reply_to = None;
        let mut mentions_me = false;
        let body = match content.body {
            _ if self.deleted => Body::Deleted,
            Some(content::Body::Text(text)) => {
                reply_to = text.reply_to_seq;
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
        ctx.db.write(Table::Messages, &row, self.sent_at, &bytes)?;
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

fn by_seq(ctx: &Ctx, conversation: Id, seq: u64) -> Result<Option<(Id, Stored)>, Error> {
    let Some(key) = ctx
        .db
        .read(Table::Seqs, &numbered(conversation, seq))?
        .and_then(|k| Id::from_slice(&k))
    else {
        return Ok(None);
    };
    Ok(Some((key, read(ctx, conversation, key)?)))
}

fn decoded(rows: Vec<Row>) -> impl Iterator<Item = (Id, Stored)> {
    rows.into_iter().filter_map(|row| {
        Some((
            Id::from_slice(row.key.get(16..)?)?,
            serde_json::from_slice(&row.value).ok()?,
        ))
    })
}

fn recent(ctx: &Ctx, conversation: Id) -> Result<impl Iterator<Item = (Id, Stored)>, Error> {
    Ok(decoded(
        ctx.db
            .page(Table::Messages, &conversation.0, i64::MAX, RECENT)?
            .0,
    ))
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
    let (rows, _) = ctx.db.page(
        Table::Messages,
        &conversation.0,
        i64::MAX,
        i64::MAX as usize - 1,
    )?;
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

/// What one `Content` does to the conversation, ours or theirs. `message` is new: it takes `key` if it says something.
fn absorb(
    ctx: &Ctx,
    conversation: Id,
    key: Id,
    mut message: Stored,
    live: bool,
) -> Result<(), Error> {
    let sender = Id(message.sender);
    let content = message.content();
    // Only who wrote a message may edit or delete it; a `Delete` by a moderator goes through the server.
    let target = |seq| by_seq(ctx, conversation, seq);
    match content.body {
        Some(content::Body::Edit(edit)) => {
            if let Some((key, mut old)) =
                target(edit.seq)?.filter(|(_, m)| m.sender == sender.0 && !m.deleted)
            {
                let mut inner = old.content();
                if let Some(content::Body::Text(text)) = &mut inner.body {
                    text.text = edit.text;
                    old.content = inner.encode_to_vec();
                    old.edited = true;
                    old.put(ctx, conversation, key)?;
                }
            }
        }
        Some(content::Body::Delete(delete)) => {
            if let Some((key, mut old)) = target(delete.seq)?.filter(|(_, m)| m.sender == sender.0)
            {
                drop_files(ctx, &old)?;
                old.deleted = true;
                old.content.clear();
                old.reactions.clear();
                old.put(ctx, conversation, key)?;
            }
        }
        Some(content::Body::Reaction(reaction)) => {
            if let Some((key, mut old)) = target(reaction.seq)?.filter(|(_, m)| !m.deleted) {
                let found = old
                    .reactions
                    .iter()
                    .position(|(emoji, _)| *emoji == reaction.emoji);
                let at = found.unwrap_or_else(|| {
                    old.reactions.push((reaction.emoji, Vec::new()));
                    old.reactions.len() - 1
                });
                let who = &mut old.reactions[at].1;
                who.retain(|w| *w != sender.0);
                if !reaction.remove {
                    who.push(sender.0);
                }
                old.reactions.retain(|(_, who)| !who.is_empty());
                old.put(ctx, conversation, key)?;
            }
        }
        Some(content::Body::Receipt(receipt)) if sender != me(ctx) => {
            let mut chat = Chat::load(&ctx.db, conversation)?;
            let read_to = chat.reads.entry(sender.0).or_default();
            *read_to = (*read_to).max(receipt.read_up_to_seq);
            chat.save(ctx, conversation)?;
            let me = me(ctx);
            // Read means read by everyone else.
            let everyone = chat
                .wire()
                .member_ids
                .iter()
                .filter_map(|m| Id::from_slice(m))
                .filter(|m| *m != me)
                .map(|m| chat.reads.get(&m.0).copied().unwrap_or(0))
                .min()
                .unwrap_or(0);
            for (key, mut old) in recent(ctx, conversation)? {
                if old.sender == me.0
                    && matches!(old.status, Status::Sent)
                    && old.seq > 0
                    && old.seq <= everyone
                {
                    old.status = Status::Read;
                    old.put(ctx, conversation, key)?;
                }
            }
        }
        Some(content::Body::Receipt(_)) => {}
        body => {
            let me = me(ctx);
            // Our own start counting now; theirs when first read.
            if sender == me && content.disappear_after_ms > 0 {
                message.disappears_at = Some(now() + content.disappear_after_ms);
            }
            message.put(ctx, conversation, key)?;
            let mut chat = Chat::load(&ctx.db, conversation)?;
            let (text, mentioned) = match body {
                Some(content::Body::Text(text)) => {
                    if live && sender != me {
                        files::auto_download(ctx, conversation, key, &text.attachments);
                    }
                    let mentioned =
                        text.mentions_everyone || text.mentions.iter().any(|m| m[..] == me.0);
                    let shown = match text.attachments.first() {
                        Some(attachment) if text.text.is_empty() => attachment.name.clone(),
                        _ => text.text,
                    };
                    (shown, mentioned)
                }
                Some(content::Body::Call(_)) => ("Call".to_owned(), false),
                _ => ("Unreadable message".to_owned(), false),
            };
            if chat
                .last
                .as_ref()
                .is_none_or(|last| last.2 <= message.sent_at)
            {
                chat.last = Some((sender.0, text, message.sent_at));
            }
            if live && sender != me {
                chat.unread += 1;
                chat.mentions += u32::from(mentioned);
            }
            chat.save(ctx, conversation)?;
        }
    }
    Ok(())
}

/// Gives a message of ours its place in the timeline, as one that is being sent.
pub(crate) fn compose(
    ctx: &Ctx,
    conversation: Id,
    key: Id,
    content: protocol::Content,
) -> Result<(), Error> {
    let mut message = Stored::new(me(ctx), 0, now(), content.encode_to_vec());
    message.status = Status::Sending;
    absorb(ctx, conversation, key, message, true)
}

/// Puts what is to be delivered in the outbox, and delivers.
async fn enqueue(
    ctx: &Ctx,
    conversation: Id,
    key: Id,
    written: i64,
    bytes: &[u8],
) -> Result<(), Error> {
    let row = [&conversation.0[..], bytes].concat();
    ctx.db.write(Table::Outbox, &key.0, written, &row)?;
    flush(ctx).await
}

/// Encrypts or not, stores, delivers.
pub(crate) async fn send_content(
    ctx: &Ctx,
    conversation: Id,
    content: protocol::Content,
) -> Result<(), Error> {
    let key = Id(random()?);
    let bytes = content.encode_to_vec();
    compose(ctx, conversation, key, content)?;
    enqueue(ctx, conversation, key, now(), &bytes).await
}

/// Sends a composed message with what it says now, unless it was deleted meanwhile.
pub(crate) async fn post(
    ctx: &Ctx,
    conversation: Id,
    key: Id,
    content: protocol::Content,
) -> Result<(), Error> {
    let Ok(mut message) = read(ctx, conversation, key) else {
        return Ok(());
    };
    // The files it was shown with until now.
    drop_files(ctx, &message)?;
    message.content = content.encode_to_vec();
    message.status = Status::Sending;
    message.put(ctx, conversation, key)?;
    enqueue(ctx, conversation, key, message.sent_at, &message.content).await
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
    if Chat::load(&ctx.db, conversation)?.server_readable() {
        send.plaintext = bytes.to_vec().into();
    } else {
        // Waits in the outbox until someone adds this device.
        let Some(epoch) = ctx.core().epoch(conversation.0) else {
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

/// Sends what waits, oldest first.
pub(crate) async fn flush(ctx: &Ctx) -> Result<(), Error> {
    use protocol::ErrorCode::{Internal, RateLimited, StaleEpoch};
    let _one_at_a_time = ctx.sending.lock().await;
    if !ctx.conn.online() {
        return Ok(());
    }
    for row in ctx.db.scan(Table::Outbox)? {
        let (Some(key), Some((conversation, bytes))) =
            (Id::from_slice(&row.key), row.value.split_at_checked(16))
        else {
            continue;
        };
        let Some(conversation) = Id::from_slice(conversation) else {
            continue;
        };
        let outcome = match deliver(ctx, conversation, key, bytes).await {
            Ok(None) => continue,
            Ok(Some(accepted)) => Ok(accepted),
            // Kept for later: after the winning commit, the next connection, or a pause.
            Err(Error::Offline) => break,
            Err(error) if matches!(error.code(), Some(StaleEpoch | RateLimited | Internal)) => {
                break;
            }
            Err(error) => Err(error),
        };
        ctx.db.remove(Table::Outbox, &key.0)?;
        // Only what says something has a message to update.
        let Ok(mut message) = read(ctx, conversation, key) else {
            if let Err(error) = outcome {
                ctx.emit.problem(error);
            }
            continue;
        };
        match outcome {
            Ok(accepted) => {
                (message.seq, message.sent_at, message.status) =
                    (accepted.seq, accepted.sent_at, Status::Sent);
            }
            Err(error) => message.status = Status::Failed(error.to_string()),
        }
        message.put(ctx, conversation, key)?;
    }
    Ok(())
}

/// Runs a call that checks leaves against the server's list, fetching the list if it turns out to be old.
async fn listed<T>(
    ctx: &Ctx,
    conversation: Id,
    call: impl Fn(&mut Core) -> oniontato_crypto::Result<T>,
) -> Result<T, Error> {
    match ctx.crypto(&call) {
        Err(Error::Crypto(oniontato_crypto::Error::Unlisted)) => {
            conversations::devices(ctx, conversation).await?;
            ctx.crypto(&call)
        }
        result => result,
    }
}

async fn incoming(ctx: &Ctx, event: protocol::Event, live: bool) -> Result<(), Error> {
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
    let readable = || Chat::load(&ctx.db, conversation).map(|chat| chat.server_readable());
    match body {
        event::Body::MlsMessage(_) | event::Body::Readable(_) if known => {}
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
                    (sender, Vec::new())
                }
                Err(error) => return Err(error),
            };
            absorb(
                ctx,
                conversation,
                Id(random()?),
                said(sender, content),
                live,
            )?;
        }
        event::Body::Readable(bytes) => {
            absorb(
                ctx,
                conversation,
                Id(random()?),
                said(sender, bytes.to_vec()),
                live,
            )?;
        }
        event::Body::MlsCommit(bytes) => {
            listed(ctx, conversation, |core| {
                core.decrypt(conversation.0, &bytes)
            })
            .await?;
        }
        event::Body::MlsWelcome(bytes) => {
            listed(ctx, conversation, |core| core.join(&bytes, conversation.0)).await?;
            // No longer waiting for keys.
            if let Ok(chat) = Chat::load(&ctx.db, conversation) {
                chat.save(ctx, conversation)?;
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
            match incoming(ctx, event, true).await {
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
    let messages = decoded(rows)
        .map(|(key, stored)| stored.view(ctx, key, me))
        .collect();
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

async fn older(ctx: &Ctx, conversation: Id) -> Result<(), Error> {
    let loaded = ctx
        .me()
        .and_then(|a| a.timelines.get(&conversation).cloned());
    let oldest = loaded.as_ref().and_then(|t| t.messages.first());
    let before = oldest.map_or(i64::MAX, |m| m.sent_at);
    let (mut messages, mut older) = page(ctx, conversation, before)?;
    let readable = Chat::load(&ctx.db, conversation)?.server_readable();
    if messages.len() < PAGE && readable && ctx.conn.online() {
        let get = protocol::GetHistory {
            conversation_id: conversation.0.to_vec().into(),
            before_seq: oldest.map_or(0, |m| m.seq),
            limit: PAGE as u32,
        };
        let answer = ctx.conn.request(client_frame::Body::GetHistory(get)).await;
        let history = match answer.and_then(|body| reply!(body, History)) {
            Ok(history) => history,
            Err(error) => {
                ctx.emit.change(
                    ctx.account,
                    Change::Older {
                        conversation,
                        messages,
                        older,
                    },
                );
                return Err(error);
            }
        };
        // Newest first on the wire.
        for event in history.events.into_iter().rev() {
            incoming(ctx, event, false).await?;
        }
        (messages, older) = page(ctx, conversation, before)?;
        if !history.more && messages.len() < PAGE {
            older = Older::None;
        }
    }
    ctx.emit.change(
        ctx.account,
        Change::Older {
            conversation,
            messages,
            older,
        },
    );
    Ok(())
}

async fn mark_read(ctx: &Ctx, conversation: Id) -> Result<(), Error> {
    let me = me(ctx);
    let mut newest = 0;
    for (key, mut message) in recent(ctx, conversation)? {
        if message.sender == me.0 {
            continue;
        }
        newest = newest.max(message.seq);
        let after = message.content().disappear_after_ms;
        if after > 0 && message.disappears_at.is_none() {
            message.disappears_at = Some(now() + after);
            message.put(ctx, conversation, key)?;
        }
    }
    let mut chat = Chat::load(&ctx.db, conversation)?;
    (chat.unread, chat.mentions) = (0, 0);
    let receipts = ctx.state().settings.read_receipts
        && ctx
            .me()
            .is_some_and(|a| a.policy.text(keys::MESSAGES_READ_RECEIPTS) != "off");
    let tell = receipts && newest > chat.receipt_sent;
    if tell {
        chat.receipt_sent = newest;
    }
    chat.save(ctx, conversation)?;
    if tell {
        let receipt = content::Body::Receipt(protocol::Receipt {
            read_up_to_seq: newest,
        });
        send_content(
            ctx,
            conversation,
            protocol::Content {
                body: Some(receipt),
                ..Default::default()
            },
        )
        .await?;
    }
    Ok(())
}

/// A text message as typed, with who it mentions.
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
    let mentions_everyone = named.contains(&"everyone");
    let text = protocol::Text {
        text,
        reply_to_seq: reply_to,
        attachments,
        mentions,
        mentions_everyone,
    };
    Ok(protocol::Content {
        body: Some(content::Body::Text(text)),
        disappear_after_ms: Chat::load(&ctx.db, conversation)?.wire().disappear_after_ms,
        ..Default::default()
    })
}

/// The server's number for a message, which edits, deletions and reactions name.
fn sent_seq(message: &Stored) -> Result<u64, Error> {
    Some(message.seq)
        .filter(|seq| *seq > 0)
        .ok_or(Error::Invalid("Wait until the message is sent."))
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

pub(crate) async fn handle(ctx: &Ctx, action: OrgAction) -> Result<(), Error> {
    match action {
        // Files are uploaded before this; see the client's dispatch.
        OrgAction::Send {
            conversation,
            text: written,
            reply_to,
            ..
        } => {
            let content = text(ctx, conversation, written, reply_to, Vec::new())?;
            send_content(ctx, conversation, content).await?;
        }
        OrgAction::SetDraft { conversation, text } => {
            let mut chat = Chat::load(&ctx.db, conversation)?;
            if !text.is_empty() && now() - chat.typed_at >= TYPING_EVERY_MS {
                chat.typed_at = now();
                chat.save(ctx, conversation)?;
                let typing = protocol::Typing {
                    conversation_id: conversation.0.to_vec().into(),
                    user_id: me(ctx).0.to_vec().into(),
                };
                ctx.conn.notify(client_frame::Body::Typing(typing));
            }
        }
        OrgAction::Retry {
            conversation,
            message: key,
        } => {
            let mut message = read(ctx, conversation, key)?;
            if matches!(message.status, Status::Failed(_)) {
                message.status = Status::Sending;
                message.put(ctx, conversation, key)?;
                enqueue(ctx, conversation, key, now(), &message.content).await?;
            }
        }
        OrgAction::Edit {
            conversation,
            message,
            text,
        } => {
            let seq = sent_seq(&read(ctx, conversation, message)?)?;
            say(
                ctx,
                conversation,
                content::Body::Edit(protocol::Edit { seq, text }),
            )
            .await?;
        }
        OrgAction::Delete {
            conversation,
            message: key,
        } => {
            let message = read(ctx, conversation, key)?;
            if message.seq == 0 {
                erase(ctx, conversation, key)?;
            } else {
                say(
                    ctx,
                    conversation,
                    content::Body::Delete(protocol::Delete { seq: message.seq }),
                )
                .await?;
            }
        }
        OrgAction::Remove {
            conversation,
            message: key,
        } => {
            if !ctx.conn.online() {
                return Err(Error::Offline);
            }
            let seq = sent_seq(&read(ctx, conversation, key)?)?;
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
            let message = read(ctx, conversation, message)?;
            let mine = me(ctx).0;
            let remove = message
                .reactions
                .iter()
                .any(|(e, who)| *e == emoji && who.contains(&mine));
            let reaction = protocol::Reaction {
                seq: sent_seq(&message)?,
                emoji,
                remove,
            };
            say(ctx, conversation, content::Body::Reaction(reaction)).await?;
        }
        OrgAction::LoadOlder(conversation) => older(ctx, conversation).await?,
        OrgAction::MarkRead(conversation) => mark_read(ctx, conversation).await?,
        _ => {}
    }
    Ok(())
}

/// Removes messages whose time is up.
pub(crate) fn expire(ctx: &Ctx) -> Result<(), Error> {
    let due = now();
    for row in ctx
        .db
        .scan(Table::Timers)?
        .into_iter()
        .take_while(|row| row.ord <= due)
    {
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
