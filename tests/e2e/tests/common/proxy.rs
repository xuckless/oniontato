//! A stand-in for what people put in front of a server (cloudflared, `tailscale serve`, ngrok, Caddy): it ends TLS,
//! adds the headers they add, takes only clients that name themselves and cuts sockets that fall silent.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use oniontato_client_core::trust_test_root;
use rustls::pki_types::{PrivateKeyDer, ServerName, pem::PemObject as _};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};
use tokio_rustls::{TlsAcceptor, TlsConnector};

use crate::pki::Authority;

#[derive(Clone, Copy)]
pub struct Way {
    /// The name it is reached by.
    pub host: &'static str,
    /// The address this proxy says its visitors have.
    pub visitor: &'static str,
    /// Speaks TLS to the server too, not caring which certificate it gets (cloudflared's `noTLSVerify`).
    pub backend_tls: bool,
    pub idle: Duration,
}

impl Default for Way {
    fn default() -> Self {
        Self {
            host: "localhost",
            visitor: "203.0.113.1",
            backend_tls: false,
            idle: Duration::from_secs(300),
        }
    }
}

pub struct Proxy {
    pub origin: String,
    /// TLS as a visitor who believes its certificate speaks it.
    pub trusting: Arc<rustls::ClientConfig>,
    /// Reads from visitors and from the server, on sockets that were upgraded.
    pub traffic: watch::Receiver<[u64; 2]>,
    task: JoinHandle<()>,
}

impl Drop for Proxy {
    /// Its connections go with it.
    fn drop(&mut self) {
        self.task.abort();
    }
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

struct Shared {
    way: Way,
    to: SocketAddr,
    tls: TlsAcceptor,
    backend: TlsConnector,
    traffic: watch::Sender<[u64; 2]>,
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

impl Proxy {
    /// In front of the server at `to`. Its certificate is from `authority`, which clients made from now on believe.
    pub async fn start(authority: &Authority, to: &str, way: Way) -> Self {
        trust_test_root(authority.der().as_ref());
        let dir = tempfile::tempdir().unwrap();
        let files = authority.issue(dir.path(), "proxy", &[way.host]);
        let key = PrivateKeyDer::from_pem_file(&files.key).unwrap();
        let server = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![files.leaf], key)
            .unwrap();
        let client = rustls::ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(authority.roots())
            .with_no_client_auth();
        let client = Arc::new(client);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let origin = format!("https://{}:{port}", way.host);
        let (traffic, seen) = watch::channel([0, 0]);
        let shared = Arc::new(Shared {
            way,
            to: to.parse().unwrap(),
            tls: TlsAcceptor::from(Arc::new(server)),
            backend: TlsConnector::from(client.clone()),
            traffic,
        });
        let task = tokio::spawn(async move {
            let mut open = JoinSet::new();
            while let Ok((visitor, _)) = listener.accept().await {
                open.spawn(carry(shared.clone(), visitor));
            }
        });
        Self {
            origin,
            trusting: client,
            traffic: seen,
            task,
        }
    }
}

/// One request, or one socket once upgraded.
async fn carry(shared: Arc<Shared>, visitor: TcpStream) -> std::io::Result<()> {
    let mut visitor = BufReader::new(shared.tls.accept(visitor).await?);
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if visitor.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        match line.trim_end() {
            "" => break,
            line => lines.push(line.to_owned()),
        }
    }
    let header = |name: &str| {
        lines.iter().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    };
    if header("user-agent") != Some("oniontato") {
        let refusal = "HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        visitor.write_all(refusal.as_bytes()).await?;
        return visitor.shutdown().await;
    }
    let upgrade = header("upgrade").is_some();
    let host = header("host").unwrap_or_default().to_owned();
    // Appended to what the visitor sent, as the real ones do.
    let forwarded = header("x-forwarded-for").map_or_else(
        || shared.way.visitor.to_owned(),
        |said| format!("{said}, {}", shared.way.visitor),
    );
    lines.retain(|line| {
        let name = line.split(':').next().unwrap_or_default();
        !(name.eq_ignore_ascii_case("x-forwarded-for")
            || !upgrade && name.eq_ignore_ascii_case("connection"))
    });
    lines.push(format!("x-forwarded-for: {forwarded}"));
    lines.push("x-forwarded-proto: https".into());
    lines.push(format!("x-forwarded-host: {host}"));
    if !upgrade {
        lines.push("connection: close".into());
    }
    let server = TcpStream::connect(shared.to).await?;
    let mut server: Box<dyn Stream> = match shared.way.backend_tls {
        true => {
            let name = ServerName::try_from("localhost").map_err(std::io::Error::other)?;
            Box::new(shared.backend.connect(name, server).await?)
        }
        false => Box::new(server),
    };
    let head = lines.join("\r\n") + "\r\n\r\n";
    server.write_all(head.as_bytes()).await?;
    server.write_all(visitor.buffer()).await?;
    let mut visitor = visitor.into_inner();
    let (mut up, mut down) = (vec![0; 16 * 1024], vec![0; 16 * 1024]);
    loop {
        let (from_visitor, read) = tokio::select! {
            read = visitor.read(&mut up) => (true, read?),
            read = server.read(&mut down) => (false, read?),
            () = tokio::time::sleep(shared.way.idle) => break,
        };
        if read == 0 {
            break;
        }
        match from_visitor {
            true => server.write_all(&up[..read]).await?,
            false => visitor.write_all(&down[..read]).await?,
        }
        if upgrade {
            shared
                .traffic
                .send_modify(|seen| seen[usize::from(!from_visitor)] += 1);
        }
    }
    let _ = visitor.shutdown().await;
    server.shutdown().await
}
