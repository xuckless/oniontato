use std::collections::BTreeMap;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use oniontato_protocol::{
    Challenge, Content, DeviceCert, KnownKey, LinkOffered, LinkPayload, Text, VERSIONS, Versions,
    content, context, sign,
};
use openmls::prelude::{OpenMlsCrypto as _, OpenMlsProvider as _};
use prost::Message as _;
use sha2::{Digest as _, Sha256};

use crate::{
    CHUNK_OVERHEAD, Core, Error, FileKey, MemberDevice, PendingCommit, Received, Record,
    RecordMutation, account::LINK_HPKE, group::pad, open_kit, passphrase_open, passphrase_seal,
    quic_offer, safety_number, seal::Sealer, seal_kit, verify_server_hello,
};

const KEY: [u8; 32] = [7; 32];
const ORG: [u8; 16] = [9; 16];
const ROOM: [u8; 16] = [3; 16];
/// Where the app dialled.
const AT: &str = "https://chat.example.com";
/// Where each of the two signatures starts.
const HALVES: [(&str, usize); 2] = [("Ed25519", 0), ("ML-DSA", sign::CLASSICAL_SIGNATURE)];

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn text(body: &str) -> Content {
    Content {
        body: Some(content::Body::Text(Text {
            text: body.into(),
            ..Default::default()
        })),
        ..Default::default()
    }
}

/// The table a client keeps the records in.
#[derive(Clone, Default)]
struct Disk(Records);

type Records = BTreeMap<String, Vec<u8>>;

impl Disk {
    /// Saves what changed and returns the keys touched.
    fn save(&mut self, core: &mut Core) -> Vec<String> {
        let mut touched = Vec::new();
        core.persist(|mutations| {
            for RecordMutation { key, value } in mutations {
                touched.push(key.clone());
                match value {
                    Some(value) => self.0.insert(key, value),
                    None => self.0.remove(&key),
                };
            }
            Ok::<_, Error>(())
        })
        .unwrap();
        touched
    }

    fn open(&self, key: &[u8; 32]) -> crate::Result<Core> {
        let records = self.0.iter().map(|(key, value)| Record {
            key: key.clone(),
            value: value.clone(),
        });
        Core::open(key, records.collect())
    }
}

fn empty() -> Core {
    Core::open(&KEY, vec![]).unwrap()
}

/// A registered account.
fn account(name: &str, user: u8) -> Core {
    let mut core = empty();
    core.create_account(ORG).unwrap();
    core.set_account_info(&[user; 16], name).unwrap();
    core
}

fn listed(core: &Core) -> MemberDevice {
    let me = core.identity().unwrap().unwrap();
    MemberDevice {
        user_id: me.user_id.into(),
        account_key: me.account_key.into(),
        device: Some(DeviceCert {
            cert: core.device_cert_for(&me.device_id).unwrap().into(),
            device_id: me.device_id.into(),
            key: me.device_key.into(),
        }),
        recovery: false,
    }
}

fn device_id(core: &Core) -> Vec<u8> {
    core.identity().unwrap().unwrap().device_id
}

/// `by` makes the group's leaves `wanted`; `joining` give a key package each.
fn commit(by: &mut Core, wanted: &[MemberDevice], joining: &mut [&mut Core]) -> PendingCommit {
    let packages: Vec<_> = joining
        .iter_mut()
        .map(|core| {
            (
                device_id(core),
                core.generate_key_packages(1).unwrap().remove(0),
            )
        })
        .collect();
    by.reconcile(ROOM, wanted, &packages).unwrap().unwrap()
}

/// A group of the given devices, made by the first.
fn group(cores: &mut [&mut Core]) -> Vec<MemberDevice> {
    let list: Vec<_> = cores.iter().map(|core| listed(core)).collect();
    let (first, others) = cores.split_first_mut().unwrap();
    first.create_group(ROOM).unwrap();
    let pending = commit(first, &list, others);
    first.commit_accepted(ROOM).unwrap();
    for other in others {
        other.set_devices(ROOM, &list).unwrap();
        other.join(&pending.welcome, ROOM).unwrap();
    }
    list
}

#[track_caller]
fn reads(from: &mut Core, to: &mut Core, body: &str) {
    let sealed = from.encrypt(ROOM, &text(body)).unwrap();
    let Received::Content {
        device_id: by,
        content,
    } = to.decrypt(ROOM, &sealed).unwrap()
    else {
        panic!("not a message");
    };
    assert_eq!((by, content), (device_id(from), text(body)));
}

#[test]
fn known_answers() {
    // draft-ietf-hpke-pq test vectors, MLKEM768-X25519 (X-Wing): DeriveKeyPair for the linking suite.
    let core = empty();
    let keys = core
        .provider
        .crypto()
        .derive_hpke_keypair(
            LINK_HPKE,
            &hex("c8575d137deab99ac98fb0873048c83c3a1f47ef5b409f609c0ca652f58c83e0"),
        )
        .unwrap();
    assert_eq!(
        keys.private[..],
        hex("b6bfa0299b955e85224df2e468f29eeab377ff3b96d4462b39447a22d32b91be")
    );
    assert_eq!(
        Sha256::digest(&keys.public)[..],
        hex("ad42b3d8669605eb351273b945e2f4bfe62986517b411e606c225d96d4de9099")
    );
}

