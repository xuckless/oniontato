//! Signature inputs, device certs and safety numbers.

use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use oniontato_protocol::{Challenge, context};
use sha2::{Digest, Sha512};
use zeroize::Zeroizing;

use crate::{Error, Result, random};

/// `context || 0x00 || parts`; callers pass parts of fixed length.
pub(crate) fn signed_input(context: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut input = [context, &[0]].concat();
    parts.iter().for_each(|part| input.extend_from_slice(part));
    input
}

pub(crate) fn new_seed() -> Result<Zeroizing<[u8; 32]>> {
    random().map(Zeroizing::new)
}

pub(crate) fn signing_key(seed: &[u8]) -> Result<SigningKey> {
    let seed = Zeroizing::new(
        <[u8; 32]>::try_from(seed).map_err(|_| Error::InvalidInput("key seed length"))?,
    );
    Ok(SigningKey::from_bytes(&seed))
}

pub(crate) fn verifying_key(bytes: &[u8]) -> Result<VerifyingKey> {
    bytes
        .try_into()
        .ok()
        .and_then(|key| VerifyingKey::from_bytes(key).ok())
        .ok_or(Error::InvalidInput("not an Ed25519 key"))
}

/// Strict verification: no small-order keys, no malleable signatures.
pub(crate) fn verify(key: &[u8], input: &[u8], signature: &[u8]) -> Result<()> {
    let signature =
        Signature::from_slice(signature).map_err(|_| Error::Crypto("signature length"))?;
    verifying_key(key)?
        .verify_strict(input, &signature)
        .map_err(|_| Error::Crypto("bad signature"))
}

pub(crate) fn sign_device_cert(
    account: &SigningKey,
    org_id: &[u8],
    device_id: &[u8],
) -> Result<Vec<u8>> {
    verifying_key(device_id)?;
    Ok(account
        .sign(&signed_input(context::DEVICE_CERT, &[org_id, device_id]))
        .to_bytes()
        .to_vec())
}

pub fn verify_device_cert(
    account_key: &[u8],
    org_id: &[u8; 16],
    device_id: &[u8],
    cert: &[u8],
) -> bool {
    device_id.len() == 32
        && verify(
            account_key,
            &signed_input(context::DEVICE_CERT, &[org_id, device_id]),
            cert,
        )
        .is_ok()
}

/// The fixed-length parts of a challenge: server key, org, server nonce.
pub(crate) fn challenge_parts(challenge: &Challenge) -> Result<(&[u8], &[u8], &[u8])> {
    let parts = (
        &challenge.server_key[..],
        &challenge.org_id[..],
        &challenge.server_nonce[..],
    );
    if (parts.0.len(), parts.1.len(), parts.2.len()) != (32, 16, 32) {
        return Err(Error::InvalidInput("challenge field lengths"));
    }
    Ok(parts)
}

/// The server holds the key pinned from the invite and answered this very `Hello`.
pub fn verify_server_hello(
    challenge: &Challenge,
    client_nonce: &[u8; 32],
    pinned_server_key: &[u8],
) -> Result<()> {
    let (server_key, org_id, server_nonce) = challenge_parts(challenge)?;
    if server_key != pinned_server_key {
        return Err(Error::Crypto("the server's key changed"));
    }
    let tls: &[u8] = match challenge.tls_cert_sha256.len() {
        0 => &[0; 32],
        32 => &challenge.tls_cert_sha256,
        _ => return Err(Error::InvalidInput("certificate hash length")),
    };
    let input = signed_input(
        context::SERVER_HELLO,
        &[client_nonce, server_nonce, org_id, tls],
    );
    verify(server_key, &input, &challenge.signature)
}

/// 60 digits, the same on both sides (a display aid, after Signal's numeric fingerprint): for each account key K,
/// `h = SHA-512(0x0000 || K || "oniontato-safety-v1")`, then 5200 times `h = SHA-512(h || K)`; the first 30 bytes give
/// six 5-byte big-endian numbers mod 100000. The two 30-digit strings are sorted and joined.
pub fn safety_number(a: &[u8], b: &[u8]) -> Result<String> {
    verifying_key(a)?;
    verifying_key(b)?;
    let mut parts = [a, b].map(|key| {
        let mut hash = Sha512::new()
            .chain_update([0, 0])
            .chain_update(key)
            .chain_update(b"oniontato-safety-v1")
            .finalize();
        for _ in 0..5200 {
            hash = Sha512::new()
                .chain_update(hash)
                .chain_update(key)
                .finalize();
        }
        hash[..30]
            .chunks(5)
            .map(|chunk| {
                format!(
                    "{:05}",
                    chunk.iter().fold(0u64, |n, byte| n << 8 | u64::from(*byte)) % 100_000
                )
            })
            .collect::<String>()
    });
    parts.sort();
    Ok(parts.concat())
}
