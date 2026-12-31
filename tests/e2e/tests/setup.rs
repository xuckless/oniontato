//! From nothing to an invite that works: the server runs a tunnel's program, played here by a shell script, and the
//! tunnel itself by a proxy in this process. The real cloudflared and tailscale are never run.
#![cfg(unix)]

mod common;
#[path = "common/pki.rs"]
mod pki;
// This binary reads less of the proxy than the tunnel tests do.
#[allow(dead_code)]
#[path = "common/proxy.rs"]
mod proxy;

use std::{
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use common::{PATIENCE, Person, Server, in_account};
use oniontato_admin_api::{
    Status, Tunnel, TunnelStatus, WayChoice, tunnel_status::State, way_choice::Way as Choice,
};
use oniontato_client_core::{AccountId, Action, AppState, state::Connection};
use oniontato_protocol::{self as protocol, Ack, prost::Message as _};
use oniontato_server::{
    config::Config,
    helper::{Programs, Release},
};
use pki::Authority;
use proxy::{Proxy, Way};
use reqwest::Method;
use sha2::{Digest as _, Sha256};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

const KEPT: &str = "oniontato-cloudflared-test";

/// A program that says the address in its folder, as cloudflared does, notes that it ran, and stays.
struct StandIn {
    folder: TempDir,
}

impl StandIn {
    fn new() -> Self {
        Self {
            folder: tempfile::tempdir().unwrap(),
        }
    }

    fn says(&self, address: &str) {
        std::fs::write(self.folder.path().join("address"), address).unwrap();
    }

    fn script(&self) -> Vec<u8> {
        let folder = self.folder.path().display();
        format!(
            r#"#!/bin/sh
if [ "$1" = status ]; then echo '{{"BackendState":"Running"}}'; exit; fi
echo $$ >> "{folder}/ran"
echo "|  $(/bin/cat "{folder}/address")  |" >&2
echo "Registered tunnel connection" >&2
while :; do /bin/sleep 1; done
"#
        )
        .into_bytes()
    }

    /// The process numbers of the runs so far.
    fn ran(&self) -> Vec<String> {
        let ran = std::fs::read_to_string(self.folder.path().join("ran")).unwrap_or_default();
        ran.lines().map(str::to_owned).collect()
    }
}

fn alive(pid: &str) -> bool {
    let state = Command::new("ps")
        .args(["-o", "state=", "-p", pid])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&state.stdout);
    !state.trim().is_empty() && !state.starts_with('Z')
}

/// Where the stand-in is downloaded from: over HTTPS, counting who asks.
struct Releases {
    proxy: Proxy,
    asked: Arc<AtomicUsize>,
}

impl Releases {
    async fn serving(authority: &Authority, file: Vec<u8>) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut visitor, _)) = listener.accept().await {
                count.fetch_add(1, Ordering::SeqCst);
                let mut request = [0; 4096];
                let _ = visitor.read(&mut request).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    file.len()
                );
                let _ = visitor.write_all(head.as_bytes()).await;
                let _ = visitor.write_all(&file).await;
                let _ = visitor.shutdown().await;
            }
        });
        let way = Way {
            host: "releases.localhost",
            ..Way::default()
        };
        let proxy = Proxy::start(authority, &address, way).await;
        Self { proxy, asked }
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What the server may run: the stand-in, downloaded from `releases`, checked against `sum`.
fn programs(authority: &Authority, releases: &Releases, sum: &[u8]) -> Programs {
    let sum = hex(&Sha256::digest(sum));
    Programs {
        cloudflared: Some(Release {
            file: KEPT.into(),
            url: format!("{}/cloudflared", releases.proxy.origin),
            download: sum.clone(),
            program: sum,
            archived: false,
        }),
        tailscale: Vec::new(),
        cloudflare_domain: ".localhost".into(),
        tailscale_domain: ".localhost".into(),
        hosts: vec!["releases.localhost".into()],
        roots: vec![authority.der().as_ref().to_vec()],
        pause: Duration::from_millis(50),
    }
}

