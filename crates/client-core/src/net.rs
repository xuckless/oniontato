//! The WebSocket to one server: the handshake, requests and their replies, pushes, and reconnecting.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, SystemTime},
};

use futures::{Sink, SinkExt, Stream, StreamExt};
use oniontato_crypto::{Core, Record};
use oniontato_protocol::{
    self as protocol, ErrorCode, address, client_frame, prost::Message as _, server_frame,
};
use oniontato_tunnel::mux;
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::{Notify, mpsc, oneshot, watch},
    time::{Instant, timeout},
};
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream, client_async,
    tungstenite::{
        Error as Failure, Message,
        client::IntoClientRequest as _,
        http::{HeaderValue, header::USER_AGENT},
    },
};

use crate::{
    AccountId,
    client::Job,
    conversations,
    ctx::{Ctx, Error, random, reply},
    db::{Db, Table},
    directory::{self, Looks},
    event::{Change, Emit},
    join::Facts,
    quic,
    state::{AppState, Connection, Privacy},
    trust,
};

const CONNECT: Duration = Duration::from_secs(10);
const REQUEST: Duration = Duration::from_secs(30);
pub(crate) const PING: Duration = Duration::from_secs(20);
const SILENCE: Duration = Duration::from_secs(30);
/// How long QUIC that didn't work is left alone by file transfers.
const AGAIN: Duration = Duration::from_secs(60);
const MAX_BACKOFF: u64 = 30;
const FAREWELL_BACKOFF: u64 = 3600;
/// Trying again by itself can't help with these. Being rate limited is none of them.
const FINAL: [ErrorCode; 6] = [
    ErrorCode::Unauthenticated,
    ErrorCode::Forbidden,
    ErrorCode::Version,
    ErrorCode::BadSignature,
    ErrorCode::Policy,
    ErrorCode::Recovery,
];

/// The server has nothing left to sign out.
const GONE: [ErrorCode; 4] = [
    ErrorCode::Recovery,
    ErrorCode::Unauthenticated,
    ErrorCode::Forbidden,
    ErrorCode::BadSignature,
];

/// A WebSocket, over whichever carries it.
trait Frames:
    Stream<Item = Result<Message, Failure>> + Sink<Message, Error = Failure> + Send + Unpin
{
}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> Frames for WebSocketStream<T> {}

/// One socket, before or after signing in.
pub(crate) struct Socket {
    ws: Box<dyn Frames>,
    last_id: u64,
}

/// A socket that has said `Hello` and whose server proved who it is.
pub(crate) struct Greeted {
    pub socket: Socket,
    pub address: String,
    pub challenge: protocol::Challenge,
    pub client_nonce: [u8; 32],
    /// Its certificate is good only because it signed it: what else goes to `address` must show the same.
    pub pin: Option<trust::Pin>,
    /// The connection this socket is a stream of, if it is one.
    pub quic: Option<quinn::Connection>,
}

fn offline<E>(_: E) -> Error {
    Error::Offline
}

/// The addresses in order, until one answers as the pinned server. `quic` is an address that offered QUIC before, and
/// the port: there both are tried at once.
pub(crate) async fn greet(
    addresses: &[String],
    org: &str,
    server_key: &[u8],
    quic: Option<&(String, u16)>,
) -> Result<Greeted, Error> {
    // Why the first address failed: it is the newest, and an old one that answers wrongly says less.
    let mut failed = None;
    for address in addresses {
        let over = |port| greet_one(address, org, server_key, port);
        let port = quic.filter(|(at, _)| at == address).map(|(_, port)| *port);
        let attempt = async {
            let Some(port) = port else {
                return over(None).await;
            };
            let (tcp, udp) = (over(None), over(Some(port)));
            tokio::pin!(tcp, udp);
            tokio::select! {
                first = &mut tcp => match first {
                    Ok(greeted) => Ok(greeted),
                    Err(error) => udp.await.map_err(|_| error),
                },
                first = &mut udp => match first {
                    Ok(greeted) => Ok(greeted),
                    Err(_) => tcp.await,
                },
            }
        };
        match timeout(CONNECT, attempt)
            .await
            .unwrap_or(Err(Error::Offline))
        {
            Ok(greeted) => return Ok(greeted),
            Err(error) => {
                failed.get_or_insert(error);
            }
        }
    }
    Err(failed.unwrap_or(Error::Offline))
}

