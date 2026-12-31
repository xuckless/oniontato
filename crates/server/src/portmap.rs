//! Asking the home router to open the server's two ports, over PCP, NAT-PMP or UPnP, and beside them, if it gives it,
//! UDP on the web port for QUIC. Only mappings with a lease are asked for and given back; no other setting of the
//! router is read or changed, and nobody's mapping is replaced.
//!
//! Off -> (wanted) Asking -> Opened or NoAnswer | Refused | Shared.
//! Opened -> (checked every few minutes; new ports or a new address) Opened, or
//! -> (two checks in a row fail, the address is shared, or the network is another) ports given back -> Asking.
//! NoAnswer | Refused | Shared -> (the network is another, or the host asks) Asking.
//! From anywhere -> (no longer wanted) Off, or (the server stops) end; the ports are given back first.
//!
//! The one for QUIC hangs on Opened and changes nothing there: asked once, after the way in is said; refused, or lost
//! at two renewals in a row, the server offers no QUIC at that address until the next time the two ports are asked.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::num::NonZeroU16;
use std::sync::Arc;
use std::time::Duration;

use crab_nat::{
    GatewayAddress, InternetProtocol, MappingFailure, PortMapping, PortMappingOptions,
    PortMappingType, TimeoutConfig, natpmp, pcp,
};
use igd_next::aio::Gateway;
use igd_next::aio::tokio::{Tokio, search_gateway};
use igd_next::{AddPortError, PortMappingProtocol, SearchOptions};
use oniontato_admin_api::router_status::State;
use oniontato_admin_api::{RouterStatus, Tunnel};
use oniontato_protocol::Ack;
use oniontato_protocol::address::on_tailnet;
use tokio::sync::watch;
use tokio::time::{sleep, timeout};

use crate::app::{App, asked_to_stop, random};
use crate::{directory, helper, reach};

/// How long a mapping lasts unless renewed: what a server that crashed leaves behind.
const LEASE: u32 = 60 * 60;
/// A few tries within seconds, then no more.
const TRIES: TimeoutConfig = TimeoutConfig {
    initial_timeout: Duration::from_millis(250),
    max_retries: 2,
    max_retry_timeout: None,
};
/// How often open ports are renewed and the address read again: what someone away waits for after it changed. It also
/// brings back what a router forgot when it restarted.
const CHECK: Duration = Duration::from_secs(2 * 60);
/// How soon a check that failed is made again, before anything is taken back.
const RECHECK: Duration = Duration::from_secs(10);
/// How long an answer through the router is waited for.
const CHECKING: Duration = Duration::from_secs(10);
const UPNP: Duration = Duration::from_secs(3);
/// Outside ports asked for over UPnP when one is taken.
const PORTS_ASKED: usize = 3;
/// UPnP may overwrite a mapping on a badly made router, so only ports nothing is likely to hold are asked for.
const UPNP_PORTS: std::ops::Range<u16> = 20_000..60_000;
/// How often it is looked whether this computer is on another network.
const NETWORK: Duration = Duration::from_secs(30);
const NAME: &str = "Oniontato";

/// Which router to ask.
#[derive(Clone, Copy, Debug)]
pub enum Router {
    /// The one this computer's traffic leaves by.
    Default,
    /// A stand-in a test made: its address, and where it answers UPnP searches.
    At { address: Ipv4Addr, search: u16 },
}

/// The router as it is now: where it is, and this computer's address towards it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Near {
    router: Ipv4Addr,
    search: u16,
    here: Ipv4Addr,
    /// A stand-in has no internet side: its outside may be this computer, and any other is dialled by nobody.
    standin: bool,
}

impl Router {
    /// Nothing is sent: the system says its route.
    fn near(self) -> Option<Near> {
        let (router, search) = match self {
            Self::Default => (*netdev::get_default_gateway().ok()?.ipv4.first()?, 1900),
            Self::At { address, search } => (address, search),
        };
        let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
        socket.connect((router, crab_nat::GATEWAY_PORT)).ok()?;
        let IpAddr::V4(here) = socket.local_addr().ok()?.ip() else {
            return None;
        };
        Some(Near {
            router,
            search,
            here,
            standin: matches!(self, Self::At { .. }),
        })
    }
}

