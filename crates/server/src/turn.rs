//! STUN and TURN on the call port. Both ends of a relayed call are members of the same call and each opens its own way
//! through here, so what comes in for a relayed address is handed over inside this process. No other port is opened,
//! nothing is ever sent to an address a client names, and one forwarded UDP port is all a home router needs.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;

use async_trait::async_trait;
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, watch};
use turn::auth::{AuthHandler, generate_auth_key};
use turn::relay::RelayAddressGenerator;
pub use turn::server::Server;
use turn::server::config::{ConnConfig, ServerConfig};
use webrtc_util::{Conn, Result};

use crate::Error;
use crate::app::{App, hex, random};
use crate::bandwidth::Pace;
use crate::limits::per_minute;
use crate::stats::{Dir, Kind, Way as WayIn};

const REALM: &str = "oniontato";
/// Where relayed addresses seem to be: an address reserved for documentation, which nobody has.
const RELAYED: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));
/// The relayed ports, even ones only: a client that insists on an even port then gets the first one tried.
const PORTS: std::ops::Range<u16> = 32_768..65_534;
/// Ways open at once for one device: one for each other peer and network, twice while it restarts.
const WAYS_PER_DEVICE: usize = 256;
/// Datagrams waiting for one slow way; more are dropped, as a full link would.
const WAITING: usize = 512;

/// One call's share of the relay: a second's worth of bytes, refilled as time passes.
pub(crate) struct Bucket {
    per_second: f64,
    left: f64,
    at: Instant,
}

impl Bucket {
    pub(crate) fn new(bits_per_second: i64) -> Arc<Mutex<Self>> {
        let per_second = bits_per_second as f64 / 8.0;
        Arc::new(Mutex::new(Self {
            per_second,
            left: per_second,
            at: Instant::now(),
        }))
    }

    fn take(&mut self, bytes: usize) -> bool {
        let now = Instant::now();
        self.left = (self.left + now.duration_since(self.at).as_secs_f64() * self.per_second)
            .min(self.per_second);
        self.at = now;
        let fits = self.left >= bytes as f64;
        if fits {
            self.left -= bytes as f64;
        }
        fits
    }
}

/// One device's right to the relay. The call holds it while the device is in; dropping it closes every way the device
/// has open.
pub(crate) struct Pass {
    pub(crate) password: String,
    call: [u8; 16],
    bucket: Arc<Mutex<Bucket>>,
    held: watch::Sender<()>,
}

impl Pass {
    pub(crate) fn new(
        call: [u8; 16],
        bucket: &Arc<Mutex<Bucket>>,
    ) -> std::result::Result<Arc<Self>, Error> {
        Ok(Arc::new(Self {
            password: hex(&random::<16>()?),
            call,
            bucket: Arc::clone(bucket),
            held: watch::channel(()).0,
        }))
    }
}

struct Datagram {
    from: SocketAddr,
    bytes: Vec<u8>,
}

/// Who a way belongs to, and where its datagrams go.
struct Way {
    source: SocketAddr,
    username: String,
    call: [u8; 16],
    to: mpsc::Sender<Datagram>,
}

/// Who signed the request being handled. The TURN server takes one at a time and asks for the sign-in just before it
/// asks for the address, which is the only way to know whose address it is.
struct Asking {
    source: SocketAddr,
    username: String,
    pass: Weak<Pass>,
}

#[derive(Default)]
struct Open {
    ways: HashMap<u16, Way>,
    /// The clients' own addresses, with the port each opened.
    sources: HashMap<SocketAddr, u16>,
    asking: Option<Asking>,
}

/// The server's total bandwidth cap as the calls see it. What they hand over is booked on the clock the connections
/// wait by, so that those make way; a call never waits, and what is over the cap is dropped.
struct Total {
    bucket: Arc<Mutex<Bucket>>,
    pace: Arc<Pace>,
    bps: u64,
}

#[derive(Clone, Default)]
struct Hub(Arc<Mutex<Open>>, Option<Arc<Total>>);

impl Hub {
    fn open(&self) -> MutexGuard<'_, Open> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
impl RelayAddressGenerator for Hub {
    fn validate(&self) -> std::result::Result<(), turn::Error> {
        Ok(())
    }

