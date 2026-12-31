//! Files: encrypted chunk by chunk with a key of their own, moved over HTTP.
//!
//! A message with files has its place in the timeline from the start:
//! Sending -> (every file uploaded) -> the outbox; Sending -> Failed or cancelled -> (retry) Sending.
//! What has to be uploaded is kept until the message is handed to the outbox, so a retry needs no retyping.

pub(crate) mod location;
pub(crate) mod picture;

use std::{
    collections::HashMap,
    ffi::OsString,
    future::Future,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use oniontato_crypto::{CHUNK_OVERHEAD, FileKey};
use oniontato_policy::keys;
use oniontato_protocol::{
    self as protocol, ErrorCode, FILE_CHUNK, FILES_PATH, TransferDirection, client_frame,
    prost::Message as _,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinHandle;

use super::{FeatureEvent, tell};
use crate::{
    AccountId, Action, Id,
    action::OrgAction,
    conversations::Chat,
    ctx::{Ctx, Error, random, reply},
    db::Table,
    event::Input,
    gone, join, messages, net, reducer,
    state::{AppState, Body, Privacy, Transfer},
};

/// By extension; anything else is `application/octet-stream`.
const MIME: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("heic", "image/heic"),
    ("mp4", "video/mp4"),
    ("mov", "video/quicktime"),
    ("webm", "video/webm"),
    ("mp3", "audio/mpeg"),
    ("m4a", "audio/mp4"),
    ("ogg", "audio/ogg"),
    ("wav", "audio/wav"),
    ("pdf", "application/pdf"),
    ("txt", "text/plain"),
    ("md", "text/markdown"),
    ("zip", "application/zip"),
];

/// Pictures up to this size are looked into for a thumbnail; a larger one is sent without.
const PICTURE_MAX: u64 = 64 * 1024 * 1024;
/// What the thumbnails of one message may take together.
const THUMBNAILS_MAX: usize = 128 * 1024;
/// Pauses before an upload that was cut off is tried again.
const CUT_OFF: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(3),
    Duration::from_secs(9),
];
/// Uploads that are not finished, by their message.
const UPLOAD: &[u8] = b"upload";

/// The transfers under way, so that they can be stopped: uploads by message, downloads by file.
#[derive(Default)]
pub(crate) struct Transfers(Mutex<HashMap<Id, JoinHandle<()>>>);

impl Transfers {
    fn tasks(&self) -> std::sync::MutexGuard<'_, HashMap<Id, JoinHandle<()>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn running(&self, key: Id) -> bool {
        self.tasks()
            .get(&key)
            .is_some_and(|task| !task.is_finished())
    }

    /// Runs `task` unless one for `key` is running already.
    fn start(&self, key: Id, task: impl Future<Output = ()> + Send + 'static) {
        if !self.running(key) {
            let mut tasks = self.tasks();
            tasks.retain(|_, task| !task.is_finished());
            tasks.insert(key, tokio::spawn(task));
        }
    }

    /// Stops the transfer at its next wait, and says whether there was one.
    fn stop(&self, key: Id) -> bool {
        self.tasks()
            .remove(&key)
            .filter(|task| !task.is_finished())
            .inspect(JoinHandle::abort)
            .is_some()
    }

    /// Stops everything and waits until nothing writes any more.
    pub(crate) async fn stop_all(&self) {
        let tasks: Vec<_> = self.tasks().drain().map(|(_, task)| task).collect();
        for task in tasks {
            task.abort();
            // Aborted, or done: either way it has ended.
            let _ = task.await;
        }
    }
}

/// A message whose files are not all on the server yet.
#[derive(Serialize, Deserialize)]
struct Upload {
    conversation: [u8; 16],
    text: String,
    reply_to: Option<u64>,
    forwarded: bool,
    files: Vec<Outgoing>,
}

#[derive(Serialize, Deserialize)]
struct Outgoing {
    /// As the system spells it: a name need not be UTF-8.
    path: OsString,
    /// The id the timeline shows it by until the server has named it.
    shown: [u8; 16],
    /// An unfinished file on the server.
    open: Option<[u8; 16]>,
    /// The encoded `Attachment`, once it is all there.
    sent: Option<Vec<u8>>,
}

fn row(message: Id) -> Vec<u8> {
    [UPLOAD, &message.0].concat()
}

fn load(ctx: &Ctx, message: Id) -> Result<Option<Upload>, Error> {
    ctx.db
        .read(Table::Extra, &row(message))?
        .map(|bytes| serde_json::from_slice(&bytes).map_err(|e| Error::Storage(e.to_string())))
        .transpose()
}