/// One address, over TCP or over QUIC on the port given.
async fn greet_one(
    address: &str,
    org: &str,
    server_key: &[u8],
    port: Option<u16>,
) -> Result<Greeted, Error> {
    address::span(address).map_err(Error::Invalid)?;
    // "https://" becomes "wss://" and "http://" becomes "ws://".
    let url = format!("{}{}", address.replacen("http", "ws", 1), protocol::WS_PATH);
    let mut request = url.into_client_request().map_err(offline)?;
    // Some proxies turn away whoever does not name themselves. No version, no platform.
    let agent = HeaderValue::from_static(trust::AGENT);
    request.headers_mut().insert(USER_AGENT, agent);
    let (ws, shown, quic): (Box<dyn Frames>, _, _) = match port {
        None => {
            let (config, unproven) = trust::socket()?;
            let (ws, _) = tokio_tungstenite::connect_async_tls_with_config(
                request,
                None,
                false,
                Some(Connector::Rustls(Arc::new(config))),
            )
            .await
            .map_err(offline)?;
            let certificate = match ws.get_ref() {
                MaybeTlsStream::Rustls(tls) => tls.get_ref().1.peer_certificates(),
                _ => None,
            };
            let shown = trust::shown(certificate.and_then(|c| c.first()), &unproven);
            (Box::new(ws), shown, None)
        }
        Some(port) => {
            let (connection, shown) = quic::open(address, port).await.ok_or(Error::Offline)?;
            let stream = connection.open_bi().await.map_err(offline)?;
            // The stream is inside TLS already: the upgrade is the plain one.
            let plain = request.uri().to_string().replacen("wss", "ws", 1);
            *request.uri_mut() = plain.parse().map_err(offline)?;
            let (ws, _) = client_async(request, mux::quic_stream(stream, None))
                .await
                .map_err(offline)?;
            (Box::new(ws), shown, Some(connection))
        }
    };
    let mut socket = Socket { ws, last_id: 0 };
    let client_nonce = random::<32>()?;
    let speaks = trust::speaks();
    let hello = protocol::Hello {
        protocol_version: speaks.max,
        min_protocol_version: speaks.min,
        org: org.to_owned(),
        client_nonce: client_nonce.to_vec().into(),
        address: address.to_owned(),
    };
    let challenge = reply!(
        socket.call(client_frame::Body::Hello(hello)).await?,
        Challenge
    )?;
    oniontato_crypto::verify_server_hello(&challenge, &client_nonce, server_key, address, speaks)?;
    // Until here nothing but `Hello` was said.
    let pin = shown.proven_by(&challenge.tls_cert_sha256)?;
    Ok(Greeted {
        socket,
        address: address.to_owned(),
        challenge,
        client_nonce,
        pin,
        quic,
    })
}

/// The server at an address it was known by, else where the directory says it is now.
pub(crate) async fn find(
    addresses: &[String],
    org: &str,
    server_key: &[u8],
    directory: Option<&protocol::Directory>,
    looks: &mut Looks,
    quic: Option<&(String, u16)>,
) -> Result<Greeted, Error> {
    let failed = match greet(addresses, org, server_key, quic).await {
        Ok(greeted) => return Ok(greeted),
        Err(failed) => failed,
    };
    // With no network nothing was learned: when it is back, the next look is at once.
    if !directory::online() {
        *looks = Looks::default();
        return Err(failed);
    }
    let Some(directory) = directory.filter(|_| looks.due(SystemTime::now())) else {
        return Err(failed);
    };
    let mut found = directory::look(directory).await;
    // What failed a moment ago is not asked again.
    found.retain(|address| !addresses.contains(address));
    greet(&found, org, server_key, None)
        .await
        .map_err(|_| failed)
}

