mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chacha20poly1305::{KeyInit as _, XChaCha20Poly1305, XNonce, aead::Aead as _, aead::Payload};
use common::{PATIENCE, Person, Server, in_account};
use oniontato_admin_api::Members;
use oniontato_client_core::{
    AccountId, Action, AppState, Id,
    action::{OrgAction, Picture},
    state::{
        Body, Connection, ConversationKind, Join, Link, Lock, Membership, OrgPage, Role, Transfer,
    },
};
use oniontato_policy::{Value, keys};
use oniontato_protocol::{Ack, Attachment, InviteLink, prost::Message as _};
use rusqlite::Connection as Sqlite;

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
    // Both: the other side can be welcomed before this one has heard that its own commit was taken.
    for who in [a, b] {
        who.0
            .conversation(who.1, "both sides' keys", |c| {
                c.id == chat && c.membership == Membership::Joined
            })
            .await;
    }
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
    new.client.send(Action::StartLink {
        invite,
        session_only: false,
    });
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
fn table(db: &Sqlite, name: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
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
    let db = Sqlite::open(database).unwrap();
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
        // The account's and the device's records start with their private seeds, field 1: Ed25519's, then ML-DSA's.
        if key == b"core/account" || key == b"core/device" {
            assert_eq!(plain[..2], [0x0a, 64]);
            let seeds = plain[2..66].chunks(32);
            found.extend(seeds.map(|seed| ("a private key", seed.to_vec())));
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
        directory: None,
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
            rules: String::new(),
            session_only: false,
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
        ben.until("the refusal", |s| match &s.join {
            Join::Failed { .. } => Some(()),
            Join::Preview { problem, .. } => problem.as_ref().map(|_| ()),
            _ => None,
        })
        .await;
        assert_eq!(accounts(ben.dir.path()), 0);
        ben.client.send(Action::CancelJoin);
    }
}

/// Sets the org's settings as one of its admins and waits until they hold.
async fn set(admin: (&Person, AccountId), settings: &[(&str, Value)]) {
    let changes = settings
        .iter()
        .map(|(key, value)| ((*key).to_owned(), value.clone()))
        .collect();
    admin.0.act(admin.1, OrgAction::ChangePolicy(changes));
    admin
        .0
        .until("the new settings", |s| {
            let policy = &in_account(s, admin.1)?.policy;
            settings
                .iter()
                .all(|(key, value)| policy.get(key).as_ref() == Some(value))
                .then_some(())
        })
        .await;
}

fn text(value: &str) -> Value {
    Value::Text(value.into())
}

/// The first account in this state.
async fn connected(who: &Person, what: &str, is: impl Fn(&Connection) -> bool) -> AccountId {
    who.until(what, |s| {
        s.accounts.iter().find(|a| is(&a.connection)).map(|a| a.id)
    })
    .await
}

fn enter(who: &Person, link: &str, rules: &str) {
    who.client.send(Action::Join {
        link: link.into(),
        username: who.name.into(),
        display_name: who.name.into(),
        rules: rules.into(),
        session_only: false,
    });
}

/// Why the form came back, once it has.
async fn refusal(who: &Person) -> String {
    let problem = who
        .until("the form with the refusal", |s| match &s.join {
            Join::Preview { problem, .. } => problem.clone(),
            Join::Failed { message } => Some(message.clone()),
            _ => None,
        })
        .await;
    who.client.send(Action::CancelJoin);
    who.until("the form closed", |s| (s.join == Join::Idle).then_some(()))
        .await;
    problem
}

/// The link the org hands out without an invite.
async fn shared_link(who: (&Person, AccountId)) -> String {
    who.0.act(who.1, OrgAction::ForgetInviteLink);
    who.0.act(who.1, OrgAction::ShareLink);
    who.0
        .until("the shared link", |s| {
            in_account(s, who.1)?.new_invite_link.clone()
        })
        .await
}

