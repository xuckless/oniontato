//! The entry a server posts in the public directory: where it is reached, sealed so that only who has the reading key
//! can read it, and padded so that its size says nothing. Anyone who has ever had an invite can read it, and its
//! signature is not post-quantum: it is a hint where to ask, and the server's own key decides who answers.

use chacha20poly1305::aead::{Aead as _, Payload};
use chacha20poly1305::{KeyInit as _, XChaCha20Poly1305, XNonce};
use prost::Message as _;

use crate::{DirectoryEntry, context};

/// The size of every entry: under the 1000 bytes a BEP44 value may take once encoded.
pub const ENTRY: usize = 960;
const NONCE: usize = 24;
const TAG: usize = 16;
/// A two-byte length, the message, and zeros up to here.
const PADDED: usize = ENTRY - NONCE - TAG;
/// An entry older than this leads nowhere worth asking. A server that is up posts far more often.
const MAX_AGE_MS: i64 = 24 * 60 * 60 * 1000;

fn cipher(reading_key: &[u8]) -> Option<XChaCha20Poly1305> {
    XChaCha20Poly1305::new_from_slice(reading_key).ok()
}

fn bound_to(directory_key: &[u8]) -> Vec<u8> {
    [context::DIRECTORY, directory_key].concat()
}

/// The addresses that don't fit are left out, the last ones first. `None`: a key of the wrong length.
pub fn seal(
    reading_key: &[u8],
    directory_key: &[u8],
    mut entry: DirectoryEntry,
    nonce: [u8; NONCE],
) -> Option<Vec<u8>> {
    while entry.encoded_len() > PADDED - 2 {
        entry.addresses.pop()?;
    }
    let message = entry.encode_to_vec();
    let mut padded = u16::try_from(message.len()).ok()?.to_be_bytes().to_vec();
    padded.extend(message);
    padded.resize(PADDED, 0);
    let aad = bound_to(directory_key);
    let payload = Payload {
        msg: &padded,
        aad: &aad,
    };
    let sealed = cipher(reading_key)?
        .encrypt(XNonce::from_slice(&nonce), payload)
        .ok()?;
    Some([nonce.as_slice(), &sealed].concat())
}

/// `None` for anything but an entry of this server's, of the one size, and not old at `now`.
pub fn open(
    reading_key: &[u8],
    directory_key: &[u8],
    sealed: &[u8],
    now: i64,
) -> Option<DirectoryEntry> {
    let (nonce, sealed) = (sealed.len() == ENTRY).then(|| sealed.split_at(NONCE))?;
    let aad = bound_to(directory_key);
    let payload = Payload {
        msg: sealed,
        aad: &aad,
    };
    let padded = cipher(reading_key)?
        .decrypt(XNonce::from_slice(nonce), payload)
        .ok()?;
    let (length, rest) = padded.split_first_chunk()?;
    let message = rest.get(..usize::from(u16::from_be_bytes(*length)))?;
    let entry = DirectoryEntry::decode(message).ok()?;
    (now.saturating_sub(entry.time) <= MAX_AGE_MS).then_some(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    const READING: [u8; 32] = [1; 32];
    const KEY: [u8; 32] = [2; 32];
    const NOW: i64 = 1_800_000_000_000;

    fn entry(addresses: usize, time: i64) -> DirectoryEntry {
        DirectoryEntry {
            addresses: (0..addresses)
                .map(|n| format!("https://host-{n:04}.example.org:8443"))
                .collect(),
            time,
        }
    }

    #[test]
    fn only_a_whole_recent_entry_of_this_server_is_read() {
        let good = seal(&READING, &KEY, entry(2, NOW), [3; NONCE]).unwrap();
        let mut tampered = good.clone();
        tampered[100] ^= 1;
        let longer = [good.as_slice(), &[0]].concat();
        // What is read, with which keys, when, and whether it is taken.
        type Row<'a> = (&'a str, &'a [u8], [u8; 32], [u8; 32], i64, bool);
        let rows: [Row<'_>; 9] = [
            ("as posted", &good, READING, KEY, NOW, true),
            ("a day old", &good, READING, KEY, NOW + MAX_AGE_MS, true),
            ("older", &good, READING, KEY, NOW + MAX_AGE_MS + 1, false),
            ("another reading key", &good, [9; 32], KEY, NOW, false),
            (
                "under another directory key",
                &good,
                READING,
                [9; 32],
                NOW,
                false,
            ),
            ("tampered with", &tampered, READING, KEY, NOW, false),
            ("cut short", &good[..ENTRY - 1], READING, KEY, NOW, false),
            ("oversized", &longer, READING, KEY, NOW, false),
            ("nothing", &[], READING, KEY, NOW, false),
        ];
        for (name, sealed, reading, key, now, read) in rows {
            let opened = open(&reading, &key, sealed, now);
            assert_eq!(opened.is_some(), read, "{name}");
            assert!(
                opened.is_none_or(|opened| opened == entry(2, NOW)),
                "{name}"
            );
        }
    }

    #[test]
    fn every_entry_is_one_size_and_keeps_the_first_addresses() {
        for (addresses, kept) in [(0, 0), (1, 1), (8, 8), (100, 25)] {
            let sealed = seal(&READING, &KEY, entry(addresses, NOW), [3; NONCE]).unwrap();
            assert_eq!(sealed.len(), ENTRY, "{addresses}");
            let opened = open(&READING, &KEY, &sealed, NOW).unwrap();
            assert_eq!(opened.addresses, entry(kept, NOW).addresses, "{addresses}");
        }
    }
}
