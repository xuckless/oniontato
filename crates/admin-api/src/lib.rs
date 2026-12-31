//! The server's admin API: see `proto/oniontato/admin/v1/admin.proto`, which is its specification.
#![allow(clippy::doc_markdown)]

pub use oniontato_protocol::{Ack, ModerationAction, Role, Setting, prost};
include!(concat!(env!("OUT_DIR"), "/oniontato.admin.v1.rs"));

pub const PATH: &str = "/admin/api";
pub const CONTENT_TYPE: &str = "application/x-protobuf";

/// `dashboard_access` as `server.json` writes it: "this_computer" or "network".
mod access_text {
    use serde::de::{Deserialize, Deserializer, Error};
    use serde::ser::Serializer;

    use super::DashboardAccess;

    const PREFIX: &str = "DASHBOARD_ACCESS_";

    pub fn serialize<S: Serializer>(value: &i32, to: S) -> Result<S::Ok, S::Error> {
        let name = DashboardAccess::try_from(*value)
            .unwrap_or_default()
            .as_str_name();
        to.serialize_str(&name.trim_start_matches(PREFIX).to_lowercase())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<i32, D::Error> {
        let text = String::deserialize(from)?;
        DashboardAccess::from_str_name(&format!("{PREFIX}{}", text.to_uppercase()))
            .map(|value| value as i32)
            .ok_or_else(|| D::Error::custom("dashboard_access is this_computer or network"))
    }
}
