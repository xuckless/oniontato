//! Whether the server is well: one table of checks over facts gathered once. The dashboard only shows what is said
//! here.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use oniontato_admin_api::status::Reach;
use oniontato_admin_api::tunnel_status::State as TunnelState;
use oniontato_admin_api::{Check, CheckState, Tunnel, TunnelStatus};

use crate::app::App;
use crate::portmap::Outcome;
use crate::{Error, backup, reach, tls};

const GIB: u64 = 1024 * 1024 * 1024;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;
/// A certificate this close to its end should have been renewed.
const CERTIFICATE_DUE_MS: i64 = 14 * DAY_MS;
/// How far ahead of the clock what was stored may be.
const CLOCK_SLACK_MS: i64 = 5 * 60_000;
/// How long a sleep is worth telling of.
const SLEEP_TOLD_MS: i64 = 7 * DAY_MS;

/// Whose certificate the server answers with.
#[derive(Clone, Copy)]
enum Served {
    /// One it made itself, which apps check against the server's key.
    Own,
    /// The owner's or an authority's, with its end once one has been served.
    Ends(Option<i64>),
}

/// What the checks look at.
struct Facts {
    now: i64,
    reach: Reach,
    /// Where the ports asked of the router stand.
    router: Outcome,
    led_here: Vec<String>,
    reach_checked_at: Option<i64>,
    tunnel: TunnelStatus,
    /// The relay's state, when one is set.
    relay: Option<Reach>,
    certificate: Served,
    /// The newest moment the database holds, or why it didn't answer.
    database: Result<i64, String>,
    /// When the newest backup was made, or why the folder of backups can't be read.
    last_backup: Result<Option<i64>, String>,
    backup_every_hours: u32,
    disk_free: u64,
    keep_disk_free: u64,
    relays_calls: bool,
    call_port: u32,
    slept_at: Option<i64>,
    keep_awake: bool,
}

fn said(title: &str, state: CheckState, means: impl Into<String>, next: &str) -> Check {
    Check {
        title: title.to_owned(),
        state: state as i32,
        means: means.into(),
        next: next.to_owned(),
        at: None,
    }
}

fn fine(title: &str, means: impl Into<String>) -> Check {
    said(title, CheckState::Fine, means, "")
}

fn look(title: &str, means: impl Into<String>, next: &str) -> Check {
    said(title, CheckState::Look, means, next)
}

fn broken(title: &str, means: impl Into<String>, next: &str) -> Check {
    said(title, CheckState::Broken, means, next)
}

fn reachable(f: &Facts) -> Option<Check> {
    const TITLE: &str = "Reachable from outside";
    let check = match (&f.reach, f.router) {
        (Reach::Online(_), _) => fine(
            TITLE,
            match f.led_here.is_empty() {
                true => "The relay or certificate service reaches this server.".to_owned(),
                false => format!("{} leads here.", f.led_here.join(", ")),
            },
        ),
        (Reach::Problem(problem), _) => broken(TITLE, problem.clone(), "Follow what it says."),
        (_, Outcome::Opened { .. }) => look(
            TITLE,
            "The router opened the port. Not checked from outside.",
            "Ask somebody outside your network to join. If they can't, use the tunnel in \"Let people in\".",
        ),
        (_, Outcome::Asking) => look(
            TITLE,
            "The router is being asked to open a port.",
            "Wait a minute.",
        ),
        (Reach::Connecting(_), _) => {
            look(TITLE, "An address is still being tried.", "Wait a minute.")
        }
        (Reach::LocalOnly(_), router) => match router.problem() {
            Some(problem) => look(
                TITLE,
                problem,
                "Use the free tunnel in \"Let people in\" instead.",
            ),
            None => look(
                TITLE,
                "Only this computer and its network can reach the server.",
                "Use \"Let people in\" to give it an address.",
            ),
        },
    };
    Some(Check {
        at: f.reach_checked_at,
        ..check
    })
}

