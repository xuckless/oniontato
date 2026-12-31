//! Identity keys, MLS groups and file encryption. One [`Core`] is one account.
//!
//! Persistence: the core keeps its state in memory. After **every** call on `&mut Core` (failed ones too), call
//! [`Core::persist`] and apply its mutations in order, in one transaction, before using what the call returned. Give all
//! stored records back to [`Core::open`] on the next start. Private keys only leave the core encrypted.

mod account;
mod group;
mod identity;
mod recovery;
mod seal;
mod store;
#[cfg(test)]
mod tests;

pub use account::{Identity, LinkStart, NewAccount};
pub use group::{CallRoute, PendingCommit, Received};
pub use identity::{quic_offer, safety_number, verify_server_hello};
pub use recovery::{KIT_MOST, KitAccount, KitError, code_group_is, open_kit, seal_kit};
pub use seal::{CHUNK_OVERHEAD, CallKey, FileKey, passphrase_open, passphrase_seal};
pub use store::{Core, Record, RecordMutation};

/// A device the server lists in a conversation, with the account that certified it.
pub type MemberDevice = oniontato_protocol::conversation_devices::One;

/// The messages never hold key material, plaintext or names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("invalid input: {0}")]
    InvalidInput(&'static str),
    #[error("invalid state: {0}")]
    State(&'static str),
    /// A stored record failed to decrypt or parse (wrong key, or tampered with).
    #[error("storage: {0}")]
    Storage(&'static str),
    #[error("crypto: {0}")]
    Crypto(&'static str),
    /// A commit or welcome holds a device that isn't on the list. Nothing changed: fetch the conversation's devices,
    /// give them to [`Core::set_devices`] and try the same bytes again.
    #[error("a device the server didn't list")]
    Unlisted,
}

pub type Result<T> = std::result::Result<T, Error>;

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes).map_err(|_| Error::Crypto("no randomness"))?;
    Ok(bytes)
}
