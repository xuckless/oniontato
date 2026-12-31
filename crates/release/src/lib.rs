//! A release's files are named in one list, `SHA256SUMS`, and the list is what gets signed:
//!
//! ```text
//! oniontato 1.2.3 2026-12-31
//! <sha256 in hex>  <plain file name>
//! ```
//!
//! The install scripts read the same format and refuse the same things.

use std::{collections::BTreeMap, fmt};

use oniontato_protocol::{context, sign};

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
