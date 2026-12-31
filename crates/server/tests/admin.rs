//! Who the admin API answers: every route, with and without the token, from this computer and from another.

#![allow(clippy::unwrap_used)]

use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode, header};
use oniontato_admin_api::server_config::Certificate;
use oniontato_admin_api::{
    CONTENT_TYPE, CertificateFiles, DashboardAccess, NewOrg, PATH, prost::Message as _,
};
use oniontato_server::{App, admin, config::Config, reach::NoAdmin, router};
use tempfile::TempDir;
use tower::ServiceExt as _;

/// Every route. The ones that delete come last.
const ROUTES: [(Method, &str); 28] = [
    (Method::GET, "status"),
    (Method::GET, "live"),
    (Method::GET, "health"),
    (Method::GET, "logs"),
    (Method::PUT, "log-level"),
    (Method::GET, "config"),
    (Method::PUT, "config"),
    (Method::GET, "orgs"),
    (Method::POST, "orgs"),
    (Method::GET, "orgs/home"),
    (Method::PATCH, "orgs/home"),
    (Method::GET, "orgs/home/policy"),
    (Method::PUT, "orgs/home/policy"),
    (Method::GET, "orgs/home/members"),
    (Method::POST, "orgs/home/members/ann"),
    (Method::GET, "orgs/home/invites"),
    (Method::POST, "orgs/home/invites"),
    (Method::GET, "orgs/home/channels"),
    (Method::POST, "orgs/home/channels"),
    (Method::GET, "orgs/home/audit"),
    (Method::GET, "backups"),
    (Method::POST, "backups"),
    (Method::GET, "backup-key"),
    (Method::PUT, "way"),
    (Method::DELETE, "orgs/home/invites/00"),
    (Method::DELETE, "orgs/home"),
    (Method::GET, "orgs"),
    (Method::GET, "status"),
];

const HERE: &str = "127.0.0.1:50000";
const ELSEWHERE: &str = "203.0.113.9:50000";
/// Another computer, marked as the server marks what its relay tunnel brings.
const RELAYED: &str = "203.0.113.7:50000";

#[derive(Clone, Copy, Debug)]
enum Token {
    None,
    Wrong,
    Right,
}

struct Server {
    app: Arc<App>,
    dir: TempDir,
}

impl Server {
    async fn start(access: DashboardAccess, certificate: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.0.data_dir = dir.path().to_string_lossy().into_owned();
        config.0.keep_disk_free = 0;
        config.0.dashboard_access = access as i32;
        config.0.certificate = certificate.then(|| {
            Certificate::Files(CertificateFiles {
                cert: "cert.pem".into(),
                key: "key.pem".into(),
            })
        });
        let app = App::open(config, dir.path()).await.unwrap();
        Self { app, dir }
    }

    async fn ask(&self, method: &Method, path: &str, token: Token, peer: &str) -> StatusCode {
        let peer: SocketAddr = peer.parse().unwrap();
        let mut request = Request::builder()
            .method(method.clone())
            .uri(format!("{PATH}/{path}"))
            .header(header::HOST, "127.0.0.1:8443")
            .header(header::CONTENT_TYPE, CONTENT_TYPE)
            .extension(ConnectInfo(peer));
        let token = match token {
            Token::None => None,
            Token::Wrong => Some("0".repeat(64)),
            Token::Right => Some(admin::token(self.dir.path()).unwrap()),
        };
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        // Good enough to make the org that the other routes are about.
        let body = NewOrg {
            slug: "home".into(),
            name: "home".into(),
            description: String::new(),
        };
        let mut request = request.body(Body::from(body.encode_to_vec())).unwrap();
        if peer.ip().to_string() == "203.0.113.7" {
            request.extensions_mut().insert(NoAdmin);
        }
        router(self.app.clone())
            .oneshot(request)
            .await
            .unwrap()
            .status()
    }
}

#[tokio::test]
async fn every_route_answers_only_who_may_ask() {
    use DashboardAccess::{Network, ThisComputer};
    // Name, dashboard access, certificate, token, peer, what every route says; None: it lets the request through.
    let rows = [
        (
            "here, no token",
            ThisComputer,
            false,
            Token::None,
            HERE,
            Some(StatusCode::UNAUTHORIZED),
        ),
        (
            "here, wrong token",
            ThisComputer,
            false,
            Token::Wrong,
            HERE,
            Some(StatusCode::UNAUTHORIZED),
        ),
        ("here", ThisComputer, false, Token::Right, HERE, None),
        (
            "here over IPv6",
            ThisComputer,
            false,
            Token::Right,
            "[::1]:50000",
            None,
        ),
        (
            "elsewhere, closed",
            ThisComputer,
            true,
            Token::Right,
            ELSEWHERE,
            Some(StatusCode::FORBIDDEN),
        ),
        (
            "elsewhere, open without TLS",
            Network,
            false,
            Token::Right,
            ELSEWHERE,
            Some(StatusCode::FORBIDDEN),
        ),
        (
            "elsewhere, open, no token",
            Network,
            true,
            Token::None,
            ELSEWHERE,
            Some(StatusCode::UNAUTHORIZED),
        ),
        (
            "elsewhere, open, wrong token",
            Network,
            true,
            Token::Wrong,
            ELSEWHERE,
            Some(StatusCode::UNAUTHORIZED),
        ),
        (
            "elsewhere, open",
            Network,
            true,
            Token::Right,
            ELSEWHERE,
            None,
        ),
        (
            "through the relay, open",
            Network,
            true,
            Token::Right,
            RELAYED,
            Some(StatusCode::FORBIDDEN),
        ),
    ];
    for (name, access, certificate, token, peer, refusal) in rows {
        let server = Server::start(access, certificate).await;
        for (method, path) in &ROUTES {
            let status = server.ask(method, path, token, peer).await;
            match refusal {
                Some(refusal) => assert_eq!(status, refusal, "{name}: {method} {path}"),
                None => assert!(
                    status != StatusCode::UNAUTHORIZED && status != StatusCode::FORBIDDEN,
                    "{name}: {method} {path}: {status}"
                ),
            }
        }
    }
}

#[tokio::test]
async fn another_computer_is_slowed_down() {
    let server = Server::start(DashboardAccess::Network, true).await;
    let mut last = StatusCode::OK;
    for _ in 0..121 {
        last = server
            .ask(&Method::GET, "orgs", Token::Wrong, ELSEWHERE)
            .await;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
}