fn key(seed: u8) -> sign::Keys {
    sign::Keys::from_seed(&[seed; sign::SEED]).unwrap()
}

fn flipped(bytes: &[u8], at: usize) -> Vec<u8> {
    let mut changed = bytes.to_vec();
    changed[at] ^= 1;
    changed
}

/// A server's answer to `Hello`, signed as the protocol says.
fn hello(server: &sign::Keys, nonce: &[u8; 32], tls: &[u8]) -> Challenge {
    let signed_tls = if tls.is_empty() { &[0; 32][..] } else { tls };
    let versions = Versions::signed(VERSIONS, VERSIONS);
    let parts: [&[u8]; 6] = [nonce, &[4; 32], &ORG, signed_tls, &versions, AT.as_bytes()];
    Challenge {
        server_nonce: vec![4; 32].into(),
        server_key: server.public().to_vec().into(),
        org_id: ORG.to_vec().into(),
        tls_cert_sha256: tls.to_vec().into(),
        signature: server.sign(context::SERVER_HELLO, &parts).unwrap().into(),
        min_protocol_version: VERSIONS.min,
        protocol_version: VERSIONS.max,
        ..Default::default()
    }
}

#[test]
fn a_server_hello_must_be_signed_by_the_pinned_key_for_this_very_hello() {
    let [server, impostor] = [1, 2].map(key);
    let pinned = server.id();
    let nonce = [6; 32];
    for tls in [&[][..], &[8; 32]] {
        let answer = hello(&server, &nonce, tls);
        assert_eq!(
            verify_server_hello(&answer, &nonce, &pinned, AT, VERSIONS),
            Ok(3)
        );
    }
    type Change = fn(&mut Challenge);
    let bad: [(&str, Change); 14] = [
        ("server's newest", |c| c.protocol_version = 4),
        ("server's oldest", |c| c.min_protocol_version = 2),
        ("server nonce", |c| c.server_nonce = vec![5; 32].into()),
        ("org", |c| c.org_id = vec![1; 16].into()),
        ("certificate", |c| c.tls_cert_sha256 = vec![1; 32].into()),
        ("certificate left out", |c| {
            c.tls_cert_sha256 = Default::default()
        }),
        ("certificate length", |c| {
            c.tls_cert_sha256 = vec![8; 31].into()
        }),
        ("signature", |c| {
            c.signature = vec![0; sign::SIGNATURE].into()
        }),
        ("signature length", |c| {
            c.signature = vec![0; sign::SIGNATURE - 1].into()
        }),
        ("Ed25519 signature", |c| {
            c.signature = flipped(&c.signature, 0).into()
        }),
        ("ML-DSA signature", |c| {
            c.signature = flipped(&c.signature, sign::CLASSICAL_SIGNATURE).into()
        }),
        ("ML-DSA signature left out", |c| {
            c.signature.truncate(sign::CLASSICAL_SIGNATURE)
        }),
        ("server key", |c| c.server_key = vec![1; 32].into()),
        ("nonce length", |c| c.server_nonce = vec![4; 31].into()),
    ];
    for (name, change) in bad {
        let mut challenge = hello(&server, &nonce, &[8; 32]);
        change(&mut challenge);
        assert!(
            verify_server_hello(&challenge, &nonce, &pinned, AT, VERSIONS).is_err(),
            "{name}"
        );
    }
    let good = hello(&server, &nonce, &[]);
    assert!(
        verify_server_hello(&good, &[0; 32], &pinned, AT, VERSIONS).is_err(),
        "an answer to another hello"
    );
    assert!(
        verify_server_hello(
            &hello(&impostor, &nonce, &[]),
            &nonce,
            &pinned,
            AT,
            VERSIONS
        )
        .is_err(),
        "another server"
    );
    assert!(
        verify_server_hello(&good, &nonce, &pinned, "https://chat.example.net", VERSIONS).is_err(),
        "passed off at another address"
    );
    // What the server signed is what it heard: someone who made the app's newest look older is found out.
    let newer = Versions { min: 3, max: 4 };
    assert!(
        verify_server_hello(&good, &nonce, &pinned, AT, newer).is_err(),
        "the app's versions lowered on the way"
    );
}

#[test]
fn the_device_signs_only_its_own_orgs_challenge() {
    let core = account("alice", 1);
    let nonce = [6; 32];
    let challenge = hello(&key(1), &nonce, &[]);
    let signature = core.sign_challenge(&challenge, &nonce).unwrap();
    let public = core.device_keys().unwrap().public().to_vec();
    let server = sign::id(&challenge.server_key);
    let parts: [&[u8]; 4] = [&server, &ORG, &nonce, &[4; 32]];
    assert!(sign::verify(&public, context::AUTH, &parts, &signature));
    assert_eq!(sign::id(&public)[..], device_id(&core));

    let mut other = challenge.clone();
    other.org_id = vec![1; 16].into();
    assert!(matches!(
        core.sign_challenge(&other, &nonce),
        Err(Error::Crypto(_))
    ));
    assert!(matches!(
        empty().sign_challenge(&challenge, &nonce),
        Err(Error::State(_))
    ));
}

