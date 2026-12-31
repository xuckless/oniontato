//! The server's certificate: from Let's Encrypt (TLS-ALPN-01, on the same port), from files, or without a domain one
//! the server makes itself, which apps accept at an IP address once the server has signed it.

use std::cell::Cell;
use std::io::{self, Write as _};
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, OnceLock, Weak};

use futures::StreamExt;
use oniontato_admin_api::server_config::Certificate;
use oniontato_admin_api::status::Reach;
use oniontato_admin_api::{AutomaticCertificate, CertificateFiles};
use oniontato_protocol::Ack;
use oniontato_tunnel::certs::CertFiles;
use rustls::ServerConfig;
use rustls::crypto::aws_lc_rs;
use rustls::server::{ClientHello, NoServerSessionStorage, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls_acme::acme::ACME_TLS_ALPN_NAME;
use rustls_acme::caches::DirCache;
use rustls_acme::{AcmeConfig, EventOk, is_tls_alpn_challenge};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::oneshot;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

use crate::Error;
use crate::app::App;
use crate::config::Config;
use crate::health;
use crate::reach::{self, Way};

const HTTP: &[u8] = b"http/1.1";

/// The SHA-256 of the certificate one connection was served, which `Challenge` tells its client.
/// All zeros when there was no TLS here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CertHash(pub [u8; 32]);

tokio::task_local! {
    /// Where the handshake running on this task notes the certificate it was given.
    static SERVED: Cell<CertHash>;
}

/// The handshake, and what it served.
pub(crate) async fn accept<T: AsyncRead + AsyncWrite + Unpin>(
    acceptor: &TlsAcceptor,
    io: T,
) -> io::Result<(TlsStream<T>, CertHash)> {
    SERVED
        .scope(Cell::default(), async {
            let stream = acceptor.accept(io).await?;
            Ok((stream, SERVED.with(Cell::get)))
        })
        .await
}

/// `base` for one connection that no [`accept`] runs, as QUIC's: what it serves is noted in the cell.
pub(crate) fn noting(base: &ServerConfig) -> (ServerConfig, Arc<OnceLock<CertHash>>) {
    let served = Arc::default();
    let mut config = base.clone();
    config.cert_resolver = Arc::new(Noting {
        inner: Arc::clone(&base.cert_resolver),
        served: Arc::clone(&served),
    });
    (config, served)
}

#[derive(Debug)]
struct Noting {
    inner: Arc<dyn ResolvesServerCert>,
    served: Arc<OnceLock<CertHash>>,
}

impl ResolvesServerCert for Noting {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        SERVED.sync_scope(Cell::default(), || {
            let key = self.inner.resolve(hello);
            // Set once: a connection has one handshake.
            let _ = self.served.set(SERVED.with(Cell::get));
            key
        })
    }
}

struct Recorded {
    inner: Arc<dyn ResolvesServerCert>,
    /// Ends the certificate's renewal when the last acceptor using it is gone.
    _renewing: Option<oneshot::Sender<()>>,
    /// Where the end of what is served is noted, for the health check.
    ends: Arc<AtomicI64>,
}

impl std::fmt::Debug for Recorded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Recorded")
    }
}

impl ResolvesServerCert for Recorded {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let challenge = is_tls_alpn_challenge(&hello);
        let key = self.inner.resolve(hello)?;
        if !challenge && let Some(leaf) = key.cert.first() {
            // Outside `accept` there is nobody to tell.
            let _ = SERVED.try_with(|served| served.set(CertHash(Sha256::digest(leaf).into())));
            if let Some(ends) = health::certificate_end(leaf) {
                self.ends.store(ends, Ordering::Relaxed);
            }
        }
        Some(key)
    }
}

/// Let's Encrypt's production directory. Unit tests point at a closed port, so they never leave this computer.
#[cfg(not(test))]
const DIRECTORY: &str = rustls_acme::acme::LETS_ENCRYPT_PRODUCTION_DIRECTORY;
#[cfg(test)]
const DIRECTORY: &str = "https://127.0.0.1:1/directory";

/// The folder of the account and certificate keys: only the server's user may read it.
fn key_folder(data_dir: &str) -> Result<std::path::PathBuf, Error> {
    let folder = Path::new(data_dir).join("acme");
    std::fs::create_dir_all(&folder)?;
    #[cfg(unix)]
    std::fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(folder)
}

const OWN_CERTIFICATE: &str = "own-cert.pem";
const OWN_KEY: &str = "own-cert.key";

/// The certificate the server made itself, made on the first use and kept. No authority vouches for it and no name in
/// it matters: apps hold it to the hash the server signs.
fn own_certificate(data_dir: &str) -> Result<CertFiles, Error> {
    let dir = Path::new(data_dir);
    let (cert, key) = (dir.join(OWN_CERTIFICATE), dir.join(OWN_KEY));
    // A crash between the two files leaves no certificate, and both are made again.
    if !cert.exists() {
        std::fs::create_dir_all(dir)?;
        let made = rcgen::generate_simple_self_signed(["oniontato.invalid".to_owned()])
            .map_err(Error::internal)?;
        private_file(&key, made.signing_key.serialize_pem().as_bytes())?;
        private_file(&cert, made.cert.pem().as_bytes())?;
    }
    CertFiles::open(cert, key).map_err(Error::internal)
}

