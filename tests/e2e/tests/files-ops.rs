//! Files, and what an org's and a server's settings do to them and to what the server keeps.

mod common;
#[path = "common/route.rs"]
mod route;

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{PATIENCE, Person, Server, deleted_but_held, in_account, readdressed};
use oniontato_admin_api::{
    Ack, BackupKey, BackupRow, MemberChange, MemberRow, PolicyValues, member_change,
};
use oniontato_client_core::{
    AccountId, Action, Id,
    action::OrgAction,
    state::{
        Body, Connection, ConversationKind, Delivery, LocalSettings, Membership, Message, Privacy,
        Transfer,
    },
};
use oniontato_policy::{MIB, Policy, Value, find, keys};
use oniontato_protocol::prost::Message as _;
use oniontato_protocol::{
    self as protocol, FILE_CHUNK, FILES_PATH, TransferDirection, server_frame,
};
use oniontato_server::{Session, backup, backup::Occupied, files, jobs, session, tickets};
use oniontato_tunnel::Options;
use reqwest::{Method, StatusCode, header};
use route::Route;

/// Ann, who owns the org, and ben, with a direct chat between them that both can read.
struct Pair {
    server: Server,
    ann: Person,
    a: AccountId,
    ben: Person,
    b: AccountId,
    direct: Id,
}

impl Pair {
    async fn new() -> Self {
        Self::on(Server::start().await, &[]).await
    }

    /// The settings are in place before anybody joins.
    async fn on(server: Server, settings: &[(&str, Value)]) -> Self {
        Self::reaching(server, settings, None).await
    }

    /// Both reach the server over `paths`, one each, where there are any.
    async fn reaching(
        server: Server,
        settings: &[(&str, Value)],
        paths: Option<&[Route; 2]>,
    ) -> Self {
        let via = |link: String, at: usize| match paths {
            Some(paths) => readdressed(&link, &format!("https://{}", paths[at].address)),
            None => link,
        };
        let owner = via(server.org("home").await, 0);
        set(&server, settings).await;
        let (ann, ben) = (Person::new("ann"), Person::new("ben"));
        let a = ann.join(owner).await;
        let b = ben.join(via(server.invite("home").await, 1)).await;
        let ben_id = ann.member(a, "ben").await;
        ann.act(a, OrgAction::OpenDirect(ben_id));
        let direct = ann
            .conversation(a, "the direct chat", |c| c.kind == ConversationKind::Direct)
            .await;
        ben.conversation(b, "ben's keys", |c| {
            c.id == direct && c.membership == Membership::Joined
        })
        .await;
        Self {
            server,
            ann,
            a,
            ben,
            b,
            direct,
        }
    }

    /// Changes the org's settings and waits until both apps know.
    async fn set(&self, settings: &[(&str, Value)]) {
        set(&self.server, settings).await;
        for (who, account) in [(&self.ann, self.a), (&self.ben, self.b)] {
            who.until("the settings", |s| {
                let policy = &in_account(s, account)?.policy;
                settings
                    .iter()
                    .all(|(key, value)| policy.get(key).as_ref() == Some(value))
                    .then_some(())
            })
            .await;
        }
    }

    /// A pair whose files go over QUIC: the paths show that they have, at both ends.
    async fn over_quic(server: Server) -> (Self, [Route; 2]) {
        const SIZE: usize = FILE_CHUNK;
        let listening = server.app.cfg.listen.parse().unwrap();
        let paths = [Route::to(listening).await, Route::to(listening).await];
        let pair = Self::reaching(server, &[], Some(&paths)).await;
        let folder = tempfile::tempdir().unwrap();
        let (path, _) = file(folder.path(), "warm.bin", SIZE);
        // The connection comes up beside the sign-in.
        tokio::time::timeout(PATIENCE, async {
            for attempt in 0.. {
                let before = carried(&paths);
                let text = format!("warm {attempt}");
                send(
                    &pair.ann,
                    pair.a,
                    pair.direct,
                    &text,
                    std::slice::from_ref(&path),
                );
                let found = message(&pair.ben, pair.b, pair.direct, &text, "there", |_| true).await;
                pair.ben.act(
                    pair.b,
                    OrgAction::Download {
                        conversation: pair.direct,
                        message: found.key,
                        file: files_of(&found)[0].id,
                    },
                );
                fetched(&pair.ben, pair.b, pair.direct, &text).await;
                let now = carried(&paths);
                if now
                    .iter()
                    .zip(before)
                    .all(|(now, before)| now - before > SIZE)
                {
                    return;
                }
            }
        })
        .await
        .expect("files go over QUIC");
        (pair, paths)
    }
}

async fn set(server: &Server, settings: &[(&str, Value)]) {
    if settings.is_empty() {
        return;
    }
    let values = settings
        .iter()
        .map(|(key, value)| ((*key).to_owned(), value.clone()))
        .collect();
    let body = PolicyValues {
        settings: Policy { values }.to_wire(),
    };
    let _: PolicyValues = server.admin(Method::PUT, "orgs/home/policy", body).await;
}

/// A file of `size` bytes that says what it is all the way through.
fn file(folder: &Path, name: &str, size: usize) -> (PathBuf, Vec<u8>) {
    let bytes: Vec<u8> = b"secret-contents "
        .iter()
        .copied()
        .cycle()
        .take(size)
        .collect();
    let path = folder.join(name);
    std::fs::write(&path, &bytes).unwrap();
    (path, bytes)
}

fn send(who: &Person, account: AccountId, conversation: Id, text: &str, files: &[PathBuf]) {
    who.act(
        account,
        OrgAction::Send {
            conversation,
            text: text.into(),
            reply_to: None,
            files: files.to_vec(),
        },
    );
}

fn files_of(message: &Message) -> &[oniontato_client_core::state::File] {
    match &message.body {
        oniontato_client_core::state::Body::Text { files, .. } => files,
        _ => &[],
    }
}

/// The message with this text, once `is` holds for it.
async fn message(
    who: &Person,
    account: AccountId,
    conversation: Id,
    text: &str,
    what: &str,
    is: impl Fn(&Message) -> bool,
) -> Message {
    who.reads(account, conversation, text).await;
    who.until(&format!("{text:?} {what}"), |s| {
        in_account(s, account)?
            .timelines
            .get(&conversation)?
            .messages
            .iter()
            .find(|m| {
                matches!(&m.body, oniontato_client_core::state::Body::Text { text: t, .. } if t == text)
                    && is(m)
            })
            .cloned()
    })
    .await
}

/// The message once all its files are on this device.
async fn fetched(who: &Person, account: AccountId, conversation: Id, text: &str) -> Vec<PathBuf> {
    let found = message(who, account, conversation, text, "downloaded", |m| {
        files_of(m)
            .iter()
            .all(|f| matches!(f.transfer, Transfer::Local(_)))
    })
    .await;
    files_of(&found)
        .iter()
        .filter_map(|f| match &f.transfer {
            Transfer::Local(path) => Some(path.clone()),
            _ => None,
        })
        .collect()
}

