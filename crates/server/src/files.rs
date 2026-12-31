//! Files: made and finished over the socket, their bytes moved over HTTP, one file on disk for each chunk.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use oniontato_policy::{DAY_MS, Policy, keys};
use oniontato_protocol::prost::Message as _;
use oniontato_protocol::{
    self as protocol, ErrorCode, FILE_CHUNK, FILES_PATH, TransferDirection, content, server_frame,
};
use rusqlite::{Connection, OptionalExtension, params};

use tokio::io::AsyncWriteExt as _;

use crate::app::{App, hex, random, unhex};
use crate::conversations::{id16, joined, member_for};
use crate::session::{self, Session};
use crate::{Error, Reply, policy};

/// A stored chunk: the plaintext chunk plus what encryption adds.
const CHUNK_MAX: usize = FILE_CHUNK + 1024;

#[derive(Clone, Copy)]
enum Upload {
    Uploading,
    Ready,
}

#[derive(Clone, Copy)]
enum Step {
    Put,
    Finish,
    Get,
}

impl Upload {
    /// Every transition of a file. Deleting one removes its row from any state.
    fn on(self, step: Step) -> Result<Self, Error> {
        use Upload::{Ready, Uploading};
        match (self, step) {
            (Uploading, Step::Put) => Ok(Uploading),
            (Uploading | Ready, Step::Finish) | (Ready, Step::Get) => Ok(Ready),
            (Ready, Step::Put) => Err(Error::conflict("This file is already complete.")),
            (Uploading, Step::Get) => Err(missing()),
        }
    }
}

fn missing() -> Error {
    Error::not_found("There is no such file.")
}

struct File {
    state: Upload,
    conversation: [u8; 16],
    user: [u8; 16],
    size: i64,
    chunks: u32,
}

/// The file, for a member of its conversation.
fn find(c: &Connection, id: [u8; 16], user: [u8; 16], now: i64) -> Result<File, Error> {
    let file = c
        .query_row(
            "SELECT ready, conversation_id, user_id, size, chunks FROM files WHERE id = ?1 AND expires_at > ?2",
            params![id, now],
            |row| {
                Ok(File {
                    state: if row.get(0)? { Upload::Ready } else { Upload::Uploading },
                    conversation: row.get(1)?,
                    user: row.get(2)?,
                    size: row.get(3)?,
                    chunks: row.get(4)?,
                })
            },
        )
        .optional()?
        .ok_or_else(missing)?;
    joined(c, file.conversation, user).map_err(|_| missing())?;
    Ok(file)
}

/// Bytes reserved by the org's files, or by one member's.
pub(crate) fn storage_used(
    c: &Connection,
    org: [u8; 16],
    user: Option<[u8; 16]>,
) -> Result<u64, Error> {
    let used: i64 = c.query_row(
        "SELECT coalesce(sum(size), 0) FROM files WHERE org_id = ?1 AND (?2 IS NULL OR user_id = ?2)",
        params![org, user],
        |row| row.get(0),
    )?;
    Ok(used.cast_unsigned())
}

/// Counts bytes against the daily allowance that the setting `key` names.
fn spend(
    c: &Connection,
    policy: &Policy,
    key: &str,
    user: [u8; 16],
    bytes: i64,
    now: i64,
) -> Result<(), Error> {
    let total: i64 = c.query_row(
        "INSERT INTO file_usage (user_id, day, kind, bytes) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (user_id, day, kind) DO UPDATE SET bytes = bytes + excluded.bytes RETURNING bytes",
        params![user, now / DAY_MS, key, bytes],
        |row| row.get(0),
    )?;
    if total > policy.number(key) {
        return Err(Error::policy(key, "You have reached today's limit."));
    }
    Ok(())
}

