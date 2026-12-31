//! The link's transitions, the child's end, and the dashboard keeping a real server on loopback.

use std::{
    net::{TcpListener, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use oniontato_admin_api::{Ack, DashboardAccess, ServerConfig, Status, status::Reach};
use parallax::{
    gpui::{self, Entity, TestAppContext},
    prelude::*,
};
use tempfile::TempDir;

use super::{Crashes, Ended, Here, Host, Link, LinkEvent, Process, Seen, Then, program};
#[cfg(unix)]
use super::{GRACE, start};
use crate::{
    api::{Api, plain},
    dashboard::{Dashboard, Data, Load, Page},
    page_tests::{self, stand_in},
};

/// Long enough for a build machine that is busy; reaching it is a failure.
const PATIENCE: Duration = Duration::from_secs(60);

pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < end, "gave up waiting: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_program_is_looked_for_beside_the_dashboard_first() {
    let folder = TempDir::new().expect("a folder");
    let name = format!("oniontato-server{}", std::env::consts::EXE_SUFFIX);
    let dashboard = folder.path().join("oniontato-dashboard");
    // Nothing beside it: the path is searched.
    assert_eq!(program(Some(&dashboard)), PathBuf::from(&name));
    assert_eq!(program(None), PathBuf::from(&name));
    std::fs::write(folder.path().join(&name), "").expect("written");
    assert_eq!(program(Some(&dashboard)), folder.path().join(&name));
}

pub fn attached(url: &str) -> Host {
    Host::Attached {
        url: url.into(),
        token: "t".into(),
    }
}

pub fn seen() -> Seen {
    Seen {
        api: Arc::new(Api::new("http://127.0.0.1:1", "t").expect("an address")),
        status: Status {
            version: "1".into(),
            started_at: 0,
            server_key: String::new(),
            addresses: Vec::new(),
            reach: Some(Reach::LocalOnly(Ack {})),
            online_devices: 0,
            active_calls: 0,
            storage_used: 0,
            disk_free: 0,
            backups: None,
            people_in_calls: 0,
            files_moving: 0,
            worst: None,
            router: None,
            address_private: false,
            tunnel: None,
            led_here: Vec::new(),
        },
        orgs: Vec::new(),
    }
}

/// A child's host: any program will do, as the link only asks it to stop and looks whether it has.
fn child() -> Host {
    let program = std::env::current_exe().expect("this program");
    let spawned = Command::new(&program)
        .arg("--list")
        .stdout(Stdio::null())
        .spawn()
        .expect("started");
    Host::Child {
        crashes: Crashes::default(),
        process: Process::new(spawned),
        here: Here {
            program,
            data: PathBuf::new(),
        },
    }
}

/// A link as its state, the host it keeps and what went wrong.
fn told(link: &Link) -> (&'static str, &str, Option<&str>) {
    let kept = |host: &Host| match host {
        Host::Attached { url, .. } if url == "a" => "a",
        Host::Attached { .. } => "b",
        Host::Child { .. } => "child",
    };
    match link {
        Link::Off { problem } => ("off", "", problem.as_deref()),
        Link::Connecting { host, problem } => ("connecting", kept(host), problem.as_deref()),
        Link::Up { host, .. } => ("up", kept(host), None),
        Link::Crashed { crashes, .. } => ("crashed", "child", Some(&crashes.last)),
        Link::Stopping { then, .. } => match then {
            Then::Nothing => ("stopping", "child", None),
            Then::StartAgain => ("restarting", "child", None),
        },
    }
}

#[test]
fn every_event_has_its_next_state() {
    type From = fn() -> Link;
    type Event = fn() -> LinkEvent;
    let off: From = || Link::Off {
        problem: Some("before".into()),
    };
    let connecting: From = || Link::Connecting {
        host: attached("a"),
        problem: None,
    };
    let up: From = || Link::Up {
        host: attached("a"),
        seen: seen(),
    };
    let connecting_child: From = || Link::Connecting {
        host: child(),
        problem: None,
    };
    let up_child: From = || Link::Up {
        host: child(),
        seen: seen(),
    };
    let stopping: From = || {
        let host = child();
        Link::Up { host, seen: seen() }.on(LinkEvent::Stop(Then::Nothing))
    };
    let restarting: From = || {
        let host = child();
        Link::Up { host, seen: seen() }.on(LinkEvent::Stop(Then::StartAgain))
    };
    let begin: Event = || LinkEvent::Start(attached("b"));
    let reached: Event = || LinkEvent::Reached(seen());
    let missed: Event = || LinkEvent::Missed("no answer".into());
    let exited: Event = || LinkEvent::Exited(crashed_with("it ended", true));
    let refused: Event = || LinkEvent::Exited(crashed_with("it ended", false));
    let crashed: From = || {
        let host = child();
        Link::Up { host, seen: seen() }.on(LinkEvent::Exited(crashed_with("boom", true)))
    };
    let stop: Event = || LinkEvent::Stop(Then::Nothing);
    let restart: Event = || LinkEvent::Stop(Then::StartAgain);
    let gone: Event = || LinkEvent::Gone;

    let stopped = ("off", "", None);
    let kept = ("off", "", Some("before"));
    let started = ("connecting", "b", None);
    let answered = ("up", "a", None);
    let retrying = ("connecting", "a", Some("no answer"));
    let ended = ("off", "", Some("it ended"));
    let asked = ("stopping", "child", None);
    let again = ("restarting", "child", None);
    let rows = [
        (off, begin, started),
        (off, reached, kept),
        (off, missed, kept),
        (off, exited, kept),
        (off, stop, kept),
        (off, restart, kept),
        (off, gone, kept),
        (connecting, begin, started),
        (connecting, reached, answered),
        (connecting, missed, retrying),
        (connecting, exited, ended),
        (connecting, stop, stopped),
        (connecting, restart, stopped),
        (connecting, gone, ("connecting", "a", None)),
        (up, begin, started),
        (up, reached, answered),
        (up, missed, retrying),
        (up, exited, ended),
        (up, stop, stopped),
        (up, gone, answered),
        (connecting_child, stop, asked),
        (connecting_child, restart, again),
        (up_child, stop, asked),
        (up_child, restart, again),
        (stopping, begin, started),
        (stopping, reached, asked),
        (stopping, missed, asked),
        (stopping, exited, asked),
        (stopping, stop, asked),
        (stopping, restart, again),
        (stopping, gone, stopped),
        (restarting, stop, asked),
        (restarting, gone, stopped),
        (up_child, exited, ("crashed", "child", Some("it ended"))),
        (
            connecting_child,
            exited,
            ("crashed", "child", Some("it ended")),
        ),
        // Starting it again as it is would end the same way.
        (up_child, refused, ended),
        (crashed, begin, started),
        (crashed, reached, ("crashed", "child", Some("boom"))),
        (crashed, missed, ("crashed", "child", Some("boom"))),
        (crashed, gone, ("crashed", "child", Some("boom"))),
        (crashed, stop, ("off", "", Some("boom"))),
        (crashed, restart, ("off", "", Some("boom"))),
        (crashed, refused, ended),
    ];
    for (row, (from, event, next)) in rows.into_iter().enumerate() {
        assert_eq!(told(&from().on(event())), next, "row {row}");
    }
}

/// A shell script standing in for the server: `$3` is the data folder.
#[cfg(unix)]
fn scripted(folder: &Path, body: &str) -> Here {
    use std::os::unix::fs::PermissionsExt as _;
    let program = folder.join("server.sh");
    std::fs::write(&program, format!("#!/bin/sh\n{body}\n")).expect("written");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("runnable");
    Here {
        program,
        data: folder.join("data"),
    }
}

#[cfg(unix)]
#[test]
fn a_child_is_asked_to_stop_and_killed_if_it_will_not() {
    // What it does about SIGTERM, and whether it got to say it was asked.
    let rows = [("echo asked > \"$3/asked\"; exit 0", true), ("", false)];
    for (on_term, asked) in rows {
        let folder = TempDir::new().expect("a folder");
        let here = staying(folder.path(), on_term);
        let data = here.data.clone();
        let host = start(here).expect("started");
        until("the script is up", || !pid(&data).is_empty());
        let running = pid(&data);
        drop(host);
        assert_eq!(data.join("asked").exists(), asked, "{on_term:?}");
        // Gone, and collected: no process by that number is left of it.
        assert!(!alive(&running), "{on_term:?}");
    }
}

/// A script that says who it is and stays until stopped; `on_term` is what it does about SIGTERM.
#[cfg(unix)]
fn staying(folder: &Path, on_term: &str) -> Here {
    // Only `serve` stays: asked anything else, as the probe asks for a token, it fails at once.
    let body = format!(
        "[ \"$1\" = serve ] || exit 1\ntrap '{on_term}' TERM\necho $$ > \"$3/pid\"\n\
         while :; do sleep 0.05; done"
    );
    scripted(folder, &body)
}

/// The number the script wrote, once it has: a new one for each start.
#[cfg(unix)]
fn pid(data: &Path) -> String {
    std::fs::read_to_string(data.join("pid"))
        .ok()
        .filter(|pid| pid.ends_with('\n'))
        .map(|pid| pid.trim().to_owned())
        .unwrap_or_default()
}

fn crashed_with(problem: &str, again: bool) -> Ended {
    Ended {
        problem: problem.into(),
        again,
        at: Instant::now(),
    }
}

#[cfg(unix)]
fn alive(pid: &str) -> bool {
    Path::new("/proc").join(pid).exists()
}

#[cfg(unix)]
#[gpui::test]
fn stopping_keeps_the_window_working_and_quitting_waits(cx: &mut TestAppContext) {
    // What the server does about SIGTERM: go at once, or not at all, which takes the whole grace.
    for on_term in ["exit 0", ""] {
        let folder = TempDir::new().expect("a folder");
        let here = staying(folder.path(), on_term);
        let data = here.data.clone();
        let dashboard = cx.new(|cx| Dashboard::new(Ok(here), stand_in(), cx));
        dashboard.update(cx, |dashboard, cx| dashboard.run_here(cx));
        until("the script is up", || !pid(&data).is_empty());
        let first = pid(&data);

        let asked = Instant::now();
        dashboard.update(cx, |dashboard, cx| {
            dashboard.send(LinkEvent::Stop(Then::StartAgain), cx)
        });
        assert!(
            asked.elapsed() < GRACE / 2,
            "{on_term:?}: asking returns at once"
        );
        dashboard.read_with(cx, |dashboard, _| {
            assert_eq!(told(&dashboard.link).0, "restarting", "{on_term:?}");
        });
        // Gone, then started anew.
        wait(cx, &dashboard, "it has started again", |dashboard| {
            let next = pid(&data);
            matches!(dashboard.link, Link::Connecting { .. }) && !next.is_empty() && next != first
        });
        assert!(!alive(&first), "{on_term:?}");

        let second = pid(&data);
        dashboard.update(cx, |dashboard, _| dashboard.quit());
        assert!(
            !alive(&second),
            "{on_term:?}: nothing is left behind a quit"
        );
    }
}

/// The server: the one `ONIONTATO_SERVER` names, as in CI, or else built by the cargo that built this test.
fn built_server() -> PathBuf {
    if let Some(built) = std::env::var_os("ONIONTATO_SERVER") {
        return built.into();
    }
    // As a test of the server needs it, and among the whole workspace: built in any other way cargo picks other features
    // for what it depends on, and compiles most of it again.
    let built = Command::new(env!("CARGO"))
        .args(["test", "--workspace", "--no-run", "--test", "portmap"])
        .arg("--message-format=json")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stderr(Stdio::inherit())
        .output()
        .expect("cargo runs");
    assert!(built.status.success(), "the server builds");
    String::from_utf8_lossy(&built.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["target"]["name"] == "oniontato-server")
        .filter(|message| message["target"]["kind"][0] == "bin")
        .find_map(|message| message["executable"].as_str().map(PathBuf::from))
        .expect("a program")
}

/// A server's data folder that listens on ports of its own, on this computer only.
pub fn own_folder(program: &Path) -> (TempDir, Here, u16) {
    let folder = TempDir::new().expect("a folder");
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|free| free.local_addr())
        .expect("a port")
        .port();
    let call_port = UdpSocket::bind("127.0.0.1:0")
        .and_then(|free| free.local_addr())
        .expect("a port")
        .port();
    let data = folder.path().join("data");
    std::fs::create_dir(&data).expect("made");
    let config = ServerConfig {
        listen: format!("127.0.0.1:{port}"),
        call_port: call_port.into(),
        max_orgs: 1,
        keep_disk_free: 0,
        dashboard_access: DashboardAccess::ThisComputer as i32,
        backup_every_hours: 24,
        backup_keep: 7,
        backup_encrypted: true,
        log_level: "info".into(),
        ..ServerConfig::default()
    };
    let config = serde_json::to_vec(&config).expect("serialised");
    std::fs::write(data.join("server.json"), config).expect("written");
    let here = Here {
        program: program.to_owned(),
        data,
    };
    (folder, here, port)
}

