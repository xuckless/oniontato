//! A release's files are named in one list, `SHA256SUMS`, and the list is what gets signed:
//!
//! ```text
//! oniontato 1.2.3 2026-12-31
//! <sha256 in hex>  <plain file name>
//! ```
//!
//! The install scripts read the same format and refuse the same things.

use std::{
    collections::BTreeMap,
    fmt,
    fs::{self, OpenOptions},
    io::{self, Write as _},
    path::Path,
};

use oniontato_crypto::{passphrase_open, passphrase_seal};
use oniontato_protocol::{context, sign};
use zeroize::Zeroizing;

/// Three numbers, compared as numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub [u32; 3]);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            let digits = !part.is_empty() && part.len() <= 9;
            (digits && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse().ok())
                .flatten()
        });
        let three = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Self(three))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c] = self.0;
        write!(f, "{a}.{b}.{c}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    pub version: Version,
    /// `YYYY-MM-DD`, so that an old release that is still being offered can be noticed.
    pub date: String,
    /// Name to SHA-256 in hex.
    pub files: BTreeMap<String, String>,
}

/// Letters, digits, `.`, `_` and `-`, and no `..`: a name can't leave the folder it is put in.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn date(text: &str) -> bool {
    text.len() == 10
        && text.bytes().enumerate().all(|(at, b)| match at {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
}

fn sum(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl List {
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let mut lines = text.lines();
        let head: Vec<&str> = lines.next().unwrap_or_default().split(' ').collect();
        let &["oniontato", version, released] = head.as_slice() else {
            return Err("that is not an Oniontato release list");
        };
        let version = Version::parse(version).ok_or("the version can't be read")?;
        if !date(released) {
            return Err("the date can't be read");
        }
        let mut files = BTreeMap::new();
        for line in lines {
            let (hash, name) = line.split_once("  ").ok_or("a line can't be read")?;
            if !sum(hash) || !plain_name(name) {
                return Err("a line can't be read");
            }
            if files.insert(name.to_owned(), hash.to_owned()).is_some() {
                return Err("a file is listed twice");
            }
        }
        if files.is_empty() {
            return Err("the list is empty");
        }
        Ok(Self {
            version,
            date: released.to_owned(),
            files,
        })
    }
}

impl fmt::Display for List {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "oniontato {} {}", self.version, self.date)?;
        self.files
            .iter()
            .try_for_each(|(name, hash)| writeln!(f, "{hash}  {name}"))
    }
}

/// Both halves of the release key over exactly these bytes.
pub fn sign(keys: &sign::Keys, list: &[u8]) -> Option<Vec<u8>> {
    keys.sign(context::RELEASE, &[list])
}

/// The list, only if both halves of `public` signed exactly these bytes.
pub fn verify(public: &[u8], list: &[u8], signature: &[u8]) -> Result<List, &'static str> {
    if !sign::verify(public, context::RELEASE, &[list], signature) {
        return Err("the signature does not match");
    }
    List::parse(std::str::from_utf8(list).map_err(|_| "that is not an Oniontato release list")?)
}

/// What a key file starts with; the last byte is its version.
const KEY_HEAD: &[u8] = b"oniontato-release-key\n\x01";
/// The head, salt, nonce, the two sealed seeds and the tag: every key file has exactly this size.
const KEY_FILE: u64 = (KEY_HEAD.len() + 16 + 24 + sign::SEED + 16) as u64;

/// A new release key, written to `path` sealed under `passphrase`. Returns the public key. An existing file is left
/// as it is.
pub fn keygen(path: &Path, passphrase: &[u8]) -> Result<Vec<u8>, String> {
    let mut seed = Zeroizing::new([0; sign::SEED]);
    getrandom::getrandom(&mut seed[..]).map_err(|_| "no randomness".to_owned())?;
    let keys = sign::Keys::from_seed(&seed[..]).ok_or("no key from that seed")?;
    let file = passphrase_seal(passphrase, KEY_HEAD, &seed[..]).map_err(|e| e.to_string())?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = |e: io::Error| format!("{}: {e}", path.display());
    let mut to = options.open(path).map_err(written)?;
    to.write_all(&file)
        .and_then(|()| to.sync_all())
        .map_err(written)?;
    Ok(keys.public().to_vec())
}

/// The key in the file at `path`.
pub fn open_key(path: &Path, passphrase: &[u8]) -> Result<sign::Keys, String> {
    let read = |e: io::Error| format!("{}: {e}", path.display());
    let other = || format!("{} is not a release key of this version", path.display());
    if fs::metadata(path).map_err(read)?.len() != KEY_FILE {
        return Err(other());
    }
    let file = fs::read(path).map_err(read)?;
    if !file.starts_with(KEY_HEAD) {
        return Err(other());
    }
    let seed = passphrase_open(passphrase, KEY_HEAD, &file)
        .map_err(|_| "the passphrase does not open this key".to_owned())?;
    sign::Keys::from_seed(&seed).ok_or_else(other)
}
