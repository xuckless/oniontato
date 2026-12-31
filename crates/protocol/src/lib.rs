//! The Oniontato wire protocol. The `.proto` files are the specification; this crate adds the constants that
//! both ends must agree on.
#![allow(clippy::doc_markdown, clippy::large_enum_variant)]

pub mod address;
pub mod directory;
pub mod sign;
mod versions;
pub use prost;
pub use versions::{Older, Versions};
include!(concat!(env!("OUT_DIR"), "/oniontato.v2.rs"));

/// The newest protocol version this code speaks; [`VERSIONS`] is all of them.
pub const PROTOCOL_VERSION: u32 = 3;
/// What this code speaks. Raise `min` only when a version is given up: whoever speaks nothing newer is then cut off.
pub const VERSIONS: Versions = Versions {
    min: 3,
    max: PROTOCOL_VERSION,
};
/// The largest WebSocket message, either way.
pub const MAX_FRAME: usize = 1024 * 1024;
/// WebSocket path; the org is chosen in `Hello`.
pub const WS_PATH: &str = "/v2/ws";
/// `GET` and `PUT` for file bytes: `/v2/files/{file_id hex}/{chunk index}`, `Authorization: Bearer <session token>`.
pub const FILES_PATH: &str = "/v2/files";
/// The ALPN of a QUIC connection from an app: each of its streams carries what a TCP connection would.
pub const QUIC_ALPN: &[u8] = b"oniontato/1";
/// Every encrypted file chunk but the last holds this many plaintext bytes.
pub const FILE_CHUNK: usize = 1024 * 1024;

pub mod invite;

/// What a signature covers is [`sign::input`]: `CONTEXT || 0x00 || parts`, every part fixed in length unless it is the
/// last, in the order given. An id is [`sign::id`] of a public key; wherever a signature names a key, it names its id.
pub mod context {
    /// Comes before the public key in its id.
    pub const KEY_ID: &[u8] = b"oniontato-key-id-v1";
    /// Server key signs: client_nonce(32) server_nonce(32) org_id(16) tls_cert_sha256(32, zeros without TLS), the
    /// app's oldest and newest version and then the server's (4 bytes each, big endian), then the origin the app
    /// dialled.
    pub const SERVER_HELLO: &[u8] = b"oniontato-server-hello-v4";
    /// Device key signs: server_id(32) org_id(16) client_nonce(32) server_nonce(32).
    pub const AUTH: &[u8] = b"oniontato-auth-v3";
    /// Account key signs: org_id(16) device_id(32).
    pub const DEVICE_CERT: &[u8] = b"oniontato-device-cert-v3";
    /// Server key signs: the TLS exporter value(32) of its connection to the relay, then the name it asks for.
    pub const TUNNEL: &[u8] = b"oniontato-tunnel-v2";
    /// Account key signs: [`crate::sign::recovery_parts`].
    pub const RECOVERY: &[u8] = b"oniontato-recovery-v1";
    /// Associated data of a sealed directory entry, before the directory's public key.
    pub const DIRECTORY: &[u8] = b"oniontato-directory-v1";
    /// HPKE info for the linking bundle.
    pub const LINK: &[u8] = b"oniontato-link-v2";
    /// Device key signs: call_id(16) conversation_id(16) epoch(8, big endian) from_device(32) to_device(32), then the
    /// encoded `CallSignalContent`: the one part of any length, and the last.
    pub const CALL_SIGNAL: &[u8] = b"oniontato-call-signal-v3";
    /// MLS exporter label for call signalling keys.
    pub const CALL_EXPORT: &str = "oniontato call v2";
    /// MLS exporter label for the key one device's call frames are under; the context is the call id, then the device id.
    pub const MEDIA_EXPORT: &str = "oniontato media v1";
    /// The release key signs the list of a release's files and their sums.
    pub const RELEASE: &[u8] = b"oniontato-release-v1";
    /// Server key signs: client_nonce(32) server_nonce(32) org_id(16) port(4, big endian), then the origin the app
    /// dialled.
    pub const QUIC_OFFER: &[u8] = b"oniontato-quic-offer-v1";
}