/// Where the ports stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Outcome {
    #[default]
    Off,
    Asking,
    /// Where the server is reached from outside, and the outside port for calls.
    Opened {
        address: SocketAddr,
        call: u16,
        /// The outside UDP port that leads to QUIC, while the router holds one.
        quic: Option<u16>,
        /// Whether a request to `address` went out and came back to this server.
        checked: bool,
    },
    NoAnswer,
    Refused,
    /// The router's own address is not the one the internet sees.
    Shared,
}

/// The server's address as an app writes it: with no port where it is the usual one, since it signs what it dialled.
fn origin(address: SocketAddr) -> String {
    format!("https://{address}")
        .trim_end_matches(":443")
        .to_owned()
}

impl Outcome {
    /// As the dashboard is told.
    pub(crate) fn status(self) -> RouterStatus {
        let state = match self {
            Self::Off => State::Off(Ack {}),
            Self::Asking => State::Asking(Ack {}),
            Self::Opened {
                address, checked, ..
            } => match checked {
                true => State::Online(origin(address)),
                false => State::Unchecked(origin(address)),
            },
            Self::NoAnswer | Self::Refused | Self::Shared => {
                State::Problem(self.problem().unwrap_or_default().to_owned())
            }
        };
        RouterStatus { state: Some(state) }
    }

    /// Why there is no open port. The next step is the same for each, and needs nothing from the router's settings.
    pub fn problem(self) -> Option<&'static str> {
        match self {
            Self::Off | Self::Asking | Self::Opened { .. } => None,
            Self::NoAnswer => Some(
                "Your router doesn't let Oniontato open a port: it doesn't answer. This is common when the internet \
                 provider manages it.",
            ),
            Self::Refused => Some(
                "Your router doesn't let Oniontato open a port: it refused. This is common when the internet provider \
                 manages it.",
            ),
            Self::Shared => Some(
                "Your home shares its internet address with others (a second router, or your provider's), so opening \
                 a port can't work.",
            ),
        }
    }
}

/// One mapping of ours on the router.
enum Lease {
    Mapped(PortMapping),
    Upnp {
        gateway: Gateway<Tokio>,
        protocol: PortMappingProtocol,
        outside: u16,
        here: SocketAddr,
    },
}

impl Lease {
    fn outside(&self) -> u16 {
        match self {
            Self::Mapped(mapping) => mapping.external_port().get(),
            Self::Upnp { outside, .. } => *outside,
        }
    }

    fn lasts(&self) -> u32 {
        match self {
            Self::Mapped(mapping) => mapping.lifetime(),
            Self::Upnp { .. } => LEASE,
        }
    }

    async fn renew(&mut self) -> bool {
        match self {
            Self::Mapped(mapping) => mapping.renew().await.is_ok(),
            Self::Upnp {
                gateway,
                protocol,
                outside,
                here,
            } => {
                let again = gateway.add_port(*protocol, *outside, *here, LEASE, NAME);
                matches!(timeout(UPNP, again).await, Ok(Ok(())))
            }
        }
    }

    /// UDP to `port`, asked the way this one was given: what the router said no to isn't tried another way.
    async fn udp_beside(&self, near: Near, port: u16) -> Option<Lease> {
        match self {
            Self::Mapped(_) => {
                let inside = NonZeroU16::new(port)?;
                let mapped = pmp(near, InternetProtocol::Udp, inside).await;
                mapped.ok().map(Self::Mapped)
            }
            Self::Upnp { gateway, here, .. } => {
                let here = SocketAddr::new(here.ip(), port);
                add(gateway.clone(), PortMappingProtocol::UDP, here)
                    .await
                    .ok()
            }
        }
    }

