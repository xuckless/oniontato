//! Oniontato's own signatures: Ed25519 and ML-DSA-65 (FIPS 204) over the same bytes, and both must verify, so forging
//! one takes breaking both. A secret is two independent 32 byte seeds; a public key and a signature are the Ed25519
//! one followed by the ML-DSA one, each of a fixed length.

use std::sync::Arc;

use aws_lc_rs::signature::{
    KeyPair as _, ML_DSA_65, ML_DSA_65_SIGNING, PqdsaKeyPair, UnparsedPublicKey,
};
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use sha2::{Digest as _, Sha256};

use crate::context;

pub const SEED: usize = 32 + 32;
pub const PUBLIC: usize = CLASSICAL_PUBLIC + 1952;
pub const SIGNATURE: usize = CLASSICAL_SIGNATURE + 3309;
/// The Ed25519 part, which comes first. MLS signs with that half alone.
pub const CLASSICAL_PUBLIC: usize = 32;
pub const CLASSICAL_SIGNATURE: usize = 64;

/// `context || 0x00 || parts`.
pub fn input(context: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut input = [context, &[0]].concat();
    parts.iter().for_each(|part| input.extend_from_slice(part));
    input
}

/// What a public key is known and pinned by: a hash over both of its halves.
pub fn id(public: &[u8]) -> [u8; 32] {
    Sha256::digest(input(context::KEY_ID, &[public])).into()
}

/// Whether both halves of `public` signed exactly this. Ed25519 strictly: no small-order keys, no malleable
/// signatures.
pub fn verify(public: &[u8], context: &[u8], parts: &[&[u8]], signature: &[u8]) -> bool {
    if public.len() != PUBLIC || signature.len() != SIGNATURE {
        return false;
    }
    let message = input(context, parts);
    let (classical, pq) = public.split_at(CLASSICAL_PUBLIC);
    let (first, second) = signature.split_at(CLASSICAL_SIGNATURE);
    let classical = <[u8; CLASSICAL_PUBLIC]>::try_from(classical)
        .ok()
        .and_then(|key| VerifyingKey::from_bytes(&key).ok())
        .zip(Signature::from_slice(first).ok())
        .is_some_and(|(key, signature)| key.verify_strict(&message, &signature).is_ok());
    classical
        && UnparsedPublicKey::new(&ML_DSA_65, pq)
            .verify(&message, second)
            .is_ok()
}

/// Whether the account key certified, for this org, the device whose key is `device_key` and whose id is `device_id`.
pub fn device_cert_valid(
    account_key: &[u8],
    org: &[u8; 16],
    device_id: &[u8],
    device_key: &[u8],
    cert: &[u8],
) -> bool {
    device_key.len() == PUBLIC
        && device_id == id(device_key)
        && verify(account_key, context::DEVICE_CERT, &[org, device_id], cert)
}

/// What the account key signs to bring a device in by its recovery kit, under [`context::RECOVERY`]: the server, org
/// and connection it is for, the device, and whether the other devices go.
pub fn recovery_parts<'a>(
    server_id: &'a [u8],
    org: &'a [u8],
    client_nonce: &'a [u8],
    server_nonce: &'a [u8],
    device_id: &'a [u8],
    replace_devices: bool,
) -> [&'a [u8]; 6] {
    let replace: &[u8] = if replace_devices { &[1] } else { &[0] };
    [
        server_id,
        org,
        client_nonce,
        server_nonce,
        device_id,
        replace,
    ]
}

struct Secret {
    classical: SigningKey,
    pq: PqdsaKeyPair,
    public: Vec<u8>,
}

/// An account's, a device's or a server's pair of signing keys. The libraries wipe both when the last copy goes.
#[derive(Clone)]
pub struct Keys(Arc<Secret>);

impl Keys {
    /// None: not [`SEED`] bytes.
    pub fn from_seed(seed: &[u8]) -> Option<Self> {
        let (classical, pq) = seed.split_at_checked(32)?;
        let classical = SigningKey::from_bytes(classical.try_into().ok()?);
        let pq = PqdsaKeyPair::from_seed(&ML_DSA_65_SIGNING, pq).ok()?;
        let public = [
            &classical.verifying_key().to_bytes()[..],
            pq.public_key().as_ref(),
        ]
        .concat();
        Some(Self(Arc::new(Secret {
            classical,
            pq,
            public,
        })))
    }

    pub fn public(&self) -> &[u8] {
        &self.0.public
    }

    pub fn id(&self) -> [u8; 32] {
        id(&self.0.public)
    }

    /// The Ed25519 seed, for MLS.
    pub fn classical_seed(&self) -> [u8; 32] {
        self.0.classical.to_bytes()
    }