fn certificate(f: &Facts) -> Option<Check> {
    const TITLE: &str = "Certificate";
    const RENEW: &str = "Renew the certificate files, or see in the logs why it wasn't renewed.";
    let (ends, check) = match f.certificate {
        Served::Own => (
            None,
            fine(
                TITLE,
                "The server answers with a certificate it made itself, which apps check against the server's key. \
                 Behind a tunnel or proxy, that one does the encryption.",
            ),
        ),
        Served::Ends(None) => (
            None,
            look(
                TITLE,
                "No certificate has been served yet, so its end date isn't known.",
                "Open the server's address once; if that fails, see \"Reachable from outside\".",
            ),
        ),
        Served::Ends(Some(ends)) => (
            Some(ends),
            if ends <= f.now {
                broken(
                    TITLE,
                    "The certificate has ended, so apps refuse to connect.",
                    RENEW,
                )
            } else if ends - f.now < CERTIFICATE_DUE_MS {
                look(TITLE, "The certificate ends within two weeks.", RENEW)
            } else {
                fine(TITLE, "The certificate is valid.")
            },
        ),
    };
    Some(Check { at: ends, ..check })
}

fn tunnel(f: &Facts) -> Option<Check> {
    const TITLE: &str = "Tunnel";
    if f.tunnel.chosen == Tunnel::None as i32 {
        return None;
    }
    Some(match f.tunnel.state.as_ref()? {
        TunnelState::Online(_) => fine(TITLE, format!("Up at {}.", f.tunnel.address)),
        TunnelState::Starting(_) | TunnelState::Off(_) => {
            look(TITLE, "The tunnel is starting.", "Wait a minute.")
        }
        TunnelState::Visit(page) => broken(
            TITLE,
            "The tunnel waits for your permission.",
            &format!("Open {page}."),
        ),
        TunnelState::Problem(problem) => broken(TITLE, problem.clone(), "Follow what it says."),
    })
}

fn relay(f: &Facts) -> Option<Check> {
    const TITLE: &str = "Relay";
    Some(match f.relay.as_ref()? {
        Reach::Online(_) => fine(TITLE, "Connected to the relay."),
        Reach::Problem(problem) => broken(TITLE, problem.clone(), "Follow what it says."),
        Reach::Connecting(_) | Reach::LocalOnly(_) => {
            look(TITLE, "Connecting to the relay.", "Wait a minute.")
        }
    })
}

fn database(f: &Facts) -> Option<Check> {
    const TITLE: &str = "Database";
    Some(match &f.database {
        Ok(_) => fine(TITLE, "The database answers."),
        Err(problem) => broken(
            TITLE,
            format!("The database doesn't answer: {problem}"),
            "Check the disk, then restart the server. If it stays, restore a backup.",
        ),
    })
}

fn last_backup(f: &Facts) -> Option<Check> {
    const TITLE: &str = "Last backup";
    let every = i64::from(f.backup_every_hours) * HOUR_MS;
    let last = match &f.last_backup {
        Ok(last) => *last,
        Err(problem) => {
            return Some(broken(
                TITLE,
                format!("The backup folder can't be read: {problem}"),
                "Check the folder in Server settings, and that its disk is there.",
            ));
        }
    };
    let check = match last {
        None if every == 0 => look(
            TITLE,
            "There is no backup, and none is scheduled.",
            "Make one on the Backups page, or set how often in Server settings.",
        ),
        None => look(
            TITLE,
            "There is no backup yet.",
            "One is made by the schedule, or make one now on the Backups page.",
        ),
        Some(_) if every == 0 => look(
            TITLE,
            "No backups are scheduled, so this one only gets older.",
            "Set how often in Server settings.",
        ),
        Some(at) if f.now - at > 2 * every => broken(
            TITLE,
            "Scheduled backups have not been made.",
            "Check the backup folder and the logs.",
        ),
        Some(_) => fine(TITLE, "Backups are being made."),
    };
    Some(Check { at: last, ..check })
}

fn disk(f: &Facts) -> Option<Check> {
    const TITLE: &str = "Disk space";
    const NEXT: &str = "Free up space on the disk the server's data is on.";
    let free = format!("{:.1} GiB free.", f.disk_free as f64 / GIB as f64);
    Some(if f.disk_free <= f.keep_disk_free {
        broken(
            TITLE,
            format!("{free} That is what the server keeps free, so it refuses new files."),
            NEXT,
        )
    } else if f.disk_free < f.keep_disk_free.saturating_mul(2).max(GIB) {
        look(TITLE, format!("{free} It is running low."), NEXT)
    } else {
        fine(TITLE, free)
    })
}