/// Said only to an org that asks for a minimum: otherwise the app's version is nobody's business.
pub(crate) fn client_version(challenge: &protocol::Challenge) -> String {
    match challenge.min_client_version.is_empty() {
        true => String::new(),
        false => env!("CARGO_PKG_VERSION").into(),
    }
}

impl Socket {
    pub(crate) async fn send(&mut self, body: client_frame::Body) -> Result<u64, Error> {
        self.last_id += 1;
        let frame = protocol::ClientFrame {
            request_id: self.last_id,
            body: Some(body),
        };
        self.ws
            .send(Message::Binary(frame.encode_to_vec().into()))
            .await
            .map_err(offline)?;
        Ok(self.last_id)
    }

    /// The next frame. Safe to drop while waiting.
    pub(crate) async fn receive(&mut self) -> Result<protocol::ServerFrame, Error> {
        loop {
            match self.ws.next().await {
                Some(Ok(Message::Binary(bytes))) => {
                    return protocol::ServerFrame::decode(bytes).map_err(|_| Error::Protocol);
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return Err(Error::Offline),
                Some(Ok(_)) => {}
            }
        }
    }

    /// The first push `find` takes, keeping the socket alive while none comes.
    pub(crate) async fn pushed<T>(
        &mut self,
        find: impl Fn(server_frame::Body) -> Option<T>,
    ) -> Result<T, Error> {
        let mut ping = tokio::time::interval(PING);
        let mut heard = Instant::now();
        loop {
            tokio::select! {
                frame = self.receive() => {
                    heard = Instant::now();
                    if let Some(found) = frame?.body.and_then(&find) {
                        return Ok(found);
                    }
                }
                _ = ping.tick() => {
                    if heard.elapsed() > PING + SILENCE {
                        return Err(Error::Offline);
                    }
                    self.send(client_frame::Body::Ping(protocol::Ping {})).await?;
                }
            }
        }
    }

    /// One request and its reply, for the handshake. Pushes in between are dropped; there are none before sign-in.
    pub(crate) async fn call(
        &mut self,
        body: client_frame::Body,
    ) -> Result<server_frame::Body, Error> {
        let id = self.send(body).await?;
        timeout(REQUEST, async {
            loop {
                let frame = self.receive().await?;
                if frame.request_id == id {
                    return answer(frame.body);
                }
            }
        })
        .await
        .map_err(offline)?
    }
}

fn answer(body: Option<server_frame::Body>) -> Result<server_frame::Body, Error> {
    match body {
        Some(server_frame::Body::Error(error)) => Err(Error::Server(error)),
        Some(body) => Ok(body),
        None => Err(Error::Protocol),
    }
}

/// What the person asked of the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    Reconnect,
    /// Also look in the public directory, whatever the privacy level.
    Look,
}

type Answer = oneshot::Sender<Result<server_frame::Body, Error>>;

pub(crate) struct Request {
    body: client_frame::Body,
    /// None: nothing comes back.
    answer: Option<Answer>,
}

/// Where we are signed in.
#[derive(Clone)]
pub(crate) struct Live {
    address: String,
    /// For file transfers to `address`.
    files: Files,
}

/// What takes file requests to a server: a QUIC connection to it while one is up, else TCP.
#[derive(Clone)]
pub(crate) struct Files {
    /// It accepts the certificate the socket accepted.
    pub http: reqwest::Client,
    /// Where the server offered QUIC, if it did.
    quic: Option<Arc<Offer>>,
}

/// A server's offer of QUIC, and what became of it.
struct Offer {
    address: String,
    port: u16,
    /// The hash of the certificate the server signed: every connection is held to it.
    signed: Vec<u8>,
    state: Mutex<Quic>,
}

/// Idle -> (a file needs it) Dialing -> Up -> (closed as unused) Dialing
/// A dial that fails, and an Up that ends any other way -> Idle for a while, so that where UDP is dead not every
/// request tries it.
enum Quic {
    /// Not to be dialled before this.
    Idle(Instant),
    Dialing,
    Up(quinn::Connection),
}