    /// None: the library could not sign.
    pub fn sign(&self, context: &[u8], parts: &[&[u8]]) -> Option<Vec<u8>> {
        let message = input(context, parts);
        let mut signature = vec![0; SIGNATURE];
        let (first, second) = signature.split_at_mut(CLASSICAL_SIGNATURE);
        first.copy_from_slice(&self.0.classical.sign(&message).to_bytes());
        let written = self.0.pq.sign(&message, second).ok()?;
        (written == second.len()).then_some(signature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn known_answers() {
        // RFC 8032 section 7.1, TEST 1, and NIST's ACVP vector for ML-DSA-65 key generation (FIPS 204, test case 26).
        let classical = hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
        let pq = hex("89fa68c4fb91ef4b99881feec9c101b9b58387d20ac49067fcd0948ee63abdf7");
        let keys = Keys::from_seed(&[&classical[..], &pq].concat()).unwrap();
        assert_eq!(
            keys.public()[..CLASSICAL_PUBLIC],
            hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")
        );
        assert_eq!(
            Sha256::digest(&keys.public()[CLASSICAL_PUBLIC..])[..],
            hex("2e1ce7bf4fa9e8fe95222ee73e72656b3fda0c15b5f0fc0f5906f4a20254c9e7")
        );
        assert_eq!(classical, keys.classical_seed());
        assert_eq!(input(b"ctx", &[b"ab", b"c"]), b"ctx\0abc");
    }

    #[test]
    fn both_signatures_must_verify() {
        let keys = |seed: u8| Keys::from_seed(&[seed; SEED]).unwrap();
        let (ann, ben) = (keys(1), keys(2));
        let good = ann.sign(b"ctx", &[b"said"]).unwrap();
        let other = ben.sign(b"ctx", &[b"said"]).unwrap();
        assert_eq!(
            (ann.public().len(), good.len()),
            (PUBLIC, SIGNATURE),
            "the fixed lengths"
        );
        let flipped = |at: usize| {
            let mut bad = good.clone();
            bad[at] ^= 1;
            bad
        };
        let halves = |first: &[u8], second: &[u8]| {
            [
                &first[..CLASSICAL_SIGNATURE],
                &second[CLASSICAL_SIGNATURE..],
            ]
            .concat()
        };
        for (name, signature, taken) in [
            ("both", good.clone(), true),
            ("Ed25519 broken", flipped(0), false),
            ("ML-DSA broken", flipped(CLASSICAL_SIGNATURE), false),
            ("ML-DSA broken at its end", flipped(SIGNATURE - 1), false),
            ("Ed25519 by another", halves(&other, &good), false),
            ("ML-DSA by another", halves(&good, &other), false),
            ("Ed25519 alone", good[..CLASSICAL_SIGNATURE].to_vec(), false),
            ("ML-DSA alone", good[CLASSICAL_SIGNATURE..].to_vec(), false),
            ("ML-DSA empty", halves(&good, &[0; SIGNATURE]), false),
            ("nothing", Vec::new(), false),
            ("too long", [&good[..], &[0]].concat(), false),
        ] {
            assert_eq!(
                verify(ann.public(), b"ctx", &[b"said"], &signature),
                taken,
                "{name}"
            );
        }
        assert!(!verify(ann.public(), b"other", &[b"said"], &good));
        assert!(!verify(ann.public(), b"ctx", &[b"meant"], &good));
        assert!(!verify(ben.public(), b"ctx", &[b"said"], &good));
        let classical_only = &ann.public()[..CLASSICAL_PUBLIC];
        assert!(!verify(classical_only, b"ctx", &[b"said"], &good));
        // Each half of the key is part of the id.
        let mixed = [
            &ann.public()[..CLASSICAL_PUBLIC],
            &ben.public()[CLASSICAL_PUBLIC..],
        ]
        .concat();
        assert_ne!(id(&mixed), ann.id());
        assert_ne!(id(&mixed), ben.id());
        assert!(Keys::from_seed(&[1; 32]).is_none());
    }

    #[test]
    fn a_cert_binds_the_id_to_the_device_key() {
        let keys = |seed: u8| Keys::from_seed(&[seed; SEED]).unwrap();
        let (account, device, other) = (keys(1), keys(2), keys(3));
        let org = [9; 16];
        let cert = account
            .sign(context::DEVICE_CERT, &[&org, &device.id()])
            .unwrap();
        for (name, org, id, key, taken) in [
            ("as certified", org, device.id(), device.public(), true),
            ("another org", [8; 16], device.id(), device.public(), false),
            (
                "another device's id",
                org,
                other.id(),
                other.public(),
                false,
            ),
            (
                "another key under the id",
                org,
                device.id(),
                other.public(),
                false,
            ),
            ("no key", org, device.id(), &[][..], false),
        ] {
            assert_eq!(
                device_cert_valid(account.public(), &org, &id, key, &cert),
                taken,
                "{name}"
            );
        }
    }
}