fn clock(f: &Facts) -> Option<Check> {
    const TITLE: &str = "Clock";
    let newest = *f.database.as_ref().ok()?;
    if newest <= f.now + CLOCK_SLACK_MS {
        return Some(fine(
            TITLE,
            "Not behind anything stored. The server has no outside clock to compare with.",
        ));
    }
    let check = broken(
        TITLE,
        "This computer's clock is behind what the server has already stored.",
        "Set the computer's clock, or let it set itself from the internet.",
    );
    Some(Check {
        at: Some(f.now),
        ..check
    })
}

fn call_port(f: &Facts) -> Option<Check> {
    const TITLE: &str = "Call port";
    let port = f.call_port;
    Some(if f.relays_calls {
        fine(
            TITLE,
            format!(
                "Open on UDP port {port}. Whether people outside can reach it isn't checked from here."
            ),
        )
    } else {
        broken(
            TITLE,
            format!(
                "Calls can't be relayed: UDP port {port} could not be opened. Calls between devices directly still work."
            ),
            "Free the port or choose another in Server settings, then restart.",
        )
    })
}

fn version(_: &Facts) -> Option<Check> {
    Some(fine(
        "Version",
        format!(
            "Oniontato server {}. It does not look for newer ones.",
            env!("CARGO_PKG_VERSION")
        ),
    ))
}

fn sleep(f: &Facts) -> Option<Check> {
    const TITLE: &str = "Sleep";
    let Some(at) = f.slept_at.filter(|at| f.now - at < SLEEP_TOLD_MS) else {
        return Some(fine(
            TITLE,
            "The computer hasn't slept lately while the server ran.",
        ));
    };
    let next = if f.keep_awake {
        "Change this computer's sleep settings."
    } else {
        "Turn on \"Keep this computer awake\" in Server settings, or change the sleep settings."
    };
    let check = look(
        TITLE,
        "The computer slept, and nobody could reach the server while it did.",
        next,
    );
    Some(Check {
        at: Some(at),
        ..check
    })
}

/// Every check. One that doesn't apply says nothing.
const CHECKS: [fn(&Facts) -> Option<Check>; 11] = [
    reachable,
    certificate,
    tunnel,
    relay,
    database,
    last_backup,
    disk,
    clock,
    call_port,
    sleep,
    version,
];

/// Worst first; among equals, in the order of the table.
fn checks(facts: &Facts) -> Vec<Check> {
    let mut found: Vec<Check> = CHECKS.iter().filter_map(|check| check(facts)).collect();
    found.sort_by_key(|check| std::cmp::Reverse(check.state));
    found
}

/// The newest moment stored, of the things that are stamped as they happen.
const NEWEST: &str = "SELECT coalesce(max(at), 0) FROM (
    SELECT max(created_at) AS at FROM orgs
    UNION ALL SELECT max(sent_at) FROM history
    UNION ALL SELECT max(created_at) FROM mailbox
    UNION ALL SELECT max(at) FROM audit_log)";

/// What is well and what isn't, now.
pub async fn check(app: &Arc<App>) -> Result<Vec<Check>, Error> {
    let database = app
        .db
        .read(|c| Ok(c.query_row(NEWEST, [], |row| row.get(0))?))
        .await
        .map_err(|error| error.to_string());
    let dir = app.cfg.data_dir.clone();
    let disk_free = tokio::task::spawn_blocking(move || fs2::available_space(Path::new(&dir)))
        .await
        .map_err(Error::internal)??;
    let ends = app.stats.certificate_ends.load(Relaxed);
    Ok(checks(&Facts {
        now: app.now(),
        reach: reach::state(app),
        router: app.portmap.outcome(),
        led_here: reach::led_here(app),
        reach_checked_at: reach::checked_at(app),
        tunnel: reach::tunnel_status(app),
        relay: reach::relay_state(app),
        certificate: match tls::serves_own_certificate(&app.cfg) {
            true => Served::Own,
            false => Served::Ends((ends > 0).then_some(ends)),
        },
        database,
        last_backup: backup::list(app)
            .await
            .map(|backups| backups.first().map(|backup| backup.at))
            .map_err(|error| error.to_string()),
        backup_every_hours: app.cfg.backup_every_hours,
        disk_free,
        keep_disk_free: app.cfg.keep_disk_free,
        relays_calls: app.calls.relays(),
        call_port: app.cfg.call_port,
        slept_at: app.stats.slept_at(),
        keep_awake: app.cfg.keep_awake,
    }))
}

