//! Signing in, joining, invites, devices, linking, roles and the settings the server alone enforces: a raw client
//! over real sockets against a real server on loopback.

#![allow(clippy::unwrap_used)]

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt as _, StreamExt as _};
use oniontato_admin_api::NewOrg;
use oniontato_policy::{DAY_MS, HOUR_MS, Value, keys};
use oniontato_protocol::client_frame::Body as Ask;
use oniontato_protocol::prost::Message as _;
use oniontato_protocol::server_frame::Body;
use oniontato_protocol::{
    self as protocol, ErrorCode, ModerationAction, PROTOCOL_VERSION, Role, VERSIONS, Versions,
    context, sign,
};
use oniontato_server::app::random;
use oniontato_server::config::Config;
use oniontato_server::limits::{Limits, Rates, per_hour, per_minute};
use oniontato_server::{App, Db, jobs, orgs, policy, reach, router};
use sha2::{Digest as _, Sha256};
use tempfile::TempDir;
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest as _};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use ErrorCode as E;

const PATIENCE: Duration = Duration::from_secs(10);

/// Limits far above what a test does, so that only the ones it lowers bite.
fn open_rates() -> Rates {
    let many = per_minute(100_000);
    Rates {
        hello: many,
        register: many,
        recover: many,
        recover_account: many,
        link_open: many,
        requests: many,
        invites: many,
        search: many,
        key_claims: many,
        uploads: many,
        profile: many,
        connections_per_address: 1000,
    }
}

struct Server {
    app: Arc<App>,
    url: String,
    task: JoinHandle<()>,
    _dir: TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Org {
    id: [u8; 16],
    slug: String,
    /// The owner's invite.
    code: String,
}

impl Server {
    async fn start() -> Self {
        Self::with(open_rates()).await
    }

    async fn with(rates: Rates) -> Self {
        Self::reached_at(rates, &[]).await
    }

