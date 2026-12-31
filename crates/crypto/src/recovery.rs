//! The recovery kit: what brings a person's accounts back on a new device, sealed with a code only they have.
//!
//! The file is `MAGIC || version || salt(16) || nonce(24) || ciphertext`, XChaCha20-Poly1305 with everything before the
//! nonce as associated data. The key is Argon2id over the code's 16 bytes. The plaintext is the length (u32, big
//! endian), a protobuf `Kit`, and zeros up to a multiple of [`PADDED`], so the size doesn't tell what is inside.

use std::fmt;

use argon2::{Algorithm, Argon2, Params, Version};
use oniontato_protocol::{KnownKey, sign};
use prost::Message;
use zeroize::{Zeroize, Zeroizing};

use crate::{random, seal::Sealer};

const MAGIC: &[u8] = b"oniontato-kit\n";
const VERSION: u8 = 1;
const SALT: usize = 16;
const NONCE: usize = 24;
/// Plaintexts are a multiple of this.
const PADDED: usize = 4096;
/// The largest file that is read.
pub const KIT_MOST: usize = 1 << 20;
/// Argon2id as RFC 9106 recommends where memory is scarce: 64 MiB, 3 passes, 4 lanes. They belong to the format
/// version and are never taken from the file, which could ask for too little or far too much.
const MEMORY_KIB: u32 = 64 * 1024;
const PASSES: u32 = 3;
const LANES: u32 = 4;

/// The code is 128 random bits as Crockford base32, then two check characters: a Reed-Solomon code over GF(32), which
/// notices any one or two wrong characters.
const CODE_BYTES: usize = 16;
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const DATA: usize = 26;
const SYMBOLS: usize = DATA + 2;

/// One account as the kit keeps it. No messages, device keys, session tokens or storage key.
#[derive(Clone, PartialEq, Message)]
#[prost(skip_debug)]
pub struct KitAccount {
    #[prost(bytes = "vec", tag = "1")]
    pub(crate) seed: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub server_id: Vec<u8>,
    #[prost(bytes = "vec", tag = "3")]
    pub org_id: Vec<u8>,
    /// The org's slug.
    #[prost(string, tag = "4")]
    pub org: String,
    #[prost(string, tag = "5")]
    pub org_name: String,
    #[prost(string, repeated, tag = "6")]
    pub addresses: Vec<String>,
    #[prost(string, tag = "7")]
    pub username: String,
    /// Whom the person compared safety numbers with, so that a changed key is still noticed.
    #[prost(message, repeated, tag = "8")]
    pub verified: Vec<KnownKey>,
    /// The encoded `Directory`: where to look when no address answers. Empty until servers have one.
    #[prost(bytes = "vec", tag = "9")]
    pub directory: Vec<u8>,
}

/// Never the key.
impl fmt::Debug for KitAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KitAccount")
            .field("org", &self.org)
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

impl Drop for KitAccount {
    fn drop(&mut self) {
        self.seed.zeroize();
    }
}

impl KitAccount {
    fn whole(&self) -> bool {
        self.seed.len() == sign::SEED
            && self.server_id.len() == 32
            && self.org_id.len() == 16
            && !self.addresses.is_empty()
    }
}

/// Fields a later app adds are skipped by this one; a change it must not skip takes another [`VERSION`].
#[derive(Clone, PartialEq, Message)]
#[prost(skip_debug)]
struct Kit {
    #[prost(message, repeated, tag = "1")]
    accounts: Vec<KitAccount>,
}

/// Why a kit did not open, in words for the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KitError {
    #[error("That is not a recovery kit.")]
    NotAKit,
    #[error("This kit was made by a newer Oniontato. Update the app.")]
    Newer,
    #[error("That code has a typing mistake. Check each group of it.")]
    Code,
    #[error("The code does not open this file: it belongs to another kit, or the file is damaged.")]
    Closed,
}

fn times_two(x: u8) -> u8 {
    let shifted = x << 1;
    shifted ^ ((shifted >> 5) * 0b10_0101)
}

/// Both are zero for a code as it was made.
fn syndromes(symbols: &[u8]) -> (u8, u8) {
    symbols.iter().fold((0, 0), |(sum, weighted), &c| {
        (sum ^ c, times_two(weighted) ^ c)
    })
}

