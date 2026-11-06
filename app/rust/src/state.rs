//! The core's in-memory state and its operations (no FRB types except the
//! plain result structs). `crate::api::core_api::Core` wraps this in a Mutex.

use std::collections::BTreeMap;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use ed25519_dalek::{Signer as _, SigningKey};
use openmls::prelude::tls_codec::Serialize as _;
use openmls::prelude::*;
use openmls_basic_credential::SignatureKeyPair;
use openmls_libcrux_crypto::CryptoProvider;
use openmls_memory_storage::MemoryStorage;
use openmls_traits::OpenMlsProvider;
use prost::Message as _;
use zeroize::{Zeroize, Zeroizing};

use crate::api::core_api::{
    Identity, LinkApproval, LinkPayloadInfo, LinkStart, NewAccount, Record, RecordMutation,
};
use crate::crypto::{self, random, KEY_LEN, LINK_ID_LEN, LINK_PREFIX, USER_ID_LEN};
use crate::error::{CoreError, Result};
use crate::proto::{AccountRecord, DeviceRecord, LinkBundle, LinkPayload, PendingLinkRecord};
use crate::store::{self, Change, RecordCipher, Tracker, MLS_PREFIX};

/// The one MLS ciphersuite Oniontato uses (0x004D): X-Wing (ML-KEM-768 +
/// X25519) hybrid PQ KEM, ChaCha20-Poly1305, SHA-256, Ed25519 signatures.
pub const CIPHERSUITE: Ciphersuite = Ciphersuite::MLS_256_XWING_CHACHA20POLY1305_SHA256_Ed25519;

pub const MAX_KEY_PACKAGES_PER_CALL: u32 = 500;
const MAX_LINK_CODE_LEN: usize = 4096;

const REC_ACCOUNT: &str = "core/account";
const REC_DEVICE: &str = "core/device";
const REC_LINK: &str = "core/link";

/// OpenMLS provider: libcrux crypto + in-memory storage that we persist.
pub struct Provider {
    crypto: CryptoProvider,
    storage: MemoryStorage,
}

impl Provider {
    fn new() -> Result<Self> {
        Ok(Self {
            crypto: CryptoProvider::new()
                .map_err(|e| CoreError::Crypto(format!("crypto provider: {e:?}")))?,
            storage: MemoryStorage::default(),
        })
    }
}

impl OpenMlsProvider for Provider {
    type CryptoProvider = CryptoProvider;
    type RandProvider = CryptoProvider;
    type StorageProvider = MemoryStorage;
    fn storage(&self) -> &MemoryStorage {
        &self.storage
    }
    fn crypto(&self) -> &CryptoProvider {
        &self.crypto
    }
    fn rand(&self) -> &CryptoProvider {
        &self.crypto
    }
}

impl Drop for Provider {
    fn drop(&mut self) {
        // OpenMLS entries include private keys; wipe them.
        let mut values = match self.storage.values.write() {
            Ok(v) => v,
            Err(p) => p.into_inner(),
        };
        for v in values.values_mut() {
            v.zeroize();
        }
    }
}

pub struct State {
    provider: Provider,
    cipher: RecordCipher,
    tracker: Tracker,
    account: Option<AccountRecord>,
    device: Option<DeviceRecord>,
    link: Option<PendingLinkRecord>,
}

fn decode<M: prost::Message + Default>(key: &str, bytes: &[u8]) -> Result<M> {
    M::decode(bytes).map_err(|_| CoreError::Storage(format!("record {key:?} is malformed")))
}

fn valid_username(u: &str) -> bool {
    (3..=32).contains(&u.len())
        && u.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
}

impl State {
    /// Loads state from encrypted records. Any record that fails to decrypt,
    /// parse, or is unknown is an error (nothing is silently skipped).
    pub fn open(storage_key: &[u8], records: Vec<Record>) -> Result<Self> {
        let cipher = RecordCipher::new(storage_key)?;
        let mut s = State {
            provider: Provider::new()?,
            cipher,
            tracker: Tracker::default(),
            account: None,
            device: None,
            link: None,
        };
        let mut seen = std::collections::HashSet::new();
        for r in records {
            if !seen.insert(r.key.clone()) {
                return Err(CoreError::Storage(format!("duplicate record {:?}", r.key)));
            }
            let plain = s.cipher.open(&r.key, &r.value)?;
            match r.key.as_str() {
                REC_ACCOUNT => s.account = Some(decode(&r.key, &plain)?),
                REC_DEVICE => s.device = Some(decode(&r.key, &plain)?),
                REC_LINK => s.link = Some(decode(&r.key, &plain)?),
                k if k.starts_with(MLS_PREFIX) => {
                    let mls_key = store::parse_mls_record_key(k)?;
                    let mut values = s.provider.storage.values.write().map_err(poisoned)?;
                    values.insert(mls_key, plain.to_vec());
                }
                k => return Err(CoreError::Storage(format!("unknown record {k:?}"))),
            }
        }
        if s.account.is_some() && s.device.is_none() {
            return Err(CoreError::Storage("account record without device record".into()));
        }
        // Check the stored keys parse now rather than at first use.
        if let Some(d) = &s.device {
            crypto::signing_key_from_seed(&d.device_seed)?;
        }
        if let Some(a) = &s.account {
            crypto::signing_key_from_seed(&a.account_seed)?;
        }
        s.tracker = Tracker::from_state(&s.snapshot()?);
        Ok(s)
    }