fn save(ctx: &Ctx, message: Id, upload: &Upload) -> Result<(), Error> {
    let bytes = serde_json::to_vec(upload).map_err(|e| Error::Storage(e.to_string()))?;
    ctx.db.write(Table::Extra, &row(message), 0, &bytes)
}

/// What the message says, with these attachments.
fn said(
    ctx: &Ctx,
    upload: &Upload,
    attachments: Vec<protocol::Attachment>,
) -> Result<protocol::Content, Error> {
    let (conversation, text) = (Id(upload.conversation), upload.text.clone());
    let mut content = messages::text(ctx, conversation, text, upload.reply_to, attachments)?;
    if let Some(protocol::content::Body::Text(text)) = &mut content.body {
        text.forwarded = upload.forwarded;
    }
    Ok(content)
}

/// Whether this message still has files to upload.
pub(crate) fn pending(ctx: &Ctx, message: Id) -> bool {
    matches!(ctx.db.read(Table::Extra, &row(message)), Ok(Some(_)))
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn mime(path: &Path) -> &'static str {
    let extension = extension(path);
    MIME.iter()
        .find(|(known, _)| *known == extension)
        .map_or("application/octet-stream", |(_, m)| m)
}

/// Never fails, so that the message and its text exist before anything can go wrong with a file.
fn name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| "file".into(), |name| name.to_string_lossy().into_owned())
}

/// Shows the message at once and keeps what its upload needs, without waiting for anything. [`start`] uploads.
pub(crate) fn keep(
    ctx: &Ctx,
    key: Id,
    conversation: Id,
    text: String,
    reply_to: Option<u64>,
    forwarded: bool,
    paths: Vec<PathBuf>,
) -> Result<(), Error> {
    let mut files = Vec::with_capacity(paths.len());
    let mut shown = Vec::with_capacity(paths.len());
    for path in paths {
        let id = random()?;
        shown.push(protocol::Attachment {
            file_id: id.to_vec().into(),
            name: name(&path),
            mime: mime(&path).to_owned(),
            // Unreadable files are reported by the upload.
            size: std::fs::metadata(&path).map_or(0, |meta| meta.len()),
            ..Default::default()
        });
        files.push(Outgoing {
            path: path.into_os_string(),
            shown: id,
            open: None,
            sent: None,
        });
    }
    let upload = Upload {
        conversation: conversation.0,
        text,
        reply_to,
        forwarded,
        files,
    };
    let content = said(ctx, &upload, shown)?;
    // Before the message shows, so that it is never one without what a retry needs.
    save(ctx, key, &upload)?;
    if let Err(error) = messages::compose(ctx, conversation, key, content) {
        ctx.db.remove(Table::Extra, &row(key))?;
        return Err(error);
    }
    Ok(())
}

pub(crate) fn start(ctx: &Arc<Ctx>, message: Id) {
    let task = ctx.clone();
    ctx.transfers.start(message, async move {
        let mut result = run(&task, message).await;
        // A request with no answer is what a server that is restarting looks like. Trying again waits for it.
        for pause in CUT_OFF {
            if !matches!(result, Err(Error::Http(_))) {
                break;
            }
            tokio::time::sleep(pause).await;
            result = run(&task, message).await;
        }
        // Without a server it stays `Sending`, and starts again at the next sign-in.
        if let Err(error) = result
            && !matches!(error, Error::Offline)
        {
            let why = error.to_string();
            let failed = load(&task, message).and_then(|upload| match upload {
                Some(upload) => messages::mark(&task, Id(upload.conversation), message, Some(why)),
                None => Ok(()),
            });
            if let Err(error) = failed {
                task.emit.problem(error);
            }
        }
    });
}

/// Tries a failed or cancelled upload again. Files already uploaded are not sent a second time.
pub(crate) fn retry(ctx: &Arc<Ctx>, conversation: Id, message: Id) -> Result<(), Error> {
    messages::mark(ctx, conversation, message, None)?;
    start(ctx, message);
    Ok(())
}

fn cancel(ctx: &Ctx, conversation: Id, message: Id) -> Result<(), Error> {
    // One that waits for the server has no transfer to stop.
    if pending(ctx, message) {
        ctx.transfers.stop(message);
        messages::mark(
            ctx,
            conversation,
            message,
            Some("You cancelled the upload.".to_owned()),
        )?;
        abandon(ctx, message)?;
    }
    Ok(())
}

