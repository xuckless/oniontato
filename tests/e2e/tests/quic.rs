//! Between a real app and a real server, over a path that can be spoiled: what goes over QUIC, and what happens when
//! it can't.

#![allow(clippy::unwrap_used)]

mod common;
#[path = "common/route.rs"]
mod route;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{PATIENCE, Seat, Server, a_file_arrives, readdressed};
use oniontato_protocol::QUIC_ALPN;
use rcgen::{CertificateParams, KeyPair};
use route::{Route, Udp};
use rustls::pki_types::{PrivateKeyDer, pem::PemObject as _};
use tokio::task::JoinHandle;

/// Large enough that no handshake or keep-alive could be taken for it.
const SIZE: usize = 2 << 20;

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

/// Sends files until one has gone over QUIC at both ends: the connection comes up beside the sign-in.
async fn until_files_take_quic([ann, ben]: &[Seat; 2], paths: [&Route; 2]) {
    let contents = vec![7; SIZE];
    tokio::time::timeout(PATIENCE, async {
        for attempt in 0.. {
            let before = carried(paths);
            let text = format!("over quic {attempt}");
            a_file_arrives(ann, ben, ["ann", "ben"], &text, &contents).await;
            let now = carried(paths);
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
}

#[tokio::test(flavor = "multi_thread")]
async fn files_go_over_quic_and_over_tcp_once_udp_dies() {
    let server = Server::start().await;
    let [one, two] = [
        Route::to(listening(&server)).await,
        Route::to(listening(&server)).await,
    ];
    let seats = apart(&server, [&one, &two]).await;
    until_files_take_quic(&seats, [&one, &two]).await;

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
    a_file_arrives(&ann, &ben, ["ann", "ben"], "no udp", &vec![9; SIZE]).await;
    assert_eq!(carried([&one, &two]), [0, 0]);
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
    assert_eq!(heard[1].load(Ordering::SeqCst), 0);
    serving.abort();
}