impl Offer {
    /// The connection to use now. Nothing waits for one: what finds none goes over TCP, and may have started the dial.
    fn connection(self: &Arc<Self>) -> Option<quinn::Connection> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        match &*state {
            Quic::Up(connection) => match connection.close_reason() {
                None => return Some(connection.clone()),
                // The server closes one that carries nothing.
                Some(quinn::ConnectionError::ApplicationClosed(_)) => {}
                Some(_) => {
                    *state = Quic::Idle(now + AGAIN);
                    return None;
                }
            },
            Quic::Idle(from) if now >= *from => {}
            Quic::Idle(_) | Quic::Dialing => return None,
        }
        *state = Quic::Dialing;
        let offer = Arc::clone(self);
        tokio::spawn(async move {
            let dialled = timeout(CONNECT, quic::open(&offer.address, offer.port)).await;
            // Already greeted over TCP: the same certificate, or nothing is said on this connection.
            let next = match dialled {
                Ok(Some((connection, shown))) if shown.clone().proven_by(&offer.signed).is_ok() => {
                    Quic::Up(connection)
                }
                _ => Quic::Idle(Instant::now() + AGAIN),
            };
            *offer.state.lock().unwrap_or_else(PoisonError::into_inner) = next;
        });
        None
    }
}

impl Files {
    #[cfg(test)]
    fn tcp(http: reqwest::Client) -> Self {
        Self { http, quic: None }
    }

    pub(crate) async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, Error> {
        let up = self.quic.as_ref().and_then(Offer::connection);
        // A chunk is asked for and put whole, so whatever QUIC doesn't answer is asked again over TCP.
        if let Some((connection, again)) = up.zip(request.try_clone())
            && let Some(answer) = quic::send(&connection, again.build()?).await
        {
            return Ok(answer);
        }
        Ok(request.send().await?)
    }
}

/// The effects' side of the connection. Clones share it.
#[derive(Clone)]
pub(crate) struct Conn {
    requests: mpsc::UnboundedSender<Request>,
    live: watch::Receiver<Option<Live>>,
    retry: Arc<Notify>,
    moved: watch::Sender<Vec<String>>,
    asked: watch::Sender<Ask>,
}

/// The socket task's side.
pub(crate) struct Wire {
    requests: mpsc::UnboundedReceiver<Request>,
    live: watch::Sender<Option<Live>>,
    retry: Arc<Notify>,
    /// Addresses to go by, told from outside the connection.
    moved: watch::Receiver<Vec<String>>,
    asked: watch::Receiver<Ask>,
}

impl Conn {
    pub(crate) fn new() -> (Self, Wire) {
        let (requests, receiver) = mpsc::unbounded_channel();
        let (sender, live) = watch::channel(None);
        let retry = Arc::new(Notify::new());
        let (moved, told) = watch::channel(Vec::new());
        let (asked, asking) = watch::channel(Ask::Reconnect);
        (
            Self {
                requests,
                live,
                retry: retry.clone(),
                moved,
                asked,
            },
            Wire {
                requests: receiver,
                live: sender,
                retry,
                moved: told,
                asked: asking,
            },
        )
    }

    /// Signed in to a server that `answer` plays.
    #[cfg(test)]
    pub(crate) fn answered_by(
        mut answer: impl FnMut(client_frame::Body) -> server_frame::Body + Send + 'static,
    ) -> Self {
        let (conn, mut wire) = Self::new();
        wire.live.send_replace(Some(Live {
            address: String::new(),
            files: Files::tcp(trust::http()),
        }));
        tokio::spawn(async move {
            while let Some(request) = wire.requests.recv().await {
                let reply = answer(request.body);
                if let Some(to) = request.answer {
                    let _ = to.send(Ok(reply));
                }
            }
        });
        conn
    }

    /// Waits for a signed-in socket, then for the reply.
    pub(crate) async fn request(
        &self,
        body: client_frame::Body,
    ) -> Result<server_frame::Body, Error> {
        let (answer, reply) = oneshot::channel();
        self.requests
            .send(Request {
                body,
                answer: Some(answer),
            })
            .map_err(offline)?;
        match timeout(REQUEST, reply).await {
            Ok(reply) => reply.map_err(offline)?,
            Err(_) => {
                // The answer is lost, and what it said comes again only on a new connection.
                if self.online() {
                    self.reconnect();
                }
                Err(Error::Offline)
            }
        }
    }