/// Tells the server, if it can be told, to drop what was never finished. If not, it does so itself after a day.
fn abandon(ctx: &Ctx, message: Id) -> Result<(), Error> {
    let open = load(ctx, message)?
        .into_iter()
        .flat_map(|upload| upload.files)
        .filter_map(|file| file.open);
    for file in open {
        ctx.conn
            .notify(client_frame::Body::AbandonFile(protocol::AbandonFile {
                file_id: file.to_vec().into(),
            }));
    }
    Ok(())
}

/// The message is going away: nothing of its upload stays.
pub(crate) fn forget(ctx: &Ctx, message: Id) -> Result<(), Error> {
    ctx.transfers.stop(message);
    abandon(ctx, message)?;
    ctx.db.remove(Table::Extra, &row(message))
}

/// After a sign-in: every message still being sent gets its files uploaded. One that failed or was cancelled waits to
/// be retried.
pub(crate) fn resume(ctx: &Arc<Ctx>) -> Result<(), Error> {
    for row in ctx.db.page(Table::Extra, UPLOAD, i64::MAX, 1000)?.0 {
        if let Some(key) = row.key.get(UPLOAD.len()..).and_then(Id::from_slice)
            && let Some(upload) = load(ctx, key)?
            && messages::sending(ctx, Id(upload.conversation), key)
        {
            start(ctx, key);
        }
    }
    Ok(())
}

/// After a start: the plain part of a download doesn't survive the app closing.
pub(crate) fn interrupted(ctx: &Ctx) -> Result<(), Error> {
    // There may be no downloads.
    for folder in std::fs::read_dir(folder(&ctx.dir, ctx.account))
        .into_iter()
        .flatten()
    {
        for file in std::fs::read_dir(folder?.path())? {
            let path = file?.path();
            if path.extension().is_some_and(|e| e == "part") {
                gone::delete(&ctx.dir, &[path]);
            }
        }
    }
    Ok(())
}

/// What is actually uploaded of one file.
struct Source {
    name: String,
    mime: &'static str,
    bytes: Box<dyn AsyncRead + Unpin + Send>,
    size: u64,
    /// Laid over the bytes as they go: where it was taken, removed.
    patches: Vec<location::Patch>,
    picture: picture::Picture,
}

/// Reads a file as the org wants it sent: without its location, shrunk if quality is capped, with a thumbnail.
async fn prepare(ctx: &Ctx, path: &Path, room: usize) -> Result<Source, Error> {
    let policy = ctx.me().map(|a| a.policy.clone()).unwrap_or_default();
    let (strip, quality) = (
        policy.flag(keys::FILES_STRIP_LOCATION),
        policy.text(keys::FILES_MEDIA_QUALITY).to_owned(),
    );
    let (mut name, mut mime) = (name(path), mime(path));
    let path = path.to_owned();
    let size = tokio::fs::metadata(&path).await?.len();
    let look = picture::PICTURES.contains(&mime) && size <= PICTURE_MAX;
    // Decoding takes a while, and the engine has one thread.
    let (file, patches, mut picture) = tokio::task::spawn_blocking(move || {
        let mut picture = picture::Picture::default();
        if look {
            picture = picture::picture(&std::fs::read(&path)?, &quality, room);
        }
        let mut file = std::fs::File::open(&path)?;
        let patches = match strip && picture.smaller.is_none() {
            true => location::patches(&mut file).map_err(|error| match error.kind() {
                std::io::ErrorKind::InvalidData => Error::Invalid(
                    "This file is damaged, so where it was taken can't be removed from it.",
                ),
                _ => error.into(),
            })?,
            false => Vec::new(),
        };
        std::io::Seek::rewind(&mut file)?;
        Ok::<_, Error>((file, patches, picture))
    })
    .await
    .map_err(|error| Error::Storage(error.to_string()))??;
    let (bytes, size): (Box<dyn AsyncRead + Unpin + Send>, u64) = match picture.smaller.take() {
        // Encoded anew, so it holds no metadata at all.
        Some((data, kind, extension)) => {
            if mime != kind {
                name = Path::new(&name)
                    .with_extension(extension)
                    .to_string_lossy()
                    .into_owned();
                mime = kind;
            }
            let size = data.len() as u64;
            (Box::new(Cursor::new(data)), size)
        }
        None => (Box::new(tokio::fs::File::from_std(file)), size),
    };
    Ok(Source {
        name,
        mime,
        bytes,
        size,
        patches,
        picture,
    })
}

