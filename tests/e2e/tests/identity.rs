mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chacha20poly1305::{KeyInit as _, XChaCha20Poly1305, XNonce, aead::Aead as _, aead::Payload};
use common::{PATIENCE, Person, Server, in_account};
use oniontato_client_core::{
    AccountId, Action, Id,
    action::OrgAction,
    state::{Body, ConversationKind, Join, Link, Membership, Transfer},
};
use oniontato_protocol::{Attachment, InviteLink, prost::Message as _};
use rusqlite::Connection;

/// What `common` gives every client to seal its storage with.
const STORAGE_KEY: [u8; 32] = [7; 32];

/// A direct chat between the two, made by the first.
async fn direct(a: (&Person, AccountId), b: (&Person, AccountId)) -> Id {
    let other = a.0.member(a.1, b.0.name).await;
    a.0.act(a.1, OrgAction::OpenDirect(other));
    let chat =
        a.0.conversation(a.1, "the direct chat", |c| {
            c.kind == ConversationKind::Direct
        })
        .await;
    b.0.conversation(b.1, "the other's keys", |c| {
        c.id == chat && c.membership == Membership::Joined
    })
    .await;
    chat
}

/// Waits for what no state change announces, such as a file.
async fn eventually(what: &str, holds: impl Fn() -> bool) {
    tokio::time::timeout(PATIENCE, async {
        while !holds() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect(what);
}

/// Links `new` to the account `old` is signed in to.
async fn link(old: (&Person, AccountId), new: &Person, invite: String) -> AccountId {
    new.client.send(Action::StartLink { invite });
    let code = new
        .until("the link code", |s| match &s.link {
            Link::Showing { code, .. } => Some(code.clone()),
            _ => None,
        })
        .await;
    old.0.client.send(Action::ReadLinkCode {
        account: old.1,
        code,
    });
    old.0
        .until("the question whether to link", |s| {
            matches!(s.link, Link::Confirm { .. }).then_some(())
        })
        .await;
    old.0.client.send(Action::ApproveLink);
    new.until("the linked account", |s| {
        s.accounts
            .iter()
            .find(|a| a.connection == oniontato_client_core::state::Connection::Online)
            .map(|a| a.id)
    })
    .await
}

/// Every file under `dir`, but for the folders of downloaded files.
fn files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .flat_map(|path| match path.is_dir() {
            true if path.extension().is_some_and(|e| e == "files") => Vec::new(),
            true => files(&path),
            false => vec![path],
        })
        .collect()
}

/// The same layout for the client's records and, inside them, the crypto core's: `nonce || ciphertext`.
fn unseal(aad: &[u8], sealed: &[u8]) -> Vec<u8> {
    let (nonce, msg) = sealed.split_at(24);
    XChaCha20Poly1305::new(&STORAGE_KEY.into())
        .decrypt(XNonce::from_slice(nonce), Payload { msg, aad })
        .unwrap()
}

/// The values of one table, opened as the client opens them.
fn table(db: &Connection, name: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut statement = db.prepare(&format!("SELECT k, v FROM {name}")).unwrap();
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, Vec<u8>>(1)?))
        })
        .unwrap();
    rows.map(|row| {
        let (key, sealed) = row.unwrap();
        let value = unseal(&[name.as_bytes(), &[0], &key].concat(), &sealed);
        (key, value)
    })
    .collect()
}

