//! A real relay, real tunnels and TLS visitors, all on loopback. The home side is the tunnel crate as the server uses
//! it, with a small service behind it in place of the server.

#![allow(clippy::unwrap_used)]

#[path = "../../../tests/e2e/tests/common/pki.rs"]
mod pki;
#[path = "../../../tests/e2e/tests/common/quic.rs"]
mod quic;

use std::net::{SocketAddr, UdpSocket};
use std::path::Path;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use oniontato_relay::{Limits, Names, Relay};
use oniontato_tunnel::certs::CertFiles;
use oniontato_tunnel::mux::{self, MuxStream, Opener};
use oniontato_tunnel::wire::{self, Refusal};
use oniontato_tunnel::{Client, Keys, Options, Status, TunnelConfig};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ServerConfig};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, oneshot};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{sleep, timeout};
use tokio_rustls::{TlsAcceptor, TlsConnector, client, server};

const DOMAIN: &str = "relay.test";
const ACME: &[u8] = b"acme-tls/1";
const PATIENCE: Duration = Duration::from_secs(20);
/// What a home server gets to try: QUIC first, or TCP alone, as a server from before QUIC does.
const CARRIERS: [(&str, Option<Duration>); 2] =
    [("QUIC", Some(Duration::from_secs(1))), ("TCP", None)];

/// A TCP listener and a UDP socket on one port number of this computer.
fn both_ports() -> (std::net::TcpListener, UdpSocket) {
    loop {
        let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        if let Ok(udp) = UdpSocket::bind(tcp.local_addr().unwrap()) {
            tcp.set_nonblocking(true).unwrap();
            udp.set_nonblocking(true).unwrap();
            return (tcp, udp);
        }
    }
}

struct World {
    dir: tempfile::TempDir,
    ca: pki::Authority,
    listener: std::net::TcpListener,
    address: SocketAddr,
    limits: Limits,
    relay: Option<JoinHandle<()>>,
    /// Stops the running relay cleanly.
    stop: Option<oneshot::Sender<()>>,
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(relay) = &self.relay {
            relay.abort();
        }
    }
}

impl World {
    async fn start(limits: Limits) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let ca = pki::Authority::new();
        ca.issue(dir.path(), "relay", &[DOMAIN]);
        // Held for as long as the world lasts, so that a restarted relay finds its port still its own.
        let (listener, _) = both_ports();
        let address = listener.local_addr().unwrap();
        let mut world = Self {
            dir,
            ca,
            listener,
            address,
            limits,
            relay: None,
            stop: None,
        };
        world.run().await;
        world
    }

    fn names(&self) -> Names {
        Names::open(&self.dir.path().join("relay.db")).unwrap()
    }

    async fn run(&mut self) {
        let [cert, key] = ["relay.pem", "relay.key"].map(|file| self.dir.path().join(file));
        let certificate = Arc::new(CertFiles::open(cert, key).unwrap());
        let relay = Relay::new(DOMAIN, certificate, self.names(), self.limits.clone()).unwrap();
        let listener = TcpListener::from_std(self.listener.try_clone().unwrap()).unwrap();
        // A relay that was here a moment ago may still hold the port.
        let udp = timeout(PATIENCE, async {
            loop {
                match UdpSocket::bind(self.address) {
                    Ok(udp) => return udp,
                    Err(_) => sleep(Duration::from_millis(10)).await,
                }
            }
        })
        .await
        .expect("the UDP port is free");
        let (stop, stopped) = oneshot::channel();
        self.stop = Some(stop);
        self.relay = Some(tokio::spawn(async move {
            let stopped = async {
                // Dropped without a word: the relay goes on.
                if stopped.await.is_err() {
                    std::future::pending::<()>().await;
                }
            };
            relay.serve(listener, Some(udp), stopped).await.unwrap();
        }));
    }

    /// The relay process dies, with everything it held, and starts again.
    async fn restart(&mut self) {
        let relay = self.relay.take().unwrap();
        relay.abort();
        let _ = relay.await;
        self.run().await;
    }

    fn trusting(&self) -> ClientConfig {
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(self.ca.roots())
            .with_no_client_auth()
    }

    fn options(&self) -> Options {
        Options {
            roots: Some(Arc::new(self.ca.roots())),
            dial: Some(self.address),
            min_backoff: Duration::from_millis(20),
            max_backoff: Duration::from_millis(200),
            refused_backoff: Duration::from_secs(60),
            heartbeat: Duration::from_millis(100),
            head_start: CARRIERS[0].1,
        }
    }

    fn tunnel(&self, key: u8, name: &str, options: Options) -> Client {
        let config = TunnelConfig {
            relay: format!("https://{DOMAIN}"),
            server_key: keys(key),
            name: name.to_owned(),
        };
        Client::connect_with(config, options)
    }

    /// A home server holding `name`, online.
    async fn home(&self, key: u8, name: &str) -> Home {
        self.home_with(key, name, self.options()).await
    }

    async fn home_with(&self, key: u8, name: &str, options: Options) -> Home {
        let client = Arc::new(self.tunnel(key, name, options));
        online(&client).await;
        let files = self
            .ca
            .issue(self.dir.path(), name, &[&format!("{name}.{DOMAIN}")]);
        let mut tls = ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(CertFiles::open(files.cert, files.key).unwrap()));
        tls.alpn_protocols = vec![ACME.to_vec(), b"http/1.1".to_vec()];
        let tls = TlsAcceptor::from(Arc::new(tls));
        let serving = client.clone();
        let task = tokio::spawn(async move {
            let mut visitors = JoinSet::new();
            while let Ok((stream, _)) = serving.accept().await {
                let tls = tls.clone();
                visitors.spawn(async move {
                    if let Ok(stream) = tls.accept(stream).await {
                        serve(stream).await;
                    }
                });
            }
        });
        Home { client, task }
    }

    /// A visitor's TLS connection to `<name>.relay.test`, or why there is none.
    async fn try_visit(
        &self,
        name: &str,
        alpn: &[u8],
    ) -> std::io::Result<client::TlsStream<TcpStream>> {
        self.try_visit_at(self.address, name, alpn).await
    }

    /// [`World::try_visit`] by way of `address`.
    async fn try_visit_at(
        &self,
        address: SocketAddr,
        name: &str,
        alpn: &[u8],
    ) -> std::io::Result<client::TlsStream<TcpStream>> {
        let mut tls = self.trusting();
        tls.alpn_protocols = vec![alpn.to_vec()];
        let host = ServerName::try_from(format!("{name}.{DOMAIN}")).unwrap();
        let tcp = TcpStream::connect(address).await?;
        TlsConnector::from(Arc::new(tls)).connect(host, tcp).await
    }

    async fn visit(&self, name: &str) -> client::TlsStream<TcpStream> {
        timeout(PATIENCE, self.try_visit(name, b"http/1.1"))
            .await
            .expect("the visit ends")
            .expect("the visit succeeds")
    }

    /// A tunnel connection as far as the end of TLS: what a hostile home server starts from.
    async fn dial(&self) -> client::TlsStream<TcpStream> {
        let mut tls = self.trusting();
        tls.alpn_protocols = vec![wire::ALPN.to_vec()];
        let tcp = TcpStream::connect(self.address).await.unwrap();
        TlsConnector::from(Arc::new(tls))
            .connect(ServerName::try_from(DOMAIN).unwrap(), tcp)
            .await
            .unwrap()
    }
}

