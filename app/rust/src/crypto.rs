//! Signature inputs, device certs, link sealing (HPKE) and safety numbers.
//! Everything here composes audited primitives (ed25519-dalek, OpenMLS's
//! libcrux HPKE, SHA-512); no custom primitives.

use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use openmls_traits::crypto::OpenMlsCrypto;
use openmls_traits::types::{
    HpkeAeadType, HpkeCiphertext, HpkeConfig, HpkeKdfType, HpkeKemType,
};
use sha2::{Digest, Sha512};
use zeroize::Zeroizing;

use crate::error::{CoreError, Result};

pub const AUTH_CONTEXT: &[u8] = b"oniontato-auth-v1";
pub const DEVICE_CERT_CONTEXT: &[u8] = b"oniontato-device-cert-v1";
pub const LINK_INFO: &[u8] = b"oniontato-link-v1";
pub const LINK_PREFIX: &str = "oniontato-link:";

pub const KEY_LEN: usize = 32;
pub const SIG_LEN: usize = 64;
pub const NONCE_LEN: usize = 32;
pub const LINK_ID_LEN: usize = 16;
pub const USER_ID_LEN: usize = 16;

/// HPKE suite for device linking (device.proto): base mode,
/// DHKEM(X25519, HKDF-SHA256) / HKDF-SHA256 / ChaCha20Poly1305.
pub const LINK_HPKE: HpkeConfig = HpkeConfig(
    HpkeKemType::DhKem25519,
    HpkeKdfType::HkdfSha256,
    HpkeAeadType::ChaCha20Poly1305,
);

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).map_err(|_| CoreError::Crypto("no randomness".into()))?;
    Ok(b)
}

/// A fresh Ed25519 signing key from a random 32-byte seed.
pub fn new_signing_key() -> Result<SigningKey> {
    let seed = Zeroizing::new(random::<32>()?);
    Ok(SigningKey::from_bytes(&seed))
}

pub fn signing_key_from_seed(seed: &[u8]) -> Result<SigningKey> {
    let seed: Zeroizing<[u8; 32]> = Zeroizing::new(
        seed.try_into()
            .map_err(|_| CoreError::Storage("bad key seed length".into()))?,
    );
    Ok(SigningKey::from_bytes(&seed))
}

pub fn verifying_key(bytes: &[u8], what: &str) -> Result<VerifyingKey> {
    let arr: [u8; KEY_LEN] = bytes
        .try_into()
        .map_err(|_| CoreError::InvalidInput(format!("{what} must be {KEY_LEN} bytes")))?;
    VerifyingKey::from_bytes(&arr)
        .map_err(|_| CoreError::InvalidInput(format!("{what} is not a valid Ed25519 key")))
}

/// `"oniontato-auth-v1" || 0x00 || origin || 0x00 || nonce` (account.proto).
pub fn auth_input(origin: &str, nonce: &[u8]) -> Result<Vec<u8>> {
    if origin.is_empty() || origin.as_bytes().contains(&0) {
        return Err(CoreError::InvalidInput("origin must be non-empty without NUL".into()));
    }
    if nonce.len() != NONCE_LEN {
        return Err(CoreError::InvalidInput(format!("nonce must be {NONCE_LEN} bytes")));
    }
    let mut v = Vec::with_capacity(AUTH_CONTEXT.len() + 2 + origin.len() + nonce.len());
    v.extend_from_slice(AUTH_CONTEXT);
    v.push(0);
    v.extend_from_slice(origin.as_bytes());
    v.push(0);
    v.extend_from_slice(nonce);
    Ok(v)
}

/// `"oniontato-device-cert-v1" || 0x00 || device_id` (account.proto).
pub fn device_cert_input(device_id: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(DEVICE_CERT_CONTEXT.len() + 1 + device_id.len());
    v.extend_from_slice(DEVICE_CERT_CONTEXT);
    v.push(0);
    v.extend_from_slice(device_id);
    v
}

pub fn sign_device_cert(account: &SigningKey, device_id: &[u8]) -> Result<Vec<u8>> {
    verifying_key(device_id, "device_id")?;
    Ok(account.sign(&device_cert_input(device_id)).to_bytes().to_vec())
}

/// Strict Ed25519 verification (rejects small-order keys / malleable sigs).
pub fn verify(key: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    let Ok(vk) = verifying_key(key, "key") else { return false };
    let Ok(sig) = <[u8; SIG_LEN]>::try_from(sig) else { return false };
    vk.verify_strict(msg, &Signature::from_bytes(&sig)).is_ok()
}

pub fn verify_device_cert(account_key: &[u8], device_id: &[u8], cert: &[u8]) -> bool {
    device_id.len() == KEY_LEN && verify(account_key, &device_cert_input(device_id), cert)
}

/// Seal `plaintext` to an X25519 HPKE key, info = "oniontato-link-v1", aad = link_id.
/// Returns (enc, ciphertext).
pub fn link_seal(
    crypto: &impl OpenMlsCrypto,
    hpke_key: &[u8],
    link_id: &[u8],
    plaintext: &[u8],
) -> Result<(Vec<u8>, Vec<u8>)> {
    let ct = crypto
        .hpke_seal(LINK_HPKE, hpke_key, LINK_INFO, link_id, plaintext)
        .map_err(|e| CoreError::Crypto(format!("hpke seal: {e:?}")))?;
    Ok((ct.kem_output.into(), ct.ciphertext.into()))
}

pub fn link_open(
    crypto: &impl OpenMlsCrypto,
    hpke_private: &[u8],
    link_id: &[u8],
    enc: &[u8],
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    let input = HpkeCiphertext { kem_output: enc.into(), ciphertext: ciphertext.into() };
    crypto
        .hpke_open(LINK_HPKE, &input, hpke_private, LINK_INFO, link_id)
        .map(Zeroizing::new)
        .map_err(|_| CoreError::Crypto("link bundle could not be opened".into()))
}

/// Safety number, modelled on Signal's numeric fingerprint (display aid only):
/// for each account key K, h = SHA-512(0x0000 || K || "oniontato-safety-v1"),
/// then 5200 times h = SHA-512(h || K). The first 30 bytes of h give six
/// 5-byte big-endian chunks, each reduced mod 100000 and zero-padded to 5
/// digits (30 digits per key). The two 30-digit strings are sorted and
/// concatenated (60 digits), so both sides compute the same number.
pub fn safety_number(a: &[u8], b: &[u8]) -> Result<String> {
    verifying_key(a, "account_key")?;
    verifying_key(b, "account_key")?;
    let mut parts = [fingerprint_digits(a), fingerprint_digits(b)];
    parts.sort();
    Ok(parts.concat())
}

fn fingerprint_digits(key: &[u8]) -> String {
    let mut h = Sha512::new();
    h.update([0u8, 0u8]);
    h.update(key);
    h.update(b"oniontato-safety-v1");
    let mut hash = h.finalize();
    for _ in 0..5200 {
        let mut h = Sha512::new();
        h.update(hash);
        h.update(key);
        hash = h.finalize();
    }
    let mut s = String::with_capacity(30);
    for chunk in hash[..30].chunks(5) {
        let n = chunk.iter().fold(0u64, |acc, b| (acc << 8) | *b as u64);
        s.push_str(&format!("{:05}", n % 100_000));
    }
    s
}