    fn snapshot(&self) -> Result<BTreeMap<String, Zeroizing<Vec<u8>>>> {
        let mut m = BTreeMap::new();
        if let Some(a) = &self.account {
            m.insert(REC_ACCOUNT.to_string(), Zeroizing::new(a.encode_to_vec()));
        }
        if let Some(d) = &self.device {
            m.insert(REC_DEVICE.to_string(), Zeroizing::new(d.encode_to_vec()));
        }
        if let Some(l) = &self.link {
            m.insert(REC_LINK.to_string(), Zeroizing::new(l.encode_to_vec()));
        }
        let values = self.provider.storage.values.read().map_err(poisoned)?;
        for (k, v) in values.iter() {
            m.insert(store::mls_record_key(k), Zeroizing::new(v.clone()));
        }
        Ok(m)
    }

    /// Encrypted mutations for everything changed since the last commit.
    pub fn commit(&mut self) -> Result<Vec<RecordMutation>> {
        let snap = self.snapshot()?;
        self.tracker
            .diff(snap)
            .into_iter()
            .map(|c| match c {
                Change::Put(key, plain) => {
                    let value = self.cipher.seal(&key, &plain)?;
                    Ok(RecordMutation { key, value: Some(value) })
                }
                Change::Delete(key) => Ok(RecordMutation { key, value: None }),
            })
            .collect()
    }

    // ---- keys --------------------------------------------------------------

    fn device_key(&self) -> Result<SigningKey> {
        let d = self.device.as_ref().ok_or(CoreError::State("no device key".into()))?;
        crypto::signing_key_from_seed(&d.device_seed)
    }

    fn account(&self) -> Result<&AccountRecord> {
        self.account.as_ref().ok_or(CoreError::State("no account".into()))
    }

    fn account_key(&self) -> Result<SigningKey> {
        crypto::signing_key_from_seed(&self.account()?.account_seed)
    }

    fn ensure_device(&mut self) -> Result<SigningKey> {
        if self.device.is_none() {
            let sk = crypto::new_signing_key()?;
            self.device = Some(DeviceRecord { device_seed: sk.as_bytes().to_vec() });
        }
        self.device_key()
    }

    pub fn device_id(&self) -> Result<Vec<u8>> {
        Ok(self.device_key()?.verifying_key().to_bytes().to_vec())
    }

    // ---- account -----------------------------------------------------------

    pub fn has_account(&self) -> bool {
        self.account.is_some()
    }

    pub fn identity(&self) -> Result<Option<Identity>> {
        let Some(a) = &self.account else { return Ok(None) };
        Ok(Some(Identity {
            user_id: a.user_id.clone(),
            username: a.username.clone(),
            account_key: self.account_key()?.verifying_key().to_bytes().to_vec(),
            device_id: self.device_id()?,
        }))
    }

    pub fn create_account(&mut self) -> Result<NewAccount> {
        if self.account.is_some() {
            return Err(CoreError::State("an account already exists".into()));
        }
        self.link = None;
        let device = self.ensure_device()?;
        let device_id = device.verifying_key().to_bytes();
        let account = crypto::new_signing_key()?;
        let device_cert = crypto::sign_device_cert(&account, &device_id)?;
        self.account = Some(AccountRecord {
            account_seed: account.as_bytes().to_vec(),
            user_id: vec![],
            username: String::new(),
            device_cert: device_cert.clone(),
        });
        Ok(NewAccount {
            account_key: account.verifying_key().to_bytes().to_vec(),
            device_id: device_id.to_vec(),
            device_cert,
            mutations: vec![],
        })
    }

