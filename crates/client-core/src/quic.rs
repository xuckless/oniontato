//! QUIC to a server that offered it: one connection for the account, a stream for each request. Every stream is what a
//! TCP connection would be, so requests and answers are the same on both. The certificate is held to the same rule.

use std::{sync::Arc, time::Duration};

use hyper::header::{CONNECTION, HOST, HeaderValue, USER_AGENT};
use hyper_util::rt::TokioIo;
use oniontato_protocol::QUIC_ALPN;
use oniontato_tunnel::mux;
use rustls::pki_types::CertificateDer;
use tokio::{net::lookup_host, task::JoinSet};

use crate::trust::{self, Shown};

/// How long silence may last, and how often the app breaks it.
const SILENCE: Duration = Duration::from_secs(20);
const KEEP_ALIVE: Duration = Duration::from_secs(5);
/// What one stream and the whole connection may bring before it is read.
const STREAM_WINDOW: u32 = 2 * 1024 * 1024;
const WINDOW: u32 = 16 * 1024 * 1024;
/// File streams give way to anything else the connection carries.
const FILES: i32 = -1;

/// A connection to the host of `origin` on `port`, and what it showed: nothing may be said on it until that is held
/// to what the server signed. `None`: not over QUIC, whatever the reason, and TCP is there.
pub(crate) async fn open(origin: &str, port: u16) -> Option<(quinn::Connection, Shown)> {
    let host = origin.strip_prefix("https://")?;
    let host = match host.rsplit_once(':') {
        Some((host, given)) if given.parse::<u16>().is_ok() => host,
        _ => host,
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let (mut tls, unproven) = trust::socket().ok()?;
    tls.alpn_protocols = vec![QUIC_ALPN.to_vec()];
    let tls = quinn::crypto::rustls::QuicClientConfig::try_from(tls).ok()?;
    let mut config = quinn::ClientConfig::new(Arc::new(tls));
    let mut transport = mux::transport(SILENCE, 0);
    transport
        .keep_alive_interval(Some(KEEP_ALIVE))
        .stream_receive_window(STREAM_WINDOW.into())
        .receive_window(WINDOW.into());
    config.transport_config(Arc::new(transport));

    for address in lookup_host((host, port)).await.ok()? {
        let any: std::net::IpAddr = match address {
            std::net::SocketAddr::V4(_) => std::net::Ipv4Addr::UNSPECIFIED.into(),
            std::net::SocketAddr::V6(_) => std::net::Ipv6Addr::UNSPECIFIED.into(),
        };
        let endpoint = quinn::Endpoint::client((any, 0).into()).ok()?;
        let connecting = endpoint.connect_with(config.clone(), address, host).ok()?;
        let Ok(connection) = connecting.await else {
            continue;
        };
        let identity = connection.peer_identity()?;
        let certificates = identity.downcast::<Vec<CertificateDer<'static>>>().ok()?;
        let shown = trust::shown(certificates.first(), &unproven);
        return Some((connection, shown));
    }
    None
}

/// [`open`], for a server already greeted over TCP: the same certificate, or nothing.
pub(crate) async fn dial(origin: &str, port: u16, signed: &[u8]) -> Option<quinn::Connection> {
    let (connection, shown) = open(origin, port).await?;
    shown.proven_by(signed).ok().map(|_| connection)
}

/// One request on a stream of its own, answered as `reqwest` answers. `None`: no answer came this way.
pub(crate) async fn send(
    connection: &quinn::Connection,
    request: reqwest::Request,
) -> Option<reqwest::Response> {
    let mut request = hyper::Request::<reqwest::Body>::try_from(request).ok()?;
    // As HTTP/1.1 puts it to a server: the host in a header, the path in the line.
    let host = request.uri().authority()?.as_str();
    let host = HeaderValue::from_str(host).ok()?;
    let path = request.uri().path_and_query()?.clone();
    *request.uri_mut() = path.into();
    let headers = request.headers_mut();
    headers.insert(HOST, host);
    headers.insert(USER_AGENT, HeaderValue::from_static(trust::AGENT));
    headers.insert(CONNECTION, HeaderValue::from_static("close"));

    let (sent, received) = connection.open_bi().await.ok()?;
    // Fails only for a stream that is already over.
    let _ = sent.set_priority(FILES);
    let stream = TokioIo::new(mux::quic_stream((sent, received), None));
    let (mut sender, driver) = hyper::client::conn::http1::handshake(stream).await.ok()?;
    // Dropped with this future, so that a cancelled transfer stops.
    let mut driving = JoinSet::new();
    driving.spawn(driver);
    let response = sender.send_request(request).await.ok()?;
    let (head, body) = response.into_parts();
    let whole = reqwest::Response::from(hyper::Response::new(reqwest::Body::wrap(body)));
    let body = whole.bytes().await.ok()?;
    Some(hyper::Response::from_parts(head, body).into())
}
