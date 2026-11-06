//! Tests run natively (`cargo test`) and in wasm
//! (`cargo test --target wasm32-unknown-unknown` with wasm-bindgen-test-runner).

use std::collections::BTreeMap;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use openmls::prelude::tls_codec::Deserialize as _;
use openmls::prelude::*;
use openmls_traits::storage::StorageProvider as _;
use prost::Message as _;

use crate::api::core_api::*;
use crate::crypto;
use crate::proto::{LinkBundle, LinkPayload};
use crate::state::CIPHERSUITE;

macro_rules! t {
    ($(fn $name:ident() $body:block)*) => {$(
        #[cfg_attr(not(target_arch = "wasm32"), test)]
        #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
        fn $name() $body
    )*};
}

const KEY_A: [u8; 32] = [7u8; 32];
const ORIGIN: &str = "https://chat.example.com";

/// Dart's `crypto_kv` table, in miniature.
#[derive(Default, Clone)]
struct Db(BTreeMap<String, Vec<u8>>);

impl Db {
    fn apply(&mut self, muts: Vec<RecordMutation>) {
        for m in muts {
            match m.value {
                Some(v) => self.0.insert(m.key, v),
                None => self.0.remove(&m.key),
            };
        }
    }
    fn records(&self) -> Vec<Record> {
        self.0.iter().map(|(k, v)| Record { key: k.clone(), value: v.clone() }).collect()
    }
    fn open(&self) -> Result<Core, CoreError> {
        Core::open(KEY_A.to_vec(), self.records())
    }
}

fn new_core() -> (Core, Db) {
    (Core::open(KEY_A.to_vec(), vec![]).unwrap(), Db::default())
}

/// A registered account (account info set), with its db.
fn account(name: &str, user: u8) -> (Core, Db) {
    let (c, mut db) = new_core();
    db.apply(c.create_account().unwrap().mutations);
    db.apply(c.set_account_info(vec![user; 16], name.into()).unwrap());
    (c, db)
}

fn ident(c: &Core) -> Identity {
    c.identity().unwrap().unwrap()
}

