//! The way between two ends on this computer: TCP and UDP on one port, which a test can spoil and watch.
// Each test binary uses its own part of this.
#![allow(dead_code)]

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinSet;

/// A TCP listener and a UDP socket on one port number of this computer.
pub fn both_ports() -> (std::net::TcpListener, UdpSocket) {
    loop {
        let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        if let Ok(udp) = UdpSocket::bind(tcp.local_addr().unwrap()) {
            tcp.set_nonblocking(true).unwrap();
            udp.set_nonblocking(true).unwrap();
            return (tcp, udp);
        }
    }
}

/// What a [`Route`] lets through.
#[derive(Clone, Copy)]
pub enum Udp {
    Both,
    Neither,
    /// Towards the far end alone: a sender that never hears back.
    Up,
}

/// The connection id of the first datagram, and the first datagrams back.
type Opening = (Vec<u8>, Vec<Vec<u8>>);

/// The way from one end to another.
pub struct Route {
    pub address: SocketAddr,
    pub udp: Arc<AtomicU8>,
    /// New TCP connections are turned away, so that only QUIC leads through.
    pub shut: Arc<AtomicBool>,
    /// The address the near end is seen at once it has [`Route::moved`].
    pub from: Arc<Mutex<IpAddr>>,
    /// TCP connections made so far: none means the tunnel is QUIC.
    pub tcp: Arc<AtomicUsize>,
    /// Datagrams that came back, let through or not.
    pub heard: Arc<AtomicUsize>,
    /// The near ports datagrams came from: a QUIC dial has one of its own.
    pub callers: Arc<Mutex<HashSet<SocketAddr>>>,
    /// What the datagrams let through held, both ways.
    pub carried: Arc<AtomicUsize>,
    pub opening: Arc<Mutex<Opening>>,
    /// Gives the near end another address, as its router might.
    pub moved: Arc<Notify>,
    /// Ends the TCP connections there are.
    pub cut: Arc<Notify>,
    /// Milliseconds a new TCP connection is held back.
    pub late_tcp: Arc<AtomicU64>,
    /// Milliseconds each datagram towards the far end is held back.
    pub late_udp: Arc<AtomicU64>,
    tasks: JoinSet<()>,
}

impl Route {
    pub async fn to(far: SocketAddr) -> Self {
        Self::between(far, far).await
    }

    /// One whose UDP ends somewhere else than its TCP.
    pub async fn between(far: SocketAddr, far_udp: SocketAddr) -> Self {
        Self::on(both_ports(), far, far_udp)
    }

    /// One that listens on these.
    pub fn on(
        (listener, front): (std::net::TcpListener, UdpSocket),
        far: SocketAddr,
        far_udp: SocketAddr,
    ) -> Self {
        let address = listener.local_addr().unwrap();
        let listener = TcpListener::from_std(listener).unwrap();
        let front = tokio::net::UdpSocket::from_std(front).unwrap();
        let mut path = Self {
            address,
            udp: Arc::default(),
            tcp: Arc::default(),
            shut: Arc::default(),
            from: Arc::new(Mutex::new(Ipv4Addr::LOCALHOST.into())),
            heard: Arc::default(),
            carried: Arc::default(),
            callers: Arc::default(),
            opening: Arc::default(),
            moved: Arc::default(),
            cut: Arc::default(),
            late_tcp: Arc::default(),
            late_udp: Arc::default(),
            tasks: JoinSet::new(),
        };
        let (tcp, cut) = (path.tcp.clone(), path.cut.clone());
        let (shut, late) = (path.shut.clone(), path.late_tcp.clone());
        path.tasks.spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let (mut home, _) = accepted.unwrap();
                        if shut.load(Ordering::SeqCst) {
                            continue;
                        }
                        tcp.fetch_add(1, Ordering::SeqCst);
                        let held = Duration::from_millis(late.load(Ordering::SeqCst));
                        connections.spawn(async move {
                            tokio::time::sleep(held).await;
                            let mut there = TcpStream::connect(far).await.unwrap();
                            let _ = tokio::io::copy_bidirectional(&mut home, &mut there).await;
                        });
                    }
                    () = cut.notified() => connections.abort_all(),
                }
            }
        });
        let (udp, heard, moved) = (path.udp.clone(), path.heard.clone(), path.moved.clone());
        let (opening, carried) = (path.opening.clone(), path.carried.clone());
        let (source, callers) = (path.from.clone(), path.callers.clone());
        let late = path.late_udp.clone();
        path.tasks.spawn(async move {
            let behind = || async {
                let from = *source.lock().unwrap();
                let socket = tokio::net::UdpSocket::bind((from, 0)).await.unwrap();
                socket.connect(far_udp).await.unwrap();
                socket
            };
            let mut back = behind().await;
            let mut home = None;
            let (mut up, mut down) = (vec![0; 64 * 1024], vec![0; 64 * 1024]);
            let passes = |wanted: &[Udp]| {
                let now = udp.load(Ordering::SeqCst);
                wanted.iter().any(|way| *way as u8 == now)
            };
            loop {
                tokio::select! {
                    Ok((read, from)) = front.recv_from(&mut up) => {
                        home = Some(from);
                        callers.lock().unwrap().insert(from);
                        {
                            let id = &mut opening.lock().unwrap().0;
                            if id.is_empty() {
                                id.extend_from_slice(&up[6..6 + usize::from(up[5])]);
                            }
                        }
                        // Even a sleep of nothing waits for the timer's next tick, too slow for a datagram.
                        let held = late.load(Ordering::SeqCst);
                        if held > 0 {
                            tokio::time::sleep(Duration::from_millis(held)).await;
                        }
                        if passes(&[Udp::Both, Udp::Up]) {
                            carried.fetch_add(read, Ordering::SeqCst);
                            let _ = back.send(&up[..read]).await;
                        }
                    }
                    Ok(read) = back.recv(&mut down) => {
                        heard.fetch_add(1, Ordering::SeqCst);
                        {
                            let back = &mut opening.lock().unwrap().1;
                            if back.len() < 4 {
                                back.push(down[..read].to_vec());
                            }
                        }
                        if passes(&[Udp::Both]) && let Some(home) = home {
                            carried.fetch_add(read, Ordering::SeqCst);
                            let _ = front.send_to(&down[..read], home).await;
                        }
                    }
                    () = moved.notified() => back = behind().await,
                }
            }
        });
        path
    }

    pub fn udp(&self, udp: Udp) {
        self.udp.store(udp as u8, Ordering::SeqCst);
    }

    pub fn tcp(&self) -> usize {
        self.tcp.load(Ordering::SeqCst)
    }
}
