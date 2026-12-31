//! Files: encrypted chunk by chunk with a key of their own, moved over HTTP.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use oniontato_crypto::{CHUNK_OVERHEAD, FileKey};
use oniontato_policy::keys;
use oniontato_protocol::{
    self as protocol, ErrorCode, FILE_CHUNK, FILES_PATH, client_frame, prost::Message as _,
};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{FeatureEvent, tell};
use crate::{
    AccountId, Id,
    action::OrgAction,
    conversations::Chat,
    ctx::{Ctx, Error, random, reply},
    db::Table,
    join, reducer,
    state::{AppState, Body, Transfer},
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

const EXIF: &[u8] = b"Exif\0\0";
/// Bytes of one value of each TIFF field type.
const TIFF_SIZES: [usize; 13] = [0, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8];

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

fn url(ctx: &Ctx, file: Id, index: u32) -> Result<String, Error> {
    let address = ctx.conn.address();
    if address.is_empty() {
        return Err(Error::Offline);
    }
    Ok(format!(
        "{address}{FILES_PATH}/{:032x}/{index}",
        u128::from_be_bytes(file.0)
    ))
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

fn number(tiff: &[u8], at: usize, len: usize) -> Option<usize> {
    let mut bytes = tiff.get(at..at.checked_add(len)?)?.to_vec();
    if tiff.starts_with(b"II") {
        bytes.reverse();
    }
    Some(bytes.iter().fold(0, |n, byte| n << 8 | usize::from(*byte)))
}

/// Zeroes the GPS directory of an EXIF block, which keeps the orientation and everything else.
fn blank_gps(tiff: &mut [u8]) -> Option<()> {
    let first = number(tiff, 4, 4)?;
    for entry in (0..number(tiff, first, 2)?).map(|i| first + 2 + i * 12) {
        if number(tiff, entry, 2)? != 0x8825 {
            continue;
        }
        let gps = number(tiff, entry + 8, 4)?;
        for field in (0..number(tiff, gps, 2)?).map(|i| gps + 2 + i * 12) {
            let len = TIFF_SIZES
                .get(number(tiff, field + 2, 2)?)?
                .checked_mul(number(tiff, field + 4, 4)?)?;
            if len > 4 {
                let at = number(tiff, field + 8, 4)?;
                tiff.get_mut(at..at.checked_add(len)?)?.fill(0);
            }
            tiff.get_mut(field..field + 12)?.fill(0);
        }
        tiff.get_mut(gps..gps + 2)?.fill(0);
    }
    Some(())
}

/// Removes where a JPEG was taken, in place: the EXIF GPS directory, and XMP as a whole.
fn strip_location(jpeg: &mut [u8]) {
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return;
    }
    let mut at = 2;
    while let Some(&[0xFF, marker, high, low]) = jpeg.get(at..at + 4)
        && marker != 0xDA
    {
        let end = at + 2 + usize::from(u16::from_be_bytes([high, low]));
        let Some(segment) = jpeg.get_mut(at + 4..end) else {
            return;
        };
        if marker == 0xE1 {
            if segment.starts_with(EXIF) {
                // A directory that doesn't parse holds nothing a reader would find either.
                let _ = blank_gps(&mut segment[EXIF.len()..]);
            } else {
                segment.fill(b' ');
            }
        }
        at = end;
    }
}

/// Uploads one file and returns what the message carries: its name and, when end-to-end encrypted, its key.
pub(crate) async fn upload(
    ctx: &Ctx,
    conversation: Id,
    path: &Path,
) -> Result<protocol::Attachment, Error> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(Error::Invalid("That file has no name."))?;
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime = MIME
        .iter()
        .find(|(known, _)| *known == extension)
        .map_or("application/octet-stream", |(_, m)| m);
    let mut source = tokio::fs::File::open(path).await?;
    let size = source.metadata().await?.len();
    let count = chunks(size)?;
    let key = match Chat::load(&ctx.db, conversation)?.server_readable() {
        true => None,
        false => Some(FileKey::new()?),
    };
    let overhead = key
        .as_ref()
        .map_or(0, |_| u64::from(count) * CHUNK_OVERHEAD as u64);
    let create = protocol::CreateFile {
        conversation_id: conversation.0.to_vec().into(),
        size: size + overhead,
        chunks: count,
    };
    let created = reply!(
        ctx.conn
            .request(client_frame::Body::CreateFile(create))
            .await?,
        FileCreated
    )?;
    let file = Id::from_slice(&created.file_id).ok_or(Error::Protocol)?;
    let strip = ctx
        .me()
        .is_some_and(|a| a.policy.flag(keys::FILES_STRIP_LOCATION));
    let mut hash = Sha256::new();
    let mut left = size;
    for index in 0..count {
        let mut chunk = vec![0; left.min(FILE_CHUNK as u64) as usize];
        source.read_exact(&mut chunk).await?;
        left -= chunk.len() as u64;
        // A photo's metadata is at its start.
        if strip && index == 0 {
            strip_location(&mut chunk);
        }
        hash.update(&chunk);
        let body = match &key {
            Some(key) => key.seal(index, count, &chunk)?,
            None => chunk,
        };
        let put = ctx
            .http
            .put(url(ctx, file, index)?)
            .bearer_auth(ctx.conn.token())
            .body(body);
        accepted(put.send().await?).await?;
    }
    let finish = protocol::FinishFile {
        file_id: created.file_id.clone(),
    };
    ctx.conn
        .request(client_frame::Body::FinishFile(finish))
        .await?;
    Ok(protocol::Attachment {
        file_id: created.file_id,
        name: name.to_owned(),
        mime: (*mime).to_owned(),
        size,
        key: key
            .map(|k| k.as_bytes().to_vec())
            .unwrap_or_default()
            .into(),
        sha256: hash.finalize().to_vec().into(),
        ..Default::default()
    })
}

pub(super) async fn handle(ctx: Arc<Ctx>, action: OrgAction) -> Result<(), Error> {
    let OrgAction::Download {
        conversation,
        message,
        file,
    } = action
    else {
        return Ok(());
    };
    let show = |transfer| {
        tell(
            &ctx,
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
        for index in 0..count {
            let get = ctx
                .http
                .get(url(&ctx, file, index)?)
                .bearer_auth(ctx.conn.token());
            let body = accepted(get.send().await?).await?.bytes().await?;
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
        let path = into.join(name);
        tokio::fs::rename(&part, &path).await?;
        Ok(path)
    };
    match fetched.await {
        Ok(path) => {
            ctx.db.write(
                Table::LocalFiles,
                &file.0,
                0,
                path.to_string_lossy().as_bytes(),
            )?;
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