/// Uploads one file and returns what the message carries: its name and, when end-to-end encrypted, its key.
async fn upload(
    ctx: &Ctx,
    message: Id,
    at: usize,
    upload: &mut Upload,
) -> Result<protocol::Attachment, Error> {
    let conversation = Id(upload.conversation);
    let shown = Id(upload.files[at].shown);
    let show = |done: f32| {
        tell(
            ctx,
            FeatureEvent::Files(Event {
                conversation,
                message,
                file: shown,
                transfer: Transfer::Running(done),
            }),
        )
    };
    show(0.0);
    // What an earlier try left on the server gives back its room first.
    if let Some(file) = upload.files[at].open.take() {
        let body = client_frame::Body::AbandonFile(protocol::AbandonFile {
            file_id: file.to_vec().into(),
        });
        ctx.conn.request(body).await?;
        save(ctx, message, upload)?;
    }
    let room = THUMBNAILS_MAX / upload.files.len();
    let mut source = prepare(ctx, Path::new(&upload.files[at].path), room).await?;
    let readable = Chat::load(&ctx.db, conversation)?.server_readable();
    // The server refuses these anyway; this saves sending them first.
    if readable
        && ctx
            .me()
            .is_some_and(|a| a.policy.check_file_name(&source.name).is_err())
    {
        return Err(Error::Invalid(
            "This org does not accept this type of file here.",
        ));
    }
    let count = chunks(source.size)?;
    let key = match readable {
        true => None,
        false => Some(FileKey::new()?),
    };
    let overhead = key
        .as_ref()
        .map_or(0, |_| u64::from(count) * CHUNK_OVERHEAD as u64);
    let create = protocol::CreateFile {
        conversation_id: conversation.0.to_vec().into(),
        size: source.size + overhead,
        chunks: count,
    };
    let created = reply!(
        ctx.conn
            .request(client_frame::Body::CreateFile(create))
            .await?,
        FileCreated
    )?;
    let file = Id::from_slice(&created.file_id).ok_or(Error::Protocol)?;
    upload.files[at].open = Some(file.0);
    save(ctx, message, upload)?;
    let mut ticket = created.ticket.to_vec();
    let mut hash = Sha256::new();
    let mut offset = 0;
    for index in 0..count {
        let mut chunk = vec![0; (source.size - offset).min(FILE_CHUNK as u64) as usize];
        source.bytes.read_exact(&mut chunk).await?;
        location::apply(&source.patches, offset, &mut chunk);
        offset += chunk.len() as u64;
        hash.update(&chunk);
        let body = match &key {
            Some(key) => key.seal(index, count, &chunk)?,
            None => chunk,
        };
        let (files, address) = url(ctx, file, index)?;
        let put = |http: &reqwest::Client| http.put(address.clone()).body(body.clone());
        with_ticket(ctx, file, TransferDirection::Up, &mut ticket, &files, put).await?;
        show((index + 1) as f32 / count as f32);
    }
    let finish = protocol::FinishFile {
        file_id: created.file_id.clone(),
    };
    ctx.conn
        .request(client_frame::Body::FinishFile(finish))
        .await?;
    Ok(protocol::Attachment {
        file_id: created.file_id,
        name: source.name,
        mime: source.mime.to_owned(),
        size: source.size,
        key: key
            .map(|k| k.as_bytes().to_vec())
            .unwrap_or_default()
            .into(),
        sha256: hash.finalize().to_vec().into(),
        width: source.picture.width,
        height: source.picture.height,
        thumbnail: source.picture.thumbnail.into(),
    })
}

/// Uploads what is not uploaded yet, then hands the message to the outbox.
async fn run(ctx: &Ctx, message: Id) -> Result<(), Error> {
    let Some(mut pending) = load(ctx, message)? else {
        return Ok(());
    };
    let mut attachments = Vec::with_capacity(pending.files.len());
    for at in 0..pending.files.len() {
        let attachment = match &pending.files[at].sent {
            Some(sent) => {
                protocol::Attachment::decode(sent.as_slice()).map_err(|_| Error::Protocol)?
            }
            None => {
                let attachment = upload(ctx, message, at, &mut pending).await?;
                pending.files[at].sent = Some(attachment.encode_to_vec());
                pending.files[at].open = None;
                save(ctx, message, &pending)?;
                attachment
            }
        };
        attachments.push(attachment);
    }
    let conversation = Id(pending.conversation);
    let content = said(ctx, &pending, attachments)?;
    ctx.db.remove(Table::Extra, &row(message))?;
    messages::post(ctx, conversation, message, content).await
}

