//! A certificate read from PEM files and read again when they change, so a renewal needs no restart and drops no
//! connection. The relay and the home server both serve theirs through this.

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use rustls::crypto::aws_lc_rs;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;

/// What tells one version of the two files from the next.
type Stamp = [Option<(SystemTime, u64)>; 2];

#[derive(Debug)]
pub struct CertFiles {
    paths: [PathBuf; 2],
    loaded: Mutex<(Stamp, Arc<CertifiedKey>)>,
}

impl CertFiles {
    pub fn open(chain: PathBuf, key: PathBuf) -> io::Result<Self> {
        let paths = [chain, key];
        // Stamped before reading: a change during the read is seen next time.
        let stamp = stamp(&paths);
        let certified = read(&paths)?;
        Ok(Self {
            paths,
            loaded: Mutex::new((stamp, certified)),
        })
    }
}

fn stamp(paths: &[PathBuf; 2]) -> Stamp {
    paths.each_ref().map(|path| {
        let file = std::fs::metadata(path).ok()?;
        Some((file.modified().ok()?, file.len()))
    })
}

/// Fails unless the key belongs to the certificate, so a half-done renewal is not taken up.
fn read([chain, key]: &[PathBuf; 2]) -> io::Result<Arc<CertifiedKey>> {
    let invalid = |error: String| io::Error::new(io::ErrorKind::InvalidData, error);
    let chain = CertificateDer::pem_file_iter(chain)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|e| invalid(format!("can't read the certificate: {e}")))?;
    let key = PrivateKeyDer::from_pem_file(key)
        .map_err(|e| invalid(format!("can't read the private key: {e}")))?;
    CertifiedKey::from_der(chain, key, &aws_lc_rs::default_provider())
        .map(Arc::new)
        .map_err(|e| invalid(format!("the certificate and key can't be used: {e}")))
}

impl ResolvesServerCert for CertFiles {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        let now = stamp(&self.paths);
        if now != loaded.0 {
            // The stamp is kept even on failure, so a broken file is reported once; the old certificate stays.
            loaded.0 = now;
            match read(&self.paths) {
                Ok(certified) => loaded.1 = certified,
                Err(error) => log::warn!("keeping the old certificate: {error}"),
            }
        }
        Some(Arc::clone(&loaded.1))
    }
}
