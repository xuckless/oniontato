//! The server against a stand-in router on loopback: each way of asking, each outcome, and that nothing of ours is
//! left behind. No real router is asked anything. One test, since PCP and NAT-PMP have one fixed port.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use oniontato_admin_api::Direct;
use oniontato_server::portmap::{self, Outcome};
use oniontato_server::{App, config::Config, reach, router};
use tokio::net::{TcpListener, UdpSocket};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

const PATIENCE: Duration = Duration::from_secs(20);
const HERE: Ipv4Addr = Ipv4Addr::LOCALHOST;
/// Reserved for documentation, so it passes for a public address and is nobody's.
const PUBLIC: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 5);
const UDP: u8 = 17;
const TCP: u8 = 6;

/// How the stand-in answers on the PCP and NAT-PMP port.
#[derive(Clone, Copy, PartialEq)]
enum Pmp {
    Silent,
    Pcp,
    /// NAT-PMP alone.
    Older,
    /// PCP that says no, to everything or to UDP alone.
    Refusing {
        udp_only: bool,
    },
}

#[derive(Clone, Copy)]
struct Behaviour {
    pmp: Pmp,
    address: Ipv4Addr,
    /// Whether it speaks UPnP, and how many of the ports asked for first are somebody else's.
    upnp: Option<usize>,
    lifetime: u32,
}

const PCP: Behaviour = Behaviour {
    pmp: Pmp::Pcp,
    address: PUBLIC,
    upnp: None,
    lifetime: 3600,
};

/// What the router holds and was asked.
#[derive(Default)]
struct Held {
    /// Protocol and outside port of each mapping made for us and not given back.
    open: BTreeSet<(u8, u16)>,
    asked: usize,
    taken: usize,
}

struct Box_ {
    behaviour: Mutex<Behaviour>,
    held: Mutex<Held>,
    web: u16,
}

/// The stand-in's sockets and tasks; all end with it.
struct Standin {
    inner: Arc<Box_>,
    search: u16,
    tasks: [JoinHandle<()>; 3],
}

impl Standin {
    async fn start(behaviour: Behaviour) -> Self {
        let pmp = UdpSocket::bind((HERE, 5351)).await.unwrap();
        let search = UdpSocket::bind((HERE, 0)).await.unwrap();
        let web = TcpListener::bind((HERE, 0)).await.unwrap();
        let inner = Arc::new(Box_ {
            behaviour: Mutex::new(behaviour),
            held: Mutex::default(),
            web: web.local_addr().unwrap().port(),
        });
        let at = search.local_addr().unwrap().port();
        let pages = Router::new()
            .route("/root.xml", get(|| async { ROOT }))
            .route("/scpd.xml", get(|| async { scpd() }))
            .route("/control", post(control))
            .with_state(Arc::clone(&inner));
        let tasks = [
            tokio::spawn(answer_pmp(pmp, Arc::clone(&inner))),
            tokio::spawn(answer_search(search, Arc::clone(&inner))),
            tokio::spawn(async move { axum::serve(web, pages).await.unwrap() }),
        ];
        Self {
            inner,
            search: at,
            tasks,
        }
    }

    fn open(&self) -> usize {
        self.inner.held.lock().unwrap().open.len()
    }

    /// Waits until the sockets are free for the next one.
    async fn stop(self) {
        for task in self.tasks {
            task.abort();
            let _ = task.await;
        }
    }
}

async fn answer_pmp(socket: UdpSocket, router: Arc<Box_>) {
    let mut request = [0; 1100];
    loop {
        let (read, from) = socket.recv_from(&mut request).await.unwrap();
        let request = &request[..read];
        let behaviour = *router.behaviour.lock().unwrap();
        // The lock is let go before the answer is sent.
        let answer = {
            let mut held = router.held.lock().unwrap();
            held.asked += 1;
            let port = |at: usize| u16::from_be_bytes([request[at], request[at + 1]]);
            let lasting = |at: usize| request[at..at + 4] != [0; 4];
            match (behaviour.pmp, request[0]) {
                (Pmp::Silent, _) => continue,
                // Version 0, "unsupported version": what an older router says to PCP.
                (Pmp::Older, 2) => vec![0, 0x80, 0, 1, 0, 0, 0, 1],
                (Pmp::Older, _) if request[1] == 0 => {
                    let mut answer = vec![0, 0x80, 0, 0, 0, 0, 0, 1];
                    answer.extend(behaviour.address.octets());
                    answer
                }
                (Pmp::Older, _) => {
                    let protocol = if request[1] == 1 { UDP } else { TCP };
                    let (inside, mut outside) = (port(4), port(6));
                    if lasting(8) {
                        held.open.insert((protocol, outside));
                    } else {
                        // A deletion names only the inside port; the stand-in gives the same outside.
                        outside = 0;
                        held.open.remove(&(protocol, inside));
                    }
                    let mut answer = vec![0, 0x80 | request[1], 0, 0, 0, 0, 0, 1];
                    answer.extend(inside.to_be_bytes());
                    answer.extend(outside.to_be_bytes());
                    answer.extend(if lasting(8) { behaviour.lifetime } else { 0 }.to_be_bytes());
                    answer
                }
                // PCP's MAP: header, nonce at 24, protocol at 36, ports at 40 and 42.
                (pmp, _) => {
                    let (protocol, inside) = (request[36], port(40));
                    let refused = match pmp {
                        Pmp::Refusing { udp_only } => !udp_only || protocol == UDP,
                        _ => false,
                    };
                    let lifetime = if lasting(4) { behaviour.lifetime } else { 0 };
                    if lasting(4) && !refused {
                        held.open.insert((protocol, inside));
                    } else if !lasting(4) {
                        held.open.remove(&(protocol, inside));
                    }
                    let mut answer = vec![2, 0x81, 0, if refused { 2 } else { 0 }];
                    answer.extend(lifetime.to_be_bytes());
                    answer.extend(1_u32.to_be_bytes());
                    answer.extend([0; 12]);
                    answer.extend(&request[24..42]);
                    answer.extend(if lasting(4) { inside } else { 0 }.to_be_bytes());
                    answer.extend(behaviour.address.to_ipv6_mapped().octets());
                    answer
                }
            }
        };
        socket.send_to(&answer, from).await.unwrap();
    }
}