    /// Gives it back. A router that doesn't answer drops it when the lease ends.
    async fn close(self) {
        let closed = match self {
            Self::Mapped(mapping) => mapping.try_drop().await.is_ok(),
            Self::Upnp {
                gateway,
                protocol,
                outside,
                ..
            } => {
                let remove = gateway.remove_port(protocol, outside);
                matches!(timeout(UPNP, remove).await, Ok(Ok(())))
            }
        };
        if !closed {
            log::warn!("the router did not take a port back; it closes by itself");
        }
    }

    /// The internet address the router says it has.
    async fn address(&self, near: Near) -> Option<Ipv4Addr> {
        let told = match self {
            Self::Mapped(mapping) => match mapping.mapping_type() {
                PortMappingType::Pcp { external_ip, .. } => external_ip.to_canonical(),
                PortMappingType::NatPmp => {
                    let router = GatewayAddress::IpV4(near.router);
                    natpmp::external_address(router, Some(TRIES))
                        .await
                        .ok()?
                        .into()
                }
            },
            Self::Upnp { gateway, .. } => {
                timeout(UPNP, gateway.get_external_ip()).await.ok()?.ok()?
            }
        };
        match told {
            IpAddr::V4(address) => Some(address),
            IpAddr::V6(_) => None,
        }
    }
}

/// Over PCP, or NAT-PMP where the router knows only that.
async fn pmp(
    near: Near,
    protocol: InternetProtocol,
    inside: NonZeroU16,
) -> Result<PortMapping, MappingFailure> {
    let options = PortMappingOptions {
        external_port: Some(inside),
        lifetime_seconds: Some(LEASE),
        timeout_config: Some(TRIES),
    };
    let router = GatewayAddress::IpV4(near.router);
    PortMapping::new(router, near.here.into(), protocol, inside, options).await
}

/// Over PCP or NAT-PMP, and else UPnP.
async fn map(near: Near, protocol: InternetProtocol, port: u16) -> Result<Lease, Outcome> {
    let inside = NonZeroU16::new(port).ok_or(Outcome::Refused)?;
    let failure = match pmp(near, protocol, inside).await {
        Ok(mapping) => return Ok(Lease::Mapped(mapping)),
        Err(failure) => failure,
    };
    // Nothing came back, against an answer that said no.
    let silent = matches!(
        failure,
        MappingFailure::Pcp(pcp::Failure::Timeout | pcp::Failure::Socket(_))
            | MappingFailure::NatPmp(natpmp::Failure::Timeout | natpmp::Failure::Socket(_))
    );
    upnp(near, protocol, port).await.map_err(|outcome| {
        match outcome == Outcome::NoAnswer && !silent {
            true => Outcome::Refused,
            false => outcome,
        }
    })
}

async fn upnp(near: Near, protocol: InternetProtocol, port: u16) -> Result<Lease, Outcome> {
    let protocol = match protocol {
        InternetProtocol::Tcp => PortMappingProtocol::TCP,
        InternetProtocol::Udp => PortMappingProtocol::UDP,
    };
    // Asked of the router alone, never of everyone on the network.
    let mut options = SearchOptions::default();
    options.broadcast_address = (near.router, near.search).into();
    options.allowed_gateway_ips = vec![near.router.into()];
    options.timeout = Some(UPNP);
    options.single_search_timeout = Some(UPNP);
    let gateway = search_gateway(options)
        .await
        .ok()
        .filter(|gateway| gateway.addr.ip() == IpAddr::V4(near.router))
        .ok_or(Outcome::NoAnswer)?;
    add(gateway, protocol, SocketAddr::from((near.here, port))).await
}

