//! A server without a domain: its own certificate, which no authority vouches for and only its signature makes good.

mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use common::{
    PATIENCE, Person, Seat, Server, a_file_arrives, content, free_port, kit_file, lan, make_kit,
    read_invite, readdressed, use_kit,
};
use futures::{SinkExt as _, StreamExt as _};
use mainline::async_dht::AsyncDht;
use mainline::{Dht, MutableItem, SigningKey, Testnet};
use oniontato_admin_api::{Direct, Live, MemberChange, MemberRow, member_change};
use oniontato_client_core::action::OrgAction;
use oniontato_client_core::state::{Connection, Join, Privacy, Transfer};
use oniontato_client_core::{Action, use_test_directory};
use oniontato_policy::{Value as Setting, keys};
use oniontato_protocol::directory::{ENTRY, open, seal};
use oniontato_protocol::{
    Ack, ClientFrame, Directory, DirectoryEntry, ModerationAction, WS_PATH, client_frame,
    prost::Message as _,
};
use oniontato_server::app::system_ms;
use oniontato_server::directory::Nodes;
use rcgen::{CertificateParams, KeyPair};
use reqwest::Method;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio_rustls::{TlsAcceptor, TlsConnector};
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::{accept_async, client_async, tungstenite::Message as Frame};

/// The server's own certificate, as it keeps it.
const OWN_CERTIFICATE: &str = "own-cert.pem";

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// TLS as somebody else would speak it: a certificate of their own, for the same address.
fn somebody_else() -> TlsAcceptor {
    let key = KeyPair::generate().unwrap();
    let certificate = CertificateParams::new(["127.0.0.1".to_owned()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let config = rustls::ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.der().clone()],
            PrivateKeyDer::from_pem(
                rustls::pki_types::pem::SectionKind::PrivateKey,
                key.serialize_der(),
            )
            .unwrap(),
        )
        .unwrap();
    TlsAcceptor::from(Arc::new(config))
}

/// Chat and files, at an address nothing but the server's own signature vouches for, also after a restart.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_a_domain_is_reached_at_its_address() {
    for host in ["127.0.0.1", "[::1]"] {
        let dir = tempfile::tempdir().unwrap();
        let port = free_port();
        let listen = format!("{host}:{port}");
        let mut server = Server::start_in(
            dir,
            port,
            |config, _| config.0.listen = listen.clone(),
            Default::default(),
        )
        .await;
        let origin = format!("https://{listen}");
        let ann = Seat::new("ann", readdressed(&server.org("home").await, &origin)).await;
        let ben = Seat::new("ben", readdressed(&server.invite("home").await, &origin)).await;
        a_file_arrives(
            &ann,
            &ben,
            ["ann", "ben"],
            "boil, then mash",
            b"boil, then mash",
        )
        .await;
        let certificate = read(server.dir.path());
        server.restart().await;
        assert_eq!(
            read(server.dir.path()),
            certificate,
            "it keeps its certificate"
        );
        a_file_arrives(
            &ben,
            &ann,
            ["ben", "ann"],
            "salt to taste",
            b"salt to taste",
        )
        .await;
    }
}

fn read(dir: &Path) -> Vec<u8> {
    std::fs::read(dir.join(OWN_CERTIFICATE)).unwrap()
}

/// How the one in between gets what it shows the app.
#[derive(Clone, Copy)]
enum Behind {
    /// TLS to the server too, so the server signs its own certificate.
    Tls,
    /// Plain, as a proxy on the server's computer: the server signs no certificate.
    Forwarded,
    /// Plain, saying nothing.
    Plain,
}

/// Somebody between the app and the server, with a certificate of their own. They keep what the app sent them.
struct Between {
    origin: String,
    heard: Arc<Mutex<Vec<client_frame::Body>>>,
    task: JoinHandle<()>,
}