/// Written whole, readable by the server's user alone.
fn private_file(path: &Path, content: &[u8]) -> Result<(), Error> {
    let partial = path.with_extension("partial");
    // One left by a crash may have other rights.
    let _ = std::fs::remove_file(&partial);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&partial)?;
    file.write_all(content)?;
    file.sync_all()?;
    std::fs::rename(&partial, path)?;
    Ok(())
}

/// Whether connections to this server's own port are served the certificate it made itself.
pub(crate) fn serves_own_certificate(cfg: &Config) -> bool {
    match cfg.certificate {
        None => true,
        Some(Certificate::Automatic(_)) => cfg.domain.is_none(),
        Some(Certificate::Files(_)) => false,
    }
}

/// The TLS for connections that arrive under `domain`. There is always some. `way` is where the state of an automatic
/// certificate is reported.
pub(crate) fn acceptor(
    app: &Arc<App>,
    domain: Option<&str>,
    way: Way,
) -> Result<Option<TlsAcceptor>, Error> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let own = || {
        own_certificate(&app.cfg.data_dir).map(|files| {
            let files: Arc<dyn ResolvesServerCert> = Arc::new(files);
            (files, vec![HTTP], None)
        })
    };
    let (certificates, protocols, renewing): (Arc<dyn ResolvesServerCert>, Vec<&[u8]>, _) =
        match &app.cfg.certificate {
            None => own()?,
            Some(Certificate::Files(CertificateFiles { cert, key })) => {
                let files = CertFiles::open(cert.into(), key.into()).map_err(Error::internal)?;
                (Arc::new(files), vec![HTTP], None)
            }
            // Without a domain there is nothing to order: the automatic certificate then comes with the relay, and
            // direct connections get the server's own.
            Some(Certificate::Automatic(_)) if domain.is_none() => own()?,
            Some(Certificate::Automatic(AutomaticCertificate { contact_email })) => {
                let mut state = AcmeConfig::new_with_provider(domain, Arc::clone(&provider))
                    .contact(contact_email.iter().map(|email| format!("mailto:{email}")))
                    .cache(DirCache::new(key_folder(&app.cfg.data_dir)?))
                    .directory(DIRECTORY)
                    .state();
                let resolver = state.resolver();
                let weak: Weak<App> = Arc::downgrade(app);
                let (renewing, mut dropped) = oneshot::channel();
                reach::set(app, way, Reach::Connecting(Ack {}));
                // Polling the state is what orders and renews the certificate.
                tokio::spawn(async move {
                    loop {
                        let event = tokio::select! {
                            _ = &mut dropped => return,
                            event = state.next() => event,
                        };
                        let (Some(event), Some(app)) = (event, weak.upgrade()) else {
                            return;
                        };
                        match event {
                            Ok(EventOk::Cert(..)) => {
                                reach::set(&app, way, Reach::Online(Ack {}));
                            }
                            Ok(EventOk::AccountCacheStore) => {}
                            Err(error) => {
                                // The error can name the owner's address: Health shows it.
                                log::warn!("could not get a certificate; see Health");
                                log::debug!("certificate: {error}");
                                let message = format!(
                                    "Could not get a certificate: {error}. {}",
                                    way.certificate_advice()
                                );
                                reach::set(&app, way, Reach::Problem(message));
                            }
                        }
                    }
                });
                (resolver, vec![ACME_TLS_ALPN_NAME, HTTP], Some(renewing))
            }
        };
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(Error::internal)?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Recorded {
            inner: certificates,
            _renewing: renewing,
            ends: Arc::clone(&app.stats.certificate_ends),
        }));
    config.alpn_protocols = protocols.into_iter().map(<[u8]>::to_vec).collect();
    // A resumed session is served no certificate, so there would be none to sign for it.
    config.session_storage = Arc::new(NoServerSessionStorage {});
    config.send_tls13_tickets = 0;
    Ok(Some(TlsAcceptor::from(Arc::new(config))))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn a_certificate_that_cant_be_ordered_says_why_and_keys_stay_private() {
        let dir = tempfile::tempdir().expect("a folder");
        for (way, advice) in [
            (Way::DomainCertificate, "domain points here"),
            (Way::RelayCertificate, "relay"),
        ] {
            let mut config = Config::default();
            config.0.certificate = Some(Certificate::Automatic(AutomaticCertificate {
                contact_email: None,
            }));
            config.0.data_dir = dir.path().to_string_lossy().into_owned();
            let app = App::open(config, dir.path()).await.expect("the app");
            let _acceptor = acceptor(&app, Some("potato.example.org"), way).expect("an acceptor");
            let message = tokio::time::timeout(Duration::from_secs(20), async {
                loop {
                    if let Reach::Problem(message) = reach::state(&app) {
                        return message;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("the failure is reported");
            assert!(
                message.contains("Could not get a certificate") && message.contains(advice),
                "{message}"
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let folder = std::fs::metadata(dir.path().join("acme")).expect("the key folder");
            assert_eq!(folder.permissions().mode() & 0o777, 0o700);
        }
    }
}