pub(crate) struct Event {
    conversation: Id,
    message: Id,
    file: Id,
    transfer: Transfer,
}

pub(super) fn reduce(state: &mut AppState, account: AccountId, event: Event) {
    let file = reducer::account_mut(state, account)
        .and_then(|a| a.timelines.get_mut(&event.conversation))
        .map(Arc::make_mut)
        .and_then(|t| t.messages.iter_mut().find(|m| m.key == event.message))
        .and_then(|m| match &mut m.body {
            Body::Text { files, .. } => files.iter_mut().find(|f| f.id == event.file),
            _ => None,
        });
    if let Some(file) = file {
        file.transfer = event.transfer;
    }
}

/// Where an account's downloads go: beside its database, and removed with it.
pub(crate) fn folder(dir: &Path, account: AccountId) -> PathBuf {
    join::database(dir, account).with_extension("files")
}

/// Where a chunk is, and what takes it there.
fn url(ctx: &Ctx, file: Id, index: u32) -> Result<(net::Files, String), Error> {
    let (address, files) = ctx.conn.files()?;
    let url = format!(
        "{address}{FILES_PATH}/{:032x}/{index}",
        u128::from_be_bytes(file.0)
    );
    Ok((files, url))
}

/// Makes one request with the file's ticket. An empty `ticket`, or one that no longer holds (it ran out, or the
/// session it was made in ended), is replaced over the socket. The session's token never goes over HTTP.
async fn with_ticket(
    ctx: &Ctx,
    file: Id,
    direction: TransferDirection,
    ticket: &mut Vec<u8>,
    files: &net::Files,
    request: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
) -> Result<reqwest::Response, Error> {
    let send = |ticket: &[u8]| {
        let hex: String = ticket.iter().map(|byte| format!("{byte:02x}")).collect();
        let request = request(&files.http);
        files.send(request.header(reqwest::header::AUTHORIZATION, format!("Ticket {hex}")))
    };
    if !ticket.is_empty() {
        let response = send(ticket).await?;
        if response.status() != reqwest::StatusCode::UNAUTHORIZED {
            return accepted(response).await;
        }
    }
    let ask = protocol::TransferTicket {
        file_id: file.0.to_vec().into(),
        direction: direction as i32,
    };
    let answer = ctx
        .conn
        .request(client_frame::Body::TransferTicket(ask))
        .await?;
    *ticket = reply!(answer, Ticket)?.ticket.to_vec();
    accepted(send(ticket).await?).await
}

/// The server's refusal in its own words.
async fn accepted(response: reqwest::Response) -> Result<reqwest::Response, Error> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let code = match status {
        reqwest::StatusCode::NOT_FOUND => ErrorCode::NotFound,
        _ => ErrorCode::Unspecified,
    };
    let message = response.text().await.unwrap_or_default();
    Err(Error::Server(protocol::Error {
        code: code as i32,
        message,
        ..Default::default()
    }))
}

fn chunks(size: u64) -> Result<u32, Error> {
    u32::try_from(size.div_ceil(FILE_CHUNK as u64).max(1))
        .map_err(|_| Error::Invalid("This file is too large."))
}

/// Fetches the small files of a new message without being asked: not at the Private level, not for an account that
/// leaves no trace, and not while the org is waiting for a PIN.
pub(crate) fn auto_download(
    ctx: &Ctx,
    conversation: Id,
    message: Id,
    attachments: &[protocol::Attachment],
) {
    let Some(account) = ctx.me() else { return };
    let state = ctx.state();
    let held_back = state.privacy(&account) == Privacy::Private
        || account.session_only
        || state.needs_pin(&account);
    let most = account
        .policy
        .number(keys::FILES_AUTO_DOWNLOAD_MAX_BYTES)
        .cast_unsigned();
    if held_back || most == 0 || !account.policy.flag(keys::FILES_ENABLED) {
        return;
    }
    for file in attachments
        .iter()
        .filter(|a| a.size <= most)
        .filter_map(|a| Id::from_slice(&a.file_id))
    {
        let download = OrgAction::AutoDownload {
            conversation,
            message,
            file,
        };
        // Fails only when the engine is gone.
        let _ = ctx
            .emit
            .0
            .send(Input::Action(Action::Org(ctx.account, download)));
    }
}