    /// For frames without a reply. Dropped when offline.
    pub(crate) fn notify(&self, body: client_frame::Body) {
        if self.online() {
            let _ = self.requests.send(Request { body, answer: None });
        }
    }

    pub(crate) fn online(&self) -> bool {
        self.live.borrow().is_some()
    }

    /// Empty when offline.
    pub(crate) fn address(&self) -> String {
        self.live
            .borrow()
            .as_ref()
            .map(|l| l.address.clone())
            .unwrap_or_default()
    }

    /// Where files go, and what takes them there.
    pub(crate) fn files(&self) -> Result<(String, Files), Error> {
        let live = self.live.borrow();
        let live = live.as_ref().ok_or(Error::Offline)?;
        Ok((live.address.clone(), live.files.clone()))
    }

    /// The server is to be looked for at these addresses, now.
    pub(crate) fn move_to(&self, addresses: Vec<String>) {
        self.moved.send_replace(addresses);
        self.reconnect();
    }

    /// As [`Conn::reconnect`], because the person said so: pauses start over.
    pub(crate) fn ask(&self, ask: Ask) {
        self.asked.send_replace(ask);
        self.reconnect();
    }

    pub(crate) fn reconnect(&self) {
        self.retry.notify_one();
    }
}

/// What the socket task needs to sign in and report.
pub(crate) struct Link {
    pub account: AccountId,
    pub facts: Facts,
    /// The account's own database.
    pub db: Db,
    pub core: Arc<Mutex<Core>>,
    pub emit: Emit,
    pub jobs: mpsc::UnboundedSender<Job>,
    /// For file transfers where the web's authorities vouch for the server.
    pub http: reqwest::Client,
    /// Read for the privacy level in force.
    pub states: watch::Receiver<Arc<AppState>>,
    /// The QUIC connection the last session was on, if it was on one.
    pub carried: Option<quinn::Connection>,
}

/// Resumes with the saved token, else signs the challenge. None: an admin has yet to let this device in.
async fn sign_in(
    facts: &Facts,
    core: &Mutex<Core>,
    greeted: &mut Greeted,
) -> Result<Option<protocol::Session>, Error> {
    let client_version = client_version(&greeted.challenge);
    if !facts.token.is_empty() {
        let resume = protocol::ResumeSession {
            token: facts.token.clone(),
            client_version: client_version.clone(),
        };
        match greeted
            .socket
            .call(client_frame::Body::Resume(resume))
            .await
        {
            Ok(body) => return reply!(body, Session).map(Some),
            Err(error)
                if matches!(
                    error.code(),
                    Some(ErrorCode::Unauthenticated | ErrorCode::Expired)
                ) => {}
            Err(error) => return Err(error),
        }
    }
    // A device out of a recovery kit that hasn't had a session yet asks to be let in. One the server knows already (it
    // waits for an admin, or the app stopped just after) signs in as any other. Asked first, so that a try the server
    // puts off counts as no failed sign-in.
    if let Some(recovering) = &facts.recovery {
        let proof = core
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recovery(
                &greeted.challenge,
                &greeted.client_nonce,
                recovering.replace_devices,
            )?;
        let recover = protocol::Recover {
            device_name: recovering.device_name.clone(),
            platform: protocol::Platform::Desktop as i32,
            client_version: client_version.clone(),
            ..proof
        };
        match greeted
            .socket
            .call(client_frame::Body::Recover(recover))
            .await
        {
            Err(error) if error.code() == Some(ErrorCode::Conflict) => {}
            answer => return session_of(answer?),
        }
    }
    let signature = core
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .sign_challenge(&greeted.challenge, &greeted.client_nonce)?;
    let authenticate = protocol::Authenticate {
        device_id: facts.device_id.clone().into(),
        signature: signature.into(),
        client_version,
    };
    let answer = greeted
        .socket
        .call(client_frame::Body::Authenticate(authenticate))
        .await?;
    session_of(answer)
}

