//! Small pieces of wording shared by the screens.

use jiff::{Timestamp, tz::TimeZone};
use oniontato_policy::{Policy, keys};

/// Now, in milliseconds since 1970: what every time in the app is in.
pub fn now_ms() -> i64 {
    Timestamp::now().as_millisecond()
}

/// "now", "5 m", "3 h", "2 d", else the date. Both times in milliseconds since 1970.
pub fn ago(then_ms: i64, now_ms: i64) -> String {
    let seconds = now_ms.saturating_sub(then_ms).max(0) / 1000;
    match seconds {
        0..60 => "now".to_owned(),
        60..3600 => format!("{} m", seconds / 60),
        3600..86_400 => format!("{} h", seconds / 3600),
        86_400..604_800 => format!("{} d", seconds / 86_400),
        _ => date(then_ms),
    }
}

/// A moment as `format` writes it on a clock in `zone`. A time out of range reads as 1970.
fn written(ms: i64, format: &str, zone: TimeZone) -> String {
    let moment = Timestamp::from_millisecond(ms).unwrap_or_default();
    moment.to_zoned_datetime(zone).strftime(format).to_string()
}

const DATE: &str = "%Y-%m-%d";
const CLOCK: &str = "%H:%M";

/// `2026-12-30`, where this computer is.
pub fn date(ms: i64) -> String {
    written(ms, DATE, TimeZone::system())
}

/// `14:05`, where this computer is.
pub fn clock(ms: i64) -> String {
    written(ms, CLOCK, TimeZone::system())
}

/// "512 B", "1.5 KB", "20 MB".
pub fn bytes(count: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if count < 1024 {
        return format!("{count} B");
    }
    let mut value = count as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    let text = format!("{value:.1}");
    format!("{} {}", text.trim_end_matches(".0"), UNITS[unit])
}

/// The 60-digit safety number in groups of five, four groups to a line.
pub fn safety_lines(number: &str) -> Vec<String> {
    let digits: Vec<char> = number.chars().filter(char::is_ascii_digit).collect();
    let groups: Vec<String> = digits
        .chunks(5)
        .map(|group| group.iter().collect())
        .collect();
    groups.chunks(4).map(|line| line.join(" ")).collect()
}

// What Oniontato answers for and what it doesn't. Every screen takes these words from here; the line they must not
// cross is the first table of "What Oniontato answers for" in docs/architecture-v2.md.

/// What the header says about who can read a conversation.
pub fn encryption_words(server_readable: bool) -> &'static str {
    if server_readable {
        "Server-readable"
    } else {
        "End-to-end encrypted"
    }
}

const SEALED: &str =
    "The server, the relay and the network can't read messages, files, reactions or calls here.";

/// Said where a screen can be shared.
pub const SCREEN_SILENT: &str = "A shared screen has no sound.";

/// Said before the first message of a server-readable channel, and when one is made.
pub const READABLE_WARNING: &str = "The org that runs this server can read everything in a server-readable channel, files included.";

/// What a conversation's mode means.
pub fn meaning(server_readable: bool) -> &'static str {
    if server_readable {
        READABLE_WARNING
    } else {
        SEALED
    }
}

/// Said before a report is sent.
pub const REPORT_SEEN_BY: &str = "Those who handle reports see who wrote it, your reason and the text if you send it. The org's server keeps the report until they close it.";

/// Said of reports from encrypted conversations.
pub const REPORT_WORD: &str =
    "This chat is encrypted, so the author and text of a report are the reporter's word.";

/// What a recovery kit is.
pub const KIT: &str = "A recovery kit brings your account, your orgs and the people you verified back on a new device. It doesn't bring back messages: a new device only reads new ones.";

/// Said wherever a kit is made.
pub const KIT_HOLDER: &str = "Whoever has this file and the code can become you.";

/// What can't be done about a stolen kit.
pub const KIT_STOLEN: &str = "A kit can't be cancelled or changed. Against a stolen one, an admin can suspend your account; you would then need a new account, under another username.";

/// Said at the end of a recovery.
pub const KIT_DEVICES: &str = "Your accounts are back on this computer. Sign out any device below that is lost, stolen or not yours.";

/// Said where an admin can restore a suspended member whose account a kit was used on.
pub const KIT_RESTORE: &str = "A recovery kit was used on this account. If the kit was stolen, restoring lets its holder back in; the only way out for the real person is then a new account, under another username.";

