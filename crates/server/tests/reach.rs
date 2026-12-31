//! What the server's own settings let in and how fast: plain HTTP, and the total bandwidth cap.

#![allow(clippy::unwrap_used)]

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use oniontato_server::{App, config::Config, reach, router, turn};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpStream, UdpSocket};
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
            app,
            port,
            _dir: dir,
            serving,
        }
    }

    /// The status line of the last of `times` plain HTTP requests for `path` on one connection, or nothing when the
    /// server hangs up.
    async fn plain(&self, host: IpAddr, path: &str, times: usize) -> Option<String> {
        let mut stream = TcpStream::connect((host, self.port)).await.unwrap();
        let request =
            |then: &str| format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: {then}\r\n\r\n");
        let mut answer = Vec::new();
        let talk = async {
            for _ in 1..times {
                stream.write_all(request("keep-alive").as_bytes()).await?;
                // Every answer here is small enough to arrive at once.
                let _ = stream.read(&mut [0; 4096]).await?;
            }
            stream.write_all(request("close").as_bytes()).await?;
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
        let line = server.plain(host, path, 1).await;
        match answered {
            Some(status) => assert!(
                line.as_ref().is_some_and(|line| line.contains(status)),
                "{others} {host} {path}: {line:?}"
            ),
            None => assert_eq!(line, None, "{others} {host} {path}"),
        }
    }
}

/// A STUN binding request of about a thousand bytes, which the call port answers.
fn binding(number: u8) -> Vec<u8> {
    const PADDING: u16 = 1000;
    let mut request = vec![0, 1];
    request.extend((PADDING + 4).to_be_bytes());
    request.extend([0x21, 0x12, 0xa4, 0x42]);
    request.extend([number; 12]);
    // SOFTWARE, an attribute that may hold any text.
    request.extend([0x80, 0x22]);
    request.extend(PADDING.to_be_bytes());
    request.extend([b'x'; PADDING as usize]);
    request
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_and_connections_share_the_total_cap() {
    let call_port = free_port();
    // 100 kB a second.
    let server = Server::start(|config| {
        config.0.bandwidth_bps = 800_000;
        config.0.call_port = u32::from(call_port);
    })
    .await;
    let _turn = turn::start(&server.app).await.unwrap();
    let here: IpAddr = "127.0.0.1".parse().unwrap();

    let started = Instant::now();
    assert!(server.plain(here, "/admin/api/status", 2).await.is_some());
    assert!(started.elapsed() < Duration::from_millis(300), "idle");

    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    socket
        .connect(SocketAddr::new(here, call_port))
        .await
        .unwrap();
    // Most of a second's worth, each answered before the next so that all of it is counted.
    let mut answer = [0; 2048];
    for number in 0..80 {
        socket.send(&binding(number)).await.unwrap();
        timeout(PATIENCE, socket.recv(&mut answer))
            .await
            .expect("an answer")
            .unwrap();
    }
    let started = Instant::now();
    assert!(server.plain(here, "/admin/api/status", 2).await.is_some());
    assert!(
        started.elapsed() > Duration::from_millis(300),
        "the connection made way: {:?}",
        started.elapsed()
    );
}