fn listening(port: u16) -> bool {
    TcpStream::connect(("127.0.0.1", port)).is_ok()
}

/// Lets the dashboard's heartbeat go round until `done`.
fn wait(
    cx: &mut TestAppContext,
    dashboard: &Entity<Dashboard>,
    what: &str,
    done: impl Fn(&Dashboard) -> bool,
) {
    until(what, || {
        cx.advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
        dashboard.read_with(cx, |dashboard, _| done(dashboard))
    });
}

fn up(dashboard: &Dashboard) -> bool {
    matches!(dashboard.link, Link::Up { .. })
}

/// One test for both, so that the server is built once.
#[gpui::test]
fn a_real_server_is_kept_and_does_not_outlive_its_keeper(cx: &mut TestAppContext) {
    let program = built_server();
    the_dashboard_keeps_it(&program, cx);
    it_does_not_outlive_its_keeper(&program);
    page_tests::walk(&program, cx);
    page_tests::first_start(&program, cx);
}

fn the_dashboard_keeps_it(program: &Path, cx: &mut TestAppContext) {
    let (_folder, here, port) = own_folder(program);
    let kept = here.clone();
    let dashboard = cx.new(|cx| Dashboard::new(Ok(kept), stand_in(), cx));
    assert!(!listening(port), "nothing runs before it was ever set up");
    dashboard.update(cx, |dashboard, cx| dashboard.run_here(cx));
    wait(cx, &dashboard, "the server answers", up);
    assert!(listening(port));
    dashboard.update(cx, |dashboard, cx| {
        dashboard.send(LinkEvent::Stop(Then::Nothing), cx)
    });
    wait(cx, &dashboard, "the server has stopped", |dashboard| {
        matches!(dashboard.link, Link::Off { .. })
    });
    assert!(!listening(port), "off means the server is gone");

    // Set up before: the next dashboard starts it by itself.
    let again = cx.new(|cx| Dashboard::new(Ok(here), stand_in(), cx));
    wait(cx, &again, "the server answers again", up);
    again.update(cx, |dashboard, _| dashboard.quit());
    assert!(!listening(port), "quitting waits for the server to be gone");
}

