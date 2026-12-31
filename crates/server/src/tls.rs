//! The server's own certificate: from Let's Encrypt (TLS-ALPN-01, on the same port) or from files.

use std::path::Path;
use std::sync::{Arc, Weak};

use futures::StreamExt;
use oniontato_admin_api::server_config::Certificate;
use oniontato_admin_api::status::Reach;
use oniontato_admin_api::{AutomaticCertificate, CertificateFiles};
use oniontato_protocol::Ack;
use rustls::ServerConfig;
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::{CertifiedKey, SingleCertAndKey};
use rustls_acme::acme::ACME_TLS_ALPN_NAME;
use rustls_acme::caches::DirCache;
use rustls_acme::{AcmeConfig, EventOk, is_tls_alpn_challenge};
use sha2::{Digest, Sha256};
use tokio_rustls::TlsAcceptor;

use crate::app::App;
use crate::{Error, reach};

const HTTP: &[u8] = b"http/1.1";

/// Notes the hash of the certificate served, which `Challenge` tells the client.
struct Recorded {
    inner: Arc<dyn ResolvesServerCert>,
    app: Weak<App>,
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
        if !challenge
            && let Some(app) = self.app.upgrade()
            && let Some(leaf) = key.cert.first()
        {
            app.set_tls_cert_sha256(Sha256::digest(leaf).into());
        }
        Some(key)
    }
}

/// None: there is nothing to do TLS with for connections that arrive under `domain`.
pub(crate) fn acceptor(app: &Arc<App>, domain: Option<&str>) -> Result<Option<TlsAcceptor>, Error> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let (certificates, protocols): (Arc<dyn ResolvesServerCert>, Vec<&[u8]>) = match &app
        .cfg
        .certificate
    {
        None => return Ok(None),
        Some(Certificate::Files(CertificateFiles { cert, key })) => {
            let chain = CertificateDer::pem_file_iter(cert)
                .and_then(|certificates| certificates.collect::<Result<Vec<_>, _>>())
                .map_err(Error::internal)?;
            let key = PrivateKeyDer::from_pem_file(key).map_err(Error::internal)?;
            let certified =
                CertifiedKey::from_der(chain, key, &provider).map_err(Error::internal)?;
            (Arc::new(SingleCertAndKey::from(certified)), vec![HTTP])
        }
        Some(Certificate::Automatic(AutomaticCertificate { contact_email })) => {
            let Some(domain) = domain else {
                return Ok(None);
            };
            let mut state = AcmeConfig::new_with_provider([domain], Arc::clone(&provider))
                .contact(contact_email.iter().map(|email| format!("mailto:{email}")))
                .cache(DirCache::new(Path::new(&app.cfg.data_dir).join("acme")))
                .directory_lets_encrypt(true)
                .state();
            let resolver = state.resolver();
            let weak = Arc::downgrade(app);
            // Polling the state is what orders and renews the certificate.
            tokio::spawn(async move {
                while let Some(event) = state.next().await {
                    let Some(app) = weak.upgrade() else { return };
                    match event {
                        Ok(EventOk::Cert(..)) => reach::set(&app, Reach::Online(Ack {})),
                        Ok(EventOk::AccountCacheStore) => {}
                        Err(error) => {
                            log::warn!("certificate: {error}");
                            let message = format!(
                                "Could not get a certificate: {error}. Check that the domain points here and that port 443 \
                                 reaches this server."
                            );
                            reach::set(&app, Reach::Problem(message));
                        }
                    }
                }
            });
            (resolver, vec![ACME_TLS_ALPN_NAME, HTTP])
        }
    };
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(Error::internal)?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Recorded {
            inner: certificates,
            app: Arc::downgrade(app),
        }));
    config.alpn_protocols = protocols.into_iter().map(<[u8]>::to_vec).collect();
    Ok(Some(TlsAcceptor::from(Arc::new(config))))
}