/// What an account's database holds that must never lie in the clear: its token, file keys, private keys and the
/// crypto core's records, which are private keys and group secrets.
fn secrets(database: &Path) -> Vec<(&'static str, Vec<u8>)> {
    let db = Connection::open(database).unwrap();
    let mut found = Vec::new();
    for (key, value) in table(&db, "meta") {
        if key == b"account" {
            let facts: serde_json::Value = serde_json::from_slice(&value).unwrap();
            let token = facts["token"].as_str().unwrap();
            assert!(!token.is_empty());
            found.push(("the session token", token.as_bytes().to_vec()));
        }
    }
    for (_, value) in table(&db, "files") {
        let key = Attachment::decode(value.as_slice()).unwrap().key;
        assert_eq!(key.len(), 32);
        found.push(("a file key", key.to_vec()));
    }
    for (key, sealed) in table(&db, "crypto") {
        let plain = unseal(&key, &sealed);
        // The account's and the device's records start with their private seed, field 1.
        if key == b"core/account" || key == b"core/device" {
            assert_eq!(plain[..2], [0x0a, 32]);
            found.push(("a private key", plain[2..34].to_vec()));
        }
        if plain.len() >= 24 {
            found.push(("a crypto record", plain));
        }
    }
    found
}

/// No needle is shorter: enough to tell where a longer comparison is worth making.
const PREFIX: usize = 8;

/// What to look for, by how it starts.
struct Needles<'a>(HashMap<&'a [u8], Vec<&'a (&'static str, Vec<u8>)>>);

impl<'a> Needles<'a> {
    fn new(secrets: &'a [(&'static str, Vec<u8>)]) -> Self {
        let mut by_start: HashMap<_, Vec<_>> = HashMap::new();
        for secret in secrets {
            by_start
                .entry(&secret.1[..PREFIX])
                .or_default()
                .push(secret);
        }
        Self(by_start)
    }

    /// What one of them `haystack` holds.
    fn find(&self, haystack: &[u8]) -> Option<&'static str> {
        haystack
            .windows(PREFIX)
            .enumerate()
            .find_map(|(at, start)| {
                let here = &haystack[at..];
                let found = self.0.get(start)?.iter().find(|(_, n)| here.starts_with(n));
                found.map(|(what, _)| *what)
            })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clients_folder_holds_nothing_readable_but_what_was_downloaded() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let (ann, ben) = (Person::new("annabell.q"), Person::new("benedict.q"));
    let a = ann.join(owner).await;
    let b = ben.join(server.invite("home").await).await;
    let chat = direct((&ann, a), (&ben, b)).await;

    let outbox = tempfile::tempdir().unwrap();
    let source = outbox.path().join("secret-name.bin");
    let content = b"secret-content".repeat(100);
    std::fs::write(&source, &content).unwrap();
    ann.say(a, chat, "secret-one");
    ann.act(
        a,
        OrgAction::Send {
            conversation: chat,
            text: "secret-with-a-file".into(),
            reply_to: None,
            files: vec![source],
        },
    );
    ben.reads(b, chat, "secret-one").await;
    let message = ben.reads(b, chat, "secret-with-a-file").await;
    let Body::Text { files: sent, .. } = &message.body else {
        panic!("{message:?}")
    };
    ben.act(
        b,
        OrgAction::Download {
            conversation: chat,
            message: message.key,
            file: sent[0].id,
        },
    );
    let downloaded = ben
        .until("the download", |s| {
            let timeline = in_account(s, b)?.timelines.get(&chat)?;
            timeline.messages.iter().find_map(|m| match &m.body {
                Body::Text { files, .. } => files.iter().find_map(|f| match &f.transfer {
                    Transfer::Local(path) => Some(path.clone()),
                    _ => None,
                }),
                _ => None,
            })
        })
        .await;
    assert_eq!(std::fs::read(&downloaded).unwrap(), content);
    ben.say(b, chat, "secret-two");
    ann.reads(a, chat, "secret-two").await;
    ann.act(
        a,
        OrgAction::SetDraft {
            conversation: chat,
            text: "secret-draft".into(),
        },
    );
    let second = Person::new("benedict.q");
    let s = link((&ben, b), &second, server.invite("home").await).await;
    second
        .conversation(s, "the chat on the new device", |c| {
            c.id == chat && c.membership == Membership::Joined
        })
        .await;
    ben.say(b, chat, "secret-three");
    second.reads(s, chat, "secret-three").await;

    let words = [
        "secret-one",
        "secret-two",
        "secret-three",
        "secret-with-a-file",
        "secret-draft",
        "secret-name",
        "secret-content",
        "annabell.q",
        "benedict.q",
    ];
    let folders = [&ann, &ben, &second].map(|person| person.dir.path().to_owned());
    // Read with the clients running, when the journals hold the newest writes.
    let running: Vec<(PathBuf, Vec<u8>)> = folders
        .iter()
        .flat_map(|dir| files(dir))
        .map(|path| {
            let bytes = std::fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect();
    for journal in ["-wal", "-shm"] {
        assert!(
            running
                .iter()
                .any(|(path, _)| path.to_string_lossy().ends_with(journal)),
            "no {journal} file was read"
        );
    }
    let mut secret = vec![("the storage key", STORAGE_KEY.to_vec())];
    secret.extend(words.map(|word| (word, word.as_bytes().to_vec())));
    for dir in &folders {
        for database in files(dir) {
            let name = database.file_name().unwrap().to_string_lossy().into_owned();
            if name.ends_with(".db") && name != "client.db" {
                secret.extend(secrets(&database));
            }
        }
    }
    assert!(secret.iter().any(|(what, _)| *what == "a file key"));

    // And again once every client has closed its databases.
    let dirs = [ann, ben, second].map(|person| person.dir);
    eventually("the clients close their databases", || {
        !dirs
            .iter()
            .flat_map(|dir| files(dir.path()))
            .any(|path| path.to_string_lossy().ends_with("-wal"))
    })
    .await;
    let needles = Needles::new(&secret);
    // The search does find what is there.
    assert_eq!(needles.find(&content), Some("secret-content"));
    let closed = dirs.iter().flat_map(|dir| files(dir.path())).map(|path| {
        let bytes = std::fs::read(&path).unwrap();
        (path, bytes)
    });
    for (path, bytes) in running.into_iter().chain(closed) {
        if let Some(what) = needles.find(&bytes) {
            panic!("{path:?} holds {what} in the clear");
        }
        assert!(
            !path.to_string_lossy().contains("secret-"),
            "{path:?} is named after what is in it"
        );
    }
}

/// A server that accepts and never says a word.
async fn silent_server() -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });
    (address, task)
}