#[test]
fn account_info_is_set_once() {
    let mut core = empty();
    assert!(core.set_account_info(&[1; 16], "alice").is_err());
    core.create_account(ORG).unwrap();
    // A refused registration: the account can be made again.
    core.create_account(ORG).unwrap();
    for (user, name, fine) in [
        (&[1; 15][..], "alice", false),
        (&[1; 16], "Alice", false),
        (&[1; 16], "al", false),
        (&[1; 16], "alice", true),
        (&[1; 16], "alice", true),
        (&[2; 16], "alice", false),
        (&[1; 16], "bob", false),
    ] {
        assert_eq!(
            core.set_account_info(user, name).is_ok(),
            fine,
            "{user:?} {name}"
        );
    }
    assert!(core.create_account(ORG).is_err());
}

#[test]
fn a_saved_core_opens_as_it_was() {
    let mut disk = Disk::default();
    assert!(!empty().has_account());
    assert!(empty().identity().unwrap().is_none());
    let mut core = account("alice", 1);
    assert!(!disk.save(&mut core).is_empty());
    assert!(disk.save(&mut core).is_empty(), "nothing changed since");
    let again = disk.open(&KEY).unwrap();
    assert!(again.has_account());
    assert_eq!(again.identity().unwrap(), core.identity().unwrap());
}

#[test]
fn what_the_store_refused_stays_due() {
    let mut core = account("alice", 1);
    let mut offered = Vec::new();
    let failed = core.persist(|mutations| {
        offered.extend(mutations.into_iter().map(|m| m.key));
        Err(Error::Storage("full disk"))
    });
    assert_eq!(failed, Err(Error::Storage("full disk")));
    assert!(!offered.is_empty());
    let mut disk = Disk::default();
    assert_eq!(disk.save(&mut core), offered);
    assert!(disk.open(&KEY).unwrap().has_account());
}

#[test]
fn damaged_records_are_refused() {
    let mut disk = Disk::default();
    let mut core = account("alice", 1);
    core.generate_key_packages(1).unwrap();
    disk.save(&mut core);
    let sealed = |key: &str, plain: &[u8]| Sealer::new(&KEY).seal(key.as_bytes(), plain).unwrap();
    let mut rows: Vec<(String, Disk)> = Vec::new();
    let mut row = |name: String, damage: &dyn Fn(&mut Records)| {
        let mut bad = disk.clone();
        damage(&mut bad.0);
        rows.push((name, bad));
    };
    for key in disk.0.keys() {
        row(format!("a flipped byte in {key}"), &|records| {
            *records.get_mut(key).unwrap().last_mut().unwrap() ^= 1;
        });
    }
    row("moved to another key".into(), &|records| {
        let value = records.remove("core/account").unwrap();
        records.insert("core/link".into(), value);
    });
    row("cut short".into(), &|records| {
        records.insert("core/account".into(), vec![0; 10]);
    });
    row("the device missing".into(), &|records| {
        records.remove("core/device").unwrap();
    });
    for (key, plain) in [
        ("core/what", &b"x"[..]),
        ("core/account", &[0xff; 7]),
        ("mls/zz", b"x"),
        ("devices/00", b"x"),
    ] {
        row(format!("sealed nonsense in {key}"), &|records| {
            records.insert(key.into(), sealed(key, plain));
        });
    }
    for (name, bad) in rows {
        assert!(matches!(bad.open(&KEY), Err(Error::Storage(_))), "{name}");
    }
    assert!(matches!(disk.open(&[8; 32]), Err(Error::Storage(_))));
    let (key, value) = disk.0.first_key_value().unwrap();
    let twice = [(); 2].map(|()| Record {
        key: key.clone(),
        value: value.clone(),
    });
    assert!(matches!(
        Core::open(&KEY, twice.to_vec()),
        Err(Error::Storage(_))
    ));
}

fn link(core: &mut Core) -> crate::LinkStart {
    core.link_start(
        vec!["https://chat.example.com".into()],
        "home".into(),
        &[1; 32],
        "Laptop".into(),
    )
    .unwrap()
}

fn offer(from: &Core, code: &str, known: Vec<KnownKey>) -> (DeviceCert, LinkOffered) {
    let offer = from.link_approve(code, known).unwrap();
    let offered = LinkOffered {
        link_id: offer.link_id,
        bundle: offer.bundle,
    };
    (offer.device.unwrap(), offered)
}

