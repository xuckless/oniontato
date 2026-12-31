//! A server with no open port, reached through a real relay. Certificates come from an authority made for the test;
//! a recorder in front of the relay keeps every byte the relay receives or sends.

mod common;
#[path = "common/pki.rs"]
mod pki;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{PATIENCE, Person, Server, in_account};
use futures::{SinkExt as _, StreamExt as _};
use oniontato_admin_api::server_config::Certificate;
use oniontato_admin_api::status::Reach;
use oniontato_admin_api::{
    Ack, CertificateFiles, CheckState, CreatedInvite, CreatedOrg, DashboardAccess, Health, Live,
    NewInvite, NewOrg, Status, Traffic,
};
use oniontato_client_core::{
    AccountId, Id,
    action::OrgAction,
    state::{Body, ConversationKind, Membership, Transfer},
    trust_test_root,
};
use oniontato_protocol::{self as protocol, client_frame, prost::Message as _, server_frame};
use oniontato_relay::{Limits, Names, Relay};
use oniontato_tunnel::Options;
use oniontato_tunnel::certs::CertFiles;
use reqwest::Method;
use rustls::ClientConfig;
use rustls::pki_types::CertificateDer;
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio_tungstenite::{Connector, tungstenite::Message};

const DOMAIN: &str = "relay.localhost";

/// Everything that crossed the wire to or from the relay.
type Seen = Arc<Mutex<Vec<u8>>>;

/// X25519MLKEM768, in the registry of TLS's key exchange groups.
const HYBRID: u16 = 0x11ec;

/// One TLS handshake that crossed: whether it was for the home server (else it was that server's own connection to the
/// relay), and the key exchange group the answer chose.
type Hellos = Arc<Mutex<Vec<(bool, u16)>>>;

/// The key exchange group of a TLS 1.3 ServerHello, once `answer` holds enough of it.
fn chosen_group(answer: &[u8]) -> Option<u16> {
    let two = |at: usize| Some(u16::from_be_bytes(answer.get(at..at + 2)?.try_into().ok()?));
    // A handshake record that starts with a ServerHello; then version, random, session id, suite and compression.
    if (*answer.first()?, *answer.get(5)?) != (22, 2) {
        return None;
    }
    let mut at = 44 + usize::from(*answer.get(43)?) + 3;
    let end = at + 2 + usize::from(two(at)?);
    at += 2;
    while at < end {
        // key_share
        if two(at)? == 0x33 {
            return two(at + 4);
        }
        at += 4 + usize::from(two(at + 2)?);
    }
    None
}

fn free_port() -> SocketAddr {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
}

/// Copies between the two, keeping what passes. Each direction has its own buffer, so no record is cut by another.
async fn record(from_outside: TcpStream, to: SocketAddr, seen: Seen, hellos: Hellos) {
    let Ok(relay) = TcpStream::connect(to).await else {
        return;
    };
    let (outside_read, outside_write) = from_outside.into_split();
    let (relay_read, relay_write) = relay.into_split();
    // Set by the visitor's hello, which comes before the answer.
    let home = std::sync::atomic::AtomicBool::new(false);
    let answered = std::sync::atomic::AtomicBool::new(false);
    let (home, answered, hellos) = (&home, &answered, &hellos);
    let copy = |mut from: tokio::net::tcp::OwnedReadHalf,
                mut to: tokio::net::tcp::OwnedWriteHalf,
                seen: Seen,
                answer: bool| async move {
        let seen = seen;
        let mut all = Vec::new();
        let mut chunk = vec![0; 16 * 1024];
        while let Ok(read @ 1..) = from.read(&mut chunk).await {
            all.extend_from_slice(&chunk[..read]);
            if !answer {
                let name = format!("home.{DOMAIN}");
                // The ClientHello, which holds the name, is at the start.
                let hello = &all[..all.len().min(4096)];
                let named = hello.windows(name.len()).any(|w| w == name.as_bytes());
                home.fetch_or(named, Ordering::SeqCst);
            } else if let Some(group) = chosen_group(&all)
                && !answered.swap(true, Ordering::SeqCst)
            {
                hellos
                    .lock()
                    .unwrap()
                    .push((home.load(Ordering::SeqCst), group));
            }
            seen.lock().unwrap().extend_from_slice(&chunk[..read]);
            if to.write_all(&chunk[..read]).await.is_err() {
                break;
            }
        }
        let _ = to.shutdown().await;
    };
    // Either side hanging up ends both, as a dying relay must end what it carried.
    tokio::select! {
        () = copy(outside_read, relay_write, seen.clone(), false) => {}
        () = copy(relay_read, outside_write, seen, true) => {}
    }
}

