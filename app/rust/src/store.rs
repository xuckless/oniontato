//! Encrypted record store.
//!
//! The whole persistent state of the core is a map `record key -> plaintext`:
//! the core's own records (`core/...`) plus every OpenMLS storage entry
//! (`mls/<hex of the OpenMLS storage key>`). Each record is stored by Dart as
//! `nonce(24) || XChaCha20-Poly1305(storage_key, nonce, plaintext, aad = key)`.
//!
//! Change tracking: `Tracker` remembers a SHA-256 of every persisted
//! plaintext; `diff` compares the current state against it and yields the
//! mutations to persist. It is driven by `Core::mutate`, so no API call that
//! touches state can forget to report its changes.

use std::collections::{BTreeMap, HashMap};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::crypto::random;
use crate::error::{CoreError, Result};

pub const XNONCE_LEN: usize = 24;
pub const MLS_PREFIX: &str = "mls/";

pub struct RecordCipher {
    aead: XChaCha20Poly1305,
}

impl RecordCipher {
    pub fn new(storage_key: &[u8]) -> Result<Self> {
        if storage_key.len() != 32 {
            return Err(CoreError::InvalidInput("storage_key must be 32 bytes".into()));
        }
        // XChaCha20Poly1305 zeroizes its key on drop (chacha20 "zeroize").
        Ok(Self { aead: XChaCha20Poly1305::new_from_slice(storage_key).expect("32 bytes") })
    }

    pub fn seal(&self, key: &str, plaintext: &[u8]) -> Result<Vec<u8>> {
        let nonce = random::<XNONCE_LEN>()?;
        let ct = self
            .aead
            .encrypt(XNonce::from_slice(&nonce), Payload { msg: plaintext, aad: key.as_bytes() })
            .map_err(|_| CoreError::Crypto("record encryption failed".into()))?;
        let mut out = Vec::with_capacity(XNONCE_LEN + ct.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    pub fn open(&self, key: &str, value: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        if value.len() < XNONCE_LEN + 16 {
            return Err(CoreError::Storage(format!("record {key:?} is truncated")));
        }
        let (nonce, ct) = value.split_at(XNONCE_LEN);
        self.aead
            .decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad: key.as_bytes() })
            .map(Zeroizing::new)
            .map_err(|_| {
                CoreError::Storage(format!(
                    "record {key:?} failed to decrypt (wrong storage key or tampered)"
                ))
            })
    }
}

pub fn mls_record_key(storage_key: &[u8]) -> String {
    let mut s = String::with_capacity(MLS_PREFIX.len() + storage_key.len() * 2);
    s.push_str(MLS_PREFIX);
    for b in storage_key {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

pub fn parse_mls_record_key(key: &str) -> Result<Vec<u8>> {
    let hex = key
        .strip_prefix(MLS_PREFIX)
        .ok_or_else(|| CoreError::Storage(format!("not an mls record: {key:?}")))?;
    if hex.len() % 2 != 0 || hex.is_empty() {
        return Err(CoreError::Storage(format!("bad mls record key {key:?}")));
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&hex[i..i + 2], 16)
                .map_err(|_| CoreError::Storage(format!("bad mls record key {key:?}")))
        })
        .collect()
}

fn digest(v: &[u8]) -> [u8; 32] {
    Sha256::digest(v).into()
}

/// Remembers what is persisted (by hash, so secrets are not duplicated).
#[derive(Default)]
pub struct Tracker {
    persisted: HashMap<String, [u8; 32]>,
}

pub enum Change {
    Put(String, Zeroizing<Vec<u8>>),
    Delete(String),
}

impl Tracker {
    pub fn from_state(state: &BTreeMap<String, Zeroizing<Vec<u8>>>) -> Self {
        Self { persisted: state.iter().map(|(k, v)| (k.clone(), digest(v))).collect() }
    }

    /// Changes between the persisted snapshot and `state`; updates the snapshot.
    pub fn diff(&mut self, state: BTreeMap<String, Zeroizing<Vec<u8>>>) -> Vec<Change> {
        let mut out = Vec::new();
        let mut removed: Vec<String> = self
            .persisted
            .keys()
            .filter(|k| !state.contains_key(*k))
            .cloned()
            .collect();
        removed.sort();
        for k in removed {
            self.persisted.remove(&k);
            out.push(Change::Delete(k));
        }
        for (k, v) in state {
            let d = digest(&v);
            if self.persisted.get(&k) != Some(&d) {
                self.persisted.insert(k.clone(), d);
                out.push(Change::Put(k, v));
            }
        }
        out
    }
}