#[test]
fn linking_carries_the_account_and_the_known_keys() {
    let old = account("alice", 1);
    let me = old.identity().unwrap().unwrap();
    let mut disk = Disk::default();
    let mut new = empty();
    let start = link(&mut new);
    disk.save(&mut new);
    assert!(disk.0.contains_key("core/link"));

    // The new device may restart while it waits.
    let mut new = disk.open(&KEY).unwrap();
    assert!(!new.has_account());
    let read = Core::link_parse(&start.code).unwrap();
    assert_eq!(
        (&read.org[..], &read.device_name[..], &read.device_id[..]),
        ("home", "Laptop", &start.device_id[..])
    );
    // Still small enough for a QR picture, and for a pasted code.
    assert!(start.code.len() <= 2000, "{}", start.code.len());
    let known = vec![KnownKey {
        user_id: vec![2; 16].into(),
        account_id: vec![5; 32].into(),
        verified: true,
        blocked: false,
    }];
    let (device, offered) = offer(&old, &start.code, known.clone());
    assert_eq!(offered.link_id[..], start.link_id);
    // X-Wing's encapsulation: an ML-KEM-768 ciphertext and an X25519 key.
    assert_eq!(offered.bundle.as_ref().unwrap().enc.len(), 1088 + 32);
    assert!(sign::device_cert_valid(
        &me.account_key,
        &ORG,
        &start.device_id,
        &start.device_key,
        &device.cert
    ));
    let (linked, got) = new.link_finish(&offered, ORG).unwrap();
    assert_eq!(got, known);
    assert_eq!(
        (&linked.user_id, &linked.username, &linked.account_key),
        (&me.user_id, &me.username, &me.account_key)
    );
    assert_eq!(linked.device_id, start.device_id);
    assert!(new.link_finish(&offered, ORG).is_err(), "used once");
    disk.save(&mut new);
    assert!(
        !disk.0.contains_key("core/link"),
        "its one-time key is gone"
    );
    assert_eq!(disk.open(&KEY).unwrap().identity().unwrap(), Some(linked));
}

#[test]
fn a_link_offer_opens_only_for_the_link_it_answers() {
    let old = account("alice", 1);
    let (mut new, mut other) = (empty(), empty());
    let (start, wrong) = (link(&mut new), link(&mut other));
    let (_, good) = offer(&old, &start.code, vec![]);
    let flipped = |bytes: &[u8]| {
        let mut bytes = bytes.to_vec();
        bytes[0] ^= 1;
        bytes.into()
    };
    let changed = |change: &dyn Fn(&mut LinkOffered)| {
        let mut bad = good.clone();
        change(&mut bad);
        bad
    };
    let (_, mut elsewhere) = offer(&old, &wrong.code, vec![]);
    elsewhere.link_id = good.link_id.clone();
    for (name, bad) in [
        (
            "ciphertext",
            changed(&|o| {
                let bundle = o.bundle.as_mut().unwrap();
                bundle.ciphertext = flipped(&bundle.ciphertext);
            }),
        ),
        (
            "encapsulated key",
            changed(&|o| {
                let bundle = o.bundle.as_mut().unwrap();
                bundle.enc = flipped(&bundle.enc);
            }),
        ),
        ("link id", changed(&|o| o.link_id = vec![0; 16].into())),
        ("no bundle", changed(&|o| o.bundle = None)),
        ("sealed to another device", elsewhere),
    ] {
        assert!(new.link_finish(&bad, ORG).is_err(), "{name}");
    }
    assert!(new.link_finish(&good, [1; 16]).is_err(), "another org");
    new.link_finish(&good, ORG).unwrap();

    let started = account("bob", 2).link_start(vec![], "home".into(), &[1; 32], "x".into());
    assert!(started.is_err(), "a device with an account links nowhere");
    let mut unregistered = empty();
    unregistered.create_account(ORG).unwrap();
    assert!(matches!(
        unregistered.link_approve(&wrong.code, vec![]),
        Err(Error::State(_))
    ));
    assert!(new.link_approve(&start.code, vec![]).is_err(), "itself");
}

#[test]
fn link_codes_are_checked_and_cancelled_links_forgotten() {
    let mut core = empty();
    let mut disk = Disk::default();
    link(&mut core);
    disk.save(&mut core);
    core.link_cancel().unwrap();
    core.link_cancel().unwrap();
    disk.save(&mut core);
    assert_eq!(disk.0.len(), 0);

    let good = LinkPayload {
        link_id: vec![1; 16].into(),
        hpke_key: vec![2; 1216].into(),
        server_key: vec![3; 32].into(),
        device_id: device_id(&account("alice", 1)).into(),
        ..Default::default()
    };
    let code = |change: fn(&mut LinkPayload)| {
        let mut payload = good.clone();
        change(&mut payload);
        format!(
            "oniontato-link:{}",
            URL_SAFE_NO_PAD.encode(payload.encode_to_vec())
        )
    };
    assert!(Core::link_parse(&code(|_| {})).is_ok());
    for bad in [
        String::new(),
        "hello".into(),
        "oniontato-link:".into(),
        "oniontato-link:!!!".into(),
        "oniontato-link:AAAA".into(),
        format!("oniontato-link:{}", "A".repeat(5000)),
        code(|p| p.link_id = vec![1; 15].into()),
        code(|p| p.hpke_key = vec![2; 1215].into()),
        // An X25519 key alone is not taken.
        code(|p| p.hpke_key = vec![2; 32].into()),
        code(|p| p.server_key = vec![3; 31].into()),
        code(|p| p.device_id = vec![1; 33].into()),
    ] {
        assert!(Core::link_parse(&bad).is_err(), "{bad}");
    }
}