#[cfg(unix)]
#[gpui::test]
fn a_server_that_ends_by_itself_is_told_with_the_end_of_its_log(cx: &mut TestAppContext) {
    let folder = TempDir::new().expect("a folder");
    let here = scripted(folder.path(), "echo the port is taken; exit 3");
    let dashboard = cx.new(|cx| Dashboard::new(Ok(here), stand_in(), cx));
    dashboard.update(cx, |dashboard, cx| dashboard.run_here(cx));
    let ended = |dashboard: &Dashboard| {
        matches!(&dashboard.link, Link::Off { problem: Some(problem) }
            if problem.contains("the port is taken"))
    };
    wait(cx, &dashboard, "the end is told", ended);
}

/// A server that crashes comes back, says why, and stays off once it has crashed too often; one that says it can't
/// start is not tried again.
#[cfg(unix)]
#[gpui::test]
fn a_crashed_server_is_started_again_until_that_is_no_use(cx: &mut TestAppContext) {
    // What the server does when started: `$runs` is how often that was. Then how often it is started, and what is said.
    let rows: [(&str, usize, &str); 3] = [
        ("echo boom; exit 3", 5, "crashed 5 times"),
        ("echo a bad setting; exit 78", 1, "a bad setting"),
        (
            "[ $runs -gt 2 ] && while :; do sleep 0.05; done; echo boom $runs; exit 3",
            3,
            "boom 2",
        ),
    ];
    for (then, starts, said) in rows {
        let folder = TempDir::new().expect("a folder");
        let body = format!(
            "[ \"$1\" = serve ] || exit 1\necho run >> \"$3/runs\"\nruns=$(wc -l < \"$3/runs\")\n{then}"
        );
        let here = scripted(folder.path(), &body);
        let data = here.data.clone();
        let dashboard = cx.new(|cx| Dashboard::new(Ok(here), stand_in(), cx));
        dashboard.update(cx, |dashboard, cx| {
            dashboard.first_pause = Duration::from_millis(1);
            dashboard.run_here(cx);
        });
        let runs = || std::fs::read_to_string(data.join("runs")).unwrap_or_default();
        wait(cx, &dashboard, said, |dashboard| {
            let kept = match &dashboard.link {
                Link::Off { problem } => problem.clone(),
                Link::Connecting {
                    host: Host::Child { crashes, .. },
                    ..
                } if runs().lines().count() == starts => Some(crashes.last.clone()),
                _ => None,
            };
            kept.is_some_and(|kept| kept.contains(said))
        });
        assert_eq!(runs().lines().count(), starts, "{then}");
        // The log of the run before is kept.
        assert_eq!(data.join("server.log.1").exists(), starts > 1, "{then}");
        dashboard.update(cx, |dashboard, _| dashboard.quit());
    }
}

