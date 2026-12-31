//! A server behind somebody else's tunnel or proxy, played by one in this process. Real clients, real sockets.

mod common;
#[path = "common/pki.rs"]
mod pki;
#[path = "common/proxy.rs"]
mod proxy;

use std::{path::PathBuf, time::Duration};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use common::{PATIENCE, Person, Server, in_account};
use oniontato_admin_api::{CertificateFiles, server_config::Certificate};
use oniontato_client_core::{
    AccountId, Id,
    action::OrgAction,
    state::{Body, Connection, ConversationKind, Membership, Transfer},
};
use oniontato_protocol::{self as protocol, prost::Message as _};
use oniontato_server::config::Config;
use oniontato_tunnel::Options;
use pki::Authority;
use proxy::{Proxy, Way};
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest as _};

const INVITE: &str = "oniontato://join/";

/// The invite as it would read with `origin` for the server's address.
fn via(link: &str, origin: &str) -> String {
    let bytes = URL_SAFE_NO_PAD
        .decode(link.strip_prefix(INVITE).unwrap())
        .unwrap();
    let mut invite = protocol::InviteLink::decode(bytes.as_slice()).unwrap();
    invite.addresses = vec![origin.to_owned()];
    format!("{INVITE}{}", URL_SAFE_NO_PAD.encode(invite.encode_to_vec()))
}

/// A server with a certificate of its own, as one with a domain has.
async fn certified(authority: &Authority) -> Server {
    Server::start_with(
        |config, dir| {
            let files = authority.issue(dir, "server", &["localhost"]);
            config.0.certificate = Some(Certificate::Files(CertificateFiles {
                cert: files.cert.to_string_lossy().into_owned(),
                key: files.key.to_string_lossy().into_owned(),
            }));
        },
        Options::default(),
    )
    .await
}

struct Pair {
    ann: Person,
    a: AccountId,
    ben: Person,
    b: AccountId,
    direct: Id,
}

/// Two people who reach the server through the proxy.
async fn pair(server: &Server, proxy: &Proxy) -> Pair {
    let owner = server.org("home").await;
    let (ann, ben) = (Person::new("ann"), Person::new("ben"));
    let a = ann.join(via(&owner, &proxy.origin)).await;
    let b = ben
        .join(via(&server.invite("home").await, &proxy.origin))
        .await;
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

/// Ann sends a file that fills more than one part; ben gets it whole.
async fn exchanges_a_file(pair: &Pair) {
    let folder = tempfile::tempdir().unwrap();
    let path: PathBuf = folder.path().join("plan.bin");
    let bytes = vec![7; protocol::FILE_CHUNK + 100];
    std::fs::write(&path, &bytes).unwrap();
    pair.ann.act(
        pair.a,
        OrgAction::Send {
            conversation: pair.direct,
            text: "the plan".into(),
            reply_to: None,
            files: vec![path],
        },
    );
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
            let timeline = in_account(s, pair.b)?.timelines.get(&pair.direct)?;
            timeline.messages.iter().find_map(|m| match &m.body {
                Body::Text { files, .. } => files.iter().find_map(|f| match &f.transfer {
                    Transfer::Local(path) => Some(path.clone()),
                    _ => None,
                }),
                _ => None,
            })
        })
        .await;
    assert_eq!(std::fs::read(got).unwrap(), bytes);
}

/// The server signs no certificate for a visitor its proxy speaks for, or the client would refuse the proxy's.
#[tokio::test]
async fn joining_writing_and_sending_a_file_work_through_a_proxy() {
    for backend_tls in [false, true] {
        let authority = Authority::new();
        let server = if backend_tls {
            certified(&authority).await
        } else {
            Server::start().await
        };
        let way = Way {
            backend_tls,
            ..Way::default()
        };
        let proxy = Proxy::start(&authority, &server.app.cfg.listen, way).await;
        let pair = pair(&server, &proxy).await;
        pair.ann.say(pair.a, pair.direct, "through the tunnel");
        pair.ben
            .reads(pair.b, pair.direct, "through the tunnel")
            .await;
        exchanges_a_file(&pair).await;
    }
}