/// Makes room within the member's and the org's storage, by deleting the oldest files if the org says so.
fn make_room(
    c: &Connection,
    policy: &Policy,
    org: [u8; 16],
    user: [u8; 16],
    size: i64,
) -> Result<(), Error> {
    let limits = [
        (keys::FILES_STORAGE_PER_MEMBER_BYTES, Some(user)),
        (keys::FILES_STORAGE_PER_ORG_BYTES, None),
    ];
    for (key, owner) in limits {
        let most = policy.number(key).cast_unsigned();
        while storage_used(c, org, owner)?.saturating_add(size.cast_unsigned()) > most {
            let deleted = policy.text(keys::FILES_WHEN_FULL) == "delete_oldest"
                && c.execute(
                    "DELETE FROM files WHERE id = (SELECT id FROM files WHERE org_id = ?1 AND ready = 1
                     AND (?2 IS NULL OR user_id = ?2) ORDER BY created_at, id LIMIT 1)",
                    params![org, owner],
                )? > 0;
            if !deleted {
                return Err(Error::quota("There is no room for this file."));
            }
        }
    }
    Ok(())
}

/// Refuses a message in a server-readable channel whose files the org doesn't accept, judged by their names. What an
/// end-to-end encrypted message carries the server never sees.
pub(crate) fn check_types(policy: &Policy, plaintext: &[u8]) -> Result<(), Error> {
    let Some(content::Body::Text(text)) = protocol::Content::decode(plaintext)?.body else {
        return Ok(());
    };
    for attachment in text.attachments {
        policy.check_file_name(&attachment.name).map_err(|key| {
            Error::policy(key, "This org does not accept this type of file here.")
        })?;
    }
    Ok(())
}

/// Refuses a file that would leave less disk free than the owner wants kept. Unfinished uploads still have to
/// arrive, so their missing parts count as taken.
fn disk_room(c: &Connection, app: &App, size: u64) -> Result<(), Error> {
    let awaited: i64 = c.query_row(
        "SELECT coalesce(sum(size - (SELECT coalesce(sum(size), 0) FROM file_chunks WHERE file_id = id)), 0)
         FROM files WHERE ready = 0",
        [],
        |row| row.get(0),
    )?;
    let free = fs2::available_space(&app.blobs)?;
    if free.saturating_sub(awaited.cast_unsigned().saturating_add(size)) < app.cfg.keep_disk_free {
        return Err(Error::quota(
            "The server's disk is almost full. Ask its owner to free some space.",
        ));
    }
    Ok(())
}

pub async fn create_file(app: &Arc<App>, s: &Session, req: protocol::CreateFile) -> Reply {
    policy::require_on(app, s.org, keys::FILES_ENABLED).await?;
    app.rate("uploads", &s.user, app.limits.rates.uploads)?;
    let conversation = id16(&req.conversation_id)?;
    let policy = policy::of(app, s.org).await?;
    let chunk = FILE_CHUNK as u64;
    let chunks = u64::from(req.chunks);
    if chunks == 0
        || chunks > req.size / chunk + 1
        || req.size > chunks.saturating_mul(CHUNK_MAX as u64)
    {
        return Err(Error::bad_request(
            "The size and the number of chunks do not fit.",
        ));
    }
    // The setting is about the file itself; what encryption adds comes on top.
    let most = policy.number(keys::FILES_MAX_BYTES).cast_unsigned();
    if req.size > most.saturating_add(chunks * (CHUNK_MAX - FILE_CHUNK) as u64) {
        return Err(Error::policy(
            keys::FILES_MAX_BYTES,
            "This file is too large.",
        ));
    }
    let size = i64::try_from(req.size).map_err(|_| Error::too_large("This file is too large."))?;
    let id: [u8; 16] = random()?;
    let now = app.now();
    let expires_at = policy
        .limit(keys::FILES_EXPIRE_DAYS)
        .map_or(i64::MAX, |days| {
            now.saturating_add(
                i64::try_from(days)
                    .unwrap_or(i64::MAX)
                    .saturating_mul(DAY_MS),
            )
        });
    let (org, user, role) = (s.org, s.user, s.role);
    let ticket = app
        .tickets
        .open(s.token_hash, id, TransferDirection::Up, now)?;
    let server = app.clone();
    app.db
        .write(move |c| {
            if !joined(c, conversation, user)?.may_post(user, role) {
                return Err(Error::forbidden("Only moderators may post here."));
            }
            if policy.is_new(role, member_for(c, user, now)?) {
                return Err(Error::policy(
                    keys::MODERATION_NEW_MEMBER_LIMITS_HOURS,
                    "New members can't post files yet.",
                ));
            }
            spend(c, &policy, keys::FILES_UPLOAD_PER_DAY_BYTES, user, size, now)?;
            make_room(c, &policy, org, user, size)?;
            disk_room(c, &server, size.cast_unsigned())?;
            c.execute(
                "INSERT INTO files (id, org_id, conversation_id, user_id, size, chunks, created_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![id, org, conversation, user, size, req.chunks, now, expires_at],
            )?;
            Ok(())
        })
        .await?;
    Ok(server_frame::Body::FileCreated(protocol::FileCreated {
        file_id: id.to_vec().into(),
        expires_at,
        ticket: ticket.into(),
    }))
}

