//! The server's program, stopped and killed while real clients use it: nothing said is lost or said twice.
#![cfg(unix)]

mod common;

use std::{
    path::PathBuf,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use common::{PATIENCE, Person, admin_at, free_port, in_account};
use futures::StreamExt as _;
use oniontato_admin_api::{CreatedInvite, CreatedOrg, NewInvite, NewOrg, prost::Message as Proto};
use oniontato_client_core::{
    AccountId, AppState, Id,
    action::OrgAction,
    state::{Body, Connection, ConversationKind, Delivery, Membership, Message, OrgPage, Transfer},
};
use oniontato_protocol::{self as protocol, WS_PATH};
use tempfile::TempDir;
use tokio_tungstenite::tungstenite::{self, protocol::frame::coding::CloseCode};

/// What the dashboard gives a server to stop before it kills it.
const GRACE: Duration = Duration::from_secs(5);
const MESSAGES: usize = 40;

/// The server, built by the cargo that built this test.
fn built() -> PathBuf {
    let built = Command::new(env!("CARGO"))
        .args([
            "build",
            "-p",
            "oniontato-server",
            "--bin",
            "oniontato-server",
        ])
        .arg("--message-format=json")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stderr(Stdio::inherit())
        .output()
        .unwrap();
    assert!(built.status.success(), "the server builds");
    String::from_utf8_lossy(&built.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["target"]["name"] == "oniontato-server")
        .find_map(|message| message["executable"].as_str().map(PathBuf::from))
        .unwrap()
}

struct Server {
    program: PathBuf,
    dir: TempDir,
    listen: String,
    child: Option<Child>,
    http: reqwest::Client,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Server {
    async fn start() -> Self {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let dir = tempfile::tempdir().unwrap();
        let listen = format!("127.0.0.1:{}", free_port());
        let config = serde_json::json!({
            "listen": listen, "domain": null, "certificate": null, "relay": null, "call_port": free_port(),
            "max_orgs": 1, "data_dir": "", "keep_disk_free": 0, "backup_folder": null, "backup_every_hours": 0,
            "backup_keep": 1, "backup_encrypted": true, "start_at_login": false, "log_level": "warn",
            "bandwidth_bps": 0, "keep_awake": false, "dashboard_access": "this_computer",
            "plain_http_for_others": false, "proxy": null,
        });
        std::fs::write(dir.path().join("server.json"), config.to_string()).unwrap();
        let mut server = Self {
            program: built(),
            dir,
            listen,
            child: None,
            http: reqwest::Client::new(),
        };
        server.run().await;
        server
    }

    async fn run(&mut self) {
        let child = Command::new(&self.program)
            .arg("--data-dir")
            .arg(self.dir.path())
            .args(["serve", "--until-stdin-closes"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        self.child = Some(child);
        let status = format!("http://{}/admin/api/status", self.listen);
        tokio::time::timeout(PATIENCE, async {
            while self.http.get(&status).send().await.is_err() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the server answers");
    }

    /// Asks it to stop, as `ask` does, and waits no longer than the dashboard would.
    fn ends(&mut self, ask: impl FnOnce(&mut Child)) -> ExitStatus {
        let mut child = self.child.take().unwrap();
        ask(&mut child);
        let asked = Instant::now();
        while child.try_wait().unwrap().is_none() {
            assert!(asked.elapsed() < GRACE, "it did not end in time");
            std::thread::yield_now();
        }
        child.wait().unwrap()
    }

    async fn admin<T: Proto + Default>(&self, path: &str, body: impl Proto) -> T {
        let dir = self.dir.path();
        let answer = admin_at(
            &self.http,
            &self.listen,
            dir,
            reqwest::Method::POST,
            path,
            body,
        );
        answer.await.unwrap()
    }

    /// Half-written parts of files.
    fn partials(&self) -> usize {
        let folders = std::fs::read_dir(self.dir.path().join("blobs")).unwrap();
        folders
            .map(|folder| folder.unwrap().path())
            .filter(|folder| folder.is_dir())
            .flat_map(|folder| std::fs::read_dir(folder).unwrap())
            .filter(|part| part.as_ref().unwrap().path().extension().is_some())
            .count()
    }
}

fn signal(name: &str) -> impl FnOnce(&mut Child) {
    let name = name.to_owned();
    move |child| {
        let sent = Command::new("kill")
            .arg(name)
            .arg(child.id().to_string())
            .status()
            .unwrap();
        assert!(sent.success());
    }
}

struct Pair {
    ann: Person,
    a: AccountId,
    ben: Person,
    b: AccountId,
    direct: Id,
}

async fn pair(server: &Server) -> Pair {
    let new = NewOrg {
        slug: "home".into(),
        name: "home".into(),
        description: String::new(),
    };
    let made: CreatedOrg = server.admin("orgs", new).await;
    let (ann, ben) = (Person::new("ann"), Person::new("ben"));
    let a = ann.join(made.owner_invite.unwrap().link).await;
    let invite: CreatedInvite = server
        .admin("orgs/home/invites", NewInvite::default())
        .await;
    let b = ben.join(invite.link).await;
    let ben_id = ann.member(a, "ben").await;
    ann.act(a, OrgAction::OpenDirect(ben_id));
    let direct = ann
        .conversation(a, "the direct chat", |c| c.kind == ConversationKind::Direct)
        .await;
    ben.conversation(b, "ben's keys", |c| {
        c.id == direct && c.membership == Membership::Joined
    })
    .await;
    Pair {
        ann,
        a,
        ben,
        b,
        direct,
    }
}

fn timeline(state: &AppState, id: AccountId, chat: Id) -> &[Message] {
    in_account(state, id)
        .and_then(|a| a.timelines.get(&chat))
        .map_or(&[], |t| &t.messages)
}

/// How often each of the numbered messages is in the timeline.
fn counts(state: &AppState, id: AccountId, chat: Id) -> Vec<usize> {
    (0..MESSAGES)
        .map(|n| {
            let text = format!("number {n}");
            timeline(state, id, chat)
                .iter()
                .filter(|m| common::said(m) == Some(&text))
                .count()
        })
        .collect()
}

async fn all_sent(person: &Person, account: AccountId, chat: Id) {
    person
        .until("everything sent", |s| {
            let sent = timeline(s, account, chat)
                .iter()
                .filter(|m| common::said(m).is_some_and(|text| text.starts_with("number")))
                .filter(|m| m.delivery == Delivery::Sent)
                .count();
            (sent == MESSAGES).then_some(())
        })
        .await;
}

async fn has_all(pair: &Pair) {
    pair.ben
        .act(pair.b, OrgAction::Open(OrgPage::Conversation(pair.direct)));
    pair.ben
        .until("every message once", |s| {
            (counts(s, pair.b, pair.direct) == [1; MESSAGES]).then_some(())
        })
        .await;
}

#[tokio::test]
async fn a_stop_amid_messages_and_an_upload_loses_and_repeats_nothing() {
    let mut server = Server::start().await;
    let pair = pair(&server).await;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("plan.bin");
    let bytes = vec![7; 8 * protocol::FILE_CHUNK + 100];
    std::fs::write(&path, &bytes).unwrap();
    // Someone who has not even signed in is told too.
    let url = format!("ws://{}{WS_PATH}", server.listen);
    let (mut watcher, _) = tokio_tungstenite::connect_async(url).await.unwrap();

    pair.ann.act(
        pair.a,
        OrgAction::Send {
            conversation: pair.direct,
            text: "the plan".into(),
            reply_to: None,
            files: vec![path],
        },
    );
    for n in 0..MESSAGES {
        pair.ann.say(pair.a, pair.direct, &format!("number {n}"));
    }
    // In the middle of it.
    pair.ann
        .until("the first one gone", |s| {
            timeline(s, pair.a, pair.direct)
                .iter()
                .any(|m| common::said(m) == Some("number 0") && m.delivery == Delivery::Sent)
                .then_some(())
        })
        .await;
    let status = server.ends(signal("-TERM"));
    assert!(status.success(), "{status:?}");
    let told = tokio::time::timeout(PATIENCE, watcher.next())
        .await
        .unwrap();
    let Some(Ok(tungstenite::Message::Close(Some(close)))) = told else {
        panic!("{told:?}");
    };
    assert_eq!(close.code, CloseCode::Restart);
    assert_eq!(close.reason.as_str(), "restarting");

    // The Finder leaves one in every folder it shows.
    std::fs::write(server.dir.path().join("blobs/.DS_Store"), "").unwrap();
    server.run().await;
    assert_eq!(server.partials(), 0);
    pair.ann
        .until("back", |s| {
            (in_account(s, pair.a)?.connection == Connection::Online).then_some(())
        })
        .await;
    all_sent(&pair.ann, pair.a, pair.direct).await;
    has_all(&pair).await;
    let message = pair.ben.reads(pair.b, pair.direct, "the plan").await;
    let Body::Text { files, .. } = &message.body else {
        panic!("{message:?}");
    };
    pair.ben.act(
        pair.b,
        OrgAction::Download {
            conversation: pair.direct,
            message: message.key,
            file: files[0].id,
        },
    );
    let got = pair
        .ben
        .until("the file", |s| {
            timeline(s, pair.b, pair.direct)
                .iter()
                .find_map(|m| match &m.body {
                    Body::Text { files, .. } => files.iter().find_map(|f| match &f.transfer {
                        Transfer::Local(path) => Some(path.clone()),
                        _ => None,
                    }),
                    _ => None,
                })
        })
        .await;
    assert_eq!(std::fs::read(got).unwrap(), bytes);
    // A stop is an everyday thing: the app says nothing of it.
    let notices = pair.ann.client.state().notices.clone();
    assert!(notices.iter().all(|n| !n.problem), "{notices:?}");
    // Closing the server's input stops it as well.
    let status = server.ends(|child| drop(child.stdin.take()));
    assert!(status.success(), "{status:?}");
}

#[tokio::test]
async fn what_was_acknowledged_is_there_after_the_server_is_killed() {
    let mut server = Server::start().await;
    let mut pair = pair(&server).await;
    pair.ben.stop();
    for n in 0..MESSAGES {
        pair.ann.say(pair.a, pair.direct, &format!("number {n}"));
    }
    all_sent(&pair.ann, pair.a, pair.direct).await;
    server.ends(signal("-KILL"));
    // As a kill in the middle of an upload leaves it.
    let cut_off = server.dir.path().join("blobs/00");
    std::fs::create_dir_all(&cut_off).unwrap();
    std::fs::write(cut_off.join("0.1f2e"), [7; 9]).unwrap();
    server.run().await;
    assert_eq!(server.partials(), 0);
    // Only the server has them for ben.
    pair.ann.stop();
    pair.ben.start();
    has_all(&pair).await;
}