impl Drop for Between {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Between {
    async fn start(server: &Server, behind: Behind) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("https://{}", listener.local_addr().unwrap());
        let heard = Arc::new(Mutex::new(Vec::new()));
        let (to, dir) = (server.app.cfg.listen.clone(), server.dir.path().to_owned());
        let tls = somebody_else();
        let task = tokio::spawn({
            let heard = heard.clone();
            async move {
                let mut open = JoinSet::new();
                while let Ok((app, _)) = listener.accept().await {
                    let (tls, to, dir, heard) =
                        (tls.clone(), to.clone(), dir.clone(), heard.clone());
                    open.spawn(async move {
                        let app = accept_async(tls.accept(app).await.unwrap()).await.unwrap();
                        let tcp = TcpStream::connect(&to).await.unwrap();
                        let mut request =
                            format!("ws://{to}{WS_PATH}").into_client_request().unwrap();
                        match behind {
                            Behind::Tls => {
                                let mut roots = rustls::RootCertStore::empty();
                                let own = CertificateDer::from_pem_slice(&read(&dir)).unwrap();
                                roots.add(own).unwrap();
                                let config =
                                    rustls::ClientConfig::builder_with_provider(provider())
                                        .with_safe_default_protocol_versions()
                                        .unwrap()
                                        .with_root_certificates(roots)
                                        .with_no_client_auth();
                                let name = ServerName::try_from("oniontato.invalid").unwrap();
                                let tls = TlsConnector::from(Arc::new(config));
                                let server = tls.connect(name, tcp).await.unwrap();
                                carry(app, client_async(request, server).await.unwrap().0, heard)
                                    .await;
                            }
                            Behind::Forwarded | Behind::Plain => {
                                if matches!(behind, Behind::Forwarded) {
                                    let visitor = "203.0.113.7".parse().unwrap();
                                    request.headers_mut().insert("x-forwarded-for", visitor);
                                }
                                carry(app, client_async(request, tcp).await.unwrap().0, heard)
                                    .await;
                            }
                        }
                    });
                }
            }
        });
        Self {
            origin,
            heard,
            task,
        }
    }
}