/// One DER element: its tag, its content and what follows it.
fn element(der: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = der.split_first()?;
    let (&first, mut rest) = rest.split_first()?;
    let mut length = usize::from(first);
    if first & 0x80 != 0 {
        let bytes = usize::from(first & 0x7f);
        if bytes > 4 || bytes > rest.len() {
            return None;
        }
        length = rest[..bytes]
            .iter()
            .fold(0, |length, byte| length << 8 | usize::from(*byte));
        rest = &rest[bytes..];
    }
    (length <= rest.len()).then(|| (tag, &rest[..length], &rest[length..]))
}

/// A certificate's `notAfter` (RFC 5280), in Unix milliseconds: all that is read of it here.
pub(crate) fn certificate_end(der: &[u8]) -> Option<i64> {
    const VERSION: u8 = 0xa0;
    const UTC_TIME: u8 = 0x17;
    let (_, certificate, _) = element(der)?;
    let (_, mut fields, _) = element(certificate)?;
    let (tag, _, rest) = element(fields)?;
    if tag == VERSION {
        fields = rest;
    }
    // The serial number, the signature's kind and the issuer come before the validity.
    for _ in 0..3 {
        fields = element(fields)?.2;
    }
    let (_, validity, _) = element(fields)?;
    let (_, _, not_after) = element(validity)?;
    let (tag, time, _) = element(not_after)?;
    let time = std::str::from_utf8(time).ok()?.strip_suffix('Z')?;
    // Two digits of the year stand for 1950 to 2049.
    let time = match tag {
        UTC_TIME if time < "50" => format!("20{time}"),
        UTC_TIME => format!("19{time}"),
        _ => time.to_owned(),
    };
    let time = jiff::civil::DateTime::strptime("%Y%m%d%H%M%S", &time).ok()?;
    let time = jiff::tz::TimeZone::UTC.to_timestamp(time).ok()?;
    Some(time.as_millisecond())
}

#[cfg(test)]
mod tests {
    use oniontato_protocol::Ack;

    use super::*;

    const NOW: i64 = 1000 * DAY_MS;

    fn well() -> Facts {
        Facts {
            now: NOW,
            reach: Reach::Online(Ack {}),
            led_here: vec!["https://chat.example.org".into()],
            reach_checked_at: Some(NOW),
            tunnel: TunnelStatus::default(),
            relay: None,
            router: Outcome::Off,
            certificate: Served::Ends(Some(NOW + 60 * DAY_MS)),
            database: Ok(NOW),
            last_backup: Ok(Some(NOW - HOUR_MS)),
            backup_every_hours: 24,
            disk_free: 100 * GIB,
            keep_disk_free: 5 * GIB,
            relays_calls: true,
            call_port: 3478,
            slept_at: None,
            keep_awake: false,
        }
    }

    fn tunnelled(f: &mut Facts, state: TunnelState) {
        f.tunnel.chosen = Tunnel::Cloudflare as i32;
        f.tunnel.state = Some(state);
    }

