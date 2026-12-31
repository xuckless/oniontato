//! Pins the JSON the dashboard and the server exchange.

use std::fmt::Debug;

use oniontato_admin_api::*;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

/// `value` writes exactly `expected`, and `expected` reads back as `value`.
fn pins<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: T, expected: Value) {
    assert_eq!(serde_json::to_value(&value).ok(), Some(expected.clone()));
    assert_eq!(serde_json::from_value::<T>(expected).ok(), Some(value));
}

fn org() -> OrgSummary {
    OrgSummary {
        slug: "home".into(),
        name: "Home".into(),
        description: String::new(),
        created_at: 1,
        members: 2,
        online: 1,
        channels: 3,
        storage_used: 4,
    }
}

fn org_json() -> Value {
    json!({"slug": "home", "name": "Home", "description": "", "created_at": 1, "members": 2, "online": 1,
           "channels": 3, "storage_used": 4})
}

fn invite() -> CreatedInvite {
    let invite = InviteRow {
        id: "ab".into(),
        created_by: "admin".into(),
        created_at: 1,
        expires_at: 2,
        uses_left: 1,
        role: "member".into(),
    };
    CreatedInvite {
        invite,
        link: "oniontato://join/x".into(),
    }
}

fn invite_json() -> Value {
    json!({"invite": {"id": "ab", "created_by": "admin", "created_at": 1, "expires_at": 2, "uses_left": 1,
                      "role": "member"},
           "link": "oniontato://join/x"})
}

#[test]
fn errors_may_leave_the_field_out() {
    pins(
        ApiError {
            message: "No.".into(),
            field: Some("slug".into()),
        },
        json!({"message": "No.", "field": "slug"}),
    );
    let read = serde_json::from_value::<ApiError>(json!({"message": "No."}));
    assert_eq!(
        read.ok(),
        Some(ApiError {
            message: "No.".into(),
            field: None
        })
    );
}

#[test]
fn status_and_reach() {
    pins(Reach::LocalOnly, json!({"state": "local_only"}));
    pins(Reach::Connecting, json!({"state": "connecting"}));
    pins(Reach::Online, json!({"state": "online"}));
    pins(
        Reach::Problem {
            message: "Port taken.".into(),
        },
        json!({"state": "problem", "message": "Port taken."}),
    );
    pins(
        Status {
            version: "0.2.0".into(),
            started_at: 1,
            server_key: "00ff".into(),
            addresses: vec!["127.0.0.1:8443".into()],
            reach: Reach::Online,
            online_devices: 2,
            active_calls: 0,
            storage_used: 3,
            disk_free: 4,
        },
        json!({"version": "0.2.0", "started_at": 1, "server_key": "00ff", "addresses": ["127.0.0.1:8443"],
               "reach": {"state": "online"}, "online_devices": 2, "active_calls": 0, "storage_used": 3,
               "disk_free": 4}),
    );
}

#[test]
fn server_config() {
    pins(Certificate::None, json!({"kind": "none"}));
    pins(
        Certificate::Automatic {
            contact_email: None,
        },
        json!({"kind": "automatic", "contact_email": null}),
    );
    pins(
        Certificate::Files {
            cert: "c.pem".into(),
            key: "k.pem".into(),
        },
        json!({"kind": "files", "cert": "c.pem", "key": "k.pem"}),
    );
    pins(
        ServerConfig {
            listen: "0.0.0.0:8443".into(),
            domain: Some("chat.example.com".into()),
            certificate: Certificate::None,
            relay: None,
            call_port: 3478,
            max_orgs: 1,
            data_dir: "/data".into(),
            keep_disk_free: 5,
            bandwidth_bps: 8,
            keep_awake: true,
            dashboard_access: DashboardAccess::Network,
            plain_http_for_others: true,
            backups: BackupConfig {
                folder: None,
                every_hours: 24,
                keep: 7,
                encrypted: false,
            },
            start_at_login: true,
            log_level: "info".into(),
        },
        json!({"listen": "0.0.0.0:8443", "domain": "chat.example.com", "certificate": {"kind": "none"},
               "relay": null, "call_port": 3478, "max_orgs": 1, "data_dir": "/data", "keep_disk_free": 5,
               "bandwidth_bps": 8, "keep_awake": true, "dashboard_access": "network", "plain_http_for_others": true,
               "backups": {"folder": null, "every_hours": 24, "keep": 7, "encrypted": false}, "start_at_login": true,
               "log_level": "info"}),
    );
}