async fn carry<A, B>(
    mut app: tokio_tungstenite::WebSocketStream<A>,
    mut server: tokio_tungstenite::WebSocketStream<B>,
    heard: Arc<Mutex<Vec<client_frame::Body>>>,
) where
    A: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    B: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    loop {
        tokio::select! {
            up = app.next() => {
                let Some(Ok(Frame::Binary(bytes))) = up else { return };
                let frame = ClientFrame::decode(bytes.clone()).unwrap();
                heard.lock().unwrap().extend(frame.body);
                server.send(Frame::Binary(bytes)).await.unwrap();
            }
            down = server.next() => {
                let Some(Ok(down)) = down else { return };
                // The app may be gone already.
                if app.send(down).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// Why joining failed. Nothing of an account stays.
async fn refused(link: String) -> String {
    let person = Person::new("eve");
    person.client.send(Action::Join {
        link,
        username: "eve".into(),
        display_name: "eve".into(),
        rules: String::new(),
        session_only: false,
    });
    let why = person
        .until("the refusal", |s| match &s.join {
            Join::Preview { problem, .. } => problem.clone(),
            Join::Failed { message } => Some(message.clone()),
            _ => None,
        })
        .await;
    assert!(person.client.state().accounts.is_empty());
    why
}

/// An unknown certificate is good only when the server signed that very one, and only for an address. Until then the
/// app says hello and nothing else: no invite code, no name, no key.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_in_between_passes_for_the_server() {
    const SIGNED: &str = "not the one it signed";
    let server = Server::start().await;
    let link = server.org("home").await;
    for (name, behind) in [
        ("TLS on both sides", Behind::Tls),
        ("a proxy the server knows of: no hash", Behind::Forwarded),
        ("plain behind: no hash", Behind::Plain),
    ] {
        let between = Between::start(&server, behind).await;
        let why = refused(readdressed(&link, &between.origin)).await;
        assert!(why.contains(SIGNED), "{name}: {why}");
        let heard = between.heard.lock().unwrap();
        let hello = |frame: &client_frame::Body| matches!(frame, client_frame::Body::Hello(_));
        assert!(
            !heard.is_empty() && heard.iter().all(hello),
            "{name}: {heard:?}"
        );
    }
    // A name has authorities to vouch for it: an unknown certificate stays refused.
    let port = server.app.cfg.listen.parse::<SocketAddr>().unwrap().port();
    let why = refused(readdressed(&link, &format!("https://localhost:{port}"))).await;
    assert!(why.contains("Not connected"), "{why}");
}

/// Passes everything through, until told to answer new connections itself.
struct Swapping {
    origin: String,
    swapped: Arc<AtomicBool>,
    /// What the app said under the swapped certificate.
    taken: Arc<Mutex<Vec<u8>>>,
    /// How often it came.
    tried: Arc<Mutex<u32>>,
    task: JoinHandle<()>,
}

impl Drop for Swapping {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Swapping {
    async fn start(server: &Server) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("https://{}", listener.local_addr().unwrap());
        let swapped = Arc::new(AtomicBool::new(false));
        let taken = Arc::new(Mutex::new(Vec::new()));
        let tried = Arc::new(Mutex::new(0));
        let (to, tls) = (server.app.cfg.listen.clone(), somebody_else());
        let task = tokio::spawn({
            let (swapped, taken, tried) = (swapped.clone(), taken.clone(), tried.clone());
            async move {
                let mut open = JoinSet::new();
                while let Ok((mut app, _)) = listener.accept().await {
                    if !swapped.load(Ordering::SeqCst) {
                        let to = to.clone();
                        open.spawn(async move {
                            let mut server = TcpStream::connect(to).await.unwrap();
                            let _ = tokio::io::copy_bidirectional(&mut app, &mut server).await;
                        });
                        continue;
                    }
                    let (tls, taken, tried) = (tls.clone(), taken.clone(), tried.clone());
                    open.spawn(async move {
                        if let Ok(mut app) = tls.accept(app).await {
                            let mut said = [0; 1024];
                            if let Ok(read) = app.read(&mut said).await {
                                taken.lock().unwrap().extend_from_slice(&said[..read]);
                            }
                            let _ = app.shutdown().await;
                        }
                        *tried.lock().unwrap() += 1;
                    });
                }
            }
        });
        Self {
            origin,
            swapped,
            taken,
            tried,
            task,
        }
    }
}

/// File transfers accept the certificate the socket proved and no other, up or down.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_transfer_to_a_swapped_certificate_says_nothing() {
    let server = Server::start().await;
    let between = Swapping::start(&server).await;
    let origin = format!("https://{}", server.app.cfg.listen);
    let ann = Seat::new("ann", readdressed(&server.org("home").await, &origin)).await;
    let ben = Seat::new(
        "ben",
        readdressed(&server.invite("home").await, &between.origin),
    )
    .await;
    let direct = ann.direct("ben").await;
    assert_eq!(ben.direct("ann").await, direct);
    // From here on, what ben's app opens ends at somebody else; his socket is open already.
    between.swapped.store(true, Ordering::SeqCst);

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("recipe.txt");
    std::fs::write(&path, "boil, then mash").unwrap();
    let send = |text: &str| OrgAction::Send {
        conversation: direct,
        text: text.into(),
        reply_to: None,
        files: vec![path.clone()],
    };
    ann.act(send("down"));
    let message = ben.reads(direct, "down").await;
    let (file, _) = content(&message).unwrap();
    ben.act(OrgAction::Download {
        conversation: direct,
        message: message.key,
        file,
    });
    ben.sees("the download to fail", |a| {
        let messages = &a.timelines.get(&direct)?.messages;
        let message = messages.iter().find(|m| common::said(m) == Some("down"))?;
        matches!(content(message)?.1, Transfer::Failed(_)).then_some(())
    })
    .await;
    let before = *between.tried.lock().unwrap();
    ben.act(send("up"));
    tokio::time::timeout(PATIENCE, async {
        while *between.tried.lock().unwrap() == before {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the upload tries");
    assert_eq!(*between.taken.lock().unwrap(), b"");
}

/// A network of the directory's kind on this computer, which the server posts in and the apps ask.
struct Network(Testnet, AsyncDht);

impl Network {
    fn new() -> Self {
        let network = Testnet::builder(5).build().unwrap();
        use_test_directory(&network.bootstrap);
        // A stranger to every server, who only asks.
        let asking = Dht::builder()
            .bootstrap(&network.bootstrap)
            .bind_address(Ipv4Addr::LOCALHOST)
            .build()
            .unwrap()
            .as_async();
        Self(network, asking)
    }

    /// The addresses in the entry as a stranger who was given `directory` finds it now.
    async fn says(&self, directory: &Directory) -> Vec<String> {
        let key: [u8; 32] = directory.key.as_ref().try_into().unwrap();
        let item = self.1.get_mutable_most_recent(&key, None).await;
        let entry = item.and_then(|item| {
            assert_eq!(item.value().len(), ENTRY, "every entry has one size");
            open(&directory.reading_key, &key, item.value(), system_ms())
        });
        entry.map_or_else(Vec::new, |entry| entry.addresses)
    }

    /// Waits until the entry leads to `address`.
    async fn has(&self, directory: &Directory, address: &str) {
        tokio::time::timeout(PATIENCE, async {
            while self.says(directory).await != [address] {}
        })
        .await
        .expect("the entry is posted");
    }

    /// The keys of an invite nobody uses, once they lead to `address`. Made before anyone joins it is posted after
    /// everyone's entries, so that when it leads somewhere new, theirs do too.
    async fn probe(&self, server: &Server, address: &str) -> Directory {
        let invite = read_invite(&server.invite("home").await);
        let directory = invite.directory.expect("where to look");
        self.has(&directory, address).await;
        directory
    }

    /// Puts a server where apps on other computers would reach it: the owner's choice, a new port, posting.
    async fn opened(&self, server: &mut Server) -> String {
        let port = free_port();
        let origin = format!("https://{}", SocketAddr::new(lan(), port));
        server
            .restart_as(|config| {
                config.0.listen = format!("0.0.0.0:{port}");
                config.0.public_origins = vec![origin.clone()];
                config.0.direct = Direct::Router as i32;
            })
            .await;
        let nodes = Nodes::At(self.0.bootstrap.clone());
        server.app.directory.post_to(nodes);
        origin
    }
}

/// An app that was away while the server's address changed finds it again, and so does an invite made before.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_moved_is_found_again() {
    let network = Network::new();
    let mut server = Server::start().await;
    let closed = server.org("home").await;
    assert_eq!(read_invite(&closed).directory, None, "nobody is let in yet");

    let first = network.opened(&mut server).await;
    let probe = network.probe(&server, &first).await;
    let mut ann = Seat::new("ann", server.invite("home").await).await;
    let old_invite = server.invite("home").await;
    ann.person.stop();

    let second = network.opened(&mut server).await;
    network.has(&probe, &second).await;
    ann.person.start();
    let ben = Seat::new("ben", old_invite).await;
    ann.sees("being online again, and ben", |a| {
        let ben = a.members.values().any(|m| m.username == "ben");
        (a.connection == Connection::Online && ben).then_some(())
    })
    .await;
    a_file_arrives(&ben, &ann, ["ben", "ann"], "found you", b"found you").await;
}

/// A kit holds where to look too: every address in it can be out of date, and the device that made it signed out.
#[tokio::test(flavor = "multi_thread")]
async fn a_kit_finds_a_server_that_has_moved_since_it_was_made() {
    let network = Network::new();
    let mut server = Server::start().await;
    server.org("home").await;
    let first = network.opened(&mut server).await;
    let probe = network.probe(&server, &first).await;
    let ann = Seat::new("ann", server.invite("home").await).await;
    let (_dir, path) = kit_file();
    let code = make_kit(&ann.person, &path).await;
    ann.act(OrgAction::SignOut);
    let mut signed_out = false;
    while !signed_out {
        let sql = "SELECT EXISTS (SELECT 1 FROM devices WHERE revoked_at IS NOT NULL)";
        let read = server
            .app
            .db
            .read(move |c| Ok(c.query_row(sql, [], |row| row.get(0))?));
        signed_out = read.await.unwrap();
        tokio::task::yield_now().await;
    }

    let second = network.opened(&mut server).await;
    network.has(&probe, &second).await;
    let new = Person::new("ann");
    let account = use_kit(&new, &path, &code, false).await[0];
    new.until("being signed in where the server is now", |s| {
        let a = s.accounts.iter().find(|a| a.id == account)?;
        (a.connection == Connection::Online).then_some(())
    })
    .await;
}

/// The org's link without an invite, as the app shares it now.
async fn shared(who: &Seat) -> String {
    who.act(OrgAction::ForgetInviteLink);
    who.sees("no link", |a| a.new_invite_link.is_none().then_some(()))
        .await;
    who.act(OrgAction::ShareLink);
    who.sees("a link", |a| a.new_invite_link.clone()).await
}

/// An invite the app makes.
async fn invited(who: &Seat) -> String {
    who.act(OrgAction::ForgetInviteLink);
    who.sees("no link", |a| a.new_invite_link.is_none().then_some(()))
        .await;
    who.act(OrgAction::CreateInvite {
        ttl_hours: None,
        uses: None,
        role: None,
    });
    who.sees("an invite", |a| a.new_invite_link.clone()).await
}

/// How often the server has turned a sign-in away.
async fn refusals(server: &Server) -> u64 {
    let live: Live = server.admin(Method::GET, "live", Ack {}).await;
    live.sign_ins_refused
}

async fn kick(server: &Server, username: &str) {
    let change = MemberChange {
        change: Some(member_change::Change::Moderate(
            ModerationAction::Kick as i32,
        )),
    };
    let path = format!("orgs/home/members/{username}");
    let _: MemberRow = server.admin(Method::POST, &path, change).await;
}

/// Whoever is removed finds nothing newer. Who was away through the removals finds the server, and so do an invite a
/// member made and somebody waiting to be let in.
#[tokio::test(flavor = "multi_thread")]
async fn a_removed_member_loses_the_way_and_the_others_keep_it() {
    let network = Network::new();
    let mut server = Server::start().await;
    let owner = server.org("home").await;
    let first = network.opened(&mut server).await;
    let probe = network.probe(&server, &first).await;
    let mut ann = Seat::new("ann", readdressed(&owner, &first)).await;
    let mut bob = Seat::new("bob", server.invite("home").await).await;
    let cyd = Seat::new("cyd", server.invite("home").await).await;

    // An invite holds keys of its own, not those of who made it.
    let (made, other) = (invited(&ann).await, invited(&ann).await);
    let key = |link: &str| read_invite(link).directory.expect("where to look").key;
    let link = shared(&ann).await;
    assert_ne!(key(&made), key(&other));
    assert_ne!(key(&made), key(&link));

    ann.set(&[(keys::JOINING_MODE, Setting::Text("approval".into()))])
        .await;
    let mut wes = Person::new("wes");
    wes.client.send(Action::Join {
        link: link.clone(),
        username: "wes".into(),
        display_name: "wes".into(),
        rules: String::new(),
        session_only: false,
    });
    let waiting = wes
        .until("waiting", |s| {
            let a = s
                .accounts
                .iter()
                .find(|a| a.connection == Connection::Waiting);
            a.map(|a| a.id)
        })
        .await;
    wes.stop();

    // The link changes with a removal, and whoever is signed in is told.
    bob.person.stop();
    kick(&server, "cyd").await;
    drop(cyd);
    tokio::time::timeout(PATIENCE, async {
        while key(&shared(&ann).await) == key(&link) {}
    })
    .await
    .expect("another link");
    let new_link = shared(&ann).await;
    ann.person.stop();
    kick(&server, "bob").await;

    let second = network.opened(&mut server).await;
    network.has(&probe, &second).await;
    let at = |link: &str| read_invite(link).directory.expect("where to look");
    // Each removal ended the link shared before it.
    for old in [&link, &new_link] {
        assert_ne!(network.says(&at(old)).await, [second.as_str()]);
    }

    ann.person.start();
    ann.sees("being online again", |a| {
        (a.connection == Connection::Online).then_some(())
    })
    .await;
    network.has(&at(&shared(&ann).await), &second).await;
    let dee = Seat::new("dee", made).await;
    dee.id("ann").await;

    wes.start();
    let request = ann
        .sees("wes waiting", |a| {
            let asked = a.join_requests.iter().find(|r| r.username == "wes");
            asked.map(|r| r.id)
        })
        .await;
    ann.act(OrgAction::AnswerJoinRequest {
        request,
        accept: true,
    });
    wes.until("being let in", |s| {
        let a = s.accounts.iter().find(|a| a.id == waiting)?;
        (a.connection == Connection::Online).then_some(())
    })
    .await;

    // Everything is posted and others found it. The removed one looks and finds no one: had it reached the server, it
    // would have been refused there.
    let refused_before = refusals(&server).await;
    bob.person.start();
    for (what, over) in [("a round that looks", false), ("its end", true)] {
        bob.sees(what, |a| {
            ((a.connection != Connection::Connecting) == over).then_some(())
        })
        .await;
    }
    assert_eq!(refusals(&server).await, refused_before);
}

/// At the private level the app asks nobody where the server went until the person says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_private_app_looks_only_when_asked() {
    let network = Network::new();
    let mut server = Server::start().await;
    server.org("home").await;
    let first = network.opened(&mut server).await;
    let probe = network.probe(&server, &first).await;
    let mut ann = Seat::new("ann", server.invite("home").await).await;
    let mut settings = ann.person.client.state().settings.clone();
    settings.privacy = Privacy::Private;
    ann.person
        .client
        .send(Action::ChangeSettings(settings.clone()));
    ann.person
        .until("the private level", |s| {
            (s.settings == settings).then_some(())
        })
        .await;
    ann.person.stop();
    let moved = network.opened(&mut server).await;
    network.has(&probe, &moved).await;
    ann.person.start();
    // A round that looked would have ended online.
    ann.sees("being offline", |a| {
        (a.connection == Connection::Offline).then_some(())
    })
    .await;
    ann.act(OrgAction::LookForServer);
    ann.sees("being online again", |a| {
        (a.connection == Connection::Online).then_some(())
    })
    .await;
}

/// A host who keeps the home address private is posted nowhere, and no invite says where to look.
#[tokio::test(flavor = "multi_thread")]
async fn a_host_who_keeps_the_address_private_is_not_posted() {
    let network = Network::new();
    let mut server = Server::start().await;
    server.org("home").await;
    server
        .restart_as(|config| config.0.keep_address_private = true)
        .await;
    network.opened(&mut server).await;
    let link = server.invite("home").await;
    assert_eq!(read_invite(&link).directory, None);
    let ann = Seat::new("ann", link).await;
    ann.id("ann").await;
}

/// The entry is a hint only: one that points at somebody else leads to nobody, also when whoever wrote it chose the
/// keys, as anyone who hands over a link can.
#[tokio::test(flavor = "multi_thread")]
async fn a_false_entry_leads_to_nobody() {
    let network = Network::new();
    let mut server = Server::start().await;
    server.org("home").await;
    network.opened(&mut server).await;
    let mut invite = read_invite(&server.invite("home").await);
    // Somebody else's server.
    let mut other = Server::start().await;
    other.org("home").await;
    let elsewhere = network.opened(&mut other).await;
    server.stop().await;
    let signer = SigningKey::from_bytes(&[7; 32]);
    let key = signer.verifying_key().to_bytes();
    let directory = Directory {
        key: key.to_vec().into(),
        reading_key: vec![8; 32].into(),
    };
    let entry = DirectoryEntry {
        addresses: vec![elsewhere.clone()],
        time: system_ms(),
    };
    let sealed = seal(&directory.reading_key, &key, entry, [1; 24]).unwrap();
    let item = MutableItem::new(signer, &sealed, system_ms() / 1000, None);
    network.1.put_mutable(item, None).await.unwrap();
    network.has(&directory, &elsewhere).await;

    invite.directory = Some(directory);
    let link = format!(
        "oniontato://join/{}",
        URL_SAFE_NO_PAD.encode(invite.encode_to_vec())
    );
    let why = refused(link).await;
    assert!(why.contains("Not connected"), "{why}");
}
