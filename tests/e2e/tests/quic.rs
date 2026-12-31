//! Between a real app and a real server, over a path that can be spoiled: what goes over QUIC, and what happens when
//! it can't.

#![allow(clippy::unwrap_used)]

mod common;
#[path = "common/quic.rs"]
mod handshake;
#[path = "common/route.rs"]
mod route;
#[path = "common/router.rs"]
mod router;

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{PATIENCE, Seat, Server, a_file_arrives, free_port, lan, readdressed};
use oniontato_admin_api::Direct;
use oniontato_client_core::action::OrgAction;
use oniontato_client_core::state::{Connection, Delivery};
use oniontato_policy::{Value, keys};
use oniontato_protocol::QUIC_ALPN;
use oniontato_server::limits::Rates;
use oniontato_server::portmap::{self, Outcome};
use rcgen::{CertificateParams, KeyPair};
use route::{Route, Udp};
use router::{Behaviour, PCP, Standin};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject as _};
use tokio::task::JoinHandle;

/// Large enough that no handshake or keep-alive could be taken for it.
const CHUNK: usize = 1 << 20;
const SIZE: usize = 4 * CHUNK;

/// Ann and ben, each reaching the server over a path of their own.
async fn apart(server: &Server, paths: [&Route; 2]) -> [Seat; 2] {
    let via = |link: String, path: &Route| readdressed(&link, &format!("https://{}", path.address));
    let ann = Seat::new("ann", via(server.org("home").await, paths[0])).await;
    let ben = Seat::new("ben", via(server.invite("home").await, paths[1])).await;
    [ann, ben]
}

fn listening(server: &Server) -> SocketAddr {
    server.app.cfg.listen.parse().unwrap()
}

fn carried(paths: [&Route; 2]) -> [usize; 2] {
    paths.map(|path| path.carried.load(Ordering::SeqCst))
}

/// Sends files until one has gone over QUIC at both ends. Its first chunks may go over TCP, while QUIC is dialled.
async fn until_files_take_quic([ann, ben]: &[Seat; 2], paths: [&Route; 2], label: &str) {
    let contents = vec![7; SIZE];
    tokio::time::timeout(PATIENCE, async {
        for attempt in 0.. {
            let before = carried(paths);
            let text = format!("{label} {attempt}");
            a_file_arrives(ann, ben, ["ann", "ben"], &text, &contents).await;
            let now = carried(paths);
            if now
                .iter()
                .zip(before)
                .all(|(now, before)| now - before > CHUNK)
            {
                return;
            }
        }
    })
    .await
    .expect("files go over QUIC");
}