    async fn allocate_conn(
        &self,
        use_ipv4: bool,
        requested_port: u16,
    ) -> std::result::Result<(Arc<dyn Conn + Send + Sync>, SocketAddr), turn::Error> {
        let refused = |why: &str| turn::Error::Other(why.into());
        let mut open = self.open();
        let asking = open.asking.as_ref();
        let (source, username, pass) = asking
            .filter(|_| use_ipv4)
            .and_then(|a| Some((a.source, a.username.clone(), a.pass.upgrade()?)))
            .ok_or_else(|| refused("not in a call"))?;
        if open
            .ways
            .values()
            .filter(|w| w.username == username)
            .count()
            >= WAYS_PER_DEVICE
        {
            return Err(refused("too many ways for one device"));
        }
        let port = PORTS
            .step_by(2)
            .find(|port| {
                (requested_port == 0 || *port == requested_port) && !open.ways.contains_key(port)
            })
            .ok_or_else(|| refused("no such port is free"))?;
        let (to, inbox) = mpsc::channel(WAITING);
        let way = Way {
            source,
            username,
            call: pass.call,
            to,
        };
        open.ways.insert(port, way);
        open.sources.insert(source, port);
        let relayed = Relayed {
            hub: self.clone(),
            address: SocketAddr::new(RELAYED, port),
            call: pass.call,
            bucket: Arc::clone(&pass.bucket),
            held: pass.held.subscribe(),
            inbox: tokio::sync::Mutex::new(inbox),
        };
        let address = relayed.address;
        Ok((Arc::new(relayed), address))
    }
}

/// One relayed address. The TURN server believes it is a socket.
struct Relayed {
    hub: Hub,
    address: SocketAddr,
    call: [u8; 16],
    bucket: Arc<Mutex<Bucket>>,
    /// Closed once the device is no longer in the call.
    held: watch::Receiver<()>,
    inbox: tokio::sync::Mutex<mpsc::Receiver<Datagram>>,
}

impl Drop for Relayed {
    fn drop(&mut self) {
        let mut open = self.hub.open();
        if let Some(way) = open.ways.remove(&self.address.port())
            && open.sources.get(&way.source) == Some(&self.address.port())
        {
            open.sources.remove(&way.source);
        }
    }
}

fn unsupported<T>() -> Result<T> {
    Err(webrtc_util::Error::Other(
        "a relayed address has no fixed peer".into(),
    ))
}

#[async_trait]
impl Conn for Relayed {
    async fn connect(&self, _: SocketAddr) -> Result<()> {
        unsupported()
    }

    async fn recv(&self, _: &mut [u8]) -> Result<usize> {
        unsupported()
    }

    async fn recv_from(&self, buf: &mut [u8]) -> Result<(usize, SocketAddr)> {
        let mut inbox = self.inbox.lock().await;
        let mut held = self.held.clone();
        let datagram = tokio::select! {
            datagram = inbox.recv() => datagram,
            _ = held.changed() => None,
        };
        // An error makes the TURN server close this way.
        let Some(Datagram { from, bytes }) = datagram else {
            return Err(webrtc_util::Error::Other("not in the call any more".into()));
        };
        let read = bytes.len().min(buf.len());
        buf[..read].copy_from_slice(&bytes[..read]);
        Ok((read, from))
    }

    async fn send(&self, _: &[u8]) -> Result<usize> {
        unsupported()
    }

    /// Only another way of the same call takes anything. The rest is dropped, as is what goes over the cap.
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> Result<usize> {
        let to = (self.held.has_changed().is_ok() && target.ip() == RELAYED)
            .then(|| {
                let open = self.hub.open();
                let way = open.ways.get(&target.port());
                way.filter(|way| way.call == self.call)
                    .map(|way| way.to.clone())
            })
            .flatten();
        let fits = |bucket: &Mutex<Bucket>, bytes| {
            bucket
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(bytes)
        };
        // The server received it and now sends it: both count against its total.
        let moved = 2 * buf.len();
        let total = self.hub.1.as_deref();
        if let Some(to) = to
            && fits(&self.bucket, buf.len())
            && total.is_none_or(|total| fits(&total.bucket, moved))
        {
            // A full queue drops it, and then nothing was handed over.
            let sent = to.try_send(Datagram {
                from: self.address,
                bytes: buf.to_vec(),
            });
            if let (Ok(()), Some(total)) = (sent, total) {
                total.pace.book(moved, total.bps);
            }
        }
        Ok(buf.len())
    }

    fn local_addr(&self) -> Result<SocketAddr> {
        Ok(self.address)
    }

    fn remote_addr(&self) -> Option<SocketAddr> {
        None
    }

    async fn close(&self) -> Result<()> {
        Ok(())
    }