/// One socket through the proxy, as the app opens it; the HTTP status when it is refused.
async fn socket(proxy: &Proxy) -> Result<impl Sized, u16> {
    let url = format!(
        "{}{}",
        proxy.origin.replacen("http", "ws", 1),
        protocol::WS_PATH
    );
    let mut request = url.into_client_request().unwrap();
    request
        .headers_mut()
        .insert("user-agent", "oniontato".parse().unwrap());
    let connector = tokio_tungstenite::Connector::Rustls(proxy.trusting.clone());
    match tokio_tungstenite::connect_async_tls_with_config(request, None, false, Some(connector))
        .await
    {
        Ok((socket, _)) => Ok(socket),
        Err(tungstenite::Error::Http(answer)) => Err(answer.status().as_u16()),
        Err(other) => panic!("{other}"),
    }
}

#[tokio::test]
async fn two_visitors_of_one_proxy_have_limits_of_their_own() {
    let authority = Authority::new();
    let server = Server::start().await;
    // By address: Windows takes two seconds to find that nothing listens for "localhost" on ::1, and over 65 sockets
    // the server drops the first ones, which say nothing, before the last is open.
    let from = |visitor| Way {
        host: "127.0.0.1",
        visitor,
        ..Way::default()
    };
    let one = Proxy::start(&authority, &server.app.cfg.listen, from("203.0.113.1")).await;
    let other = Proxy::start(&authority, &server.app.cfg.listen, from("203.0.113.2")).await;
    let most = server.app.limits.rates.connections_per_address;
    let mut held = Vec::new();
    for _ in 0..most {
        let Ok(held_one) = socket(&one).await else {
            panic!("under the limit");
        };
        held.push(held_one);
    }
    assert_eq!(socket(&one).await.err(), Some(429));
    assert!(socket(&other).await.is_ok(), "another visitor");
}

#[tokio::test]
async fn the_admin_api_is_refused_through_the_proxy() {
    let authority = Authority::new();
    let server = Server::start().await;
    let proxy = Proxy::start(&authority, &server.app.cfg.listen, Way::default()).await;
    let token = oniontato_server::admin::token(server.dir.path()).unwrap();
    let ca = reqwest::Certificate::from_der(authority.der().as_ref()).unwrap();
    let http = reqwest::Client::builder()
        .add_root_certificate(ca)
        .user_agent("oniontato")
        .build()
        .unwrap();
    let answer = http
        .get(format!("{}/admin/api/status", proxy.origin))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 403);
}

/// Some tunnels add nothing: their visitors still ask for the server by its public name.
#[tokio::test]
async fn the_admin_api_is_refused_to_whoever_asks_for_another_name() {
    let server = Server::start().await;
    let token = oniontato_server::admin::token(server.dir.path()).unwrap();
    let url = format!("http://{}/admin/api/status", server.app.cfg.listen);
    for (host, status) in [
        (None, 200),
        (Some("localhost:8443"), 200),
        (Some("[::1]"), 200),
        (Some("chat.example.com"), 403),
        (Some("tidy-words.trycloudflare.com"), 403),
        (Some("box.tail1234.ts.net:8443"), 403),
        (Some("localhost@chat.example.com"), 403),
    ] {
        let mut request = reqwest::Client::new().get(&url).bearer_auth(&token);
        if let Some(host) = host {
            request = request.header(reqwest::header::HOST, host);
        }
        let answer = request.send().await.unwrap();
        assert_eq!(answer.status(), status, "{host:?}");
    }
}

async fn online_again(person: &Person, account: AccountId) {
    for wanted in [false, true] {
        person
            .until(&format!("online: {wanted}"), |s| {
                let online = in_account(s, account)?.connection == Connection::Online;
                (online == wanted).then_some(())
            })
            .await;
    }
}