/// A session of `username`'s device made straight in the database, and its token.
async fn session_of(server: &Server, username: &str) -> (Session, String) {
    let token: String = (0..64).map(|_| fastrand_hex()).collect();
    let token_hash = session::hash_secret(&token);
    let now = server.app.now();
    let username = username.to_owned();
    let session = server
        .app
        .db
        .write(move |c| {
            c.execute(
                "INSERT INTO sessions (token_hash, device_id, created_at, expires_at, last_used_at)
                 SELECT ?1, d.id, ?2, ?2 + 86400000, ?2 FROM devices d JOIN users u ON u.id = d.user_id
                 WHERE u.username = ?3 LIMIT 1",
                rusqlite::params![token_hash, now, username],
            )?;
            Ok(c.query_row(
                "SELECT u.org_id, u.id, d.id, u.role FROM sessions s JOIN devices d ON d.id = s.device_id
                 JOIN users u ON u.id = d.user_id WHERE s.token_hash = ?1",
                [token_hash],
                |row| {
                    Ok(Session {
                        org: row.get(0)?,
                        user: row.get(1)?,
                        device: row.get(2)?,
                        role: protocol::Role::try_from(row.get::<_, i32>(3)?).unwrap(),
                        username: username.clone(),
                        token_hash,
                        grants: Vec::new(),
                    })
                },
            )?)
        })
        .await
        .unwrap();
    (session, token)
}