    fn as_any(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
}

/// The one real socket.
struct Listening {
    socket: UdpSocket,
    app: Arc<App>,
    hub: Hub,
}

impl Listening {
    /// The call port is reached directly: neither the relay nor a tunnel carries UDP.
    fn count(&self, dir: Dir, bytes: usize) {
        self.app
            .stats
            .traffic
            .add(WayIn::Direct, Kind::Calls, dir, bytes);
    }

    /// Whether a datagram may come in. Addresses without a way open get only a trickle, to sign in with.
    fn admits(&self, from: SocketAddr) -> bool {
        self.hub.open().sources.contains_key(&from)
            || self.app.rate("turn", &[], per_minute(60_000)).is_ok()
                && self
                    .app
                    .rate("turn", from.ip().to_string().as_bytes(), per_minute(600))
                    .is_ok()
    }
}

#[async_trait]
impl Conn for Listening {
    async fn connect(&self, address: SocketAddr) -> Result<()> {
        Conn::connect(&self.socket, address).await
    }

    async fn recv(&self, buf: &mut [u8]) -> Result<usize> {
        Conn::recv(&self.socket, buf).await
    }

    async fn recv_from(&self, buf: &mut [u8]) -> Result<(usize, SocketAddr)> {
        loop {
            match Conn::recv_from(&self.socket, buf).await {
                Ok((read, from)) => {
                    self.count(Dir::Down, read);
                    if self.admits(from) {
                        return Ok((read, from));
                    }
                }
                // Windows reports here that an earlier answer found nobody; the next datagram is unaffected.
                Err(error) => {
                    log::debug!("call port: {error}");
                    tokio::task::yield_now().await;
                }
            }
        }
    }

    async fn send(&self, buf: &[u8]) -> Result<usize> {
        Conn::send(&self.socket, buf).await
    }

    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> Result<usize> {
        let sent = Conn::send_to(&self.socket, buf, target).await?;
        self.count(Dir::Up, sent);
        Ok(sent)
    }

    fn local_addr(&self) -> Result<SocketAddr> {
        Conn::local_addr(&self.socket)
    }

    fn remote_addr(&self) -> Option<SocketAddr> {
        None
    }

    async fn close(&self) -> Result<()> {
        Conn::close(&self.socket).await
    }

    fn as_any(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
}

struct Auth {
    app: Arc<App>,
    hub: Hub,
}

impl AuthHandler for Auth {
    fn auth_handle(
        &self,
        username: &str,
        realm: &str,
        source: SocketAddr,
    ) -> std::result::Result<Vec<u8>, turn::Error> {
        let pass = self
            .app
            .calls
            .pass(username)
            .ok_or_else(|| turn::Error::Other("no such call credential".into()))?;
        self.hub.open().asking = Some(Asking {
            source,
            username: username.to_owned(),
            pass: Arc::downgrade(&pass),
        });
        Ok(generate_auth_key(username, realm, &pass.password))
    }
}

/// Runs until the returned server is dropped.
pub async fn start(app: &Arc<App>) -> std::result::Result<Server, Error> {
    let port = u16::try_from(app.cfg.call_port).map_err(Error::internal)?;
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).await?;
    let bps = app.cfg.bandwidth_bps;
    let total = i64::try_from(bps).ok().filter(|bps| *bps > 0).map(|bits| {
        Arc::new(Total {
            bucket: Bucket::new(bits),
            pace: Arc::clone(&app.total),
            bps,
        })
    });
    let hub = Hub(Arc::default(), total);
    let server = Server::new(ServerConfig {
        conn_configs: vec![ConnConfig {
            conn: Arc::new(Listening {
                socket,
                app: Arc::clone(app),
                hub: hub.clone(),
            }),
            relay_addr_generator: Box::new(hub.clone()),
        }],
        realm: REALM.into(),
        auth_handler: Arc::new(Auth {
            app: Arc::clone(app),
            hub,
        }),
        channel_bind_timeout: std::time::Duration::ZERO,
        alloc_close_notify: None,
    })
    .await
    .map_err(Error::internal)?;
    // Without a domain, clients use the address they reached this server at: it alone knows what others see.
    let host = app.cfg.domain.as_deref().unwrap_or_default();
    app.calls.offer_relay(format!("{host}:{port}"));
    Ok(server)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use turn::client::{Client, ClientConfig};

    use super::*;
    use crate::config::Config;

    const PATIENCE: Duration = Duration::from_secs(5);
    const PLENTY: i64 = 20_000_000;