/// What a sign-in was answered with. None: an admin has yet to let this device in.
fn session_of(answer: server_frame::Body) -> Result<Option<protocol::Session>, Error> {
    match answer {
        server_frame::Body::JoinPending(_) => Ok(None),
        body => reply!(body, Session).map(Some),
    }
}

/// What it takes to sign a device out once its server can be reached, kept after everything else is wiped.
#[derive(Serialize, Deserialize)]
pub(crate) struct Farewell {
    facts: Facts,
    /// The device's identity, sealed by the crypto core.
    records: Vec<(String, Vec<u8>)>,
}

impl Farewell {
    const PREFIX: &[u8] = b"farewell";

    /// Writes one into the client's own database.
    pub(crate) fn keep(ctx: &Ctx, local: &Db) -> Result<(Vec<u8>, Self), Error> {
        let facts = Facts::load(&ctx.db)?;
        let farewell = Self {
            facts: Facts {
                org_name: String::new(),
                org_icon: Vec::new(),
                policy: Vec::new(),
                recovery: None,
                ..facts
            },
            records: ctx
                .db
                .between(Table::Crypto, b"core/", b"core0")?
                .into_iter()
                .filter_map(|row| Some((String::from_utf8(row.key).ok()?, row.value)))
                .collect(),
        };
        let bytes = serde_json::to_vec(&farewell).map_err(|e| Error::Storage(e.to_string()))?;
        let key = [Self::PREFIX, &ctx.account.0].concat();
        local.write(Table::Extra, &key, 0, &bytes)?;
        Ok((key, farewell))
    }

    /// Those not told yet, by their row in the client's own database.
    pub(crate) fn all(local: &Db) -> Result<Vec<(Vec<u8>, Self)>, Error> {
        let rows = local.scan(Table::Extra)?;
        let rows = rows
            .into_iter()
            .filter(|row| row.key.starts_with(Self::PREFIX));
        rows.map(|row| {
            let farewell =
                serde_json::from_slice(&row.value).map_err(|e| Error::Storage(e.to_string()))?;
            Ok((row.key, farewell))
        })
        .collect()
    }

    /// Tries until the server heard it or no longer knows the device, then forgets the identity too.
    pub(crate) async fn say(self, local: Db, row: Vec<u8>, storage_key: [u8; 32], may_look: bool) {
        let records = self
            .records
            .into_iter()
            .map(|(key, value)| Record { key, value })
            .collect();
        let core = match Core::open(&storage_key, records) {
            Ok(core) => Mutex::new(core),
            Err(error) => {
                log::error!("signing out later: {error}");
                return;
            }
        };
        let mut backoff = 1;
        let mut looks = Looks::default();
        loop {
            let facts = &self.facts;
            let told = async {
                let mut greeted = find(
                    &facts.addresses,
                    &facts.org,
                    &facts.server_key,
                    facts.directory().filter(|_| may_look).as_ref(),
                    &mut looks,
                    None,
                )
                .await?;
                // Still waiting for an admin: the request is what there is to take back.
                let goodbye = match sign_in(facts, &core, &mut greeted).await? {
                    Some(_) => client_frame::Body::SignOut(protocol::SignOut {}),
                    None => {
                        client_frame::Body::WithdrawJoinRequest(protocol::WithdrawJoinRequest {})
                    }
                };
                greeted.socket.call(goodbye).await
            };
            match told.await {
                Err(error) if error.code().is_none_or(|code| !GONE.contains(&code)) => {
                    tokio::time::sleep(Duration::from_secs(backoff)).await;
                    backoff = (backoff * 2).min(FAREWELL_BACKOFF);
                }
                _ => break,
            }
        }
        if let Err(error) = local.remove(Table::Extra, &row) {
            log::error!("{error}");
        }
    }
}