    #[test]
    fn each_check_says_how_bad_it_is_and_the_worst_comes_first() {
        use CheckState::{Broken, Fine, Look};
        type Case = (fn(&mut Facts), &'static str, CheckState);
        let cases: [Case; 28] = [
            (
                |f| f.reach = Reach::LocalOnly(Ack {}),
                "Reachable from outside",
                Look,
            ),
            (
                |f| f.reach = Reach::Problem("no".into()),
                "Reachable from outside",
                Broken,
            ),
            (|f| f.certificate = Served::Own, "Certificate", Fine),
            (|f| f.certificate = Served::Ends(None), "Certificate", Look),
            (
                |f| (f.reach, f.router) = (Reach::LocalOnly(Ack {}), Outcome::NoAnswer),
                "Reachable from outside",
                Look,
            ),
            (
                |f| (f.reach, f.router) = (Reach::LocalOnly(Ack {}), Outcome::Asking),
                "Reachable from outside",
                Look,
            ),
            (
                |f| (f.reach, f.router) = (Reach::Online(Ack {}), Outcome::Refused),
                "Reachable from outside",
                Fine,
            ),
            (
                |f| f.certificate = Served::Ends(Some(NOW + DAY_MS)),
                "Certificate",
                Look,
            ),
            (
                |f| f.certificate = Served::Ends(Some(NOW)),
                "Certificate",
                Broken,
            ),
            (
                |f| tunnelled(f, TunnelState::Online(Ack {})),
                "Tunnel",
                Fine,
            ),
            (
                |f| tunnelled(f, TunnelState::Starting(Ack {})),
                "Tunnel",
                Look,
            ),
            (
                |f| tunnelled(f, TunnelState::Visit("https://x".into())),
                "Tunnel",
                Broken,
            ),
            (|f| f.relay = Some(Reach::Online(Ack {})), "Relay", Fine),
            (
                |f| f.relay = Some(Reach::Problem("no".into())),
                "Relay",
                Broken,
            ),
            (|f| f.database = Err("gone".into()), "Database", Broken),
            (|f| f.last_backup = Ok(None), "Last backup", Look),
            (
                |f| f.last_backup = Err("gone".into()),
                "Last backup",
                Broken,
            ),
            (|f| f.backup_every_hours = 0, "Last backup", Look),
            (
                |f| f.last_backup = Ok(Some(NOW - 49 * HOUR_MS)),
                "Last backup",
                Broken,
            ),
            (|f| f.disk_free = 9 * GIB, "Disk space", Look),
            (|f| f.disk_free = 5 * GIB, "Disk space", Broken),
            (
                |f| (f.keep_disk_free, f.disk_free) = (0, GIB - 1),
                "Disk space",
                Look,
            ),
            (
                |f| f.database = Ok(NOW + CLOCK_SLACK_MS + 1),
                "Clock",
                Broken,
            ),
            (|f| f.database = Ok(NOW + CLOCK_SLACK_MS), "Clock", Fine),
            (|f| f.relays_calls = false, "Call port", Broken),
            (|f| f.slept_at = Some(NOW - DAY_MS), "Sleep", Look),
            (|f| f.slept_at = Some(NOW - 8 * DAY_MS), "Sleep", Fine),
            (|_| {}, "Version", Fine),
        ];
        let all = checks(&well());
        assert!(
            all.iter()
                .all(|c| c.state == Fine as i32 && c.next.is_empty()),
            "{all:?}"
        );
        // No tunnel and no relay: nothing to say of them.
        assert!(
            all.iter()
                .all(|c| c.title != "Tunnel" && c.title != "Relay")
        );
        for (case, (change, title, state)) in cases.into_iter().enumerate() {
            let mut facts = well();
            change(&mut facts);
            let found = checks(&facts);
            let check = found.iter().find(|c| c.title == title);
            let check = check.unwrap_or_else(|| panic!("case {case}: no {title}"));
            assert_eq!(check.state, state as i32, "case {case}");
            assert_eq!(check.next.is_empty(), state == Fine, "case {case}");
            assert!(found.windows(2).all(|w| w[0].state >= w[1].state));
        }
    }

    #[test]
    fn a_certificates_end_is_read_in_both_ways_of_writing_it() {
        // Two digits of year until 2049, four from 2050.
        for (year, month, day) in [(2031, 5, 6), (2049, 12, 31), (2050, 1, 1), (2101, 2, 3)] {
            let mut params = rcgen::CertificateParams::new(vec!["x.example".into()]).unwrap();
            params.not_after = rcgen::date_time_ymd(year, month, day);
            let key = rcgen::KeyPair::generate().unwrap();
            let certificate = params.self_signed(&key).unwrap();
            let midnight = jiff::civil::date(year as i16, month as i8, day as i8).at(0, 0, 0, 0);
            let expected = jiff::tz::TimeZone::UTC.to_timestamp(midnight).unwrap();
            let expected = expected.as_millisecond();
            assert_eq!(certificate_end(certificate.der()), Some(expected), "{year}");
            assert_eq!(certificate_end(&certificate.der()[..40]), None);
        }
        assert_eq!(certificate_end(&[]), None);
        assert_eq!(certificate_end(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff]), None);
    }
}
