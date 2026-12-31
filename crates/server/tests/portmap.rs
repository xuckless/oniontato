//! The server against a stand-in router on loopback: each way of asking, each outcome, and that nothing of ours is
//! left behind. No real router is asked anything. PCP and NAT-PMP have one fixed port, so every test has its router on
//! a loopback address of its own.

#![allow(clippy::unwrap_used)]

#[path = "../../../tests/e2e/tests/common/router.rs"]
mod standin;

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use oniontato_admin_api::{Ack, Direct, Tunnel, WayChoice, way_choice::Way};
use oniontato_server::helper::{self, Programs};
use oniontato_server::portmap::{self, Outcome};
use oniontato_server::{App, config::Config, reach, router, turn};
use standin::{Behaviour, Beside, PCP, PUBLIC, Pmp, SILENT, Standin, UDP};
use tokio::net::UdpSocket;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

const PATIENCE: Duration = Duration::from_secs(20);
/// Where a test's router is. macOS has one loopback address alone, so there the tests take turns.
fn at(test: u8) -> Ipv4Addr {
    let own = if cfg!(target_os = "macos") { 1 } else { test };
    Ipv4Addr::new(127, 0, 0, own)
}
async fn free_udp() -> u16 {
    let socket = UdpSocket::bind("0.0.0.0:0").await.unwrap();
    socket.local_addr().unwrap().port()
}

/// The outside addresses among the server's own, and among those calls are offered.
fn outside(app: &App) -> (Vec<String>, Vec<String>) {
    let mut origins = reach::addresses(app);
    // Neither this computer by name, nor on the stand-in's network.
    origins.retain(|origin| !origin.contains("//localhost") && !origin.contains("//127."));
    let mut relays = app.calls.relay_addresses();
    relays.retain(|relay| !relay.starts_with(':'));
    (origins, relays)
}

/// A server whose host chose the router, asking the stand-in.
struct Server {
    app: Arc<App>,
    serving: JoinHandle<()>,
    _relay: turn::Server,
    dir: tempfile::TempDir,
}

impl Server {
    async fn start(router_at: &Standin) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.0.listen = "127.0.0.1:0".to_owned();
        config.0.call_port = u32::from(free_udp().await);
        config.0.data_dir = dir.path().to_string_lossy().into_owned();
        config.0.direct = Direct::Router as i32;
        let app = App::open(config, dir.path()).await.unwrap();
        let relay = turn::start(&app).await.unwrap();
        // No program to run: a tunnel that stands in for the router is chosen, and goes no further.
        let programs = Programs {
            cloudflared: None,
            tailscale: Vec::new(),
            ..Programs::default()
        };
        app.tunnels.programs.set(programs).unwrap();
        app.portmap.ask(portmap::Router::At {
            address: router_at.inner.host,
            search: router_at.search,
        });
        let shared = app.clone();
        let serving = tokio::spawn(async move {
            reach::serve(shared.clone(), router(shared)).await.unwrap();
        });
        Self {
            app,
            serving,
            _relay: relay,
            dir,
        }
    }

    /// The first outcome that passes.
    async fn outcome(&self, passes: impl Fn(Outcome) -> bool) -> Outcome {
        let mut outcomes = self.app.portmap.outcomes();
        let found = timeout(PATIENCE, outcomes.wait_for(|outcome| passes(*outcome))).await;
        *found.expect("an outcome in time").unwrap()
    }

    async fn settled(&self) -> Outcome {
        self.outcome(|outcome| !matches!(outcome, Outcome::Off | Outcome::Asking))
            .await
    }

    async fn stop(self) {
        self.app.stopping.send_replace(true);
        timeout(PATIENCE, self.serving).await.unwrap().unwrap();
    }
}

/// What an outcome is, apart from the ports in it.
#[derive(Debug, PartialEq)]
enum Is {
    Opened,
    NoAnswer,
    Refused,
    Shared,
}