impl Link {
    /// Connection lifecycle: Connecting -> Online -> Offline -> (after a backoff) Connecting, or
    /// Connecting -> Refused -> (only when asked) Connecting. A device no admin has let in yet goes
    /// Connecting -> Waiting -> Online | Refused.
    pub(crate) async fn run(mut self, mut wire: Wire) {
        let mut backoff = 1;
        let mut looks = Looks::default();
        loop {
            self.report(Connection::Connecting);
            let Err(error) = self.session(&mut wire, &mut looks).await;
            if wire.live.send_replace(None).is_some() {
                backoff = 1;
                looks = Looks::default();
            }
            let refused = matches!(error, Error::Crypto(_) | Error::Invalid(_))
                || error.code().is_some_and(|code| FINAL.contains(&code));
            if refused {
                self.report(Connection::Refused {
                    message: error.to_string(),
                });
                wire.retry.notified().await;
                backoff = 1;
                continue;
            }
            self.report(Connection::Offline);
            let jitter = random::<2>().map_or(0, |b| u64::from(u16::from_le_bytes(b)) % 1000);
            tokio::select! {
                () = tokio::time::sleep(Duration::from_millis(backoff * 1000 + jitter)) => {}
                () = wire.retry.notified() => {}
            }
            backoff = (backoff * 2).min(MAX_BACKOFF);
        }
    }

    fn report(&self, connection: Connection) {
        self.emit
            .change(self.account, Change::Connection(connection));
    }

    /// Waits on the socket until an admin has decided, or the person asks to try again.
    async fn decided(&self, socket: &mut Socket, wire: &mut Wire) -> Result<(), Error> {
        self.report(Connection::Waiting);
        let accepted = loop {
            let decided = socket.pushed(|body| match body {
                server_frame::Body::JoinDecided(decided) => Some(decided.accepted),
                _ => None,
            });
            let request = tokio::select! {
                accepted = decided => break accepted?,
                () = wire.retry.notified() => return Err(Error::Offline),
                Some(request) = wire.requests.recv() => request,
            };
            // All a waiting device may ask is to take its request back; anything else is dropped as offline.
            if !matches!(request.body, client_frame::Body::WithdrawJoinRequest(_)) {
                continue;
            }
            let reply = socket.call(request.body).await;
            let refused = reply.is_err();
            if let Some(to) = request.answer {
                let _ = to.send(reply);
            }
            // The decision may have passed by while the reply was awaited: signing in again finds it.
            if refused {
                return Err(Error::Offline);
            }
        };
        match accepted {
            true => Ok(()),
            false => Err(Error::Invalid("An admin turned the request away.")),
        }
    }