fn symbols_of(secret: &[u8; CODE_BYTES]) -> Zeroizing<Vec<u8>> {
    let value = u128::from_be_bytes(*secret);
    let mut symbols = Zeroizing::new(Vec::with_capacity(SYMBOLS));
    symbols.extend((0..DATA - 1).map(|i| (value >> (123 - 5 * i)) as u8 & 31));
    // 26 characters hold 130 bits: the last one has the last three, then two zeros.
    symbols.push((value << 2) as u8 & 31);
    let (sum, weighted) = syndromes(&symbols);
    // The two check characters p and q make both syndromes zero: q = sum + p, and p * 3 = weighted * 4 + sum.
    let target = times_two(times_two(weighted)) ^ sum;
    let p = (0..32).find(|&p| times_two(p) ^ p == target).unwrap_or(0);
    symbols.extend([p, sum ^ p]);
    symbols
}

/// The code as it is shown: groups of four.
fn show(secret: &[u8; CODE_BYTES]) -> Zeroizing<String> {
    let mut code = Zeroizing::new(String::with_capacity(2 * SYMBOLS));
    for (at, &symbol) in symbols_of(secret).iter().enumerate() {
        if at > 0 && at % 4 == 0 {
            code.push('-');
        }
        code.push(char::from(ALPHABET[usize::from(symbol)]));
    }
    code
}

/// The characters of a typed code as they are meant: any case, no spaces or dashes, the letters that look like digits
/// taken for them.
fn typed(code: &str) -> Zeroizing<Vec<u8>> {
    let mut read = Zeroizing::new(Vec::with_capacity(code.len()));
    read.extend(
        code.bytes()
            .filter(|b| !b.is_ascii_whitespace() && *b != b'-')
            .map(|b| match b.to_ascii_uppercase() {
                b'O' => b'0',
                b'I' | b'L' => b'1',
                other => other,
            }),
    );
    read
}

/// What a typed code stands for; None: mistyped.
fn read(code: &str) -> Option<Zeroizing<[u8; CODE_BYTES]>> {
    let mut symbols = typed(code);
    for c in symbols.iter_mut() {
        *c = ALPHABET.iter().position(|a| a == c)? as u8;
    }
    if symbols.len() != SYMBOLS || syndromes(&symbols) != (0, 0) || symbols[DATA - 1] & 3 != 0 {
        return None;
    }
    let head = symbols[..DATA - 1]
        .iter()
        .fold(0u128, |value, &s| value << 5 | u128::from(s));
    let value = head << 3 | u128::from(symbols[DATA - 1] >> 2);
    Some(Zeroizing::new(value.to_be_bytes()))
}

