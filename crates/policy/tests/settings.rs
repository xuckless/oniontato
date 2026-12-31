use std::collections::{BTreeMap, BTreeSet};

use oniontato_policy::{
    EnforcedBy, GRANTS, Group, IpRange, Policy, SETTINGS, Value, Who, find, keys, version,
};
use oniontato_protocol::Role;

const DOCS: &str = include_str!("../../../docs/org-settings.md");

/// Each row of the docs table, and the settings it stands for.
const ROWS: &[(&str, &str)] = &[
    (
        "Org name, icon, banner, description",
        "org.name org.icon org.banner org.description",
    ),
    ("Accent colour", "org.accent_colour"),
    (
        "Welcome message, rules to accept",
        "joining.welcome_message joining.rules",
    ),
    ("Join mode: invite only / approval / open", "joining.mode"),
    (
        "Who may invite: owner / admins / everyone",
        "joining.who_may_invite",
    ),
    ("Invite lifetime", "joining.invite_ttl_hours"),
    ("Uses per invite", "joining.invite_uses"),
    ("Open invites per member", "joining.open_invites_per_member"),
    ("Role given on joining", "joining.default_role"),
    ("Maximum members", "joining.max_members"),
    (
        "Allowed email domains (needs email)",
        "joining.allowed_email_domains",
    ),
    (
        "Guests allowed; guest lifetime",
        "joining.guests_allowed joining.guest_ttl_days",
    ),
    ("Reserved usernames", "joining.reserved_usernames"),
    (
        "Members may change display name / avatar",
        "joining.change_display_name joining.change_avatar",
    ),
    (
        "Member directory visible to: all / shared channels / admins",
        "joining.directory_visibility",
    ),
    (
        "Custom roles and their permissions",
        "channels.custom_roles",
    ),
    ("Who may create channels", "channels.who_may_create"),
    (
        "Who may create group chats",
        "channels.who_may_create_groups",
    ),
    ("Group chat size", "channels.max_group_members"),
    (
        "Channels / groups per org",
        "channels.max_channels channels.max_groups",
    ),
    (
        "Announcement channels (only some may post)",
        "channels.announcements_allowed",
    ),
    ("Private channels", "channels.private_allowed"),
    (
        "Default channels for new members",
        "channels.default_channels",
    ),
    (
        "Who may mention everyone",
        "channels.who_may_mention_everyone",
    ),
    (
        "Direct messages: everyone / shared channels / off",
        "channels.direct_messages",
    ),
    ("Maximum message size", "messages.max_bytes"),
    ("Messages per minute, per member", "messages.per_minute"),
    ("Slow mode, per channel", "messages.slow_mode_ms"),
    (
        "Editing allowed; time window",
        "messages.editing messages.edit_window_ms",
    ),
    (
        "Deleting own messages; time window",
        "messages.deleting messages.delete_window_ms",
    ),
    (
        "Moderators may remove others' messages",
        "messages.moderator_removal",
    ),
    (
        "Disappearing messages: off / optional / forced",
        "messages.disappearing",
    ),
    (
        "Disappearing timer: default, shortest, longest",
        "messages.disappear_default_ms messages.disappear_min_ms messages.disappear_max_ms",
    ),
    (
        "Reactions, replies, threads",
        "messages.reactions messages.replies messages.threads",
    ),
    ("Pins per channel", "messages.pins_per_channel"),
    (
        "Link previews (made by the sender)",
        "messages.link_previews",
    ),
    (
        "Read receipts: off / optional / on",
        "messages.read_receipts",
    ),
    (
        "Typing indicators, presence",
        "messages.typing_indicators messages.presence",
    ),
    ("Blocked words", "messages.blocked_words"),
    (
        "Forwarding, copying text",
        "messages.forwarding messages.copying",
    ),
    ("File sharing", "files.enabled"),
    ("Largest file", "files.max_bytes"),
    ("Upload per member per day", "files.upload_per_day_bytes"),
    (
        "Download per member per day",
        "files.download_per_day_bytes",
    ),
    (
        "Upload / download speed per member",
        "files.upload_speed_bps files.download_speed_bps",
    ),
    (
        "Storage per member / for the org",
        "files.storage_per_member_bytes files.storage_per_org_bytes",
    ),
    ("When full: refuse / delete oldest", "files.when_full"),
    ("Files expire after", "files.expire_days"),
    (
        "Allowed / blocked file types",
        "files.allowed_types files.blocked_types",
    ),
    (
        "Remove photo location data before sending",
        "files.strip_location",
    ),
    ("Image and video quality cap", "files.media_quality"),
    ("Automatic download limit", "files.auto_download_max_bytes"),
    (
        "Voice, video, screen sharing",
        "calls.voice calls.video calls.screen_sharing",
    ),
    (
        "Who may start group calls",
        "calls.who_may_start_group_calls",
    ),
    ("People per call", "calls.max_participants"),
    ("Calls at once", "calls.max_concurrent"),
    ("Longest call", "calls.max_duration_ms"),
    (
        "Video resolution / frame rate cap",
        "calls.max_video_height calls.max_video_fps",
    ),
    (
        "Bandwidth per call through the server",
        "calls.relay_bandwidth_bps",
    ),
    (
        "Route: peer to peer allowed / always through the server (hides IPs)",
        "calls.route",
    ),
    ("Screen audio", "calls.screen_audio"),
    (
        "In-call capture; tell the person captured",
        "calls.capture calls.capture_notice",
    ),
    (
        "Server-readable channels allowed (see architecture-v2)",
        "security.readable_channels",
    ),
    ("Who may create them", "security.who_may_create_readable"),
    (
        "Post-quantum suite required",
        "security.require_post_quantum",
    ),
    (
        "Warn or block when a contact's key changes",
        "security.key_change",
    ),
    ("Devices per member", "security.devices_per_member"),
    (
        "New device needs admin approval",
        "security.device_approval",
    ),
    (
        "Session length; sign out when idle",
        "security.session_hours security.idle_sign_out_hours",
    ),
    ("App lock required (biometric or PIN)", "security.app_lock"),
    ("Web client allowed", "security.web_client"),
    (
        "Oldest client version allowed",
        "security.min_client_version",
    ),
    (
        "Allowed / blocked IP ranges",
        "security.allowed_ips security.blocked_ips",
    ),
    ("Failed sign-in limit", "security.failed_sign_ins_per_hour"),
    (
        "Notification text: full / sender only / hidden",
        "security.notification_text",
    ),
    (
        "Least strict privacy level: Standard / Private",
        "security.min_privacy",
    ),
    ("Pad message sizes", "security.pad_messages"),
    (
        "Keep undelivered E2EE messages",
        "retention.undelivered_days",
    ),
    (
        "Keep server-readable history",
        "retention.readable_history_days",
    ),
    (
        "Keep unanswered join requests",
        "retention.join_request_days",
    ),
    ("Last seen stored", "retention.last_seen"),
    (
        "Audit log; how long kept",
        "retention.audit_log retention.audit_log_days",
    ),
    (
        "Access log with IPs; how long kept",
        "retention.access_log retention.access_log_days",
    ),
    (
        "When a member leaves: keep / erase their data",
        "retention.on_leave",
    ),
    (
        "Members may export / delete their account",
        "retention.member_export retention.member_delete",
    ),
    ("Block, mute, time out, kick, ban", "moderation.actions"),
    ("Reports go to: owner / moderators", "moderation.reports_to"),
    (
        "Report includes the reported message (reporter agrees)",
        "moderation.report_includes_message",
    ),
    (
        "New-member limits: posting, files, links, for how long",
        "moderation.new_member_limits_hours",
    ),
    (
        "Public address; certificate: automatic / own",
        "server.address server.certificate",
    ),
    ("Oniontato relay address", "server.relay"),
    ("HTTP and call ports", "server.http_port server.call_port"),
    (
        "Who may create orgs; how many",
        "server.who_may_create_orgs server.max_orgs",
    ),
    (
        "Data folder; disk space to keep free",
        "server.data_dir server.keep_disk_free_bytes",
    ),
    ("Total bandwidth cap", "server.bandwidth_bps"),
    (
        "Backups: folder, how often, how many, encrypted",
        "server.backup_folder server.backup_every_hours server.backup_keep server.backup_encrypted",
    ),
    (
        "Start at login; keep the computer awake",
        "server.start_at_login server.keep_awake",
    ),
    ("Updates: automatic / ask", "server.updates"),
    (
        "Dashboard reachable from: this computer / network",
        "server.dashboard_access",
    ),
    ("Log level, metrics", "server.log_level server.metrics"),
    ("Crash reports to the project", "server.crash_reports"),
    (
        "Private links allowed; which orgs",
        "connections.private_links connections.linked_orgs",
    ),
    ("Public mesh groups joined", "connections.mesh_groups"),
    ("Per link: messages, calls, files", "connections.link_scope"),
    (
        "Members visible to linked orgs",
        "connections.members_opt_in",
    ),
    (
        "First contact from outside: request / allowed / blocked",
        "connections.first_contact",
    ),
    ("Blocked orgs", "connections.blocked_orgs"),
];