#[test]
fn orgs_and_invites() {
    pins(org(), org_json());
    pins(
        NewOrg {
            slug: "home".into(),
            name: "Home".into(),
            description: String::new(),
        },
        json!({"slug": "home", "name": "Home", "description": ""}),
    );
    pins(
        CreatedOrg {
            org: org(),
            owner_invite: invite(),
        },
        json!({"org": org_json(), "owner_invite": invite_json()}),
    );
    pins(invite(), invite_json());
    pins(
        NewInvite {
            ttl_hours: Some(1),
            uses: None,
            role: None,
        },
        json!({"ttl_hours": 1, "uses": null, "role": null}),
    );
    // A patch names only what changes.
    let patch = serde_json::from_value::<OrgPatch>(json!({"name": "New"}));
    assert_eq!(
        patch.ok(),
        Some(OrgPatch {
            name: Some("New".into()),
            description: None
        })
    );
    assert_eq!(
        serde_json::from_value::<OrgPatch>(json!({})).ok(),
        Some(OrgPatch::default())
    );
}

#[test]
fn policy_values_keep_their_types() {
    let values = PolicyValues::from([
        ("files.enabled".to_owned(), json!(false)),
        ("files.max_bytes".to_owned(), json!(1_048_576)),
        ("calls.route".to_owned(), json!("server")),
    ]);
    pins(
        values,
        json!({"files.enabled": false, "files.max_bytes": 1_048_576, "calls.route": "server"}),
    );
}

#[test]
fn members() {
    pins(
        MemberChange::SetRole {
            role: "admin".into(),
        },
        json!({"do": "set_role", "role": "admin"}),
    );
    pins(MemberChange::Suspend, json!({"do": "suspend"}));
    pins(MemberChange::Restore, json!({"do": "restore"}));
    pins(MemberChange::Kick, json!({"do": "kick"}));
    pins(MemberChange::Ban, json!({"do": "ban"}));
    pins(
        MemberRow {
            username: "ann".into(),
            display_name: "Ann".into(),
            role: "owner".into(),
            joined_at: 1,
            last_seen_at: 2,
            online: true,
            suspended: false,
            devices: 1,
            storage_used: 0,
        },
        json!({"username": "ann", "display_name": "Ann", "role": "owner", "joined_at": 1, "last_seen_at": 2,
               "online": true, "suspended": false, "devices": 1, "storage_used": 0}),
    );
}

#[test]
fn channels_audit_and_backups() {
    pins(
        ChannelRow {
            id: "01".into(),
            name: "general".into(),
            topic: String::new(),
            private: false,
            announcement: false,
            server_readable: false,
            members: 2,
        },
        json!({"id": "01", "name": "general", "topic": "", "private": false, "announcement": false,
               "server_readable": false, "members": 2}),
    );
    pins(
        NewChannel {
            name: "news".into(),
            topic: "t".into(),
            private: true,
            announcement: true,
            server_readable: false,
        },
        json!({"name": "news", "topic": "t", "private": true, "announcement": true, "server_readable": false}),
    );
    pins(
        AuditRow {
            id: 1,
            at: 2,
            who: "ann".into(),
            what: "Created an org.".into(),
        },
        json!({"id": 1, "at": 2, "who": "ann", "what": "Created an org."}),
    );
    pins(
        BackupRow {
            file: "a.bak".into(),
            at: 1,
            size: 2,
        },
        json!({"file": "a.bak", "at": 1, "size": 2}),
    );
}