/// A ticket to move an existing file one way: to fetch it, or to take up an upload.
pub async fn transfer_ticket(app: &Arc<App>, s: &Session, req: protocol::TransferTicket) -> Reply {
    policy::require_on(app, s.org, keys::FILES_ENABLED).await?;
    let id = id16(&req.file_id)?;
    let direction = req.direction();
    let step = match direction {
        TransferDirection::Up => Step::Put,
        TransferDirection::Down => Step::Get,
        TransferDirection::Unspecified => {
            return Err(Error::bad_request("A file is moved up or down."));
        }
    };
    let (user, now) = (s.user, app.now());
    app.db
        .read(move |c| {
            let file = find(c, id, user, now)?;
            if matches!(step, Step::Put) && file.user != user {
                return Err(missing());
            }
            file.state.on(step)?;
            Ok(())
        })
        .await?;
    let ticket = app.tickets.open(s.token_hash, id, direction, now)?;
    Ok(server_frame::Body::Ticket(protocol::Ticket {
        ticket: ticket.into(),
    }))
}

pub async fn finish_file(app: &Arc<App>, s: &Session, req: protocol::FinishFile) -> Reply {
    let id = id16(&req.file_id)?;
    let (user, now) = (s.user, app.now());
    app.db
        .write(move |c| {
            let file = find(c, id, user, now)?;
            if file.user != user {
                return Err(missing());
            }
            let ready = matches!(file.state.on(Step::Finish)?, Upload::Ready);
            let (count, size): (u32, i64) = c.query_row(
                "SELECT count(*), coalesce(sum(size), 0) FROM file_chunks WHERE file_id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            if count != file.chunks || size != file.size {
                return Err(Error::conflict("Not every part of the file has arrived."));
            }
            c.execute(
                "UPDATE files SET ready = ?2 WHERE id = ?1",
                params![id, ready],
            )?;
            Ok(())
        })
        .await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

/// Drops a file its sender will not use: an upload given up, or one whose completion it never heard of and repeats.
/// An unfinished one gives back what it took of the day's allowance.
pub async fn abandon_file(app: &Arc<App>, s: &Session, req: protocol::AbandonFile) -> Reply {
    let id = id16(&req.file_id)?;
    let user = s.user;
    app.db
        .write(move |c| {
            let taken: Option<(i64, i64, bool)> = c
                .query_row(
                    "DELETE FROM files WHERE id = ?1 AND user_id = ?2 RETURNING size, created_at, ready",
                    params![id, user],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            // A finished file was moved in full, so what it cost the day stays spent.
            if let Some((size, created_at, false)) = taken {
                c.execute(
                    "UPDATE file_usage SET bytes = max(bytes - ?4, 0) WHERE user_id = ?1 AND day = ?2 AND kind = ?3",
                    params![user, created_at / DAY_MS, keys::FILES_UPLOAD_PER_DAY_BYTES, size],
                )?;
            }
            Ok(())
        })
        .await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

/// Removes the chunks of files that no longer have a row.
pub(crate) async fn sweep(app: &App) -> Result<(), Error> {
    // Listed before the rows are read: a file made meanwhile has no folder yet.
    let mut folders = Vec::new();
    let mut entries = tokio::fs::read_dir(&app.blobs).await?;
    while let Some(entry) = entries.next_entry().await? {
        if let Some(id) = entry.file_name().to_str().and_then(unhex::<16>) {
            folders.push((id, entry.path()));
        }
    }
    let kept: HashSet<[u8; 16]> = app
        .db
        .read(|c| {
            Ok(c.prepare("SELECT id FROM files")?
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?)
        })
        .await?;
    for (id, folder) in folders {
        if !kept.contains(&id) {
            tokio::fs::remove_dir_all(folder).await?;
        }
    }
    Ok(())
}

pub fn routes() -> Router<Arc<App>> {
    Router::new().route(
        &format!("{FILES_PATH}/{{file}}/{{index}}"),
        get(download).put(upload),
    )
}

const STATUS: [(ErrorCode, StatusCode); 10] = [
    (ErrorCode::BadRequest, StatusCode::BAD_REQUEST),
    (ErrorCode::Unauthenticated, StatusCode::UNAUTHORIZED),
    (ErrorCode::Expired, StatusCode::UNAUTHORIZED),
    (ErrorCode::Forbidden, StatusCode::FORBIDDEN),
    (ErrorCode::Policy, StatusCode::FORBIDDEN),
    (ErrorCode::NotFound, StatusCode::NOT_FOUND),
    (ErrorCode::Conflict, StatusCode::CONFLICT),
    (ErrorCode::TooLarge, StatusCode::PAYLOAD_TOO_LARGE),
    (ErrorCode::RateLimited, StatusCode::TOO_MANY_REQUESTS),
    (ErrorCode::Quota, StatusCode::INSUFFICIENT_STORAGE),
];

struct Failed(Error);

impl From<Error> for Failed {
    fn from(error: Error) -> Self {
        Self(error)
    }
}

impl IntoResponse for Failed {
    fn into_response(self) -> Response {
        let code = self.0.code();
        if !matches!(self.0, Error::Api { .. }) {
            log::error!("{}", self.0);
        }
        let status = STATUS
            .iter()
            .find(|(known, _)| *known == code)
            .map_or(StatusCode::INTERNAL_SERVER_ERROR, |(_, s)| *s);
        (status, self.0.to_wire().message).into_response()
    }
}

/// Who sends an HTTP request and from where, and which file it is about. Only a ticket is taken here, never a session's token, and
/// the session it was made in must still stand.
async fn caller(
    app: &App,
    peer: SocketAddr,
    headers: &HeaderMap,
    file: &str,
    direction: TransferDirection,
) -> Result<(Session, [u8; 16]), Error> {
    let id = unhex(file).ok_or_else(missing)?;
    let session = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok()?.strip_prefix("Ticket "))
        .and_then(unhex::<32>)
        .and_then(|ticket| app.tickets.admit(&ticket, id, direction, app.now()))
        .ok_or_else(|| Error::unauthenticated("Ask for a new ticket."))?;
    let s = session::current(app, session, peer.ip(), true).await?;
    app.rate("requests", &s.user, app.limits.rates.requests)?;
    policy::require_on(app, s.org, keys::FILES_ENABLED).await?;
    Ok((s, id))
}

async fn upload(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((file, index)): Path<(String, u32)>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, Failed> {
    let (s, id) = match caller(&app, peer, &headers, &file, TransferDirection::Up).await {
        Ok(caller) => caller,
        Err(error) => {
            // Answering a sender that is still sending breaks the connection before it can read why.
            let _ = to_bytes(body, CHUNK_MAX).await;
            return Err(error.into());
        }
    };
    let _moving = app.stats.files.chunk(id);
    let (user, now) = (s.user, app.now());
    let too_large = || Error::too_large("This part does not fit the file.");
    let announced = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok()?.parse().ok())
        .unwrap_or(CHUNK_MAX);
    if announced > CHUNK_MAX {
        return Err(too_large().into());
    }
    // Waiting before the body is read slows the sender down, not only the answer.
    let speed = keys::FILES_UPLOAD_SPEED_BPS;
    let bps = policy::of(&app, s.org).await?.number(speed).cast_unsigned();
    app.pacer.wait(user, speed, announced, bps).await;
    let body = to_bytes(body, CHUNK_MAX).await.map_err(|_| too_large())?;
    let size = i64::try_from(body.len()).map_err(Error::internal)?;
    // Whether this member may still write this chunk; asked before the bytes are stored and again when recorded.
    let check = move |c: &Connection| {
        let file = find(c, id, user, now)?;
        if file.user != user {
            return Err(missing());
        }
        file.state.on(Step::Put)?;
        let others: i64 = c.query_row(
            "SELECT coalesce(sum(size), 0) FROM file_chunks WHERE file_id = ?1 AND idx <> ?2",
            params![id, index],
            |row| row.get(0),
        )?;
        if index >= file.chunks || others.saturating_add(size) > file.size {
            return Err(Error::too_large("This part does not fit the file."));
        }
        Ok(())
    };
    app.db.read(check).await?;
    let folder = app.blobs.join(hex(&id));
    let partial = folder.join(format!("{index}.{}", hex(&random::<8>()?)));
    tokio::fs::create_dir_all(&folder)
        .await
        .map_err(Error::from)?;
    // On the disk before the database says it is: a power cut must not leave an empty part behind a kept row.
    let written = async {
        let mut file = tokio::fs::File::create(&partial).await?;
        file.write_all(&body).await?;
        file.sync_all().await
    };
    written.await.map_err(Error::from)?;
    // Put in place within the transaction: a file finished meanwhile keeps the parts it was finished with.
    let (from, to) = (partial.clone(), folder.join(index.to_string()));
    let recorded = app
        .db
        .write(move |c| {
            check(c)?;
            c.execute(
                "INSERT OR REPLACE INTO file_chunks (file_id, idx, size) VALUES (?1, ?2, ?3)",
                params![id, index, size],
            )?;
            std::fs::rename(from, to)?;
            #[cfg(unix)]
            std::fs::File::open(folder)?.sync_all()?;
            Ok(())
        })
        .await;
    if let Err(error) = recorded {
        // It may be gone already, with the file.
        let _ = tokio::fs::remove_file(partial).await;
        return Err(error.into());
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn download(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((file, index)): Path<(String, u32)>,
    headers: HeaderMap,
) -> Result<Response, Failed> {
    let (s, id) = caller(&app, peer, &headers, &file, TransferDirection::Down).await?;
    let _moving = app.stats.files.chunk(id);
    let policy = policy::of(&app, s.org).await?;
    let (user, now) = (s.user, app.now());
    let speed = keys::FILES_DOWNLOAD_SPEED_BPS;
    let bps = policy.number(speed).cast_unsigned();
    app.db
        .write(move |c| {
            find(c, id, user, now)?.state.on(Step::Get)?;
            let size: i64 = c
                .query_row(
                    "SELECT size FROM file_chunks WHERE file_id = ?1 AND idx = ?2",
                    params![id, index],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(missing)?;
            spend(
                c,
                &policy,
                keys::FILES_DOWNLOAD_PER_DAY_BYTES,
                user,
                size,
                now,
            )
        })
        .await?;
    let bytes = tokio::fs::read(app.blobs.join(hex(&id)).join(index.to_string()))
        .await
        .map_err(Error::from)?;
    app.pacer.wait(user, speed, bytes.len(), bps).await;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response())
}
