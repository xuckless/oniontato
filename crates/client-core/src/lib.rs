//! The Oniontato client without a user interface.
//!
//! One store holds [`AppState`]. The interface reads snapshots and sends [`Action`]s; the reducer is pure; everything
//! that touches the network, the disk, a clock or keys is an effect that sends events back to the reducer.

pub mod action;
pub mod state;

mod client;
mod conversations;
mod ctx;
mod db;
mod directory;
mod event;
mod features;
#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures;
mod gone;
mod join;
mod lock;
mod messages;
mod net;
mod quic;
mod reducer;
mod trust;
#[cfg(test)]
mod trust_tests;

pub use action::Action;
pub use client::{Client, ClientConfig, MediaEvents, MediaFactory};
#[cfg(feature = "test-roots")]
pub use directory::use_test_directory;
pub use state::AppState;
#[cfg(feature = "test-roots")]
pub use trust::{set_test_clock, set_test_versions, trust_test_root};

/// 16 random bytes: a user, conversation, file or call.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct Id(pub [u8; 16]);

/// One account in one org, on this device. Not sent anywhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccountId(pub [u8; 16]);

impl Id {
    /// Wire ids are 16 bytes; anything else is not an id.
    pub(crate) fn from_slice(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(Self)
    }
}