struct Home {
    client: Arc<Client>,
    task: JoinHandle<()>,
}

impl Drop for Home {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// What a [`Route`] lets through.
#[derive(Clone, Copy)]
enum Udp {
    Both,
    Neither,
    /// Towards the relay alone: a sender that never hears back.
    Up,
}

/// The connection id of a home server's first datagram, and the relay's first datagrams back.
type Opening = (Vec<u8>, Vec<Vec<u8>>);

/// The way from one home server to the relay: TCP and UDP on one port, which a test can spoil.
struct Route {
    address: SocketAddr,
    udp: Arc<AtomicU8>,
    /// TCP connections made so far: none means the tunnel is QUIC.
    tcp: Arc<AtomicUsize>,
    /// Datagrams that came back from the relay, let through or not.
    heard: Arc<AtomicUsize>,
    opening: Arc<Mutex<Opening>>,
    /// Gives the home server another address, as its router might.
    moved: Arc<Notify>,
    /// Ends the TCP connections there are.
    cut: Arc<Notify>,
    tasks: JoinSet<()>,
}

impl Route {
    async fn to(relay: SocketAddr) -> Self {
        let (listener, front) = both_ports();
        let address = listener.local_addr().unwrap();
        let listener = TcpListener::from_std(listener).unwrap();
        let front = tokio::net::UdpSocket::from_std(front).unwrap();
        let mut path = Self {
            address,
            udp: Arc::default(),
            tcp: Arc::default(),
            heard: Arc::default(),
            opening: Arc::default(),
            moved: Arc::default(),
            cut: Arc::default(),
            tasks: JoinSet::new(),
        };
        let (tcp, cut) = (path.tcp.clone(), path.cut.clone());
        path.tasks.spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let (mut home, _) = accepted.unwrap();
                        tcp.fetch_add(1, Ordering::SeqCst);
                        connections.spawn(async move {
                            let mut relay = TcpStream::connect(relay).await.unwrap();
                            let _ = tokio::io::copy_bidirectional(&mut home, &mut relay).await;
                        });
                    }
                    () = cut.notified() => connections.abort_all(),
                }
            }
        });
        let (udp, heard, moved) = (path.udp.clone(), path.heard.clone(), path.moved.clone());
        let opening = path.opening.clone();
        path.tasks.spawn(async move {
            let behind = || async {
                let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
                socket.connect(relay).await.unwrap();
                socket
            };
            let mut back = behind().await;
            let mut home = None;
            let (mut up, mut down) = (vec![0; 64 * 1024], vec![0; 64 * 1024]);
            let passes = |wanted: &[Udp]| {
                let now = udp.load(Ordering::SeqCst);
                wanted.iter().any(|way| *way as u8 == now)
            };
            loop {
                tokio::select! {
                    Ok((read, from)) = front.recv_from(&mut up) => {
                        home = Some(from);
                        {
                            let id = &mut opening.lock().unwrap().0;
                            if id.is_empty() {
                                id.extend_from_slice(&up[6..6 + usize::from(up[5])]);
                            }
                        }
                        if passes(&[Udp::Both, Udp::Up]) {
                            let _ = back.send(&up[..read]).await;
                        }
                    }
                    Ok(read) = back.recv(&mut down) => {
                        heard.fetch_add(1, Ordering::SeqCst);
                        {
                            let back = &mut opening.lock().unwrap().1;
                            if back.len() < 4 {
                                back.push(down[..read].to_vec());
                            }
                        }
                        if passes(&[Udp::Both]) && let Some(home) = home {
                            let _ = front.send_to(&down[..read], home).await;
                        }
                    }
                    () = moved.notified() => back = behind().await,
                }
            }
        });
        path
    }

    fn udp(&self, udp: Udp) {
        self.udp.store(udp as u8, Ordering::SeqCst);
    }

    fn tcp(&self) -> usize {
        self.tcp.load(Ordering::SeqCst)
    }
}