#[test]
fn keys_are_unique_and_named_well() {
    let mut seen = BTreeSet::new();
    for setting in SETTINGS {
        assert!(seen.insert(setting.key), "{} twice", setting.key);
        assert!(
            setting
                .key
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '.' || c == '_'),
            "{}",
            setting.key
        );
        assert!(
            !setting.label.is_empty() && setting.help.ends_with('.'),
            "{}",
            setting.key
        );
    }
}

#[test]
fn defaults_are_valid_and_the_default_policy_is_consistent() {
    for setting in SETTINGS {
        assert_eq!(
            setting.validate(&setting.default.into()),
            Ok(()),
            "{}",
            setting.key
        );
    }
    let mut policy = Policy::default();
    let org = policy.effective();
    assert_eq!(policy.apply(org), Ok(()));
}

#[test]
fn the_docs_table_and_the_list_agree() {
    let rows: BTreeMap<&str, &str> = ROWS.iter().copied().collect();
    let mut group = None;
    let mut seen_rows = BTreeSet::new();
    let mut seen_keys = BTreeSet::new();
    for line in DOCS.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            let name = heading.split(" (").next().unwrap_or(heading);
            group = Group::ALL.into_iter().find(|group| group.label() == name);
            assert!(group.is_some(), "unknown section {heading}");
            continue;
        }
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() != 6
            || cells[1] == "Setting"
            || cells[1].starts_with('-')
            || cells[1].is_empty()
        {
            continue;
        }
        let (name, by) = (cells[1], cells[3]);
        let listed = rows
            .get(name)
            .unwrap_or_else(|| panic!("docs row without settings: {name}"));
        assert!(seen_rows.insert(name), "{name} twice in the docs");
        for key in listed.split_whitespace() {
            let setting = find(key).unwrap_or_else(|| panic!("no setting {key}"));
            assert!(seen_keys.insert(setting.key), "{key} in two rows");
            assert_eq!(Some(setting.group), group, "{key}: group");
            // Nothing may claim to work that is not built: links between orgs, email, updates and crash reports. The
            // server's own settings are in its `ServerConfig`; no org's policy acts on them.
            let elsewhere = matches!(setting.group, Group::Connections | Group::Server)
                || setting.key == keys::JOINING_ALLOWED_EMAIL_DOMAINS;
            assert!(!(elsewhere && setting.works), "{key} claims to work");
            let expected = match by {
                // The row says S, but the server can't see inside a call.
                _ if key == keys::CALLS_SCREEN_SHARING => EnforcedBy::Client,
                "S" => EnforcedBy::Server,
                "C" => EnforcedBy::Client,
                "E" => EnforcedBy::ServerWhenReadable,
                other => panic!("{name}: enforced by {other}"),
            };
            assert_eq!(setting.enforced_by, expected, "{key}: enforced by");
        }
    }
    assert_eq!(seen_rows.len(), ROWS.len(), "a row left the docs");
    assert_eq!(
        seen_keys.len(),
        SETTINGS.len(),
        "a setting is in no docs row"
    );
}