async fn answer_search(socket: UdpSocket, router: Arc<Box_>) {
    let mut request = [0; 1500];
    loop {
        let (_, from) = socket.recv_from(&mut request).await.unwrap();
        if router.behaviour.lock().unwrap().upnp.is_some() {
            let answer = format!(
                "HTTP/1.1 200 OK\r\nLOCATION: http://{HERE}:{}/root.xml\r\n\r\n",
                router.web
            );
            socket.send_to(answer.as_bytes(), from).await.unwrap();
        }
    }
}

const ROOT: &str = r#"<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device><serviceList><service>
<serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>/control</controlURL>
<SCPDURL>/scpd.xml</SCPDURL></service></serviceList></device></root>"#;

/// The actions the router knows, each with its arguments.
fn scpd() -> String {
    let actions = [
        ("GetExternalIPAddress", "NewExternalIPAddress"),
        (
            "AddPortMapping",
            "NewRemoteHost NewExternalPort NewProtocol NewInternalPort NewInternalClient NewEnabled \
             NewPortMappingDescription NewLeaseDuration",
        ),
        (
            "DeletePortMapping",
            "NewRemoteHost NewExternalPort NewProtocol",
        ),
    ];
    let actions: String = actions
        .iter()
        .map(|(name, arguments)| {
            let arguments: String = arguments
                .split(' ')
                .map(|argument| {
                    format!("<argument><name>{argument}</name><direction>in</direction></argument>")
                })
                .collect();
            format!("<action><name>{name}</name><argumentList>{arguments}</argumentList></action>")
        })
        .collect();
    format!("<?xml version=\"1.0\"?><scpd><actionList>{actions}</actionList></scpd>")
}

async fn control(
    State(router): State<Arc<Box_>>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    let action = headers["SOAPAction"].to_str().unwrap().to_owned();
    let value = |name: &str| {
        let after = body.split(&format!("<{name}>")).nth(1)?;
        after.split('<').next().map(str::to_owned)
    };
    let behaviour = *router.behaviour.lock().unwrap();
    let mut held = router.held.lock().unwrap();
    held.asked += 1;
    let envelope = |inner: String| {
        format!(
            "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body>{inner}</s:Body></s:Envelope>"
        )
    };
    let mapping = || {
        let protocol = if value("NewProtocol")? == "UDP" {
            UDP
        } else {
            TCP
        };
        Some((protocol, value("NewExternalPort")?.parse().ok()?))
    };
    if action.contains("GetExternalIPAddress") {
        let address = behaviour.address;
        return (
            StatusCode::OK,
            envelope(format!(
                "<u:GetExternalIPAddressResponse xmlns:u=\"x\"><NewExternalIPAddress>{address}\
                 </NewExternalIPAddress></u:GetExternalIPAddressResponse>"
            )),
        );
    }
    if action.contains("AddPortMapping") {
        if held.taken < behaviour.upnp.unwrap_or_default() {
            held.taken += 1;
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                envelope(
                    "<s:Fault><detail><UPnPError><errorCode>718</errorCode><errorDescription>\
                     ConflictInMappingEntry</errorDescription></UPnPError></detail></s:Fault>"
                        .into(),
                ),
            );
        }
        held.open.insert(mapping().unwrap());
        return (
            StatusCode::OK,
            envelope("<u:AddPortMappingResponse xmlns:u=\"x\"/>".into()),
        );
    }
    let mapping = mapping().unwrap();
    assert!(held.open.remove(&mapping), "only our own are given back");
    (
        StatusCode::OK,
        envelope("<u:DeletePortMappingResponse xmlns:u=\"x\"/>".into()),
    )
}