/// The relay and the recorder in front of it. Its public address is the recorder's.
struct PublicRelay {
    dir: TempDir,
    public: SocketAddr,
    behind: SocketAddr,
    /// Where the relay takes QUIC: a port of its own, with no TCP on it, so that whoever dials it is on QUIC.
    udp: std::net::UdpSocket,
    seen: Seen,
    hellos: Hellos,
    relay: Option<JoinHandle<()>>,
    recorder: JoinHandle<()>,
}

impl Drop for PublicRelay {
    fn drop(&mut self) {
        self.recorder.abort();
        if let Some(relay) = &self.relay {
            relay.abort();
        }
    }
}

impl PublicRelay {
    async fn start(ca: &pki::Authority) -> Self {
        let dir = tempfile::tempdir().unwrap();
        ca.issue(dir.path(), "relay", &[DOMAIN]);
        let (public, behind, seen) = (free_port(), free_port(), Seen::default());
        let listener = TcpListener::bind(public).await.unwrap();
        let hellos = Hellos::default();
        let (keeping, noting) = (seen.clone(), hellos.clone());
        let recorder = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            while let Ok((stream, _)) = listener.accept().await {
                connections.spawn(record(stream, behind, keeping.clone(), noting.clone()));
            }
        });
        let mut this = Self {
            dir,
            public,
            behind,
            udp: std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
            seen,
            hellos,
            relay: None,
            recorder,
        };
        this.run().await;
        this
    }

    async fn run(&mut self) {
        let [cert, key] = ["relay.pem", "relay.key"].map(|file| self.dir.path().join(file));
        let certificate = Arc::new(CertFiles::open(cert, key).unwrap());
        let names = Names::open(&self.dir.path().join("relay.db")).unwrap();
        let relay = Relay::new(DOMAIN, certificate, names, Limits::default()).unwrap();
        let listener = TcpListener::bind(self.behind).await.unwrap();
        let udp = self.udp.try_clone().unwrap();
        self.relay = Some(tokio::spawn(async move {
            let stop = std::future::pending();
            relay.serve(listener, Some(udp), stop).await.unwrap();
        }));
    }

    async fn restart(&mut self) {
        let relay = self.relay.take().unwrap();
        relay.abort();
        let _ = relay.await;
        self.run().await;
    }

    fn origin(&self, host: &str) -> String {
        format!("https://{host}:{}", self.public.port())
    }

    /// A home server that uses this relay, with its own certificate for `hosts`. It comes over TCP, past the recorder.
    async fn home(&self, ca: &pki::Authority, hosts: &[&str]) -> Server {
        let options = Options {
            roots: Some(Arc::new(ca.roots())),
            dial: Some(self.public),
            min_backoff: Duration::from_millis(50),
            max_backoff: Duration::from_millis(200),
            refused_backoff: Duration::from_secs(60),
            // Short enough to notice a cut quickly, long enough that a busy machine does not look like one.
            heartbeat: Duration::from_secs(2),
            head_start: None,
        };
        self.home_dialling(ca, hosts, options).await
    }

    async fn home_dialling(&self, ca: &pki::Authority, hosts: &[&str], options: Options) -> Server {
        let relay = self.origin(DOMAIN);
        Server::start_with(
            |config, dir| {
                // Open to the network, the admin API still answers nobody who comes through the relay.
                config.0.dashboard_access = DashboardAccess::Network as i32;
                let files = ca.issue(dir, "server", hosts);
                let path = |path: PathBuf| path.to_string_lossy().into_owned();
                config.0.certificate = Some(Certificate::Files(CertificateFiles {
                    cert: path(files.cert),
                    key: path(files.key),
                }));
                config.0.relay = Some(relay);
            },
            options,
        )
        .await
    }
}