    /// With these as the server's public addresses.
    async fn reached_at(rates: Rates, public_origins: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let listen = SocketAddr::from(([127, 0, 0, 1], port));
        let mut config = Config::default();
        config.0.listen = listen.to_string();
        config.0.data_dir = dir.path().to_string_lossy().into_owned();
        config.0.max_orgs = 4;
        config.0.public_origins = public_origins.iter().map(|o| (*o).to_owned()).collect();
        let app = App::new(
            config,
            Db::open_in_memory().unwrap(),
            dir.path().join("blobs"),
            Limits::new(rates),
        )
        .await
        .unwrap();
        let serving = app.clone();
        let task = tokio::spawn(async move {
            reach::serve_with(serving.clone(), router(serving), Default::default())
                .await
                .unwrap();
        });
        tokio::time::timeout(PATIENCE, async {
            while TcpStream::connect(listen).await.is_err() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        Self {
            app,
            url: format!("ws://{listen}/v2/ws"),
            task,
            _dir: dir,
        }
    }

    async fn org(&self, slug: &str) -> Org {
        let new = NewOrg {
            slug: slug.into(),
            name: slug.into(),
            description: String::new(),
        };
        let (_, _, code) = orgs::admin_create(&self.app, new).await.unwrap();
        let id = orgs::by_slug(&self.app, slug).await.unwrap().unwrap().id;
        Org {
            id,
            slug: slug.into(),
            code,
        }
    }

    /// As the dashboard would.
    async fn set(&self, org: &Org, settings: &[(&str, Value)]) {
        let settings: Vec<(String, Value)> = settings
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect();
        policy::update(&self.app, org.id, "", move |policy| {
            let keys = settings.iter().map(|(key, _)| key.clone()).collect();
            policy.apply(settings)?;
            Ok(keys)
        })
        .await
        .unwrap();
    }

    async fn count(&self, table: &'static str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        self.app
            .db
            .read(move |c| Ok(c.query_row(&sql, [], |row| row.get(0))?))
            .await
            .unwrap()
    }

    /// Someone new, signed in.
    async fn join(&self, org: &Org, code: &str, name: &str) -> User {
        let keys = Keys::new();
        let mut sock = Sock::open(self, org).await;
        let reply = sock.register(&keys, code, name).await;
        User::of(sock, keys, reply)
    }

    /// The org's owner and, after them, members called as given.
    async fn people<const N: usize>(&self, org: &Org, names: [&str; N]) -> [User; N] {
        let mut people: Vec<User> = Vec::new();
        for name in names {
            let code = match people.first_mut() {
                None => org.code.clone(),
                Some(owner) => owner.invite(Role::Member).await,
            };
            people.push(self.join(org, &code, name).await);
        }
        people.try_into().ok().unwrap()
    }
}

#[derive(Clone)]
struct Keys {
    account: sign::Keys,
    device: sign::Keys,
}

fn key() -> sign::Keys {
    sign::Keys::from_seed(&random::<{ sign::SEED }>().unwrap()).unwrap()
}

fn signed(by: &sign::Keys, context: &[u8], parts: &[&[u8]]) -> protocol::prost::bytes::Bytes {
    by.sign(context, parts).unwrap().into()
}

/// Where each of the two signatures starts.
const HALVES: [(&str, usize); 2] = [("Ed25519", 0), ("ML-DSA", sign::CLASSICAL_SIGNATURE)];

fn flip(bytes: &mut protocol::prost::bytes::Bytes, at: usize) {
    let mut changed = bytes.to_vec();
    changed[at] ^= 1;
    *bytes = changed.into();
}

impl Keys {
    fn new() -> Self {
        Self {
            account: key(),
            device: key(),
        }
    }

    /// Another device of the same account.
    fn sibling(&self) -> Self {
        Self {
            account: self.account.clone(),
            device: key(),
        }
    }

    fn id(&self) -> protocol::prost::bytes::Bytes {
        self.device.id().to_vec().into()
    }

    fn account_key(&self) -> protocol::prost::bytes::Bytes {
        self.account.public().to_vec().into()
    }

    fn cert(&self, org: [u8; 16]) -> protocol::DeviceCert {
        let device = self.device.id();
        protocol::DeviceCert {
            device_id: device.to_vec().into(),
            cert: signed(&self.account, context::DEVICE_CERT, &[&org, &device]),
            key: self.device.public().to_vec().into(),
        }
    }
}

struct Sock {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    challenge: protocol::Challenge,
    client_nonce: [u8; 32],
    next: u64,
    pushed: VecDeque<Body>,
}

fn code(body: &Body) -> Option<ErrorCode> {
    match body {
        Body::Error(error) => Some(error.code()),
        _ => None,
    }
}

#[track_caller]
fn refused(body: &Body, expected: ErrorCode) {
    assert_eq!(code(body), Some(expected), "{body:?}");
}

#[track_caller]
fn done(body: Body) -> Body {
    assert!(code(&body).is_none(), "{body:?}");
    body
}

impl Sock {
    async fn connect(url: &str) -> Self {
        let (ws, _) = connect_async(url).await.unwrap();
        Self {
            ws,
            challenge: protocol::Challenge::default(),
            client_nonce: random().unwrap(),
            next: 0,
            pushed: VecDeque::new(),
        }
    }

    /// Connected and greeted.
    async fn open(server: &Server, org: &Org) -> Self {
        let mut sock = Self::connect(&server.url).await;
        match sock.hello(&org.slug).await {
            Body::Challenge(challenge) => sock.challenge = challenge,
            other => panic!("{other:?}"),
        }
        sock
    }

    async fn hello(&mut self, org: &str) -> Body {
        self.hello_at(org, "http://localhost:1").await
    }

    /// As an app that dialled `address`.
    async fn hello_at(&mut self, org: &str, address: &str) -> Body {
        self.call(Ask::Hello(protocol::Hello {
            address: address.into(),
            protocol_version: PROTOCOL_VERSION,
            org: org.into(),
            client_nonce: self.client_nonce.to_vec().into(),
            ..Default::default()
        }))
        .await
    }

    /// The next frame, or None once the server has closed.
    async fn next(&mut self) -> Option<protocol::ServerFrame> {
        tokio::time::timeout(PATIENCE, async {
            loop {
                match self.ws.next().await {
                    Some(Ok(Message::Binary(bytes))) => {
                        return Some(protocol::ServerFrame::decode(bytes).unwrap());
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    _ => return None,
                }
            }
        })
        .await
        .expect("the server answers")
    }

    /// Sends and waits for the reply; pushes that come first are kept.
    async fn call(&mut self, body: Ask) -> Body {
        self.next += 1;
        let frame = protocol::ClientFrame {
            request_id: self.next,
            body: Some(body),
        };
        self.ws
            .send(Message::Binary(frame.encode_to_vec().into()))
            .await
            .unwrap();
        loop {
            let frame = self.next().await.expect("the socket stays open");
            match frame.request_id {
                0 => self.pushed.push_back(frame.body.unwrap()),
                id => {
                    assert_eq!(id, self.next);
                    return frame.body.unwrap();
                }
            }
        }
    }

    /// The first push `find` takes, kept or yet to come.
    async fn push<T>(&mut self, find: impl Fn(&Body) -> Option<T>) -> T {
        while let Some(body) = self.pushed.pop_front() {
            if let Some(found) = find(&body) {
                return found;
            }
        }
        loop {
            let frame = self.next().await.expect("the socket stays open");
            if let Some(found) = find(&frame.body.unwrap()) {
                return found;
            }
        }
    }

    /// Reads until the server closes.
    async fn closed(&mut self) {
        while self.next().await.is_some() {}
    }

    fn auth(&self, device: &sign::Keys) -> protocol::prost::bytes::Bytes {
        let c = &self.challenge;
        signed(
            device,
            context::AUTH,
            &[
                &sign::id(&c.server_key),
                &c.org_id,
                &self.client_nonce,
                &c.server_nonce,
            ],
        )
    }

    fn org(&self) -> [u8; 16] {
        self.challenge.org_id.as_ref().try_into().unwrap()
    }

    /// A registration as a real client makes it, for `edit` to spoil.
    fn registration(&self, keys: &Keys, invite: &str, name: &str) -> protocol::Register {
        protocol::Register {
            invite_code: invite.into(),
            username: name.into(),
            display_name: name.into(),
            account_key: keys.account_key(),
            device: Some(keys.cert(self.org())),
            signature: self.auth(&keys.device),
            device_name: "Test".into(),
            platform: protocol::Platform::Desktop as i32,
            client_version: String::new(),
            accepted_rules: Default::default(),
        }
    }

    async fn register(&mut self, keys: &Keys, invite: &str, name: &str) -> Body {
        let request = self.registration(keys, invite, name);
        self.call(Ask::Register(request)).await
    }

    /// A recovery kit's way in, as a real client makes it, for a test to spoil.
    fn recovery(&self, keys: &Keys, replace_devices: bool) -> protocol::Recover {
        let c = &self.challenge;
        let parts = sign::recovery_parts(
            &sign::id(&c.server_key),
            &c.org_id,
            &self.client_nonce,
            &c.server_nonce,
            &keys.device.id(),
            replace_devices,
        )
        .concat();
        protocol::Recover {
            account_key: keys.account_key(),
            device: Some(keys.cert(self.org())),
            signature: self.auth(&keys.device),
            proof: signed(&keys.account, context::RECOVERY, &[&parts]),
            replace_devices,
            device_name: "Recovered".into(),
            platform: protocol::Platform::Desktop as i32,
            client_version: String::new(),
        }
    }

    async fn recover(&mut self, keys: &Keys, replace_devices: bool) -> Body {
        let request = self.recovery(keys, replace_devices);
        self.call(Ask::Recover(request)).await
    }

    async fn authenticate(&mut self, keys: &Keys) -> Body {
        let request = protocol::Authenticate {
            device_id: keys.id(),
            signature: self.auth(&keys.device),
            client_version: String::new(),
        };
        self.call(Ask::Authenticate(request)).await
    }

    async fn resume(&mut self, token: &str) -> Body {
        let request = protocol::ResumeSession {
            token: token.into(),
            client_version: String::new(),
        };
        self.call(Ask::Resume(request)).await
    }
}

struct User {
    sock: Sock,
    keys: Keys,
    id: protocol::prost::bytes::Bytes,
    me: protocol::Member,
    token: String,
}

impl User {
    #[track_caller]
    fn of(sock: Sock, keys: Keys, reply: Body) -> Self {
        let Body::Session(session) = reply else {
            panic!("{reply:?}");
        };
        let me = session.me.unwrap();
        Self {
            sock,
            keys,
            id: me.user_id.clone(),
            me,
            token: session.token,
        }
    }

    async fn call(&mut self, body: Ask) -> Body {
        self.sock.call(body).await
    }

    async fn invite(&mut self, role: Role) -> String {
        let ask = protocol::CreateInvite {
            role: role as i32,
            ..Default::default()
        };
        match self.call(Ask::CreateInvite(ask)).await {
            Body::Invite(invite) => invite.code,
            other => panic!("{other:?}"),
        }
    }

    async fn set_role(&mut self, whom: &protocol::prost::bytes::Bytes, role: Role) -> Body {
        let ask = protocol::SetRole {
            user_id: whom.clone(),
            role: role as i32,
            custom_role_id: Default::default(),
        };
        self.call(Ask::SetRole(ask)).await
    }

    async fn moderate(
        &mut self,
        whom: &protocol::prost::bytes::Bytes,
        action: ModerationAction,
    ) -> Body {
        let ask = protocol::Moderate {
            user_id: whom.clone(),
            action: action as i32,
            reason: String::new(),
        };
        self.call(Ask::Moderate(ask)).await
    }
}

fn list_devices() -> Ask {
    Ask::ListDevices(protocol::ListDevices {})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_signs_in_only_with_its_own_key_to_its_own_org() {
    let server = Server::start().await;
    let (home, work) = (server.org("home").await, server.org("work").await);
    let mut ann = server.join(&home, &home.code, "ann").await;
    let stale = {
        let sock = Sock::open(&server, &home).await;
        sock.auth(&ann.keys.device)
    };

    enum Try {
        Own,
        Stranger,
        OtherKey,
        OtherSocket,
        OtherOrg,
        Token(bool),
        OtherOrgsToken,
    }
    for (name, what, expected) in [
        ("its own key", Try::Own, None),
        (
            "a device nobody signed up",
            Try::Stranger,
            Some(E::Unauthenticated),
        ),
        (
            "another key's signature",
            Try::OtherKey,
            Some(E::BadSignature),
        ),
        (
            "another socket's nonce",
            Try::OtherSocket,
            Some(E::BadSignature),
        ),
        ("another org", Try::OtherOrg, Some(E::Unauthenticated)),
        ("its token", Try::Token(true), None),
        (
            "a made up token",
            Try::Token(false),
            Some(E::Unauthenticated),
        ),
        (
            "another org's token",
            Try::OtherOrgsToken,
            Some(E::Unauthenticated),
        ),
    ] {
        let org = match what {
            Try::OtherOrg | Try::OtherOrgsToken => &work,
            _ => &home,
        };
        let mut sock = Sock::open(&server, org).await;
        let reply = match what {
            Try::Own | Try::OtherOrg => sock.authenticate(&ann.keys).await,
            Try::Stranger => sock.authenticate(&Keys::new()).await,
            Try::OtherKey | Try::OtherSocket => {
                let signature = match what {
                    Try::OtherSocket => stale.clone(),
                    _ => sock.auth(&key()),
                };
                let request = protocol::Authenticate {
                    device_id: ann.keys.id(),
                    signature,
                    client_version: String::new(),
                };
                sock.call(Ask::Authenticate(request)).await
            }
            Try::Token(true) | Try::OtherOrgsToken => sock.resume(&ann.token).await,
            Try::Token(false) => sock.resume("nope").await,
        };
        assert_eq!(code(&reply), expected, "{name}: {reply:?}");
    }
    // Once signed in, a socket takes no second sign-in.
    let again = ann.sock.authenticate(&ann.keys).await;
    refused(&again, E::BadRequest);

    // Nor anything before it.
    let mut silent = Sock::open(&server, &home).await;
    refused(&silent.call(list_devices()).await, E::Unauthenticated);

    // A browser may only use the server that served its page.
    let mut request = server.url.as_str().into_client_request().unwrap();
    request
        .headers_mut()
        .insert("origin", "http://evil.example".parse().unwrap());
    assert!(connect_async(request).await.is_err());

    // What is not a frame ends the socket.
    let mut junk = Sock::open(&server, &home).await;
    junk.ws.send(Message::Text("hello".into())).await.unwrap();
    junk.closed().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn too_many_failed_sign_ins_stop_the_source_for_a_while() {
    let server = Server::start().await;
    let home = server.org("home").await;
    server
        .set(
            &home,
            &[(keys::SECURITY_FAILED_SIGN_INS_PER_HOUR, Value::Number(2))],
        )
        .await;
    let ann = server.join(&home, &home.code, "ann").await;
    for expected in [E::Unauthenticated, E::Unauthenticated, E::RateLimited] {
        let mut sock = Sock::open(&server, &home).await;
        refused(&sock.authenticate(&Keys::new()).await, expected);
    }
    // The right key waits too: the limit is the source's.
    let mut sock = Sock::open(&server, &home).await;
    refused(&sock.authenticate(&ann.keys).await, E::RateLimited);
    server.app.advance_clock(HOUR_MS);
    let mut sock = Sock::open(&server, &home).await;
    done(sock.authenticate(&ann.keys).await);
}

/// Finding 10, through a socket. That an IPv6 /64 is one source is a unit test of `limits`.
#[tokio::test(flavor = "multi_thread")]
async fn a_limit_on_a_source_holds_across_its_sockets() {
    let server = Server::with(Rates {
        register: per_hour(2),
        link_open: per_hour(1),
        hello: per_minute(6),
        ..open_rates()
    })
    .await;
    let home = server.org("home").await;
    for (name, expected) in [
        ("first", E::InviteInvalid),
        ("second", E::InviteInvalid),
        ("third", E::RateLimited),
    ] {
        let mut sock = Sock::open(&server, &home).await;
        refused(&sock.register(&Keys::new(), "bad", name).await, expected);
    }
    for expected in [None, Some(E::RateLimited)] {
        let mut sock = Sock::open(&server, &home).await;
        let fresh = Keys::new();
        let open = protocol::LinkOpen {
            link_id: random::<16>().unwrap().to_vec().into(),
            device_id: fresh.id(),
            device_name: "New".into(),
            platform: 1,
            device_key: fresh.device.public().to_vec().into(),
        };
        let reply = sock.call(Ask::LinkOpen(open)).await;
        assert_eq!(code(&reply), expected, "{reply:?}");
    }
    let _sixth = Sock::open(&server, &home).await;
    let mut seventh = Sock::connect(&server.url).await;
    refused(&seventh.hello("home").await, E::RateLimited);
}

/// Finding 8.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_ends_takes_its_socket_with_it() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner] = server.people(&home, ["olga"]).await;

    let ping = || Ask::Ping(protocol::Ping {});
    let ack = || Ask::AckEvents(protocol::AckEvents::default());
    // Per row: the idle limit, what is asked, how long after signing in, and whether that ends it.
    for (row, (name, idle, asks, hours, ends)) in [
        ("within the session", 0, vec![list_devices()], 23, false),
        ("after it, a request", 0, vec![list_devices()], 24, true),
        ("after it, a ping", 0, vec![ping()], 24, true),
        (
            "used within the idle time",
            2,
            vec![list_devices()],
            1,
            false,
        ),
        (
            "unused past the idle time",
            2,
            vec![list_devices()],
            3,
            true,
        ),
        (
            "acknowledging is not use",
            2,
            vec![ack(), list_devices()],
            1,
            true,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        server
            .set(
                &home,
                &[(keys::SECURITY_IDLE_SIGN_OUT_HOURS, Value::Number(idle))],
            )
            .await;
        let keys = Keys::new();
        let invite = owner.invite(Role::Member).await;
        let mut sock = Sock::open(&server, &home).await;
        let reply = sock.register(&keys, &invite, &format!("member{row}")).await;
        let mut user = User::of(sock, keys, reply);
        let mut last = None;
        for ask in asks {
            server.app.advance_clock(hours * HOUR_MS);
            last = Some(user.call(ask).await);
        }
        let last = last.unwrap();
        assert_eq!(code(&last), ends.then_some(E::Expired), "{name}: {last:?}");
        if ends {
            user.sock.closed().await;
        }
        // The owner is used along the way, or the clock would end that session too.
        let mut sock = Sock::open(&server, &home).await;
        let reply = sock.authenticate(&owner.keys).await;
        owner = User::of(sock, owner.keys.clone(), reply);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_registration_is_refused_and_spends_nothing() {
    let server = Server::start().await;
    let (home, work) = (server.org("home").await, server.org("work").await);
    let [mut owner] = server.people(&home, ["olga"]).await;
    let mut other = server.join(&work, &work.code, "olga").await;
    let others = other.invite(Role::Member).await;
    let revoked = owner.invite(Role::Member).await;
    let Body::Invites(list) = owner.call(Ask::ListInvites(Default::default())).await else {
        panic!()
    };
    assert!(list.invites.iter().all(|invite| invite.code.is_empty()));
    let revoke = protocol::RevokeInvite {
        invite_id: list.invites[0].invite_id.clone(),
    };
    done(owner.call(Ask::RevokeInvite(revoke)).await);
    let good = owner.invite(Role::Member).await;

    let long = "a".repeat(33);
    type Spoil = fn(&mut protocol::Register);
    let rows: [(&str, &str, &str, Spoil, ErrorCode); 11] = [
        (
            "a revoked invite",
            &revoked,
            "bob",
            |_| {},
            E::InviteInvalid,
        ),
        ("an unknown invite", "nope", "bob", |_| {}, E::InviteInvalid),
        (
            "another org's invite",
            &others,
            "bob",
            |_| {},
            E::InviteInvalid,
        ),
        ("no invite", "", "bob", |_| {}, E::InviteInvalid),
        ("a short name", &good, "ab", |_| {}, E::UsernameInvalid),
        ("a long name", &good, &long, |_| {}, E::UsernameInvalid),
        (
            "a name with a dash",
            &good,
            "dash-ed",
            |_| {},
            E::UsernameInvalid,
        ),
        ("a taken name", &good, "OLGA", |_| {}, E::UsernameTaken),
        (
            "a reserved name",
            &good,
            "Support",
            |_| {},
            E::UsernameTaken,
        ),
        (
            "no display name",
            &good,
            "bob",
            |r| r.display_name.clear(),
            E::BadRequest,
        ),
        (
            "a certificate by another account",
            &good,
            "bob",
            |r| r.account_key = key().public().to_vec().into(),
            E::BadSignature,
        ),
    ];
    for (name, invite, username, spoil, expected) in rows {
        let mut sock = Sock::open(&server, &home).await;
        let mut request = sock.registration(&Keys::new(), invite, username);
        spoil(&mut request);
        let reply = sock.call(Ask::Register(request)).await;
        assert_eq!(code(&reply), Some(expected), "{name}: {reply:?}");
    }
    // None of that spent the good one.
    server.join(&home, &good, "bob").await;
}

/// Finding 7.
#[tokio::test(flavor = "multi_thread")]
async fn an_invite_dies_with_its_makers_right_to_make_it() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner] = server.people(&home, ["olga"]).await;

    enum Then {
        Nothing,
        Moderated(ModerationAction),
        Demoted,
        Forbidden,
        Expired,
    }
    for (row, (name, maker, given, then, works)) in [
        ("left alone", Role::Admin, Role::Admin, Then::Nothing, true),
        (
            "its maker kicked",
            Role::Member,
            Role::Member,
            Then::Moderated(ModerationAction::Kick),
            false,
        ),
        (
            "its maker banned",
            Role::Member,
            Role::Member,
            Then::Moderated(ModerationAction::Ban),
            false,
        ),
        (
            "its maker suspended",
            Role::Member,
            Role::Member,
            Then::Moderated(ModerationAction::Suspend),
            false,
        ),
        (
            "its maker below the role it gives",
            Role::Admin,
            Role::Admin,
            Then::Demoted,
            false,
        ),
        (
            "members no longer invite",
            Role::Member,
            Role::Member,
            Then::Forbidden,
            false,
        ),
        (
            "its time over",
            Role::Member,
            Role::Member,
            Then::Expired,
            false,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let everyone = Value::Text("everyone".into());
        server
            .set(&home, &[(keys::JOINING_WHO_MAY_INVITE, everyone)])
            .await;
        let code_ = owner.invite(Role::Member).await;
        let mut user = server.join(&home, &code_, &format!("maker{row}")).await;
        done(owner.set_role(&user.id, maker).await);
        let invite = user.invite(given).await;
        match then {
            Then::Nothing => {}
            Then::Moderated(action) => {
                done(owner.moderate(&user.id, action).await);
            }
            Then::Demoted => {
                done(owner.set_role(&user.id, Role::Member).await);
            }
            Then::Forbidden => {
                let who = Value::Text("admins".into());
                server
                    .set(&home, &[(keys::JOINING_WHO_MAY_INVITE, who)])
                    .await;
            }
            Then::Expired => {
                server.app.advance_clock(8 * DAY_MS);
            }
        }
        let mut sock = Sock::open(&server, &home).await;
        let reply = sock
            .register(&Keys::new(), &invite, &format!("guest{row}"))
            .await;
        let expected = (!works).then_some(E::InviteInvalid);
        assert_eq!(code(&reply), expected, "{name}: {reply:?}");
    }
}

/// Finding 21.
#[tokio::test(flavor = "multi_thread")]
async fn one_invite_admits_one_person_however_many_ask_at_once() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner] = server.people(&home, ["olga"]).await;
    let invite = owner.invite(Role::Member).await;
    let mut socks = Vec::new();
    for i in 0..12 {
        let sock = Sock::open(&server, &home).await;
        socks.push((sock, format!("racer{i}")));
    }
    let replies = futures::future::join_all(socks.iter_mut().map(|(sock, name)| {
        let invite = invite.clone();
        async move { sock.register(&Keys::new(), &invite, name).await }
    }))
    .await;
    let joined = replies.iter().filter(|reply| code(reply).is_none()).count();
    assert_eq!(joined, 1, "{replies:?}");
    assert_eq!(server.count("users").await, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn invites_are_made_and_revoked_within_the_makers_rights() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner, mut bob] = server.people(&home, ["olga", "bob"]).await;
    let ask = |role: Role, uses| {
        Ask::CreateInvite(protocol::CreateInvite {
            role: role as i32,
            uses,
            ttl_hours: 0,
        })
    };
    refused(&bob.call(ask(Role::Member, 1)).await, E::Policy);
    for (name, request, expected) in [
        ("ownership", ask(Role::Owner, 1), E::Forbidden),
        ("too many uses", ask(Role::Member, 1001), E::BadRequest),
        (
            "a guest where none are taken",
            ask(Role::Guest, 1),
            E::Policy,
        ),
    ] {
        let reply = owner.call(request).await;
        assert_eq!(code(&reply), Some(expected), "{name}");
    }

    // Members who may invite hand out no more than they have, and only so many at once.
    server
        .set(
            &home,
            &[
                (keys::JOINING_WHO_MAY_INVITE, Value::Text("everyone".into())),
                (keys::JOINING_OPEN_INVITES_PER_MEMBER, Value::Number(2)),
            ],
        )
        .await;
    refused(&bob.call(ask(Role::Admin, 1)).await, E::Forbidden);
    done(bob.call(ask(Role::Member, 1)).await);
    done(bob.call(ask(Role::Member, 1)).await);
    refused(&bob.call(ask(Role::Member, 1)).await, E::Policy);

    let owners = owner.invite(Role::Member).await;
    let list = |body| match body {
        Body::Invites(list) => list.invites,
        other => panic!("{other:?}"),
    };
    let all = list(owner.call(Ask::ListInvites(protocol::ListInvites {})).await);
    let own = list(bob.call(Ask::ListInvites(protocol::ListInvites {})).await);
    assert_eq!((all.len(), own.len()), (3, 2), "{owners}");
    let not_bobs = all
        .iter()
        .find(|invite| invite.created_by == "olga")
        .unwrap();
    let revoke = |id: &protocol::prost::bytes::Bytes| {
        Ask::RevokeInvite(protocol::RevokeInvite {
            invite_id: id.clone(),
        })
    };
    refused(&bob.call(revoke(&not_bobs.invite_id)).await, E::Forbidden);
    done(bob.call(revoke(&own[0].invite_id)).await);
    refused(&bob.call(revoke(&own[0].invite_id)).await, E::NotFound);
    // A revoked one makes room.
    done(bob.call(ask(Role::Member, 1)).await);
}

/// Finding 9.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_touches_their_equals_and_an_org_keeps_an_owner() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [owner, ann, ben, cat] = server.people(&home, ["olga", "ann", "ben", "cat"]).await;
    let mut all = [owner, ann, ben, cat];
    let ids: Vec<_> = all.iter().map(|user| user.id.clone()).collect();
    const OWNER: usize = 0;
    const ANN: usize = 1;
    const BEN: usize = 2;
    const CAT: usize = 3;

    enum Do {
        Make(Role),
        Kick,
    }
    use Role::{Admin, Member, Moderator, Owner};
    for (name, actor, target, what, expected) in [
        (
            "a member gives a role",
            ANN,
            BEN,
            Do::Make(Admin),
            Some(E::Forbidden),
        ),
        (
            "the owner makes an owner",
            OWNER,
            ANN,
            Do::Make(Owner),
            None,
        ),
        (
            "an owner demotes an owner",
            OWNER,
            ANN,
            Do::Make(Member),
            Some(E::Forbidden),
        ),
        (
            "an owner kicks an owner",
            ANN,
            OWNER,
            Do::Kick,
            Some(E::Forbidden),
        ),
        ("an owner steps down", ANN, ANN, Do::Make(Admin), None),
        (
            "the last owner steps down",
            OWNER,
            OWNER,
            Do::Make(Admin),
            Some(E::Conflict),
        ),
        (
            "the owner makes an admin",
            OWNER,
            BEN,
            Do::Make(Admin),
            None,
        ),
        (
            "an admin demotes an admin",
            ANN,
            BEN,
            Do::Make(Member),
            Some(E::Forbidden),
        ),
        (
            "an admin makes an owner",
            ANN,
            CAT,
            Do::Make(Owner),
            Some(E::Forbidden),
        ),
        (
            "an admin raises themself",
            ANN,
            ANN,
            Do::Make(Owner),
            Some(E::Forbidden),
        ),
        (
            "an admin makes a moderator",
            ANN,
            CAT,
            Do::Make(Moderator),
            None,
        ),
        (
            "a moderator kicks an admin",
            CAT,
            ANN,
            Do::Kick,
            Some(E::Forbidden),
        ),
        (
            "a moderator kicks themself",
            CAT,
            CAT,
            Do::Kick,
            Some(E::Forbidden),
        ),
    ] {
        let id = ids[target].clone();
        let reply = match what {
            Do::Make(role) => all[actor].set_role(&id, role).await,
            Do::Kick => all[actor].moderate(&id, ModerationAction::Kick).await,
        };
        assert_eq!(code(&reply), expected, "{name}: {reply:?}");
    }
}

/// Finding 11.
#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_or_banned_account_gets_no_session() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner, mut bob] = server.people(&home, ["olga", "bob"]).await;
    let sessions = server.count("sessions").await;
    done(owner.moderate(&bob.id, ModerationAction::Suspend).await);
    bob.sock.closed().await;
    for resume in [false, true] {
        let mut sock = Sock::open(&server, &home).await;
        let reply = match resume {
            true => sock.resume(&bob.token).await,
            false => sock.authenticate(&bob.keys).await,
        };
        refused(&reply, E::Forbidden);
    }
    assert_eq!(
        server.count("sessions").await,
        sessions,
        "no session was made"
    );

    done(owner.moderate(&bob.id, ModerationAction::Restore).await);
    let mut sock = Sock::open(&server, &home).await;
    done(sock.authenticate(&bob.keys).await);

    done(owner.moderate(&bob.id, ModerationAction::Ban).await);
    sock.closed().await;
    let mut sock = Sock::open(&server, &home).await;
    refused(&sock.authenticate(&bob.keys).await, E::Unauthenticated);
    // Not back with a new invite either, nor under another name with the same account.
    let invite = owner.invite(Role::Member).await;
    let mut sock = Sock::open(&server, &home).await;
    refused(
        &sock.register(&bob.keys.sibling(), &invite, "robert").await,
        E::Forbidden,
    );
    refused(
        &sock.register(&Keys::new(), &invite, "bob").await,
        E::UsernameTaken,
    );
}

fn link_open(id: [u8; 16], keys: &Keys) -> Ask {
    Ask::LinkOpen(protocol::LinkOpen {
        link_id: id.to_vec().into(),
        device_id: keys.id(),
        device_name: "Laptop".into(),
        platform: protocol::Platform::Desktop as i32,
        device_key: keys.device.public().to_vec().into(),
    })
}

fn link_offer(id: [u8; 16], cert: protocol::DeviceCert) -> Ask {
    Ask::LinkOffer(protocol::LinkOffer {
        link_id: id.to_vec().into(),
        device: Some(cert),
        bundle: Some(protocol::SealedBox {
            enc: b"encapsulated".to_vec().into(),
            ciphertext: b"opaque".to_vec().into(),
        }),
    })
}

fn revoke_device(keys: &Keys) -> Ask {
    Ask::RevokeDevice(protocol::RevokeDevice {
        device_id: keys.id(),
    })
}

/// Links `keys` to the account `by` is signed in to, and returns the new device's signed-in socket.
async fn link(server: &Server, org: &Org, by: &mut User, keys: &Keys) -> Sock {
    let id = random().unwrap();
    let mut waiting = Sock::open(server, org).await;
    done(waiting.call(link_open(id, keys)).await);
    done(by.call(link_offer(id, keys.cert(org.id))).await);
    waiting
        .push(|body| matches!(body, Body::LinkOffered(_)).then_some(()))
        .await;
    done(waiting.authenticate(keys).await);
    waiting
}

fn devices(body: Body) -> Vec<protocol::Device> {
    match body {
        Body::Devices(list) => list.devices,
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_is_offered_once_by_the_account_it_joins() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner] = server.people(&home, ["olga"]).await;
    let new = owner.keys.sibling();
    let id = [7; 16];
    let mut waiting = Sock::open(&server, &home).await;
    done(waiting.call(link_open(id, &new)).await);
    let mut second = Sock::open(&server, &home).await;
    refused(&second.call(link_open(id, &Keys::new())).await, E::Conflict);
    refused(
        &second.call(link_offer(id, new.cert(home.id))).await,
        E::Unauthenticated,
    );

    let other = owner.keys.sibling();
    let forged = Keys {
        account: key(),
        device: new.device.clone(),
    };
    for (name, offered, cert, expected) in [
        ("an unknown link", [2; 16], new.cert(home.id), E::Expired),
        (
            "another device's certificate",
            id,
            other.cert(home.id),
            E::BadRequest,
        ),
        (
            "another account's signature",
            id,
            forged.cert(home.id),
            E::BadSignature,
        ),
        (
            "a certificate for another org",
            id,
            new.cert([0; 16]),
            E::BadSignature,
        ),
    ] {
        let reply = owner.call(link_offer(offered, cert)).await;
        assert_eq!(code(&reply), Some(expected), "{name}: {reply:?}");
    }
    let Body::Device(device) = owner.call(link_offer(id, new.cert(home.id))).await else {
        panic!()
    };
    assert_eq!(
        (device.name.as_str(), device.current, device.pending),
        ("Laptop", false, false)
    );
    let offered = waiting
        .push(|body| match body {
            Body::LinkOffered(offered) => Some(offered.clone()),
            _ => None,
        })
        .await;
    assert_eq!(offered.link_id.as_ref(), id);
    assert_eq!(offered.bundle.unwrap().ciphertext.as_ref(), b"opaque");
    refused(
        &owner.call(link_offer(id, new.cert(home.id))).await,
        E::Expired,
    );
    let session = done(waiting.authenticate(&new).await);
    assert!(matches!(session, Body::Session(s) if s.me.as_ref().unwrap().username == "olga"));
    assert_eq!(devices(owner.call(list_devices()).await).len(), 2);

    // A link ends with its time, and with its socket.
    let late = owner.keys.sibling();
    let mut waiting = Sock::open(&server, &home).await;
    done(waiting.call(link_open([8; 16], &late)).await);
    server.app.advance_clock(11 * 60_000);
    refused(
        &owner.call(link_offer([8; 16], late.cert(home.id))).await,
        E::Expired,
    );

    let mut gone = Sock::open(&server, &home).await;
    done(gone.call(link_open([9; 16], &late)).await);
    gone.ws.close(None).await.unwrap();
    gone.closed().await;
    // The server lets go of the link once it has seen the close; the same id can then be opened again.
    tokio::time::timeout(PATIENCE, async {
        loop {
            let mut again = Sock::open(&server, &home).await;
            if code(&again.call(link_open([9; 16], &late)).await).is_none() {
                break;
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_device_is_out_at_once() {
    let server = Server::start().await;
    let home = server.org("home").await;
    server
        .set(
            &home,
            &[(keys::SECURITY_DEVICES_PER_MEMBER, Value::Number(2))],
        )
        .await;
    let [mut owner, mut bob] = server.people(&home, ["olga", "bob"]).await;
    let new = owner.keys.sibling();
    let mut sock = link(&server, &home, &mut owner, &new).await;
    let listed = devices(owner.call(list_devices()).await);
    assert_eq!(listed.len(), 2);
    assert!(
        listed
            .iter()
            .all(|d| d.current == (d.device_id == owner.keys.id()))
    );

    // As many as the org allows: the third is refused.
    let third = owner.keys.sibling();
    let mut waiting = Sock::open(&server, &home).await;
    done(waiting.call(link_open([3; 16], &third)).await);
    refused(
        &owner.call(link_offer([3; 16], third.cert(home.id))).await,
        E::Policy,
    );

    refused(&bob.call(revoke_device(&new)).await, E::NotFound);
    let token = {
        let mut again = Sock::open(&server, &home).await;
        let Body::Session(session) = again.authenticate(&new).await else {
            panic!()
        };
        session.token
    };
    let upload = protocol::UploadKeyPackages {
        replace: false,
        key_packages: vec![b"package".to_vec().into()],
    };
    done(sock.call(Ask::UploadKeyPackages(upload)).await);
    done(owner.call(revoke_device(&new)).await);
    let gone = sock
        .push(|body| match body {
            Body::DeviceRevoked(id) => Some(id.clone()),
            _ => None,
        })
        .await;
    assert_eq!(gone, new.id());
    sock.closed().await;
    refused(&owner.call(revoke_device(&new)).await, E::NotFound);
    let mut after = Sock::open(&server, &home).await;
    refused(&after.resume(&token).await, E::Unauthenticated);
    refused(&after.authenticate(&new).await, E::Unauthenticated);
    assert_eq!(server.count("key_packages").await, 0);
    assert_eq!(devices(owner.call(list_devices()).await).len(), 1);

    // Signing out removes the device that asks.
    done(bob.call(Ask::SignOut(protocol::SignOut {})).await);
    let mut after = Sock::open(&server, &home).await;
    refused(&after.authenticate(&bob.keys).await, E::Unauthenticated);
}

async fn direct(user: &mut User, with: &protocol::prost::bytes::Bytes) -> Body {
    let ask = protocol::CreateConversation {
        kind: protocol::ConversationKind::Direct as i32,
        member_ids: vec![with.clone()],
        ..Default::default()
    };
    user.call(Ask::CreateConversation(ask)).await
}

fn conversation(body: Body) -> protocol::Conversation {
    match body {
        Body::Conversation(conversation) => conversation,
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn key_packages_are_pooled_within_limits_and_claimed_once() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner, mut bob, mut cat] = server.people(&home, ["olga", "bob", "cat"]).await;
    let upload = |packages: Vec<Vec<u8>>| {
        Ask::UploadKeyPackages(protocol::UploadKeyPackages {
            key_packages: packages.into_iter().map(Into::into).collect(),
            replace: false,
        })
    };
    for (name, packages, expected) in [
        ("too many", vec![vec![1]; 101], Err(E::TooLarge)),
        ("too big", vec![vec![1; 16 * 1024 + 1]], Err(E::TooLarge)),
        ("two", vec![vec![1], vec![2]], Ok(2)),
        ("a full pool keeps the newest", vec![vec![3]; 100], Ok(100)),
        ("one of the largest", vec![vec![4; 16 * 1024]], Ok(100)),
    ] {
        match (bob.call(upload(packages)).await, expected) {
            (Body::KeyPackageCount(reply), Ok(count)) => assert_eq!(reply.count, count, "{name}"),
            (reply, Err(wanted)) => assert_eq!(code(&reply), Some(wanted), "{name}"),
            (reply, _) => panic!("{name}: {reply:?}"),
        }
    }
    done(cat.call(upload(vec![vec![9]])).await);
    let room = conversation(direct(&mut owner, &cat.id).await).conversation_id;
    let claim = |devices: Vec<protocol::prost::bytes::Bytes>| {
        Ask::ClaimKeyPackages(protocol::ClaimKeyPackages {
            conversation_id: room.clone(),
            device_ids: devices,
        })
    };
    // Bob isn't in it: neither may he claim there, nor is his claimed there.
    refused(&bob.call(claim(vec![cat.keys.id()])).await, E::NotFound);
    // Claiming again for the same commit, as after a lost answer, gives the same package and spends no more.
    let mut given = Vec::new();
    for _ in 0..2 {
        let Body::ClaimedKeyPackages(claimed) =
            owner.call(claim(vec![cat.keys.id(), bob.keys.id()])).await
        else {
            panic!()
        };
        assert_eq!(claimed.packages.len(), 1);
        given.push(claimed.packages);
    }
    assert_eq!(given[0], given[1]);
}

/// Finding 12.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_shares_a_conversation_gets_the_others_keys() {
    let server = Server::start().await;
    let home = server.org("home").await;
    server
        .set(
            &home,
            &[
                (
                    keys::JOINING_DIRECTORY_VISIBILITY,
                    Value::Text("admins".into()),
                ),
                (keys::CHANNELS_DEFAULT_CHANNELS, Value::Text(String::new())),
            ],
        )
        .await;
    let [mut owner, mut bob, cat, dan] = server.people(&home, ["olga", "bob", "cat", "dan"]).await;
    done(direct(&mut owner, &bob.id).await);
    done(direct(&mut bob, &cat.id).await);
    let by_id = |ids: &[&protocol::prost::bytes::Bytes]| {
        Ask::ListMembers(protocol::ListMembers {
            user_ids: ids.iter().map(|id| (*id).clone()).collect(),
            ..Default::default()
        })
    };
    let names = |body| match body {
        Body::Members(members) => {
            let mut names: Vec<_> = members.members.into_iter().map(|m| m.username).collect();
            names.sort();
            names
        }
        other => panic!("{other:?}"),
    };
    let asked = bob.call(by_id(&[&owner.id, &cat.id, &dan.id])).await;
    assert_eq!(names(asked), ["cat", "olga"]);
    // Browsing the directory is another matter.
    let browsed = bob.call(Ask::ListMembers(Default::default())).await;
    assert_eq!(names(browsed), ["bob"]);
    let many = protocol::ListMembers {
        user_ids: vec![cat.id.clone(); 501],
        ..Default::default()
    };
    refused(&bob.call(Ask::ListMembers(many)).await, E::TooLarge);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_join_mode_says_what_no_invite_gets() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner] = server.people(&home, ["olga"]).await;
    let invite = owner.invite(Role::Member).await;
    let rules = "Be kind.";
    server
        .set(&home, &[(keys::JOINING_RULES, Value::Text(rules.into()))])
        .await;
    let accepted: protocol::prost::bytes::Bytes = Sha256::digest(rules).to_vec().into();

    #[derive(Debug, PartialEq)]
    enum End {
        In,
        Waits,
        Refused(ErrorCode),
    }
    for (row, (name, mode, code_, accepts, end)) in [
        (
            "invite only, none",
            "invite",
            "",
            true,
            End::Refused(E::InviteInvalid),
        ),
        ("approval, none", "approval", "", true, End::Waits),
        (
            "approval, a wrong one",
            "approval",
            "nope",
            true,
            End::Refused(E::InviteInvalid),
        ),
        ("open, none", "open", "", true, End::In),
        (
            "open, a wrong one",
            "open",
            "nope",
            true,
            End::Refused(E::InviteInvalid),
        ),
        (
            "rules not accepted",
            "open",
            "",
            false,
            End::Refused(E::Policy),
        ),
        (
            "approval, with an invite",
            "approval",
            invite.as_str(),
            true,
            End::In,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        server
            .set(&home, &[(keys::JOINING_MODE, Value::Text(mode.into()))])
            .await;
        let mut sock = Sock::open(&server, &home).await;
        assert_eq!(sock.challenge.org.as_ref().unwrap().rules, rules);
        let user = format!("user{row}");
        let mut request = sock.registration(&Keys::new(), code_, &user);
        if accepts {
            request.accepted_rules = accepted.clone();
        }
        let reply = sock.call(Ask::Register(request)).await;
        let got = match &reply {
            Body::Session(_) => End::In,
            Body::JoinPending(_) => End::Waits,
            _ => End::Refused(code(&reply).unwrap()),
        };
        assert_eq!(got, end, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newcomer_and_a_new_device_wait_for_an_admin() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner, mut bob] = server.people(&home, ["olga", "bob"]).await;
    server
        .set(
            &home,
            &[
                (keys::JOINING_MODE, Value::Text("approval".into())),
                (keys::SECURITY_DEVICE_APPROVAL, Value::Flag(true)),
            ],
        )
        .await;
    // The list that names them, not an older one still on its way.
    let listing = |name: &'static str| {
        move |body: &Body| match body {
            Body::JoinRequests(list) if list.requests.iter().any(|r| r.username == name) => {
                Some(list.requests.clone())
            }
            _ => None,
        }
    };
    let answer = |id: &protocol::prost::bytes::Bytes, accept| {
        Ask::AnswerJoinRequest(protocol::AnswerJoinRequest {
            request_id: id.clone(),
            accept,
        })
    };
    refused(
        &bob.call(Ask::ListJoinRequests(Default::default())).await,
        E::Forbidden,
    );

    for (name, accept) in [("eve", false), ("fay", true)] {
        let keys = Keys::new();
        let mut sock = Sock::open(&server, &home).await;
        let reply = sock.register(&keys, "", name).await;
        assert!(matches!(reply, Body::JoinPending(_)), "{reply:?}");
        let open = owner.sock.push(listing(name)).await;
        assert_eq!(open.len(), 1);
        // The name is held, and the device may only ask again.
        let mut other = Sock::open(&server, &home).await;
        refused(
            &other.register(&Keys::new(), "", name).await,
            E::UsernameTaken,
        );
        let reply = other.authenticate(&keys).await;
        assert!(matches!(reply, Body::JoinPending(_)), "{reply:?}");
        refused(
            &bob.call(answer(&open[0].request_id, true)).await,
            E::Forbidden,
        );

        done(owner.call(answer(&open[0].request_id, accept)).await);
        for waiting in [&mut sock, &mut other] {
            let decided = waiting
                .push(|body| match body {
                    Body::JoinDecided(decided) => Some(decided.accepted),
                    _ => None,
                })
                .await;
            assert_eq!(decided, accept);
        }
        let signed_in = sock.authenticate(&keys).await;
        let expected = (!accept).then_some(E::Unauthenticated);
        assert_eq!(code(&signed_in), expected, "{name}: {signed_in:?}");
        refused(
            &owner.call(answer(&open[0].request_id, accept)).await,
            E::NotFound,
        );
    }

    // A member's new device waits too, shows as pending, and can be withdrawn by its owner.
    let new = bob.keys.sibling();
    let mut waiting = Sock::open(&server, &home).await;
    done(waiting.call(link_open([1; 16], &new)).await);
    let Body::Device(device) = bob.call(link_offer([1; 16], new.cert(home.id))).await else {
        panic!()
    };
    assert!(device.pending);
    let listed = devices(bob.call(list_devices()).await);
    assert_eq!(listed.iter().filter(|d| d.pending).count(), 1);
    let open = owner.sock.push(listing("bob")).await;
    assert_eq!(open[0].user_id, bob.id);
    waiting
        .push(|body| matches!(body, Body::LinkOffered(_)).then_some(()))
        .await;
    let reply = waiting.authenticate(&new).await;
    assert!(matches!(reply, Body::JoinPending(_)), "{reply:?}");
    done(bob.call(revoke_device(&new)).await);
    waiting
        .push(|body| matches!(body, Body::JoinDecided(d) if !d.accepted).then_some(()))
        .await;
    refused(&waiting.authenticate(&new).await, E::Unauthenticated);

    // An unanswered request is kept as long as the org says.
    server
        .set(
            &home,
            &[(keys::RETENTION_JOIN_REQUEST_DAYS, Value::Number(2))],
        )
        .await;
    let mut sock = Sock::open(&server, &home).await;
    sock.register(&Keys::new(), "", "gil").await;
    for (days, left) in [(1, 1), (2, 0)] {
        server.app.advance_clock(days * DAY_MS);
        jobs::once(&server.app).await.unwrap();
        assert_eq!(
            server.count("approvals").await,
            left,
            "after {days} more days"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_device_takes_back_only_its_own_request() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner, mut bob] = server.people(&home, ["olga", "bob"]).await;
    server
        .set(
            &home,
            &[
                (keys::JOINING_MODE, Value::Text("approval".into())),
                (keys::SECURITY_DEVICE_APPROVAL, Value::Flag(true)),
            ],
        )
        .await;
    let withdraw = || Ask::WithdrawJoinRequest(Default::default());
    // What the admins are told waits, once it is exactly these.
    let waiting = |names: &'static [&'static str]| {
        move |body: &Body| match body {
            Body::JoinRequests(list)
                if list
                    .requests
                    .iter()
                    .map(|r| r.username.as_str())
                    .eq(names.iter().copied()) =>
            {
                Some(())
            }
            _ => None,
        }
    };

    let (eve, fay) = (Keys::new(), Keys::new());
    let mut first = Sock::open(&server, &home).await;
    first.register(&eve, "", "eve").await;
    let mut second = Sock::open(&server, &home).await;
    second.register(&fay, "", "fay").await;
    owner.sock.push(waiting(&["eve", "fay"])).await;
    // Nobody signed in has a request, and the frame names none, so there is no way to take back another's.
    for user in [&mut owner, &mut bob] {
        refused(&user.call(withdraw()).await, E::BadRequest);
    }
    refused(
        &Sock::open(&server, &home).await.call(withdraw()).await,
        E::Unauthenticated,
    );
    assert_eq!(server.count("approvals").await, 2);

    done(first.call(withdraw()).await);
    owner.sock.push(waiting(&["fay"])).await;
    refused(&first.authenticate(&eve).await, E::Unauthenticated);
    let again = first.register(&Keys::new(), "", "eve").await;
    assert!(matches!(again, Body::JoinPending(_)), "{again:?}");
    owner.sock.push(waiting(&["fay", "eve"])).await;

    // A member's waiting device takes back its own request and no other.
    let (phone, tablet) = (bob.keys.sibling(), bob.keys.sibling());
    let mut held = link(&server, &home, &mut bob, &phone).await;
    let _other = link(&server, &home, &mut bob, &tablet).await;
    done(held.call(withdraw()).await);
    let listed = devices(bob.call(list_devices()).await);
    assert_eq!(listed.iter().filter(|d| d.pending).count(), 1);
    assert_eq!(listed.len(), 2);
    refused(&held.authenticate(&phone).await, E::Unauthenticated);
    assert_eq!(server.count("approvals").await, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn guests_are_taken_only_where_allowed_and_leave_on_time() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner, bob] = server.people(&home, ["olga", "bob"]).await;
    refused(&owner.set_role(&bob.id, Role::Guest).await, E::Policy);
    server
        .set(
            &home,
            &[
                (keys::JOINING_GUESTS_ALLOWED, Value::Flag(true)),
                (keys::JOINING_GUEST_TTL_DAYS, Value::Number(3)),
                (keys::SECURITY_SESSION_HOURS, Value::Number(720)),
            ],
        )
        .await;
    let invite = owner.invite(Role::Guest).await;
    let before = server.app.now();
    let mut guest = server.join(&home, &invite, "guest").await;
    assert_eq!(guest.me.role(), Role::Guest);
    assert!((before + 3 * DAY_MS..=server.app.now() + 3 * DAY_MS).contains(&guest.me.leaves_at));
    refused(
        &guest.call(Ask::CreateInvite(Default::default())).await,
        E::Policy,
    );

    server.app.advance_clock(3 * DAY_MS);
    refused(&guest.call(list_devices()).await, E::Forbidden);
    guest.sock.closed().await;
    let mut sock = Sock::open(&server, &home).await;
    refused(&sock.authenticate(&guest.keys).await, E::Forbidden);
    jobs::once(&server.app).await.unwrap();
    let mut sock = Sock::open(&server, &home).await;
    refused(&sock.authenticate(&guest.keys).await, E::Unauthenticated);
}

#[tokio::test(flavor = "multi_thread")]
async fn members_change_their_name_and_picture_as_the_org_allows() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner, mut bob] = server.people(&home, ["olga", "bob"]).await;
    let update = |name: Option<&str>, avatar: Option<Vec<u8>>| {
        Ask::UpdateProfile(protocol::UpdateProfile {
            display_name: name.map(str::to_owned),
            avatar: avatar.map(Into::into),
        })
    };
    let png = |size: usize| {
        let mut image = b"\x89PNG".to_vec();
        image.resize(size, 0);
        image
    };
    let long = "a".repeat(65);
    for (name, request, expected) in [
        ("a name", update(Some("Bobby"), None), None),
        ("no name", update(Some(""), None), Some(E::BadRequest)),
        (
            "a long name",
            update(Some(&long), None),
            Some(E::BadRequest),
        ),
        (
            "the largest picture",
            update(None, Some(png(512 * 1024))),
            None,
        ),
        (
            "too large",
            update(None, Some(png(512 * 1024 + 1))),
            Some(E::TooLarge),
        ),
        (
            "not a picture",
            update(None, Some(b"GIF89a".to_vec())),
            Some(E::BadRequest),
        ),
    ] {
        let reply = bob.call(request).await;
        assert_eq!(code(&reply), expected, "{name}");
    }
    let avatar = protocol::GetAvatar {
        user_id: bob.id.clone(),
    };
    let Body::Avatar(avatar) = owner.call(Ask::GetAvatar(avatar)).await else {
        panic!()
    };
    assert_eq!((avatar.version, avatar.image.len()), (1, 512 * 1024));

    server
        .set(
            &home,
            &[
                (keys::JOINING_CHANGE_DISPLAY_NAME, Value::Flag(false)),
                (keys::JOINING_CHANGE_AVATAR, Value::Flag(false)),
            ],
        )
        .await;
    for (name, request) in [
        ("name off", update(Some("Robert"), None)),
        ("avatar off", update(None, Some(png(10)))),
        ("removing it is changing it", update(None, Some(Vec::new()))),
    ] {
        assert_eq!(code(&bob.call(request).await), Some(E::Policy), "{name}");
    }
    // Admins may always.
    done(owner.call(update(Some("Boss"), Some(png(10)))).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn address_ranges_keep_others_out_but_never_the_one_who_sets_them() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner] = server.people(&home, ["olga"]).await;
    let set = |key: &str, value: &str| {
        Ask::SetPolicy(protocol::SetPolicy {
            settings: vec![protocol::Setting {
                key: key.into(),
                value: Some(protocol::setting::Value::Text(value.into())),
            }],
        })
    };
    for (name, key, value, expected) in [
        (
            "blocking oneself",
            keys::SECURITY_BLOCKED_IPS,
            "127.0.0.0/8",
            Some(E::Policy),
        ),
        (
            "allowing only others",
            keys::SECURITY_ALLOWED_IPS,
            "10.0.0.0/8",
            Some(E::Policy),
        ),
        (
            "blocking others",
            keys::SECURITY_BLOCKED_IPS,
            "10.0.0.0/8",
            None,
        ),
        (
            "allowing oneself",
            keys::SECURITY_ALLOWED_IPS,
            "127.0.0.1",
            None,
        ),
    ] {
        let reply = owner.call(set(key, value)).await;
        assert_eq!(code(&reply), expected, "{name}: {reply:?}");
    }
    // Set from the dashboard, which is not held to that: everyone here is out, signed in or not.
    for (key, value) in [
        (keys::SECURITY_BLOCKED_IPS, "127.0.0.1"),
        (keys::SECURITY_ALLOWED_IPS, "10.0.0.0/8"),
    ] {
        server
            .set(
                &home,
                &[
                    (keys::SECURITY_BLOCKED_IPS, Value::Text(String::new())),
                    (keys::SECURITY_ALLOWED_IPS, Value::Text(String::new())),
                ],
            )
            .await;
        let mut sock = Sock::open(&server, &home).await;
        done(sock.authenticate(&owner.keys).await);
        server.set(&home, &[(key, Value::Text(value.into()))]).await;
        refused(&sock.call(list_devices()).await, E::Forbidden);
        sock.closed().await;
        let mut sock = Sock::connect(&server.url).await;
        refused(&sock.hello("home").await, E::Forbidden);
    }
}

fn save_role(id: protocol::prost::bytes::Bytes, name: &str, base: Role, grants: &[&str]) -> Ask {
    Ask::SaveCustomRole(protocol::SaveCustomRole {
        role: Some(protocol::CustomRole {
            role_id: id,
            name: name.into(),
            base: base as i32,
            grants: grants.iter().map(|g| (*g).to_owned()).collect(),
        }),
    })
}

fn roles(body: Body) -> Vec<protocol::CustomRole> {
    match body {
        Body::CustomRoles(roles) => roles.roles,
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_custom_role_is_a_base_and_what_the_owner_grants_it() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner, mut bob] = server.people(&home, ["olga", "bob"]).await;
    let save = |name, base, grants: &[&str]| save_role(Default::default(), name, base, grants);
    let invites = keys::JOINING_WHO_MAY_INVITE;
    refused(
        &owner.call(save("Host", Role::Member, &[invites])).await,
        E::Policy,
    );
    server
        .set(&home, &[(keys::CHANNELS_CUSTOM_ROLES, Value::Flag(true))])
        .await;
    refused(
        &bob.call(save("Host", Role::Member, &[])).await,
        E::Forbidden,
    );
    let made = roles(owner.call(save("Host", Role::Member, &[invites])).await);
    let id = made[0].role_id.clone();
    for (name, request, expected) in [
        (
            "the name again",
            save("Host", Role::Member, &[]),
            E::Conflict,
        ),
        (
            "built on owner",
            save("Boss", Role::Owner, &[]),
            E::BadRequest,
        ),
        (
            "what may not be granted",
            save(
                "Spy",
                Role::Member,
                &[keys::SECURITY_WHO_MAY_CREATE_READABLE],
            ),
            E::Policy,
        ),
    ] {
        assert_eq!(code(&owner.call(request).await), Some(expected), "{name}");
    }

    let give = |whom: &protocol::prost::bytes::Bytes| {
        Ask::SetRole(protocol::SetRole {
            user_id: whom.clone(),
            role: 0,
            custom_role_id: id.clone(),
        })
    };
    refused(
        &bob.call(Ask::CreateInvite(Default::default())).await,
        E::Policy,
    );
    done(owner.call(give(&bob.id)).await);
    done(bob.call(Ask::CreateInvite(Default::default())).await);

    // Changing the role changes whoever holds it; deleting it leaves them the base.
    done(
        owner
            .call(save_role(id.clone(), "Host", Role::Moderator, &[]))
            .await,
    );
    let me = bob
        .sock
        .push(|body| match body {
            Body::Member(m) if m.role() == Role::Moderator => Some(m.clone()),
            _ => None,
        })
        .await;
    assert_eq!(me.custom_role_id, id);
    refused(
        &bob.call(Ask::CreateInvite(Default::default())).await,
        E::Policy,
    );
    let delete = Ask::DeleteCustomRole(protocol::DeleteCustomRole {
        role_id: id.clone(),
    });
    assert!(roles(owner.call(delete).await).is_empty());
    let ask = protocol::ListMembers {
        user_ids: vec![bob.id.clone()],
        ..Default::default()
    };
    let Body::Members(members) = owner.call(Ask::ListMembers(ask)).await else {
        panic!()
    };
    let held = &members.members[0];
    assert_eq!(
        (held.role(), held.custom_role_id.is_empty()),
        (Role::Moderator, true)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_orgs_name_description_and_pictures_are_an_admins() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner, mut bob] = server.people(&home, ["olga", "bob"]).await;
    let set = |key: &str, value: &str| {
        Ask::SetPolicy(protocol::SetPolicy {
            settings: vec![protocol::Setting {
                key: key.into(),
                value: Some(protocol::setting::Value::Text(value.into())),
            }],
        })
    };
    refused(&bob.call(set(keys::ORG_NAME, "Mine")).await, E::Forbidden);
    done(owner.call(set(keys::ORG_NAME, "Home sweet home")).await);
    done(owner.call(set(keys::ORG_DESCRIPTION, "Us.")).await);
    let sock = Sock::open(&server, &home).await;
    let info = sock.challenge.org.unwrap();
    assert_eq!(
        (info.name.as_str(), info.description.as_str()),
        ("Home sweet home", "Us.")
    );

    let png = b"\x89PNG-picture".to_vec();
    let send = |picture: protocol::OrgPicture, image: &[u8]| {
        Ask::SetOrgPicture(protocol::SetOrgPicture {
            picture: picture as i32,
            image: image.to_vec().into(),
        })
    };
    let fetch = |picture: protocol::OrgPicture| {
        Ask::GetOrgPicture(protocol::GetOrgPicture {
            picture: picture as i32,
        })
    };
    use protocol::OrgPicture::{Banner, Icon, Unspecified};
    let mut huge = png.clone();
    huge.resize(256 * 1024 + 1, 0);
    refused(&bob.call(send(Icon, &png)).await, E::Forbidden);
    for (name, request, expected) in [
        ("too large", send(Icon, &huge), E::TooLarge),
        ("not a picture", send(Banner, b"text"), E::BadRequest),
        ("no such picture", send(Unspecified, &png), E::BadRequest),
    ] {
        assert_eq!(code(&owner.call(request).await), Some(expected), "{name}");
    }
    let id_of = |body: Body, key: &str| match body {
        Body::Policy(policy) => oniontato_policy::Policy::from_wire(&policy.settings).text(key),
        other => panic!("{other:?}"),
    };
    let first = id_of(owner.call(send(Icon, &png)).await, keys::ORG_ICON);
    let second = id_of(owner.call(send(Icon, &png)).await, keys::ORG_ICON);
    assert!(!first.is_empty() && first != second);
    let Body::OrgPicture(picture) = bob.call(fetch(Icon)).await else {
        panic!()
    };
    assert_eq!(picture.image.as_ref(), png);
    assert_eq!(id_of(owner.call(send(Icon, b"")).await, keys::ORG_ICON), "");
    let Body::OrgPicture(picture) = bob.call(fetch(Icon)).await else {
        panic!()
    };
    assert!(picture.image.is_empty());
    // The id comes with the picture; a setting can't make one up.
    refused(
        &owner.call(set(keys::ORG_BANNER, "abc")).await,
        E::BadRequest,
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn another_orgs_ids_reach_nothing() {
    let server = Server::start().await;
    let (home, work) = (server.org("home").await, server.org("work").await);
    for org in [&home, &work] {
        server
            .set(org, &[(keys::CHANNELS_CUSTOM_ROLES, Value::Flag(true))])
            .await;
    }
    let [mut ann] = server.people(&home, ["ann"]).await;
    let [mut boss, worker] = server.people(&work, ["boss", "worker"]).await;

    // What work has: a role, an invite, a conversation, a pending request, a link and a picture.
    let role = roles(
        boss.call(save_role(Default::default(), "Host", Role::Member, &[]))
            .await,
    )
    .remove(0)
    .role_id;
    boss.invite(Role::Member).await;
    let Body::Invites(invites) = boss.call(Ask::ListInvites(Default::default())).await else {
        panic!()
    };
    let invite = invites.invites[0].invite_id.clone();
    let room = conversation(direct(&mut boss, &worker.id).await).conversation_id;
    server
        .set(
            &work,
            &[(keys::JOINING_MODE, Value::Text("approval".into()))],
        )
        .await;
    let mut newcomer = Sock::open(&server, &work).await;
    newcomer.register(&Keys::new(), "", "newcomer").await;
    let Body::JoinRequests(requests) = boss.call(Ask::ListJoinRequests(Default::default())).await
    else {
        panic!()
    };
    let request = requests.requests[0].request_id.clone();
    let linking = worker.keys.sibling();
    let mut waiting = Sock::open(&server, &work).await;
    done(waiting.call(link_open([5; 16], &linking)).await);
    let icon = protocol::SetOrgPicture {
        picture: protocol::OrgPicture::Icon as i32,
        image: b"\x89PNG-work".to_vec().into(),
    };
    done(boss.call(Ask::SetOrgPicture(icon)).await);

    let worker_id = worker.id.clone();
    let custom = |id: &protocol::prost::bytes::Bytes| {
        Ask::SetRole(protocol::SetRole {
            user_id: ann.id.clone(),
            role: 0,
            custom_role_id: id.clone(),
        })
    };
    let moderate = Ask::Moderate(protocol::Moderate {
        user_id: worker_id.clone(),
        action: ModerationAction::Kick as i32,
        reason: String::new(),
    });
    let set_role = Ask::SetRole(protocol::SetRole {
        user_id: worker_id.clone(),
        role: Role::Guest as i32,
        custom_role_id: Default::default(),
    });
    let rows = [
        ("set a member's role", set_role),
        ("give a role of theirs", custom(&role)),
        ("moderate", moderate),
        (
            "their picture",
            Ask::GetAvatar(protocol::GetAvatar {
                user_id: worker_id.clone(),
            }),
        ),
        (
            "revoke an invite",
            Ask::RevokeInvite(protocol::RevokeInvite { invite_id: invite }),
        ),
        ("revoke a device", revoke_device(&worker.keys)),
        (
            "offer to a link",
            link_offer([5; 16], linking.cert(home.id)),
        ),
        (
            "claim key packages",
            Ask::ClaimKeyPackages(protocol::ClaimKeyPackages {
                conversation_id: room,
                device_ids: vec![worker.keys.id()],
            }),
        ),
        (
            "answer a request",
            Ask::AnswerJoinRequest(protocol::AnswerJoinRequest {
                request_id: request,
                accept: true,
            }),
        ),
        (
            "change a role",
            save_role(role.clone(), "Theirs", Role::Admin, &[]),
        ),
        (
            "delete a role",
            Ask::DeleteCustomRole(protocol::DeleteCustomRole { role_id: role }),
        ),
    ];
    for (name, ask) in rows {
        let expected = match name {
            "offer to a link" => E::Expired,
            _ => E::NotFound,
        };
        let reply = ann.call(ask).await;
        assert_eq!(code(&reply), Some(expected), "{name}: {reply:?}");
    }
    let reply = direct(&mut ann, &worker_id).await;
    assert!(
        code(&reply).is_some(),
        "a direct chat across orgs: {reply:?}"
    );

    // Requests without an id answer with one's own org only.
    let ask = protocol::ListMembers {
        user_ids: vec![worker_id.clone()],
        ..Default::default()
    };
    let Body::Members(members) = ann.call(Ask::ListMembers(ask)).await else {
        panic!()
    };
    assert!(members.members.is_empty());
    assert!(roles(ann.call(Ask::ListCustomRoles(Default::default())).await).is_empty());
    assert!(devices(ann.call(list_devices()).await).len() == 1);
    let Body::Invites(invites) = ann.call(Ask::ListInvites(Default::default())).await else {
        panic!()
    };
    assert!(invites.invites.is_empty());
    let Body::JoinRequests(requests) = ann.call(Ask::ListJoinRequests(Default::default())).await
    else {
        panic!()
    };
    assert!(requests.requests.is_empty());
    let get = protocol::GetOrgPicture {
        picture: protocol::OrgPicture::Icon as i32,
    };
    let Body::OrgPicture(picture) = ann.call(Ask::GetOrgPicture(get)).await else {
        panic!()
    };
    assert!(picture.image.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn roles_guests_and_waiting_devices_leave_with_the_account() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner, mut bob] = server.people(&home, ["olga", "bob"]).await;
    server
        .set(
            &home,
            &[
                (keys::CHANNELS_CUSTOM_ROLES, Value::Flag(true)),
                (keys::JOINING_GUESTS_ALLOWED, Value::Flag(true)),
                (keys::SECURITY_DEVICE_APPROVAL, Value::Flag(true)),
            ],
        )
        .await;
    let made = roles(
        owner
            .call(save_role(Default::default(), "Visitor", Role::Guest, &[]))
            .await,
    );
    done(
        owner
            .call(Ask::SetRole(protocol::SetRole {
                user_id: bob.id.clone(),
                role: 0,
                custom_role_id: made[0].role_id.clone(),
            }))
            .await,
    );
    let phone = bob.keys.sibling();
    let _waiting = link(&server, &home, &mut bob, &phone).await;

    let ask = Ask::ExportAccount(protocol::ExportAccount { skip: 0 });
    let Body::AccountData(data) = bob.call(ask).await else {
        panic!("no export");
    };
    assert_eq!(data.custom_role, "Visitor");
    assert!(data.leaves_at > 0, "{data:?}");
    assert_eq!(data.waiting_devices.len(), 1, "{data:?}");

    assert_eq!(server.count("approvals").await, 1);
    done(
        bob.call(Ask::DeleteAccount(protocol::DeleteAccount {}))
            .await,
    );
    assert_eq!(server.count("approvals").await, 0);
    let kept = server
        .count("users WHERE custom_role IS NOT NULL OR leaves_at IS NOT NULL")
        .await;
    assert_eq!(kept, 0);
}

/// Sign-in, registration and linking each take both signatures of a key: one broken is as bad as both.
#[tokio::test(flavor = "multi_thread")]
async fn one_of_the_two_signatures_alone_gets_nobody_in() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner] = server.people(&home, ["olga"]).await;
    let invite = owner.invite(Role::Member).await;
    type Spoil = fn(&mut protocol::Register, usize);
    let spoils: [(&str, Spoil); 2] = [
        ("sign-in signature", |r, at| flip(&mut r.signature, at)),
        ("certificate", |r, at| {
            flip(&mut r.device.as_mut().unwrap().cert, at);
        }),
    ];
    for (half, at) in HALVES {
        for (what, spoil) in spoils {
            let mut sock = Sock::open(&server, &home).await;
            let mut request = sock.registration(&Keys::new(), &invite, "bob");
            spoil(&mut request, at);
            let reply = sock.call(Ask::Register(request)).await;
            assert_eq!(code(&reply), Some(E::BadSignature), "{what}, {half}");
        }

        let mut sock = Sock::open(&server, &home).await;
        let mut request = protocol::Authenticate {
            device_id: owner.keys.id(),
            signature: sock.auth(&owner.keys.device),
            client_version: String::new(),
        };
        flip(&mut request.signature, at);
        refused(
            &sock.call(Ask::Authenticate(request)).await,
            E::BadSignature,
        );

        let new = owner.keys.sibling();
        let id = random().unwrap();
        let mut waiting = Sock::open(&server, &home).await;
        done(waiting.call(link_open(id, &new)).await);
        let mut cert = new.cert(home.id);
        flip(&mut cert.cert, at);
        refused(&owner.call(link_offer(id, cert)).await, E::BadSignature);
    }
    // A key that isn't the one the device id names.
    let mut sock = Sock::open(&server, &home).await;
    let mut request = sock.registration(&Keys::new(), &invite, "bob");
    request.device.as_mut().unwrap().key = key().public().to_vec().into();
    refused(&sock.call(Ask::Register(request)).await, E::BadSignature);
    server.join(&home, &invite, "bob").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_device_list_comes_in_replies_that_each_fit_a_frame() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner, bob] = server.people(&home, ["olga", "bob"]).await;
    let room = conversation(direct(&mut owner, &bob.id).await).conversation_id;
    // As many devices again as two replies take, with keys and certs of the real sizes.
    let user = owner.id.to_vec();
    server
        .app
        .db
        .write(move |c| {
            let mut insert = c.prepare(
                "INSERT INTO devices (id, user_id, org_id, key, cert, name, platform, created_at, last_seen_at)
                 SELECT ?1, ?2, org_id, ?3, ?4, 'Test', 1, 0, 0 FROM users WHERE id = ?2",
            )?;
            for _ in 0..200 {
                insert.execute(rusqlite::params![
                    random::<32>()?,
                    user,
                    vec![1u8; sign::PUBLIC],
                    vec![2u8; sign::SIGNATURE]
                ])?;
            }
            Ok(())
        })
        .await
        .unwrap();
    let mut get = protocol::GetConversationDevices {
        conversation_id: room,
        after: Default::default(),
    };
    let mut seen = Vec::new();
    loop {
        let body = owner.call(Ask::GetConversationDevices(get.clone())).await;
        let Body::ConversationDevices(page) = body else {
            panic!("{body:?}");
        };
        assert!(page.encoded_len() < protocol::MAX_FRAME);
        seen.extend(
            page.devices
                .iter()
                .map(|one| one.device.as_ref().unwrap().device_id.clone()),
        );
        if !page.more {
            break;
        }
        get.after = seen.last().unwrap().clone();
    }
    assert!(seen.is_sorted_by(|a, b| a < b), "each once, in order");
    assert_eq!(seen.len(), 202);
}

/// The server's signature says where it was dialled, and it gives it only for where it is: otherwise whoever runs
/// another address could pass it off as theirs.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_signs_only_its_own_addresses() {
    let own = ["https://chat.example.com", "https://chat.example.net:8443"];
    let server = Server::reached_at(open_rates(), &own).await;
    let home = server.org("home").await;
    for (address, signed) in [
        (own[0], true),
        (own[1], true),
        ("https://CHAT.example.com", true),
        // This computer and a tailnet.
        ("http://localhost:3000", true),
        ("http://127.0.0.1:3000", true),
        ("http://100.64.0.7:3000", true),
        ("https://chat.example.org", false),
        ("https://chat.example.com:8443", false),
        ("https://chat.example.net", false),
        ("https://chat.example.com/", false),
        ("", false),
    ] {
        let mut sock = Sock::connect(&server.url).await;
        let reply = sock.hello_at(&home.slug, address).await;
        let Body::Challenge(c) = reply else {
            assert!(!signed, "{address}: {reply:?}");
            refused(&reply, E::Forbidden);
            continue;
        };
        assert!(signed, "{address}");
        let parts = |at: &'static str| {
            let tls = [0; 32];
            // The app of this test names only its newest version.
            let spoke = Versions::said(0, PROTOCOL_VERSION);
            let versions = Versions::signed(spoke, VERSIONS);
            [
                &sock.client_nonce[..],
                &c.server_nonce,
                &c.org_id,
                &tls,
                &versions,
                at.as_bytes(),
            ]
            .concat()
        };
        let holds = |signature: &[u8], at: &'static str| {
            let whole = parts(at);
            sign::verify(&c.server_key, context::SERVER_HELLO, &[&whole], signature)
        };
        assert!(holds(&c.signature, address), "{address}");
        assert!(!holds(&c.signature, "https://chat.example.org"));
        for (half, at) in HALVES {
            let mut broken = c.signature.clone();
            flip(&mut broken, at);
            assert!(!holds(&broken, address), "{half}");
        }
    }
}

/// The last list of recoveries pushed that `wanted` takes.
async fn warnings(
    sock: &mut Sock,
    wanted: impl Fn(&[protocol::RecoveryWarning]) -> bool,
) -> Vec<protocol::RecoveryWarning> {
    sock.push(|body| match body {
        Body::RecoveryWarnings(list) if wanted(&list.warnings) => Some(list.warnings.clone()),
        _ => None,
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recovery_kit_proves_its_account_to_this_server_org_and_connection_only() {
    let server = Server::start().await;
    let other_server = Server::start().await;
    let home = server.org("home").await;
    let work = server.org("work").await;
    let elsewhere = other_server.org("home").await;
    let ann = server.join(&home, &home.code, "ann").await;
    let devices = server.count("devices").await;
    // The rows below fail on purpose, more often than the org lets one address.
    server
        .set(
            &home,
            &[(keys::SECURITY_FAILED_SIGN_INS_PER_HOUR, Value::Number(1000))],
        )
        .await;

    // Proofs made for another connection: an earlier one here, another org, another server.
    let mut made = Vec::new();
    for (server, org) in [
        (&server, &home),
        (&server, &work),
        (&other_server, &elsewhere),
    ] {
        let sock = Sock::open(server, org).await;
        made.push(sock.recovery(&ann.keys.sibling(), false));
    }

    type Spoil = fn(&mut protocol::Recover, &Sock, &Keys);
    let rows: [(&str, ErrorCode, Spoil); 12] = [
        ("Ed25519 half of the proof", E::BadSignature, |r, _, _| {
            flip(&mut r.proof, 0)
        }),
        ("ML-DSA half of the proof", E::BadSignature, |r, _, _| {
            flip(&mut r.proof, sign::CLASSICAL_SIGNATURE)
        }),
        ("no proof", E::BadSignature, |r, _, _| {
            r.proof = Default::default()
        }),
        ("the cert as the proof", E::BadSignature, |r, _, _| {
            r.proof = r.device.as_ref().unwrap().cert.clone()
        }),
        (
            "another account's proof",
            E::BadSignature,
            |r, sock, keys| {
                let thief = Keys {
                    account: key(),
                    device: keys.device.clone(),
                };
                r.proof = sock.recovery(&thief, false).proof;
            },
        ),
        (
            "signing the others out, which wasn't signed",
            E::BadSignature,
            |r, _, _| r.replace_devices = true,
        ),
        ("the device's signature", E::BadSignature, |r, _, _| {
            flip(&mut r.signature, 0)
        }),
        ("the device's cert", E::BadSignature, |r, _, _| {
            flip(&mut r.device.as_mut().unwrap().cert, 0)
        }),
        ("another device's id", E::BadSignature, |r, _, _| {
            r.device.as_mut().unwrap().device_id = vec![9; 32].into()
        }),
        ("no device", E::BadRequest, |r, _, _| r.device = None),
        ("a short device id", E::BadRequest, |r, _, _| {
            r.device.as_mut().unwrap().device_id = vec![9; 8].into()
        }),
        ("a name that is none", E::BadRequest, |r, _, _| {
            r.device_name = " ".into()
        }),
    ];
    for (name, expected, spoil) in rows {
        let keys = ann.keys.sibling();
        let mut sock = Sock::open(&server, &home).await;
        let mut request = sock.recovery(&keys, false);
        spoil(&mut request, &sock, &keys);
        let reply = sock.call(Ask::Recover(request)).await;
        assert_eq!(code(&reply), Some(expected), "{name}: {reply:?}");
    }
    for (name, request) in ["replayed", "for another org", "for another server"]
        .into_iter()
        .zip(made)
    {
        let mut sock = Sock::open(&server, &home).await;
        let reply = sock.call(Ask::Recover(request)).await;
        assert_eq!(code(&reply), Some(E::BadSignature), "{name}: {reply:?}");
    }
    // A sound proof of an account this org doesn't have.
    let mut sock = Sock::open(&server, &home).await;
    refused(&sock.recover(&Keys::new(), false).await, E::Unauthenticated);
    let mut sock = Sock::open(&server, &work).await;
    refused(
        &sock.recover(&ann.keys.sibling(), false).await,
        E::Unauthenticated,
    );
    // Not before the greeting.
    let mut bare = Sock::connect(&server.url).await;
    refused(
        &bare.call(Ask::Recover(Default::default())).await,
        E::Unauthenticated,
    );
    assert_eq!(server.count("devices").await, devices, "nothing was added");

    // And the sound one, once: its socket is signed in, and the same words open nothing on another one.
    let keys = ann.keys.sibling();
    let mut sock = Sock::open(&server, &home).await;
    let request = sock.recovery(&keys, false);
    let reply = done(sock.call(Ask::Recover(request.clone())).await);
    refused(
        &sock.call(Ask::Recover(request.clone())).await,
        E::BadRequest,
    );
    let mut again = Sock::open(&server, &home).await;
    refused(&again.call(Ask::Recover(request)).await, E::BadSignature);
    assert_eq!(User::of(sock, keys, reply).id, ann.id);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recovery_kit_opens_nothing_for_someone_shut_out() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner, mut bob] = server.people(&home, ["olga", "bob"]).await;
    let recover = async |refusal: Option<ErrorCode>| {
        let mut sock = Sock::open(&server, &home).await;
        let reply = sock.recover(&bob.keys.sibling(), false).await;
        assert_eq!(code(&reply), refusal, "{reply:?}");
    };
    done(owner.moderate(&bob.id, ModerationAction::Suspend).await);
    bob.sock.closed().await;
    // Using the kit again changes nothing about it.
    for _ in 0..3 {
        recover(Some(E::Forbidden)).await;
    }
    done(owner.moderate(&bob.id, ModerationAction::Restore).await);
    recover(None).await;
    done(owner.moderate(&bob.id, ModerationAction::Kick).await);
    recover(Some(E::Unauthenticated)).await;
    done(owner.moderate(&bob.id, ModerationAction::Ban).await);
    recover(Some(E::Forbidden)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recovery_is_told_to_the_other_devices_and_noted() {
    let server = Server::start().await;
    let home = server.org("home").await;
    server
        .set(&home, &[(keys::RETENTION_AUDIT_LOG, Value::Flag(true))])
        .await;
    let mut ann = server.join(&home, &home.code, "ann").await;

    // Used twice: each device that was there before hears of each one after it, and no device of itself.
    let mut first = Sock::open(&server, &home).await;
    let first_keys = ann.keys.sibling();
    done(first.recover(&first_keys, false).await);
    let told = warnings(&mut ann.sock, |w| w.len() == 1).await;
    assert_eq!(told[0].device_id, first_keys.id());
    assert_eq!(
        (told[0].device_name.as_str(), told[0].pending),
        ("Recovered", false)
    );
    let mut second = Sock::open(&server, &home).await;
    done(second.recover(&ann.keys.sibling(), false).await);
    warnings(&mut ann.sock, |w| w.len() == 2).await;
    assert_eq!(warnings(&mut first, |w| w.len() == 1).await.len(), 1);
    assert_eq!(server.count("devices").await, 3);

    // A device that was away hears it when it comes back.
    let mut back = Sock::open(&server, &home).await;
    done(back.authenticate(&ann.keys).await);
    warnings(&mut back, |w| w.len() == 2).await;

    // Removing a recovered device ends its warning.
    done(ann.call(revoke_device(&first_keys)).await);
    warnings(&mut ann.sock, |w| w.len() == 1).await;

    let noted: i64 = server
        .app
        .db
        .read(|c| {
            let sql = "SELECT count(*) FROM audit_log WHERE who = 'ann' AND what = 'signed in with a recovery kit'";
            Ok(c.query_row(sql, [], |row| row.get(0))?)
        })
        .await
        .unwrap();
    assert_eq!(noted, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recovery_can_sign_every_other_device_out_within_the_device_limit() {
    let server = Server::start().await;
    let home = server.org("home").await;
    server
        .set(
            &home,
            &[(keys::SECURITY_DEVICES_PER_MEMBER, Value::Number(1))],
        )
        .await;
    let mut ann = server.join(&home, &home.code, "ann").await;
    let mut sock = Sock::open(&server, &home).await;
    let reply = sock.recover(&ann.keys.sibling(), false).await;
    refused(&reply, E::Policy);
    let new = ann.keys.sibling();
    done(sock.recover(&new, true).await);

    // Both ways a removed device finds out say what happened and what to do, at once and ever after.
    let says = |body: &Body| match body {
        Body::Error(error) if error.code() == E::Recovery => Some(error.message.clone()),
        _ => None,
    };
    let told = ann.sock.push(says).await;
    assert_eq!(
        told,
        "Someone signed in as you with your recovery kit and signed this device out. If that wasn't you, ask an admin \
         of home to suspend your account now."
    );
    ann.sock.closed().await;
    for _ in 0..2 {
        let mut back = Sock::open(&server, &home).await;
        refused(&back.resume(&ann.token).await, E::Unauthenticated);
        let reply = back.authenticate(&ann.keys).await;
        assert_eq!(says(&reply), Some(told.clone()), "{reply:?}");
    }
    // A device its owner removed is only told it is out.
    let mut again = Sock::open(&server, &home).await;
    done(again.authenticate(&new).await);
    done(again.call(revoke_device(&new)).await);
    again.closed().await;
    let mut back = Sock::open(&server, &home).await;
    refused(&back.authenticate(&new).await, E::Unauthenticated);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recovery_waits_for_an_admin_where_new_devices_do() {
    let server = Server::start().await;
    let home = server.org("home").await;
    let [mut owner, mut bob] = server.people(&home, ["olga", "bob"]).await;
    server
        .set(
            &home,
            &[
                (keys::SECURITY_DEVICE_APPROVAL, Value::Flag(true)),
                (keys::SECURITY_DEVICES_PER_MEMBER, Value::Number(1)),
            ],
        )
        .await;
    let new = bob.keys.sibling();
    let mut sock = Sock::open(&server, &home).await;
    let reply = sock.recover(&new, true).await;
    assert!(matches!(reply, Body::JoinPending(_)), "{reply:?}");
    // Until an admin decides, nothing is signed out, and the owner of the account hears of it.
    let told = warnings(&mut bob.sock, |w| w.len() == 1).await;
    assert!(told[0].pending);
    done(bob.call(list_devices()).await);
    let request = owner
        .sock
        .push(|body| match body {
            Body::JoinRequests(list) => list.requests.first().cloned(),
            _ => None,
        })
        .await;
    assert!(request.recovery);
    assert_eq!(request.username, "bob");
    done(
        owner
            .call(Ask::AnswerJoinRequest(protocol::AnswerJoinRequest {
                request_id: request.request_id,
                accept: true,
            }))
            .await,
    );
    bob.sock
        .push(|body| (code(body) == Some(E::Recovery)).then_some(()))
        .await;
    let accepted = sock
        .push(|body| match body {
            Body::JoinDecided(decided) => Some(decided.accepted),
            _ => None,
        })
        .await;
    assert!(accepted);
    done(sock.authenticate(&new).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recovery_is_limited_by_address_and_by_account_once_proven() {
    let server = Server::with(Rates {
        recover_account: per_hour(1),
        ..open_rates()
    })
    .await;
    let home = server.org("home").await;
    let [ann, bob] = server.people(&home, ["ann", "bob"]).await;
    // Anyone in the org knows ann's public key: without her private one, it can't use up her tries.
    for _ in 0..3 {
        let mut sock = Sock::open(&server, &home).await;
        let mut request = sock.recovery(&ann.keys.sibling(), false);
        flip(&mut request.proof, 0);
        refused(&sock.call(Ask::Recover(request)).await, E::BadSignature);
    }
    for (keys, refusal) in [
        (&ann.keys, None),
        (&ann.keys, Some(E::RateLimited)),
        (&bob.keys, None),
    ] {
        let mut sock = Sock::open(&server, &home).await;
        let reply = sock.recover(&keys.sibling(), false).await;
        assert_eq!(code(&reply), refusal, "{reply:?}");
    }

    let server = Server::with(Rates {
        recover: per_hour(1),
        ..open_rates()
    })
    .await;
    let home = server.org("home").await;
    for refusal in [E::Unauthenticated, E::RateLimited] {
        let mut sock = Sock::open(&server, &home).await;
        refused(&sock.recover(&Keys::new(), false).await, refusal);
    }
}
