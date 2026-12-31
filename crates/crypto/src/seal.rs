//! XChaCha20-Poly1305 for stored records, file chunks and call signals. A sealed value is `nonce(24) || ciphertext`.

use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use oniontato_protocol::CallSignalContent;
use prost::Message as _;
use zeroize::Zeroizing;

use crate::{Error, Result, random};

const NONCE: usize = 24;
/// What sealing adds to a file chunk (nonce and tag).
pub const CHUNK_OVERHEAD: usize = NONCE + 16;

pub(crate) struct Sealer(XChaCha20Poly1305);

impl Sealer {
    pub fn new(key: &[u8; 32]) -> Self {
        Self(XChaCha20Poly1305::new(key.into()))
    }

    pub fn seal(&self, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
        let nonce = random::<NONCE>()?;
        let ciphertext = self
            .0
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| Error::Crypto("encryption failed"))?;
        Ok([&nonce[..], &ciphertext].concat())
    }

    pub fn open(&self, aad: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let (nonce, msg) = sealed
            .split_at_checked(NONCE)
            .ok_or(Error::Crypto("truncated"))?;
        self.0
            .decrypt(XNonce::from_slice(nonce), Payload { msg, aad })
            .map(Zeroizing::new)
            .map_err(|_| Error::Crypto("decryption failed"))
    }
}

/// One random key for each file; travels in `Attachment.key`.
pub struct FileKey(Zeroizing<[u8; 32]>);

impl FileKey {
    pub fn new() -> Result<Self> {
        random().map(|key| Self(Zeroizing::new(key)))
    }

    pub fn from_slice(key: &[u8]) -> Result<Self> {
        key.try_into()
            .map(|key| Self(Zeroizing::new(key)))
            .map_err(|_| Error::InvalidInput("file key length"))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn seal(&self, index: u32, count: u32, chunk: &[u8]) -> Result<Vec<u8>> {
        Sealer::new(&self.0).seal(&chunk_aad(index, count)?, chunk)
    }

    pub fn open(&self, index: u32, count: u32, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        Sealer::new(&self.0).open(&chunk_aad(index, count)?, sealed)
    }
}

/// Binds a chunk to its place, so none can be moved, dropped or cut off the end.
fn chunk_aad(index: u32, count: u32) -> Result<[u8; 9]> {
    if index >= count {
        return Err(Error::InvalidInput("chunk index"));
    }
    let mut aad = [0; 9];
    aad[..4].copy_from_slice(&index.to_be_bytes());
    aad[4..8].copy_from_slice(&count.to_be_bytes());
    aad[8] = u8::from(index + 1 == count);
    Ok(aad)
}

/// Seals the signalling of one call, for one epoch of its conversation.
pub struct CallKey {
    pub(crate) key: Zeroizing<[u8; 32]>,
    pub(crate) call_id: [u8; 16],
}

impl CallKey {
    fn aad(&self, from: &[u8], to: &[u8]) -> Vec<u8> {
        [self.call_id.as_slice(), from, to].concat()
    }

    /// `from` and `to` are device ids.
    pub fn seal(&self, from: &[u8], to: &[u8], content: &CallSignalContent) -> Result<Vec<u8>> {
        Sealer::new(&self.key).seal(
            &self.aad(from, to),
            &Zeroizing::new(content.encode_to_vec()),
        )
    }

    pub fn open(&self, from: &[u8], to: &[u8], sealed: &[u8]) -> Result<CallSignalContent> {
        let plain = Sealer::new(&self.key).open(&self.aad(from, to), sealed)?;
        CallSignalContent::decode(plain.as_slice()).map_err(|_| Error::InvalidInput("call signal"))
    }
}