#[test]
fn a_recovery_kit_brings_the_account_to_a_new_device() {
    let old = account("ann", 1);
    let entry = old.kit_account(
        vec![1; 32],
        "home".into(),
        "Home".into(),
        vec![AT.into()],
        vec![],
        vec![7; 4],
    );
    let (code, file) = seal_kit(vec![entry.unwrap()]).unwrap();
    let kit = open_kit(&file, &code).unwrap();
    assert_eq!(
        (kit[0].org_id.as_slice(), kit[0].username.as_str()),
        (&ORG[..], "ann")
    );
    assert_eq!(kit[0].directory, [7; 4]);

    let mut new = empty();
    let identity = new.restore(&kit[0]).unwrap();
    let before = old.identity().unwrap().unwrap();
    assert_eq!(identity.account_key, before.account_key);
    assert_ne!(identity.device_id, before.device_id);
    assert!(new.restore(&kit[0]).is_ok(), "not registered yet");

    let server = key(5);
    let challenge = hello(&server, &[1; 32], &[0; 32]);
    let sent = new.recovery(&challenge, &[1; 32], true).unwrap();
    let cert = sent.device.unwrap();
    let server_id = server.id();
    let parts = sign::recovery_parts(
        &server_id,
        &ORG,
        &[1; 32],
        &challenge.server_nonce,
        &cert.device_id,
        true,
    );
    assert!(sign::verify(
        &sent.account_key,
        context::RECOVERY,
        &parts,
        &sent.proof
    ));
    assert!(sign::device_cert_valid(
        &sent.account_key,
        &ORG,
        &cert.device_id,
        &cert.key,
        &cert.cert
    ));
    new.set_account_info(&[1; 16], "ann").unwrap();
    assert!(new.restore(&kit[0]).is_err(), "it has an account now");
}

#[test]
fn safety_numbers_are_the_same_on_both_sides() {
    let [a, b, c] = [("alice", 1), ("bob", 2), ("carol", 3)].map(|(name, id)| account(name, id));
    let key = |core: &Core| sign::id(&core.identity().unwrap().unwrap().account_key);
    let ab = a.safety_number(&key(&b)).unwrap();
    assert_eq!(ab, b.safety_number(&key(&a)).unwrap());
    assert_eq!(ab, safety_number(&key(&a), &key(&b)).unwrap());
    assert_eq!(ab.len(), 60);
    assert!(ab.bytes().all(|digit| digit.is_ascii_digit()));
    assert_ne!(ab, c.safety_number(&key(&b)).unwrap());
    assert!(a.safety_number(&[1; 3]).is_err());
}

#[test]
fn key_packages_need_an_account_and_a_sensible_count() {
    let mut core = account("alice", 1);
    assert_eq!(core.generate_key_packages(3).unwrap().len(), 3);
    for count in [0, 101] {
        assert!(core.generate_key_packages(count).is_err(), "{count}");
    }
    assert!(matches!(
        empty().generate_key_packages(1),
        Err(Error::State(_))
    ));
}

#[test]
fn a_group_survives_restarts_and_follows_its_members() {
    let (mut a, mut b, mut c) = (account("alice", 1), account("bob", 2), account("carol", 3));
    let mut disk = Disk::default();
    let mut list = group(&mut [&mut a, &mut b]);
    reads(&mut a, &mut b, "one");
    disk.save(&mut b);
    let mut b = disk.open(&KEY).unwrap();
    reads(&mut a, &mut b, "after a restart");
    reads(&mut b, &mut a, "and back");
    assert!(
        a.reconcile(ROOM, &list, &[]).unwrap().is_none(),
        "nothing to do"
    );

    // Carol joins; Bob hears of it by the commit.
    list.push(listed(&c));
    assert_eq!(a.missing_devices(ROOM, &list).unwrap(), [device_id(&c)]);
    let pending = commit(&mut a, &list, &mut [&mut c]);
    assert_eq!(pending.welcome_device_ids, [device_id(&c)]);
    a.commit_accepted(ROOM).unwrap();
    assert!(matches!(
        b.decrypt(ROOM, &pending.commit),
        Err(Error::Unlisted)
    ));
    b.set_devices(ROOM, &list).unwrap();
    assert!(matches!(
        b.decrypt(ROOM, &pending.commit),
        Ok(Received::Commit { removed: false, .. })
    ));
    assert!(matches!(
        c.join(&pending.welcome, ROOM),
        Err(Error::Unlisted)
    ));
    c.set_devices(ROOM, &list).unwrap();
    assert!(
        c.join(&pending.welcome, [4; 16]).is_err(),
        "another conversation"
    );
    c.join(&pending.welcome, ROOM).unwrap();
    reads(&mut c, &mut b, "three");

    // Bob is taken out: his group is gone and he reads nothing more.
    list.remove(1);
    let pending = commit(&mut a, &list, &mut []);
    assert!(pending.welcome.is_empty());
    a.commit_accepted(ROOM).unwrap();
    assert!(matches!(
        b.decrypt(ROOM, &pending.commit),
        Ok(Received::Commit { removed: true, .. })
    ));
    assert_eq!(b.epoch(ROOM), None);
    c.decrypt(ROOM, &pending.commit).unwrap();
    let sealed = a.encrypt(ROOM, &text("without bob")).unwrap();
    assert!(b.decrypt(ROOM, &sealed).is_err());
    assert!(c.decrypt(ROOM, &sealed).is_ok());
    assert!(c.decrypt(ROOM, &sealed).is_err(), "a message opens once");
}