/// A server, the tunnel in front of it, and the program that says where the tunnel is.
struct Scene {
    authority: Authority,
    stand_in: StandIn,
    releases: Releases,
    server: Server,
    tunnel: Proxy,
    port: u16,
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

async fn front(authority: &Authority, port: u16, host: &'static str) -> Proxy {
    let way = Way {
        host,
        ..Way::default()
    };
    Proxy::start(authority, &format!("127.0.0.1:{port}"), way).await
}

impl Scene {
    async fn new() -> Self {
        Self::believing(None).await
    }

    /// `sum`: what the server is told the download is, when not what it is.
    async fn believing(sum: Option<&[u8]>) -> Self {
        let (authority, stand_in, port) = (Authority::new(), StandIn::new(), free_port());
        let script = stand_in.script();
        let releases = Releases::serving(&authority, script.clone()).await;
        let tunnel = front(&authority, port, "quick.localhost").await;
        stand_in.says(&tunnel.origin);
        let programs = programs(&authority, &releases, sum.unwrap_or(&script));
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start_running(dir, port, |_, _| {}, programs).await;
        Self {
            authority,
            stand_in,
            releases,
            server,
            tunnel,
            port,
        }
    }

    fn kept(&self) -> PathBuf {
        self.server.dir.path().join("helpers").join(KEPT)
    }
}

async fn choose(server: &Server, choice: Choice) -> Result<TunnelStatus, (u16, String)> {
    let choice = WayChoice {
        way: Some(choice),
        keep_address_private: None,
    };
    let answer = server.try_admin(Method::PUT, "way", choice).await;
    answer.map_err(|(status, error)| (status, error.message))
}

async fn tunnel(server: &Server, chosen: Tunnel) {
    choose(server, Choice::Tunnel(chosen as i32)).await.unwrap();
}

async fn status(server: &Server) -> Status {
    server.admin(Method::GET, "status", Ack {}).await
}

async fn until(server: &Server, what: &str, is: impl Fn(&TunnelStatus) -> bool) -> Status {
    let found = tokio::time::timeout(PATIENCE, async {
        loop {
            let status = status(server).await;
            if status.tunnel.as_ref().is_some_and(&is) {
                return status;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    match found {
        Ok(found) => found,
        Err(_) => panic!("{what}: {:?}", status(server).await.tunnel),
    }
}

async fn online(server: &Server) -> Status {
    until(server, "online", |t| {
        matches!(t.state, Some(State::Online(_)))
    })
    .await
}

async fn problem(server: &Server, part: &str) -> Status {
    until(
        server,
        part,
        |t| matches!(&t.state, Some(State::Problem(p)) if p.contains(part)),
    )
    .await
}

async fn gone(pid: &str) {
    tokio::time::timeout(PATIENCE, async {
        while alive(pid) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the program ends");
}

fn addresses(link: &str) -> Vec<String> {
    let code = link.strip_prefix("oniontato://join/").unwrap();
    let bytes = URL_SAFE_NO_PAD.decode(code).unwrap();
    protocol::InviteLink::decode(bytes.as_slice())
        .unwrap()
        .addresses
}

#[tokio::test]
async fn one_choice_gives_an_invite_that_a_real_client_joins_by_and_stop_closes_it() {
    let scene = Scene::new().await;
    let server = &scene.server;
    // Nothing runs, and nothing is fetched, before the click.
    let before = status(server).await;
    assert!(matches!(before.tunnel.unwrap().state, Some(State::Off(_))));
    assert_eq!(scene.releases.asked(), 0);

    tunnel(server, Tunnel::Cloudflare).await;
    let up = online(server).await;
    assert_eq!(up.tunnel.unwrap().address, scene.tunnel.origin);
    assert!(!up.led_here.is_empty());
    let folder = server.dir.path().join("helpers");
    assert!(folder.join("cloudflared-LICENSE.txt").exists());
    assert_eq!(
        std::fs::metadata(scene.kept())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );

    let link = server.org("home").await;
    assert_eq!(addresses(&link), std::slice::from_ref(&scene.tunnel.origin));
    Person::new("ann").join(link).await;
    // Through the tunnel nobody asks the admin API, token or not.
    let token = oniontato_server::admin::token(server.dir.path()).unwrap();
    let ca = reqwest::Certificate::from_der(scene.authority.der().as_ref()).unwrap();
    let outside = reqwest::Client::builder()
        .add_root_certificate(ca)
        .user_agent("oniontato")
        .build()
        .unwrap();
    let answer = outside
        .put(format!("{}/admin/api/way", scene.tunnel.origin))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 403);

    let ran = scene.stand_in.ran();
    assert!(alive(&ran[0]));
    tunnel(server, Tunnel::None).await;
    gone(&ran[0]).await;
    let off = status(server).await;
    let closed = off.tunnel.unwrap();
    assert!(matches!(closed.state, Some(State::Off(_))), "{closed:?}");
    assert_eq!(closed.address, "");
    let local = format!("http://localhost:{}", scene.port);
    assert_eq!(off.addresses, [local]);

    // Fetched once: the file kept is used again.
    tunnel(server, Tunnel::Cloudflare).await;
    online(server).await;
    assert_eq!(scene.releases.asked(), 1);

    // A server that is stopping ends the program too.
    let running = scene.stand_in.ran().pop().unwrap();
    assert!(alive(&running));
    server.app.stopping.send_replace(true);
    gone(&running).await;
}

#[tokio::test]
async fn a_program_that_is_not_the_one_pinned_is_deleted_and_never_run() {
    let scene = Scene::believing(Some(b"another program")).await;
    tunnel(&scene.server, Tunnel::Cloudflare).await;
    problem(&scene.server, "isn't the one expected").await;
    assert!(!scene.kept().exists());
    assert!(scene.stand_in.ran().is_empty());

    // Nor one put there beforehand, as an installer would.
    let scene = Scene::new().await;
    std::fs::create_dir_all(scene.kept().parent().unwrap()).unwrap();
    std::fs::write(scene.kept(), "#!/bin/sh\necho hello\n").unwrap();
    tunnel(&scene.server, Tunnel::Cloudflare).await;
    // Said, deleted, and then the right one is fetched.
    online(&scene.server).await;
    assert_eq!(
        std::fs::read(scene.kept()).unwrap(),
        scene.stand_in.script()
    );
}

#[tokio::test]
async fn online_only_when_the_address_leads_back_to_this_server() {
    let scene = Scene::new().await;
    let other = Server::start().await;
    let port = other
        .app
        .cfg
        .listen
        .rsplit(':')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let elsewhere = front(&scene.authority, port, "quick.localhost").await;
    scene.stand_in.says(&elsewhere.origin);
    tunnel(&scene.server, Tunnel::Cloudflare).await;
    let failed = problem(&scene.server, "something else answers there").await;
    assert!(failed.led_here.is_empty());
    // It is asked again, and counts once it answers.
    scene.stand_in.says(&scene.tunnel.origin);
    tunnel(&scene.server, Tunnel::Cloudflare).await;
    online(&scene.server).await;
}

#[tokio::test]
async fn an_address_of_the_owners_own_counts_at_once() {
    let scene = Scene::new().await;
    let server = &scene.server;
    for refused in [
        "http://chat.example.org",
        "https://localhost",
        "chat.example.org",
    ] {
        let answer = choose(server, Choice::Origin(refused.into())).await;
        assert_eq!(answer.unwrap_err().0, 400, "{refused}");
    }
    let origin = scene.tunnel.origin.clone();
    choose(server, Choice::Origin(format!(" {origin}/ ")))
        .await
        .unwrap();
    assert_eq!(
        status(server).await.addresses,
        std::slice::from_ref(&origin)
    );
    tokio::time::timeout(PATIENCE, async {
        while status(server).await.led_here != [origin.clone()] {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("tested");
    let link = server.org("home").await;
    Person::new("ann").join(link).await;
    let kept = Config::load(server.dir.path()).unwrap();
    assert_eq!(kept.public_origins, std::slice::from_ref(&origin));
    // The one that passed says nothing of the next.
    let other = "https://elsewhere.invalid";
    choose(server, Choice::Origin(other.into())).await.unwrap();
    assert!(!status(server).await.led_here.iter().any(|led| led == other));
}

#[tokio::test]
async fn tailscale_is_used_when_it_is_there_and_signed_in_and_nothing_changes_when_not() {
    let (authority, stand_in, port) = (Authority::new(), StandIn::new(), free_port());
    let releases = Releases::serving(&authority, stand_in.script()).await;
    let funnel = front(&authority, port, "box.localhost").await;
    stand_in.says(&funnel.origin);
    let mut programs = programs(&authority, &releases, &stand_in.script());
    let installed = stand_in.folder.path().join("tailscale");
    programs.tailscale = vec![installed.clone()];
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start_running(dir, port, |_, _| {}, programs).await;

    let write = |script: &[u8]| {
        std::fs::write(&installed, script).unwrap();
        std::fs::set_permissions(&installed, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    type Row = (Option<&'static [u8]>, &'static str);
    let rows: [Row; 2] = [
        (None, "https://tailscale.com/download"),
        (
            Some(b"#!/bin/sh\necho '{\"BackendState\":\"NeedsLogin\"}'\n"),
            "not signed in",
        ),
    ];
    for (script, said) in rows {
        if let Some(script) = script {
            write(script);
        }
        let choice = Choice::Tunnel(Tunnel::Tailscale as i32);
        let (status_code, message) = choose(&server, choice).await.unwrap_err();
        assert_eq!(status_code, 409);
        assert!(message.contains(said), "{message}");
        let unchanged = status(&server).await.tunnel.unwrap();
        assert_eq!(unchanged.chosen(), Tunnel::None);
    }
    write(&stand_in.script());
    tunnel(&server, Tunnel::Tailscale).await;
    let up = online(&server).await;
    assert_eq!(up.tunnel.unwrap().address, funnel.origin);
    assert_eq!(releases.asked(), 0);
}

async fn closed(person: Person) -> (TempDir, &'static str) {
    let Person {
        client, dir, name, ..
    } = person;
    let mut ended = client.changes();
    drop(client);
    while futures::StreamExt::next(&mut ended).await.is_some() {}
    (dir, name)
}

fn connected(id: AccountId) -> impl Fn(&AppState) -> Option<()> {
    move |s| (in_account(s, id)?.connection == Connection::Online).then_some(())
}

async fn told(person: &Person, words: &str) {
    person
        .until(words, |s| {
            s.notices
                .iter()
                .any(|n| n.text.contains(words))
                .then_some(())
        })
        .await;
}

/// The address of a quick tunnel changes when the server restarts. An app that was away knows only the old one.
#[tokio::test]
async fn a_newer_link_brings_back_an_app_that_was_away_without_joining_again() {
    let mut scene = Scene::new().await;
    tunnel(&scene.server, Tunnel::Cloudflare).await;
    let first = online(&scene.server).await.tunnel.unwrap();
    assert!(!first.address_changed);
    let ann = Person::new("ann");
    let a = ann.join(scene.server.org("home").await).await;
    let (dir, name) = closed(ann).await;

    scene.server.stop().await;
    let ran = scene.stand_in.ran();
    let data = std::mem::replace(&mut scene.server.dir, tempfile::tempdir().unwrap());
    let moved = front(&scene.authority, scene.port, "moved.localhost").await;
    scene.stand_in.says(&moved.origin);
    // The old name is gone.
    drop(scene.tunnel);
    let programs = programs(&scene.authority, &scene.releases, &scene.stand_in.script());
    let chosen = |config: &mut Config, _: &Path| config.0.tunnel = Tunnel::Cloudflare as i32;
    let server = Server::start_running(data, scene.port, chosen, programs).await;
    let again = online(&server).await.tunnel.unwrap();
    assert_eq!(again.address, moved.origin);
    assert!(again.address_changed);
    gone(&ran[0]).await;

    let ann = Person {
        away: None,
        client: Person::client(dir.path()),
        dir,
        name,
    };
    ann.until("offline", |s| {
        (in_account(s, a)?.connection == Connection::Offline).then_some(())
    })
    .await;
    let link = server.invite("home").await;
    assert_eq!(addresses(&link), std::slice::from_ref(&moved.origin));
    ann.client.send(Action::OpenInvite { link: link.clone() });
    told(&ann, "Trying the address in this link").await;
    ann.until("back", connected(a)).await;
    assert_eq!(ann.client.state().accounts.len(), 1);
    // Connected, the server itself says where it is, and a link changes nothing.
    ann.client.send(Action::OpenInvite { link });
    told(&ann, "it is connected").await;
}
