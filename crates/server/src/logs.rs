//! The server's log: printed, and the latest lines kept in memory for the dashboard.
//!
//! No line may hold a key, a token, an invite code, message text, a file name or anybody's address. Ours are written
//! that way; other crates are heard from `warn` up, and whatever is left that looks like a secret or an address is
//! masked before a line is printed or kept.

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Mutex, OnceLock, PoisonError};

use log::{LevelFilter, Log, Metadata, Record};
use oniontato_admin_api::{LogLine, LogLines};

use crate::Error;
use crate::app::system_ms;
use crate::stats::go_on_from;

/// The lines kept.
const LINES: usize = 2000;
/// What one kept line may hold.
const LINE_BYTES: usize = 2000;

/// The levels that can be chosen, as `server.json` and the admin API write them.
const LEVELS: [(&str, LevelFilter); 5] = [
    ("off", LevelFilter::Off),
    ("error", LevelFilter::Error),
    ("warn", LevelFilter::Warn),
    ("info", LevelFilter::Info),
    ("debug", LevelFilter::Debug),
];

/// Whose lines follow the chosen level. Everybody else is heard from `warn` up: what they say below that was never
/// read for secrets. `rustls_acme` says how getting a certificate goes, which names only the server's domain.
const HEARD: [(&str, Option<LevelFilter>); 2] = [
    ("oniontato", None),
    ("rustls_acme", Some(LevelFilter::Info)),
];

fn parse(level: &str) -> Option<LevelFilter> {
    let found = LEVELS.iter().find(|(name, _)| *name == level);
    found.map(|(_, filter)| *filter)
}

fn name(level: LevelFilter) -> &'static str {
    let found = LEVELS.iter().find(|(_, filter)| *filter == level);
    // `trace` is never chosen.
    found.map_or("debug", |(name, _)| name)
}

/// The most that is heard from `target` when the chosen level is `chosen`.
fn ceiling(target: &str, chosen: LevelFilter) -> LevelFilter {
    HEARD
        .iter()
        .find(|(crate_name, _)| target.starts_with(crate_name))
        .map_or(LevelFilter::Warn, |(_, most)| most.unwrap_or(chosen))
        .min(chosen)
}

/// A run of these may be a secret: what our tokens, codes and keys are written with.
fn in_token(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '=')
}

/// Whether a run is random enough to be a token, a code or a key, and not a word, a number or a version.
fn secret(run: &str) -> bool {
    if run.len() < 20 {
        return false;
    }
    let has = |is: fn(&u8) -> bool| run.bytes().any(|b| is(&b));
    let hex = run.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    let mixed = has(u8::is_ascii_lowercase) && has(u8::is_ascii_uppercase);
    let changes = run
        .as_bytes()
        .windows(2)
        .filter(|pair| {
            pair.iter().all(u8::is_ascii_alphabetic)
                && pair[0].is_ascii_lowercase() != pair[1].is_ascii_lowercase()
        })
        .count();
    hex || mixed && (has(u8::is_ascii_digit) || changes > 8)
}

/// A run of these may be an address.
fn in_address(c: char) -> bool {
    c.is_ascii_hexdigit() || matches!(c, '.' | ':' | '[' | ']')
}

fn is_address(run: &str) -> bool {
    run.parse::<IpAddr>().is_ok()
        || run.parse::<SocketAddr>().is_ok()
        || run.trim_matches(['[', ']']).parse::<IpAddr>().is_ok()
}

/// A run as it is, and without the punctuation around it that may be the sentence's.
const CORES: [fn(&str) -> &str; 4] = [
    |run| run,
    |run| run.trim_end_matches('.'),
    |run| run.trim_end_matches(['.', ':']),
    |run| run.trim_matches(['.', ':']),
];

/// Replaces what `is` looked for in every run of `part` characters. What touches a letter or a digit is a piece of a
/// word, like the `::E` of a path in code.
fn replace(text: &str, part: fn(char) -> bool, is: fn(&str) -> bool, with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut copied, mut from) = (0, 0);
    while let Some(start) = text[from..].find(part).map(|at| from + at) {
        let end = text[start..]
            .find(|c| !part(c))
            .map_or(text.len(), |at| start + at);
        let run = &text[start..end];
        let found = CORES.iter().find_map(|core| {
            let core = core(run);
            // A core is a slice of the run: where it sits in the text.
            let at = start + (core.as_ptr() as usize - run.as_ptr() as usize);
            let apart = !text[..at].ends_with(char::is_alphanumeric)
                && !text[at + core.len()..].starts_with(char::is_alphanumeric);
            (apart && is(core)).then_some((at, at + core.len()))
        });
        if let Some((at, to)) = found {
            out.push_str(&text[copied..at]);
            out.push_str(with);
            copied = to;
        }
        from = end;
    }
    out.push_str(&text[copied..]);
    out
}

/// The line without what must not be in it.
fn mask(text: &str) -> String {
    let text = replace(text, in_address, is_address, "[address]");
    replace(&text, in_token, secret, "[secret]")
}

struct Logger {
    printer: env_logger::Logger,
    chosen: Mutex<LevelFilter>,
    /// Numbered from 1, the latest last.
    lines: Mutex<(u64, VecDeque<LogLine>)>,
}

impl Logger {
    fn new(level: LevelFilter, print_to: env_logger::Target) -> Self {
        // It only writes: what to write is decided here.
        let printer = env_logger::Builder::new()
            .filter_level(LevelFilter::Trace)
            .target(print_to)
            .build();
        Self {
            printer,
            chosen: Mutex::new(level),
            lines: Mutex::default(),
        }
    }