/// The server gets a new address while an app is away. The app comes back by an old one, learns the new one, and
/// still finds the server when the old one is gone.
#[tokio::test]
async fn an_app_that_was_away_learns_the_new_address_by_an_old_one() {
    let authority = Authority::new();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let listen = format!("127.0.0.1:{port}");
    let named = |host| Way {
        host,
        ..Way::default()
    };
    let old = Proxy::start(&authority, &listen, named("old.localhost")).await;
    let new = Proxy::start(&authority, &listen, named("new.localhost")).await;
    let at = |origins: Vec<String>| {
        move |config: &mut Config, _: &std::path::Path| config.0.public_origins = origins
    };
    let dir = tempfile::tempdir().unwrap();
    let before = at(vec![old.origin.clone()]);
    let mut server = Server::start_in(dir, port, before, Options::default()).await;
    let ann = Person::new("ann");
    // The invite carries the owner's address.
    let a = ann.join(server.org("home").await).await;

    // Ann's app is closed, and the server moves.
    let Person {
        client, dir, name, ..
    } = ann;
    let mut ended = client.changes();
    drop(client);
    while futures::StreamExt::next(&mut ended).await.is_some() {}
    server.stop().await;
    let data = std::mem::replace(&mut server.dir, tempfile::tempdir().unwrap());
    let after = at(vec![new.origin.clone(), old.origin.clone()]);
    let _server = Server::start_in(data, port, after, Options::default()).await;

    let mut ann = Person {
        away: None,
        client: Person::client(dir.path()),
        dir,
        name,
    };
    let online = |s: &oniontato_client_core::AppState| {
        (in_account(s, a)?.connection == Connection::Online).then_some(())
    };
    ann.until("back by the old address", online).await;
    drop(old);
    online_again(&ann, a).await;
    // And it is kept: a start with the old one gone needs only the new one.
    ann.restart().await;
    ann.until("back by the new address", online).await;
}

/// What the server answers may hold what a proxy must not keep for the next visitor.
#[tokio::test]
async fn no_answer_may_be_cached() {
    let server = Server::start().await;
    for path in ["/admin/api/status", "/v2/files/00/0", "/nothing"] {
        let url = format!("http://{}{path}", server.app.cfg.listen);
        let answer = reqwest::get(url).await.unwrap();
        let said = answer.headers().get("cache-control");
        assert_eq!(
            said.map(|v| v.to_str().unwrap()),
            Some("no-store"),
            "{path}"
        );
    }
}

/// Proxies cut what stays silent (nginx after 60 s, Cloudflare after 100): the pings must come well before.
#[tokio::test]
async fn a_quiet_socket_outlives_a_proxy_that_cuts_idle_ones() {
    let authority = Authority::new();
    let server = Server::start().await;
    let way = Way {
        idle: Duration::from_secs(25),
        ..Way::default()
    };
    let mut proxy = Proxy::start(&authority, &server.app.cfg.listen, way).await;
    let owner = server.org("home").await;
    let ann = Person::new("ann");
    let a = ann.join(via(&owner, &proxy.origin)).await;
    let mut changes = ann.client.changes();
    let watching = async {
        // Frames stop once the catching up is over; the next in each direction are a ping and its pong.
        loop {
            let settled = tokio::time::timeout(Duration::from_secs(2), proxy.traffic.changed());
            if settled.await.is_err() {
                break;
            }
        }
        let before = *proxy.traffic.borrow();
        proxy
            .traffic
            .wait_for(|now| now[0] > before[0] && now[1] > before[1])
            .await
            .unwrap();
    };
    let dropped = async {
        loop {
            let state = ann.client.state();
            let online = in_account(&state, a).map(|a| a.connection == Connection::Online);
            if online != Some(true) {
                return;
            }
            futures::StreamExt::next(&mut changes).await.unwrap();
        }
    };
    tokio::time::timeout(PATIENCE * 3, async {
        tokio::select! {
            () = watching => {}
            () = dropped => panic!("the socket was cut"),
        }
    })
    .await
    .expect("a ping and its pong");
}