    pub fn set_account_info(&mut self, user_id: Vec<u8>, username: String) -> Result<()> {
        if user_id.len() != USER_ID_LEN {
            return Err(CoreError::InvalidInput(format!("user_id must be {USER_ID_LEN} bytes")));
        }
        if !valid_username(&username) {
            return Err(CoreError::InvalidInput("invalid username".into()));
        }
        let a = self.account.as_mut().ok_or(CoreError::State("no account".into()))?;
        if !a.user_id.is_empty() && (a.user_id != user_id || a.username != username) {
            return Err(CoreError::State("account info is already set and differs".into()));
        }
        a.user_id = user_id;
        a.username = username;
        Ok(())
    }

    pub fn sign_challenge(&self, origin: &str, nonce: &[u8]) -> Result<Vec<u8>> {
        let input = crypto::auth_input(origin, nonce)?;
        Ok(self.device_key()?.sign(&input).to_bytes().to_vec())
    }

    pub fn device_cert_for(&self, device_id: &[u8]) -> Result<Vec<u8>> {
        crypto::sign_device_cert(&self.account_key()?, device_id)
    }

    pub fn safety_number(&self, their_account_key: &[u8]) -> Result<String> {
        let mine = self.account_key()?.verifying_key().to_bytes();
        crypto::safety_number(&mine, their_account_key)
    }

    // ---- linking: new device -------------------------------------------------

    pub fn link_start(
        &mut self,
        server_origin: String,
        device_name: String,
        platform: i32,
    ) -> Result<LinkStart> {
        if self.account.is_some() {
            return Err(CoreError::State("this device already has an account".into()));
        }
        if server_origin.is_empty() {
            return Err(CoreError::InvalidInput("server origin is empty".into()));
        }
        let device_id = self.ensure_device()?.verifying_key().to_bytes().to_vec();
        let link_id = random::<LINK_ID_LEN>()?.to_vec();
        let ikm = Zeroizing::new(random::<32>()?);
        let kp = self
            .provider
            .crypto
            .derive_hpke_keypair(crypto::LINK_HPKE, ikm.as_slice())
            .map_err(|e| CoreError::Crypto(format!("hpke keygen: {e:?}")))?;
        let hpke_key = kp.public.clone();
        self.link = Some(PendingLinkRecord {
            link_id: link_id.clone(),
            hpke_private: kp.private.to_vec(),
            hpke_public: hpke_key.clone(),
        });
        let payload = LinkPayload {
            server: server_origin,
            link_id: link_id.clone(),
            hpke_key: hpke_key.clone(),
            device_id: device_id.clone(),
            device_name,
            platform,
        };
        let payload_code = format!("{LINK_PREFIX}{}", URL_SAFE_NO_PAD.encode(payload.encode_to_vec()));
        Ok(LinkStart { link_id, hpke_key, device_id, payload_code, mutations: vec![] })
    }

    pub fn link_cancel(&mut self) {
        self.link = None;
    }

    pub fn link_finish(&mut self, link_id: &[u8], enc: &[u8], ciphertext: &[u8]) -> Result<Identity> {
        if self.account.is_some() {
            return Err(CoreError::State("this device already has an account".into()));
        }
        let link = self.link.as_ref().ok_or(CoreError::State("no pending link".into()))?;
        if link.link_id != link_id {
            return Err(CoreError::InvalidInput("link_id does not match the pending link".into()));
        }
        let plain =
            crypto::link_open(&self.provider.crypto, &link.hpke_private, &link.link_id, enc, ciphertext)?;
        let bundle = LinkBundle::decode(plain.as_slice())
            .map_err(|_| CoreError::InvalidInput("link bundle is malformed".into()))?;
        if bundle.user_id.len() != USER_ID_LEN || !valid_username(&bundle.username) {
            return Err(CoreError::InvalidInput("link bundle has invalid account info".into()));
        }
        let account = crypto::signing_key_from_seed(&bundle.account_secret)
            .map_err(|_| CoreError::InvalidInput("link bundle account secret is invalid".into()))?;
        if account.verifying_key().to_bytes().as_slice() != bundle.account_key.as_slice() {
            return Err(CoreError::InvalidInput("link bundle account key mismatch".into()));
        }
        let device_id = self.device_id()?;
        let cert = crypto::sign_device_cert(&account, &device_id)?;
        if !crypto::verify_device_cert(&bundle.account_key, &device_id, &cert) {
            return Err(CoreError::Crypto("device cert does not verify".into()));
        }
        self.account = Some(AccountRecord {
            account_seed: account.as_bytes().to_vec(),
            user_id: bundle.user_id.clone(),
            username: bundle.username.clone(),
            device_cert: cert,
        });
        self.link = None;
        self.identity()?.ok_or(CoreError::State("no account".into()))
    }

    // ---- linking: existing device --------------------------------------------