/// Fetches, checks and keeps one file.
async fn download(ctx: &Ctx, conversation: Id, message: Id, file: Id) -> Result<(), Error> {
    let show = |transfer| {
        tell(
            ctx,
            FeatureEvent::Files(Event {
                conversation,
                message,
                file,
                transfer,
            }),
        )
    };
    let stored = ctx
        .db
        .read(Table::LocalFiles, &file.0)?
        .and_then(|p| String::from_utf8(p).ok());
    if let Some(path) = stored.map(PathBuf::from).filter(|path| path.exists()) {
        show(Transfer::Local(path));
        return Ok(());
    }
    let bytes = ctx
        .db
        .read(Table::Files, &file.0)?
        .ok_or(Error::Invalid("That file is gone."))?;
    let attachment = protocol::Attachment::decode(bytes.as_slice()).map_err(|_| Error::Protocol)?;

    // The sender chose the name: it must stay a plain file name on every system.
    let name: String = attachment
        .name
        .chars()
        .map(|c| {
            if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = match name.trim_matches(['.', ' ']) {
        "" => "file",
        name => name,
    };
    let into = folder(&ctx.dir, ctx.account).join(format!("{:032x}", u128::from_be_bytes(file.0)));
    let part = into.join(format!("{:016x}.part", u64::from_be_bytes(random()?)));
    show(Transfer::Running(0.0));
    let fetched = async {
        tokio::fs::create_dir_all(&into).await?;
        let mut target = tokio::fs::File::create(&part).await?;
        let key = match attachment.key.is_empty() {
            true => None,
            false => Some(FileKey::from_slice(&attachment.key)?),
        };
        let count = chunks(attachment.size)?;
        let mut hash = Sha256::new();
        let mut size = 0;
        let mut ticket = Vec::new();
        for index in 0..count {
            let (files, address) = url(ctx, file, index)?;
            let get = |http: &reqwest::Client| http.get(address.clone());
            let body = with_ticket(ctx, file, TransferDirection::Down, &mut ticket, &files, get)
                .await?
                .bytes()
                .await?;
            let chunk = match &key {
                Some(key) => key.open(index, count, &body)?,
                None => body.to_vec().into(),
            };
            hash.update(&chunk);
            size += chunk.len() as u64;
            target.write_all(&chunk).await?;
            show(Transfer::Running((index + 1) as f32 / count as f32));
        }
        if size != attachment.size || hash.finalize()[..] != attachment.sha256[..] {
            return Err(Error::Invalid("The file is not the one that was sent."));
        }
        target.flush().await?;
        // Nothing waits from here on, so the message can't be deleted between the look and the keeping.
        if ctx.db.read(Table::Files, &file.0)?.is_none() {
            return Err(Error::Invalid("That file is gone."));
        }
        let path = into.join(name);
        oniontato_schema::persist(|| std::fs::rename(&part, &path))?;
        ctx.db.write(
            Table::LocalFiles,
            &file.0,
            0,
            path.to_string_lossy().as_bytes(),
        )?;
        Ok(path)
    };
    match fetched.await {
        Ok(path) => {
            show(Transfer::Local(path));
            Ok(())
        }
        Err(error) => {
            // There may be nothing to remove.
            let _ = tokio::fs::remove_file(&part).await;
            if error.code() == Some(ErrorCode::NotFound) {
                show(Transfer::Expired);
                return Ok(());
            }
            show(Transfer::Failed(error.to_string()));
            Err(error)
        }
    }
}

/// Fetches in the background; `asked` is whether a failure is news to the person.
fn fetch(ctx: &Arc<Ctx>, conversation: Id, message: Id, file: Id, asked: bool) {
    let task = ctx.clone();
    ctx.transfers.start(file, async move {
        if let Err(error) = download(&task, conversation, message, file).await
            && asked
        {
            task.emit.problem(error);
        }
    });
}

pub(super) async fn handle(ctx: Arc<Ctx>, action: OrgAction) -> Result<(), Error> {
    match action {
        OrgAction::Download {
            conversation,
            message,
            file,
        } => {
            fetch(&ctx, conversation, message, file, true);
            Ok(())
        }
        OrgAction::AutoDownload {
            conversation,
            message,
            file,
        } => {
            fetch(&ctx, conversation, message, file, false);
            Ok(())
        }
        OrgAction::CancelUpload {
            conversation,
            message,
        } => cancel(&ctx, conversation, message),
        _ => Ok(()),
    }
}
