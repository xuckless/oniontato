//! STUN and TURN on the call port. A credential exists while its owner is in a call, and every datagram of a call's
//! members counts against that call's bandwidth.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Instant;

use async_trait::async_trait;
use tokio::net::{UdpSocket, lookup_host};
use turn::auth::{AuthHandler, generate_auth_key};
use turn::relay::relay_static::RelayAddressGeneratorStatic;
use turn::server::Server;
use turn::server::config::{ConnConfig, ServerConfig};
use webrtc_util::vnet::net::Net;
use webrtc_util::{Conn, Result};

use crate::Error;
use crate::app::App;
use crate::limits::per_minute;

const REALM: &str = "oniontato";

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

struct Relay {
    socket: UdpSocket,
    app: Arc<App>,
    /// Which call each signed-in address belongs to.
    sources: Arc<Mutex<HashMap<SocketAddr, Weak<Mutex<Bucket>>>>>,
    /// The server's total bandwidth cap, if it has one.
    total: Option<Arc<Mutex<Bucket>>>,
}

impl Relay {
    /// Whether a datagram from or to `peer` may pass. Addresses without a call get only a trickle, to sign in with.
    fn admits(&self, peer: SocketAddr, bytes: usize) -> bool {
        if let Some(total) = &self.total
            && !total
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(bytes)
        {
            return false;
        }
        let bucket = self
            .sources
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&peer)
            .and_then(Weak::upgrade);
        let admitted = match bucket {
            Some(bucket) => bucket
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(bytes),
            None => self
                .app
                .rate("turn", peer.ip().to_string().as_bytes(), per_minute(600))
                .is_ok(),
        };
        // Counted against the cap the connections share too, so that they make way for calls.
        if admitted && self.total.is_some() {
            let bps = self.app.cfg.bandwidth_bps;
            self.app.total.book(bytes, bps);
        }
        admitted
    }
}

#[async_trait]
impl Conn for Relay {
    async fn connect(&self, address: SocketAddr) -> Result<()> {
        Conn::connect(&self.socket, address).await
    }

    async fn recv(&self, buf: &mut [u8]) -> Result<usize> {
        Conn::recv(&self.socket, buf).await
    }

    async fn recv_from(&self, buf: &mut [u8]) -> Result<(usize, SocketAddr)> {
        loop {
            let (read, from) = Conn::recv_from(&self.socket, buf).await?;
            if self.admits(from, read) {
                return Ok((read, from));
            }
        }
    }

    async fn send(&self, buf: &[u8]) -> Result<usize> {
        Conn::send(&self.socket, buf).await
    }

    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> Result<usize> {
        // Over the cap the datagram is dropped, as a full link would.
        if self.admits(target, buf.len()) {
            Conn::send_to(&self.socket, buf, target).await
        } else {
            Ok(buf.len())
        }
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
    sources: Arc<Mutex<HashMap<SocketAddr, Weak<Mutex<Bucket>>>>>,
}

impl AuthHandler for Auth {
    fn auth_handle(
        &self,
        username: &str,
        realm: &str,
        source: SocketAddr,
    ) -> std::result::Result<Vec<u8>, turn::Error> {
        let (password, bucket) = self
            .app
            .calls
            .credential(username)
            .ok_or_else(|| turn::Error::Other("no such call credential".into()))?;
        let mut sources = self.sources.lock().unwrap_or_else(PoisonError::into_inner);
        sources.retain(|_, bucket| bucket.strong_count() > 0);
        sources.insert(source, Arc::downgrade(&bucket));
        Ok(generate_auth_key(username, realm, &password))
    }
}

/// The address others reach this server at: the domain's, else the one this computer sends from.
async fn public_ip(domain: Option<&str>) -> IpAddr {
    if let Some(domain) = domain
        && let Ok(mut found) = lookup_host((domain, 0)).await
        && let Some(address) = found.find(SocketAddr::is_ipv4)
    {
        return address.ip();
    }
    // Connecting a UDP socket only picks a route; nothing is sent. 192.0.2.1 is reserved for documentation.
    let local = async {
        let socket = UdpSocket::bind("0.0.0.0:0").await?;
        socket.connect("192.0.2.1:9").await?;
        socket.local_addr()
    };
    local
        .await
        .map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |address| address.ip())
}

/// Runs until the returned server is dropped.
pub async fn start(app: &Arc<App>) -> std::result::Result<Server, Error> {
    let port = u16::try_from(app.cfg.call_port).map_err(Error::internal)?;
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).await?;
    let relay_address = public_ip(app.cfg.domain.as_deref()).await;
    let sources = Arc::default();
    let server = Server::new(ServerConfig {
        conn_configs: vec![ConnConfig {
            conn: Arc::new(Relay {
                socket,
                app: Arc::clone(app),
                sources: Arc::clone(&sources),
                total: i64::try_from(app.cfg.bandwidth_bps)
                    .ok()
                    .filter(|bps| *bps > 0)
                    .map(Bucket::new),
            }),
            relay_addr_generator: Box::new(RelayAddressGeneratorStatic {
                relay_address,
                address: "0.0.0.0".into(),
                net: Arc::new(Net::new(None)),
            }),
        }],
        realm: REALM.into(),
        auth_handler: Arc::new(Auth {
            app: Arc::clone(app),
            sources,
        }),
        channel_bind_timeout: std::time::Duration::ZERO,
        alloc_close_notify: None,
    })
    .await
    .map_err(Error::internal)?;
    let host = app
        .cfg
        .domain
        .clone()
        .unwrap_or_else(|| relay_address.to_string());
    app.calls.offer_relay(format!("{host}:{port}"));
    Ok(server)
}