#[test]
fn getters_answer_set_values_then_defaults() {
    let mut policy = Policy::default();
    assert_eq!(policy.number(keys::FILES_MAX_BYTES), 100 * 1024 * 1024);
    assert_eq!(policy.limit(keys::JOINING_MAX_MEMBERS), None);
    assert_eq!(policy.list(keys::CHANNELS_DEFAULT_CHANNELS), ["general"]);
    assert_eq!(policy.who(keys::CHANNELS_WHO_MAY_CREATE), Who::Admins);
    assert!(Who::Admins.allows(Role::Owner) && !Who::Admins.allows(Role::Moderator));
    assert!(!Who::Everyone.allows(Role::Guest));

    assert_eq!(
        policy.set(keys::JOINING_MAX_MEMBERS, Value::Number(20)),
        Ok(())
    );
    assert_eq!(policy.limit(keys::JOINING_MAX_MEMBERS), Some(20));
    // A stored value that no longer fits answers the default.
    policy
        .values
        .insert(keys::FILES_ENABLED.to_owned(), Value::Number(0));
    assert!(policy.flag(keys::FILES_ENABLED));
}

#[test]
fn bad_changes_are_refused_and_change_nothing() {
    let mut policy = Policy::default();
    let bad = [
        ("nope", Value::Flag(true)),
        (keys::SERVER_HTTP_PORT, Value::Number(80)),
        (keys::FILES_ENABLED, Value::Number(1)),
        (keys::CALLS_MAX_PARTICIPANTS, Value::Number(1)),
        (keys::CALLS_ROUTE, Value::Text("tor".into())),
        (keys::ORG_NAME, Value::Text("x".repeat(65))),
        (keys::ORG_ICON, Value::Text("icon.png".into())),
        (keys::ORG_ACCENT_COLOUR, Value::Text("violet".into())),
        (keys::SECURITY_MIN_CLIENT_VERSION, Value::Text("new".into())),
        (
            keys::SECURITY_ALLOWED_IPS,
            Value::Text("10.0.0.0/8, home".into()),
        ),
        (
            keys::SECURITY_BLOCKED_IPS,
            Value::Text("10.0.0.0/33".into()),
        ),
        (
            keys::MESSAGES_DISAPPEAR_MIN_MS,
            Value::Number(100 * 24 * 3_600_000),
        ),
    ];
    for (key, value) in bad {
        let good = (keys::FILES_ENABLED.to_owned(), Value::Flag(false));
        let error = policy
            .apply([good, (key.to_owned(), value)])
            .map_err(|error| error.key().to_owned());
        assert_eq!(error, Err(key.to_owned()));
        assert_eq!(policy, Policy::default());
    }
}

