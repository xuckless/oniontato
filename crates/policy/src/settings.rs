//! Generated once from the list in `docs/org-settings.md`; edit by hand from here on. Tests keep the two the same.

use crate::{
    DAY_MS, DefaultValue, EnforcedBy, GIB, Group, HOUR_MS, KIB, Kind, MIB, MINUTE_MS, Setting,
    Unit, choices::*,
};

settings! {
    ORG_NAME = "org.name", Joining, Server, true,
        "Org name",
        "The name people see for this org.",
        Kind::Text { max_chars: 64 }, DefaultValue::Text("");
    ORG_ICON = "org.icon", Joining, Server, true,
        "Icon",
        "The picture shown in the org band.",
        Kind::Picture, DefaultValue::Text("");
    ORG_BANNER = "org.banner", Joining, Server, true,
        "Banner",
        "The picture shown at the top of the org.",
        Kind::Picture, DefaultValue::Text("");
    ORG_DESCRIPTION = "org.description", Joining, Server, true,
        "Description",
        "A short text about what this org is for.",
        Kind::Text { max_chars: 500 }, DefaultValue::Text("");
    ORG_ACCENT_COLOUR = "org.accent_colour", Joining, Client, false,
        "Accent colour",
        "The colour apps use for this org, as #RRGGBB.",
        Kind::Text { max_chars: 7 }, DefaultValue::Text("#7A4E9C");
    JOINING_WELCOME_MESSAGE = "joining.welcome_message", Joining, Server, true,
        "Welcome message",
        "Shown to people when they join.",
        Kind::Text { max_chars: 2000 }, DefaultValue::Text("");
    JOINING_RULES = "joining.rules", Joining, Server, true,
        "Rules to accept",
        "People must accept these rules before they join.",
        Kind::Text { max_chars: 4000 }, DefaultValue::Text("");
    JOINING_MODE = "joining.mode", Joining, Server, true,
        "Join mode",
        "Invite only; anyone may ask and an admin decides; or anyone may join. An invite always works. Where anyone may join, a banned person can come back with a new account.",
        Kind::Choice(JOIN_MODES), DefaultValue::Text("invite");
    JOINING_WHO_MAY_INVITE = "joining.who_may_invite", Joining, Server, true,
        "Who may invite",
        "The lowest role that can make invite links.",
        Kind::Choice(WHO), DefaultValue::Text("admins");
    JOINING_INVITE_TTL_HOURS = "joining.invite_ttl_hours", Joining, Server, true,
        "Invite lifetime",
        "How long a new invite link stays valid.",
        Kind::Number { min: 1, max: 8760, unit: Unit::Hours }, DefaultValue::Number(168);
    JOINING_INVITE_USES = "joining.invite_uses", Joining, Server, true,
        "Uses per invite",
        "How many people can join with one invite link.",
        Kind::Number { min: 1, max: 1000, unit: Unit::Count }, DefaultValue::Number(1);
    JOINING_OPEN_INVITES_PER_MEMBER = "joining.open_invites_per_member", Joining, Server, true,
        "Open invites per member",
        "How many unused invites one member can have; 0 means no limit.",
        Kind::Number { min: 0, max: 1000, unit: Unit::Count }, DefaultValue::Number(10);
    JOINING_DEFAULT_ROLE = "joining.default_role", Joining, Server, true,
        "Role given on joining",
        "The role an invite gives when none is chosen.",
        Kind::Choice(JOIN_ROLES), DefaultValue::Text("member");
    JOINING_MAX_MEMBERS = "joining.max_members", Joining, Server, true,
        "Maximum members",
        "How many accounts the org can have; 0 means no limit.",
        Kind::Number { min: 0, max: 100_000, unit: Unit::Count }, DefaultValue::Number(0);
    JOINING_ALLOWED_EMAIL_DOMAINS = "joining.allowed_email_domains", Joining, Server, false,
        "Allowed email domains",
        "Only these email domains may join, separated by commas; empty turns this off.",
        Kind::Text { max_chars: 2000 }, DefaultValue::Text("");
    JOINING_GUESTS_ALLOWED = "joining.guests_allowed", Joining, Server, true,
        "Guests allowed",
        "Lets people join for a limited time with fewer rights.",
        Kind::Flag, DefaultValue::Flag(false);
    JOINING_GUEST_TTL_DAYS = "joining.guest_ttl_days", Joining, Server, true,
        "Guest lifetime",
        "How long a guest account lasts.",
        Kind::Number { min: 1, max: 365, unit: Unit::Days }, DefaultValue::Number(7);
    JOINING_RESERVED_USERNAMES = "joining.reserved_usernames", Joining, Server, true,
        "Reserved usernames",
        "Names nobody can register, separated by commas.",
        Kind::Text { max_chars: 4000 }, DefaultValue::Text("admin,administrator,owner,system,support,everyone,here");
    JOINING_CHANGE_DISPLAY_NAME = "joining.change_display_name", Joining, Server, true,
        "Members may change display name",
        "Lets members change the name others see.",
        Kind::Flag, DefaultValue::Flag(true);
    JOINING_CHANGE_AVATAR = "joining.change_avatar", Joining, Server, true,
        "Members may change avatar",
        "Lets members change their picture.",
        Kind::Flag, DefaultValue::Flag(true);
    JOINING_DIRECTORY_VISIBILITY = "joining.directory_visibility", Joining, Server, true,
        "Member directory visible to",
        "Who can see the list of members.",
        Kind::Choice(DIRECTORY), DefaultValue::Text("all");
    CHANNELS_CUSTOM_ROLES = "channels.custom_roles", Channels, Server, true,
        "Custom roles",
        "Lets the org define its own roles and permissions.",
        Kind::Flag, DefaultValue::Flag(false);
    CHANNELS_WHO_MAY_CREATE = "channels.who_may_create", Channels, Server, true,
        "Who may create channels",
        "The lowest role that can create channels.",
        Kind::Choice(WHO), DefaultValue::Text("admins");
    CHANNELS_WHO_MAY_CREATE_GROUPS = "channels.who_may_create_groups", Channels, Server, true,
        "Who may create group chats",
        "The lowest role that can start a group chat.",
        Kind::Choice(WHO), DefaultValue::Text("everyone");
    CHANNELS_MAX_GROUP_MEMBERS = "channels.max_group_members", Channels, Server, true,
        "Group chat size",
        "The most people one group chat can hold.",
        Kind::Number { min: 2, max: 500, unit: Unit::Count }, DefaultValue::Number(50);
    CHANNELS_MAX_CHANNELS = "channels.max_channels", Channels, Server, true,
        "Channels per org",
        "The most channels the org can have.",
        Kind::Number { min: 1, max: 10_000, unit: Unit::Count }, DefaultValue::Number(200);
    CHANNELS_MAX_GROUPS = "channels.max_groups", Channels, Server, true,
        "Group chats per org",
        "The most group chats the org can have; 0 means no limit.",
        Kind::Number { min: 0, max: 100_000, unit: Unit::Count }, DefaultValue::Number(0);
    CHANNELS_ANNOUNCEMENTS_ALLOWED = "channels.announcements_allowed", Channels, Server, true,
        "Announcement channels",
        "Allows channels where only moderators and up can post.",
        Kind::Flag, DefaultValue::Flag(true);
    CHANNELS_PRIVATE_ALLOWED = "channels.private_allowed", Channels, Server, true,
        "Private channels",
        "Allows channels that people join only by being added.",
        Kind::Flag, DefaultValue::Flag(true);
    CHANNELS_DEFAULT_CHANNELS = "channels.default_channels", Channels, Server, true,
        "Default channels",
        "Channels new members join automatically, separated by commas.",
        Kind::Text { max_chars: 1000 }, DefaultValue::Text("general");
    CHANNELS_WHO_MAY_MENTION_EVERYONE = "channels.who_may_mention_everyone", Channels, Client, true,
        "Who may mention everyone",
        "The lowest role whose @everyone notifies people.",
        Kind::Choice(WHO), DefaultValue::Text("admins");
    CHANNELS_DIRECT_MESSAGES = "channels.direct_messages", Channels, Server, true,
        "Direct messages",
        "Who members can message directly.",
        Kind::Choice(DIRECT), DefaultValue::Text("everyone");
    MESSAGES_MAX_BYTES = "messages.max_bytes", Messages, Server, true,
        "Maximum message size",
        "The largest message text a member can send.",
        Kind::Number { min: 1024, max: 256 * KIB, unit: Unit::Bytes }, DefaultValue::Number(16 * KIB);
    MESSAGES_PER_MINUTE = "messages.per_minute", Messages, Server, true,
        "Messages per minute",
        "How many messages one member can send in a minute.",
        Kind::Number { min: 1, max: 600, unit: Unit::Count }, DefaultValue::Number(60);
    MESSAGES_SLOW_MODE_MS = "messages.slow_mode_ms", Messages, Server, true,
        "Slow mode",
        "The wait between two messages from one member in a channel; 0 turns it off. Moderators don't wait.",
        Kind::Number { min: 0, max: 6 * HOUR_MS, unit: Unit::Milliseconds }, DefaultValue::Number(0);
    MESSAGES_EDITING = "messages.editing", Messages, Client, true,
        "Editing allowed",
        "Lets people edit their own messages.",
        Kind::Flag, DefaultValue::Flag(true);
    MESSAGES_EDIT_WINDOW_MS = "messages.edit_window_ms", Messages, Client, true,
        "Edit time window",
        "How long after sending a message can be edited; 0 means always.",
        Kind::Number { min: 0, max: 365 * DAY_MS, unit: Unit::Milliseconds }, DefaultValue::Number(0);
    MESSAGES_DELETING = "messages.deleting", Messages, Client, true,
        "Deleting own messages",
        "Lets people delete their own messages.",
        Kind::Flag, DefaultValue::Flag(true);
    MESSAGES_DELETE_WINDOW_MS = "messages.delete_window_ms", Messages, Client, true,
        "Delete time window",
        "How long after sending a message can be deleted; 0 means always.",
        Kind::Number { min: 0, max: 365 * DAY_MS, unit: Unit::Milliseconds }, DefaultValue::Number(0);
    MESSAGES_MODERATOR_REMOVAL = "messages.moderator_removal", Messages, Server, true,
        "Moderators may remove messages",
        "Lets moderators remove other people's messages.",
        Kind::Flag, DefaultValue::Flag(true);
    MESSAGES_DISAPPEARING = "messages.disappearing", Messages, Client, true,
        "Disappearing messages",
        "Whether messages can, or must, vanish after a time.",
        Kind::Choice(DISAPPEARING), DefaultValue::Text("optional");
    MESSAGES_DISAPPEAR_DEFAULT_MS = "messages.disappear_default_ms", Messages, Client, true,
        "Default disappearing timer",
        "The timer used when disappearing messages are turned on.",
        Kind::Number { min: 1000, max: 365 * DAY_MS, unit: Unit::Milliseconds }, DefaultValue::Number(7 * DAY_MS);
    MESSAGES_DISAPPEAR_MIN_MS = "messages.disappear_min_ms", Messages, Client, true,
        "Shortest disappearing timer",
        "The shortest timer anyone can choose.",
        Kind::Number { min: 1000, max: 365 * DAY_MS, unit: Unit::Milliseconds }, DefaultValue::Number(MINUTE_MS);
    MESSAGES_DISAPPEAR_MAX_MS = "messages.disappear_max_ms", Messages, Client, true,
        "Longest disappearing timer",
        "The longest timer anyone can choose.",
        Kind::Number { min: 1000, max: 365 * DAY_MS, unit: Unit::Milliseconds }, DefaultValue::Number(90 * DAY_MS);
    MESSAGES_REACTIONS = "messages.reactions", Messages, Client, true,
        "Reactions",
        "Lets people react to messages with emoji.",
        Kind::Flag, DefaultValue::Flag(true);
    MESSAGES_REPLIES = "messages.replies", Messages, Client, true,
        "Replies",
        "Lets people reply to a particular message.",
        Kind::Flag, DefaultValue::Flag(true);
    MESSAGES_THREADS = "messages.threads", Messages, Client, true,
        "Threads",
        "Lets replies form their own side conversation.",
        Kind::Flag, DefaultValue::Flag(false);
    MESSAGES_PINS_PER_CHANNEL = "messages.pins_per_channel", Messages, Server, true,
        "Pins per channel",
        "The most messages that can be pinned in one channel.",
        Kind::Number { min: 0, max: 500, unit: Unit::Count }, DefaultValue::Number(50);
    MESSAGES_LINK_PREVIEWS = "messages.link_previews", Messages, Client, false,
        "Link previews",
        "The sender's app makes a preview of links.",
        Kind::Flag, DefaultValue::Flag(false);
    MESSAGES_READ_RECEIPTS = "messages.read_receipts", Messages, Client, true,
        "Read receipts",
        "Whether people can see that their messages were read.",
        Kind::Choice(RECEIPTS), DefaultValue::Text("optional");
    MESSAGES_TYPING_INDICATORS = "messages.typing_indicators", Messages, Server, true,
        "Typing indicators",
        "Shows when someone is typing.",
        Kind::Flag, DefaultValue::Flag(true);
    MESSAGES_PRESENCE = "messages.presence", Messages, Server, true,
        "Presence",
        "Shows who is online.",
        Kind::Flag, DefaultValue::Flag(true);
    MESSAGES_BLOCKED_WORDS = "messages.blocked_words", Messages, ServerWhenReadable, true,
        "Blocked words",
        "Words refused in server-readable channels, separated by commas.",
        Kind::Text { max_chars: 8000 }, DefaultValue::Text("");
    MESSAGES_FORWARDING = "messages.forwarding", Messages, Client, true,
        "Forwarding",
        "Lets people forward messages.",
        Kind::Flag, DefaultValue::Flag(true);
    MESSAGES_COPYING = "messages.copying", Messages, Client, true,
        "Copying text",
        "Lets people copy message text. Turning it off can't stop a photo of the screen or a changed app.",
        Kind::Flag, DefaultValue::Flag(true);
    FILES_ENABLED = "files.enabled", Files, Server, true,
        "File sharing",
        "Lets members send files.",
        Kind::Flag, DefaultValue::Flag(true);
    FILES_MAX_BYTES = "files.max_bytes", Files, Server, true,
        "Largest file",
        "The largest single file a member can send.",
        Kind::Number { min: MIB, max: 10 * GIB, unit: Unit::Bytes }, DefaultValue::Number(100 * MIB);
    FILES_UPLOAD_PER_DAY_BYTES = "files.upload_per_day_bytes", Files, Server, true,
        "Upload per member per day",
        "How much one member can upload in a day.",
        Kind::Number { min: MIB, max: 1024 * GIB, unit: Unit::Bytes }, DefaultValue::Number(GIB);
    FILES_DOWNLOAD_PER_DAY_BYTES = "files.download_per_day_bytes", Files, Server, true,
        "Download per member per day",
        "How much one member can download in a day.",
        Kind::Number { min: MIB, max: 1024 * GIB, unit: Unit::Bytes }, DefaultValue::Number(5 * GIB);
    FILES_UPLOAD_SPEED_BPS = "files.upload_speed_bps", Files, Server, true,
        "Upload speed per member",
        "The fastest one member can upload; 0 means no limit.",
        Kind::Number { min: 0, max: 10_000_000_000, unit: Unit::BitsPerSecond }, DefaultValue::Number(0);
    FILES_DOWNLOAD_SPEED_BPS = "files.download_speed_bps", Files, Server, true,
        "Download speed per member",
        "The fastest one member can download; 0 means no limit.",
        Kind::Number { min: 0, max: 10_000_000_000, unit: Unit::BitsPerSecond }, DefaultValue::Number(0);
    FILES_STORAGE_PER_MEMBER_BYTES = "files.storage_per_member_bytes", Files, Server, true,
        "Storage per member",
        "How much space one member's files can take.",
        Kind::Number { min: MIB, max: 1024 * GIB, unit: Unit::Bytes }, DefaultValue::Number(5 * GIB);
    FILES_STORAGE_PER_ORG_BYTES = "files.storage_per_org_bytes", Files, Server, true,
        "Storage for the org",
        "How much space all files of the org can take.",
        Kind::Number { min: MIB, max: 65_536 * GIB, unit: Unit::Bytes }, DefaultValue::Number(50 * GIB);
    FILES_WHEN_FULL = "files.when_full", Files, Server, true,
        "When storage is full",
        "What happens to a new file when there is no room.",
        Kind::Choice(WHEN_FULL), DefaultValue::Text("refuse");
    FILES_EXPIRE_DAYS = "files.expire_days", Files, Server, true,
        "Files expire after",
        "Days until a file is deleted from the server; 0 keeps it.",
        Kind::Number { min: 0, max: 3650, unit: Unit::Days }, DefaultValue::Number(30);
    FILES_ALLOWED_TYPES = "files.allowed_types", Files, ServerWhenReadable, true,
        "Allowed file types",
        "In server-readable channels, only these file extensions are accepted, separated by commas; empty allows all.",
        Kind::Text { max_chars: 2000 }, DefaultValue::Text("");
    FILES_BLOCKED_TYPES = "files.blocked_types", Files, ServerWhenReadable, true,
        "Blocked file types",
        "These file extensions are refused in server-readable channels, separated by commas.",
        Kind::Text { max_chars: 2000 }, DefaultValue::Text("");
    FILES_STRIP_LOCATION = "files.strip_location", Files, Client, true,
        "Remove photo location",
        "Apps remove where it was taken from JPEG, PNG, WebP and HEIC pictures and MP4 and MOV videos before sending.",
        Kind::Flag, DefaultValue::Flag(true);
    FILES_MEDIA_QUALITY = "files.media_quality", Files, Client, true,
        "Picture quality cap",
        "How much apps shrink pictures before sending. Videos are sent as they are.",
        Kind::Choice(QUALITY), DefaultValue::Text("original");
    FILES_AUTO_DOWNLOAD_MAX_BYTES = "files.auto_download_max_bytes", Files, Client, true,
        "Automatic download limit",
        "Apps fetch files up to this size without asking; 0 always asks.",
        Kind::Number { min: 0, max: GIB, unit: Unit::Bytes }, DefaultValue::Number(10 * MIB);
    CALLS_VOICE = "calls.voice", Calls, Server, true,
        "Voice calls",
        "Lets members make voice calls.",
        Kind::Flag, DefaultValue::Flag(true);
    CALLS_VIDEO = "calls.video", Calls, Server, true,
        "Video calls",
        "Lets members start video calls.",
        Kind::Flag, DefaultValue::Flag(true);
    CALLS_SCREEN_SHARING = "calls.screen_sharing", Calls, Client, true,
        "Screen sharing",
        "Lets members share their screen in a call.",
        Kind::Flag, DefaultValue::Flag(true);
    CALLS_WHO_MAY_START_GROUP_CALLS = "calls.who_may_start_group_calls", Calls, Server, true,
        "Who may start group calls",
        "The lowest role that can start a call with more than two people.",
        Kind::Choice(WHO), DefaultValue::Text("everyone");
    CALLS_MAX_PARTICIPANTS = "calls.max_participants", Calls, Server, true,
        "People per call",
        "The most people in one call.",
        Kind::Number { min: 2, max: 50, unit: Unit::Count }, DefaultValue::Number(8);
    CALLS_MAX_CONCURRENT = "calls.max_concurrent", Calls, Server, true,
        "Calls at once",
        "The most calls running at the same time.",
        Kind::Number { min: 1, max: 100, unit: Unit::Count }, DefaultValue::Number(4);
    CALLS_MAX_DURATION_MS = "calls.max_duration_ms", Calls, Server, true,
        "Longest call",
        "Calls end after this long; 0 means no limit.",
        Kind::Number { min: 0, max: 7 * DAY_MS, unit: Unit::Milliseconds }, DefaultValue::Number(0);
    CALLS_MAX_VIDEO_HEIGHT = "calls.max_video_height", Calls, Client, true,
        "Video resolution cap",
        "The tallest video apps send, in pixels.",
        Kind::Number { min: 144, max: 2160, unit: Unit::Count }, DefaultValue::Number(1080);
    CALLS_MAX_VIDEO_FPS = "calls.max_video_fps", Calls, Client, true,
        "Video frame rate cap",
        "The most video frames apps send each second.",
        Kind::Number { min: 5, max: 60, unit: Unit::Count }, DefaultValue::Number(30);
    CALLS_RELAY_BANDWIDTH_BPS = "calls.relay_bandwidth_bps", Calls, Server, true,
        "Bandwidth per call through the server",
        "The most data one relayed call can use each second.",
        Kind::Number { min: 100_000, max: 1_000_000_000, unit: Unit::BitsPerSecond }, DefaultValue::Number(20_000_000);
    CALLS_ROUTE = "calls.route", Calls, Client, true,
        "Call route",
        "Sending calls through the server hides IP addresses from other members.",
        Kind::Choice(ROUTES), DefaultValue::Text("peer");
    CALLS_SCREEN_AUDIO = "calls.screen_audio", Calls, Client, false,
        "Screen audio",
        "Lets shared screens carry their sound.",
        Kind::Flag, DefaultValue::Flag(true);
    CALLS_CAPTURE = "calls.capture", Calls, Client, true,
        "In-call capture",
        "Lets people take a picture or short clip during a call.",
        Kind::Flag, DefaultValue::Flag(true);
    CALLS_CAPTURE_NOTICE = "calls.capture_notice", Calls, Client, true,
        "Tell the person captured",
        "The app tells people when someone captures them. A modified app may not.",
        Kind::Flag, DefaultValue::Flag(true);
    SECURITY_READABLE_CHANNELS = "security.readable_channels", Security, Server, true,
        "Server-readable channels",
        "Allows channels whose messages the server can read.",
        Kind::Flag, DefaultValue::Flag(false);
    SECURITY_WHO_MAY_CREATE_READABLE = "security.who_may_create_readable", Security, Server, true,
        "Who may create server-readable channels",
        "The lowest role that can create them.",
        Kind::Choice(WHO), DefaultValue::Text("owner");
    SECURITY_REQUIRE_POST_QUANTUM = "security.require_post_quantum", Security, Server, false,
        "Require post-quantum encryption",
        "Refuses devices that cannot use the post-quantum suite.",
        Kind::Flag, DefaultValue::Flag(true);
    SECURITY_KEY_CHANGE = "security.key_change", Security, Client, true,
        "When a contact's key changes",
        "Their new devices always stay out until the safety number is compared; blocking also stops writing to them.",
        Kind::Choice(KEY_CHANGE), DefaultValue::Text("warn");
    SECURITY_DEVICES_PER_MEMBER = "security.devices_per_member", Security, Server, true,
        "Devices per member",
        "The most devices one account can use.",
        Kind::Number { min: 1, max: 20, unit: Unit::Count }, DefaultValue::Number(5);
    SECURITY_DEVICE_APPROVAL = "security.device_approval", Security, Server, true,
        "New devices need approval",
        "An admin must approve every new device.",
        Kind::Flag, DefaultValue::Flag(false);
    SECURITY_SESSION_HOURS = "security.session_hours", Security, Server, true,
        "Session length",
        "How long a sign-in lasts before the device signs in again.",
        Kind::Number { min: 1, max: 720, unit: Unit::Hours }, DefaultValue::Number(24);
    SECURITY_IDLE_SIGN_OUT_HOURS = "security.idle_sign_out_hours", Security, Server, true,
        "Sign out when idle",
        "Ends a session after this long without use; 0 turns it off.",
        Kind::Number { min: 0, max: 720, unit: Unit::Hours }, DefaultValue::Number(0);
    SECURITY_APP_LOCK = "security.app_lock", Security, Client, true,
        "Require app lock",
        "Apps ask for a PIN before showing this org.",
        Kind::Flag, DefaultValue::Flag(false);
    SECURITY_WEB_CLIENT = "security.web_client", Security, Server, true,
        "Web client allowed",
        "Lets members use Oniontato in a web browser.",
        Kind::Flag, DefaultValue::Flag(true);
    SECURITY_MIN_CLIENT_VERSION = "security.min_client_version", Security, Server, true,
        "Oldest app version allowed",
        "Apps older than this version are refused; empty allows all.",
        Kind::Text { max_chars: 32 }, DefaultValue::Text("");
    SECURITY_ALLOWED_IPS = "security.allowed_ips", Security, Server, true,
        "Allowed IP ranges",
        "Only these address ranges can connect, separated by commas; empty allows all.",
        Kind::Text { max_chars: 4000 }, DefaultValue::Text("");
    SECURITY_BLOCKED_IPS = "security.blocked_ips", Security, Server, true,
        "Blocked IP ranges",
        "These address ranges cannot connect, separated by commas.",
        Kind::Text { max_chars: 4000 }, DefaultValue::Text("");
    SECURITY_FAILED_SIGN_INS_PER_HOUR = "security.failed_sign_ins_per_hour", Security, Server, true,
        "Failed sign-in limit",
        "Failed sign-ins allowed from one source in an hour.",
        Kind::Number { min: 1, max: 1000, unit: Unit::Count }, DefaultValue::Number(10);
    SECURITY_NOTIFICATION_TEXT = "security.notification_text", Security, Client, true,
        "Notification text",
        "How much of a message a notification shows.",
        Kind::Choice(NOTIFICATION), DefaultValue::Text("sender");
    SECURITY_MIN_PRIVACY = "security.min_privacy", Security, Client, true,
        "Lowest privacy level",
        "Private makes every app relay calls and skip previews and automatic downloads.",
        Kind::Choice(PRIVACY), DefaultValue::Text("standard");
    SECURITY_PAD_MESSAGES = "security.pad_messages", Security, Client, true,
        "Pad message sizes",
        "Apps round message sizes up so length tells less.",
        Kind::Flag, DefaultValue::Flag(true);
    RETENTION_UNDELIVERED_DAYS = "retention.undelivered_days", Retention, Server, true,
        "Keep undelivered messages",
        "Days the server holds an encrypted message for a device that is offline.",
        Kind::Number { min: 1, max: 90, unit: Unit::Days }, DefaultValue::Number(7);
    RETENTION_READABLE_HISTORY_DAYS = "retention.readable_history_days", Retention, Server, true,
        "Keep server-readable history",
        "Days the server keeps messages in server-readable channels.",
        Kind::Number { min: 1, max: 3650, unit: Unit::Days }, DefaultValue::Number(365);
    RETENTION_JOIN_REQUEST_DAYS = "retention.join_request_days", Retention, Server, true,
        "Keep unanswered join requests",
        "Days until a request to join, or to add a device, that no admin answered is deleted.",
        Kind::Number { min: 1, max: 365, unit: Unit::Days }, DefaultValue::Number(30);
    RETENTION_LAST_SEEN = "retention.last_seen", Retention, Server, true,
        "Store last seen",
        "Remembers when each member was last online.",
        Kind::Flag, DefaultValue::Flag(true);
    RETENTION_AUDIT_LOG = "retention.audit_log", Retention, Server, true,
        "Audit log",
        "Records what admins change.",
        Kind::Flag, DefaultValue::Flag(true);
    RETENTION_AUDIT_LOG_DAYS = "retention.audit_log_days", Retention, Server, true,
        "Keep audit log",
        "Days an audit log entry is kept.",
        Kind::Number { min: 1, max: 3650, unit: Unit::Days }, DefaultValue::Number(90);
    RETENTION_ACCESS_LOG = "retention.access_log", Retention, Server, true,
        "Access log with IP addresses",
        "Records who connected, from which address and when.",
        Kind::Flag, DefaultValue::Flag(false);
    RETENTION_ACCESS_LOG_DAYS = "retention.access_log_days", Retention, Server, true,
        "Keep access log",
        "Days an access log entry is kept.",
        Kind::Number { min: 1, max: 365, unit: Unit::Days }, DefaultValue::Number(7);
    RETENTION_ON_LEAVE = "retention.on_leave", Retention, Server, true,
        "When a member leaves",
        "Whether the member's data is kept or erased. Choosing erase also erases those who already left.",
        Kind::Choice(ON_LEAVE), DefaultValue::Text("erase");
    RETENTION_MEMBER_EXPORT = "retention.member_export", Retention, Server, true,
        "Members may export their data",
        "Lets members download a copy of their account data.",
        Kind::Flag, DefaultValue::Flag(true);
    RETENTION_MEMBER_DELETE = "retention.member_delete", Retention, Server, true,
        "Members may delete their account",
        "Lets members delete their account themselves.",
        Kind::Flag, DefaultValue::Flag(true);
    MODERATION_ACTIONS = "moderation.actions", Moderation, Server, true,
        "Suspend, remove, ban",
        "Lets moderators suspend, remove and ban members.",
        Kind::Flag, DefaultValue::Flag(true);
    MODERATION_REPORTS_TO = "moderation.reports_to", Moderation, Server, true,
        "Reports go to",
        "Who receives reports from members.",
        Kind::Choice(REPORTS), DefaultValue::Text("moderators");
    MODERATION_REPORT_INCLUDES_MESSAGE = "moderation.report_includes_message", Moderation, Client, true,
        "Reports include the message",
        "The reported message is sent along if the reporter agrees.",
        Kind::Flag, DefaultValue::Flag(true);
    MODERATION_NEW_MEMBER_LIMITS_HOURS = "moderation.new_member_limits_hours", Moderation, Server, true,
        "New-member limits",
        "How long new members cannot post files or links; 0 turns it off. In encrypted chats their app checks links.",
        Kind::Number { min: 0, max: 720, unit: Unit::Hours }, DefaultValue::Number(0);
    SERVER_ADDRESS = "server.address", Server, Server, false,
        "Public address",
        "The address people use to reach this server.",
        Kind::Text { max_chars: 253 }, DefaultValue::Text("");
    SERVER_CERTIFICATE = "server.certificate", Server, Server, false,
        "Certificate",
        "Where the TLS certificate comes from.",
        Kind::Choice(CERTIFICATE), DefaultValue::Text("automatic");
    SERVER_RELAY = "server.relay", Server, Server, false,
        "Oniontato relay address",
        "Reaches this server through the Oniontato relay.",
        Kind::Flag, DefaultValue::Flag(false);
    SERVER_HTTP_PORT = "server.http_port", Server, Server, false,
        "HTTP port",
        "The port for chat and files.",
        Kind::Number { min: 1, max: 65_535, unit: Unit::Count }, DefaultValue::Number(443);
    SERVER_CALL_PORT = "server.call_port", Server, Server, false,
        "Call port",
        "The port for calls.",
        Kind::Number { min: 1, max: 65_535, unit: Unit::Count }, DefaultValue::Number(3478);
    SERVER_WHO_MAY_CREATE_ORGS = "server.who_may_create_orgs", Server, Server, false,
        "Who may create orgs",
        "Who can add an org to this server.",
        Kind::Choice(WHO), DefaultValue::Text("owner");
    SERVER_MAX_ORGS = "server.max_orgs", Server, Server, false,
        "Orgs on this server",
        "The most orgs this server hosts.",
        Kind::Number { min: 1, max: 1000, unit: Unit::Count }, DefaultValue::Number(1);
    SERVER_DATA_DIR = "server.data_dir", Server, Server, false,
        "Data folder",
        "Where the server keeps its data; empty means the app's data folder.",
        Kind::Text { max_chars: 4096 }, DefaultValue::Text("");
    SERVER_KEEP_DISK_FREE_BYTES = "server.keep_disk_free_bytes", Server, Server, false,
        "Disk space to keep free",
        "Uploads stop when less than this is left on the disk.",
        Kind::Number { min: 0, max: 65_536 * GIB, unit: Unit::Bytes }, DefaultValue::Number(5 * GIB);
    SERVER_BANDWIDTH_BPS = "server.bandwidth_bps", Server, Server, false,
        "Total bandwidth cap",
        "The most the server sends and receives each second; 0 means no limit.",
        Kind::Number { min: 0, max: 100_000_000_000, unit: Unit::BitsPerSecond }, DefaultValue::Number(0);
    SERVER_BACKUP_FOLDER = "server.backup_folder", Server, Server, false,
        "Backup folder",
        "Where backups are written; empty means inside the data folder.",
        Kind::Text { max_chars: 4096 }, DefaultValue::Text("");
    SERVER_BACKUP_EVERY_HOURS = "server.backup_every_hours", Server, Server, false,
        "Backup frequency",
        "Hours between two backups; 0 turns backups off.",
        Kind::Number { min: 0, max: 720, unit: Unit::Hours }, DefaultValue::Number(24);
    SERVER_BACKUP_KEEP = "server.backup_keep", Server, Server, false,
        "Backups kept",
        "How many backups are kept before the oldest is deleted. What an org has deleted or let expire stays in them until then: with a daily backup and 7 kept, up to a week.",
        Kind::Number { min: 1, max: 365, unit: Unit::Count }, DefaultValue::Number(7);
    SERVER_BACKUP_ENCRYPTED = "server.backup_encrypted", Server, Server, false,
        "Encrypt backups",
        "Seals backup files with a key kept on the server's computer; keep a copy of it elsewhere.",
        Kind::Flag, DefaultValue::Flag(true);
    SERVER_START_AT_LOGIN = "server.start_at_login", Server, Server, false,
        "Start at login",
        "Starts the server when you log in to this computer.",
        Kind::Flag, DefaultValue::Flag(true);
    SERVER_KEEP_AWAKE = "server.keep_awake", Server, Server, false,
        "Keep the computer awake",
        "Stops the computer from sleeping while the server runs.",
        Kind::Flag, DefaultValue::Flag(false);
    SERVER_UPDATES = "server.updates", Server, Server, false,
        "Updates",
        "Whether new versions install by themselves.",
        Kind::Choice(UPDATES), DefaultValue::Text("ask");
    SERVER_DASHBOARD_ACCESS = "server.dashboard_access", Server, Server, false,
        "Dashboard reachable from",
        "Which computers can open the dashboard.",
        Kind::Choice(DASHBOARD), DefaultValue::Text("local");
    SERVER_LOG_LEVEL = "server.log_level", Server, Server, false,
        "Log level",
        "How much the server writes to its log.",
        Kind::Choice(LOG_LEVELS), DefaultValue::Text("info");
    SERVER_METRICS = "server.metrics", Server, Server, false,
        "Metrics",
        "Collects numbers about how the server is running.",
        Kind::Flag, DefaultValue::Flag(false);
    SERVER_CRASH_REPORTS = "server.crash_reports", Server, Server, false,
        "Crash reports",
        "Sends crash reports to the Oniontato project.",
        Kind::Flag, DefaultValue::Flag(false);
    CONNECTIONS_PRIVATE_LINKS = "connections.private_links", Connections, Server, false,
        "Private links",
        "Lets this org link with chosen orgs.",
        Kind::Flag, DefaultValue::Flag(false);
    CONNECTIONS_LINKED_ORGS = "connections.linked_orgs", Connections, Server, false,
        "Linked orgs",
        "Addresses of the orgs to link with, separated by commas.",
        Kind::Text { max_chars: 8000 }, DefaultValue::Text("");
    CONNECTIONS_MESH_GROUPS = "connections.mesh_groups", Connections, Server, false,
        "Public mesh groups",
        "Public groups this org has joined, separated by commas.",
        Kind::Text { max_chars: 2000 }, DefaultValue::Text("");
    CONNECTIONS_LINK_SCOPE = "connections.link_scope", Connections, Server, false,
        "What links may carry",
        "What people in linked orgs can do with each other.",
        Kind::Choice(LINK_SCOPE), DefaultValue::Text("messages");
    CONNECTIONS_MEMBERS_OPT_IN = "connections.members_opt_in", Connections, Server, false,
        "Only opted-in members visible",
        "Linked orgs see only members who chose to be visible.",
        Kind::Flag, DefaultValue::Flag(true);
    CONNECTIONS_FIRST_CONTACT = "connections.first_contact", Connections, Server, false,
        "First contact from outside",
        "What happens when a stranger in another org writes first.",
        Kind::Choice(FIRST_CONTACT), DefaultValue::Text("request");
    CONNECTIONS_BLOCKED_ORGS = "connections.blocked_orgs", Connections, Server, false,
        "Blocked orgs",
        "Addresses of orgs that can never connect, separated by commas.",
        Kind::Text { max_chars: 8000 }, DefaultValue::Text("");
}