/// Said before a person is blocked.
pub const BLOCK: &str = "Their messages are hidden on this computer, and they can't call or message you directly. You both still see each other in shared channels. Admins and moderators can do what they could before. They aren't told. This applies to this computer and to devices you link from now on.";

/// Said beside the choice to keep the app running.
pub const KEEPS_RUNNING: &str = "Oniontato keeps running so you get messages. To stop it, choose Quit in its menu in the system tray.";

/// Said beside a downloaded file.
pub const SAVED_FILE: &str = "Saved on this device as an ordinary file that other apps can open.";

/// A retention setting in days; `kept` says whether the server records it at all.
struct Retention {
    what: &'static str,
    days: &'static str,
    kept: Option<&'static str>,
}

const RETENTION: [Retention; 5] = [
    Retention {
        what: "Messages waiting for an offline device",
        days: keys::RETENTION_UNDELIVERED_DAYS,
        kept: None,
    },
    Retention {
        what: "Server-readable channel history",
        days: keys::RETENTION_READABLE_HISTORY_DAYS,
        kept: None,
    },
    Retention {
        what: "Files on the server",
        days: keys::FILES_EXPIRE_DAYS,
        kept: None,
    },
    Retention {
        what: "Log of admin changes",
        days: keys::RETENTION_AUDIT_LOG_DAYS,
        kept: Some(keys::RETENTION_AUDIT_LOG),
    },
    Retention {
        what: "Access log with IP addresses",
        days: keys::RETENTION_ACCESS_LOG_DAYS,
        kept: Some(keys::RETENTION_ACCESS_LOG),
    },
];

/// How long this org keeps each thing, from its settings.
fn retention(policy: &Policy) -> Vec<String> {
    RETENTION
        .iter()
        .map(|row| {
            let how_long = match policy.number(row.days) {
                _ if row.kept.is_some_and(|key| !policy.flag(key)) => "not recorded".to_owned(),
                0 => "kept until deleted".to_owned(),
                1 => "1 day".to_owned(),
                days => format!("{days} days"),
            };
            format!("{}: {how_long}", row.what)
        })
        .collect()
}

/// Said beside the choice to keep nothing on this computer.
pub const SESSION_ONLY: &str = "Closing the app then signs this device out. If it is the only device on the account, the account is gone for good and its username stays taken.";

/// Said where a PIN is set.
pub const PIN_KEEPS: &str = "A PIN keeps someone at this computer out of the app. It encrypts nothing more than is already encrypted on disk, and a forgotten PIN can't be recovered.";

/// What deleting an account does, and what it leaves.
pub const DELETE_ACCOUNT: &str = "The org's server erases your profile, your files, your messages in server-readable channels and what waits for your devices, and this device deletes what it holds of the org. Your username stays taken, the org's record of changes may still name you, what others received stays with them, and the server's backups may hold your data for a while. This can't be undone.";

/// What no org setting governs, in the hours the server gives; both 0 until it has said.
fn server_keeps(backup_hours: u32, unfinished_upload_hours: u32) -> Vec<String> {
    if (backup_hours, unfinished_upload_hours) == (0, 0) {
        return Vec::new();
    }
    let backups = match backup_hours.div_ceil(24) {
        0 => "Deleted messages and files can remain in this server's backups until the server's owner removes them."
            .to_owned(),
        days => format!(
            "Deleted messages and files can remain in this server's backups for about {days} {} while the server is running.",
            if days == 1 { "day" } else { "days" },
        ),
    };
    let uploads = (unfinished_upload_hours > 0).then(|| {
        format!(
            "Uploads that are never finished are removed after {unfinished_upload_hours} hours."
        )
    });
    [Some(backups), uploads].into_iter().flatten().collect()
}

