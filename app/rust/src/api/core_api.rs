//! Dart-facing API of the Oniontato crypto core.
//!
//! Persistence contract: every call that changes persistent state returns
//! `mutations: Vec<RecordMutation>` (encrypted with the storage key). Dart
//! MUST apply them to its `crypto_kv` table (upsert when `value` is Some,
//! delete when None) in one transaction, in order, before relying on the new
//! state, and pass all stored records back to `Core::open` on the next start.
//! Private keys never cross this boundary in plaintext.

use std::sync::{Mutex, MutexGuard};

use flutter_rust_bridge::frb;

use crate::state::{self, State};

/// Errors surfaced to Dart (thrown as exceptions).
#[derive(Debug, Clone, thiserror::Error)]
pub enum CoreError {
    /// Bad argument from the caller (wrong length, malformed code, ...).
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// Operation not allowed in the current state (no account, ...).
    #[error("invalid state: {0}")]
    State(String),
    /// A stored record failed to decrypt or parse (wrong key / tampering).
    #[error("storage: {0}")]
    Storage(String),
    /// A cryptographic operation or check failed.
    #[error("crypto: {0}")]
    Crypto(String),
}

/// A stored record, as Dart keeps it (value is ciphertext).
#[derive(Debug, Clone)]
pub struct Record {
    pub key: String,
    pub value: Vec<u8>,
}

/// A change to persist: upsert `value` under `key`, or delete `key` if None.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordMutation {
    pub key: String,
    pub value: Option<Vec<u8>>,
}

/// `user_id` is empty and `username` is "" until `set_account_info`.
#[derive(Debug, Clone, PartialEq)]
pub struct Identity {
    pub user_id: Vec<u8>,
    pub username: String,
    pub account_key: Vec<u8>,
    pub device_id: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct NewAccount {
    pub account_key: Vec<u8>,
    pub device_id: Vec<u8>,
    pub device_cert: Vec<u8>,
    pub mutations: Vec<RecordMutation>,
}

#[derive(Debug, Clone)]
pub struct LinkStart {
    pub link_id: Vec<u8>,
    pub hpke_key: Vec<u8>,
    pub device_id: Vec<u8>,
    /// "oniontato-link:" + base64url-no-pad(LinkPayload); show as QR / paste code.
    pub payload_code: String,
    pub mutations: Vec<RecordMutation>,
}

#[derive(Debug, Clone)]
pub struct LinkPayloadInfo {
    pub server: String,
    pub device_name: String,
    /// `oniontato.v1.Platform` value.
    pub platform: i32,
    pub device_id: Vec<u8>,
}

/// Everything for `LinkOfferRequest{link_id, DeviceCert{device_id, cert},
/// SealedBox{enc, ciphertext}}`.
#[derive(Debug, Clone)]
pub struct LinkApproval {
    pub link_id: Vec<u8>,
    pub device_id: Vec<u8>,
    pub device_cert: Vec<u8>,
    pub sealed_enc: Vec<u8>,
    pub sealed_ciphertext: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct LinkFinish {
    pub identity: Identity,
    pub mutations: Vec<RecordMutation>,
}

#[derive(Debug, Clone)]
pub struct KeyPackages {
    /// TLS-serialized MLS KeyPackages.
    pub key_packages: Vec<Vec<u8>>,
    pub mutations: Vec<RecordMutation>,
}

/// The crypto core. All state is in memory; see the module docs for persistence.
#[frb(opaque)]
pub struct Core {
    state: Mutex<State>,
}

impl Core {
    /// Opens the core from all stored records. `storage_key` is 32 bytes.
    /// Fails if any record does not decrypt or parse.
    pub fn open(storage_key: Vec<u8>, records: Vec<Record>) -> Result<Core, CoreError> {
        let mut key = storage_key;
        let r = State::open(&key, records);
        zeroize::Zeroize::zeroize(&mut key);
        Ok(Core { state: Mutex::new(r?) })
    }

    fn lock(&self) -> Result<MutexGuard<'_, State>, CoreError> {
        self.state.lock().map_err(|_| CoreError::State("core lock poisoned".into()))
    }

    /// Runs `f` and collects the resulting record mutations. Every state-
    /// changing call goes through here, so changes cannot go unreported.
    fn mutate<T>(
        &self,
        f: impl FnOnce(&mut State) -> Result<T, CoreError>,
    ) -> Result<(T, Vec<RecordMutation>), CoreError> {
        let mut s = self.lock()?;
        let out = f(&mut s)?;
        let mutations = s.commit()?;
        Ok((out, mutations))
    }