    struct Relay {
        app: Arc<App>,
        server: Server,
        _dir: tempfile::TempDir,
    }

    impl Relay {
        async fn start() -> Self {
            Self::capped(0).await
        }

        /// A relay whose server has a total bandwidth cap; 0 means none.
        async fn capped(bandwidth_bps: u64) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
            let mut config = Config::default();
            config.0.call_port = free.local_addr().unwrap().port().into();
            config.0.bandwidth_bps = bandwidth_bps;
            drop(free);
            let app = App::open(config, dir.path()).await.unwrap();
            let server = start(&app).await.unwrap();
            Self {
                app,
                server,
                _dir: dir,
            }
        }

        async fn client(&self, (username, password): (String, String)) -> Client {
            let address = format!("127.0.0.1:{}", self.app.cfg.call_port);
            let client = Client::new(ClientConfig {
                stun_serv_addr: address.clone(),
                turn_serv_addr: address,
                username,
                password,
                realm: REALM.into(),
                software: String::new(),
                rto_in_ms: 0,
                conn: Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap()),
                vnet: None,
            })
            .await
            .unwrap();
            client.listen().await.unwrap();
            client
        }

        /// How many ways are open, once that is `wanted`.
        async fn until_open(&self, wanted: usize) {
            let settled = async {
                while self.server.get_allocations_info(None).await.unwrap().len() != wanted {
                    tokio::task::yield_now().await;
                }
            };
            let settled = tokio::time::timeout(PATIENCE, settled).await;
            settled.unwrap_or_else(|_| panic!("{wanted} ways open"));
        }
    }

    async fn hears(conn: &impl Conn) -> (Vec<u8>, SocketAddr) {
        let mut buf = [0; 1500];
        let heard = tokio::time::timeout(PATIENCE, conn.recv_from(&mut buf));
        let (read, from) = heard.await.expect("a datagram").unwrap();
        (buf[..read].to_vec(), from)
    }