/// A dashboard that dies can't stop anything: the server notices that the pipe to it has closed.
fn it_does_not_outlive_its_keeper(program: &Path) {
    // The flag, and whether closing the server's input ends it.
    for (flag, ends) in [(Some("--until-stdin-closes"), true), (None, false)] {
        let (_folder, here, port) = own_folder(program);
        let spawned = here
            .command("serve")
            .args(flag)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .expect("started");
        // Stopped by its drop, so that a failing row leaves no server running.
        let mut server = Process::new(spawned);
        until("the server listens", || listening(port));
        drop(server.child.stdin.take());
        if ends {
            let mut status = None;
            until("the server ends", || {
                status = server.child.try_wait().expect("asked");
                status.is_some()
            });
            assert!(status.is_some_and(|status| status.success()), "{status:?}");
        } else {
            std::thread::sleep(Duration::from_millis(500));
            assert!(
                server.child.try_wait().expect("asked").is_none(),
                "still running"
            );
        }
    }
}

/// A save the server refuses must leave no value on the form that the org does not have.
#[gpui::test]
fn a_refused_policy_is_asked_for_again(cx: &mut TestAppContext) {
    let dashboard = cx.new(|cx| Dashboard::new(Err("nowhere".into()), stand_in(), cx));
    dashboard.update(cx, |dashboard, cx| {
        dashboard.link = Link::Up {
            host: attached("a"),
            seen: seen(),
        };
        dashboard.page = Page::Settings;
        dashboard.load = Load::Ready(Data::Policy(Default::default()));
        dashboard
            .changes
            .values
            .insert("a".into(), oniontato_policy::Value::Number(1));
        dashboard.act(
            Arc::new(|_| Err(plain("Your role does not allow this."))),
            cx,
        );
    });
    // The page is loaded anew: this server has no org to load it for, which shows that it was asked.
    wait(cx, &dashboard, "the page is asked for again", |dashboard| {
        matches!(dashboard.load, Load::Failed(_))
    });
    dashboard.read_with(cx, |dashboard, _| {
        assert_eq!(
            dashboard.notice,
            Some(plain("Your role does not allow this."))
        );
        assert!(dashboard.changes.values.is_empty() && dashboard.form.is_none());
    });
}