/// The panel about one org: each part's heading and lines. `relayed`: this device's calls always go through the server.
/// The hours are what the server says it keeps outside the org's settings.
pub fn privacy_panel(
    address: &str,
    relayed: bool,
    policy: &Policy,
    (backup_hours, unfinished_upload_hours): (u32, u32),
) -> [(&'static str, Vec<String>); 6] {
    let calls = if relayed {
        "Calls go through the server, so other members don't see your IP address."
    } else {
        "Calls may connect you directly to other members, who then see your IP address."
    };
    let lines = |lines: &[&str]| lines.iter().map(|line| (*line).to_owned()).collect();
    [
        (
            "How you're connected",
            lines(&[
                &format!("To this org's server at {address}, which sees your IP address."),
                calls,
            ]),
        ),
        (
            "End-to-end encrypted conversations",
            lines(&[
                "The server, the relay and the network can't read messages, files, reactions or calls.",
                "A message's author is the device that signed it.",
            ]),
        ),
        (
            "Server-readable channels",
            lines(&[READABLE_WARNING, "Each one says so in its header."]),
        ),
        (
            "What the org's server knows",
            lines(&[
                "Who is in the org and in which conversation, names, topics and profiles, who writes when, sizes, call times and IP addresses.",
            ]),
        ),
        (
            "Not covered",
            lines(&[
                "The server's disk, copies of its backups, and who can use that computer: that is the org's to look after.",
                "A downloaded file is an ordinary file that other apps can open.",
                "An unlocked, stolen or infected device, screenshots, what members copy or pass on, and modified apps.",
                "A contact whose safety number you never compared.",
            ]),
        ),
        (
            "How long this org keeps things",
            [
                retention(policy),
                server_keeps(backup_hours, unfinished_upload_hours),
            ]
            .concat(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_clocks_follow_the_zone() {
        const DAY_END: i64 = 1_798_675_199_000; // 2026-12-30 23:59:59 UTC
        for (name, ms, hours, date, clock) in [
            ("utc", 0, 0, "1970-01-01", "00:00"),
            ("late in the day", DAY_END, 0, "2026-12-30", "23:59"),
            (
                "east of Greenwich is tomorrow",
                DAY_END,
                2,
                "2026-12-31",
                "01:59",
            ),
            ("west of Greenwich", 0, -5, "1969-12-31", "19:00"),
            ("out of range", i64::MAX, 0, "1970-01-01", "00:00"),
        ] {
            let zone = || TimeZone::fixed(jiff::tz::offset(hours));
            assert_eq!(written(ms, DATE, zone()), date, "{name}");
            assert_eq!(written(ms, CLOCK, zone()), clock, "{name}");
        }
    }

    #[test]
    fn ages() {
        let now = 1_798_588_800_000;
        for (before, words) in [
            (5_000, "now"),
            (120_000, "2 m"),
            (7_200_000, "2 h"),
            (-5_000, "now"),
            (3 * 86_400_000, "3 d"),
        ] {
            assert_eq!(ago(now - before, now), words, "{before}");
        }
    }

    #[test]
    fn sizes() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bytes(20 * 1024 * 1024), "20 MB");
    }

    #[test]
    fn safety_number_is_grouped() {
        let lines = safety_lines("123456789012345678901234567890123456789012345678901234567890");
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "12345 67890 12345 67890");
    }

    #[test]
    fn what_the_server_says_it_keeps() {
        let backups = |how_long: &str| {
            format!("Deleted messages and files can remain in this server's backups {how_long}.")
        };
        let uploads =
            |hours| format!("Uploads that are never finished are removed after {hours} hours.");
        for (hours, lines) in [
            ((0, 0), vec![]),
            (
                (0, 24),
                vec![
                    backups("until the server's owner removes them"),
                    uploads(24),
                ],
            ),
            (
                (24, 24),
                vec![
                    backups("for about 1 day while the server is running"),
                    uploads(24),
                ],
            ),
            (
                (169, 6),
                vec![
                    backups("for about 8 days while the server is running"),
                    uploads(6),
                ],
            ),
        ] {
            assert_eq!(server_keeps(hours.0, hours.1), lines, "{hours:?}");
        }
    }

    #[test]
    fn retention_is_the_org_s() {
        use oniontato_policy::Value::{Flag, Number};
        for (name, changes, line) in [
            ("the default", vec![], "Files on the server: 30 days"),
            (
                "files never expire",
                vec![(keys::FILES_EXPIRE_DAYS, Number(0))],
                "Files on the server: kept until deleted",
            ),
            (
                "one day",
                vec![(keys::RETENTION_UNDELIVERED_DAYS, Number(1))],
                "Messages waiting for an offline device: 1 day",
            ),
            (
                "no access log by default",
                vec![],
                "Access log with IP addresses: not recorded",
            ),
            (
                "an access log",
                vec![(keys::RETENTION_ACCESS_LOG, Flag(true))],
                "Access log with IP addresses: 7 days",
            ),
        ] {
            let mut policy = Policy::default();
            for (key, value) in changes {
                assert!(policy.set(key, value).is_ok(), "{name}");
            }
            assert!(
                retention(&policy).iter().any(|l| l == line),
                "{name}: {:?}",
                retention(&policy)
            );
        }
    }
}