    #[cfg(test)]
    #[frb(ignore)]
    pub(crate) fn test_state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    #[frb(sync)]
    pub fn has_account(&self) -> Result<bool, CoreError> {
        Ok(self.lock()?.has_account())
    }

    #[frb(sync)]
    pub fn identity(&self) -> Result<Option<Identity>, CoreError> {
        self.lock()?.identity()
    }

    /// Generates the account key and (if none yet) the device key, and the
    /// device cert. user_id/username are set later via `set_account_info`.
    pub fn create_account(&self) -> Result<NewAccount, CoreError> {
        let (mut a, m) = self.mutate(|s| s.create_account())?;
        a.mutations = m;
        Ok(a)
    }

    /// Records the server-assigned user id (16 bytes) and username.
    pub fn set_account_info(
        &self,
        user_id: Vec<u8>,
        username: String,
    ) -> Result<Vec<RecordMutation>, CoreError> {
        Ok(self.mutate(|s| s.set_account_info(user_id, username))?.1)
    }

    /// Device-key signature over
    /// "oniontato-auth-v1" || 0 || origin || 0 || nonce (nonce: 32 bytes).
    #[frb(sync)]
    pub fn sign_challenge(&self, origin: String, nonce: Vec<u8>) -> Result<Vec<u8>, CoreError> {
        self.lock()?.sign_challenge(&origin, &nonce)
    }

    /// Account-key signature over "oniontato-device-cert-v1" || 0 || device_id.
    #[frb(sync)]
    pub fn device_cert_for(&self, device_id: Vec<u8>) -> Result<Vec<u8>, CoreError> {
        self.lock()?.device_cert_for(&device_id)
    }

    /// New device: creates the device key and an ephemeral HPKE key, returns
    /// the code to show. Replaces any earlier pending link.
    pub fn link_start(
        &self,
        server_origin: String,
        device_name: String,
        platform: i32,
    ) -> Result<LinkStart, CoreError> {
        let (mut l, m) = self.mutate(|s| s.link_start(server_origin, device_name, platform))?;
        l.mutations = m;
        Ok(l)
    }

    /// Existing device: parses and validates a link code (no state change).
    #[frb(sync)]
    pub fn link_parse(&self, code: String) -> Result<LinkPayloadInfo, CoreError> {
        state::link_payload_info(&code)
    }

    /// Existing device: certifies the new device and seals the account bundle
    /// to it. The caller should first show `link_parse` info and check that
    /// `server` is our server.
    pub fn link_approve(&self, code: String) -> Result<LinkApproval, CoreError> {
        self.lock()?.link_approve(&code)
    }

    /// New device: opens the sealed bundle from `LinkOffered`.
    pub fn link_finish(
        &self,
        link_id: Vec<u8>,
        enc: Vec<u8>,
        ciphertext: Vec<u8>,
    ) -> Result<LinkFinish, CoreError> {
        let (identity, mutations) =
            self.mutate(|s| s.link_finish(&link_id, &enc, &ciphertext))?;
        Ok(LinkFinish { identity, mutations })
    }

    /// New device: drops the pending link's ephemeral key.
    pub fn link_cancel(&self) -> Result<Vec<RecordMutation>, CoreError> {
        Ok(self.mutate(|s| {
            s.link_cancel();
            Ok(())
        })?
        .1)
    }

    /// Generates `n` (1..=500) MLS KeyPackages signed by the device key; their
    /// private parts are stored (see `mutations`).
    pub fn generate_key_packages(&self, n: u32) -> Result<KeyPackages, CoreError> {
        let (key_packages, mutations) = self.mutate(|s| s.generate_key_packages(n))?;
        Ok(KeyPackages { key_packages, mutations })
    }

    /// 60-digit safety number for our account key and theirs (order-independent).
    pub fn safety_number(&self, their_account_key: Vec<u8>) -> Result<String, CoreError> {
        self.lock()?.safety_number(&their_account_key)
    }
}

/// Verifies a device cert (account key signature over the device id).
#[frb(sync)]
pub fn verify_device_cert(account_key: Vec<u8>, device_id: Vec<u8>, cert: Vec<u8>) -> bool {
    crate::crypto::verify_device_cert(&account_key, &device_id, &cert)
}

/// The MLS ciphersuite id used for all groups and KeyPackages (0x004D).
#[frb(sync)]
pub fn mls_ciphersuite() -> u16 {
    state::CIPHERSUITE as u16
}