/// The databases in a client's folder that belong to an account.
fn accounts(dir: &Path) -> usize {
    files(dir)
        .iter()
        .filter(|path| path.extension().is_some_and(|e| e == "db"))
        .filter(|path| path.file_name().is_some_and(|name| name != "client.db"))
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_join_that_is_not_finished_leaves_nothing_on_disk() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let ann = Person::new("annabell.q");
    ann.join(owner).await;
    let (address, task) = silent_server().await;
    let nowhere = InviteLink {
        addresses: vec![address],
        org: "home".into(),
        code: "code".into(),
        server_key: vec![1; 32].into(),
    };
    let nowhere = format!(
        "oniontato://join/{}",
        URL_SAFE_NO_PAD.encode(nowhere.encode_to_vec())
    );
    let ben = Person::new("annabell.q");
    let join = |link: String| {
        ben.client.send(Action::Join {
            link,
            username: ben.name.into(),
            display_name: ben.name.into(),
        });
    };
    // Cancelled while the server is silent: the database that was begun goes.
    join(nowhere);
    eventually("the database of the attempt", || {
        accounts(ben.dir.path()) == 1
    })
    .await;
    ben.client.send(Action::CancelJoin);
    eventually("nothing left of it", || accounts(ben.dir.path()) == 0).await;
    assert_eq!(ben.client.state().join, Join::Idle);
    task.abort();

    // A taken name, and an invite that isn't one.
    for link in [server.invite("home").await, "nonsense".into()] {
        join(link);
        ben.until("the refusal", |s| {
            matches!(s.join, Join::Failed { .. }).then_some(())
        })
        .await;
        assert_eq!(accounts(ben.dir.path()), 0);
        ben.client.send(Action::CancelJoin);
    }
}