/// The first byte says what the visitor wants.
async fn serve(mut stream: server::TlsStream<oniontato_tunnel::TunnelStream>) {
    let Ok(command) = stream.read_u8().await else {
        return;
    };
    match command {
        b'e' => {
            let (mut read, mut write) = tokio::io::split(stream);
            let _ = tokio::io::copy(&mut read, &mut write).await;
            let _ = write.shutdown().await;
        }
        // Answers after the visitor has closed its half.
        b'h' => {
            let mut all = Vec::new();
            if stream.read_to_end(&mut all).await.is_ok() {
                let _ = stream.write_all(&all.len().to_be_bytes()).await;
                let _ = stream.shutdown().await;
            }
        }
        // Closes its own half first and still hears the visitor, which it proves over the echo's next connection.
        b'w' => {
            let (mut read, mut write) = tokio::io::split(stream);
            let _ = write.write_all(b"bye").await;
            let _ = write.shutdown().await;
            let mut all = Vec::new();
            // Ending in an error instead of the visitor's close fails the test through the relay's traffic count.
            let _ = read.read_to_end(&mut all).await;
        }
        // Reads nothing more, and keeps the stream.
        b's' => std::future::pending().await,
        // Sends far more than any window holds.
        b'f' => {
            let chunk = vec![7; 64 * 1024];
            for _ in 0..512 {
                if stream.write_all(&chunk).await.is_err() {
                    return;
                }
            }
        }
        _ => {
            let alpn = stream
                .get_ref()
                .1
                .alpn_protocol()
                .unwrap_or_default()
                .to_vec();
            let _ = stream.write_all(&alpn).await;
            let _ = stream.shutdown().await;
        }
    }
}

async fn until(client: &Client, what: &str, is: impl Fn(&Status) -> bool) {
    let mut changes = client.status_changes();
    timeout(PATIENCE, changes.wait_for(|status| is(status)))
        .await
        .unwrap_or_else(|_| panic!("waited for {what}, have {:?}", client.status()))
        .unwrap();
}

async fn online(client: &Client) {
    until(client, "online", |s| matches!(s, Status::Online { .. })).await;
}

async fn refused(client: &Client, reason: Refusal) {
    let message = wire::explain(reason).to_owned();
    let wanted = Status::Refused { message };
    until(client, &format!("{reason:?}"), |s| *s == wanted).await;
}

fn bytes(length: usize) -> Vec<u8> {
    let mut bytes = vec![0; length];
    getrandom::getrandom(&mut bytes).unwrap();
    bytes
}

/// Sends `data` and reads it back, both at once.
async fn echo<T: AsyncRead + AsyncWrite + Unpin>(stream: T, data: &[u8]) -> std::io::Result<()> {
    let (mut read, mut write) = tokio::io::split(stream);
    let mut back = vec![0; data.len()];
    timeout(PATIENCE, async {
        tokio::try_join!(
            async {
                write.write_all(b"e").await?;
                write.write_all(data).await?;
                write.flush().await
            },
            async { read.read_exact(&mut back).await.map(drop) }
        )
    })
    .await
    .expect("the echo ends")?;
    assert!(back == data, "the bytes came back changed");
    Ok(())
}

