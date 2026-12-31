//! A stand-in for a home router on loopback: PCP, NAT-PMP and UPnP, behaving as a test says. No real router is asked
//! anything. PCP and NAT-PMP have one fixed port, so a test runs one at a time on an address.
// Each test binary uses its own part of this.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use tokio::net::{TcpListener, UdpSocket};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

/// How long the port is waited for, behind every other test that wants it.
const QUEUE: Duration = Duration::from_secs(600);
/// Reserved for documentation, so it passes for a public address and is nobody's.
pub const PUBLIC: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 5);
pub const UDP: u8 = 17;
const TCP: u8 = 6;

/// What becomes of UDP on the web port, asked for beside the two ports that make the way in.
#[derive(Clone, Copy, PartialEq)]
pub enum Beside {
    Given,
    Refused,
    Silent,
}

/// How the stand-in answers on the PCP and NAT-PMP port.
#[derive(Clone, Copy, PartialEq)]
pub enum Pmp {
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
pub struct Behaviour {
    pub pmp: Pmp,
    pub address: Ipv4Addr,
    /// Whether it speaks UPnP, and how many of the ports asked for first are somebody else's.
    pub upnp: Option<usize>,
    pub lifetime: u32,
    /// How far the outside port is from the inside one (PCP and NAT-PMP).
    pub shift: u16,
    /// Datagrams it lets go by unanswered.
    pub deaf: usize,
    pub beside: Beside,
}

pub const PCP: Behaviour = Behaviour {
    pmp: Pmp::Pcp,
    address: PUBLIC,
    upnp: None,
    lifetime: 3600,
    shift: 0,
    deaf: 0,
    beside: Beside::Given,
};
pub const SILENT: Behaviour = Behaviour {
    pmp: Pmp::Silent,
    ..PCP
};

/// What the router holds and was asked.
#[derive(Default)]
pub struct Held {
    /// Protocol and outside port of each mapping made for us and not given back.
    pub open: BTreeSet<(u8, u16)>,
    pub asked: usize,
    /// How often UDP on the web port was asked for, to be made or renewed.
    pub beside: usize,
    /// The inside port of the TCP mapping.
    web: u16,
    taken: usize,
}

pub struct Box_ {
    pub behaviour: Mutex<Behaviour>,
    pub held: Mutex<Held>,
    web: u16,
    pub host: Ipv4Addr,
}

impl Held {
    /// What a request to make or renew a mapping comes to.
    fn asked_for(&mut self, protocol: u8, inside: u16, behaviour: Behaviour) -> Beside {
        if protocol == TCP {
            self.web = inside;
        }
        if protocol != UDP || inside != self.web {
            return Beside::Given;
        }
        self.beside += 1;
        behaviour.beside
    }
}

/// The stand-in's sockets and tasks; all end with it.
pub struct Standin {
    pub inner: Arc<Box_>,
    pub search: u16,
    tasks: [JoinHandle<()>; 3],
}

impl Standin {
    pub async fn start(host: Ipv4Addr, behaviour: Behaviour) -> Self {
        // On a Mac this is the queue behind every other test here.
        let pmp = timeout(QUEUE, async {
            loop {
                match UdpSocket::bind((host, 5351)).await {
                    Ok(socket) => return socket,
                    Err(_) => sleep(Duration::from_millis(100)).await,
                }
            }
        })
        .await
        .expect("the router's port comes free");
        let search = UdpSocket::bind((host, 0)).await.unwrap();
        let web = TcpListener::bind((host, 0)).await.unwrap();
        let inner = Arc::new(Box_ {
            behaviour: Mutex::new(behaviour),
            held: Mutex::default(),
            web: web.local_addr().unwrap().port(),
            host,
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

    pub fn open(&self) -> usize {
        self.inner.held.lock().unwrap().open.len()
    }

    /// Waits until the sockets are free for the next one.
    pub async fn stop(self) {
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
        let behaviour = {
            let mut behaviour = router.behaviour.lock().unwrap();
            if behaviour.deaf > 0 {
                behaviour.deaf -= 1;
                continue;
            }
            *behaviour
        };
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
                    let inside = port(4);
                    let mut outside = inside + behaviour.shift;
                    let becomes = match lasting(8) {
                        true => held.asked_for(protocol, inside, behaviour),
                        false => Beside::Given,
                    };
                    if becomes == Beside::Silent {
                        continue;
                    }
                    if becomes == Beside::Refused {
                        outside = 0;
                    } else if lasting(8) {
                        held.open.insert((protocol, outside));
                    } else {
                        // A deletion names only the inside port; the stand-in gives the same outside.
                        outside = 0;
                        held.open.remove(&(protocol, inside + behaviour.shift));
                    }
                    let code = if becomes == Beside::Refused { 2 } else { 0 };
                    let mut answer = vec![0, 0x80 | request[1], 0, code, 0, 0, 0, 1];
                    answer.extend(inside.to_be_bytes());
                    answer.extend(outside.to_be_bytes());
                    answer.extend(if lasting(8) { behaviour.lifetime } else { 0 }.to_be_bytes());
                    answer
                }
                // PCP's MAP: header, nonce at 24, protocol at 36, ports at 40 and 42.
                (pmp, _) => {
                    let (protocol, inside) = (request[36], port(40));
                    let becomes = match lasting(4) {
                        true => held.asked_for(protocol, inside, behaviour),
                        false => Beside::Given,
                    };
                    if becomes == Beside::Silent {
                        continue;
                    }
                    let refused = becomes == Beside::Refused
                        || match pmp {
                            Pmp::Refusing { udp_only } => !udp_only || protocol == UDP,
                            _ => false,
                        };
                    let lifetime = if lasting(4) { behaviour.lifetime } else { 0 };
                    if lasting(4) && !refused {
                        held.open.insert((protocol, inside + behaviour.shift));
                    } else if !lasting(4) {
                        held.open.remove(&(protocol, inside + behaviour.shift));
                    }
                    let mut answer = vec![2, 0x81, 0, if refused { 2 } else { 0 }];
                    answer.extend(lifetime.to_be_bytes());
                    answer.extend(1_u32.to_be_bytes());
                    answer.extend([0; 12]);
                    answer.extend(&request[24..42]);
                    let outside = inside + behaviour.shift;
                    answer.extend(if lasting(4) { outside } else { 0 }.to_be_bytes());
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
                "HTTP/1.1 200 OK\r\nLOCATION: http://{}:{}/root.xml\r\n\r\n",
                router.host, router.web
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
    let envelope = |inner: String| {
        format!(
            "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body>{inner}</s:Body></s:Envelope>"
        )
    };
    let fault = |code: u16, why: &str| {
        let fault = format!(
            "<s:Fault><detail><UPnPError><errorCode>{code}</errorCode><errorDescription>{why}\
             </errorDescription></UPnPError></detail></s:Fault>"
        );
        (StatusCode::INTERNAL_SERVER_ERROR, envelope(fault))
    };
    let mapping = || {
        let protocol = if value("NewProtocol")? == "UDP" {
            UDP
        } else {
            TCP
        };
        Some((protocol, value("NewExternalPort")?.parse().ok()?))
    };
    let becomes = {
        let mut held = router.held.lock().unwrap();
        held.asked += 1;
        match (action.contains("AddPortMapping"), mapping()) {
            (true, Some((protocol, _))) => {
                let inside = value("NewInternalPort").unwrap().parse().unwrap();
                held.asked_for(protocol, inside, behaviour)
            }
            _ => Beside::Given,
        }
    };
    match becomes {
        Beside::Given => {}
        Beside::Refused => return fault(606, "Action not authorized"),
        Beside::Silent => std::future::pending().await,
    }
    let mut held = router.held.lock().unwrap();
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
            return fault(718, "ConflictInMappingEntry");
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
