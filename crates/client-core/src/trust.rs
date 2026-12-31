//! Whom this client believes when a server shows a certificate: the web's usual authorities, and for a server reached
//! at an IP address the certificate the server itself signed over the socket. The `test-roots` feature, which only the
//! end-to-end tests turn on, can add a test authority; no setting, file, link or environment variable loosens any of
//! this.

use std::sync::{Arc, OnceLock};

use oniontato_protocol::Versions;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{Resumption, WebPkiServerVerifier};
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};
use sha2::{Digest, Sha256};

use crate::ctx::Error;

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

/// A certificate nobody but its server vouches for, and the address it was shown at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pin {
    name: ServerName<'static>,
    certificate: [u8; 32],
}

/// What a connection showed, before its server has said anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    /// No TLS: only where [`oniontato_protocol::address`] allows that.
    Nothing,
    /// The web's authorities vouch for it.
    Believed([u8; 32]),
    /// Nobody does: only the server's signature can make it good.
    Unproven(Pin),
}

impl Shown {
    /// Holds the certificate to the hash the server signed, which is empty when it served none. `Ok` carries what
    /// later connections to this address must show; `None` of it: what the web vouches for.
    pub(crate) fn proven_by(self, signed: &[u8]) -> Result<Option<Pin>, Error> {
        let (good, pin) = match self {
            Self::Nothing => (true, None),
            Self::Believed(served) => (signed.is_empty() || signed == served, None),
            Self::Unproven(pin) => (signed == pin.certificate, Some(pin)),
        };
        good.then_some(pin).ok_or(Error::Invalid(
            "The server's certificate is not the one it signed.",
        ))
    }
}

/// What one connection accepts.
#[derive(Debug)]
enum Accepts {
    /// The socket: the web's word, or for an IP address any certificate, noting that nobody vouched for it.
    Socket(Arc<OnceLock<ServerName<'static>>>),
    /// A file transfer: the one certificate the socket proved, at the address it proved it.
    Only(Pin),
}

/// Whatever is accepted, the handshake's signature is checked: only the certificate's key holder passes.
#[derive(Debug)]
struct Verifier {
    web: Arc<WebPkiServerVerifier>,
    accepts: Accepts,
}

fn fingerprint(certificate: &CertificateDer<'_>) -> [u8; 32] {
    Sha256::digest(certificate).into()
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match &self.accepts {
            Accepts::Socket(unproven) => self
                .web
                .verify_server_cert(end_entity, intermediates, name, ocsp, now)
                .or_else(|refusal| {
                    // A name has authorities to vouch for it; a bare address at home has none.
                    if !matches!(name, ServerName::IpAddress(_)) {
                        return Err(refusal);
                    }
                    // Set once: a connection has one handshake.
                    let _ = unproven.set(name.to_owned());
                    Ok(ServerCertVerified::assertion())
                }),
            Accepts::Only(pin) => (*name == pin.name && fingerprint(end_entity) == pin.certificate)
                .then(ServerCertVerified::assertion)
                .ok_or(rustls::Error::InvalidCertificate(
                    CertificateError::ApplicationVerificationFailure,
                )),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.web.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.web.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.web.supported_verify_schemes()
    }
}

/// TLS for one connection. Nothing is resumed, so every connection shows its certificate.
fn tls(accepts: Accepts) -> Result<ClientConfig, Error> {
    // The same provider as the installed one: its first key exchange is post-quantum.
    let provider = Arc::new(aws_lc_rs::default_provider());
    #[allow(unused_mut)]
    let mut store = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    #[cfg(feature = "test-roots")]
    store.add_parsable_certificates(roots().into_iter().map(Into::into));
    let unusable = |_| Error::Invalid("This system can't check certificates.");
    let web = WebPkiServerVerifier::builder_with_provider(Arc::new(store), Arc::clone(&provider))
        .build()
        .map_err(unusable)?;
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| Error::Invalid("This system can't check certificates."))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Verifier { web, accepts }))
        .with_no_client_auth();
    config.resumption = Resumption::disabled();
    Ok(config)
}

/// For one WebSocket. The cell is filled if the handshake let a certificate through that nobody vouched for.
pub(crate) fn socket() -> Result<(ClientConfig, Arc<OnceLock<ServerName<'static>>>), Error> {
    let unproven = Arc::new(OnceLock::new());
    let config = tls(Accepts::Socket(Arc::clone(&unproven)))?;
    Ok((config, unproven))
}

/// What the handshake of [`socket`] showed, given the certificate of the peer.
pub(crate) fn shown(
    certificate: Option<&CertificateDer<'_>>,
    unproven: &OnceLock<ServerName<'static>>,
) -> Shown {
    let Some(certificate) = certificate.map(fingerprint) else {
        return Shown::Nothing;
    };
    match unproven.get() {
        Some(name) => Shown::Unproven(Pin {
            name: name.clone(),
            certificate,
        }),
        None => Shown::Believed(certificate),
    }
}

/// For file transfers to a server whose certificate only it vouched for. It follows nowhere else.
pub(crate) fn pinned_http(pin: Pin) -> Result<reqwest::Client, Error> {
    Ok(reqwest::Client::builder()
        .user_agent(AGENT)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .use_preconfigured_tls(tls(Accepts::Only(pin))?)
        .build()?)
}

/// How the app names itself on the socket and over HTTP.
pub(crate) const AGENT: &str = "oniontato";