t! {
fn auth_input_layout_vector() {
    let nonce: Vec<u8> = (0u8..32).collect();
    let mut expected = b"oniontato-auth-v1".to_vec();
    expected.push(0);
    expected.extend_from_slice(b"https://chat.example.com");
    expected.push(0);
    expected.extend_from_slice(&nonce);
    assert_eq!(crypto::auth_input(ORIGIN, &nonce).unwrap(), expected);
    assert_eq!(expected.len(), 17 + 1 + 24 + 1 + 32);
    // Cert input layout.
    let mut cert = b"oniontato-device-cert-v1".to_vec();
    cert.push(0);
    cert.extend_from_slice(&[5u8; 32]);
    assert_eq!(crypto::device_cert_input(&[5u8; 32]), cert);
}

fn ed25519_rfc8032_vector() {
    // RFC 8032 section 7.1, TEST 1 (empty message).
    let sk = hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
    let pk = hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
    let sig = hex("e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b");
    let k = crypto::signing_key_from_seed(&sk).unwrap();
    assert_eq!(k.verifying_key().to_bytes().to_vec(), pk);
    use ed25519_dalek::Signer as _;
    assert_eq!(k.sign(b"").to_bytes().to_vec(), sig);
    assert!(crypto::verify(&pk, b"", &sig));
}

fn sign_challenge_verifies() {
    let (c, _) = account("alice", 1);
    let id = ident(&c);
    let nonce = vec![9u8; 32];
    let sig = c.sign_challenge(ORIGIN.into(), nonce.clone()).unwrap();
    let input = crypto::auth_input(ORIGIN, &nonce).unwrap();
    assert!(crypto::verify(&id.device_id, &input, &sig));
    assert!(!crypto::verify(&id.account_key, &input, &sig));
    let other = crypto::auth_input("https://evil.example.com", &nonce).unwrap();
    assert!(!crypto::verify(&id.device_id, &other, &sig));
    assert!(matches!(c.sign_challenge(ORIGIN.into(), vec![0; 31]), Err(CoreError::InvalidInput(_))));
    assert!(matches!(c.sign_challenge("a\0b".into(), nonce), Err(CoreError::InvalidInput(_))));
}

fn device_certs() {
    let (c, _) = new_core();
    let a = c.create_account().unwrap();
    assert!(verify_device_cert(a.account_key.clone(), a.device_id.clone(), a.device_cert.clone()));
    let other_dev = crypto::new_signing_key().unwrap().verifying_key().to_bytes().to_vec();
    let cert = c.device_cert_for(other_dev.clone()).unwrap();
    assert!(verify_device_cert(a.account_key.clone(), other_dev.clone(), cert.clone()));
    // Wrong device, wrong account key, tampered cert, bad lengths.
    assert!(!verify_device_cert(a.account_key.clone(), a.device_id.clone(), cert.clone()));
    let other_acct = crypto::new_signing_key().unwrap().verifying_key().to_bytes().to_vec();
    assert!(!verify_device_cert(other_acct, other_dev.clone(), cert.clone()));
    let mut bad = cert.clone();
    bad[10] ^= 1;
    assert!(!verify_device_cert(a.account_key.clone(), other_dev.clone(), bad));
    assert!(!verify_device_cert(a.account_key.clone(), other_dev[..31].to_vec(), cert));
    assert!(c.device_cert_for(vec![1; 5]).is_err());
}

fn storage_round_trip() {
    let (c, db) = account("alice", 1);
    let id = ident(&c);
    assert_eq!(id.username, "alice");
    let c2 = db.open().unwrap();
    assert!(c2.has_account().unwrap());
    assert_eq!(ident(&c2), id);
    // Nothing changed: a state call reports no mutations.
    assert!(c2.link_cancel().unwrap().is_empty());
    // The reopened core signs with the same device key.
    let sig = c2.sign_challenge(ORIGIN.into(), vec![1; 32]).unwrap();
    assert!(crypto::verify(&id.device_id, &crypto::auth_input(ORIGIN, &[1; 32]).unwrap(), &sig));
    // No account yet: empty core.
    let (e, _) = new_core();
    assert!(!e.has_account().unwrap());
    assert!(e.identity().unwrap().is_none());
    assert!(matches!(e.sign_challenge(ORIGIN.into(), vec![0; 32]), Err(CoreError::State(_))));
}

fn storage_rejects_tampering() {
    let (_c, db) = account("alice", 1);
    assert!(db.0.contains_key("core/account"));
    // Flipped ciphertext byte.
    for key in db.0.keys() {
        let mut bad = db.clone();
        let v = bad.0.get_mut(key).unwrap();
        let n = v.len();
        v[n - 1] ^= 1;
        assert!(matches!(bad.open(), Err(CoreError::Storage(_))), "{key}");
    }
    // Wrong storage key.
    assert!(matches!(Core::open(vec![8u8; 32], db.records()), Err(CoreError::Storage(_))));
    assert!(matches!(Core::open(vec![8u8; 31], db.records()), Err(CoreError::InvalidInput(_))));
    // Record moved under another key (AAD binds the key).
    let mut moved = db.clone();
    let v = moved.0.remove("core/account").unwrap();
    moved.0.insert("core/link".into(), v);
    assert!(moved.open().is_err());
    // Truncated record, and an unknown key encrypted correctly.
    let mut short = db.clone();
    short.0.insert("core/account".into(), vec![0; 10]);
    assert!(matches!(short.open(), Err(CoreError::Storage(_))));
    let cipher = crate::store::RecordCipher::new(&KEY_A).unwrap();
    let mut unknown = db.clone();
    unknown.0.insert("core/what".into(), cipher.seal("core/what", b"x").unwrap());
    assert!(matches!(unknown.open(), Err(CoreError::Storage(_))));
    // Garbage plaintext under a valid key.
    let mut garbage = db.clone();
    garbage.0.insert("core/account".into(), cipher.seal("core/account", &[0xff; 7]).unwrap());
    assert!(matches!(garbage.open(), Err(CoreError::Storage(_))));
}

fn link_round_trip() {
    let (a, _) = account("alice", 1);
    let a_id = ident(&a);
    let (b, mut bdb) = new_core();
    let start = b.link_start(ORIGIN.into(), "Laptop".into(), 4).unwrap();
    bdb.apply(start.mutations.clone());
    assert!(bdb.0.contains_key("core/link"));
    assert!(start.payload_code.starts_with("oniontato-link:"));
    assert_eq!(start.link_id.len(), 16);
    assert_eq!(start.hpke_key.len(), 32);

    // B survives a restart while waiting.
    let b = bdb.open().unwrap();
    assert!(!b.has_account().unwrap());

    let info = a.link_parse(start.payload_code.clone()).unwrap();
    assert_eq!(info.server, ORIGIN);
    assert_eq!(info.device_name, "Laptop");
    assert_eq!(info.platform, 4);
    assert_eq!(info.device_id, start.device_id);

    let ap = a.link_approve(start.payload_code.clone()).unwrap();
    assert_eq!(ap.link_id, start.link_id);
    assert_eq!(ap.device_id, start.device_id);
    assert!(verify_device_cert(a_id.account_key.clone(), ap.device_id.clone(), ap.device_cert.clone()));

    let fin = b.link_finish(ap.link_id.clone(), ap.sealed_enc.clone(), ap.sealed_ciphertext.clone()).unwrap();
    bdb.apply(fin.mutations);
    assert!(!bdb.0.contains_key("core/link"), "ephemeral key dropped");
    assert_eq!(fin.identity.account_key, a_id.account_key);
    assert_eq!(fin.identity.user_id, a_id.user_id);
    assert_eq!(fin.identity.username, "alice");
    assert_eq!(fin.identity.device_id, start.device_id);
    let b_cert = b.device_cert_for(start.device_id.clone()).unwrap();
    assert!(verify_device_cert(a_id.account_key.clone(), start.device_id.clone(), b_cert));

    // Same account after reopen; B can now certify A's device too.
    let b2 = bdb.open().unwrap();
    assert_eq!(ident(&b2), fin.identity);
    let cert = b2.device_cert_for(a_id.device_id.clone()).unwrap();
    assert!(verify_device_cert(a_id.account_key.clone(), a_id.device_id.clone(), cert));
    // Single use: a second finish fails.
    assert!(b2.link_finish(ap.link_id, ap.sealed_enc, ap.sealed_ciphertext).is_err());
}

fn link_rejections() {
    let (a, _) = account("alice", 1);
    let (b, _) = new_core();
    let start = b.link_start(ORIGIN.into(), "Laptop".into(), 3).unwrap();
    let ap = a.link_approve(start.payload_code.clone()).unwrap();

    // Tampered ciphertext / enc.
    let mut ct = ap.sealed_ciphertext.clone();
    ct[0] ^= 1;
    assert!(matches!(b.link_finish(ap.link_id.clone(), ap.sealed_enc.clone(), ct), Err(CoreError::Crypto(_))));
    let mut enc = ap.sealed_enc.clone();
    enc[0] ^= 1;
    assert!(b.link_finish(ap.link_id.clone(), enc, ap.sealed_ciphertext.clone()).is_err());
    // Wrong link id.
    assert!(b.link_finish(vec![0; 16], ap.sealed_enc.clone(), ap.sealed_ciphertext.clone()).is_err());

    // Sealed to another device's code (wrong device): B cannot open it.
    let (c, _) = new_core();
    let c_start = c.link_start(ORIGIN.into(), "Other".into(), 3).unwrap();
    let c_ap = a.link_approve(c_start.payload_code).unwrap();
    assert!(b.link_finish(start.link_id.clone(), c_ap.sealed_enc, c_ap.sealed_ciphertext).is_err());

    // A bundle whose account key does not match its secret.
    let crypto_p = crate::state::test_crypto();
    let forged = LinkBundle {
        account_secret: vec![3; 32],
        user_id: vec![1; 16],
        username: "alice".into(),
        account_key: ident(&a).account_key,
    };
    let (e, ct) = crypto::link_seal(&crypto_p, &start.hpke_key, &start.link_id, &forged.encode_to_vec()).unwrap();
    assert!(matches!(b.link_finish(start.link_id.clone(), e, ct), Err(CoreError::InvalidInput(_))));

    // Still works with the genuine offer after all the failures.
    assert!(b.link_finish(ap.link_id, ap.sealed_enc, ap.sealed_ciphertext).is_ok());

    // An account can't start a link.
    let (a2, _) = account("bob", 2);
    assert!(a2.link_start(ORIGIN.into(), "x".into(), 1).is_err());
    // Not registered yet (no account info): approve refused.
    let (fresh, _) = new_core();
    fresh.create_account().unwrap();
    let (d, _) = new_core();
    let d_start = d.link_start(ORIGIN.into(), "x".into(), 1).unwrap();
    assert!(matches!(fresh.link_approve(d_start.payload_code), Err(CoreError::State(_))));
}

fn link_aad_binds_link_id() {
    let p = crate::state::test_crypto();
    let kp = openmls_traits::crypto::OpenMlsCrypto::derive_hpke_keypair(&p, crypto::LINK_HPKE, &[4u8; 32]).unwrap();
    let (enc, ct) = crypto::link_seal(&p, &kp.public, &[1; 16], b"hello").unwrap();
    assert_eq!(enc.len(), 32);
    assert_eq!(&*crypto::link_open(&p, &kp.private, &[1; 16], &enc, &ct).unwrap(), b"hello");
    assert!(crypto::link_open(&p, &kp.private, &[2; 16], &enc, &ct).is_err());
}

fn hpke_rfc9180_vector() {
    // RFC 9180 test vectors (cfrg/draft-irtf-cfrg-hpke test-vectors.json): mode 0,
    // DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, ChaCha20Poly1305, first encryption.
    let p = crate::state::test_crypto();
    let sk = hex("8057991eef8f1f1af18f4a9491d16a1ce333f695d4db8e38da75975c4478e0fb");
    let input = openmls_traits::types::HpkeCiphertext {
        kem_output: hex("1afa08d3dec047a643885163f1180476fa7ddb54c6a8029ea33f95796bf2ac4a").into(),
        ciphertext: hex("1c5250d8034ec2b784ba2cfd69dbdb8af406cfe3ff938e131f0def8c8b60b4db21993c62ce81883d2dd1b51a28").into(),
    };
    let pt = openmls_traits::crypto::OpenMlsCrypto::hpke_open(
        &p,
        crypto::LINK_HPKE,
        &input,
        &sk,
        &hex("4f6465206f6e2061204772656369616e2055726e"),
        &hex("436f756e742d30"),
    )
    .unwrap();
    assert_eq!(pt, hex("4265617574792069732074727574682c20747275746820626561757479"));
}

fn link_cancel_and_parse_errors() {
    let (b, mut db) = new_core();
    let start = b.link_start(ORIGIN.into(), "x".into(), 1).unwrap();
    db.apply(start.mutations);
    let m = b.link_cancel().unwrap();
    assert!(m.iter().any(|m| m.key == "core/link" && m.value.is_none()));
    db.apply(m);
    assert!(!db.0.contains_key("core/link"));
    assert!(db.0.contains_key("core/device"), "device key kept");

    for bad in ["", "oniontato-link:", "oniontato-link:!!!", "hello", "oniontato-link:AAAA"] {
        assert!(matches!(b.link_parse(bad.into()), Err(CoreError::InvalidInput(_))), "{bad}");
    }
    let good = LinkPayload {
        server: ORIGIN.into(),
        link_id: vec![1; 16],
        hpke_key: vec![2; 32],
        device_id: crypto::new_signing_key().unwrap().verifying_key().to_bytes().to_vec(),
        device_name: "n".into(),
        platform: 1,
    };
    let enc = |p: &LinkPayload| format!("oniontato-link:{}", URL_SAFE_NO_PAD.encode(p.encode_to_vec()));
    assert!(b.link_parse(enc(&good)).is_ok());
    let mut p = good.clone();
    p.link_id = vec![1; 15];
    assert!(b.link_parse(enc(&p)).is_err());
    let mut p = good.clone();
    p.hpke_key = vec![1; 31];
    assert!(b.link_parse(enc(&p)).is_err());
    let mut p = good.clone();
    p.device_id = vec![1; 33];
    assert!(b.link_parse(enc(&p)).is_err());
    let mut p = good;
    p.server = String::new();
    assert!(b.link_parse(enc(&p)).is_err());
}

fn key_packages() {
    let (c, mut db) = account("alice", 1);
    let id = ident(&c);
    let kps = c.generate_key_packages(3).unwrap();
    assert_eq!(kps.key_packages.len(), 3);
    assert!(kps.mutations.iter().any(|m| m.key.starts_with("mls/")));
    db.apply(kps.mutations);
    let reopened = db.open().unwrap();
    let st = reopened.test_state();
    let provider = st.provider();
    for bytes in &kps.key_packages {
        let kp = KeyPackageIn::tls_deserialize_exact(bytes)
            .unwrap()
            .validate(provider.crypto(), ProtocolVersion::Mls10)
            .unwrap();
        assert_eq!(kp.ciphersuite(), CIPHERSUITE);
        assert_eq!(kp.leaf_node().signature_key().as_slice(), id.device_id.as_slice());
        let cred = BasicCredential::try_from(kp.leaf_node().credential().clone()).unwrap();
        assert_eq!(cred.identity(), id.device_id.as_slice());
        let r = kp.hash_ref(provider.crypto()).unwrap();
        let bundle: Option<KeyPackageBundle> = provider.storage().key_package(&r).unwrap();
        let bundle = bundle.expect("private part survives reopen");
        assert_eq!(bundle.key_package(), &kp);
        assert!(!bundle.init_private_key().is_empty());
    }
    let sk = openmls_basic_credential::SignatureKeyPair::read(
        provider.storage(),
        &id.device_id,
        CIPHERSUITE.signature_algorithm(),
    );
    assert!(sk.is_some(), "signature key stored");
    drop(st);
    assert!(reopened.generate_key_packages(0).is_err());
    let (e, _) = new_core();
    assert!(matches!(e.generate_key_packages(1), Err(CoreError::State(_))));
}

fn safety_number_symmetric() {
    let (a, _) = account("alice", 1);
    let (b, _) = account("bob", 2);
    let (c, _) = account("carol", 3);
    let ka = ident(&a).account_key;
    let kb = ident(&b).account_key;
    let ab = a.safety_number(kb.clone()).unwrap();
    let ba = b.safety_number(ka.clone()).unwrap();
    assert_eq!(ab, ba);
    assert_eq!(ab.len(), 60);
    assert!(ab.bytes().all(|d| d.is_ascii_digit()));
    assert_ne!(ab, c.safety_number(kb).unwrap());
    assert!(a.safety_number(vec![1; 3]).is_err());
}

fn set_account_info_rules() {
    let (c, _) = new_core();
    assert!(c.set_account_info(vec![1; 16], "alice".into()).is_err(), "no account");
    c.create_account().unwrap();
    assert!(c.create_account().is_err(), "only once");
    assert!(c.set_account_info(vec![1; 15], "alice".into()).is_err());
    assert!(c.set_account_info(vec![1; 16], "Alice".into()).is_err());
    assert!(c.set_account_info(vec![1; 16], "al".into()).is_err());
    assert!(!c.set_account_info(vec![1; 16], "alice".into()).unwrap().is_empty());
    assert!(c.set_account_info(vec![1; 16], "alice".into()).unwrap().is_empty(), "idempotent");
    assert!(c.set_account_info(vec![2; 16], "alice".into()).is_err(), "permanent");
}

fn ciphersuite_constant() {
    assert_eq!(mls_ciphersuite(), 0x004D);
}
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}
