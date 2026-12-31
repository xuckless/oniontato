//! The Oniontato client without a user interface.
//!
//! One store holds [`AppState`]. The interface reads snapshots and sends [`Action`]s; the reducer is pure; everything
//! that touches the network, the disk, a clock or keys is an effect that sends actions back.

pub mod action;
pub mod state;

pub use action::Action;
pub use state::AppState;

/// 16 random bytes: a user, conversation, file or call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(pub [u8; 16]);

/// One account in one org, on this device. Not sent anywhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccountId(pub [u8; 16]);