#[test]
fn a_refused_commit_leaves_the_group_as_it_was() {
    let (mut a, mut b, mut c) = (account("alice", 1), account("bob", 2), account("carol", 3));
    let mut list = group(&mut [&mut a, &mut b]);
    let epoch = a.epoch(ROOM);
    list.push(listed(&c));
    let lost = commit(&mut a, &list, &mut [&mut c]);
    a.commit_refused(ROOM).unwrap();
    assert_eq!(a.epoch(ROOM), epoch);
    reads(&mut a, &mut b, "still here");
    // Bob's commit won, and Alice applies it.
    let won = commit(&mut b, &list, &mut [&mut c]);
    assert_eq!((lost.epoch, Some(won.epoch)), (won.epoch, epoch));
    b.commit_accepted(ROOM).unwrap();
    a.decrypt(ROOM, &won.commit).unwrap();
    reads(&mut a, &mut b, "same epoch");

    // A group the server never had is dropped, to wait for a welcome.
    let mut alone = account("dave", 4);
    alone.create_group(ROOM).unwrap();
    let list = [listed(&alone)];
    commit(&mut alone, &list, &mut []);
    alone.commit_refused(ROOM).unwrap();
    assert_eq!(alone.epoch(ROOM), None);
}

#[test]
fn only_certified_devices_with_their_own_key_packages_get_in() {
    let (mut a, mut b, mut ghost) = (account("alice", 1), account("bob", 2), account("ghost", 9));
    let mut list = group(&mut [&mut a, &mut b]);
    let bob = list[1].clone();
    // The ghost's device under Bob's account key, with the ghost's own cert.
    let mut forged = listed(&ghost);
    (forged.user_id, forged.account_key) = (bob.user_id.clone(), bob.account_key.clone());
    let mut uncertified = bob;
    uncertified.device = None;
    let broken = HALVES.map(|(name, at)| {
        let mut entry = list[1].clone();
        let device = entry.device.as_mut().unwrap();
        device.cert = flipped(&device.cert, at).into();
        entry.user_id = vec![8; 16].into();
        (name, entry)
    });
    let rows = [("forged", forged), ("no cert", uncertified)];
    for (name, entry) in rows.into_iter().chain(broken) {
        let wanted = [list.clone(), vec![entry]].concat();
        assert!(
            matches!(a.set_devices(ROOM, &wanted), Err(Error::Crypto(_))),
            "{name}"
        );
        assert!(a.reconcile(ROOM, &wanted, &[]).is_err(), "{name}");
    }
    // Listed properly, but the server hands out someone else's key package for it.
    let mut c = account("carol", 3);
    list.push(listed(&c));
    let swapped = ghost.generate_key_packages(1).unwrap().remove(0);
    for package in [swapped, vec![1, 2, 3]] {
        assert!(matches!(
            a.reconcile(ROOM, &list, &[(device_id(&c), package)]),
            Err(Error::Crypto(_))
        ));
    }
    // Without a package she stays out for now.
    assert!(a.reconcile(ROOM, &list, &[]).unwrap().is_none());
    commit(&mut a, &list, &mut [&mut c]);
}

#[test]
fn late_messages_open_for_five_epochs() {
    let (mut a, mut b) = (account("alice", 1), account("bob", 2));
    let both = group(&mut [&mut a, &mut b]);
    let late: Vec<_> = (0..7)
        .map(|n| {
            let sealed = b.encrypt(ROOM, &text(&n.to_string())).unwrap();
            // Each round someone comes or goes, which is an epoch.
            let mut guest = account("guest", 10 + n);
            let (wanted, mut joining) = match n % 2 {
                0 => (
                    [both.clone(), vec![listed(&guest)]].concat(),
                    vec![&mut guest],
                ),
                _ => (both.clone(), vec![]),
            };
            let pending = commit(&mut a, &wanted, &mut joining);
            a.commit_accepted(ROOM).unwrap();
            b.set_devices(ROOM, &wanted).unwrap();
            b.decrypt(ROOM, &pending.commit).unwrap();
            sealed
        })
        .collect();
    let opened: Vec<bool> = late
        .iter()
        .map(|sealed| a.decrypt(ROOM, sealed).is_ok())
        .collect();
    assert_eq!(opened, [false, false, true, true, true, true, true]);
}