fn is(outcome: Outcome) -> Is {
    match outcome {
        Outcome::Opened { .. } => Is::Opened,
        Outcome::NoAnswer => Is::NoAnswer,
        Outcome::Refused => Is::Refused,
        Outcome::Shared => Is::Shared,
        Outcome::Off | Outcome::Asking => unreachable!("not settled"),
    }
}

async fn tunnelled(app: &App, expected: Tunnel, name: &str) {
    let passes = timeout(PATIENCE, async {
        while reach::tunnel_status(app).chosen() != expected {
            sleep(Duration::from_millis(50)).await;
        }
    });
    assert!(passes.await.is_ok(), "{name}: no {expected:?}");
}

/// The outside port for QUIC, while the router holds one.
fn quic(outcome: Outcome) -> Option<u16> {
    match outcome {
        Outcome::Opened { quic, .. } => quic,
        _ => None,
    }
}

/// Each router is asked once by a fresh server: what comes of it, what the server says of itself, and that the ports
/// are given back.
async fn settles(host: Ipv4Addr, rows: &[(&str, Behaviour, Is)]) {
    for (name, behaviour, expected) in rows {
        let standin = Standin::start(host, *behaviour).await;
        let server = Server::start(&standin).await;
        let outcome = server.settled().await;
        assert_eq!(is(outcome), *expected, "{name}");
        let opened = matches!(outcome, Outcome::Opened { .. });
        if opened {
            // The third, for QUIC, comes after the way in is said.
            server.outcome(|outcome| quic(outcome).is_some()).await;
        }
        assert_eq!(standin.open(), if opened { 3 } else { 0 }, "{name}");
        assert_eq!(outcome.problem().is_none(), opened, "{name}");
        // Without a port the free tunnel stands in, by itself.
        let tunnel = if opened {
            Tunnel::None
        } else {
            Tunnel::Cloudflare
        };
        tunnelled(&server.app, tunnel, name).await;
        let (origins, relays) = outside(&server.app);
        assert_eq!(!origins.is_empty(), opened, "{name}: {origins:?}");
        assert_eq!(!relays.is_empty(), opened, "{name}: {relays:?}");
        // A few requests and no more: at most three ports asked for, each way, and what it takes to close.
        sleep(Duration::from_secs(1)).await;
        let asked = standin.inner.held.lock().unwrap().asked;
        assert!(asked <= 12, "{name}: asked {asked} times");
        server.stop().await;
        assert_eq!(standin.open(), 0, "{name}: given back");
        standin.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_router_that_answers_is_taken_at_its_word() {
    let says = |pmp| Behaviour { pmp, ..PCP };
    let from = |address| Behaviour { address, ..PCP };
    settles(
        at(2),
        &[
            ("PCP", PCP, Is::Opened),
            ("NAT-PMP alone", says(Pmp::Older), Is::Opened),
            (
                "it says no",
                says(Pmp::Refusing { udp_only: false }),
                Is::Refused,
            ),
            (
                "it says no to the calls port alone",
                says(Pmp::Refusing { udp_only: true }),
                Is::Refused,
            ),
            (
                "the provider's shared address",
                from(Ipv4Addr::new(100, 64, 3, 4)),
                Is::Shared,
            ),
        ],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_router_that_only_speaks_upnp_is_asked_that_way() {
    let upnp = |taken| Behaviour {
        upnp: Some(taken),
        ..SILENT
    };
    settles(
        at(3),
        &[
            ("UPnP alone", upnp(0), Is::Opened),
            ("a port that is somebody's", upnp(1), Is::Opened),
        ],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_router_with_nothing_to_give_over_upnp() {
    let second_router = Behaviour {
        address: Ipv4Addr::new(192, 168, 1, 2),
        upnp: Some(0),
        ..SILENT
    };
    let all_taken = Behaviour {
        upnp: Some(100),
        ..SILENT
    };
    settles(
        at(4),
        &[
            ("every port asked for is taken", all_taken, Is::Refused),
            ("a second router in front", second_router, Is::Shared),
        ],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_router_that_does_not_answer() {
    settles(at(5), &[("nothing answers", SILENT, Is::NoAnswer)]).await;
}

/// Waits until the server's outside addresses are these two, or none.
async fn becomes(app: &App, expected: Option<(Ipv4Addr, u16, u16)>, name: &str) {
    let expected = expected.map_or_else(Default::default, |(address, web, calls)| {
        (
            vec![format!("https://{address}:{web}")],
            vec![format!("{address}:{calls}")],
        )
    });
    let passes = timeout(PATIENCE, async {
        while outside(app) != expected {
            sleep(Duration::from_millis(50)).await;
        }
    });
    let passed = passes.await.is_ok();
    assert!(passed, "{name}: {:?}, not {expected:?}", outside(app));
}

/// The two inside ports, as opened on a router that gives the same outside.
fn ports(outcome: Outcome) -> (u16, u16) {
    let Outcome::Opened { address, call, .. } = outcome else {
        panic!("not opened: {outcome:?}");
    };
    (address.port(), call)
}

#[tokio::test(flavor = "multi_thread")]
async fn open_ports_follow_the_router() {
    const NEW: Ipv4Addr = Ipv4Addr::new(198, 51, 100, 7);
    let short = Behaviour { lifetime: 2, ..PCP };
    let standin = Standin::start(at(6), short).await;
    let server = Server::start(&standin).await;
    let (web, calls) = ports(server.settled().await);
    becomes(&server.app, Some((PUBLIC, web, calls)), "opened").await;

    standin.inner.behaviour.lock().unwrap().address = NEW;
    becomes(&server.app, Some((NEW, web, calls)), "another address").await;

    standin.inner.behaviour.lock().unwrap().shift = 1;
    let moved = Some((NEW, web + 1, calls + 1));
    becomes(&server.app, moved, "other outside ports").await;

    standin.inner.held.lock().unwrap().open.clear();
    timeout(PATIENCE, async {
        while standin.open() < 3 {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("a router that restarted is told again");

    // Three datagrams are one request and its repeats. Nothing is taken back over one.
    let outcomes = server.app.portmap.outcomes();
    standin.inner.behaviour.lock().unwrap().deaf = 3;
    sleep(Duration::from_secs(6)).await;
    assert_eq!(standin.inner.behaviour.lock().unwrap().deaf, 0);
    assert!(
        !outcomes.has_changed().unwrap(),
        "one renewal went unanswered"
    );
    becomes(&server.app, moved, "one renewal went unanswered").await;

    standin.inner.behaviour.lock().unwrap().pmp = Pmp::Silent;
    server.outcome(|outcome| outcome == Outcome::NoAnswer).await;
    becomes(&server.app, None, "the router is gone").await;

    standin.inner.behaviour.lock().unwrap().pmp = Pmp::Pcp;
    server.app.portmap.again();
    becomes(&server.app, moved, "asked again").await;

    // No longer wanted: the ports are given back while the server goes on.
    server.app.portmap.want(false);
    server.outcome(|outcome| outcome == Outcome::Off).await;
    becomes(&server.app, None, "no longer wanted").await;
    assert_eq!(standin.open(), 0, "given back before it is said");
    server.stop().await;
    standin.stop().await;
}

/// NAT-PMP and UPnP read the address with a request of its own. The host asking again has it read at once.
#[tokio::test(flavor = "multi_thread")]
async fn the_address_is_read_again_over_nat_pmp_and_upnp() {
    const NEW: Ipv4Addr = Ipv4Addr::new(198, 51, 100, 7);
    let older = Behaviour {
        pmp: Pmp::Older,
        ..PCP
    };
    let upnp = Behaviour {
        upnp: Some(0),
        ..SILENT
    };
    for (name, behaviour) in [("NAT-PMP", older), ("UPnP", upnp)] {
        let standin = Standin::start(at(7), behaviour).await;
        let server = Server::start(&standin).await;
        let (web, calls) = ports(server.settled().await);
        standin.inner.behaviour.lock().unwrap().address = NEW;
        server.app.portmap.again();
        becomes(&server.app, Some((NEW, web, calls)), name).await;
        // An address others share is no way in any more.
        standin.inner.behaviour.lock().unwrap().address = Ipv4Addr::new(100, 64, 3, 4);
        server.app.portmap.again();
        server.outcome(|outcome| outcome == Outcome::Shared).await;
        becomes(&server.app, None, name).await;
        assert_eq!(standin.open(), 0, "{name}");
        server.stop().await;
        standin.stop().await;
    }
}

/// The clicks: people anywhere, another way, and whether to be posted. Each holds at once and is kept for the next
/// start.
#[tokio::test(flavor = "multi_thread")]
async fn a_click_chooses_the_way_and_it_holds_at_once() {
    let standin = Standin::start(at(8), PCP).await;
    let server = Server::start(&standin).await;
    server.settled().await;
    let app = &server.app;
    let click = |way: Way, private: Option<bool>| {
        helper::choose(
            app,
            WayChoice {
                way: Some(way),
                keep_address_private: private,
            },
        )
    };
    let kept = || Config::load(server.dir.path()).unwrap().0;
    let (web, calls) = ports(app.portmap.outcome());
    // People at home come first only after those outside: both are told, outside first.
    let addresses = reach::addresses(app);
    assert_eq!(
        addresses,
        [
            format!("https://{PUBLIC}:{web}"),
            format!("https://127.0.0.1:{web}"),
        ]
    );

    click(Way::Tunnel(Tunnel::None as i32), None).await.unwrap();
    server.outcome(|outcome| outcome == Outcome::Off).await;
    becomes(app, None, "stopped").await;
    assert_eq!(standin.open(), 0, "given back");
    assert_eq!(kept().direct(), Direct::Off);
    tunnelled(app, Tunnel::None, "stopped").await;

    click(Way::Anywhere(Ack {}), Some(true)).await.unwrap();
    becomes(app, Some((PUBLIC, web, calls)), "people anywhere").await;
    assert_eq!(kept().direct(), Direct::Router);
    assert!(kept().keep_address_private);

    // The router says no this time: the tunnel is chosen, and stays chosen when clicked again.
    standin.inner.behaviour.lock().unwrap().pmp = Pmp::Refusing { udp_only: false };
    click(Way::Tunnel(Tunnel::None as i32), None).await.unwrap();
    server.outcome(|outcome| outcome == Outcome::Off).await;
    click(Way::Anywhere(Ack {}), Some(false)).await.unwrap();
    server.outcome(|outcome| outcome == Outcome::Refused).await;
    tunnelled(app, Tunnel::Cloudflare, "refused").await;
    assert!(!kept().keep_address_private);
    let problem = app.portmap.outcome().problem().unwrap();
    assert!(problem.contains("doesn't let Oniontato open a port"));
    let status = click(Way::Anywhere(Ack {}), None).await.unwrap();
    assert_eq!(status.chosen(), Tunnel::Cloudflare);

    // And it opens after all: the tunnel goes.
    standin.inner.behaviour.lock().unwrap().pmp = Pmp::Pcp;
    app.portmap.again();
    tunnelled(app, Tunnel::None, "opened after all").await;
    server.stop().await;
    standin.stop().await;
}

/// The check that goes out and comes back passes for this server alone.
#[tokio::test(flavor = "multi_thread")]
async fn an_address_leads_back_only_to_the_server_behind_it() {
    // Two servers in one home. A second router would wait for ever on a Mac, where both have the same address.
    let standin = Standin::start(at(9), PCP).await;
    let server = Server::start(&standin).await;
    let other = Server::start(&standin).await;
    let (own, _) = ports(server.settled().await);
    let (another, _) = ports(other.settled().await);
    for (name, port, expected) in [("its own", own, true), ("another's", another, false)] {
        let origin = format!("https://127.0.0.1:{port}");
        let back = portmap::leads_back(&server.app, &origin).await;
        assert_eq!(back, expected, "{name}");
    }
    server.stop().await;
    other.stop().await;
    standin.stop().await;
}

/// UDP for QUIC is asked for beside the two ports, over whichever way gave them, and nothing about the way in rests on
/// it.
#[tokio::test(flavor = "multi_thread")]
async fn udp_for_quic_is_asked_for_beside_the_way_in() {
    let older = Behaviour {
        pmp: Pmp::Older,
        ..PCP
    };
    let upnp = Behaviour {
        upnp: Some(0),
        ..SILENT
    };
    for (way, behaviour) in [("PCP", PCP), ("NAT-PMP", older), ("UPnP", upnp)] {
        for (answer, beside) in [
            ("given", Beside::Given),
            ("another number", Beside::Given),
            ("refused", Beside::Refused),
            ("silent", Beside::Silent),
        ] {
            let name = format!("{way}, {answer}");
            let shift = u16::from(answer == "another number");
            let behaviour = Behaviour {
                beside,
                shift,
                ..behaviour
            };
            let standin = Standin::start(at(10), behaviour).await;
            let server = Server::start(&standin).await;
            let given = beside == Beside::Given;
            // Either it holds the port, or it has asked and gone without.
            timeout(PATIENCE, async {
                while standin.inner.held.lock().unwrap().beside == 0
                    || given && quic(server.app.portmap.outcome()).is_none()
                {
                    sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .expect("it is asked for");
            let outcome = server.app.portmap.outcome();
            assert_eq!(is(outcome), Is::Opened, "{name}");
            let held = {
                let held = standin.inner.held.lock().unwrap();
                held.open.iter().filter(|(p, _)| *p == UDP).count()
            };
            assert_eq!(held, if given { 2 } else { 1 }, "{name}");
            assert_eq!(quic(outcome).is_some(), given, "{name}");
            // What the router gave, whatever number that is: over UPnP the server picks the outside one.
            if way != "UPnP" {
                let (web, _) = ports(outcome);
                assert_eq!(quic(outcome), given.then_some(web), "{name}");
            }
            tunnelled(&server.app, Tunnel::None, &name).await;
            // Asked once: no more for what was said no to.
            sleep(Duration::from_secs(1)).await;
            let asked = standin.inner.held.lock().unwrap().beside;
            // Unanswered, one request is sent three times.
            assert!(
                asked <= if beside == Beside::Silent { 3 } else { 1 },
                "{name}: {asked}"
            );
            server.stop().await;
            assert_eq!(standin.open(), 0, "{name}: given back");
            standin.stop().await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn udp_for_quic_lost_at_renewal_is_let_go_and_the_way_in_stays() {
    let short = Behaviour { lifetime: 2, ..PCP };
    for beside in [Beside::Refused, Beside::Silent] {
        let standin = Standin::start(at(11), short).await;
        let server = Server::start(&standin).await;
        let opened = server.outcome(|outcome| quic(outcome).is_some()).await;
        let (web, calls) = ports(opened);
        let mut outcomes = server.app.portmap.outcomes();
        standin.inner.behaviour.lock().unwrap().beside = beside;
        server
            .outcome(|outcome| is(outcome) == Is::Opened && quic(outcome).is_none())
            .await;
        becomes(&server.app, Some((PUBLIC, web, calls)), "the way in").await;
        assert_eq!(standin.open(), 2);
        // And stays let go.
        let asked = standin.inner.held.lock().unwrap().beside;
        outcomes.mark_unchanged();
        sleep(Duration::from_secs(3)).await;
        assert_eq!(standin.inner.held.lock().unwrap().beside, asked);
        assert!(!outcomes.has_changed().unwrap());
        server.stop().await;
        assert_eq!(standin.open(), 0);
        standin.stop().await;
    }
}
