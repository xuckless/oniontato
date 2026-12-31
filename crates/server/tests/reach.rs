//! Who may speak plain HTTP to the server, as its own settings say.

#![allow(clippy::unwrap_used)]

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use oniontato_admin_api::{DashboardAccess, Direct};
use oniontato_server::{App, admin, config::Config, reach, router, stats};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(10);
/// A part of a file that does not exist.
const FILE: &str = "/v2/files/00000000000000000000000000000000/0";

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// This computer's address on its network: not loopback, yet it never leaves the computer.
fn lan() -> IpAddr {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    // Picks a route; nothing is sent. The address is reserved for documentation.
    socket
        .connect("192.0.2.1:9")
        .expect("a network besides loopback");
    socket.local_addr().unwrap().ip()
}

struct Server {
    app: Arc<App>,
    port: u16,
    _dir: TempDir,
    serving: JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

impl Server {
    async fn start(configure: impl FnOnce(&mut Config)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let port = free_port();
        let mut config = Config::default();
        config.0.listen = format!("0.0.0.0:{port}");
        config.0.data_dir = dir.path().to_string_lossy().into_owned();
        configure(&mut config);
        let app = App::open(config, dir.path()).await.unwrap();
        let kept = app.clone();
        let shared = app.clone();
        let serving = tokio::spawn(async move {
            reach::serve(shared.clone(), router(shared)).await.unwrap();
        });
        timeout(PATIENCE, async {
            while TcpStream::connect(("127.0.0.1", port)).await.is_err() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the server listens");
        Self {
            app: kept,
            port,
            _dir: dir,
            serving,
        }
    }

    /// The status line of a plain HTTP request for `path`, or nothing when the server hangs up.
    async fn plain(&self, host: IpAddr, path: &str) -> Option<String> {
        let mut stream = TcpStream::connect((host, self.port)).await.unwrap();
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        let mut answer = Vec::new();
        let talk = async {
            stream.write_all(request.as_bytes()).await?;
            stream.read_to_end(&mut answer).await
        };
        let _ = timeout(PATIENCE, talk).await.expect("an end");
        let answer = String::from_utf8_lossy(&answer);
        answer.lines().next().map(str::to_owned)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_this_computer_speaks_plain_http_unless_the_owner_says_otherwise() {
    let loopback: IpAddr = "127.0.0.1".parse().unwrap();
    for (others, host, path, answered) in [
        (false, loopback, "/admin/api/status", Some("401")),
        (false, lan(), "/admin/api/status", None),
        (false, lan(), FILE, None),
        (true, lan(), FILE, Some("401")),
        // Plain HTTP from elsewhere never opens the admin API.
        (true, lan(), "/admin/api/status", Some("403")),
    ] {
        let server = Server::start(|config| config.0.plain_http_for_others = others).await;
        let line = server.plain(host, path).await;
        match answered {
            Some(status) => assert!(
                line.as_ref().is_some_and(|line| line.contains(status)),
                "{others} {host} {path}: {line:?}"
            ),
            None => assert_eq!(line, None, "{others} {host} {path}"),
        }
    }
}

/// Without a domain the server makes its own certificate. Until the owner chose a way that needs it, only this
/// computer gets an answer under it; and it never opens the admin API to another.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_s_own_certificate_answers_others_only_when_chosen() {
    use Direct::{Home, Off, Router};
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let http = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    let loopback: IpAddr = "127.0.0.1".parse().unwrap();
    const STATUS: &str = "/admin/api/status";
    // What was chosen, from where, what is asked, the answer; None: closed before TLS.
    for (direct, from, path, answer) in [
        (Off, loopback, FILE, Some(401)),
        (Off, lan(), FILE, None),
        (Off, lan(), STATUS, None),
        (Home, lan(), FILE, Some(401)),
        (Home, lan(), STATUS, Some(403)),
        (Router, lan(), FILE, Some(401)),
        (Router, lan(), STATUS, Some(403)),
    ] {
        let server = Server::start(|config| {
            config.0.direct = direct as i32;
            config.0.dashboard_access = DashboardAccess::Network as i32;
        })
        .await;
        let url = format!("https://{}{path}", SocketAddr::new(from, server.port));
        let mut request = http.get(url);
        if path == STATUS {
            let token = admin::token(server._dir.path()).unwrap();
            request = request.bearer_auth(token);
        }
        let got = request.send().await.ok().map(|got| got.status().as_u16());
        assert_eq!(got, answer, "{direct:?} {from} {path}");
        // One closed before TLS counts as turned away.
        let turned_away = stats::live(&server.app, 0).await.unwrap().requests_limited;
        assert_eq!(
            turned_away > 0,
            answer.is_none(),
            "{direct:?} {from} {path}"
        );
    }
}