#[test]
fn wire_round_trips() {
    let mut policy = Policy::default();
    assert_eq!(
        policy.apply([
            (keys::CALLS_MAX_PARTICIPANTS.to_owned(), Value::Number(4)),
            (
                keys::CALLS_ROUTE.to_owned(),
                Value::Text("server".to_owned())
            ),
            (keys::FILES_ENABLED.to_owned(), Value::Flag(false)),
        ]),
        Ok(())
    );

    let mut wire = policy.to_wire();
    assert_eq!(Policy::from_wire(&wire), policy);
    let mut other = Policy::default();
    assert_eq!(other.apply_wire(&wire), Ok(()));
    assert_eq!(other, policy);

    wire.push(oniontato_protocol::Setting {
        key: "future.thing".into(),
        value: None,
    });
    assert_eq!(Policy::from_wire(&wire), policy);
    assert!(other.apply_wire(&wire).is_err());
}

#[test]
fn versions_compare_by_number() {
    for (text, read) in [
        ("1.2.3", Some([1, 2, 3])),
        ("0.10", Some([0, 10, 0])),
        ("1", None),
        ("1.2.3.4", None),
        ("1.2.x", None),
        ("", None),
    ] {
        assert_eq!(version(text), read, "{text}");
    }
    assert!(version("0.10.0") > version("0.9.9"));
}

#[test]
fn address_ranges_hold_what_they_say() {
    for (range, address, inside) in [
        ("203.0.113.0/24", "203.0.113.9", true),
        ("203.0.113.0/24", "203.0.114.9", false),
        ("203.0.113.7", "203.0.113.7", true),
        ("203.0.113.7", "203.0.113.8", false),
        ("0.0.0.0/0", "1.2.3.4", true),
        ("0.0.0.0/0", "::1", false),
        ("10.0.0.0/8", "::ffff:10.1.2.3", true),
        ("2001:db8::/32", "2001:db8:1::1", true),
        ("2001:db8::/32", "2001:db9::1", false),
        ("::/0", "2001:db9::1", true),
    ] {
        let read = IpRange::parse(range).unwrap();
        assert_eq!(
            read.contains(address.parse().unwrap()),
            inside,
            "{address} in {range}"
        );
    }
    for bad in ["", "home", "1.2.3.4/33", "1.2.3/8", "::/129", "1.2.3.4/-1"] {
        assert_eq!(IpRange::parse(bad), None, "{bad}");
    }
}

#[test]
fn blocked_addresses_stay_out_and_a_list_of_allowed_ones_is_the_whole_list() {
    for (allowed, blocked, address, admitted) in [
        ("", "", "1.2.3.4", true),
        ("10.0.0.0/8", "", "10.1.1.1", true),
        ("10.0.0.0/8", "", "1.2.3.4", false),
        ("", "1.2.3.0/24, 5.6.7.8", "5.6.7.8", false),
        ("10.0.0.0/8", "10.1.0.0/16", "10.1.1.1", false),
        ("10.0.0.0/8", "10.1.0.0/16", "10.2.1.1", true),
    ] {
        let mut policy = Policy::default();
        for (key, value) in [
            (keys::SECURITY_ALLOWED_IPS, allowed),
            (keys::SECURITY_BLOCKED_IPS, blocked),
        ] {
            policy.set(key, Value::Text(value.into())).unwrap();
        }
        assert_eq!(
            policy.admits(address.parse().unwrap()),
            admitted,
            "{address}, allowed {allowed:?}, blocked {blocked:?}"
        );
    }
}

#[test]
fn a_custom_role_adds_only_what_can_be_granted_and_only_while_they_are_on() {
    let mut policy = Policy::default();
    let grants = [keys::CHANNELS_WHO_MAY_CREATE.to_owned()];
    let may = |policy: &Policy, key| policy.allows(key, Role::Member, &grants);
    assert!(!may(&policy, keys::CHANNELS_WHO_MAY_CREATE));
    policy
        .set(keys::CHANNELS_CUSTOM_ROLES, Value::Flag(true))
        .unwrap();
    assert!(may(&policy, keys::CHANNELS_WHO_MAY_CREATE));
    assert!(!may(&policy, keys::JOINING_WHO_MAY_INVITE));
    assert!(!GRANTS.contains(&keys::SECURITY_WHO_MAY_CREATE_READABLE));
}