    /// Two ways of one call that may talk, each having let the other in.
    async fn introduce(one: &impl Conn, other: &impl Conn) {
        let (a, b) = (one.local_addr().unwrap(), other.local_addr().unwrap());
        one.send_to(b"let you in", b).await.unwrap();
        other.send_to(b"hello", a).await.unwrap();
        assert_eq!(hears(one).await, (b"hello".to_vec(), b));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn it_carries_one_call_and_nothing_else() {
        let relay = Relay::start().await;
        let ours = relay.app.calls.with([1; 16], PLENTY, &[[1; 32], [2; 32]]);
        let theirs = relay.app.calls.with([2; 16], PLENTY, &[[3; 32], [4; 32]]);
        let mut clients = Vec::new();
        for credentials in ours.into_iter().chain(theirs) {
            clients.push(relay.client(credentials).await);
        }
        let mut ways = Vec::new();
        for client in &clients {
            ways.push(client.allocate().await.unwrap());
        }
        introduce(&ways[0], &ways[1]).await;
        introduce(&ways[2], &ways[3]).await;

        // Somebody on this computer, on its network, and in another call: none hears a thing.
        let loopback = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let everywhere = UdpSocket::bind("0.0.0.0:0").await.unwrap();
        let route = UdpSocket::bind("0.0.0.0:0").await.unwrap();
        let network = match route.connect("192.0.2.1:9").await {
            Ok(()) => route.local_addr().unwrap().ip(),
            Err(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
        };
        let port = everywhere.local_addr().unwrap().port();
        let refused = [
            loopback.local_addr().unwrap(),
            SocketAddr::new(network, port),
            SocketAddr::new(network, relay.app.cfg.call_port as u16),
            "169.254.169.254:80".parse().unwrap(),
            "203.0.113.7:53".parse().unwrap(),
            ways[2].local_addr().unwrap(),
        ];
        for target in refused {
            ways[0].send_to(b"out", target).await.unwrap();
        }
        // What was sent after them arrives, so they had their chance.
        ways[0]
            .send_to(b"in", ways[1].local_addr().unwrap())
            .await
            .unwrap();
        while hears(&ways[1]).await.0 != b"in" {}
        ways[3]
            .send_to(b"theirs", ways[2].local_addr().unwrap())
            .await
            .unwrap();
        assert_eq!(hears(&ways[2]).await.0, b"theirs");
        for socket in [&loopback, &everywhere] {
            assert!(socket.try_recv_from(&mut [0; 1500]).is_err());
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn leaving_the_call_closes_what_was_open() {
        let relay = Relay::start().await;
        let devices = [[1; 32], [2; 32], [3; 32]];
        let credentials = relay.app.calls.with([1; 16], PLENTY, &devices);
        let gone = relay.client(credentials[0].clone()).await;
        let stays = relay.client(credentials[1].clone()).await;
        let other = relay.client(credentials[2].clone()).await;
        let (from, to) = (
            gone.allocate().await.unwrap(),
            stays.allocate().await.unwrap(),
        );
        let still = other.allocate().await.unwrap();
        introduce(&from, &to).await;
        introduce(&still, &to).await;

        relay.app.calls.drop_out([1; 16], devices[0]);
        relay.until_open(2).await;
        // The open way is dead, whatever the client goes on sending.
        let _ = from.send_to(b"late", to.local_addr().unwrap()).await;
        still
            .send_to(b"on time", to.local_addr().unwrap())
            .await
            .unwrap();
        loop {
            match &hears(&to).await.0[..] {
                b"on time" => break,
                heard => assert_ne!(heard, b"late"),
            }
        }
        let again = relay.client(credentials[0].clone()).await;
        assert!(again.allocate().await.is_err(), "a spent credential");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_people_in_a_call_get_in() {
        let relay = Relay::start().await;
        let good = relay.app.calls.with([1; 16], PLENTY, &[[1; 32]]).remove(0);
        let stranger = format!("{}:{}", hex(&[1; 16]), hex(&[9; 32]));
        let elsewhere = format!("{}:{}", hex(&[9; 16]), hex(&[1; 32]));
        for (name, credentials) in [
            ("wrong password", (good.0.clone(), "guess".to_owned())),
            ("not in the call", (stranger, good.1.clone())),
            ("no such call", (elsewhere, good.1.clone())),
            ("no credentials", (String::new(), String::new())),
        ] {
            let client = relay.client(credentials).await;
            assert!(client.allocate().await.is_err(), "{name}");
        }
        relay.until_open(0).await;
        assert!(relay.client(good).await.allocate().await.is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn calls_keep_to_the_total_cap_and_connections_make_way_for_them() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        // 100 kB a second.
        let relay = Relay::capped(800_000).await;
        let mut ways = Vec::new();
        let mut clients = Vec::new();
        for credentials in relay.app.calls.with([1; 16], PLENTY, &[[1; 32], [2; 32]]) {
            let client = relay.client(credentials).await;
            ways.push(client.allocate().await.unwrap());
            clients.push(client);
        }
        introduce(&ways[0], &ways[1]).await;
        let to = ways[1].local_addr().unwrap();
        // 200 kB to receive and send again, where the cap lets about 50 kB of datagrams through at once.
        for _ in 0..100 {
            ways[0].send_to(&[7; 1000], to).await.unwrap();
        }
        // What is sent once there is room again arrives after all that got through before it.
        let mut arrived = 0;
        let marked = async {
            let mut buf = [0; 1500];
            loop {
                ways[0].send_to(b"end", to).await.unwrap();
                let wait = Duration::from_millis(50);
                while let Ok(heard) = tokio::time::timeout(wait, ways[1].recv_from(&mut buf)).await
                {
                    match heard.unwrap().0 {
                        1000 => arrived += 1,
                        // The mark. A greeting from before may still be on its way, too.
                        3 => return,
                        _ => {}
                    }
                }
            }
        };
        tokio::time::timeout(PATIENCE, marked)
            .await
            .expect("the mark");
        assert!((30..80).contains(&arrived), "{arrived} of 100");

        // A connection under the same cap waits for the time the call has used.
        let (near, mut far) = tokio::io::duplex(1024);
        let bps = relay.app.cfg.bandwidth_bps;
        let mut connection = crate::bandwidth::Paced::new(near, Arc::clone(&relay.app.total), bps);
        let started = Instant::now();
        for _ in 0..2 {
            connection.write_all(b"hello").await.unwrap();
        }
        far.read_exact(&mut [0; 10]).await.unwrap();
        assert!(
            started.elapsed() > Duration::from_millis(300),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_call_gets_its_share_and_no_more() {
        let bucket = Bucket::new(8000);
        let mut bucket = bucket.lock().unwrap();
        assert!(bucket.take(600));
        assert!(!bucket.take(600), "over a second's worth");
        bucket.at -= Duration::from_millis(500);
        assert!(bucket.take(600), "half a second later");
        bucket.at -= Duration::from_secs(60);
        assert!(!bucket.take(1001), "nothing is saved up");
    }
}
