//! The server's admin API: JSON over HTTP under `/admin/api`, for the dashboard. Every request but `status` carries
//! `Authorization: Bearer <admin token>`. By default the server answers it on the loopback address only.
//!
//! | Method and path | Body | Answer |
//! |---|---|---|
//! | GET status | | [`Status`] |
//! | GET, PUT config | [`ServerConfig`] | [`ServerConfig`] |
//! | GET orgs | | `Vec<`[`OrgSummary`]`>` |
//! | POST orgs | [`NewOrg`] | [`CreatedOrg`] |
//! | GET, PATCH, DELETE orgs/{slug} | [`OrgPatch`] | [`OrgSummary`] |
//! | GET, PUT orgs/{slug}/policy | [`PolicyValues`] | [`PolicyValues`] |
//! | GET orgs/{slug}/members | | `Vec<`[`MemberRow`]`>` |
//! | POST orgs/{slug}/members/{username} | [`MemberChange`] | [`MemberRow`] |
//! | GET, POST orgs/{slug}/invites | [`NewInvite`] | `Vec<`[`InviteRow`]`>`, [`CreatedInvite`] |
//! | DELETE orgs/{slug}/invites/{id} | | nothing |
//! | GET orgs/{slug}/channels | | `Vec<`[`ChannelRow`]`>` |
//! | POST orgs/{slug}/channels | [`NewChannel`] | [`ChannelRow`] |
//! | GET orgs/{slug}/audit?before={id} | | `Vec<`[`AuditRow`]`>` |
//! | GET, POST backups | | `Vec<`[`BackupRow`]`>`, [`BackupRow`] |
//! | GET backup-key | | [`BackupKey`] |
//!
//! Errors are [`ApiError`] with a 4xx or 5xx status.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const PATH: &str = "/admin/api";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    pub message: String,
    /// The field or setting at fault.
    pub field: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub started_at: i64,
    /// Hex of the server's Ed25519 identity key.
    pub server_key: String,
    pub addresses: Vec<String>,
    pub reach: Reach,
    pub online_devices: u32,
    pub active_calls: u32,
    pub storage_used: u64,
    pub disk_free: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Reach {
    /// Only this computer and its network.
    LocalOnly,
    Connecting,
    Online,
    /// With a cause and a next step, in plain words.
    Problem {
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerConfig {
    /// "0.0.0.0:8443"
    pub listen: String,
    /// "chat.example.com", or none.
    pub domain: Option<String>,
    pub certificate: Certificate,
    /// The relay's origin when the server uses one.
    pub relay: Option<String>,
    pub call_port: u16,
    pub max_orgs: u32,
    pub data_dir: String,
    pub keep_disk_free: u64,
    /// The most the server sends and receives each second, all connections and calls together; 0 means no limit.
    #[serde(default)]
    pub bandwidth_bps: u64,
    /// Stops the computer from sleeping while the server runs. The dashboard's process acts on it.
    #[serde(default)]
    pub keep_awake: bool,
    #[serde(default)]
    pub dashboard_access: DashboardAccess,
    /// Lets other computers speak plain HTTP to a server without a certificate: only behind a proxy that does TLS.
    #[serde(default)]
    pub plain_http_for_others: bool,
    pub backups: BackupConfig,
    pub start_at_login: bool,
    pub log_level: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Certificate {
    /// Plain HTTP: for this computer, or behind a proxy that does TLS.
    None,
    /// Let's Encrypt.
    Automatic {
        contact_email: Option<String>,
    },
    Files {
        cert: String,
        key: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupConfig {
    pub folder: Option<String>,
    pub every_hours: u32,
    pub keep: u32,
    #[serde(default = "yes")]
    pub encrypted: bool,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DashboardAccess {
    #[default]
    ThisComputer,
    /// Over HTTPS only: a server without a certificate still answers this computer alone.
    Network,
}

/// The key that opens encrypted backups, as `oniontato-server restore` takes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupKey {
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgSummary {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub created_at: i64,
    pub members: u32,
    pub online: u32,
    pub channels: u32,
    pub storage_used: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewOrg {
    /// `[a-z0-9-]{2,32}`, permanent.
    pub slug: String,
    pub name: String,
    pub description: String,
}

/// The owner joins with this invite, from the Oniontato app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedOrg {
    pub org: OrgSummary,
    pub owner_invite: CreatedInvite,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgPatch {
    pub name: Option<String>,
    pub description: Option<String>,
}

/// Keys and values as `oniontato-policy` defines them. PUT changes only the keys it holds.
pub type PolicyValues = BTreeMap<String, serde_json::Value>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberRow {
    pub username: String,
    pub display_name: String,
    pub role: String,
    pub joined_at: i64,
    pub last_seen_at: i64,
    pub online: bool,
    pub suspended: bool,
    pub devices: u32,
    pub storage_used: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum MemberChange {
    SetRole { role: String },
    Suspend,
    Restore,
    Kick,
    Ban,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewInvite {
    pub ttl_hours: Option<u32>,
    pub uses: Option<u32>,
    pub role: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteRow {
    pub id: String,
    pub created_by: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub uses_left: u32,
    pub role: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedInvite {
    pub invite: InviteRow,
    /// `oniontato://join/…`; shown once.
    pub link: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelRow {
    pub id: String,
    pub name: String,
    pub topic: String,
    pub private: bool,
    pub announcement: bool,
    pub server_readable: bool,
    pub members: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewChannel {
    pub name: String,
    pub topic: String,
    pub private: bool,
    pub announcement: bool,
    pub server_readable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditRow {
    pub id: u64,
    pub at: i64,
    pub who: String,
    pub what: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRow {
    pub file: String,
    pub at: i64,
    pub size: u64,
}
