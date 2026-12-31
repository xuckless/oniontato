//! Files, and what an org's and a server's settings do to them and to what the server keeps.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{Person, Server, in_account};
use oniontato_admin_api::PolicyValues;
use oniontato_client_core::{
    AccountId, Id,
    action::OrgAction,
    state::{ConversationKind, Delivery, Membership, Message, Transfer},
};
use oniontato_policy::{Policy, Value, keys};
use oniontato_protocol::{
    self as protocol, FILE_CHUNK, FILES_PATH, TransferDirection, server_frame,
};
use oniontato_server::{Session, files, session, tickets};
use reqwest::{Method, StatusCode, header};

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
        let owner = server.org("home").await;
        set(&server, settings).await;
        let (ann, ben) = (Person::new("ann"), Person::new("ben"));
        let a = ann.join(owner).await;
        let b = ben.join(server.invite("home").await).await;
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
        // A whole chunk, so that the answer has to reach a sender that is still sending.
        let chunk = vec![0; FILE_CHUNK];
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

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_transfer_outlives_its_ticket_and_keeps_to_the_speed_limit() {
    // 1 MiB a second, so three chunks take three seconds.
    let speed = Value::Number(8 * 1024 * 1024);
    let pair = Pair::new().await;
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
    } = &pair;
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