/// Whether the other side ends the connection, however it does.
async fn closed(mut stream: impl AsyncRead + Unpin) -> bool {
    let mut rest = Vec::new();
    timeout(PATIENCE, stream.read_to_end(&mut rest))
        .await
        .is_ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn visitors_are_carried_whole_and_apart() {
    for (carrier, head_start) in CARRIERS {
        eprintln!("over {carrier}");
        carried_whole_and_apart(head_start).await;
    }
}

async fn carried_whole_and_apart(head_start: Option<Duration>) {
    let world = World::start(Limits::default()).await;
    let path = Route::to(world.address).await;
    let options = Options {
        dial: Some(path.address),
        head_start,
        ..world.options()
    };
    let _home = world.home_with(1, "potato", options).await;

    let visit = world.visit("potato").await;
    echo(visit, &bytes(8 * 1024 * 1024)).await.unwrap();

    // Someone who asks for much and reads nothing holds up only themselves, and so does someone who sends what the
    // home server never reads, however many of them there are.
    let mut slow = Vec::new();
    for _ in 0..20 {
        let mut asks = world.visit("potato").await;
        asks.write_all(b"f").await.unwrap();
        asks.flush().await.unwrap();
        let mut sends = world.visit("potato").await;
        sends.write_all(b"s").await.unwrap();
        let sends = tokio::spawn(async move {
            let chunk = vec![7; 64 * 1024];
            while sends.write_all(&chunk).await.is_ok() {}
        });
        slow.push((asks, sends));
    }
    echo(world.visit("potato").await, &bytes(8 * 1024 * 1024))
        .await
        .unwrap();

    let mut many = JoinSet::new();
    let world = Arc::new(world);
    for _ in 0..100 {
        let world = world.clone();
        many.spawn(async move {
            echo(world.visit("potato").await, &bytes(64 * 1024))
                .await
                .unwrap();
        });
    }
    while let Some(done) = many.join_next().await {
        done.unwrap();
    }

    // The host name is matched whatever its case.
    echo(world.visit("PoTaTo").await, b"mixed case")
        .await
        .unwrap();

    // Each side can close its half and still hear the other.
    let mut visit = world.visit("potato").await;
    visit.write_all(&[b'h'; 1001]).await.unwrap();
    visit.shutdown().await.unwrap();
    let mut answer = Vec::new();
    timeout(PATIENCE, visit.read_to_end(&mut answer))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(answer, 1000_usize.to_be_bytes());

    let mut visit = world.visit("potato").await;
    visit.write_all(b"w").await.unwrap();
    let mut said = Vec::new();
    timeout(PATIENCE, visit.read_to_end(&mut said))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(said, b"bye");
    visit.write_all(b"still heard").await.unwrap();
    visit.shutdown().await.unwrap();
    assert!(closed(visit).await);

    // What Let's Encrypt asks for arrives: the relay changes neither the name nor the protocol offered.
    let mut challenge = world.try_visit("potato", ACME).await.unwrap();
    assert_eq!(challenge.get_ref().1.alpn_protocol(), Some(ACME));
    challenge.write_all(b"a").await.unwrap();
    let mut seen = Vec::new();
    timeout(PATIENCE, challenge.read_to_end(&mut seen))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(seen, ACME);
    assert_eq!(path.tcp(), usize::from(head_start.is_none()));
    for (_, sends) in slow {
        sends.abort();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tunnel_comes_back_after_either_side_dies_and_the_newest_wins() {
    let mut world = World::start(Limits::default()).await;
    let home = world.home(1, "potato").await;
    let cut = world.visit("potato").await;

    world.restart().await;
    assert!(closed(cut).await, "a restart ends what it carried");
    until(&home.client, "the restart", |s| {
        matches!(s, Status::Online { .. })
    })
    .await;
    // Online may still be the old report for a moment; a visit that works is the proof.
    timeout(PATIENCE, async {
        while world.try_visit("potato", b"http/1.1").await.is_err() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the tunnel is back");

    drop(home);
    let patient = Options {
        min_backoff: Duration::from_secs(60),
        max_backoff: Duration::from_secs(60),
        ..world.options()
    };
    let first = world.home_with(1, "potato", patient).await;
    echo(world.visit("potato").await, b"after the home server died")
        .await
        .unwrap();

    // The same server again, before the old link was noticed to be dead.
    let second = world.home(1, "potato").await;
    until(&first.client, "being replaced", |s| {
        matches!(s, Status::Problem { .. })
    })
    .await;
    drop(first);
    echo(world.visit("potato").await, b"the newer one")
        .await
        .unwrap();
    drop(second);
}

#[tokio::test(flavor = "multi_thread")]
async fn names_are_bound_to_keys_and_revocable() {
    let world = World::start(Limits {
        address_names: 3,
        ..Limits::default()
    })
    .await;
    let potato = world.home(1, "potato").await;

    let cases: &[(&str, u8, &str, Refusal)] = &[
        ("another key, taken name", 2, "potato", Refusal::NameTaken),
        ("reserved", 2, "admin", Refusal::BadName),
        ("reserved", 2, "www", Refusal::BadName),
        ("too short", 2, "a", Refusal::BadName),
        (
            "too long",
            2,
            "abcdefghijklmnopqrstuvwxyz0123456",
            Refusal::BadName,
        ),
        ("leading hyphen", 2, "-abc", Refusal::BadName),
        ("trailing hyphen", 2, "abc-", Refusal::BadName),
        ("punycode", 2, "xn--ptato-9ua", Refusal::BadName),
        ("two labels", 2, "a.b", Refusal::BadName),
        ("capitals", 2, "Potato", Refusal::BadName),
        ("not a letter", 2, "pot_ato", Refusal::BadName),
    ];
    for &(case, key, name, reason) in cases {
        let client = world.tunnel(key, name, world.options());
        let mut changes = client.status_changes();
        let status = timeout(
            PATIENCE,
            changes.wait_for(|s| !matches!(s, Status::Connecting)),
        )
        .await
        .unwrap()
        .unwrap()
        .clone();
        let message = wire::explain(reason).to_owned();
        assert_eq!(status, Status::Refused { message }, "{case}: {name}");
    }

    // No server registered: the visitor is hung up on without a byte.
    for name in ["nobody", "a.potato"] {
        assert!(world.try_visit(name, b"http/1.1").await.is_err(), "{name}");
    }

    // Two more new names are all one address gets in a day; the ones it has stay.
    let onion = world.home(3, "onion").await;
    let leek = world.home(4, "leek").await;
    refused(&world.tunnel(5, "garlic", world.options()), Refusal::Limit).await;
    drop(leek);
    let _leek = world.home(4, "leek").await;

    // Revoking a name cuts it off while connected, visitors included.
    let visit = world.visit("potato").await;
    world.names().revoke("potato", false).unwrap();
    refused(&potato.client, Refusal::Revoked).await;
    assert!(closed(visit).await);
    assert!(world.try_visit("potato", b"http/1.1").await.is_err());
    refused(
        &world.tunnel(1, "potato", world.options()),
        Refusal::Revoked,
    )
    .await;

    // Revoking a server takes its key out whatever name it asks for.
    world.names().revoke("onion", true).unwrap();
    refused(&onion.client, Refusal::Revoked).await;
    refused(
        &world.tunnel(3, "shallot", world.options()),
        Refusal::Revoked,
    )
    .await;
}

/// Sends one registration on `stream` and returns the relay's answer.
async fn register(
    stream: &mut client::TlsStream<TcpStream>,
    message: &wire::TunnelRegister,
) -> Option<wire::Answered> {
    wire::write_message(stream, message).await.unwrap();
    let answer: wire::TunnelAnswer = timeout(PATIENCE, wire::read_message(stream))
        .await
        .unwrap()
        .unwrap();
    answer.result
}

fn signed(stream: &client::TlsStream<TcpStream>, key: u8, name: &str) -> wire::TunnelRegister {
    let exported = stream
        .get_ref()
        .1
        .export_keying_material([0u8; 32], wire::EXPORTER_LABEL, None)
        .unwrap();
    wire::register(&keys(key), name, &exported).unwrap()
}

fn keys(seed: u8) -> Keys {
    Keys::from_seed(&[seed; 64]).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hostile_home_server_is_refused_and_bounded() {
    let world = World::start(Limits {
        address_registrations: 3,
        ..Limits::default()
    })
    .await;

    let mut first = world.dial().await;
    let registration = signed(&first, 1, "potato");
    let mut second = world.dial().await;
    assert_eq!(
        register(&mut second, &registration).await,
        Some(wire::Answered::Refusal(Refusal::BadSignature.into())),
        "a registration replayed on another connection"
    );
    let accepted = Some(wire::Answered::Host(format!("potato.{DOMAIN}")));
    assert_eq!(register(&mut first, &registration).await, accepted);

    // Streams it opens beyond the control stream are reset, so nothing it sends on them is held.
    let (opener, _inbound, driver) =
        mux::start(first, yamux::Config::default(), yamux::Mode::Client);
    let driving = tokio::spawn(driver);
    let mut control = open(&opener).await;
    for _ in 0..50 {
        let extra = open(&opener).await;
        assert!(closed(extra).await);
    }
    control.write_all(&[wire::PING]).await.unwrap();
    control.flush().await.unwrap();
    driving.abort();

    let mut third = world.dial().await;
    let registration = signed(&third, 1, "potato");
    assert_eq!(register(&mut third, &registration).await, accepted);
    let mut fourth = world.dial().await;
    let registration = signed(&fourth, 1, "potato");
    assert_eq!(
        register(&mut fourth, &registration).await,
        Some(wire::Answered::Refusal(Refusal::Limit.into())),
        "a fourth registration in a minute"
    );
}

async fn open(opener: &Opener) -> MuxStream {
    let mut stream = opener.open().await.unwrap();
    // The other side learns of a stream with its first write.
    stream.write_all(&[wire::PING]).await.unwrap();
    stream.flush().await.unwrap();
    stream
}

/// Forwards one connection to `to`, what the visitor says first in small pieces with a pause after each, so that the
/// other side reads it in as many goes.
async fn dripping(to: SocketAddr) -> (SocketAddr, JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (visitor, _) = listener.accept().await.unwrap();
        let relay = TcpStream::connect(to).await.unwrap();
        relay.set_nodelay(true).unwrap();
        let (mut from_visitor, mut to_visitor) = visitor.into_split();
        let (mut from_relay, mut to_relay) = relay.into_split();
        let up = async {
            let (mut chunk, mut sent) = ([0; 100], 0);
            while let Ok(read @ 1..) = from_visitor.read(&mut chunk).await {
                to_relay.write_all(&chunk[..read]).await.unwrap();
                sent += read;
                if sent < 4096 {
                    sleep(Duration::from_millis(2)).await;
                }
            }
        };
        tokio::select! {
            () = up => {}
            _ = tokio::io::copy(&mut from_relay, &mut to_visitor) => {}
        }
    });
    (address, task)
}

/// A post-quantum ClientHello is larger than one packet: the relay still finds the name in it.
#[tokio::test(flavor = "multi_thread")]
async fn a_post_quantum_hello_in_pieces_gets_through() {
    let world = World::start(Limits::default()).await;
    let _home = world.home(1, "potato").await;
    let (address, forwarding) = dripping(world.address).await;
    let mut visit = world
        .try_visit_at(address, "potato", b"http/1.1")
        .await
        .unwrap();
    let group = visit.get_ref().1.negotiated_key_exchange_group();
    assert_eq!(group.unwrap().name(), rustls::NamedGroup::X25519MLKEM768);
    visit.write_all(b"ex").await.unwrap();
    assert_eq!(visit.read_u8().await.unwrap(), b'x');
    forwarding.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hostile_visitor_is_bounded() {
    let world = World::start(Limits {
        visitor_idle: 1,
        name_connections: 2,
        address_connections: 5,
        ..Limits::default()
    })
    .await;
    let _home = world.home(1, "potato").await;

    // A ClientHello that claims 60 KiB, in records of 4 KiB.
    let mut huge = TcpStream::connect(world.address).await.unwrap();
    let mut records = Vec::new();
    for i in 0..8 {
        records.extend_from_slice(&[22, 3, 1, 16, 0]);
        let mut fragment = vec![0; 4096];
        if i == 0 {
            fragment[..4].copy_from_slice(&[1, 0, 0xf0, 0]);
        }
        records.extend(fragment);
    }
    // The relay may hang up before it has all of it.
    let _ = huge.write_all(&records).await;
    assert!(closed(huge).await, "a ClientHello past the limit");

    let quiet = TcpStream::connect(world.address).await.unwrap();
    assert!(closed(quiet).await, "no ClientHello in time");

    // Idle: one exchange, then nothing.
    let mut idle = world.visit("potato").await;
    idle.write_all(b"ex").await.unwrap();
    assert_eq!(idle.read_u8().await.unwrap(), b'x');
    assert!(closed(idle).await, "idle for too long");

    // Two visitors are all this name takes at once.
    let held = [world.visit("potato").await, world.visit("potato").await];
    assert!(world.try_visit("potato", b"http/1.1").await.is_err());
    drop(held);

    // Five TCP connections are all one address gets; a QUIC tunnel is counted apart. The relay takes them side by
    // side, so any one of these may be the one too many.
    let mut open = tokio::task::JoinSet::new();
    for _ in 0..6 {
        open.spawn(closed(TcpStream::connect(world.address).await.unwrap()));
    }
    let refused = timeout(Duration::from_secs(5), open.join_next()).await;
    assert!(
        refused.expect("turned away at once").unwrap().unwrap(),
        "closed by the relay"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_days_traffic_survives_a_restart() {
    let mut world = World::start(Limits {
        name_daily_bytes: 350_000,
        ..Limits::default()
    })
    .await;
    let home = world.home(1, "potato").await;
    let data = bytes(100_000);
    echo(world.visit("potato").await, &data).await.unwrap();
    let day = std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap()
        .as_secs()
        / 86_400;
    let names = world.names();
    timeout(PATIENCE, async {
        while names.traffic("potato", day).unwrap() < 200_000 {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the traffic is written down");

    world.restart().await;
    drop(home);
    let _home = world.home(1, "potato").await;
    assert!(echo(world.visit("potato").await, &data).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renewed_certificate_is_served_without_dropping_the_tunnel() {
    let world = World::start(Limits::default()).await;
    let home = world.home(1, "potato").await;
    let served = |stream: client::TlsStream<TcpStream>| -> CertificateDer<'static> {
        stream.get_ref().1.peer_certificates().unwrap()[0].clone()
    };
    let before = served(world.dial().await);
    let visit = world.visit("potato").await;

    let renewed = world.ca.issue(world.dir.path(), "relay", &[DOMAIN]);
    assert_ne!(before, renewed.leaf);
    assert_eq!(served(world.dial().await), renewed.leaf);

    // A broken file keeps the last certificate that worked.
    std::fs::write(Path::new(&renewed.cert), "not a certificate").unwrap();
    assert_eq!(served(world.dial().await), renewed.leaf);

    echo(visit, b"still open").await.unwrap();
    assert!(matches!(home.client.status(), Status::Online { .. }));
}

/// Options through `path`, with a heartbeat slow enough that a test can tell what was said from what timed out.
fn through(world: &World, path: &Route) -> Options {
    Options {
        dial: Some(path.address),
        heartbeat: Duration::from_secs(3),
        ..world.options()
    }
}

/// A visit that works is the proof that the tunnel is there.
async fn reachable(world: &World) {
    timeout(PATIENCE, async {
        loop {
            if let Ok(visit) = world.try_visit("potato", b"http/1.1").await
                && echo(visit, b"here").await.is_ok()
            {
                return;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the tunnel is there");
}

#[tokio::test(flavor = "multi_thread")]
async fn without_udp_the_tunnel_is_tcp() {
    let world = World::start(Limits::default()).await;
    let path = Route::to(world.address).await;
    path.udp(Udp::Neither);
    let _home = world.home_with(1, "potato", through(&world, &path)).await;
    reachable(&world).await;
    assert_eq!(path.tcp(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn udp_that_dies_is_left_for_tcp_once() {
    let world = World::start(Limits::default()).await;
    let path = Route::to(world.address).await;
    let options = Options {
        heartbeat: Duration::from_millis(500),
        ..through(&world, &path)
    };
    let home = world.home_with(1, "potato", options).await;
    reachable(&world).await;
    assert_eq!(path.tcp(), 0, "QUIC to begin with");

    path.udp(Udp::Neither);
    until(&home.client, "the silence", |s| {
        matches!(s, Status::Problem { .. })
    })
    .await;
    reachable(&world).await;
    assert_eq!(path.tcp(), 1, "TCP straight away, with UDP still dead");

    // The next connection tries QUIC again.
    path.udp(Udp::Both);
    path.cut.notify_one();
    until(&home.client, "the cut", |s| {
        matches!(s, Status::Problem { .. })
    })
    .await;
    reachable(&world).await;
    assert_eq!(path.tcp(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_home_server_that_changes_address_keeps_its_tunnel_and_visitors() {
    let world = World::start(Limits::default()).await;
    let path = Route::to(world.address).await;
    let home = world.home_with(1, "potato", through(&world, &path)).await;
    let mut visit = world.visit("potato").await;
    visit.write_all(b"ex").await.unwrap();
    assert_eq!(visit.read_u8().await.unwrap(), b'x');
    let mut changes = home.client.status_changes();
    changes.mark_unchanged();

    path.moved.notify_one();
    visit.write_all(b"y").await.unwrap();
    let answer = timeout(PATIENCE, visit.read_u8()).await;
    assert_eq!(answer.expect("it goes on").unwrap(), b'y');
    reachable(&world).await;
    assert!(
        !changes.has_changed().unwrap(),
        "{:?}",
        home.client.status()
    );
    assert_eq!(path.tcp(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_crashed_is_noticed_at_the_next_packet() {
    let mut world = World::start(Limits::default()).await;
    let path = Route::to(world.address).await;
    let home = world.home_with(1, "potato", through(&world, &path)).await;
    reachable(&world).await;

    // What a crashed relay sends: nothing.
    path.udp(Udp::Neither);
    world.restart().await;
    let mut changes = home.client.status_changes();
    path.udp(Udp::Both);
    // Well within the nine seconds after which silence would be noticed.
    timeout(Duration::from_secs(6), async {
        changes
            .wait_for(|s| matches!(s, Status::Problem { .. }))
            .await
            .unwrap();
    })
    .await
    .expect("the relay says it doesn't know the connection");
    reachable(&world).await;
    assert_eq!(
        path.tcp(),
        0,
        "QUIC again, for it was told and not left in silence"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_stops_says_so() {
    let mut world = World::start(Limits::default()).await;
    let path = Route::to(world.address).await;
    let options = Options {
        heartbeat: Duration::from_secs(30),
        ..through(&world, &path)
    };
    let home = world.home_with(1, "potato", options).await;
    world.stop.take().unwrap().send(()).unwrap();
    until(&home.client, "the goodbye", |s| {
        matches!(s, Status::Problem { .. })
    })
    .await;
}

/// A home server that stops: what it had sent arrives, and the relay knows at once that it is gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_home_server_that_closes_is_heard_out() {
    let world = World::start(Limits::default()).await;
    let path = Route::to(world.address).await;
    let options = Options {
        heartbeat: Duration::from_secs(30),
        ..through(&world, &path)
    };
    let client = world.tunnel(1, "potato", options);
    online(&client).await;
    let [cert, key] = ["relay.pem", "relay.key"].map(|file| world.dir.path().join(file));
    let tls = ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_cert_resolver(Arc::new(CertFiles::open(cert, key).unwrap()));
    // The visitor doesn't care whose certificate this is, only that its name is in it.
    world
        .ca
        .issue(world.dir.path(), "relay", &[DOMAIN, "potato.relay.test"]);
    let data = bytes(2 * 1024 * 1024);
    let mut back = Vec::new();
    let visit = async {
        let mut visit = world.visit("potato").await;
        visit.read_to_end(&mut back).await.unwrap();
    };
    let serve = async {
        let (stream, _) = client.accept().await.unwrap();
        let mut stream = TlsAcceptor::from(Arc::new(tls))
            .accept(stream)
            .await
            .unwrap();
        stream.write_all(&data).await.unwrap();
        stream.shutdown().await.unwrap();
        drop(stream);
        client.close().await;
    };
    timeout(PATIENCE, async { tokio::join!(visit, serve) })
        .await
        .expect("both end");
    assert!(back == data, "{} of {} bytes", back.len(), data.len());
    assert!(path.tcp() == 0);
    let gone = world.try_visit("potato", b"http/1.1").await;
    assert!(gone.is_err(), "the name is offline");
}

/// Senders that never answer get half the handshake slots at most: the rest are for those who prove their address.
#[tokio::test(flavor = "multi_thread")]
async fn unanswered_handshakes_leave_room_for_a_home_server() {
    let world = World::start(Limits {
        quic_handshakes: 4,
        ..Limits::default()
    })
    .await;
    let mut deaf = Vec::new();
    for key in 10..20 {
        let path = Route::to(world.address).await;
        path.udp(Udp::Up);
        let options = Options {
            // TCP never comes into it.
            head_start: Some(Duration::from_secs(600)),
            ..through(&world, &path)
        };
        let client = world.tunnel(key, &format!("deaf{key}"), options);
        deaf.push((path, client));
    }
    timeout(PATIENCE, async {
        while deaf
            .iter()
            .any(|(path, _)| path.heard.load(Ordering::SeqCst) == 0)
        {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("each was answered");

    let path = Route::to(world.address).await;
    let _home = world.home_with(1, "potato", through(&world, &path)).await;
    reachable(&world).await;
    assert_eq!(path.tcp(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_address_has_so_many_quic_connections_and_tcp_ones_beside() {
    let world = World::start(Limits {
        address_connections: 1,
        ..Limits::default()
    })
    .await;
    let (first, second) = (
        Route::to(world.address).await,
        Route::to(world.address).await,
    );
    let _potato = world.home_with(1, "potato", through(&world, &first)).await;
    let _onion = world.home_with(2, "onion", through(&world, &second)).await;
    assert_eq!((first.tcp(), second.tcp()), (0, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_home_server_that_fails_both_ways_goes_on_trying() {
    let world = World::start(Limits::default()).await;
    let path = Route::to(world.address).await;
    let options = Options {
        // It believes no certificate, so both ways fail, each on its own time.
        roots: Some(Arc::new(rustls::RootCertStore::empty())),
        head_start: Some(Duration::ZERO),
        ..through(&world, &path)
    };
    let client = world.tunnel(1, "potato", options);
    timeout(PATIENCE, async {
        while path.tcp() < 5 {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("it stopped trying: {:?}", client.status()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_home_server_still_dialling_closes_at_once() {
    let world = World::start(Limits::default()).await;
    let path = Route::to(world.address).await;
    path.udp(Udp::Up);
    let options = Options {
        // QUIC alone, never answered as far as this end hears.
        head_start: Some(Duration::from_secs(600)),
        ..through(&world, &path)
    };
    let client = world.tunnel(1, "potato", options);
    timeout(PATIENCE, async {
        while path.heard.load(Ordering::SeqCst) == 0 {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("it is dialling");
    timeout(Duration::from_secs(5), client.close())
        .await
        .expect("closed");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quic_tunnel_is_post_quantum_and_takes_no_early_data() {
    let world = World::start(Limits::default()).await;
    let path = Route::to(world.address).await;
    let _home = world.home_with(1, "potato", through(&world, &path)).await;
    let group = {
        let opening = path.opening.lock().unwrap();
        quic::chosen_group(&opening.0, &opening.1)
    };
    assert_eq!((path.tcp(), group), (0, Some(quic::HYBRID)));
    assert!(!quic::offers_early_data(world.address, DOMAIN, world.ca.roots(), wire::ALPN).await);

    // The question itself: asked of a server that does offer it, it says so.
    let files = world.ca.issue(world.dir.path(), "eager", &[DOMAIN]);
    let certified = CertFiles::open(files.cert, files.key).unwrap();
    let mut eager = ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_cert_resolver(Arc::new(certified));
    eager.alpn_protocols = vec![wire::ALPN.to_vec()];
    eager.max_early_data_size = u32::MAX;
    let eager = quinn::crypto::rustls::QuicServerConfig::try_from(eager).unwrap();
    let config = quinn::ServerConfig::with_crypto(Arc::new(eager));
    let server = quinn::Endpoint::server(config, "127.0.0.1:0".parse().unwrap()).unwrap();
    let address = server.local_addr().unwrap();
    let serving = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Some(incoming) = server.accept().await {
            held.push(incoming.await);
        }
    });
    assert!(quic::offers_early_data(address, DOMAIN, world.ca.roots(), wire::ALPN).await);
    serving.abort();
}