/// A mapping to `here` on the router that was found.
async fn add(
    gateway: Gateway<Tokio>,
    protocol: PortMappingProtocol,
    here: SocketAddr,
) -> Result<Lease, Outcome> {
    for _ in 0..PORTS_ASKED {
        let pick = u16::from_le_bytes(random().map_err(|_| Outcome::Refused)?);
        let outside = UPNP_PORTS.start + pick % (UPNP_PORTS.end - UPNP_PORTS.start);
        let asked = gateway.add_port(protocol, outside, here, LEASE, NAME);
        match timeout(UPNP, asked).await {
            Ok(Ok(())) => {
                return Ok(Lease::Upnp {
                    gateway,
                    protocol,
                    outside,
                    here,
                });
            }
            Ok(Err(AddPortError::PortInUse)) => {}
            _ => break,
        }
    }
    Err(Outcome::Refused)
}

/// Whether an internet address could be anyone's from outside.
fn public(address: Ipv4Addr) -> bool {
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_unspecified()
        || address.is_broadcast()
        || on_tailnet(address.into()))
}

/// Whether the router's address is shared: it isn't a public one, or the internet sees another.
fn shared(router: Ipv4Addr, seen: Option<Ipv4Addr>) -> bool {
    !public(router) || seen.is_some_and(|seen| public(seen) && seen != router)
}

impl Near {
    /// [`shared`], as this router's word is taken.
    fn shares(self, address: Ipv4Addr, seen: Option<Ipv4Addr>) -> bool {
        !(self.standin && address.is_loopback()) && shared(address, seen)
    }

    /// Whether `address` may be dialled, to see that it leads back.
    fn dials(self, address: Ipv4Addr) -> bool {
        !self.standin || address.is_loopback()
    }
}

/// Both ports, open.
struct Opened {
    near: Near,
    web: Lease,
    calls: Lease,
    /// For QUIC, and whether its last renewal went unanswered.
    quic: Option<(Lease, bool)>,
    address: Ipv4Addr,
    checked: bool,
}

/// Why open ports are no longer to be counted on.
enum Lost {
    /// The router didn't answer this time, or said no.
    Missed,
    Shared,
}

impl Opened {
    fn outcome(&self) -> Outcome {
        Outcome::Opened {
            address: SocketAddr::new(self.address.into(), self.web.outside()),
            call: self.calls.outside(),
            quic: self.quic.as_ref().map(|(lease, _)| lease.outside()),
            checked: self.checked,
        }
    }

    /// How long until they are looked after again.
    fn pause(&self) -> Duration {
        let quic = self
            .quic
            .as_ref()
            .map_or(u32::MAX, |(lease, _)| lease.lasts());
        let lasts = self.web.lasts().min(self.calls.lasts()).min(quic);
        Duration::from_secs(u64::from(lasts / 2).max(1)).min(CHECK)
    }

    /// Renews both and reads the address and the outside ports again.
    async fn check(&mut self, app: &App) -> Result<(), Lost> {
        if !(self.web.renew().await && self.calls.renew().await) {
            return Err(Lost::Missed);
        }
        let address = self.web.address(self.near).await.ok_or(Lost::Missed)?;
        if address != self.address {
            // What the internet sees is asked anew with the router's new address.
            if self.near.shares(address, directory::seen(app).await) {
                return Err(Lost::Shared);
            }
            (self.address, self.checked) = (address, false);
        }
        // Whatever becomes of this one, the way in stands.
        if let Some((mut lease, missed)) = self.quic.take() {
            match lease.renew().await {
                true => self.quic = Some((lease, false)),
                false if !missed => self.quic = Some((lease, true)),
                false => lease.close().await,
            }
        }
        Ok(())
    }

    async fn close(self) {
        self.web.close().await;
        self.calls.close().await;
        if let Some((lease, _)) = self.quic {
            lease.close().await;
        }
    }
}