/// A server whose host chose the router, asking the stand-in.
struct Server {
    app: Arc<App>,
    serving: JoinHandle<()>,
    _dir: tempfile::TempDir,
}

impl Server {
    async fn start(router_at: &Standin) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.0.listen = format!("{HERE}:0");
        config.0.data_dir = dir.path().to_string_lossy().into_owned();
        config.0.direct = Direct::Router as i32;
        let app = App::open(config, dir.path()).await.unwrap();
        app.portmap.ask(portmap::Router::At {
            address: HERE,
            search: router_at.search,
        });
        let shared = app.clone();
        let serving = tokio::spawn(async move {
            reach::serve(shared.clone(), router(shared)).await.unwrap();
        });
        Self {
            app,
            serving,
            _dir: dir,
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

#[tokio::test(flavor = "multi_thread")]
async fn the_router_is_asked_for_two_ports_which_are_given_back() {
    let silent = Behaviour {
        pmp: Pmp::Silent,
        ..PCP
    };
    let rows = [
        ("PCP", PCP, Is::Opened),
        (
            "NAT-PMP alone",
            Behaviour {
                pmp: Pmp::Older,
                ..PCP
            },
            Is::Opened,
        ),
        (
            "UPnP alone",
            Behaviour {
                upnp: Some(0),
                ..silent
            },
            Is::Opened,
        ),
        (
            "a port that is somebody's",
            Behaviour {
                upnp: Some(1),
                ..silent
            },
            Is::Opened,
        ),
        ("nothing answers", silent, Is::NoAnswer),
        (
            "the router says no",
            Behaviour {
                pmp: Pmp::Refusing { udp_only: false },
                ..PCP
            },
            Is::Refused,
        ),
        (
            "every port asked for is taken",
            Behaviour {
                upnp: Some(100),
                ..silent
            },
            Is::Refused,
        ),
        (
            "the calls port alone is refused",
            Behaviour {
                pmp: Pmp::Refusing { udp_only: true },
                ..PCP
            },
            Is::Refused,
        ),
        (
            "the provider's shared address",
            Behaviour {
                address: Ipv4Addr::new(100, 64, 3, 4),
                ..PCP
            },
            Is::Shared,
        ),
        (
            "a second router in front",
            Behaviour {
                address: Ipv4Addr::new(192, 168, 1, 2),
                upnp: Some(0),
                ..silent
            },
            Is::Shared,
        ),
    ];
    for (name, behaviour, expected) in rows {
        let standin = Standin::start(behaviour).await;
        let server = Server::start(&standin).await;
        let outcome = server.settled().await;
        assert_eq!(is(outcome), expected, "{name}");
        let opened = matches!(outcome, Outcome::Opened { .. });
        assert_eq!(standin.open(), if opened { 2 } else { 0 }, "{name}");
        assert_eq!(outcome.problem().is_none(), opened, "{name}");
        // The outside address is one of the server's while the port is open, and only then.
        let outside = reach::addresses(&server.app)
            .iter()
            .any(|origin| origin.starts_with(&format!("https://{PUBLIC}")));
        assert_eq!(outside, opened, "{name}");
        // A few requests and no more: at most three ports asked for, each way, and what it takes to close.
        sleep(Duration::from_secs(1)).await;
        let asked = standin.inner.held.lock().unwrap().asked;
        assert!(asked <= 12, "{name}: asked {asked} times");
        server.stop().await;
        assert_eq!(standin.open(), 0, "{name}: given back");
        standin.stop().await;
    }

    // A lease is renewed; and after a refusal the host asks again.
    let standin = Standin::start(Behaviour {
        pmp: Pmp::Refusing { udp_only: false },
        lifetime: 2,
        ..PCP
    })
    .await;
    let server = Server::start(&standin).await;
    assert_eq!(server.settled().await, Outcome::Refused);
    standin.inner.behaviour.lock().unwrap().pmp = Pmp::Pcp;
    server.app.portmap.again();
    let opened = |outcome| matches!(outcome, Outcome::Opened { .. });
    server.outcome(opened).await;
    let asked = standin.inner.held.lock().unwrap().asked;
    timeout(PATIENCE, async {
        while standin.inner.held.lock().unwrap().asked < asked + 2 {
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("both leases are renewed");
    // No longer wanted: the ports are given back while the server goes on.
    server.app.portmap.want(false);
    server.outcome(|outcome| outcome == Outcome::Off).await;
    timeout(PATIENCE, async {
        while standin.open() > 0 {
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("given back");
    let at: SocketAddr = format!("{PUBLIC}:0").parse().unwrap();
    assert!(
        !reach::addresses(&server.app)
            .iter()
            .any(|origin| origin.contains(&at.ip().to_string()))
    );
    server.stop().await;
    standin.stop().await;
}
