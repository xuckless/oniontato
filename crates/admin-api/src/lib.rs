//! The server's admin API: see `proto/oniontato/admin/v1/admin.proto`, which is its specification.
#![allow(clippy::doc_markdown)]

pub use oniontato_protocol::{Ack, ModerationAction, Role, Setting, prost};
include!(concat!(env!("OUT_DIR"), "/oniontato.admin.v1.rs"));

pub const PATH: &str = "/admin/api";
/// The server's exit code when it could not start: a setting, a port taken, a folder it can't use. Starting it again
/// as it is would end the same way, so it isn't a crash to repeat.
pub const EXIT_WONT_START: i32 = 78;
pub const CONTENT_TYPE: &str = "application/x-protobuf";

/// An enum setting as `server.json` writes it: the value's name without the enum's prefix, in lower case.
macro_rules! as_text {
    ($module:ident, $of:ident, $prefix:literal, $expected:literal) => {
        mod $module {
            use serde::de::{Deserialize, Deserializer, Error};
            use serde::ser::Serializer;

            use super::$of;

            pub fn serialize<S: Serializer>(value: &i32, to: S) -> Result<S::Ok, S::Error> {
                let name = $of::try_from(*value).unwrap_or_default().as_str_name();
                to.serialize_str(&name.trim_start_matches($prefix).to_lowercase())
            }

            pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<i32, D::Error> {
                let text = String::deserialize(from)?;
                $of::from_str_name(&format!("{}{}", $prefix, text.to_uppercase()))
                    .map(|value| value as i32)
                    .ok_or_else(|| D::Error::custom($expected))
            }
        }
    };
}

as_text!(
    access_text,
    DashboardAccess,
    "DASHBOARD_ACCESS_",
    "dashboard_access is this_computer or network"
);
as_text!(
    tunnel_text,
    Tunnel,
    "TUNNEL_",
    "tunnel is none, cloudflare or tailscale"
);
as_text!(
    direct_text,
    Direct,
    "DIRECT_",
    "direct is off, home or router"
);