    fn chosen(&self) -> LevelFilter {
        *self.chosen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn after(&self, n: u64) -> Vec<LogLine> {
        let lines = self.lines.lock().unwrap_or_else(PoisonError::into_inner);
        let n = go_on_from(n, lines.0);
        lines.1.iter().filter(|line| line.n > n).cloned().collect()
    }
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= ceiling(metadata.target(), self.chosen())
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let mut text = mask(&record.args().to_string());
        self.printer.log(
            &Record::builder()
                .metadata(record.metadata().clone())
                .args(format_args!("{text}"))
                .build(),
        );
        text.truncate(text.floor_char_boundary(LINE_BYTES));
        let mut lines = self.lines.lock().unwrap_or_else(PoisonError::into_inner);
        lines.0 += 1;
        if lines.1.len() == LINES {
            lines.1.pop_front();
        }
        let line = LogLine {
            n: lines.0,
            at: system_ms(),
            level: name(record.level().to_level_filter()).to_owned(),
            target: record.target().to_owned(),
            text,
        };
        lines.1.push_back(line);
    }

    fn flush(&self) {
        self.printer.flush();
    }
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// Makes this the process's logger. `level` is one of [`LEVELS`]; a logger set before stays.
pub fn init(level: &str, print_to: env_logger::Target) {
    let level = parse(level).unwrap_or(LevelFilter::Info);
    let logger = LOGGER.get_or_init(|| Logger::new(level, print_to));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(level);
    }
}

/// The lines after number `n` and the level in force.
pub fn lines(n: u64) -> LogLines {
    let logger = LOGGER.get();
    LogLines {
        lines: logger.map(|logger| logger.after(n)).unwrap_or_default(),
        level: name(logger.map_or(LevelFilter::Off, Logger::chosen)).to_owned(),
    }
}

/// Changes what is heard from now until the server stops.
pub fn set_level(level: &str) -> Result<(), Error> {
    let level = parse(level)
        .ok_or_else(|| Error::bad_request("The log level is off, error, warn, info or debug."))?;
    if let Some(logger) = LOGGER.get() {
        *logger.chosen.lock().unwrap_or_else(PoisonError::into_inner) = level;
        log::set_max_level(level);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_secrets_are_masked_and_the_rest_reads_as_written() {
        for (line, masked) in [
            ("peer 203.0.113.9 gone", "peer [address] gone"),
            ("from 203.0.113.9:50000.", "from [address]."),
            ("listening on 0.0.0.0:8443", "listening on [address]"),
            ("at 2001:db8::7: refused", "at [address]: refused"),
            ("at [2001:db8::7]:443 now", "at [address] now"),
            ("zone fe80::1%eth0 up", "zone [address]%eth0 up"),
            (
                "addr:203.0.113.9 and fe80::",
                "addr:[address] and [address]",
            ),
            ("mapped ::ffff:10.0.0.1", "mapped [address]"),
            ("https://10.1.2.3:8443/x", "https://[address]/x"),
            ("token q3ZkT9bHf0LxW2nRsD7aPcVm1eY", "token [secret]"),
            ("noDigitsButVeryMixedCaseTokenHereAbCd", "[secret]"),
            (
                "Ticket 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                "Ticket [secret]",
            ),
            (
                "oniontato://join/CiQKImh0dHBzOi8vY2hhdC5leGFtcGxlLm9yZxIE9x",
                "oniontato://join/[secret]",
            ),
            (
                "version 0.2.0 at 12:34:56, 1767168000 ms, port 3478",
                "version 0.2.0 at 12:34:56, 1767168000 ms, port 3478",
            ),
            (
                "rustls::Error InappropriateHandshakeMessage TLS13_CHACHA20_POLY1305_SHA256",
                "rustls::Error InappropriateHandshakeMessage TLS13_CHACHA20_POLY1305_SHA256",
            ),
            (
                "error 10054 (os error 111): std::fs dead beef, stream 3/17",
                "error 10054 (os error 111): std::fs dead beef, stream 3/17",
            ),
        ] {
            assert_eq!(mask(line), masked, "{line}");
        }
    }

    #[test]
    fn only_our_own_crates_go_below_warn() {
        use LevelFilter::{Debug, Error, Info, Off, Warn};
        for (target, chosen, most) in [
            ("oniontato_server::reach", Debug, Debug),
            ("oniontato_tunnel", Info, Info),
            ("rustls_acme::state", Debug, Info),
            ("turn::server", Debug, Warn),
            ("webrtc_util::conn", Info, Warn),
            ("hyper::proto", Debug, Warn),
            ("turn::server", Error, Error),
            ("oniontato_server", Off, Off),
        ] {
            assert_eq!(ceiling(target, chosen), most, "{target} {chosen}");
        }
    }

    #[test]
    fn the_lines_kept_stay_bounded_and_go_on_from_a_number() {
        let logger = Logger::new(
            LevelFilter::Info,
            env_logger::Target::Pipe(Box::new(std::io::sink())),
        );
        let long = "y ".repeat(LINE_BYTES);
        for _ in 0..LINES + 5 {
            logger.log(
                &Record::builder()
                    .target("oniontato_server")
                    .level(log::Level::Info)
                    .args(format_args!("{long}"))
                    .build(),
            );
        }
        let kept = logger.after(0);
        assert_eq!(kept.len(), LINES);
        assert_eq!((kept[0].n, kept[0].text.len()), (6, LINE_BYTES));
        assert_eq!(logger.after(LINES as u64 + 3).len(), 2);
        // Asked by somebody who read further in the run before this one.
        assert_eq!(logger.after(LINES as u64 + 500).len(), LINES);
    }
}