#[tokio::test(flavor = "multi_thread")]
async fn files_go_over_quic_and_over_tcp_once_udp_dies() {
    let server = Server::start().await;
    let [one, two] = [
        Route::to(listening(&server)).await,
        Route::to(listening(&server)).await,
    ];
    let seats = apart(&server, [&one, &two]).await;
    until_files_take_quic(&seats, [&one, &two], "over quic").await;

    one.udp(Udp::Neither);
    two.udp(Udp::Neither);
    let [ann, ben] = &seats;
    let contents = vec![8; SIZE];
    a_file_arrives(ben, ann, ["ben", "ann"], "udp died", &contents).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn files_go_over_tcp_where_udp_never_passes() {
    let server = Server::start().await;
    let [one, two] = [
        Route::to(listening(&server)).await,
        Route::to(listening(&server)).await,
    ];
    one.udp(Udp::Neither);
    two.udp(Udp::Neither);
    let [ann, ben] = apart(&server, [&one, &two]).await;
    // Many chunks each way, and one dial for all of them: nothing waits for it, and nothing starts another.
    let contents = vec![9; 2 * SIZE];
    a_file_arrives(&ann, &ben, ["ann", "ben"], "no udp", &contents).await;
    a_file_arrives(&ben, &ann, ["ben", "ann"], "still none", &contents).await;
    assert_eq!(carried([&one, &two]), [0, 0]);
    assert_eq!(
        [&one, &two].map(|path| path.callers.lock().unwrap().len()),
        [1, 1]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn files_sent_after_the_connection_was_closed_as_unused_go_over_quic_again() {
    let server = Server::start_limited(Rates {
        quic_unused: Duration::from_secs(1),
        ..Rates::default()
    })
    .await;
    let [one, two] = [
        Route::to(listening(&server)).await,
        Route::to(listening(&server)).await,
    ];
    let seats = apart(&server, [&one, &two]).await;
    until_files_take_quic(&seats, [&one, &two], "over quic").await;
    tokio::time::timeout(PATIENCE, async {
        while server.app.limits.quic_connections() > 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("unused connections are closed");
    until_files_take_quic(&seats, [&one, &two], "and again").await;
}

/// On the app's own handshake with the server, as on the relay's: everything post-quantum, nothing sent early.
#[tokio::test(flavor = "multi_thread")]
async fn the_apps_quic_handshake_is_post_quantum_and_takes_no_early_data() {
    let server = Server::start().await;
    let [one, two] = [
        Route::to(listening(&server)).await,
        Route::to(listening(&server)).await,
    ];
    let seats = apart(&server, [&one, &two]).await;
    until_files_take_quic(&seats, [&one, &two], "over quic").await;
    for path in [&one, &two] {
        let opening = path.opening.lock().unwrap();
        let group = handshake::chosen_group(&opening.0, &opening.1);
        assert_eq!(group, Some(handshake::HYBRID));
    }
    let mut roots = rustls::RootCertStore::empty();
    let own = CertificateDer::from_pem_file(server.dir.path().join("own-cert.pem")).unwrap();
    roots.add(own).unwrap();
    // The name the server's own certificate is made out to.
    let name = "oniontato.invalid";
    assert!(!handshake::offers_early_data(listening(&server), name, roots, QUIC_ALPN).await);
}

/// A QUIC server with a certificate of its own for the same address. It counts the handshakes it finishes and the
/// streams opened to it.
fn somebody_else() -> (SocketAddr, Arc<[AtomicUsize; 2]>, JoinHandle<()>) {
    let key = KeyPair::generate().unwrap();
    let certificate = CertificateParams::new(["127.0.0.1".to_owned()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let key = PrivateKeyDer::from_pem(
        rustls::pki_types::pem::SectionKind::PrivateKey,
        key.serialize_der(),
    )
    .unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate.der().clone()], key)
        .unwrap();
    tls.alpn_protocols = vec![QUIC_ALPN.to_vec()];
    let crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls).unwrap();
    let config = quinn::ServerConfig::with_crypto(Arc::new(crypto));
    let endpoint = quinn::Endpoint::server(config, "127.0.0.1:0".parse().unwrap()).unwrap();
    let address = endpoint.local_addr().unwrap();
    let heard: Arc<[AtomicUsize; 2]> = Arc::default();
    let counted = Arc::clone(&heard);
    let serving = tokio::spawn(async move {
        while let Some(incoming) = endpoint.accept().await {
            let counted = Arc::clone(&counted);
            tokio::spawn(async move {
                let Ok(connection) = incoming.await else {
                    return;
                };
                counted[0].fetch_add(1, Ordering::SeqCst);
                while connection.accept_bi().await.is_ok() {
                    counted[1].fetch_add(1, Ordering::SeqCst);
                }
            });
        }
    });
    (address, heard, serving)
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_said_over_quic_to_another_certificate() {
    let server = Server::start().await;
    let (impostor, heard, serving) = somebody_else();
    let [one, two] = [
        Route::between(listening(&server), impostor).await,
        Route::between(listening(&server), impostor).await,
    ];
    let [ann, ben] = apart(&server, [&one, &two]).await;
    a_file_arrives(&ann, &ben, ["ann", "ben"], "for the server", b"salt").await;
    // Both apps got as far as the handshake with it.
    tokio::time::timeout(PATIENCE, async {
        while heard[0].load(Ordering::SeqCst) < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the apps try the offer");
    a_file_arrives(
        &ben,
        &ann,
        ["ben", "ann"],
        "still for the server",
        b"pepper",
    )
    .await;
    // A dial that failed is not made again for the next request.
    assert_eq!(heard.each_ref().map(|n| n.load(Ordering::SeqCst)), [2, 0]);
    serving.abort();
}

/// Signs in again on a path that lets nothing new through but QUIC, so that the app's socket is on it.
async fn over_quic(seat: &mut Seat, path: &Route) {
    path.shut.store(true, Ordering::SeqCst);
    seat.person.stop();
    seat.person.start();
    seat.sees("the connection", |a| {
        (a.connection == Connection::Online).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_go_over_quic_from_the_next_start_and_over_tcp_once_udp_dies() {
    let server = Server::start().await;
    let [one, two] = [
        Route::to(listening(&server)).await,
        Route::to(listening(&server)).await,
    ];
    let mut seats = apart(&server, [&one, &two]).await;
    // Files on QUIC mean the server's offer has been taken up, and is remembered.
    until_files_take_quic(&seats, [&one, &two], "over quic").await;
    over_quic(&mut seats[1], &two).await;
    let [ann, ben] = &seats;
    let direct = ben.direct("ann").await;
    ben.says(direct, "over quic").await;
    ann.reads(direct, "over quic").await;

    two.udp(Udp::Neither);
    two.shut.store(false, Ordering::SeqCst);
    ben.says(direct, "udp died").await;
    ann.reads(direct, "udp died").await;
}

#[cfg_attr(
    target_os = "macos",
    ignore = "a Mac has no second loopback address to move to"
)]
#[tokio::test(flavor = "multi_thread")]
async fn the_orgs_address_rules_follow_a_quic_connection_that_moves() {
    let server = Server::start().await;
    let [one, two] = [
        Route::to(listening(&server)).await,
        Route::to(listening(&server)).await,
    ];
    let mut seats = apart(&server, [&one, &two]).await;
    until_files_take_quic(&seats, [&one, &two], "over quic").await;
    over_quic(&mut seats[1], &two).await;
    let [ann, ben] = &seats;
    let blocked = IpAddr::from([127, 0, 0, 2]);
    ann.set(&[(keys::SECURITY_BLOCKED_IPS, Value::Text(blocked.to_string()))])
        .await;
    let direct = ben.direct("ann").await;
    ben.says(direct, "from here").await;

    // The same connection, seen at another address, as after a change of network.
    *two.from.lock().unwrap() = blocked;
    two.moved.notify_one();
    ben.act(OrgAction::Send {
        conversation: direct,
        text: "from there".into(),
        reply_to: None,
        files: Vec::new(),
    });
    ben.sees("the refusal", |a| {
        let messages = &a.timelines.get(&direct)?.messages;
        messages
            .iter()
            .any(|m| matches!(&m.delivery, Delivery::Failed(why) if why.contains("your network")))
            .then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_may_not_connect_is_not_answered_over_quic() {
    let network = lan();
    let server = Server::start_with(
        |config, _| {
            let port = config.0.listen.parse::<SocketAddr>().unwrap().port();
            config.0.listen = format!("0.0.0.0:{port}");
        },
        Default::default(),
    )
    .await;
    let port = listening(&server).port();
    // Under its own certificate and with no way in chosen, other computers are turned away.
    for (from, answered) in [(IpAddr::from([127, 0, 0, 1]), true), (network, false)] {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(rustls::RootCertStore::empty())
            .with_no_client_auth();
        let tls = quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap();
        let endpoint = quinn::Endpoint::client((from, 0).into()).unwrap();
        let connecting = endpoint
            .connect_with(
                quinn::ClientConfig::new(Arc::new(tls)),
                (from, port).into(),
                "127.0.0.1",
            )
            .unwrap();
        // Any answer ends the attempt at once, in a refusal of the certificate; silence does not.
        let heard = tokio::time::timeout(Duration::from_secs(2), connecting).await;
        assert_eq!(heard.is_ok(), answered, "from {from}: {heard:?}");
    }
}

/// A port for the server and, one above it, the two sockets of its router's outside.
fn port_and_outside() -> (u16, (TcpListener, UdpSocket)) {
    loop {
        let port = free_port();
        let above = (Ipv4Addr::LOCALHOST, port + 1);
        if let (Ok(tcp), Ok(udp)) = (TcpListener::bind(above), UdpSocket::bind(above)) {
            tcp.set_nonblocking(true).unwrap();
            udp.set_nonblocking(true).unwrap();
            return (port, (tcp, udp));
        }
    }
}

/// The router stands in on loopback and gives other outside numbers than the inside ones; the path forwards from the
/// outside to the server, as a router does.
#[tokio::test(flavor = "multi_thread")]
async fn at_the_routers_address_files_go_over_quic_on_the_port_it_gave() {
    let standin = Standin::start(
        Ipv4Addr::new(127, 0, 0, 1),
        Behaviour {
            address: Ipv4Addr::LOCALHOST,
            shift: 1,
            ..PCP
        },
    )
    .await;
    let (port, outside) = port_and_outside();
    let server = Server::start_in(
        tempfile::tempdir().unwrap(),
        port,
        |config, _| config.0.direct = Direct::Router as i32,
        Default::default(),
    )
    .await;
    let forwarded = Route::on(outside, listening(&server), listening(&server));
    server.app.portmap.ask(portmap::Router::At {
        address: Ipv4Addr::new(127, 0, 0, 1),
        search: standin.search,
    });
    let mut outcomes = server.app.portmap.outcomes();
    let held = outcomes.wait_for(|o| matches!(o, Outcome::Opened { quic: Some(_), .. }));
    tokio::time::timeout(PATIENCE, held).await.unwrap().unwrap();

    let at_router = format!("https://{}", forwarded.address);
    let ann = Seat::new("ann", readdressed(&server.org("home").await, &at_router)).await;
    let ben = Seat::new("ben", server.invite("home").await).await;
    let contents = vec![7; SIZE];
    tokio::time::timeout(PATIENCE, async {
        for attempt in 0.. {
            let before = forwarded.carried.load(Ordering::SeqCst);
            let text = format!("through the router {attempt}");
            a_file_arrives(&ann, &ben, ["ann", "ben"], &text, &contents).await;
            if forwarded.carried.load(Ordering::SeqCst) - before > CHUNK {
                return;
            }
        }
    })
    .await
    .expect("files go over QUIC");
    standin.stop().await;
}
