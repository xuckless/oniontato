//! Hand-written prost mirrors of the wire messages in
//! `protocol/oniontato/v1/device.proto` that the core encodes or decodes
//! (no protoc / prost-build needed at build time). Field numbers and types
//! MUST match the .proto files; `tests::wire_layout` pins them.
//!
//! Also holds the core's own (private) persistent record formats.

use zeroize::{Zeroize, ZeroizeOnDrop};

/// `oniontato.v1.LinkPayload`
#[derive(Clone, PartialEq, prost::Message)]
pub struct LinkPayload {
    #[prost(string, tag = "1")]
    pub server: String,
    #[prost(bytes = "vec", tag = "2")]
    pub link_id: Vec<u8>,
    #[prost(bytes = "vec", tag = "3")]
    pub hpke_key: Vec<u8>,
    #[prost(bytes = "vec", tag = "4")]
    pub device_id: Vec<u8>,
    #[prost(string, tag = "5")]
    pub device_name: String,
    /// `oniontato.v1.Platform` (enum, encoded as int32 varint).
    #[prost(int32, tag = "6")]
    pub platform: i32,
}

/// `oniontato.v1.LinkBundle` — contains the account secret; zeroized on drop.
#[derive(Clone, PartialEq, prost::Message, Zeroize, ZeroizeOnDrop)]
#[prost(skip_debug)]
pub struct LinkBundle {
    #[prost(bytes = "vec", tag = "1")]
    pub account_secret: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub user_id: Vec<u8>,
    #[prost(string, tag = "3")]
    pub username: String,
    #[prost(bytes = "vec", tag = "4")]
    pub account_key: Vec<u8>,
}

// ---------------------------------------------------------------------------
// Private record formats (plaintext inside the encrypted records). Never sent
// over the wire. Zeroized on drop because they hold private keys.
// ---------------------------------------------------------------------------

/// Record `core/account`.
#[derive(Clone, PartialEq, prost::Message, Zeroize, ZeroizeOnDrop)]
#[prost(skip_debug)]
pub struct AccountRecord {
    #[prost(bytes = "vec", tag = "1")]
    pub account_seed: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub user_id: Vec<u8>,
    #[prost(string, tag = "3")]
    pub username: String,
    /// The account key's cert over this device's id.
    #[prost(bytes = "vec", tag = "4")]
    pub device_cert: Vec<u8>,
}

/// Record `core/device`.
#[derive(Clone, PartialEq, prost::Message, Zeroize, ZeroizeOnDrop)]
#[prost(skip_debug)]
pub struct DeviceRecord {
    #[prost(bytes = "vec", tag = "1")]
    pub device_seed: Vec<u8>,
}

/// Record `core/link` (a pending link on the new device).
#[derive(Clone, PartialEq, prost::Message, Zeroize, ZeroizeOnDrop)]
#[prost(skip_debug)]
pub struct PendingLinkRecord {
    #[prost(bytes = "vec", tag = "1")]
    pub link_id: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub hpke_private: Vec<u8>,
    #[prost(bytes = "vec", tag = "3")]
    pub hpke_public: Vec<u8>,
}

/// Messages holding private keys never print their contents.
macro_rules! redacted_debug {
    ($($t:ty),*) => {$(
        impl std::fmt::Debug for $t {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(concat!(stringify!($t), "(***)"))
            }
        }
    )*};
}
redacted_debug!(LinkBundle, AccountRecord, DeviceRecord, PendingLinkRecord);

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message;

    /// Pins the wire layout against hand-computed protobuf bytes.
    #[test]
    fn wire_layout() {
        let p = LinkPayload {
            server: "a".into(),
            link_id: vec![1],
            hpke_key: vec![2],
            device_id: vec![3],
            device_name: "b".into(),
            platform: 4,
        };
        assert_eq!(
            p.encode_to_vec(),
            vec![0x0a, 1, b'a', 0x12, 1, 1, 0x1a, 1, 2, 0x22, 1, 3, 0x2a, 1, b'b', 0x30, 4]
        );
        let b = LinkBundle {
            account_secret: vec![9],
            user_id: vec![8],
            username: "c".into(),
            account_key: vec![7],
        };
        assert_eq!(
            b.encode_to_vec(),
            vec![0x0a, 1, 9, 0x12, 1, 8, 0x1a, 1, b'c', 0x22, 1, 7]
        );
        assert_eq!(format!("{b:?}"), "LinkBundle(***)");
    }
}
