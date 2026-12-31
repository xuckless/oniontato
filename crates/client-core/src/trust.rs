//! Whom this client believes when a server shows a certificate. A real build believes the web's usual authorities and
//! nothing else. The `test-roots` feature, which only the end-to-end tests turn on, can add a test authority; no
//! setting, file or environment variable can.

use tokio_tungstenite::Connector;

#[cfg(feature = "test-roots")]
static ROOTS: std::sync::Mutex<Vec<Vec<u8>>> = std::sync::Mutex::new(Vec::new());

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

/// For file transfers.
pub(crate) fn http() -> reqwest::Client {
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