/// The same invite with an address nobody listens on tried first.
fn dead_first(link: &str) -> String {
    let code = link.strip_prefix("oniontato://join/").unwrap();
    let mut invite = InviteLink::decode(URL_SAFE_NO_PAD.decode(code).unwrap().as_slice()).unwrap();
    invite.addresses.insert(0, "http://127.0.0.1:1".into());
    format!(
        "oniontato://join/{}",
        URL_SAFE_NO_PAD.encode(invite.encode_to_vec())
    )
}

/// The id of the request by this name, as an admin sees it.
async fn request(admin: (&Person, AccountId), username: &str) -> Id {
    admin
        .0
        .until("the join request", |s: &AppState| {
            in_account(s, admin.1)?
                .join_requests
                .iter()
                .find(|r| r.username == username)
                .map(|r| r.id)
        })
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn every_way_into_an_org() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let ann = Person::new("annabell.q");
    let a = ann.join(dead_first(&owner)).await;
    let admin = (&ann, a);
    let link = shared_link(admin).await;

    // Invite only: a link without an invite opens nothing.
    let ben = Person::new("benedict.q");
    enter(&ben, &link, "");
    let why = refusal(&ben).await;
    assert!(why.contains("invite"), "{why}");

    // Approval, with rules and a greeting.
    set(
        admin,
        &[
            (keys::JOINING_MODE, text("approval")),
            (keys::JOINING_RULES, text("Be kind.")),
            (keys::JOINING_WELCOME_MESSAGE, text("Come in.")),
        ],
    )
    .await;
    ben.client.send(Action::OpenInvite { link: link.clone() });
    let seen = ben
        .until("the preview", |s| match &s.join {
            Join::Preview {
                rules,
                welcome,
                waits,
                problem: None,
                ..
            } => Some((rules.clone(), welcome.clone(), *waits)),
            _ => None,
        })
        .await;
    assert_eq!(seen, ("Be kind.".into(), "Come in.".into(), true));
    enter(&ben, &link, "");
    let why = refusal(&ben).await;
    assert!(why.contains("rules"), "{why}");

    for (name, accepted) in [("benedict.q", true), ("cassandra.q", false)] {
        let who = Person::new(name);
        enter(&who, &link, "Be kind.");
        let account = connected(&who, "waiting", |c| *c == Connection::Waiting).await;
        // A restart finds it still waiting.
        let Person { client, dir, .. } = who;
        drop(client);
        let who = Person {
            away: None,
            client: Person::client(dir.path()),
            dir,
            name,
        };
        connected(&who, "waiting again", |c| *c == Connection::Waiting).await;
        let asked = request(admin, name).await;
        ann.act(
            a,
            OrgAction::AnswerJoinRequest {
                request: asked,
                accept: accepted,
            },
        );
        ann.until("the request answered", |s| {
            let requests = &in_account(s, a)?.join_requests;
            requests.iter().all(|r| r.id != asked).then_some(())
        })
        .await;
        if accepted {
            connected(&who, "let in", |c| *c == Connection::Online).await;
            // In the channel with the rest, with its keys.
            let general = who
                .conversation(account, "general", |c| {
                    c.title == "general" && c.membership == Membership::Joined
                })
                .await;
            who.say(account, general, "hello from the newcomer");
            ann.reads(a, general, "hello from the newcomer").await;
        } else {
            connected(&who, "turned away", |c| {
                matches!(c, Connection::Refused { .. })
            })
            .await;
        }
    }

    // Open: the same link lets anyone in at once, by any address that answers.
    set(
        admin,
        &[
            (keys::JOINING_MODE, text("open")),
            (keys::JOINING_RULES, text("")),
        ],
    )
    .await;
    let dan = Person::new("dandelion.q");
    enter(&dan, &dead_first(&link), "");
    connected(&dan, "in", |c| *c == Connection::Online).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_older_than_the_org_takes_is_told_so() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let ann = Person::new("annabell.q");
    let a = ann.join(owner).await;
    let admin = (&ann, a);
    // This app says its version once the org asks for one.
    set(admin, &[(keys::SECURITY_MIN_CLIENT_VERSION, text("0.1.0"))]).await;
    let ben = Person::new("benedict.q");
    let b = ben.join(server.invite("home").await).await;

    let settings = [(keys::SECURITY_MIN_CLIENT_VERSION.to_owned(), text("99.0.0"))];
    ann.act(a, OrgAction::ChangePolicy(settings.into()));
    ben.until("the new minimum", |s| {
        let policy = &in_account(s, b)?.policy;
        (policy.text(keys::SECURITY_MIN_CLIENT_VERSION) == "99.0.0").then_some(())
    })
    .await;
    ben.act(b, OrgAction::Reconnect);
    let why = ben
        .until("refused", |s| match &in_account(s, b)?.connection {
            Connection::Refused { message } => Some(message.clone()),
            _ => None,
        })
        .await;
    assert!(why.contains("99.0.0"), "{why}");
    let cat = Person::new("cassandra.q");
    enter(&cat, &server.invite("home").await, "");
    let why = refusal(&cat).await;
    assert!(why.contains("99.0.0"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_device_waits_for_approval_where_the_org_asks_it() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let (ann, ben) = (Person::new("annabell.q"), Person::new("benedict.q"));
    let a = ann.join(owner).await;
    let b = ben.join(server.invite("home").await).await;
    let admin = (&ann, a);
    set(
        admin,
        &[(keys::SECURITY_DEVICE_APPROVAL, Value::Flag(true))],
    )
    .await;
    let chat = direct((&ann, a), (&ben, b)).await;

    for accepted in [false, true] {
        let second = Person::new("benedict.q");
        let invite = dead_first(&server.invite("home").await);
        second.client.send(Action::StartLink {
            invite,
            session_only: false,
        });
        let code = second
            .until("the link code", |s| match &s.link {
                Link::Showing { code, .. } => Some(code.clone()),
                _ => None,
            })
            .await;
        ben.client.send(Action::ReadLinkCode { account: b, code });
        ben.until("the question whether to link", |s| {
            matches!(s.link, Link::Confirm { .. }).then_some(())
        })
        .await;
        ben.client.send(Action::ApproveLink);
        let s = connected(&second, "waiting", |c| *c == Connection::Waiting).await;
        ben.act(
            b,
            OrgAction::Open(oniontato_client_core::state::OrgPage::Devices),
        );
        ben.until("the pending device", |s| {
            let devices = &in_account(s, b)?.devices;
            devices.iter().any(|d| d.pending).then_some(())
        })
        .await;
        let asked = request(admin, "benedict.q").await;
        ann.act(
            a,
            OrgAction::AnswerJoinRequest {
                request: asked,
                accept: accepted,
            },
        );
        ann.until("the request answered", |s| {
            let requests = &in_account(s, a)?.join_requests;
            requests.is_empty().then_some(())
        })
        .await;
        if accepted {
            second
                .conversation(s, "the chat", |c| {
                    c.id == chat && c.membership == Membership::Joined
                })
                .await;
            ann.say(a, chat, "for both of your devices");
            second.reads(s, chat, "for both of your devices").await;
        } else {
            connected(&second, "turned away", |c| {
                matches!(c, Connection::Refused { .. })
            })
            .await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_taken_back_leaves_the_name_free() {
    let server = Server::start().await;
    let ann = Person::new("annabell.q");
    let a = ann.join(server.org("home").await).await;
    let admin = (&ann, a);
    set(admin, &[(keys::JOINING_MODE, text("approval"))]).await;
    let link = shared_link(admin).await;

    for _ in 0..2 {
        let ben = Person::new("benedict.q");
        enter(&ben, &link, "");
        let b = connected(&ben, "waiting", |c| *c == Connection::Waiting).await;
        request(admin, "benedict.q").await;
        ben.act(b, OrgAction::WithdrawRequest);
        ben.until("the org forgotten", |s| s.accounts.is_empty().then_some(()))
            .await;
        ann.until("the request gone", |s| {
            let requests = &in_account(s, a)?.join_requests;
            requests.is_empty().then_some(())
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn roles_guests_and_the_orgs_looks_reach_everyone() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let (ann, ben) = (Person::new("annabell.q"), Person::new("benedict.q"));
    let a = ann.join(owner).await;
    let b = ben.join(server.invite("home").await).await;
    let admin = (&ann, a);
    let ben_id = ann.member(a, "benedict.q").await;

    // A role of the org's own.
    set(admin, &[(keys::CHANNELS_CUSTOM_ROLES, Value::Flag(true))]).await;
    ann.act(
        a,
        OrgAction::SaveCustomRole {
            role: None,
            name: "Host".into(),
            base: Role::Member,
            grants: vec![keys::JOINING_WHO_MAY_INVITE.into()],
        },
    );
    let host = ben
        .until("the role", |s| {
            let role = in_account(s, b)?.custom_roles.first()?;
            (role.name == "Host" && role.base == Role::Member).then_some(role.id)
        })
        .await;
    ann.act(
        a,
        OrgAction::SetCustomRole {
            member: ben_id,
            role: host,
        },
    );
    ben.until("holding it", |s| {
        let me = in_account(s, b)?.members.get(&ben_id)?;
        (me.custom_role == Some(host)).then_some(())
    })
    .await;
    ben.act(
        b,
        OrgAction::CreateInvite {
            ttl_hours: None,
            uses: None,
            role: None,
        },
    );
    ben.until("an invite of their own", |s| {
        in_account(s, b)?.new_invite_link.clone()
    })
    .await;
    ann.act(a, OrgAction::DeleteCustomRole(host));
    ben.until("the role gone", |s| {
        let account = in_account(s, b)?;
        let me = account.members.get(&ben_id)?;
        (account.custom_roles.is_empty() && me.custom_role.is_none()).then_some(())
    })
    .await;

    // Guests: where allowed, and with an end.
    set(admin, &[(keys::JOINING_GUESTS_ALLOWED, Value::Flag(true))]).await;
    ann.act(
        a,
        OrgAction::CreateInvite {
            ttl_hours: None,
            uses: None,
            role: Some(Role::Guest),
        },
    );
    let invite = ann
        .until("the guest's invite", |s| {
            in_account(s, a)?.new_invite_link.clone()
        })
        .await;
    let gus = Person::new("gustav.q");
    gus.join(invite).await;
    ann.until("the guest with their time", |s| {
        let members = &in_account(s, a)?.members;
        members
            .values()
            .any(|m| m.role == Role::Guest && m.leaves_at.is_some())
            .then_some(())
    })
    .await;

    // Name, icon and banner.
    let (icon, banner) = (b"\x89PNG-icon".to_vec(), b"\x89PNG-banner".to_vec());
    ann.act(
        a,
        OrgAction::SetOrgPicture {
            picture: Picture::Icon,
            image: icon.clone(),
        },
    );
    ann.act(
        a,
        OrgAction::SetOrgPicture {
            picture: Picture::Banner,
            image: banner.clone(),
        },
    );
    set(admin, &[(keys::ORG_NAME, text("Potato Farm"))]).await;
    ben.until("the org's looks", |s| {
        let account = in_account(s, b)?;
        (account.org_name == "Potato Farm"
            && account.org_icon.as_deref() == Some(icon.as_slice())
            && account.org_banner.as_deref() == Some(banner.as_slice()))
        .then_some(())
    })
    .await;
    // Someone who comes later gets them too, and taking one away takes it from everyone.
    let cat = Person::new("cassandra.q");
    let c = cat.join(server.invite("home").await).await;
    cat.until("the org's looks", |s| {
        let account = in_account(s, c)?;
        (account.org_icon.as_deref() == Some(icon.as_slice())
            && account.org_banner.as_deref() == Some(banner.as_slice()))
        .then_some(())
    })
    .await;
    ann.act(
        a,
        OrgAction::SetOrgPicture {
            picture: Picture::Banner,
            image: Vec::new(),
        },
    );
    ben.until("no banner", |s| {
        in_account(s, b)?.org_banner.is_none().then_some(())
    })
    .await;
}

/// The last thing the person was told went wrong, once it holds `word`.
async fn told(who: &Person, word: &str) {
    who.until(&format!("being told about {word:?}"), |s| {
        s.notices
            .iter()
            .any(|n| n.problem && n.text.contains(word))
            .then_some(())
    })
    .await;
}

async fn locked(who: &Person, lock: Lock) {
    who.until("the lock", |s| (s.lock == lock).then_some(()))
        .await;
}

fn pin(old: &str, new: &str) -> Action {
    Action::SetPin {
        old: old.into(),
        new: new.into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn lock_and_clear_until_the_pin() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let (ann, ben) = (Person::new("annabell.q"), Person::new("benedict.q"));
    let a = ann.join(owner).await;
    let b = ben.join(server.invite("home").await).await;
    let chat = direct((&ann, a), (&ben, b)).await;

    ben.client.send(Action::Lock);
    told(&ben, "Set a PIN").await;
    ben.client.send(pin("", "12"));
    told(&ben, "at least 4").await;
    ben.client.send(pin("", "1234"));
    locked(&ben, Lock::Open).await;
    // Changing it takes the old one.
    ben.client.send(pin("9999", "5678"));
    told(&ben, "not right").await;
    ben.client.send(pin("1234", "5678"));
    ben.client.send(Action::Lock);
    ben.until("everything cleared", |s| {
        (s.lock == Lock::Locked && s.accounts.is_empty()).then_some(())
    })
    .await;
    ann.say(a, chat, "while you were locked");
    ben.client.send(Action::Unlock { pin: "1234".into() });
    told(&ben, "not right").await;
    ben.say(b, chat, "from a locked app");
    told(&ben, "Unlock the app first").await;
    ben.client.send(Action::Unlock { pin: "5678".into() });
    ben.reads(b, chat, "while you were locked").await;

    // A restart starts locked, with nothing connected.
    let Person {
        client, dir, name, ..
    } = ben;
    drop(client);
    let ben = Person {
        away: None,
        client: Person::client(dir.path()),
        dir,
        name,
    };
    ben.until("locked at the start", |s| {
        (s.lock == Lock::Locked && s.accounts.is_empty()).then_some(())
    })
    .await;
    ben.client.send(Action::Unlock { pin: "5678".into() });
    ben.reads(b, chat, "while you were locked").await;
    ben.client.send(pin("5678", ""));
    locked(&ben, Lock::Off).await;

    // An org that asks for a PIN is closed to an app without one.
    set((&ann, a), &[(keys::SECURITY_APP_LOCK, Value::Flag(true))]).await;
    // Ann set it without having a PIN, so she needs one too from here on.
    ann.say(a, chat, "not without a PIN");
    told(&ann, "asks for a PIN").await;
    ben.until("the requirement", |s| {
        s.needs_pin(in_account(s, b)?).then_some(())
    })
    .await;
    ben.say(b, chat, "nor me");
    told(&ben, "asks for a PIN").await;
    ben.client.send(pin("", "4321"));
    locked(&ben, Lock::Open).await;
    ann.client.send(pin("", "4321"));
    locked(&ann, Lock::Open).await;
    ben.say(b, chat, "with a PIN");
    ann.reads(a, chat, "with a PIN").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_only_account_leaves_no_trace() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let ann = Person::new("annabell.q");
    let a = ann.join(owner).await;
    let ben = Person::new("benedict.q");
    ben.client.send(Action::Join {
        link: server.invite("home").await,
        username: ben.name.into(),
        display_name: ben.name.into(),
        rules: String::new(),
        session_only: true,
    });
    let b = connected(&ben, "in", |c| *c == Connection::Online).await;
    assert!(in_account(&ben.client.state(), b).unwrap().session_only);
    let chat = direct((&ann, a), (&ben, b)).await;
    let outbox = tempfile::tempdir().unwrap();
    let source = outbox.path().join("notes.txt");
    std::fs::write(&source, b"notes").unwrap();
    ann.act(
        a,
        OrgAction::Send {
            conversation: chat,
            text: "take this".into(),
            reply_to: None,
            files: vec![source],
        },
    );
    let message = ben.reads(b, chat, "take this").await;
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
    told(&ben, "written to disk").await;

    // It outlasts a lock, and there is still nothing of it on disk.
    ben.client.send(pin("", "1234"));
    ben.client.send(Action::Lock);
    locked(&ben, Lock::Locked).await;
    ann.say(a, chat, "still there?");
    ben.client.send(Action::Unlock { pin: "1234".into() });
    ben.reads(b, chat, "still there?").await;
    ben.say(b, chat, "still here");
    ann.reads(a, chat, "still here").await;
    let kept = |dir: &Path| -> Vec<PathBuf> {
        let mut kept = files(dir);
        kept.retain(|path| !path.to_string_lossy().contains("client.db"));
        kept
    };
    assert_eq!(kept(ben.dir.path()), Vec::<PathBuf>::new());
    let folders = std::fs::read_dir(ben.dir.path())
        .unwrap()
        .filter(|entry| entry.as_ref().is_ok_and(|e| e.path().is_dir()));
    assert_eq!(folders.count(), 0, "nothing was downloaded");

    // Closing the app signs the device out.
    let Person {
        client, dir, name, ..
    } = ben;
    ann.act(a, OrgAction::Open(OrgPage::People));
    drop(client);
    let devices = async || {
        let all: Members = server
            .admin(reqwest::Method::GET, "orgs/home/members", Ack {})
            .await;
        let of_ben = all.members.into_iter().find(|m| m.username == name);
        of_ben.unwrap().devices
    };
    tokio::time::timeout(PATIENCE, async {
        while devices().await != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the device is signed out");
    assert_eq!(kept(dir.path()), Vec::<PathBuf>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn two_orgs_on_two_servers_share_nothing_but_the_app() {
    let (first, second) = (Server::start().await, Server::start().await);
    let (ann, cat) = (Person::new("annabell.q"), Person::new("catherine.q"));
    let home_ann = ann.join(first.org("home").await).await;
    let work_cat = cat.join(second.org("work").await).await;
    let mut ben = Person::new("benedict.q");
    let home = ben.join(first.invite("home").await).await;
    let work = ben.join(second.invite("work").await).await;
    let at_home = direct((&ann, home_ann), (&ben, home)).await;
    let at_work = direct((&cat, work_cat), (&ben, work)).await;

    // Each org has keys of its own, so they don't say that it is the same person.
    let keys_of = |account: AccountId| {
        let name: String = account.0.iter().map(|b| format!("{b:02x}")).collect();
        let database = files(ben.dir.path())
            .into_iter()
            .find(|p| p.ends_with(format!("{name}.db")))
            .expect("the account's database");
        let held = secrets(&database);
        let keys: Vec<Vec<u8>> = held
            .into_iter()
            .filter(|(kind, _)| kind.contains("key"))
            .map(|(_, secret)| secret)
            .collect();
        assert!(!keys.is_empty());
        keys
    };
    let theirs = keys_of(work);
    assert!(keys_of(home).iter().all(|key| !theirs.contains(key)));

    // What is said while the app is closed is there when it opens again.
    let spare = tempfile::tempdir().unwrap();
    let mut old = ben.client.changes();
    drop(std::mem::replace(
        &mut ben.client,
        Person::client(spare.path()),
    ));
    tokio::time::timeout(PATIENCE, async {
        while futures::StreamExt::next(&mut old).await.is_some() {}
    })
    .await
    .expect("the app closes");
    ann.say(home_ann, at_home, "while you were away");
    cat.say(work_cat, at_work, "you too, at work");
    ben.restart().await;
    ben.reads(home, at_home, "while you were away").await;
    ben.reads(work, at_work, "you too, at work").await;

    // Signing out of one org leaves the other as it was, and nothing of the first behind.
    ben.act(home, OrgAction::SignOut);
    ben.until("signed out", |s| {
        in_account(s, home).is_none().then_some(())
    })
    .await;
    eventually("its database to go", || accounts(ben.dir.path()) == 1).await;
    assert_eq!(
        common::deleted_but_held(ben.dir.path()),
        Vec::<String>::new()
    );
    cat.say(work_cat, at_work, "still here");
    ben.reads(work, at_work, "still here").await;
}

/// What the old device makes of this code.
async fn reads_code(old: (&Person, AccountId), code: &str) -> Link {
    old.0.client.send(Action::CancelLink);
    old.0
        .until("no link under way", |s| {
            (s.link == Link::Idle).then_some(())
        })
        .await;
    old.0.client.send(Action::ReadLinkCode {
        account: old.1,
        code: code.into(),
    });
    old.0
        .until("an answer to the code", |s| {
            matches!(s.link, Link::Confirm { .. } | Link::Failed { .. }).then(|| s.link.clone())
        })
        .await
}

/// Reads the code, says yes, and gives what came of it.
async fn approves(old: (&Person, AccountId), code: &str) -> Link {
    let asked = reads_code(old, code).await;
    assert!(matches!(asked, Link::Confirm { .. }), "{asked:?}");
    old.0.client.send(Action::ApproveLink);
    old.0
        .until("the outcome", |s| {
            matches!(s.link, Link::Done | Link::Failed { .. }).then(|| s.link.clone())
        })
        .await
}

/// Starts linking on `new` and gives the code it shows.
async fn shows_code(new: &Person, invite: String) -> String {
    new.client.send(Action::CancelLink);
    new.until("no link under way", |s| {
        (s.link == Link::Idle).then_some(())
    })
    .await;
    new.client.send(Action::StartLink {
        invite,
        session_only: false,
    });
    new.until("the link code", |s| match &s.link {
        Link::Showing { code, .. } => Some(code.clone()),
        _ => None,
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_code_works_once_and_a_revoked_device_hears_no_more() {
    let server = Server::start().await;
    let ann = Person::new("annabell.q");
    let a = ann.join(server.org("home").await).await;
    let ben = Person::new("benedict.q");
    let b = ben.join(server.org("work").await).await;
    let mallory = Person::new("catherine.q");
    let m = mallory.join(server.invite("home").await).await;
    let chat = direct((&ann, a), (&mallory, m)).await;
    let phone = Person::new("annabell.q");

    // A code for another org says nothing to this one.
    let code = shows_code(&phone, server.invite("work").await).await;
    let answer = reads_code((&ann, a), &code).await;
    assert!(matches!(answer, Link::Failed { .. }), "{answer:?}");
    // Its own org takes it.
    let answer = reads_code((&ben, b), &code).await;
    assert!(matches!(answer, Link::Confirm { .. }), "{answer:?}");

    // One the new device gave up on stops working, once the server has seen it leave.
    let code = shows_code(&phone, server.invite("home").await).await;
    phone.client.send(Action::CancelLink);
    tokio::time::timeout(PATIENCE, async {
        while approves((&ann, a), &code).await == Link::Done {}
    })
    .await
    .expect("a cancelled code stops working");

    // One left too long stops working.
    let code = shows_code(&phone, server.invite("home").await).await;
    server.app.advance_clock(11 * 60_000);
    let answer = approves((&ann, a), &code).await;
    assert!(matches!(answer, Link::Failed { .. }), "{answer:?}");

    // A code that was used is used up.
    let code = shows_code(&phone, server.invite("home").await).await;
    assert_eq!(approves((&ann, a), &code).await, Link::Done);
    let p = connected(&phone, "linked", |c| *c == Connection::Online).await;
    let answer = approves((&ann, a), &code).await;
    assert!(matches!(answer, Link::Failed { .. }), "{answer:?}");

    phone
        .conversation(p, "the keys", |c| {
            c.id == chat && c.membership == Membership::Joined
        })
        .await;
    mallory.say(m, chat, "to both of your devices");
    phone.reads(p, chat, "to both of your devices").await;

    let devices = async |who: &Person, account| {
        who.act(account, OrgAction::Open(OrgPage::Devices));
        who.until("the devices", |s| {
            let devices = &in_account(s, account)?.devices;
            devices.iter().any(|d| d.current).then(|| devices.clone())
        })
        .await
    };
    let phones = devices(&phone, p).await;
    let device = phones.into_iter().find(|d| d.current).unwrap().id;
    let anns = devices(&ann, a).await;
    assert!(anns.iter().any(|d| d.id == device && !d.current));
    ann.act(a, OrgAction::RevokeDevice(device.clone()));
    connected(&phone, "turned away", |c| {
        matches!(c, Connection::Refused { .. })
    })
    .await;
    ann.until("the device gone", |s| {
        let devices = &in_account(s, a)?.devices;
        (!devices.iter().any(|d| d.id == device)).then_some(())
    })
    .await;
    mallory.say(m, chat, "only to the one left");
    ann.reads(a, chat, "only to the one left").await;
    let state = phone.client.state();
    let heard = in_account(&state, p).unwrap().timelines.get(&chat).unwrap();
    assert!(
        heard.messages.iter().all(|message| {
            !matches!(&message.body, Body::Text { text, .. } if text == "only to the one left")
        }),
        "the revoked device was told"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn what_an_admin_does_to_a_member_is_seen_by_everyone_online() {
    let server = Server::start().await;
    let ann = Person::new("annabell.q");
    let a = ann.join(server.org("home").await).await;
    let (ben, cat) = (Person::new("benedict.q"), Person::new("catherine.q"));
    let b = ben.join(server.invite("home").await).await;
    let c = cat.join(server.invite("home").await).await;
    let ben_id = ann.member(a, "benedict.q").await;
    cat.member(c, "benedict.q").await;

    let seen = async |what: &str, is: &dyn Fn(Option<(Role, bool)>) -> bool| {
        for (who, account) in [(&ann, a), (&cat, c)] {
            who.until(what, |s| {
                let members = &in_account(s, account)?.members;
                let ben = members.get(&ben_id).map(|m| (m.role, m.suspended));
                is(ben).then_some(())
            })
            .await;
        }
    };
    ann.act(
        a,
        OrgAction::SetRole {
            member: ben_id,
            role: Role::Moderator,
        },
    );
    seen("the new role", &|ben| ben == Some((Role::Moderator, false))).await;

    for suspended in [true, false] {
        ann.act(
            a,
            OrgAction::Suspend {
                member: ben_id,
                suspended,
            },
        );
        seen("the suspension", &|ben| {
            ben == Some((Role::Moderator, suspended))
        })
        .await;
        if suspended {
            connected(&ben, "turned away", |c| {
                matches!(c, Connection::Refused { .. })
            })
            .await;
        }
    }
    ben.act(b, OrgAction::Reconnect);
    connected(&ben, "back", |c| *c == Connection::Online).await;

    ann.act(a, OrgAction::Kick(ben_id));
    seen("ben gone", &|ben| ben.is_none()).await;
    connected(&ben, "turned away", |c| {
        matches!(c, Connection::Refused { .. })
    })
    .await;

    let dan = Person::new("danielle.q");
    let d = dan.join(server.invite("home").await).await;
    let dan_id = ann.member(a, "danielle.q").await;
    cat.member(c, "danielle.q").await;
    ann.act(a, OrgAction::Ban(dan_id));
    for (who, account) in [(&ann, a), (&cat, c)] {
        who.until("dan gone", |s| {
            (!in_account(s, account)?.members.contains_key(&dan_id)).then_some(())
        })
        .await;
    }
    connected(&dan, "turned away", |c| {
        matches!(c, Connection::Refused { .. })
    })
    .await;
    assert!(in_account(&dan.client.state(), d).is_some());
}
