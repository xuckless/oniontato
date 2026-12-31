//! Whom this client believes when a server shows a certificate. A real build believes the web's usual authorities and
//! nothing else. The `test-roots` feature, which only the end-to-end tests turn on, can add a test authority; no
//! setting, file or environment variable can.

use oniontato_protocol::Versions;
use tokio_tungstenite::Connector;

#[cfg(feature = "test-roots")]
static ROOTS: std::sync::Mutex<Vec<Vec<u8>>> = std::sync::Mutex::new(Vec::new());

#[cfg(feature = "test-roots")]
static CLOCKS: std::sync::Mutex<Vec<(std::path::PathBuf, i64)>> = std::sync::Mutex::new(Vec::new());
#[cfg(feature = "test-roots")]
thread_local!(static CLOCK_ERROR: std::cell::Cell<i64> = const { std::cell::Cell::new(0) });

/// Clients opened on this data folder from now on believe it to be `ahead_ms` later than it is.
#[cfg(feature = "test-roots")]
pub fn set_test_clock(data_dir: &std::path::Path, ahead_ms: i64) {
    CLOCKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push((data_dir.to_owned(), ahead_ms));
}

#[cfg(feature = "test-roots")]
static SPOKEN: std::sync::Mutex<Vec<(std::path::PathBuf, Versions)>> =
    std::sync::Mutex::new(Vec::new());
#[cfg(feature = "test-roots")]
thread_local!(static SPEAKS: std::cell::Cell<Versions> = const { std::cell::Cell::new(oniontato_protocol::VERSIONS) });

/// Clients opened on this data folder from now on speak these protocol versions, as a later or older app would.
#[cfg(feature = "test-roots")]
pub fn set_test_versions(data_dir: &std::path::Path, versions: Versions) {
    SPOKEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push((data_dir.to_owned(), versions));
}

/// The protocol versions this app speaks.
pub(crate) fn speaks() -> Versions {
    #[cfg(feature = "test-roots")]
    return SPEAKS.get();
    #[cfg(not(feature = "test-roots"))]
    oniontato_protocol::VERSIONS
}

/// Takes up the clock set for this folder; each engine has a thread of its own.
#[cfg(feature = "test-roots")]
pub(crate) fn use_test_clock(data_dir: &std::path::Path) {
    let clocks = CLOCKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let ahead = clocks.iter().rev().find(|(dir, _)| dir == data_dir);
    CLOCK_ERROR.set(ahead.map_or(0, |(_, ahead)| *ahead));
    let spoken = SPOKEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let speaks = spoken.iter().rev().find(|(dir, _)| dir == data_dir);
    SPEAKS.set(speaks.map_or(oniontato_protocol::VERSIONS, |(_, speaks)| *speaks));
}

#[cfg(feature = "test-roots")]
pub(crate) fn clock_error() -> i64 {
    CLOCK_ERROR.get()
}

/// Believe the authority with this DER certificate from now on, in this process.
#[cfg(feature = "test-roots")]
pub fn trust_test_root(der: &[u8]) {
    ROOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(der.to_vec());
}

#[cfg(feature = "test-roots")]
fn roots() -> Vec<Vec<u8>> {
    ROOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// For the WebSocket. `None`: the library's own choice, the web's authorities.
pub(crate) fn connector() -> Option<Connector> {
    #[cfg(feature = "test-roots")]
    if !roots().is_empty() {
        let mut store = rustls::RootCertStore::empty();
        store.add_parsable_certificates(roots().into_iter().map(Into::into));
        // The same provider as the installed one, which the library takes when there is no connector.
        let provider = std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .ok()?
            .with_root_certificates(store)
            .with_no_client_auth();
        return Some(Connector::Rustls(std::sync::Arc::new(config)));
    }
    None
}

/// How the app names itself on the socket and over HTTP.
pub(crate) const AGENT: &str = "oniontato";

/// aws-lc for every TLS connection of this process: its first key exchange is the post-quantum X25519MLKEM768.
pub(crate) fn install_provider() {
    // Already installed is fine.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

/// For file transfers.
pub(crate) fn http() -> reqwest::Client {
    install_provider();
    let builder = || reqwest::Client::builder().user_agent(AGENT);
    #[cfg(feature = "test-roots")]
    {
        let trusted = roots()
            .iter()
            .filter_map(|der| reqwest::Certificate::from_der(der).ok())
            .fold(builder(), |builder, root| {
                builder.add_root_certificate(root)
            });
        if let Ok(client) = trusted.build() {
            return client;
        }
    }
    builder().build().unwrap_or_default()
}
