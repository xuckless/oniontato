//! Keys, device certs, the server's greeting and safety numbers. The signatures themselves are
//! [`oniontato_protocol::sign`].

use oniontato_protocol::{Challenge, Versions, context, sign};
use sha2::{Digest, Sha512};
use zeroize::Zeroizing;

use crate::{Error, Result, random};

pub(crate) fn new_seed() -> Result<Zeroizing<[u8; 32]>> {
    random().map(Zeroizing::new)
}

/// The seeds of one signing key pair.
pub(crate) fn new_key_seed() -> Result<Zeroizing<[u8; sign::SEED]>> {
    random().map(Zeroizing::new)
}

pub(crate) fn keys(seed: &[u8]) -> Result<sign::Keys> {
    sign::Keys::from_seed(seed).ok_or(Error::InvalidInput("key seed length"))
}

pub(crate) fn signed(keys: &sign::Keys, context: &[u8], parts: &[&[u8]]) -> Result<Vec<u8>> {
    keys.sign(context, parts)
        .ok_or(Error::Crypto("signing failed"))
}

pub(crate) fn sign_device_cert(
    account: &sign::Keys,
    org_id: &[u8],
    device_id: &[u8],
) -> Result<Vec<u8>> {
    if device_id.len() != 32 {
        return Err(Error::InvalidInput("device id length"));
    }
    signed(account, context::DEVICE_CERT, &[org_id, device_id])
}

/// The fixed-length parts of a challenge: server key, org, server nonce.
pub(crate) fn challenge_parts(challenge: &Challenge) -> Result<(&[u8], &[u8], &[u8])> {
    let parts = (
        &challenge.server_key[..],
        &challenge.org_id[..],
        &challenge.server_nonce[..],
    );
    if (parts.0.len(), parts.1.len(), parts.2.len()) != (sign::PUBLIC, 16, 32) {
        return Err(Error::InvalidInput("challenge field lengths"));
    }
    Ok(parts)
}

/// The server holds the key whose id the invite pinned, answered this very `Hello`, and says `address`, where it was
/// dialled, is its own. `offered` is what the `Hello` said the app speaks; returns the version both now use.
pub fn verify_server_hello(
    challenge: &Challenge,
    client_nonce: &[u8; 32],
    pinned_server_id: &[u8],
    address: &str,
    offered: Versions,
) -> Result<u32> {
    let (server_key, org_id, server_nonce) = challenge_parts(challenge)?;
    if sign::id(server_key) != pinned_server_id {
        return Err(Error::Crypto("the server's key changed"));
    }
    let tls: &[u8] = match challenge.tls_cert_sha256.len() {
        0 => &[0; 32],
        32 => &challenge.tls_cert_sha256,
        _ => return Err(Error::InvalidInput("certificate hash length")),
    };
    let served = Versions::said(challenge.min_protocol_version, challenge.protocol_version);
    let versions = Versions::signed(offered, served);
    let parts: [&[u8]; 6] = [
        client_nonce,
        server_nonce,
        org_id,
        tls,
        &versions,
        address.as_bytes(),
    ];
    if !sign::verify(
        server_key,
        context::SERVER_HELLO,
        &parts,
        &challenge.signature,
    ) {
        return Err(Error::Crypto("bad signature"));
    }
    Versions::agree(offered, served).map_err(|older| Error::InvalidInput(older.advice()))
}

/// The UDP port this server offers to take the app on, if the offer is its own, for this greeting at this address. Ask
/// only once [`verify_server_hello`] has accepted the challenge.
pub fn quic_offer(challenge: &Challenge, client_nonce: &[u8; 32], address: &str) -> Option<u16> {
    let port = u16::try_from(challenge.quic_port)
        .ok()
        .filter(|p| *p != 0)?;
    let (server_key, org_id, server_nonce) = challenge_parts(challenge).ok()?;
    let parts: [&[u8]; 5] = [
        client_nonce,
        server_nonce,
        org_id,
        &challenge.quic_port.to_be_bytes(),
        address.as_bytes(),
    ];
    sign::verify(
        server_key,
        context::QUIC_OFFER,
        &parts,
        &challenge.quic_signature,
    )
    .then_some(port)
}

/// 60 digits, the same on both sides (a display aid, after Signal's numeric fingerprint): for the id K of each account
/// key, which covers both of its halves,
/// `h = SHA-512(0x0000 || K || "oniontato-safety-v2")`, then 5200 times `h = SHA-512(h || K)`; the first 30 bytes give
/// six 5-byte big-endian numbers mod 100000. The two 30-digit strings are sorted and joined.
pub fn safety_number(a: &[u8], b: &[u8]) -> Result<String> {
    if a.len() != 32 || b.len() != 32 {
        return Err(Error::InvalidInput("not an account id"));
    }
    let mut parts = [a, b].map(|key| {
        let mut hash = Sha512::new()
            .chain_update([0, 0])
            .chain_update(key)
            .chain_update(b"oniontato-safety-v2")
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
