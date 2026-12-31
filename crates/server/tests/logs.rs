//! What the server's logger lets through, asked of the logger itself: what it prints and what it keeps.

#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::sync::{Arc, Mutex};

use oniontato_server::logs;

#[derive(Clone, Default)]
struct Printed(Arc<Mutex<Vec<u8>>>);

impl Write for Printed {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

const PLANTED: [&str; 6] = [
    // An invite code, a session token and the admin token, as they are made.
    "Vb3xQ9mTz_L0aWc7RkP2sYd4Ehg",
    "h7Gk2LmQ9pXa4RtV8nWc3ZbY6sFd1JeU5oIqC0-MyTw",
    "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
    "203.0.113.77",
    "[2001:db8::7]:50123",
    "2001:db8:aaaa:bbbb:cccc:dddd:eeee:ffff",
];

#[test]
fn what_is_planted_is_neither_printed_nor_kept() {
    let printed = Printed::default();
    logs::init("info", env_logger::Target::Pipe(Box::new(printed.clone())));
    let say = |target: &str, level: log::Level, what: &str| {
        log::log!(target: target, level, "{what}: {}", PLANTED.join(" "));
    };
    let kept = || {
        let lines = logs::lines(0).lines;
        lines
            .into_iter()
            .map(|l| format!("{} {}", l.target, l.text))
            .collect::<Vec<_>>()
            .join("\n")
    };
    use log::Level::{Debug, Error, Info, Warn};
    say("oniontato_server::x", Info, "ours");
    say("oniontato_server::x", Debug, "ours at debug, unheard");
    say("turn::allocation", Info, "theirs at info");
    say("turn::allocation", Error, "their error");
    say("webrtc_util::conn", Warn, "their warning");
    logs::set_level("debug").unwrap();
    say("oniontato_tunnel", Debug, "ours at debug");
    say("hyper::proto", Debug, "theirs at debug");
    assert_eq!(logs::lines(0).level, "debug");
    assert!(logs::set_level("trace").is_err());

    let printed = String::from_utf8(printed.0.lock().unwrap().clone()).unwrap();
    for text in [kept(), printed] {
        for planted in PLANTED {
            assert!(!text.contains(planted), "{planted} in {text}");
        }
        for heard in [
            "ours: [secret]",
            "their error",
            "their warning",
            "ours at debug: ",
        ] {
            assert!(text.contains(heard), "{heard} missing in {text}");
        }
        for unheard in ["unheard", "theirs at info", "theirs at debug"] {
            assert!(!text.contains(unheard), "{unheard} in {text}");
        }
        assert!(text.contains("[address]"));
    }
}
