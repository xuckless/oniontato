//! The core's state as records `key -> plaintext`, each stored sealed with the storage key (AAD = record key).
//! A hash of every persisted plaintext tells what changed, so no call can forget to report a change.

use std::collections::{BTreeMap, BTreeSet};

use openmls::prelude::OpenMlsProvider as _;
use openmls_libcrux_crypto::Provider;
use prost::Message;
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::{
    Error, Result,
    account::{AccountRecord, DeviceRecord, PendingLinkRecord, Stage},
    seal::Sealer,
};

const ACCOUNT: &str = "core/account";
const DEVICE: &str = "core/device";
const LINK: &str = "core/link";
/// One for each OpenMLS storage entry: `mls/<hex of its key>`.
const MLS: &str = "mls/";
/// The listed device ids of a conversation, end to end: `devices/<hex of its id>`.
const DEVICES: &str = "devices/";

/// A stored record; `value` is ciphertext.
#[derive(Clone, Debug)]
pub struct Record {
    pub key: String,
    pub value: Vec<u8>,
}

/// Upsert `value` under `key`, or delete `key` if `None`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordMutation {
    pub key: String,
    pub value: Option<Vec<u8>>,
}

pub struct Core {
    pub(crate) provider: Provider,
    pub(crate) stage: Stage,
    pub(crate) devices: BTreeMap<[u8; 16], Vec<u8>>,
    /// Not stored: the org's setting, given again at each start.
    pub(crate) padding: bool,
    sealer: Sealer,
    /// Hashes, so secrets are not held twice.
    persisted: BTreeMap<String, [u8; 32]>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Result<Vec<u8>> {
    text.as_bytes()
        .chunks(2)
        .map(|pair| match pair {
            [_, _] => std::str::from_utf8(pair)
                .ok()
                .and_then(|pair| u8::from_str_radix(pair, 16).ok()),
            _ => None,
        })
        .collect::<Option<_>>()
        .ok_or(Error::Storage("record key"))
}

fn decode<M: Message + Default>(bytes: &[u8]) -> Result<M> {
    M::decode(bytes).map_err(|_| Error::Storage("malformed record"))
}

impl Core {
    /// Opens the core from all stored records. Nothing is skipped: a record that doesn't decrypt, parse or belong
    /// is an error.
    pub fn open(storage_key: &[u8; 32], records: Vec<Record>) -> Result<Self> {
        let mut core = Self {
            provider: Provider::new().map_err(|_| Error::Crypto("crypto provider"))?,
            stage: Stage::Empty,
            devices: BTreeMap::new(),
            padding: true,
            sealer: Sealer::new(storage_key),
            persisted: BTreeMap::new(),
        };
        let (mut account, mut device, mut link) = (
            None::<AccountRecord>,
            None::<DeviceRecord>,
            None::<PendingLinkRecord>,
        );
        let mut seen = BTreeSet::new();
        for record in records {
            let plain = core
                .sealer
                .open(record.key.as_bytes(), &record.value)
                .map_err(|_| Error::Storage("wrong storage key or tampered record"))?;
            match record.key.as_str() {
                ACCOUNT => account = Some(decode(&plain)?),
                DEVICE => device = Some(decode(&plain)?),
                LINK => link = Some(decode(&plain)?),
                key => {
                    if let Some(id) = key.strip_prefix(DEVICES) {
                        let id = unhex(id)?
                            .try_into()
                            .map_err(|_| Error::Storage("record key"))?;
                        core.devices.insert(id, plain.to_vec());
                    } else {
                        let id = unhex(
                            key.strip_prefix(MLS)
                                .ok_or(Error::Storage("unknown record"))?,
                        )?;
                        core.provider
                            .storage()
                            .values
                            .write()
                            .map_err(|_| Error::State("poisoned"))?
                            .insert(id, plain.to_vec());
                    }
                }
            }
            if !seen.insert(record.key) {
                return Err(Error::Storage("duplicate record"));
            }
        }
        core.stage = match (device, account, link) {
            (None, None, None) => Stage::Empty,
            (Some(device), None, Some(link)) => Stage::Linking { device, link },
            (Some(device), Some(account), None) => Stage::Member { device, account },
            _ => return Err(Error::Storage("records that don't fit together")),
        };
        core.persisted = core
            .snapshot()?
            .iter()
            .map(|(key, plain)| (key.clone(), Sha256::digest(plain).into()))
            .collect();
        Ok(core)
    }

    fn snapshot(&self) -> Result<BTreeMap<String, Zeroizing<Vec<u8>>>> {
        let own = match &self.stage {
            Stage::Empty => vec![],
            Stage::Linking { device, link } => vec![
                (DEVICE, device.encode_to_vec()),
                (LINK, link.encode_to_vec()),
            ],
            Stage::Member { device, account } => vec![
                (DEVICE, device.encode_to_vec()),
                (ACCOUNT, account.encode_to_vec()),
            ],
        };
        let values = self
            .provider
            .storage()
            .values
            .read()
            .map_err(|_| Error::State("poisoned"))?;
        Ok(own
            .into_iter()
            .map(|(key, plain)| (key.to_owned(), plain))
            .chain(
                self.devices
                    .iter()
                    .map(|(id, list)| (format!("{DEVICES}{}", hex(id)), list.clone())),
            )
            .chain(
                values
                    .iter()
                    .map(|(key, value)| (format!("{MLS}{}", hex(key)), value.clone())),
            )
            .map(|(key, plain)| (key, Zeroizing::new(plain)))
            .collect())
    }

    /// Hands everything changed since the last time, sealed, to `store`. If that fails, the changes stay due.
    pub fn persist<E: From<Error>>(
        &mut self,
        store: impl FnOnce(Vec<RecordMutation>) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        let now = self.snapshot()?;
        let mut mutations: Vec<_> = self
            .persisted
            .keys()
            .filter(|key| !now.contains_key(*key))
            .map(|key| RecordMutation {
                key: key.clone(),
                value: None,
            })
            .collect();
        let mut hashes = BTreeMap::new();
        for (key, plain) in now {
            let hash: [u8; 32] = Sha256::digest(&plain).into();
            if self.persisted.get(&key) != Some(&hash) {
                let value = Some(self.sealer.seal(key.as_bytes(), &plain)?);
                mutations.push(RecordMutation {
                    key: key.clone(),
                    value,
                });
            }
            hashes.insert(key, hash);
        }
        store(mutations)?;
        self.persisted = hashes;
        Ok(())
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        // OpenMLS entries include private keys.
        let mut values = self
            .provider
            .storage()
            .values
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        values.values_mut().for_each(Zeroize::zeroize);
    }
}