#[test]
fn encoded_sizes_are_fixed_steps() {
    for (length, step) in [
        (0, 256),
        (1, 256),
        (200, 256),
        (256, 1024),
        (1000, 1024),
        (1024, 4096),
        (5000, 16384),
        (16384, 32768),
        (40000, 49152),
    ] {
        let content = text(&"x".repeat(length));
        let padded = pad(&content);
        assert_eq!(padded.len(), step, "{length}");
        let mut read = Content::decode(padded.as_slice()).unwrap();
        read.padding = Default::default();
        assert_eq!(read, content);
    }
    // Every size near a step lands on one, whatever the length of the length.
    for length in 0..1100 {
        let size = pad(&text(&"x".repeat(length))).len();
        assert!([256, 1024, 4096].contains(&size), "{length}: {size}");
    }
}

#[test]
fn the_org_can_turn_padding_off() {
    let (mut a, mut b) = (account("alice", 1), account("bob", 2));
    group(&mut [&mut a, &mut b]);
    let mut sizes = |on: bool| {
        a.set_padding(on);
        ["a", "a longer message"].map(|body| a.encrypt(ROOM, &text(body)).unwrap().len())
    };
    let ([short, long], [bare, more]) = (sizes(true), sizes(false));
    assert_eq!(short, long);
    assert!(bare < more && more < short);
    reads(&mut a, &mut b, "still read");
}

#[test]
fn file_chunks_open_only_in_their_place() {
    let key = FileKey::new().unwrap();
    let sealed: Vec<_> = (0..3)
        .map(|n| key.seal(n, 3, &[n as u8; 50]).unwrap())
        .collect();
    assert_eq!(sealed[0].len(), 50 + CHUNK_OVERHEAD);
    let again = FileKey::from_slice(key.as_bytes()).unwrap();
    for (n, chunk) in (0..).zip(&sealed) {
        assert_eq!(again.open(n, 3, chunk).unwrap()[..], [n as u8; 50]);
    }
    for (name, index, count, from) in [
        ("moved", 0, 3, 1),
        ("the last one dropped", 1, 2, 1),
        ("the end cut off", 0, 1, 0),
        ("more claimed", 2, 4, 2),
        ("past the end", 3, 3, 2),
    ] {
        assert!(key.open(index, count, &sealed[from]).is_err(), "{name}");
    }
    assert!(key.open(0, 3, &sealed[0][..20]).is_err());
    assert!(FileKey::new().unwrap().open(0, 3, &sealed[0]).is_err());
    assert!(FileKey::from_slice(&[1; 31]).is_err());
    assert!(key.seal(0, 0, b"").is_err());
}

#[test]
fn call_signals_are_bound_to_the_call_and_both_ends() {
    let (mut a, mut b, mut c) = (account("alice", 1), account("bob", 2), account("carol", 3));
    let mut list = group(&mut [&mut a, &mut b]);
    let [from, to, other] = [&a, &b, &c].map(device_id);
    let signal = b"signal";
    let key = a.call_key(ROOM, [1; 16]).unwrap();
    let sealed = key.seal(&from, &to, signal).unwrap();
    let key = b.call_key(ROOM, [1; 16]).unwrap();
    assert_eq!(key.open(&from, &to, &sealed).unwrap().as_slice(), signal);
    let another_call = b.call_key(ROOM, [2; 16]).unwrap();
    list.push(listed(&c));
    let pending = commit(&mut a, &list, &mut [&mut c]);
    b.set_devices(ROOM, &list).unwrap();
    b.decrypt(ROOM, &pending.commit).unwrap();
    let another_epoch = b.call_key(ROOM, [1; 16]).unwrap();
    for (name, key, from, to) in [
        ("turned round", &key, &to, &from),
        ("another sender", &key, &other, &to),
        ("another receiver", &key, &from, &other),
        ("another call", &another_call, &from, &to),
        ("another epoch", &another_epoch, &from, &to),
    ] {
        assert!(key.open(from, to, &sealed).is_err(), "{name}");
    }
    assert!(c.call_key(ROOM, [1; 16]).is_err(), "not in the group");
}

