//! Pins the field numbers the dashboard and the server exchange, and the text of `server.json`.

use oniontato_admin_api::{
    AutomaticCertificate, CertificateFiles, DashboardAccess, ServerConfig, server_config,
};
use serde_json::json;

/// Every message and enum of the admin API, with its numbers. A number is never changed or used again.
const PINNED: &str = "\
ApiError message=1 field=2
Status version=1 started_at=2 server_key=3 addresses=4 local_only=5 connecting=6 online=7 problem=8 online_devices=9 active_calls=10 storage_used=11 disk_free=12 tunnel=13 led_here=14 people_in_calls=15 files_moving=16 worst=17 backups=18 router=19 address_private=20
BackupHealth place=1 folder=2 kit_saved=3
BackupKit text=1
BackupInfo at=1 schema=2 version=3 orgs=4
Check title=1 state=2 means=3 next=4 at=5
Health checks=1
LogLine n=1 at=2 level=3 target=4 text=5
LogLines lines=1 level=2
LogLevel level=1
Flow up=1 down=2
Split traffic=1 now=2 today=3 total=4
Sample n=1 flow=2
Timing median_us=1 p95_us=2 of=3
Live seconds=1 minutes=2 now=3 peak=4 today=5 total=6 splits=7 bandwidth_bps=8 messages_last_minute=9 connections=10 online_devices=11 sign_ins_refused=12 requests_limited=13 active_calls=14 people_in_calls=15 files_moving=16 undelivered=17 database_bytes=18 writes=19 answers=20 memory_bytes=21 cpu_percent=22 storage_used=23 disk_free=24 started_at=25 uptime_ms=26
WayChoice tunnel=1 origin=2 anywhere=3 keep_address_private=4
RouterStatus off=1 asking=2 unchecked=3 online=4 problem=5
TunnelStatus chosen=1 off=2 starting=3 online=4 problem=5 visit=6 address=7 address_changed=8
AutomaticCertificate contact_email=1
CertificateFiles cert=1 key=2
ServerConfig listen=1 domain=2 automatic=3 files=4 relay=5 call_port=6 max_orgs=7 data_dir=8 keep_disk_free=9 backup_folder=10 backup_every_hours=11 backup_keep=12 backup_encrypted=13 start_at_login=14 log_level=15 bandwidth_bps=16 keep_awake=17 dashboard_access=18 plain_http_for_others=19 proxy=20 public_origins=21 tunnel=22 direct=23 keep_address_private=24
OrgSummary slug=1 name=2 description=3 created_at=4 members=5 online=6 channels=7 storage_used=8
Orgs orgs=1
NewOrg slug=1 name=2 description=3
CreatedOrg org=1 owner_invite=2
OrgPatch name=1 description=2
PolicyValues settings=1
MemberRow username=1 display_name=2 role=3 joined_at=4 last_seen_at=5 online=6 suspended=7 devices=8 storage_used=9 kit_used=10
Members members=1
MemberChange set_role=1 moderate=2
NewInvite ttl_hours=1 uses=2 role=3
InviteRow id=1 created_by=2 created_at=3 expires_at=4 uses_left=5 role=6
Invites invites=1
CreatedInvite invite=1 link=2 warning=3
ChannelRow id=1 name=2 topic=3 private=4 announcement=5 server_readable=6 members=7
Channels channels=1
NewChannel name=1 topic=2 private=3 announcement=4 server_readable=5
AuditRow id=1 at=2 who=3 what=4
AuditLog entries=1
BackupRow file=1 at=2 size=3
Backups backups=1
BackupKey key=1
BackupPlace BACKUP_PLACE_SAME_DISK=0 BACKUP_PLACE_OTHER_DISK=1 BACKUP_PLACE_MISSING=2
CheckState CHECK_STATE_FINE=0 CHECK_STATE_LOOK=1 CHECK_STATE_BROKEN=2
Traffic TRAFFIC_MESSAGES=0 TRAFFIC_FILES=1 TRAFFIC_CALLS=2 TRAFFIC_OTHER=3 TRAFFIC_DIRECT=4 TRAFFIC_RELAY=5 TRAFFIC_TUNNEL=6
Tunnel TUNNEL_NONE=0 TUNNEL_CLOUDFLARE=1 TUNNEL_TAILSCALE=2
DashboardAccess DASHBOARD_ACCESS_THIS_COMPUTER=0 DASHBOARD_ACCESS_NETWORK=1
Direct DIRECT_OFF=0 DIRECT_HOME=1 DIRECT_ROUTER=2
";

#[test]
fn field_numbers_are_pinned() {
    let proto = concat!(env!("CARGO_MANIFEST_DIR"), "/proto");
    let protocol = concat!(env!("CARGO_MANIFEST_DIR"), "/../protocol/proto");
    let set = protox::compile(["oniontato/admin/v1/admin.proto"], [proto, protocol]).unwrap();
    let ours = set
        .file
        .iter()
        .find(|file| file.package() == "oniontato.admin.v1")
        .unwrap();
    let mut found = String::new();
    for message in &ours.message_type {
        found += message.name();
        for field in &message.field {
            found += &format!(" {}={}", field.name(), field.number());
        }
        found.push('\n');
    }
    for listed in &ours.enum_type {
        found += listed.name();
        for value in &listed.value {
            found += &format!(" {}={}", value.name(), value.number());
        }
        found.push('\n');
    }
    assert_eq!(found, PINNED);
}

#[test]
fn server_json_reads_as_written() {
    let automatic = server_config::Certificate::Automatic(AutomaticCertificate {
        contact_email: None,
    });
    let files = server_config::Certificate::Files(CertificateFiles {
        cert: "c.pem".into(),
        key: "k.pem".into(),
    });
    for (certificate, access, written, access_written) in [
        (
            None,
            DashboardAccess::ThisComputer,
            json!(null),
            "this_computer",
        ),
        (
            Some(automatic),
            DashboardAccess::Network,
            json!({"kind": "automatic", "contact_email": null}),
            "network",
        ),
        (
            Some(files),
            DashboardAccess::Network,
            json!({"kind": "files", "cert": "c.pem", "key": "k.pem"}),
            "network",
        ),
    ] {
        let config = ServerConfig {
            listen: "0.0.0.0:8443".into(),
            certificate,
            dashboard_access: access as i32,
            ..ServerConfig::default()
        };
        let json = serde_json::to_value(&config).unwrap();
        assert_eq!(json["certificate"], written);
        assert_eq!(json["dashboard_access"], access_written);
        assert_eq!(json["tunnel"], "none");
        assert_eq!(json["direct"], "off");
        assert_eq!(
            serde_json::from_value::<ServerConfig>(json).unwrap(),
            config
        );
    }
}