    pub fn link_approve(&self, code: &str) -> Result<LinkApproval> {
        let payload = parse_link_code(code)?;
        let a = self.account()?;
        if a.user_id.is_empty() {
            return Err(CoreError::State("account info not set yet".into()));
        }
        if payload.device_id == self.device_id()? {
            return Err(CoreError::InvalidInput("cannot link this device to itself".into()));
        }
        let account = self.account_key()?;
        let device_cert = crypto::sign_device_cert(&account, &payload.device_id)?;
        let bundle = LinkBundle {
            account_secret: account.as_bytes().to_vec(),
            user_id: a.user_id.clone(),
            username: a.username.clone(),
            account_key: account.verifying_key().to_bytes().to_vec(),
        };
        let plain = Zeroizing::new(bundle.encode_to_vec());
        let (sealed_enc, sealed_ciphertext) =
            crypto::link_seal(&self.provider.crypto, &payload.hpke_key, &payload.link_id, &plain)?;
        Ok(LinkApproval {
            link_id: payload.link_id.clone(),
            device_id: payload.device_id.clone(),
            device_cert,
            sealed_enc,
            sealed_ciphertext,
        })
    }

    // ---- MLS -------------------------------------------------------------------

    fn mls_signer(&self) -> Result<SignatureKeyPair> {
        let sk = self.device_key()?;
        Ok(SignatureKeyPair::from_raw(
            CIPHERSUITE.signature_algorithm(),
            sk.as_bytes().to_vec(),
            sk.verifying_key().to_bytes().to_vec(),
        ))
    }

    pub fn generate_key_packages(&mut self, n: u32) -> Result<Vec<Vec<u8>>> {
        if n == 0 || n > MAX_KEY_PACKAGES_PER_CALL {
            return Err(CoreError::InvalidInput(format!(
                "n must be 1..={MAX_KEY_PACKAGES_PER_CALL}"
            )));
        }
        self.account()?;
        let signer = self.mls_signer()?;
        signer
            .store(&self.provider.storage)
            .map_err(|e| CoreError::Storage(format!("store signature key: {e:?}")))?;
        let credential = CredentialWithKey {
            credential: BasicCredential::new(self.device_id()?).into(),
            signature_key: signer.public().into(),
        };
        let mut out = Vec::with_capacity(n as usize);
        for _ in 0..n {
            let bundle = KeyPackage::builder()
                .build(CIPHERSUITE, &self.provider, &signer, credential.clone())
                .map_err(|e| CoreError::Crypto(format!("key package: {e:?}")))?;
            out.push(
                bundle
                    .key_package()
                    .tls_serialize_detached()
                    .map_err(|e| CoreError::Crypto(format!("key package encoding: {e:?}")))?,
            );
        }
        Ok(out)
    }

    #[cfg(test)]
    pub fn provider(&self) -> &Provider {
        &self.provider
    }
}

fn poisoned<T>(_: T) -> CoreError {
    CoreError::State("storage lock poisoned".into())
}

/// Parses and validates an "oniontato-link:" code.
pub fn parse_link_code(code: &str) -> Result<LinkPayload> {
    let code = code.trim();
    if code.len() > MAX_LINK_CODE_LEN {
        return Err(CoreError::InvalidInput("link code is too long".into()));
    }
    let b64 = code
        .strip_prefix(LINK_PREFIX)
        .ok_or_else(|| CoreError::InvalidInput("not an oniontato link code".into()))?;
    let bytes = URL_SAFE_NO_PAD
        .decode(b64)
        .map_err(|_| CoreError::InvalidInput("link code is not valid base64url".into()))?;
    let p = LinkPayload::decode(bytes.as_slice())
        .map_err(|_| CoreError::InvalidInput("link code is malformed".into()))?;
    if p.server.is_empty() {
        return Err(CoreError::InvalidInput("link code has no server".into()));
    }
    if p.link_id.len() != LINK_ID_LEN {
        return Err(CoreError::InvalidInput("link code has a bad link id".into()));
    }
    if p.hpke_key.len() != KEY_LEN {
        return Err(CoreError::InvalidInput("link code has a bad HPKE key".into()));
    }
    crypto::verifying_key(&p.device_id, "device_id")?;
    Ok(p)
}

pub fn link_payload_info(code: &str) -> Result<LinkPayloadInfo> {
    let p = parse_link_code(code)?;
    Ok(LinkPayloadInfo {
        server: p.server,
        device_name: p.device_name,
        platform: p.platform,
        device_id: p.device_id,
    })
}

#[cfg(test)]
pub fn test_crypto() -> CryptoProvider {
    CryptoProvider::new().unwrap()
}