#[test]
fn a_call_signal_needs_both_of_the_senders_signatures() {
    let (mut a, mut b, c) = (account("alice", 1), account("bob", 2), account("carol", 3));
    group(&mut [&mut a, &mut b]);
    let ids = [&a, &b].map(device_id);
    let outsider = device_id(&c);
    // In both directions.
    for (sender, receiver, from, to) in [(&a, &b, &ids[0], &ids[1]), (&b, &a, &ids[1], &ids[0])] {
        let route = crate::CallRoute {
            conversation: ROOM,
            call: [1; 16],
            epoch: 1,
            from,
            to,
        };
        let good = sender.sign_call_signal(&route, b"offer").unwrap();
        receiver.verify_call_signal(&route, &good).unwrap();
        let mut bad: Vec<_> = HALVES
            .map(|(name, at)| {
                let mut signal = good.clone();
                signal.signature = flipped(&signal.signature, at).into();
                (name, signal)
            })
            .into();
        let mut cut = good.clone();
        cut.signature.truncate(sign::CLASSICAL_SIGNATURE);
        let mut content = good.clone();
        content.content = b"other".to_vec().into();
        let mut unkeyed = good.clone();
        unkeyed.device_key.clear();
        // The sender's Ed25519 half, as the group has it, beside another ML-DSA key and that key's signature.
        let mut mixed = good.clone();
        mixed.device_key = [
            &good.device_key[..sign::CLASSICAL_PUBLIC],
            &key(7).public()[sign::CLASSICAL_PUBLIC..],
        ]
        .concat()
        .into();
        bad.extend([
            ("ML-DSA left out", cut),
            ("other content", content),
            ("no key", unkeyed),
            ("another ML-DSA key", mixed),
        ]);
        for (name, signal) in bad {
            assert!(
                receiver.verify_call_signal(&route, &signal).is_err(),
                "{name}"
            );
        }
        let stranger = crate::CallRoute {
            from: &outsider,
            ..route
        };
        let theirs = c.sign_call_signal(&stranger, b"offer").unwrap();
        assert!(receiver.verify_call_signal(&stranger, &theirs).is_err());
    }
}

#[test]
fn what_a_passphrase_sealed_opens_with_it_alone() {
    const HEAD: &[u8] = b"oniontato-test\n\x01";
    let file = passphrase_seal(b"correct horse", HEAD, b"a signing key").unwrap();
    assert!(file.starts_with(HEAD));
    let opened = passphrase_open(b"correct horse", HEAD, &file).unwrap();
    assert_eq!(opened[..], *b"a signing key");
    let changed = |at: usize| {
        let mut bad = file.clone();
        bad[at] ^= 1;
        bad
    };
    for (name, passphrase, head, file) in [
        (
            "another passphrase",
            &b"wrong horse"[..],
            HEAD,
            file.clone(),
        ),
        ("no passphrase", b"", HEAD, file.clone()),
        (
            "another head",
            b"correct horse",
            b"oniontato-test\n\x02",
            file.clone(),
        ),
        (
            "less of the head",
            b"correct horse",
            &HEAD[..4],
            file.clone(),
        ),
        ("salt changed", b"correct horse", HEAD, changed(HEAD.len())),
        (
            "body changed",
            b"correct horse",
            HEAD,
            changed(file.len() - 1),
        ),
        ("nothing", b"correct horse", HEAD, vec![]),
        ("only the head", b"correct horse", HEAD, HEAD.to_vec()),
        (
            "cut in the salt",
            b"correct horse",
            HEAD,
            file[..HEAD.len() + 7].to_vec(),
        ),
        (
            "cut in the nonce",
            b"correct horse",
            HEAD,
            file[..HEAD.len() + 20].to_vec(),
        ),
    ] {
        assert!(passphrase_open(passphrase, head, &file).is_err(), "{name}");
    }
    assert!(passphrase_seal(b"", HEAD, b"a signing key").is_err());
}

#[test]
fn a_quic_offer_holds_only_as_signed_for_this_greeting() {
    let server = key(1);
    let nonce = [6; 32];
    let mut good = hello(&server, &nonce, &[8; 32]);
    let parts: [&[u8]; 5] = [
        &nonce,
        &[4; 32],
        &ORG,
        &8443_u32.to_be_bytes(),
        AT.as_bytes(),
    ];
    good.quic_port = 8443;
    good.quic_signature = server.sign(context::QUIC_OFFER, &parts).unwrap().into();
    assert_eq!(quic_offer(&good, &nonce, AT), Some(8443));
    assert_eq!(quic_offer(&good, &[0; 32], AT), None, "another greeting");
    assert_eq!(quic_offer(&good, &nonce, "https://chat.example.net"), None);
    type Change = fn(&mut Challenge);
    let bad: [(&str, Change); 7] = [
        ("another port", |c| c.quic_port = 443),
        ("no port", |c| c.quic_port = 0),
        ("a port past the last", |c| c.quic_port = 65536 + 8443),
        ("server nonce", |c| c.server_nonce = vec![5; 32].into()),
        ("org", |c| c.org_id = vec![1; 16].into()),
        ("no signature", |c| c.quic_signature.clear()),
        ("another signature", |c| {
            c.quic_signature = c.signature.clone()
        }),
    ];
    for (name, change) in bad {
        let mut spoiled = good.clone();
        change(&mut spoiled);
        assert_eq!(quic_offer(&spoiled, &nonce, AT), None, "{name}");
    }
}