/// Both or neither.
async fn open(
    router: Router,
    web: u16,
    calls: u16,
    seen: Option<Ipv4Addr>,
) -> Result<Opened, Outcome> {
    let near = router.near().ok_or(Outcome::NoAnswer)?;
    let web = map(near, InternetProtocol::Tcp, web).await?;
    let calls = match map(near, InternetProtocol::Udp, calls).await {
        Ok(calls) => calls,
        Err(outcome) => {
            web.close().await;
            return Err(outcome);
        }
    };
    let why = match web.address(near).await {
        Some(address) if !near.shares(address, seen) => {
            return Ok(Opened {
                near,
                web,
                calls,
                quic: None,
                address,
                checked: false,
            });
        }
        Some(_) => Outcome::Shared,
        None => Outcome::Refused,
    };
    web.close().await;
    calls.close().await;
    Err(why)
}

/// What is asked of the keeper; any change to it starts a new round.
#[derive(Clone, Copy)]
struct Asked {
    /// Until one is named, no router is asked anything.
    router: Option<Router>,
    /// Whether the ports are to be open.
    wanted: bool,
    /// How often the host asked to try again.
    again: u32,
}

pub struct Portmap {
    asked: watch::Sender<Asked>,
    outcome: watch::Sender<Outcome>,
}

impl Portmap {
    pub(crate) fn new(wanted: bool) -> Self {
        Self {
            asked: watch::Sender::new(Asked {
                router: None,
                wanted,
                again: 0,
            }),
            outcome: watch::Sender::default(),
        }
    }

    /// Until this is said, no router is asked anything.
    pub fn ask(&self, router: Router) {
        self.asked.send_modify(|asked| asked.router = Some(router));
    }

    /// Whether the ports are to be open. Wanting them asks the router now, once, also when they were wanted before.
    pub fn want(&self, open: bool) {
        self.asked.send_if_modified(|asked| {
            let was = std::mem::replace(&mut asked.wanted, open);
            asked.again = asked.again.wrapping_add(u32::from(open));
            open || was
        });
    }

    /// Try again now, as the host asks.
    pub(crate) fn wanted(&self) -> bool {
        self.asked.borrow().wanted
    }

    pub fn again(&self) {
        self.asked
            .send_modify(|asked| asked.again = asked.again.wrapping_add(1));
    }

    pub fn outcome(&self) -> Outcome {
        *self.outcome.borrow()
    }

    pub fn outcomes(&self) -> watch::Receiver<Outcome> {
        self.outcome.subscribe()
    }
}

/// The server's addresses, call relay and tunnel as they are with these ports, or without. `home` is this server on
/// its own network, while the router is the way.
fn announce(app: &App, outcome: Outcome, home: Option<SocketAddr>) {
    let (outside, relay) = match outcome {
        Outcome::Opened {
            address,
            call,
            quic,
            ..
        } => (
            Some((origin(address), quic)),
            Some(SocketAddr::new(address.ip(), call).to_string()),
        ),
        _ => (None, None),
    };
    app.calls.outside_relay(relay);
    reach::router_is(app, outside, home.map(origin));
    // Said after the addresses, so that whoever hears it finds them.
    app.portmap
        .outcome
        .send_if_modified(|before| std::mem::replace(before, outcome) != outcome);
    // Without a port, the free tunnel stands in; with one, it goes.
    let tunnel = match outcome {
        Outcome::Off | Outcome::Asking => return,
        Outcome::Opened { .. } => Tunnel::None,
        Outcome::NoAnswer | Outcome::Refused | Outcome::Shared => Tunnel::Cloudflare,
    };
    // Held while the tunnel is named: a click for another way waits, and then has the last word.
    let asked = app.portmap.asked.borrow();
    if asked.wanted {
        app.tunnels
            .choice
            .send_if_modified(|before| std::mem::replace(before, tunnel) != tunnel);
    }
}