/// aws-lc for every TLS connection of this process: its first key exchange is the post-quantum X25519MLKEM768.
pub(crate) fn install_provider() {
    // Already installed is fine.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

/// For file transfers to a server the web's authorities vouch for.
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

#[cfg(test)]
mod tests {
    use rcgen::{CertificateParams, KeyPair};
    use rustls::pki_types::PrivateKeyDer;
    use rustls::pki_types::pem::{PemObject as _, SectionKind};
    use rustls::server::{ClientHello, ResolvesServerCert};
    use rustls::sign::CertifiedKey;
    use rustls::{ClientConnection, ServerConfig, ServerConnection};

    use super::*;

    const HOME: &str = "192.168.1.5";

    /// A certificate and its key.
    fn made() -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
        let key = KeyPair::generate().unwrap();
        let certificate = CertificateParams::new([HOME.to_owned()])
            .unwrap()
            .self_signed(&key)
            .unwrap();
        let key = PrivateKeyDer::from_pem(SectionKind::PrivateKey, key.serialize_der()).unwrap();
        (certificate.der().clone(), key)
    }

    #[derive(Debug)]
    struct Shows(Arc<CertifiedKey>);

    impl ResolvesServerCert for Shows {
        fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
            Some(self.0.clone())
        }
    }

    /// A handshake in memory with a server that shows `certificate` and signs with `key`.
    fn shake(
        config: ClientConfig,
        name: &str,
        certificate: &CertificateDer<'static>,
        key: &PrivateKeyDer<'static>,
    ) -> Result<(), rustls::Error> {
        let provider = Arc::new(aws_lc_rs::default_provider());
        let signer = provider.key_provider.load_private_key(key.clone_key())?;
        let shows = Shows(Arc::new(CertifiedKey::new(
            vec![certificate.clone()],
            signer,
        )));
        let server = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(shows));
        let name = ServerName::try_from(name.to_owned()).unwrap();
        let mut client = ClientConnection::new(Arc::new(config), name)?;
        let mut server = ServerConnection::new(Arc::new(server))?;
        while client.is_handshaking() {
            let mut up = Vec::new();
            client.write_tls(&mut up).unwrap();
            server.read_tls(&mut up.as_slice()).unwrap();
            server.process_new_packets()?;
            let mut down = Vec::new();
            server.write_tls(&mut down).unwrap();
            client.read_tls(&mut down.as_slice()).unwrap();
            client.process_new_packets()?;
        }
        Ok(())
    }

    #[test]
    fn an_unknown_certificate_passes_the_handshake_only_for_an_address_and_with_its_key() {
        let (certificate, key) = made();
        let (other, other_key) = made();
        let pin = Pin {
            name: ServerName::try_from(HOME).unwrap(),
            certificate: fingerprint(&certificate),
        };
        // Which client, the name it dials, what is shown and signed with, whether the handshake ends well.
        let rows = [
            ("socket, an address", None, HOME, &certificate, &key, true),
            (
                "socket, IPv6",
                None,
                "2001:db8::7",
                &certificate,
                &key,
                true,
            ),
            (
                "socket, a name",
                None,
                "home.example.org",
                &certificate,
                &key,
                false,
            ),
            (
                "socket, shown without its key",
                None,
                HOME,
                &certificate,
                &other_key,
                false,
            ),
            (
                "files, the proven one",
                Some(&pin),
                HOME,
                &certificate,
                &key,
                true,
            ),
            (
                "files, another one",
                Some(&pin),
                HOME,
                &other,
                &other_key,
                false,
            ),
            (
                "files, at another address",
                Some(&pin),
                "192.168.1.6",
                &certificate,
                &key,
                false,
            ),
            (
                "files, at a name",
                Some(&pin),
                "home.example.org",
                &certificate,
                &key,
                false,
            ),
            (
                "files, shown without its key",
                Some(&pin),
                HOME,
                &certificate,
                &other_key,
                false,
            ),
        ];
        for (name, pin, dialled, shown, signer, good) in rows {
            let config = match pin {
                Some(pin) => tls(Accepts::Only(pin.clone())).unwrap(),
                None => socket().unwrap().0,
            };
            let shaken = shake(config, dialled, shown, signer);
            assert_eq!(shaken.is_ok(), good, "{name}: {shaken:?}");
        }
    }

    #[test]
    fn a_certificate_is_held_to_what_the_server_signed() {
        const SERVED: [u8; 32] = [1; 32];
        const OTHER: [u8; 32] = [2; 32];
        let pin = Pin {
            name: ServerName::try_from(HOME).unwrap(),
            certificate: SERVED,
        };
        let believed = Shown::Believed(SERVED);
        let unproven = Shown::Unproven(pin.clone());
        let rows: [(&str, &Shown, &[u8], bool); 9] = [
            ("plain, nothing signed", &Shown::Nothing, &[], true),
            ("plain, something signed", &Shown::Nothing, &OTHER, true),
            ("believed, the same", &believed, &SERVED, true),
            ("believed, behind a proxy", &believed, &[], true),
            ("believed, another", &believed, &OTHER, false),
            ("unproven, the same", &unproven, &SERVED, true),
            ("unproven, empty", &unproven, &[], false),
            ("unproven, another", &unproven, &OTHER, false),
            ("unproven, half of it", &unproven, &SERVED[..16], false),
        ];
        for (name, shown, signed, good) in rows {
            // What goes on to file transfers: a pin only for what nobody else vouches for.
            let expected = good.then(|| (*shown == unproven).then(|| pin.clone()));
            assert_eq!(shown.clone().proven_by(signed).ok(), expected, "{name}");
        }
    }
}