/// One random hex digit; std's hasher seeds are random enough for a test's tokens.
fn fastrand_hex() -> char {
    use std::hash::{BuildHasher, Hasher, RandomState};
    char::from_digit((RandomState::new().build_hasher().finish() % 16) as u32, 16).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Runs SQL on the server's database, to move it into a state.
async fn alter(server: &Server, sql: &str) {
    let sql = sql.to_owned();
    server
        .app
        .db
        .write(move |c| {
            c.execute_batch(&sql)?;
            Ok(())
        })
        .await
        .unwrap();
}

/// A new upload of `size` bytes, and the ticket that came with it.
async fn created(
    server: &Server,
    s: &Session,
    conversation: Id,
    size: usize,
) -> (Vec<u8>, Vec<u8>) {
    let request = protocol::CreateFile {
        conversation_id: conversation.0.to_vec().into(),
        size: size as u64,
        chunks: size.div_ceil(FILE_CHUNK) as u32,
    };
    match files::create_file(&server.app, s, request).await.unwrap() {
        server_frame::Body::FileCreated(made) => (made.file_id.to_vec(), made.ticket.to_vec()),
        other => panic!("{other:?}"),
    }
}

async fn ticket_for(
    server: &Server,
    s: &Session,
    file: &[u8],
    direction: TransferDirection,
) -> Result<Vec<u8>, String> {
    let request = protocol::TransferTicket {
        file_id: file.to_vec().into(),
        direction: direction as i32,
    };
    match files::transfer_ticket(&server.app, s, request).await {
        Ok(server_frame::Body::Ticket(made)) => Ok(made.ticket.to_vec()),
        Ok(other) => panic!("{other:?}"),
        Err(error) => Err(error.to_string()),
    }
}

/// One HTTP request for a chunk, showing `authorization`.
async fn http(
    server: &Server,
    method: Method,
    file: &[u8],
    index: u32,
    authorization: Option<&str>,
    body: &[u8],
) -> StatusCode {
    let url = format!(
        "http://{}{FILES_PATH}/{}/{index}",
        server.app.cfg.listen,
        hex(file)
    );
    let mut request = reqwest::Client::new()
        .request(method, url)
        .body(body.to_vec());
    if let Some(value) = authorization {
        request = request.header(header::AUTHORIZATION, value);
    }
    request.send().await.unwrap().status()
}

async fn put(server: &Server, file: &[u8], index: u32, ticket: &[u8]) -> StatusCode {
    let value = format!("Ticket {}", hex(ticket));
    http(server, Method::PUT, file, index, Some(&value), b"abcd").await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ticket_is_good_for_one_file_one_way_and_the_token_for_nothing() {
    let pair = Pair::new().await;
    let server = &pair.server;
    let (s, token) = session_of(server, "ann").await;
    let (file, up) = created(server, &s, pair.direct, 4).await;
    let (other, _) = created(server, &s, pair.direct, 4).await;

    let ticket = format!("Ticket {}", hex(&up));
    let (bearer, as_ticket) = (format!("Bearer {token}"), format!("Ticket {token}"));
    let bearer_ticket = format!("Bearer {}", hex(&up));
    // Name, method, file, authorization.
    for (name, method, on, authorization) in [
        ("nothing", Method::PUT, &file, None),
        ("the session token", Method::PUT, &file, Some(&bearer)),
        (
            "the token called a ticket",
            Method::PUT,
            &file,
            Some(&as_ticket),
        ),
        (
            "the ticket called a token",
            Method::PUT,
            &file,
            Some(&bearer_ticket),
        ),
        ("another file", Method::PUT, &other, Some(&ticket)),
        ("the other direction", Method::GET, &file, Some(&ticket)),
    ] {
        // With an upload a whole chunk, so that the answer has to reach a sender that is still sending.
        let chunk = vec![0; if method == Method::PUT { FILE_CHUNK } else { 0 }];
        let authorization = authorization.map(String::as_str);
        let status = http(server, method, on, 0, authorization, &chunk).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{name}");
    }
    assert_eq!(put(server, &file, 0, &up).await, StatusCode::NO_CONTENT);

    // Downloading waits until the upload is finished, and only its sender takes an upload up.
    let down = ticket_for(server, &s, &file, TransferDirection::Down).await;
    assert!(down.is_err(), "unfinished");
    let (ben, _) = session_of(server, "ben").await;
    assert!(
        ticket_for(server, &ben, &file, TransferDirection::Up)
            .await
            .is_err()
    );
    let finish = protocol::FinishFile {
        file_id: file.clone().into(),
    };
    files::finish_file(&server.app, &s, finish).await.unwrap();
    let down = ticket_for(server, &ben, &file, TransferDirection::Down)
        .await
        .unwrap();
    let value = format!("Ticket {}", hex(&down));
    for (method, status) in [(Method::PUT, 401), (Method::GET, 200)] {
        let got = http(server, method.clone(), &file, 0, Some(&value), b"abcd").await;
        assert_eq!(got.as_u16(), status, "a download ticket to {method}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ticket_dies_unused_and_with_its_session() {
    let pair = Pair::new().await;
    let server = &pair.server;
    let (s, _) = session_of(server, "ann").await;
    let (file, up) = created(server, &s, pair.direct, 4).await;

    // Every use starts its life over.
    for _ in 0..3 {
        server.app.advance_clock(tickets::LIFE_MS - 1000);
        assert_eq!(put(server, &file, 0, &up).await, StatusCode::NO_CONTENT);
    }
    server.app.advance_clock(tickets::LIFE_MS + 1);
    assert_eq!(put(server, &file, 0, &up).await, StatusCode::UNAUTHORIZED);

    // What happens to ann, and what her open upload hears. Each row starts with a fresh session.
    let ann = "(SELECT id FROM users WHERE username = 'ann')";
    let devices = format!("(SELECT id FROM devices WHERE user_id = {ann})");
    for (name, happens, undone, status) in [
        (
            "the session ends",
            format!("DELETE FROM sessions WHERE device_id IN {devices}"),
            String::new(),
            401,
        ),
        (
            "the session runs out",
            format!("UPDATE sessions SET expires_at = 1 WHERE device_id IN {devices}"),
            String::new(),
            401,
        ),
        (
            "the device is revoked",
            format!("UPDATE devices SET revoked_at = 1 WHERE user_id = {ann}"),
            format!("UPDATE devices SET revoked_at = NULL WHERE user_id = {ann}"),
            401,
        ),
        (
            "she is suspended",
            format!("UPDATE users SET suspended = 1 WHERE id = {ann}"),
            format!("UPDATE users SET suspended = 0 WHERE id = {ann}"),
            403,
        ),
        (
            "she is out of the conversation",
            format!(
                "CREATE TABLE gone AS SELECT * FROM conversation_members WHERE user_id = {ann};
                 DELETE FROM conversation_members WHERE user_id = {ann}"
            ),
            "INSERT INTO conversation_members SELECT * FROM gone; DROP TABLE gone".to_owned(),
            404,
        ),
        (
            "she is kicked",
            format!("UPDATE users SET removed_at = 1 WHERE id = {ann}"),
            String::new(),
            401,
        ),
    ] {
        let (s, _) = session_of(server, "ann").await;
        let (file, up) = created(server, &s, pair.direct, 4).await;
        assert_eq!(
            put(server, &file, 0, &up).await,
            StatusCode::NO_CONTENT,
            "{name}"
        );
        alter(server, &happens).await;
        assert_eq!(put(server, &file, 0, &up).await.as_u16(), status, "{name}");
        alter(server, &undone).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_is_taken_up_by_a_new_session_and_tickets_are_counted() {
    let pair = Pair::new().await;
    let server = &pair.server;
    let (first, _) = session_of(server, "ann").await;
    let (file, up) = created(server, &first, pair.direct, FILE_CHUNK + 4).await;
    let value = format!("Ticket {}", hex(&up));
    let chunk = vec![7; FILE_CHUNK];
    let status = http(server, Method::PUT, &file, 0, Some(&value), &chunk).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    alter(
        server,
        &format!(
            "DELETE FROM sessions WHERE token_hash = X'{}'",
            hex(&first.token_hash)
        ),
    )
    .await;
    assert_eq!(put(server, &file, 1, &up).await, StatusCode::UNAUTHORIZED);
    // After reconnecting: the same upload, a new ticket.
    let (second, _) = session_of(server, "ann").await;
    let again = ticket_for(server, &second, &file, TransferDirection::Up)
        .await
        .unwrap();
    assert_eq!(put(server, &file, 1, &again).await, StatusCode::NO_CONTENT);
    let finish = protocol::FinishFile {
        file_id: file.clone().into(),
    };
    files::finish_file(&server.app, &second, finish)
        .await
        .unwrap();

    // One session holds only so many at once: one more closes the one left alone longest.
    let mut held = Vec::new();
    for _ in 0..=tickets::MOST_PER_SESSION {
        server.app.advance_clock(1);
        held.push(
            ticket_for(server, &second, &file, TransferDirection::Down)
                .await
                .unwrap(),
        );
    }
    for (ticket, status) in [
        (&held[0], 401),
        (&held[1], 200),
        (held.last().unwrap(), 200),
    ] {
        let value = format!("Ticket {}", hex(ticket));
        let got = http(server, Method::GET, &file, 0, Some(&value), b"").await;
        assert_eq!(got.as_u16(), status);
    }
}

/// 1 MiB a second, so three chunks take three seconds.
const MIB_A_SECOND: i64 = 8 * 1024 * 1024;

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_transfer_outlives_its_ticket_and_keeps_to_the_speed_limit() {
    slow_transfer(&Pair::new().await, MIB_A_SECOND).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn over_quic_a_slow_transfer_keeps_to_the_same_rules() {
    held_over_quic(Server::start().await, MIB_A_SECOND).await;
}

/// The owner's cap on the whole server holds for QUIC's streams as for connections.
#[tokio::test(flavor = "multi_thread")]
async fn over_quic_the_servers_bandwidth_cap_holds() {
    let capped = Server::start_with(
        |config, _| config.0.bandwidth_bps = MIB_A_SECOND.cast_unsigned(),
        Options::default(),
    )
    .await;
    // No member's limit beside it.
    held_over_quic(capped, 0).await;
}

async fn held_over_quic(server: Server, speed: i64) {
    let (pair, paths) = Pair::over_quic(server).await;
    let before = carried(&paths);
    slow_transfer(&pair, speed).await;
    // The first chunk may go over TCP, where the connection was closed as unused meanwhile.
    let moved = carried(&paths).into_iter().zip(before);
    assert!(
        moved
            .map(|(now, before)| now - before)
            .all(|n| n > 2 * FILE_CHUNK)
    );
}

/// `speed` is what a member is held to, up and down.
async fn slow_transfer(pair: &Pair, speed: i64) {
    let speed = Value::Number(speed);
    pair.set(&[
        (keys::FILES_UPLOAD_SPEED_BPS, speed.clone()),
        (keys::FILES_DOWNLOAD_SPEED_BPS, speed),
        (keys::FILES_AUTO_DOWNLOAD_MAX_BYTES, Value::Number(0)),
    ])
    .await;
    let Pair {
        server,
        ann,
        a,
        ben,
        b,
        direct,
    } = pair;
    let (a, b, direct) = (*a, *b, *direct);
    let folder = tempfile::tempdir().unwrap();
    let size = 3 * FILE_CHUNK;
    let (path, bytes) = file(folder.path(), "big.bin", size);
    let least = Duration::from_millis(2500);
    let under_way = |m: &Message| {
        files_of(m)
            .iter()
            .any(|f| matches!(f.transfer, Transfer::Running(done) if done > 0.0 && done < 1.0))
    };

    let started = std::time::Instant::now();
    send(ann, a, direct, "slow", &[path]);
    message(ann, a, direct, "slow", "uploading", under_way).await;
    server.app.advance_clock(tickets::LIFE_MS + 1000);
    message(ann, a, direct, "slow", "sent", |m| {
        matches!(m.delivery, Delivery::Sent | Delivery::Read)
    })
    .await;
    assert!(started.elapsed() >= least, "up in {:?}", started.elapsed());

    let found = message(ben, b, direct, "slow", "there", |_| true).await;
    let started = std::time::Instant::now();
    ben.act(
        b,
        OrgAction::Download {
            conversation: direct,
            message: found.key,
            file: files_of(&found)[0].id,
        },
    );
    message(ben, b, direct, "slow", "downloading", under_way).await;
    server.app.advance_clock(tickets::LIFE_MS + 1000);
    let got = fetched(ben, b, direct, "slow").await;
    assert!(
        started.elapsed() >= least,
        "down in {:?}",
        started.elapsed()
    );
    assert!(std::fs::read(&got[0]).unwrap() == bytes);
}

/// What stands for the place a picture was taken.
const PLACE: &[u8] = b"+27.9881+086.9250/";

fn holds(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle)
}

/// Every byte of every file under `folder`.
fn all_bytes(folder: &Path) -> Vec<u8> {
    match std::fs::read_dir(folder) {
        Ok(entries) => entries
            .flatten()
            .flat_map(|entry| all_bytes(&entry.path()))
            .collect(),
        Err(_) => std::fs::read(folder).unwrap_or_default(),
    }
}

/// A JPEG of 600 by 300 whose EXIF says where it was taken.
fn photo(folder: &Path) -> (PathBuf, usize) {
    let mut jpeg = std::io::Cursor::new(Vec::new());
    let picture = image::RgbImage::from_fn(600, 300, |x, y| image::Rgb([x as u8, y as u8, 9]));
    picture
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
    let jpeg = jpeg.into_inner();
    // A directory that points at the GPS directory, which holds one text.
    let mut tiff = b"MM\0\x2a\0\0\0\x08\0\x01\x88\x25\0\x04\0\0\0\x01\0\0\0\x1a\0\0\0\0".to_vec();
    tiff.extend(b"\0\x01\0\x02\0\x02");
    tiff.extend((PLACE.len() as u32).to_be_bytes());
    tiff.extend(b"\0\0\0\x2c\0\0\0\0");
    tiff.extend(PLACE);
    let exif = [&b"Exif\0\0"[..], &tiff].concat();
    let segment = [
        &[0xff, 0xe1][..],
        &(exif.len() as u16 + 2).to_be_bytes(),
        &exif,
    ]
    .concat();
    let bytes = [&jpeg[..2], &segment, &jpeg[2..]].concat();
    let path = folder.join("holiday.jpg");
    std::fs::write(&path, &bytes).unwrap();
    (path, bytes.len())
}

#[tokio::test(flavor = "multi_thread")]
async fn files_arrive_whole_and_the_server_holds_only_ciphertext() {
    let pair = Pair::new().await;
    let folder = tempfile::tempdir().unwrap();
    let (picture, picture_size) = photo(folder.path());
    let (big, bytes) = file(folder.path(), "plan.bin", 2 * FILE_CHUNK + 100);
    send(&pair.ann, pair.a, pair.direct, "both", &[picture, big]);
    // Small files are fetched without being asked.
    let got = fetched(&pair.ben, pair.b, pair.direct, "both").await;
    assert!(std::fs::read(&got[1]).unwrap() == bytes);
    let arrived = std::fs::read(&got[0]).unwrap();
    assert_eq!(arrived.len(), picture_size);
    assert!(!holds(&arrived, PLACE), "the place went along");
    assert_eq!(image::load_from_memory(&arrived).unwrap().width(), 600);
    let found = message(&pair.ben, pair.b, pair.direct, "both", "there", |_| true).await;
    let shown = &files_of(&found)[0];
    assert_eq!((shown.width, shown.height), (600, 300));
    assert!(shown.thumbnail.is_some() && files_of(&found)[1].thumbnail.is_none());

    let stored = all_bytes(&pair.server.dir.path().join("blobs"));
    assert!(stored.len() > bytes.len());
    for needle in [&b"secret-"[..], PLACE, b"JFIF", b"Exif"] {
        assert!(!holds(&stored, needle), "stored in the clear");
    }
    for name in ["oniontato.db", "oniontato.db-wal"] {
        let database = std::fs::read(pair.server.dir.path().join(name)).unwrap();
        for needle in [&b"holiday"[..], b"plan.bin", b"secret-"] {
            assert!(!holds(&database, needle), "{name}");
        }
    }

    // Under a cap, a larger picture arrives smaller.
    pair.set(&[(keys::FILES_MEDIA_QUALITY, Value::Text("low".into()))])
        .await;
    let large = folder.path().join("large.png");
    image::RgbImage::from_fn(2000, 1000, |x, y| {
        image::Rgb([x as u8, y as u8, (x ^ y) as u8])
    })
    .save(&large)
    .unwrap();
    send(&pair.ann, pair.a, pair.direct, "capped", &[large]);
    let got = fetched(&pair.ben, pair.b, pair.direct, "capped").await;
    let smaller = image::open(&got[0]).unwrap();
    assert_eq!((smaller.width(), smaller.height()), (1280, 640));
}

/// A private channel of ann and ben that the server can read, or a group that it can't.
async fn conversation(pair: &Pair, name: &str, readable: bool) -> Id {
    let ben = pair.ann.member(pair.a, "ben").await;
    let kind = if readable {
        ConversationKind::Channel
    } else {
        ConversationKind::Group
    };
    pair.ann.act(
        pair.a,
        OrgAction::CreateConversation {
            kind,
            name: name.into(),
            topic: String::new(),
            private: true,
            announcement: false,
            server_readable: readable,
            members: vec![ben],
        },
    );
    let id = pair
        .ann
        .conversation(pair.a, name, |c| c.title == name)
        .await;
    pair.ben
        .conversation(pair.b, name, |c| {
            c.id == id && c.membership == Membership::Joined
        })
        .await;
    id
}

/// Why the message with this text failed.
async fn failure(who: &Person, account: AccountId, conversation: Id, text: &str) -> (Id, String) {
    let found = message(who, account, conversation, text, "failed", |m| {
        matches!(m.delivery, Delivery::Failed(_))
    })
    .await;
    let Delivery::Failed(why) = found.delivery else {
        unreachable!("it was just seen to have failed");
    };
    (found.key, why)
}

fn sent(m: &Message) -> bool {
    matches!(m.delivery, Delivery::Sent | Delivery::Read)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_readable_channel_keeps_files_in_the_clear_and_takes_only_allowed_types() {
    let pair = Pair::new().await;
    pair.set(&[(keys::SECURITY_READABLE_CHANNELS, Value::Flag(true))])
        .await;
    let open = conversation(&pair, "open", true).await;
    let folder = tempfile::tempdir().unwrap();
    let (picture, _) = photo(folder.path());
    let (text, bytes) = file(folder.path(), "notes.txt", 1000);
    send(
        &pair.ann,
        pair.a,
        open,
        "readable",
        &[picture, text.clone()],
    );
    let got = fetched(&pair.ben, pair.b, open, "readable").await;
    assert!(std::fs::read(&got[1]).unwrap() == bytes);
    let stored = all_bytes(&pair.server.dir.path().join("blobs"));
    assert!(holds(&stored, b"secret-contents"), "the org can read it");
    assert!(!holds(&stored, PLACE), "where it was taken still goes");

    // Setting, its value, the name of the file that is refused.
    for (key, list, name) in [
        (keys::FILES_BLOCKED_TYPES, "exe, .TXT", "no.txt"),
        (keys::FILES_ALLOWED_TYPES, "jpg,png", "no.pdf"),
    ] {
        pair.set(&[(key, Value::Text(list.into()))]).await;
        let (path, _) = file(folder.path(), name, 10);
        send(&pair.ann, pair.a, open, name, std::slice::from_ref(&path));
        let (_, why) = failure(&pair.ann, pair.a, open, name).await;
        assert!(why.contains("does not accept"), "{key}: {why}");
        // The server can't see what an encrypted conversation sends, and doesn't pretend to.
        let here = format!("{name} in private");
        send(&pair.ann, pair.a, pair.direct, &here, &[path]);
        message(&pair.ann, pair.a, pair.direct, &here, "sent", sent).await;
        pair.set(&[(key, Value::Text(String::new()))]).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_limit_refuses_in_plain_words_and_a_retry_goes_through_once_it_is_lifted() {
    let pair = Pair::new().await;
    let folder = tempfile::tempdir().unwrap();
    let (two, bytes) = file(folder.path(), "two.bin", 2 * MIB as usize);
    let small = Value::Number(MIB);
    // Setting, what it is set to, what the sender is told.
    for (key, value, told) in [
        (keys::FILES_ENABLED, Value::Flag(false), "turned off"),
        (keys::FILES_MAX_BYTES, small.clone(), "too large"),
        (
            keys::FILES_UPLOAD_PER_DAY_BYTES,
            small.clone(),
            "today's limit",
        ),
        (
            keys::FILES_STORAGE_PER_MEMBER_BYTES,
            small.clone(),
            "no room",
        ),
        (keys::FILES_STORAGE_PER_ORG_BYTES, small.clone(), "no room"),
    ] {
        pair.set(&[(key, value)]).await;
        send(
            &pair.ann,
            pair.a,
            pair.direct,
            key,
            std::slice::from_ref(&two),
        );
        let (failed, why) = failure(&pair.ann, pair.a, pair.direct, key).await;
        assert!(why.contains(told), "{key}: {why}");
        let default = find(key).unwrap().default.into();
        pair.set(&[(key, default)]).await;
        pair.ann.act(
            pair.a,
            OrgAction::Retry {
                conversation: pair.direct,
                message: failed,
            },
        );
        let got = fetched(&pair.ben, pair.b, pair.direct, key).await;
        assert!(std::fs::read(&got[0]).unwrap() == bytes, "{key}");
    }
}

/// Asks for the first file of a message and says what became of it.
async fn download(pair: &Pair, text: &str) -> Transfer {
    let found = message(&pair.ben, pair.b, pair.direct, text, "sent", |_| true).await;
    let before = files_of(&found)[0].transfer.clone();
    pair.ben.act(
        pair.b,
        OrgAction::Download {
            conversation: pair.direct,
            message: found.key,
            file: files_of(&found)[0].id,
        },
    );
    // What an earlier try ended with doesn't count.
    let done = |f: &oniontato_client_core::state::File| {
        f.transfer != before && !matches!(f.transfer, Transfer::Remote | Transfer::Running(_))
    };
    let found = message(&pair.ben, pair.b, pair.direct, text, "settled", |m| {
        files_of(m).first().is_some_and(done)
    })
    .await;
    files_of(&found)[0].transfer.clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_have_a_daily_limit_and_a_full_storage_can_drop_the_oldest() {
    let pair = Pair::new().await;
    pair.set(&[
        (keys::FILES_AUTO_DOWNLOAD_MAX_BYTES, Value::Number(0)),
        (keys::FILES_DOWNLOAD_PER_DAY_BYTES, Value::Number(MIB)),
        (keys::FILES_STORAGE_PER_MEMBER_BYTES, Value::Number(3 * MIB)),
        (keys::FILES_WHEN_FULL, Value::Text("delete_oldest".into())),
    ])
    .await;
    let folder = tempfile::tempdir().unwrap();
    let (two, _) = file(folder.path(), "two.bin", 2 * MIB as usize);
    send(
        &pair.ann,
        pair.a,
        pair.direct,
        "old",
        std::slice::from_ref(&two),
    );
    message(&pair.ann, pair.a, pair.direct, "old", "sent", sent).await;
    let refused = download(&pair, "old").await;
    assert!(
        matches!(&refused, Transfer::Failed(why) if why.contains("today's limit")),
        "{refused:?}"
    );
    let most = find(keys::FILES_DOWNLOAD_PER_DAY_BYTES).unwrap().default;
    pair.set(&[(keys::FILES_DOWNLOAD_PER_DAY_BYTES, most.into())])
        .await;

    // No room for a second one: the first makes way.
    send(&pair.ann, pair.a, pair.direct, "new", &[two]);
    message(&pair.ann, pair.a, pair.direct, "new", "sent", sent).await;
    assert_eq!(download(&pair, "old").await, Transfer::Expired);
    assert!(matches!(download(&pair, "new").await, Transfer::Local(_)));
}

#[tokio::test(flavor = "multi_thread")]
async fn uploads_at_the_same_time_cannot_share_the_same_room() {
    let pair = Pair::new().await;
    pair.set(&[(keys::FILES_STORAGE_PER_MEMBER_BYTES, Value::Number(MIB))])
        .await;
    let folder = tempfile::tempdir().unwrap();
    let (half, _) = file(folder.path(), "most.bin", 700 * 1024);
    let texts = ["one", "other"];
    for text in texts {
        send(
            &pair.ann,
            pair.a,
            pair.direct,
            text,
            std::slice::from_ref(&half),
        );
    }
    let mut outcomes = Vec::new();
    for text in texts {
        let found = message(&pair.ann, pair.a, pair.direct, text, "settled", |m| {
            !matches!(m.delivery, Delivery::Sending)
        })
        .await;
        outcomes.push(sent(&found));
    }
    outcomes.sort_unstable();
    assert_eq!(outcomes, [false, true]);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_taken_that_would_fill_the_disk() {
    let server = Server::start_with(|c, _| c.0.keep_disk_free = u64::MAX, Options::default()).await;
    let pair = Pair::on(server, &[]).await;
    let folder = tempfile::tempdir().unwrap();
    let (path, _) = file(folder.path(), "a.txt", 10);
    send(&pair.ann, pair.a, pair.direct, "full", &[path]);
    let (_, why) = failure(&pair.ann, pair.a, pair.direct, "full").await;
    assert!(why.contains("disk is almost full"), "{why}");
}

fn carried(paths: &[Route; 2]) -> [usize; 2] {
    paths
        .each_ref()
        .map(|path| path.carried.load(Ordering::SeqCst))
}

/// How many rows the server's database has for this query.
async fn count(server: &Server, sql: &str) -> i64 {
    let sql = sql.to_owned();
    server
        .app
        .db
        .read(move |c| Ok(c.query_row(&sql, [], |row| row.get(0))?))
        .await
        .unwrap()
}

/// Waits until the server's database answers `sql` with `wanted`.
async fn server_counts(server: &Server, sql: &str, wanted: i64) {
    tokio::time::timeout(PATIENCE, async {
        while count(server, sql).await != wanted {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{sql} never became {wanted}"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_can_be_cancelled_taken_up_again_or_dropped() {
    cancelled_uploads(&Pair::new().await).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn over_quic_an_upload_can_be_cancelled_just_the_same() {
    let (pair, paths) = Pair::over_quic(Server::start().await).await;
    let before = carried(&paths)[0];
    cancelled_uploads(&pair).await;
    // The retried upload, whole.
    assert!(carried(&paths)[0] - before > 4 * FILE_CHUNK);
}

async fn cancelled_uploads(pair: &Pair) {
    // 1 MiB a second: four chunks take four seconds.
    let slow = Value::Number(8 * 1024 * 1024);
    let unfinished = "SELECT count(*) FROM files WHERE ready = 0";
    let folder = tempfile::tempdir().unwrap();
    let (path, bytes) = file(folder.path(), "slow.bin", 4 * FILE_CHUNK);
    for text in ["again", "never"] {
        pair.set(&[(keys::FILES_UPLOAD_SPEED_BPS, slow.clone())])
            .await;
        send(
            &pair.ann,
            pair.a,
            pair.direct,
            text,
            std::slice::from_ref(&path),
        );
        // Once a part has gone, the app knows which file the server holds for it.
        let found = message(&pair.ann, pair.a, pair.direct, text, "part way", |m| {
            files_of(m)
                .iter()
                .any(|f| matches!(f.transfer, Transfer::Running(done) if done > 0.0))
        })
        .await;
        assert_eq!(count(&pair.server, unfinished).await, 1);
        let (conversation, message_key) = (pair.direct, found.key);
        pair.ann.act(
            pair.a,
            OrgAction::CancelUpload {
                conversation,
                message: message_key,
            },
        );
        let (_, why) = failure(&pair.ann, pair.a, pair.direct, text).await;
        assert!(why.contains("cancelled"), "{why}");
        server_counts(&pair.server, unfinished, 0).await;
        pair.set(&[(keys::FILES_UPLOAD_SPEED_BPS, Value::Number(0))])
            .await;
        let then = if text == "again" {
            OrgAction::Retry {
                conversation,
                message: message_key,
            }
        } else {
            OrgAction::Delete {
                conversation,
                message: message_key,
            }
        };
        pair.ann.act(pair.a, then);
        if text == "again" {
            let got = fetched(&pair.ben, pair.b, pair.direct, text).await;
            assert!(std::fs::read(&got[0]).unwrap() == bytes);
        } else {
            pair.ann
                .until("the message is gone", |s| {
                    let timeline = in_account(s, pair.a)?.timelines.get(&conversation)?;
                    (!timeline.messages.iter().any(|m| m.key == message_key)).then_some(())
                })
                .await;
        }
    }
}

/// How often a person has been told that a file is gone.
fn told_gone(state: &oniontato_client_core::AppState) -> usize {
    state
        .notices
        .iter()
        .filter(|n| n.text == "That file is gone.")
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_downloaded_copy_and_its_key_go_with_the_message_the_conversation_and_the_account() {
    let pair = Pair::new().await;
    pair.set(&[(keys::MESSAGES_DISAPPEAR_MIN_MS, Value::Number(1000))])
        .await;
    let folder = tempfile::tempdir().unwrap();
    let (path, _) = file(folder.path(), "keep.txt", 100);
    let (a, b) = (pair.a, pair.b);
    let ben_id = pair.ann.member(a, "ben").await;

    // A moderator takes ben's message away, and the copy the moderator's own app fetched goes with it.
    let group = conversation(&pair, "moderated", false).await;
    send(&pair.ben, b, group, "removed", std::slice::from_ref(&path));
    let copy = fetched(&pair.ann, a, group, "removed").await.remove(0);
    let found = message(&pair.ann, a, group, "removed", "there", |_| true).await;
    pair.ann.act(
        a,
        OrgAction::Remove {
            conversation: group,
            message: found.key,
        },
    );
    pair.ann
        .until("the moderator's copy is gone", |_| {
            (!copy.exists()).then_some(())
        })
        .await;

    for event in [
        "deleted by its sender",
        "expired",
        "ben left",
        "ben was taken out",
        "the conversation was deleted",
        // Last: nothing of the account is left afterwards.
        "ben signed out",
    ] {
        let group = conversation(&pair, event, false).await;
        if event == "expired" {
            pair.ann.act(
                a,
                OrgAction::UpdateConversation {
                    conversation: group,
                    name: None,
                    topic: None,
                    announcement: None,
                    disappear_after_ms: Some(3000),
                },
            );
            pair.ann
                .conversation(a, "the timer", |c| {
                    c.id == group && c.disappear_after_ms == 3000
                })
                .await;
        }
        send(&pair.ann, a, group, event, std::slice::from_ref(&path));
        let copy = fetched(&pair.ben, b, group, event).await.remove(0);
        assert!(copy.exists(), "{event}");
        let found = message(&pair.ben, b, group, event, "there", |_| true).await;
        let file_id = files_of(&found)[0].id;
        match event {
            "deleted by its sender" => {
                let mine = message(&pair.ann, a, group, event, "sent", sent).await;
                pair.ann.act(
                    a,
                    OrgAction::Delete {
                        conversation: group,
                        message: mine.key,
                    },
                );
            }
            // A recipient's time starts when the message is read.
            "expired" => pair.ben.act(b, OrgAction::MarkRead(group)),
            "ben left" => pair.ben.act(b, OrgAction::Leave(group)),
            "ben was taken out" => pair.ann.act(
                a,
                OrgAction::ChangeMembers {
                    conversation: group,
                    add: Vec::new(),
                    remove: vec![ben_id],
                },
            ),
            "the conversation was deleted" => pair.ann.act(a, OrgAction::DeleteConversation(group)),
            _ => pair.ben.act(b, OrgAction::SignOut),
        }
        if event == "ben signed out" {
            pair.ben
                .until(event, |s| s.accounts.is_empty().then_some(()))
                .await;
            assert!(!copy.exists(), "{event}");
            // The account's database held the key, and is gone with its downloads.
            let left: Vec<String> = std::fs::read_dir(pair.ben.dir())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| !name.starts_with("client.db"))
                .collect();
            assert_eq!(left, Vec::<String>::new(), "{event}");
            assert_eq!(
                deleted_but_held(pair.ben.dir()),
                Vec::<String>::new(),
                "{event}"
            );
            continue;
        }
        pair.ben
            .until(event, |s| {
                (!copy.exists() && {
                    let account = in_account(s, b)?;
                    account.timelines.get(&group).is_none_or(|timeline| {
                        !timeline
                            .messages
                            .iter()
                            .any(|m| m.key == found.key && !matches!(m.body, Body::Deleted))
                    })
                })
                .then_some(())
            })
            .await;
        // Without its key it can't be fetched again.
        let before = told_gone(&pair.ben.client.state());
        pair.ben.act(
            b,
            OrgAction::Download {
                conversation: group,
                message: found.key,
                file: file_id,
            },
        );
        pair.ben
            .until("no key left", |s| (told_gone(s) > before).then_some(()))
            .await;
        assert!(!copy.exists(), "{event}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn small_files_come_by_themselves_unless_the_person_or_the_org_says_otherwise() {
    let pair = Pair::new().await;
    pair.set(&[(keys::FILES_AUTO_DOWNLOAD_MAX_BYTES, Value::Number(MIB))])
        .await;
    let folder = tempfile::tempdir().unwrap();
    let (small, _) = file(folder.path(), "small.bin", 1000);
    let (big, _) = file(folder.path(), "big.bin", 2 * MIB as usize);
    send(
        &pair.ann,
        pair.a,
        pair.direct,
        "sizes",
        &[big, small.clone()],
    );
    let found = message(&pair.ben, pair.b, pair.direct, "sizes", "small one", |m| {
        matches!(files_of(m)[1].transfer, Transfer::Local(_))
    })
    .await;
    assert_eq!(files_of(&found)[0].transfer, Transfer::Remote);

    // Name, the person's privacy level, the org's limit.
    for (name, privacy, most) in [
        ("private", Privacy::Private, MIB),
        ("never", Privacy::Standard, 0),
    ] {
        pair.set(&[(keys::FILES_AUTO_DOWNLOAD_MAX_BYTES, Value::Number(most))])
            .await;
        pair.ben.client.send(Action::ChangeSettings(LocalSettings {
            privacy,
            ..pair.ben.client.state().settings.clone()
        }));
        pair.ben
            .until(name, |s| (s.settings.privacy == privacy).then_some(()))
            .await;
        send(
            &pair.ann,
            pair.a,
            pair.direct,
            name,
            std::slice::from_ref(&small),
        );
        // A fetch would have begun with the message; the next one shows that time has passed.
        let after = format!("{name}, after");
        pair.ann.say(pair.a, pair.direct, &after);
        pair.ben.reads(pair.b, pair.direct, &after).await;
        let found = message(&pair.ben, pair.b, pair.direct, name, "there", |_| true).await;
        assert_eq!(files_of(&found)[0].transfer, Transfer::Remote, "{name}");
    }
    assert!(matches!(download(&pair, "never").await, Transfer::Local(_)));

    // One that fails on its own shows it on the file and interrupts nobody.
    pair.set(&[
        (keys::FILES_AUTO_DOWNLOAD_MAX_BYTES, Value::Number(10 * MIB)),
        (keys::FILES_DOWNLOAD_PER_DAY_BYTES, Value::Number(MIB)),
    ])
    .await;
    let (big, _) = file(folder.path(), "more.bin", 2 * MIB as usize);
    send(&pair.ann, pair.a, pair.direct, "too much", &[big]);
    message(&pair.ben, pair.b, pair.direct, "too much", "failed", |m| {
        matches!(files_of(m)[0].transfer, Transfer::Failed(_))
    })
    .await;
    assert_eq!(pair.ben.client.state().notices.len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn each_kind_of_data_goes_when_its_retention_says() {
    let days = |n| Value::Number(n);
    let pair = Pair::on(
        Server::start().await,
        &[
            (keys::SECURITY_READABLE_CHANNELS, Value::Flag(true)),
            (keys::RETENTION_ACCESS_LOG, Value::Flag(true)),
            (keys::RETENTION_UNDELIVERED_DAYS, days(3)),
            (keys::RETENTION_ACCESS_LOG_DAYS, days(4)),
            (keys::RETENTION_AUDIT_LOG_DAYS, days(5)),
            (keys::RETENTION_READABLE_HISTORY_DAYS, days(40)),
            (keys::FILES_EXPIRE_DAYS, days(2)),
        ],
    )
    .await;
    let open = conversation(&pair, "open", true).await;
    let folder = tempfile::tempdir().unwrap();
    let (path, _) = file(folder.path(), "kept.txt", 100);
    send(&pair.ann, pair.a, open, "kept", &[path]);
    fetched(&pair.ben, pair.b, open, "kept").await;
    pair.server.invite("home").await;
    let (s, _) = session_of(&pair.server, "ann").await;
    created(&pair.server, &s, pair.direct, 10).await;

    let Pair {
        server,
        ann,
        a,
        ben,
        direct,
        ..
    } = pair;
    // Ben is away, so what ann writes waits for him.
    drop(ben);
    server_counts(&server, "SELECT count(*) > 0 FROM mailbox", 0).await;
    ann.say(a, direct, "for later");
    message(&ann, a, direct, "for later", "sent", sent).await;
    drop(ann);

    // What the server holds, and after how many hours it is gone.
    let kept = [
        ("the unfinished upload", "files WHERE ready = 0", 25),
        ("yesterday's counters", "file_usage", 25),
        ("sessions", "sessions", 25),
        ("files", "files WHERE ready = 1", 49),
        ("undelivered messages", "mailbox", 73),
        ("what was sent", "sent", 73),
        ("the access log", "access_log", 97),
        ("the audit log", "audit_log", 121),
        ("the unused invite", "invites", 169),
        ("readable history", "history", 961),
    ];
    let mut hours = 0;
    for now in [1, 25, 49, 73, 97, 121, 169, 961] {
        server.app.advance_clock((now - hours) * 3_600_000);
        hours = now;
        jobs::once(&server.app).await.unwrap();
        for (what, rows, gone_after) in kept {
            let left = count(&server, &format!("SELECT count(*) FROM {rows}")).await;
            assert_eq!(
                left == 0,
                hours >= gone_after,
                "{what} after {hours} h: {left}"
            );
        }
        if hours >= 49 {
            assert_eq!(
                all_bytes(&server.dir.path().join("blobs")),
                [0u8; 0],
                "chunks"
            );
        }
    }
}

async fn kick(server: &Server, username: &str) {
    let change = MemberChange {
        change: Some(member_change::Change::Moderate(
            protocol::ModerationAction::Kick as i32,
        )),
    };
    let path = format!("orgs/home/members/{username}");
    let _: MemberRow = server.admin(Method::POST, &path, change).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_who_left_is_erased_unless_the_org_keeps_their_data() {
    let pair = Pair::new().await;
    pair.set(&[
        (keys::SECURITY_READABLE_CHANNELS, Value::Flag(true)),
        (keys::RETENTION_ON_LEAVE, Value::Text("keep".into())),
    ])
    .await;
    let open = conversation(&pair, "open", true).await;
    let folder = tempfile::tempdir().unwrap();
    let (path, _) = file(folder.path(), "bens.txt", 100);
    send(&pair.ben, pair.b, open, "from ben", &[path]);
    message(&pair.ben, pair.b, open, "from ben", "sent", sent).await;
    kick(&pair.server, "ben").await;

    let data = [
        "files",
        "history",
        "users WHERE username = 'ben' AND display_name <> ''",
    ];
    for (on_leave, left) in [("keep", 1), ("erase", 0)] {
        set(
            &pair.server,
            &[(keys::RETENTION_ON_LEAVE, Value::Text(on_leave.into()))],
        )
        .await;
        jobs::once(&pair.server.app).await.unwrap();
        for rows in data {
            let sql = format!("SELECT count(*) FROM {rows}");
            assert_eq!(count(&pair.server, &sql).await, left, "{on_leave}: {rows}");
        }
    }
    // The name stays taken.
    let sql = "SELECT count(*) FROM users WHERE username = 'ben'";
    assert_eq!(count(&pair.server, sql).await, 1);

    // Last seen: kept, until the org says not to.
    let seen = "SELECT count(*) FROM users WHERE last_seen_at > 0";
    assert_eq!(count(&pair.server, seen).await, 1);
    set(
        &pair.server,
        &[(keys::RETENTION_LAST_SEEN, Value::Flag(false))],
    )
    .await;
    jobs::once(&pair.server.app).await.unwrap();
    let cat = Person::new("cat");
    cat.join(pair.server.invite("home").await).await;
    for table in ["users", "devices"] {
        let sql = format!("SELECT count(*) FROM {table} WHERE last_seen_at > 0");
        assert_eq!(count(&pair.server, &sql).await, 0, "{table}");
    }
}

/// Waits until the person is told something that holds `words`.
async fn told(who: &Person, words: &str) {
    who.until(words, |s| {
        s.notices
            .iter()
            .any(|n| n.text.contains(words))
            .then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn members_take_their_data_along_and_delete_their_account_if_the_org_lets_them() {
    let pair = Pair::new().await;
    // Members see how long the server keeps what no org setting governs: seven daily backups, and a day.
    for (who, account) in [(&pair.ann, pair.a), (&pair.ben, pair.b)] {
        who.until("what the server keeps", |s| {
            let keeps = in_account(s, account)?.keeps;
            (keeps.backup_hours == 168 && keeps.unfinished_upload_hours == 24).then_some(())
        })
        .await;
    }
    pair.set(&[
        (keys::SECURITY_READABLE_CHANNELS, Value::Flag(true)),
        (keys::MESSAGES_MAX_BYTES, Value::Number(256 * 1024)),
        (keys::RETENTION_MEMBER_EXPORT, Value::Flag(false)),
        (keys::RETENTION_MEMBER_DELETE, Value::Flag(false)),
    ])
    .await;
    let open = conversation(&pair, "open", true).await;
    // Far more than one frame holds.
    for n in 0..8 {
        let text = format!("{n} {}", "long ".repeat(40_000));
        pair.ben.say(pair.b, open, &text);
        message(&pair.ben, pair.b, open, &text, "sent", sent).await;
    }
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("account");
    pair.ben.act(pair.b, OrgAction::ExportAccount(path.clone()));
    told(&pair.ben, "turned off").await;
    pair.ben.act(pair.b, OrgAction::DeleteAccount);
    pair.ben
        .until("the second refusal", |s| {
            (s.notices.len() == 2).then_some(())
        })
        .await;
    assert_eq!(pair.ben.client.state().accounts.len(), 1);

    pair.set(&[
        (keys::RETENTION_MEMBER_EXPORT, Value::Flag(true)),
        (keys::RETENTION_MEMBER_DELETE, Value::Flag(true)),
    ])
    .await;
    pair.ben.act(pair.b, OrgAction::ExportAccount(path.clone()));
    told(&pair.ben, "was saved").await;
    let all = protocol::AccountData::decode(std::fs::read(path).unwrap().as_slice()).unwrap();
    assert_eq!((all.org.as_str(), all.username.as_str()), ("home", "ben"));
    assert_eq!(all.readable_messages.len(), 8);
    assert!(all.devices.len() == 1 && all.conversations.len() >= 2 && !all.more);

    pair.ann.act(pair.a, OrgAction::DeleteAccount);
    told(&pair.ann, "An org needs an owner").await;
    pair.ben.act(pair.b, OrgAction::DeleteAccount);
    pair.ben
        .until("the account is gone", |s| {
            s.accounts.is_empty().then_some(())
        })
        .await;
    assert_eq!(count(&pair.server, "SELECT count(*) FROM history").await, 0);
}

/// Ends the server as a restart would: nothing gets in, and who was connected is cut off.
async fn end(server: &mut Server) {
    server.stop().await;
    let org = server
        .app
        .db
        .read(|c| Ok(c.query_row("SELECT id FROM orgs", [], |row| row.get::<_, [u8; 16]>(0))?))
        .await
        .unwrap();
    server.app.registry.close_org(&org);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_taken_while_running_restores_into_a_new_folder_and_clients_carry_on() {
    let mut pair = Pair::new().await;
    pair.set(&[(keys::FILES_AUTO_DOWNLOAD_MAX_BYTES, Value::Number(0))])
        .await;
    let folder = tempfile::tempdir().unwrap();
    let (path, bytes) = file(folder.path(), "old.bin", FILE_CHUNK + 5);
    send(&pair.ann, pair.a, pair.direct, "before", &[path]);
    message(&pair.ben, pair.b, pair.direct, "before", "there", |_| true).await;
    let row: BackupRow = pair.server.admin(Method::POST, "backups", Ack {}).await;
    let key: BackupKey = pair.server.admin(Method::GET, "backup-key", Ack {}).await;
    let backup_file = pair.server.dir.path().join("backups").join(row.file);
    let sealed = std::fs::read(&backup_file).unwrap();
    assert!(!holds(&sealed, b"SQLite format"), "sealed");

    // What cannot be opened leaves nothing behind.
    let key = backup::read_key(&key.key).unwrap();
    let cut = folder.path().join("cut");
    std::fs::write(&cut, &sealed[..sealed.len() - 10]).unwrap();
    let mut changed = sealed.clone();
    changed[sealed.len() / 2] ^= 1;
    let touched = folder.path().join("touched");
    std::fs::write(&touched, changed).unwrap();
    let restored = tempfile::tempdir().unwrap();
    for (name, from, key) in [
        ("no key", &backup_file, None),
        ("a wrong key", &backup_file, Some([1; 32])),
        ("cut short", &cut, Some(key)),
        ("changed", &touched, Some(key)),
    ] {
        assert!(
            backup::restore(from, key, restored.path(), Occupied::Refuse).is_err(),
            "{name}"
        );
        assert_eq!(all_bytes(restored.path()), [0u8; 0], "{name}");
    }
    let mut plain = sealed.clone();
    plain[5] = 0;
    let swapped = folder.path().join("swapped");
    std::fs::write(&swapped, plain).unwrap();
    let refused =
        backup::restore(&swapped, Some(key), restored.path(), Occupied::Refuse).unwrap_err();
    assert!(refused.to_string().contains("not encrypted"), "{refused}");

    // The computer is replaced: same address, a new folder.
    let listen = pair.server.app.cfg.listen.clone();
    let port = listen.rsplit(':').next().unwrap().parse().unwrap();
    end(&mut pair.server).await;
    backup::restore(&backup_file, Some(key), restored.path(), Occupied::Refuse).unwrap();
    pair.server = Server::start_in(restored, port, |_, _| {}, Options::default()).await;
    server_counts(&pair.server, "SELECT count(*) > 0 FROM sessions", 1).await;
    for (who, account) in [(&pair.ann, pair.a), (&pair.ben, pair.b)] {
        who.act(account, OrgAction::Reconnect);
    }
    tokio::time::timeout(PATIENCE, async {
        while pair.server.app.registry.online_devices() < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("both are back");
    // The server knows them a moment before they have read its answer.
    for (who, account) in [(&pair.ann, pair.a), (&pair.ben, pair.b)] {
        who.until("online again", |s| {
            (in_account(s, account)?.connection == Connection::Online).then_some(())
        })
        .await;
    }

    let got = download(&pair, "before").await;
    let Transfer::Local(got) = got else {
        panic!("{got:?}");
    };
    assert!(std::fs::read(got).unwrap() == bytes);
    let served = "SELECT count(*) FROM file_usage WHERE kind = 'files.download_per_day_bytes'";
    assert_eq!(count(&pair.server, served).await, 1, "by the new server");
    pair.ann.say(pair.a, pair.direct, "after the restore");
    pair.ben
        .reads(pair.b, pair.direct, "after the restore")
        .await;
    pair.ben.say(pair.b, pair.direct, "and back");
    pair.ann.reads(pair.a, pair.direct, "and back").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_address_the_org_refuses_moves_no_file_with_a_ticket_it_holds() {
    let pair = Pair::new().await;
    let server = &pair.server;
    let (s, _) = session_of(server, "ann").await;
    let (file, up) = created(server, &s, pair.direct, 4).await;
    assert_eq!(put(server, &file, 0, &up).await, StatusCode::NO_CONTENT);
    let finish = protocol::FinishFile {
        file_id: file.clone().into(),
    };
    files::finish_file(&server.app, &s, finish).await.unwrap();
    // A file no message carries yet: its sender takes it down, and takes another up.
    let (next, up) = created(server, &s, pair.direct, 4).await;
    let down = ticket_for(server, &s, &file, TransferDirection::Down)
        .await
        .unwrap();

    let none = || Value::Text(String::new());
    for (name, blocked, allowed, refused) in [
        ("blocked", "127.0.0.0/8", "", Some(StatusCode::FORBIDDEN)),
        (
            "not among the allowed",
            "",
            "10.0.0.0/8",
            Some(StatusCode::FORBIDDEN),
        ),
        ("neither", "", "", None),
    ] {
        let value = |range: &str| match range {
            "" => none(),
            range => Value::Text(range.into()),
        };
        set(
            server,
            &[
                (keys::SECURITY_BLOCKED_IPS, value(blocked)),
                (keys::SECURITY_ALLOWED_IPS, value(allowed)),
            ],
        )
        .await;
        for (method, on, ticket, taken) in [
            (Method::PUT, &next, &up, StatusCode::NO_CONTENT),
            (Method::GET, &file, &down, StatusCode::OK),
        ] {
            let shown = format!("Ticket {}", hex(ticket));
            let body: &[u8] = if method == Method::PUT { b"abcd" } else { b"" };
            let status = http(server, method.clone(), on, 0, Some(&shown), body).await;
            assert_eq!(status, refused.unwrap_or(taken), "{name}: {method}");
        }
    }
}