fn sealer(secret: &[u8; CODE_BYTES], salt: &[u8]) -> crate::Result<Sealer> {
    let failed = |_| crate::Error::Crypto("the key from the code");
    let params = Params::new(MEMORY_KIB, PASSES, LANES, Some(32)).map_err(failed)?;
    let mut key = Zeroizing::new([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(secret, salt, &mut key[..])
        .map_err(failed)?;
    Ok(Sealer::new(&key))
}

fn seal_plain(
    plain: &[u8],
    secret: &[u8; CODE_BYTES],
    salt: [u8; SALT],
    nonce: [u8; NONCE],
) -> crate::Result<Vec<u8>> {
    let head = [MAGIC, &[VERSION], &salt].concat();
    let sealed = sealer(secret, &salt)?.seal_at(nonce, &head, plain)?;
    Ok([head, sealed].concat())
}

/// The length, the protobuf and the zeros.
fn padded(kit: &[u8]) -> Zeroizing<Vec<u8>> {
    let size = (4 + kit.len()).next_multiple_of(PADDED);
    let mut plain = Zeroizing::new(Vec::with_capacity(size));
    // Far above `KIT_MOST`, which is checked before.
    plain.extend_from_slice(&(kit.len() as u32).to_be_bytes());
    plain.extend_from_slice(kit);
    plain.resize(size, 0);
    plain
}

fn encoded(accounts: Vec<KitAccount>) -> crate::Result<Zeroizing<Vec<u8>>> {
    let kit = Kit { accounts };
    // Room for the padding, the head and the tag.
    if kit.encoded_len() > KIT_MOST - 2 * PADDED {
        return Err(crate::Error::InvalidInput("too much for one kit"));
    }
    Ok(Zeroizing::new(kit.encode_to_vec()))
}

/// Whether `typed` is the group at `index` of this code, as it is read: how the app checks that it was written down.
pub fn code_group_is(code: &str, index: usize, group: &str) -> bool {
    code.split('-')
        .nth(index)
        .is_some_and(|shown| typed(shown)[..] == typed(group)[..])
}

/// A new kit: the code to write down, and the file. The code is kept nowhere.
pub fn seal_kit(accounts: Vec<KitAccount>) -> crate::Result<(Zeroizing<String>, Vec<u8>)> {
    let secret = Zeroizing::new(random::<CODE_BYTES>()?);
    let plain = padded(&encoded(accounts)?);
    let file = seal_plain(&plain, &secret, random()?, random()?)?;
    Ok((show(&secret), file))
}

/// The accounts in a kit, at least one, each whole.
pub fn open_kit(file: &[u8], code: &str) -> Result<Vec<KitAccount>, KitError> {
    if file.len() > KIT_MOST {
        return Err(KitError::NotAKit);
    }
    let (&version, rest) = file
        .strip_prefix(MAGIC)
        .and_then(<[u8]>::split_first)
        .ok_or(KitError::NotAKit)?;
    match version {
        VERSION => {}
        0 => return Err(KitError::NotAKit),
        _ => return Err(KitError::Newer),
    }
    let (salt, sealed) = rest.split_at_checked(SALT).ok_or(KitError::NotAKit)?;
    if sealed.is_empty() {
        return Err(KitError::NotAKit);
    }
    let secret = read(code).ok_or(KitError::Code)?;
    let head = &file[..MAGIC.len() + 1 + SALT];
    let plain = sealer(&secret, salt)
        .and_then(|sealer| sealer.open(head, sealed))
        .map_err(|_| KitError::Closed)?;
    plain
        .split_first_chunk()
        .and_then(|(length, rest)| rest.get(..u32::from_be_bytes(*length) as usize))
        .and_then(|bytes| Kit::decode(bytes).ok())
        .map(|kit| kit.accounts)
        .filter(|accounts| !accounts.is_empty() && accounts.iter().all(KitAccount::whole))
        .ok_or(KitError::NotAKit)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: [u8; CODE_BYTES] = *b"0123456789abcdef";

    fn account(org: &str) -> KitAccount {
        KitAccount {
            seed: vec![7; sign::SEED],
            server_id: vec![1; 32],
            org_id: vec![2; 16],
            org: org.to_owned(),
            org_name: "Home".to_owned(),
            addresses: vec!["https://home.example.org".to_owned()],
            username: "ann".to_owned(),
            verified: vec![KnownKey {
                user_id: vec![3; 16].into(),
                account_id: vec![4; 32].into(),
                verified: true,
                blocked: false,
            }],
            directory: vec![],
        }
    }

    fn sealed(accounts: Vec<KitAccount>) -> Vec<u8> {
        let plain = padded(&encoded(accounts).unwrap());
        seal_plain(&plain, &SECRET, [5; SALT], [6; NONCE]).unwrap()
    }

    #[test]
    fn what_does_not_open() {
        let (file, code) = (sealed(vec![account("home")]), show(&SECRET));
        let changed = |at: usize| {
            let mut bad = file.clone();
            bad[at] ^= 1;
            bad
        };
        let version = MAGIC.len();
        let numbered = |number: u8| {
            let mut other = file.clone();
            other[version] = number;
            other
        };
        let mut typo = code.to_string();
        typo.replace_range(..1, "Z");
        let other = show(&[9; CODE_BYTES]);
        let long = format!("{}-0000", *code);
        for (name, file, code, why) in [
            ("nothing", vec![], &code[..], KitError::NotAKit),
            ("some other file", vec![9; 5000], &code, KitError::NotAKit),
            (
                "only the start",
                file[..=version].to_vec(),
                &code,
                KitError::NotAKit,
            ),
            (
                "cut short",
                file[..file.len() - 1].to_vec(),
                &code,
                KitError::Closed,
            ),
            (
                "too long",
                [&file[..], &[0]].concat(),
                &code,
                KitError::Closed,
            ),
            (
                "far too long",
                vec![0; KIT_MOST + 1],
                &code,
                KitError::NotAKit,
            ),
            (
                "the next format",
                numbered(VERSION + 1),
                &code,
                KitError::Newer,
            ),
            ("a far later one", numbered(255), &code, KitError::Newer),
            ("no format", numbered(0), &code, KitError::NotAKit),
            (
                "salt changed",
                changed(version + 1),
                &code,
                KitError::Closed,
            ),
            (
                "nonce changed",
                changed(version + 1 + SALT),
                &code,
                KitError::Closed,
            ),
            (
                "body changed",
                changed(file.len() / 2),
                &code,
                KitError::Closed,
            ),
            (
                "tag changed",
                changed(file.len() - 1),
                &code,
                KitError::Closed,
            ),
            ("another code", file.clone(), &other, KitError::Closed),
            ("a typo", file.clone(), &typo, KitError::Code),
            ("no code", file.clone(), "", KitError::Code),
            ("half a code", file.clone(), &code[..17], KitError::Code),
            ("a group too many", file.clone(), &long, KitError::Code),
        ] {
            assert_eq!(open_kit(&file, code).err(), Some(why), "{name}");
        }
    }

    /// What opens but isn't a whole account was not made by this app.
    #[test]
    fn what_a_kit_may_not_hold() {
        type Spoil = fn(&mut Vec<KitAccount>);
        let rows: [(&str, Spoil); 5] = [
            ("no account", |a| a.clear()),
            ("a short key", |a| a[0].seed.truncate(32)),
            ("no server", |a| a[0].server_id.clear()),
            ("no org", |a| a[0].org_id.clear()),
            ("no address", |a| a[0].addresses.clear()),
        ];
        for (name, spoil) in rows {
            let mut bad = vec![account("home")];
            spoil(&mut bad);
            let opened = open_kit(&sealed(bad), &show(&SECRET));
            assert_eq!(opened.err(), Some(KitError::NotAKit), "{name}");
        }
        let many: Vec<KitAccount> = (0..200).map(|_| account(&"x".repeat(6000))).collect();
        assert!(seal_kit(many).is_err(), "more than a file may hold");
    }

    #[test]
    fn what_a_later_app_adds_is_skipped() {
        let mut kit = encoded(vec![account("home")]).unwrap().to_vec();
        // Field 15 of `Kit`, a string.
        kit.extend([0x7a, 3, b'n', b'e', b'w']);
        let file = seal_plain(&padded(&kit), &SECRET, [5; SALT], [6; NONCE]).unwrap();
        assert_eq!(
            open_kit(&file, &show(&SECRET)).unwrap(),
            vec![account("home")]
        );
    }

    /// Any one or two wrong characters are noticed, which covers two swapped ones.
    #[test]
    fn the_check_catches_typos() {
        let code = symbols_of(&SECRET).to_vec();
        for first in 0..code.len() {
            for second in first..code.len() {
                for (a, b) in (0..32).flat_map(|a| (0..32).map(move |b| (a, b))) {
                    let mut wrong = code.clone();
                    wrong[first] ^= a;
                    wrong[second] ^= b;
                    if wrong != code {
                        assert_ne!(syndromes(&wrong), (0, 0), "{first} {second} {a} {b}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_code_is_read_as_it_is_heard_or_copied() {
        assert_eq!(
            *show(&[0; CODE_BYTES]),
            "0000-0000-0000-0000-0000-0000-0000"
        );
        for secret in [SECRET, [0; CODE_BYTES], [255; CODE_BYTES]] {
            let shown = show(&secret);
            assert_eq!(shown.split('-').map(str::len).collect::<Vec<_>>(), [4; 7]);
            for (name, typed) in [
                ("as shown", shown.to_string()),
                ("in small letters", shown.to_lowercase()),
                ("without dashes", shown.replace('-', "")),
                ("with spaces", format!(" {} \n", shown.replace('-', " "))),
                (
                    "O for zero, l for one",
                    shown.replace('0', "O").replace('1', "l"),
                ),
            ] {
                assert_eq!(read(&typed).map(|s| *s), Some(secret), "{name}");
            }
        }
    }

    #[test]
    fn a_group_typed_back() {
        let code = show(&SECRET);
        for (name, index, group, right) in [
            ("as shown", 1, "4CSM", true),
            ("small, spaced, O for zero", 0, " 6o rk ", true),
            ("another group", 0, "4CSM", false),
            ("part of it", 1, "4CS", false),
            ("nothing", 1, "", false),
            ("no such group", 7, "", false),
        ] {
            assert_eq!(code_group_is(&code, index, group), right, "{name}");
        }
    }

    /// Version 1 as it is on people's disks: these bytes must open for as long as the app lives.
    #[test]
    fn known_answers() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests-data/recovery-kit-v1.kit"
        );
        let code = "60RK-4CSM-6MV3-EE1S-C5H6-6S35-CR7E";
        // Only for a new format version, never to make this test pass.
        if std::env::var_os("ONIONTATO_WRITE_VECTORS").is_some() {
            std::fs::write(path, sealed(vec![account("home")])).unwrap();
        }
        let file = std::fs::read(path).unwrap();
        assert_eq!(*show(&SECRET), code);
        assert_eq!(file, sealed(vec![account("home")]), "as it was made");
        assert_eq!(file.len(), MAGIC.len() + 1 + SALT + NONCE + PADDED + 16);
        assert_eq!(open_kit(&file, code).unwrap(), vec![account("home")]);
    }

    #[test]
    fn each_kit_has_its_own_code_salt_and_nonce() {
        let (one, first) = seal_kit(vec![account("home")]).unwrap();
        let (two, second) = seal_kit(vec![account("home")]).unwrap();
        assert_ne!(*one, *two);
        assert_ne!(first[..80], second[..80]);
        assert_eq!(open_kit(&second, &two).unwrap(), vec![account("home")]);
        assert!(!format!("{:?}", account("home")).contains('7'));
    }
}