    async fn session(
        &mut self,
        wire: &mut Wire,
        looks: &mut Looks,
    ) -> Result<std::convert::Infallible, Error> {
        if wire.moved.has_changed().unwrap_or(false) {
            self.facts
                .addresses
                .clone_from(&wire.moved.borrow_and_update());
        }
        let asked = wire.asked.has_changed().unwrap_or(false);
        let asked = asked.then(|| *wire.asked.borrow_and_update());
        if asked.is_some() {
            *looks = Looks::default();
        }
        let private = {
            let state = self.states.borrow();
            let account = state.accounts.iter().find(|a| a.id == self.account);
            account.is_some_and(|account| state.privacy(account) == Privacy::Private)
        };
        let directory = self
            .facts
            .directory()
            .filter(|_| !private || asked == Some(Ask::Look));
        // One that fell silent gets TCP alone once: UDP may pass a handshake and no more.
        if let Some(carried) = self.carried.take()
            && carried.close_reason() == Some(quinn::ConnectionError::TimedOut)
        {
            self.facts.quic = None;
        }
        let mut greeted = find(
            &self.facts.addresses,
            &self.facts.org,
            &self.facts.server_key,
            directory.as_ref(),
            looks,
            self.facts.quic.as_ref(),
        )
        .await?;
        let session = loop {
            match sign_in(&self.facts, &self.core, &mut greeted).await? {
                Some(session) => break session,
                // From here it is a device that waits, like any.
                None => {
                    self.facts.recovery = None;
                    self.decided(&mut greeted.socket, wire).await?;
                }
            }
        };
        self.facts.token.clone_from(&session.token);
        self.facts.recovery = None;
        self.facts.learn(&session.addresses);
        self.facts
            .keep_directory(session.directory.as_ref(), session.link_directory.as_ref());
        // Before this socket carries anything, or counts as online: a group made meanwhile would be marked with the
        // floor from before a restore, and never be spoken in, though the server took it.
        self.db.write(
            Table::Meta,
            conversations::RESTORE_FLOOR,
            0,
            &session.restore_floor.to_be_bytes(),
        )?;
        let http = match greeted.pin.take() {
            Some(pin) => trust::pinned_http(pin)?,
            None => self.http.clone(),
        };
        let challenge = &greeted.challenge;
        let port = oniontato_crypto::quic_offer(challenge, &greeted.client_nonce, &greeted.address);
        // Where to come over QUIC next time.
        self.facts.quic = port.map(|port| (greeted.address.clone(), port));
        self.carried = greeted.quic.take();
        let files = Files {
            http,
            quic: port.map(|port| {
                Arc::new(Offer {
                    address: greeted.address.clone(),
                    port,
                    signed: challenge.tls_cert_sha256.to_vec(),
                    state: Mutex::new(match &self.carried {
                        Some(connection) => Quic::Up(connection.clone()),
                        None => Quic::Idle(Instant::now()),
                    }),
                })
            }),
        };
        wire.live.send_replace(Some(Live {
            address: greeted.address.clone(),
            files,
        }));
        self.report(Connection::Online);
        let _ = self.jobs.send(Job::Connected(
            Box::new(greeted.challenge),
            Box::new(session),
            self.facts.quic.clone(),
        ));

        let mut socket = greeted.socket;
        let mut waiting: HashMap<u64, Answer> = HashMap::new();
        let mut ping = tokio::time::interval(PING);
        let mut heard = Instant::now();
        loop {
            tokio::select! {
                Some(Request { body, answer }) = wire.requests.recv() => {
                    // The caller may have given up while we were offline.
                    if answer.as_ref().is_some_and(Answer::is_closed) {
                        continue;
                    }
                    let id = socket.send(body).await?;
                    waiting.extend(answer.map(|answer| (id, answer)));
                }
                frame = socket.receive() => {
                    let frame = frame?;
                    heard = Instant::now();
                    if let Some(to) = waiting.remove(&frame.request_id) {
                        match answer(frame.body) {
                            // The session ran out or was ended: nothing was done. What was asked waits, as for a lost
                            // connection, and is asked again once signed in anew.
                            Err(error) if matches!(
                                error.code(),
                                Some(ErrorCode::Unauthenticated | ErrorCode::Expired)
                            ) => return Err(Error::Offline),
                            reply => drop(to.send(reply)),
                        }
                    } else if let Some(body) = frame.body.filter(|_| frame.request_id == 0) {
                        // Pushed only to say why this device is being signed out.
                        if let server_frame::Body::Error(why) = body {
                            return Err(Error::Server(why));
                        }
                        if matches!(body, server_frame::Body::DeviceRevoked(_)) {
                            return Err(Error::Invalid("This device was signed out of the org."));
                        }
                        // Where to come back to, should this socket drop.
                        if let server_frame::Body::Addresses(moved) = &body {
                            self.facts.learn(&moved.addresses);
                            self.facts.keep_directory(
                                moved.directory.as_ref(),
                                moved.link_directory.as_ref(),
                            );
                        }
                        let _ = self.jobs.send(Job::Push(Box::new(body)));
                    }
                }
                _ = ping.tick() => {
                    if heard.elapsed() > PING + SILENCE {
                        return Err(Error::Offline);
                    }
                    socket.send(client_frame::Body::Ping(protocol::Ping {})).await?;
                }
                () = wire.retry.notified() => return Err(Error::Offline),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn an_unanswered_request_starts_a_new_connection() {
        let live = Live {
            address: String::new(),
            files: Files::tcp(trust::http()),
        };
        for (online, reconnects) in [(true, true), (false, false)] {
            let (conn, mut wire) = Conn::new();
            wire.live.send_replace(online.then(|| live.clone()));
            let asked = conn.request(client_frame::Body::Ping(protocol::Ping {}));
            assert!(matches!(asked.await, Err(Error::Offline)));
            assert!(wire.requests.recv().await.is_some());
            let retried = timeout(Duration::from_millis(1), wire.retry.notified()).await;
            assert_eq!(retried.is_ok(), reconnects, "online: {online}");
        }
    }
}