fn trusting(ca: &pki::Authority) -> ClientConfig {
    ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(ca.roots())
        .with_no_client_auth()
}

async fn seen(server: &Server) -> Status {
    server.admin(Method::GET, "status", Ack {}).await
}

/// The dashboard's view, once `is` holds for it.
async fn status(server: &Server, what: &str, is: impl Fn(&Status) -> bool) -> Status {
    let found = tokio::time::timeout(PATIENCE, async {
        loop {
            let status = seen(server).await;
            if is(&status) {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    match found {
        Ok(status) => status,
        Err(_) => panic!("waited for {what}: {:?}", seen(server).await),
    }
}

/// What is wrong with reaching the server, or nothing.
fn problem(status: &Status) -> &str {
    match &status.reach {
        Some(Reach::Problem(message)) => message,
        _ => "",
    }
}

async fn online_at(server: &Server, address: &str) {
    status(server, address, |s| {
        matches!(s.reach, Some(Reach::Online(_))) && s.addresses == [address]
    })
    .await;
}

fn addresses_in(link: &str) -> Vec<String> {
    let code = link.strip_prefix("oniontato://join/").unwrap();
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, code);
    protocol::InviteLink::decode(bytes.unwrap().as_slice())
        .unwrap()
        .addresses
}

async fn invite_from_app(person: &Person, account: AccountId) -> String {
    person.act(
        account,
        OrgAction::CreateInvite {
            ttl_hours: None,
            uses: None,
            role: None,
        },
    );
    person
        .until("an invite link", |s| {
            in_account(s, account)?.new_invite_link.clone()
        })
        .await
}

/// The first file of the message that holds `text`, as `person` sees it now.
async fn file_message(
    person: &Person,
    account: AccountId,
    conversation: Id,
    text: &str,
) -> (Id, Id) {
    let message = person.reads(account, conversation, text).await;
    let Body::Text { files, .. } = &message.body else {
        panic!("not a text message");
    };
    (message.key, files[0].id)
}

/// A file of several chunks from one person to the other, checked byte for byte. Returns its size.
async fn send_a_file(
    (ann, a): (&Person, AccountId),
    (ben, b): (&Person, AccountId),
    direct: Id,
) -> u64 {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("potato-plan.bin");
    let contents: Vec<u8> = b"secret-plan "
        .iter()
        .copied()
        .cycle()
        .take(3 << 20)
        .collect();
    std::fs::write(&path, &contents).unwrap();
    ann.act(
        a,
        OrgAction::Send {
            conversation: direct,
            text: "secret-file".into(),
            reply_to: None,
            files: vec![path],
        },
    );
    let (message, file) = file_message(ben, b, direct, "secret-file").await;
    ben.act(
        b,
        OrgAction::Download {
            conversation: direct,
            message,
            file,
        },
    );
    let downloaded = ben
        .until("the download", |s| {
            let timeline = in_account(s, b)?.timelines.get(&direct)?;
            timeline.messages.iter().find_map(|m| match &m.body {
                Body::Text { files, .. } => files.iter().find_map(|f| match &f.transfer {
                    Transfer::Local(path) if f.id == file => Some(path.clone()),
                    _ => None,
                }),
                _ => None,
            })
        })
        .await;
    assert!(std::fs::read(downloaded).unwrap() == contents);
    contents.len() as u64
}

/// The push of a server's new address to whoever is signed in already.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_signed_in_before_the_relay_answered_learns_the_address() {
    let ca = pki::Authority::new();
    trust_test_root(&ca.der());
    let mut relay = PublicRelay::start(&ca).await;
    let gone = relay.relay.take().unwrap();
    gone.abort();
    let _ = gone.await;
    let host = format!("home.{DOMAIN}");
    let server = relay.home(&ca, &[&host]).await;
    let public = relay.origin(&host);

    let oda = Person::new("oda");
    let link = server.org("home").await;
    assert!(!addresses_in(&link).contains(&public));
    let o = oda.join(link).await;
    relay.run().await;
    online_at(&server, &public).await;

    // What the app now shares leads through the relay.
    tokio::time::timeout(PATIENCE, async {
        loop {
            oda.act(o, OrgAction::ShareLink);
            let shared = oda
                .until("a link", |s| in_account(s, o)?.new_invite_link.clone())
                .await;
            if addresses_in(&shared).first() == Some(&public) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the address arrives");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_with_no_open_port_works_through_a_relay_that_reads_nothing() {
    let ca = pki::Authority::new();
    trust_test_root(&ca.der());
    let mut relay = PublicRelay::start(&ca).await;
    let host = format!("home.{DOMAIN}");
    let server = relay.home(&ca, &[&host]).await;
    let public = relay.origin(&host);

    // Before there is an org there is no name to ask for.
    let waiting = status(&server, "the wait for an org", |s| !problem(s).is_empty()).await;
    let message = problem(&waiting);
    assert!(message.contains("Make an org"), "{message}");

    // Made before the relay answers, the owner's invite works on this computer only, and says so.
    let new = NewOrg {
        slug: "home".into(),
        name: "home".into(),
        description: String::new(),
    };
    let made: CreatedOrg = server.admin(Method::POST, "orgs", new).await;
    let owner_invite = made.owner_invite.unwrap();
    let warning = owner_invite.warning.unwrap();
    assert!(warning.contains("only works on the server's own computer"));
    let owner_link = owner_invite.link;

    online_at(&server, &public).await;
    let made: CreatedInvite = server
        .admin(Method::POST, "orgs/home/invites", NewInvite::default())
        .await;
    assert_eq!(made.warning, None);

    let (oda, ann, ben) = (Person::new("oda"), Person::new("ann"), Person::new("ben"));
    let o = oda.join(owner_link).await;
    // The owner's app joined on this computer, yet what it invites with leads through the relay.
    let link = invite_from_app(&oda, o).await;
    assert_eq!(addresses_in(&link), std::slice::from_ref(&public));
    let a = ann.join(link.clone()).await;
    let b = ben.join(server.invite("home").await).await;
    for (who, account) in [(&ann, a), (&ben, b)] {
        who.until("the relay's address", |s| {
            (in_account(s, account)?.address == public).then_some(())
        })
        .await;
    }

    // A relay carries the app's traffic and no call: ann, who came through it, is told before she calls.
    ann.until("calls may not connect from here", |s| {
        in_account(s, a)?.calls_may_fail.then_some(())
    })
    .await;

    let ben_id = ann.member(a, "ben").await;
    ann.act(a, OrgAction::OpenDirect(ben_id));
    let direct = ann
        .conversation(a, "the direct chat", |c| c.kind == ConversationKind::Direct)
        .await;
    ann.say(a, direct, "secret-one");
    ben.conversation(b, "ben's keys", |c| {
        c.id == direct && c.membership == Membership::Joined
    })
    .await;
    ben.reads(b, direct, "secret-one").await;
    ben.say(b, direct, "secret-two");
    ann.reads(a, direct, "secret-two").await;

    // A file of several chunks, up through the relay and down again.
    let to_home = || {
        let hellos = relay.hellos.lock().unwrap();
        hellos.iter().filter(|(home, _)| *home).count()
    };
    let before_the_file = to_home();
    let size = send_a_file((&ann, a), (&ben, b), direct).await;
    // What came through the relay is counted as such, up and down.
    let live: Live = server.admin(Method::GET, "live", Ack {}).await;
    let split = |traffic: Traffic| {
        let split = live.splits.iter().find(|s| s.traffic == traffic as i32);
        split.and_then(|s| s.total).unwrap()
    };
    let relayed = split(Traffic::Relay);
    assert!(relayed.up > size && relayed.down > size, "{relayed:?}");
    // The certificate that was served is the one whose end Health tells.
    let health: Health = server.admin(Method::GET, "health", Ack {}).await;
    let check = |title: &str| {
        let check = health.checks.iter().find(|c| c.title == title);
        check.unwrap_or_else(|| panic!("no {title}: {health:?}"))
    };
    assert_eq!(check("Relay").state(), CheckState::Fine);
    assert!(
        check("Certificate").at > Some(server.app.now()),
        "{health:?}"
    );

    // Measured on the wire: the server's connection to the relay, the apps' sockets to the server and the connections
    // the file went up and down on all agreed on the post-quantum key exchange.
    assert!(
        to_home() >= before_the_file + 2,
        "the file had connections of its own"
    );
    {
        let hellos = relay.hellos.lock().unwrap();
        assert!(hellos.iter().any(|(home, _)| !home), "server to relay");
        assert!(
            hellos.iter().all(|(_, group)| *group == HYBRID),
            "{hellos:x?}"
        );
    }

    // The admin API is for this computer; nobody gets to it through the relay, token or not.
    let http = reqwest::Client::builder()
        .add_root_certificate(reqwest::Certificate::from_der(&ca.der()).unwrap())
        .build()
        .unwrap();
    let token = oniontato_server::admin::token(server.dir.path()).unwrap();
    for path in ["status", "orgs", "config"] {
        let answer = http
            .get(format!("{public}/admin/api/{path}"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), reqwest::StatusCode::FORBIDDEN, "{path}");
    }

    // The relay dies and comes back: both sides find each other again and nothing is lost.
    relay.restart().await;
    ann.say(a, direct, "secret-after-the-restart");
    ben.reads(b, direct, "secret-after-the-restart").await;

    let seen = relay.seen.lock().unwrap();
    let holds = |needle: &[u8]| seen.windows(needle.len()).any(|w| w == needle);
    assert!(holds(host.as_bytes()), "the relay reads the server name");
    let code = link.strip_prefix("oniontato://join/").unwrap();
    for needle in [
        "secret-",
        "potato-plan",
        "HTTP/1.1",
        "/v2/",
        "Bearer",
        code,
        &token,
    ] {
        assert!(!holds(needle.as_bytes()), "the relay saw {needle:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_connection_is_told_the_certificate_it_was_served() {
    let ca = pki::Authority::new();
    let relay = PublicRelay::start(&ca).await;
    let host = format!("home.{DOMAIN}");
    let hosts = [host.as_str(), "localhost"];
    let server = relay.home(&ca, &hosts).await;
    server.org("home").await;
    online_at(&server, &relay.origin(&host)).await;

    let direct: SocketAddr = server.app.cfg.listen.parse().unwrap();
    for origin in [
        format!("wss://localhost:{}", direct.port()),
        format!("wss://{host}:{}", relay.public.port()),
    ] {
        let connect = || async {
            let url = format!("{origin}{}", protocol::WS_PATH);
            let tls = Connector::Rustls(Arc::new(trusting(&ca)));
            let (ws, _) =
                tokio_tungstenite::connect_async_tls_with_config(url, None, false, Some(tls))
                    .await
                    .unwrap();
            ws
        };
        let served = |ws: &tokio_tungstenite::WebSocketStream<_>| {
            let tokio_tungstenite::MaybeTlsStream::Rustls(tls) = ws.get_ref() else {
                panic!("no TLS");
            };
            let certificate: &CertificateDer<'_> = &tls.get_ref().1.peer_certificates().unwrap()[0];
            Sha256::digest(certificate).to_vec()
        };
        let before = connect().await;
        // The certificate is renewed while the first connection is open.
        let renewed = ca.issue(server.dir.path(), "server", &hosts);
        let after = connect().await;
        assert_eq!(served(&after), Sha256::digest(&renewed.leaf).to_vec());
        assert_ne!(served(&before), served(&after), "{origin}");

        for mut ws in [before, after] {
            let expected = served(&ws);
            let hello = protocol::Hello {
                protocol_version: protocol::PROTOCOL_VERSION,
                org: "home".into(),
                client_nonce: vec![5; 32].into(),
                // The same place as the app writes it.
                address: origin.replacen("ws", "http", 1),
                ..Default::default()
            };
            let frame = protocol::ClientFrame {
                request_id: 1,
                body: Some(client_frame::Body::Hello(hello)),
            };
            ws.send(Message::Binary(frame.encode_to_vec().into()))
                .await
                .unwrap();
            let answer = tokio::time::timeout(PATIENCE, ws.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let frame = protocol::ServerFrame::decode(answer.into_data()).unwrap();
            let Some(server_frame::Body::Challenge(challenge)) = frame.body else {
                panic!("not a challenge: {:?}", frame.body);
            };
            assert_eq!(challenge.tls_cert_sha256.to_vec(), expected, "{origin}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_taken_name_is_explained_and_another_org_name_is_followed() {
    let ca = pki::Authority::new();
    let relay = PublicRelay::start(&ca).await;
    let first_host = format!("home.{DOMAIN}");
    let second_hosts = [format!("home.{DOMAIN}"), format!("spud.{DOMAIN}")];
    let first = relay.home(&ca, &[&first_host]).await;
    first.org("home").await;
    online_at(&first, &relay.origin(&first_host)).await;

    let second = relay.home(&ca, &[&second_hosts[0], &second_hosts[1]]).await;
    second.org("home").await;
    let status = status(&second, "the refusal", |s| problem(s).contains("refused")).await;
    let message = problem(&status);
    for part in ["“home”", "belongs to another server", "another short name"] {
        assert!(message.contains(part), "{message}");
    }
    let local = format!(
        "http://localhost:{}",
        second.app.cfg.listen.rsplit(':').next().unwrap()
    );
    assert_eq!(status.addresses, [local]);

    second.org("spud").await;
    let _: Ack = second.admin(Method::DELETE, "orgs/home", Ack {}).await;
    online_at(&second, &relay.origin(&second_hosts[1])).await;
    let link = second.invite("spud").await;
    assert_eq!(addresses_in(&link), [relay.origin(&second_hosts[1])]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invite_from_a_server_without_a_public_address_says_so() {
    let server = Server::start().await;
    server.org("home").await;
    let made: CreatedInvite = server
        .admin(Method::POST, "orgs/home/invites", NewInvite::default())
        .await;
    let warning = made.warning.unwrap();
    assert!(warning.contains("no public address"), "{warning}");

    // An invite made in the app says it too.
    let owner = server.org("away").await;
    let ann = Person::new("ann");
    let a = ann.join(owner).await;
    invite_from_app(&ann, a).await;
    ann.until("the warning", |s| {
        s.notices
            .iter()
            .any(|n| n.problem && n.text.contains("no public address"))
            .then_some(())
    })
    .await;
}

/// The server's own connection over QUIC: everything a person does goes through it, and a server that stops says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_reaches_its_relay_over_quic() {
    let ca = pki::Authority::new();
    trust_test_root(&ca.der());
    let relay = PublicRelay::start(&ca).await;
    let host = format!("home.{DOMAIN}");
    let options = Options {
        roots: Some(Arc::new(ca.roots())),
        dial: Some(relay.udp.local_addr().unwrap()),
        // Long, so that nothing here is noticed by its silence.
        heartbeat: Duration::from_secs(30),
        ..Options::default()
    };
    let mut server = relay.home_dialling(&ca, &[&host], options).await;
    let public = relay.origin(&host);
    server.org("home").await;
    online_at(&server, &public).await;

    let (ann, ben) = (Person::new("ann"), Person::new("ben"));
    let a = ann.join(server.invite("home").await).await;
    let b = ben.join(server.invite("home").await).await;
    let ben_id = ann.member(a, "ben").await;
    ann.act(a, OrgAction::OpenDirect(ben_id));
    let direct = ann
        .conversation(a, "the direct chat", |c| c.kind == ConversationKind::Direct)
        .await;
    ann.say(a, direct, "over-quic");
    ben.conversation(b, "ben's keys", |c| {
        c.id == direct && c.membership == Membership::Joined
    })
    .await;
    ben.reads(b, direct, "over-quic").await;
    send_a_file((&ann, a), (&ben, b), direct).await;

    // The relay is told that the server went, so its visitors are turned away at once rather than left waiting.
    server.end().await;
    let http = reqwest::Client::builder()
        .add_root_certificate(reqwest::Certificate::from_der(&ca.der()).unwrap())
        .pool_max_idle_per_host(0)
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    tokio::time::timeout(PATIENCE, async {
        loop {
            match http.get(format!("{public}/v2/key")).send().await {
                Err(error) if !error.is_timeout() => return,
                _ => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
    })
    .await
    .expect("visitors are turned away");
}

/// A server that has no org yet has no name to ask for, and stops all the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_waiting_for_an_org_stops() {
    let ca = pki::Authority::new();
    let relay = PublicRelay::start(&ca).await;
    let mut server = relay.home(&ca, &[&format!("home.{DOMAIN}")]).await;
    status(&server, "the wait for an org", |s| !problem(s).is_empty()).await;
    server.end().await;
}