/// Whether `origin` leads back to this server. The certificate isn't judged: apps do that, and all that rests on this
/// is what the host is told.
pub async fn leads_back(app: &App, origin: &str) -> bool {
    let asker = helper::client(app.tunnels.programs())
        .danger_accept_invalid_certs(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(CHECKING)
        .build();
    match asker {
        Ok(asker) => reach::leads_here(&asker, origin, &app.key.id())
            .await
            .is_ok(),
        Err(error) => {
            log::error!("{error}");
            false
        }
    }
}

/// Returns once this computer's way to the router is another than `near`.
async fn moved(router: Router, near: Option<Near>) {
    loop {
        sleep(NETWORK).await;
        if router.near() != near {
            return;
        }
    }
}

/// Holds the ports open while they are wanted. Returns once the server stops and they are given back. `quic` says
/// that the server takes QUIC on UDP `web`.
pub(crate) async fn run(app: Arc<App>, web: u16, quic: bool) {
    let mut stopping = app.stopping.subscribe();
    let mut asked = app.portmap.asked.subscribe();
    let calls = u16::try_from(app.cfg.call_port).unwrap_or(0);
    loop {
        let now = *asked.borrow_and_update();
        let Some(router) = now.router.filter(|_| now.wanted) else {
            announce(&app, Outcome::Off, None);
            tokio::select! {
                () = asked_to_stop(&mut stopping) => return,
                _ = asked.changed() => continue,
            }
        };
        let near = router.near();
        // People at home reach the server here whatever the router says.
        let home = near.map(|near| SocketAddr::from((near.here, web)));
        announce(&app, Outcome::Asking, home);
        let seen = directory::seen(&app).await;
        let mut opened = match open(router, web, calls, seen).await {
            Ok(opened) => opened,
            Err(outcome) => {
                announce(&app, outcome, home);
                tokio::select! {
                    () = asked_to_stop(&mut stopping) => return,
                    _ = asked.changed() => continue,
                    () = moved(router, near) => continue,
                }
            }
        };
        announce(&app, opened.outcome(), home);
        // After the way in is said, so that it never waits for this.
        if quic && calls != web {
            let lease = opened.web.udp_beside(opened.near, web).await;
            opened.quic = lease.map(|lease| (lease, false));
            announce(&app, opened.outcome(), home);
        }
        let mut missed = false;
        let stopped = loop {
            let pause = match missed {
                true => opened.pause().min(RECHECK),
                false => opened.pause(),
            };
            let outside = origin(SocketAddr::new(opened.address.into(), opened.web.outside()));
            tokio::select! {
                () = asked_to_stop(&mut stopping) => break true,
                // Tried again after every check, until it passes once.
                true = leads_back(&app, &outside), if !opened.checked && opened.near.dials(opened.address) => {
                    opened.checked = true;
                    announce(&app, opened.outcome(), home);
                    continue;
                }
                // A host who asks again while they are open has them checked at once.
                _ = asked.changed() => if !asked.borrow().wanted {
                    break false;
                },
                () = moved(router, Some(opened.near)) => break false,
                () = sleep(pause) => {}
            }
            match opened.check(&app).await {
                Ok(()) => {
                    missed = false;
                    announce(&app, opened.outcome(), home);
                }
                Err(Lost::Missed) if !missed => missed = true,
                // Asked afresh, which says how things stand.
                Err(Lost::Missed | Lost::Shared) => break false,
            }
        };
        opened.close().await;
        if stopped {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_home_shares_its_address_when_the_internet_could_not_reach_it() {
        let ip = |text: &str| text.parse::<Ipv4Addr>().unwrap();
        // The router's address, the one the directory's nodes see, whether it is shared.
        for (router, seen, expected) in [
            ("203.0.113.5", None, false),
            ("203.0.113.5", Some("203.0.113.5"), false),
            ("203.0.113.5", Some("198.51.100.9"), true),
            // A test network sees this computer, which says nothing.
            ("203.0.113.5", Some("127.0.0.1"), false),
            ("192.168.0.10", None, true),
            ("10.1.2.3", None, true),
            ("172.16.0.1", None, true),
            ("100.64.0.1", None, true),
            ("100.127.255.254", None, true),
            ("100.128.0.1", None, false),
            ("169.254.1.1", None, true),
            ("0.0.0.0", None, true),
        ] {
            let got = shared(ip(router), seen.map(ip));
            assert_eq!(got, expected, "{router} {seen:?}");
        }
    }
}
