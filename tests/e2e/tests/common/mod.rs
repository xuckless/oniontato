//! A server with its admin API, and people with real clients. Everything waits on conditions, never on time.
// Each test binary uses its own part of this.
#![allow(dead_code)]

pub mod meddler;

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use futures::StreamExt as _;
use oniontato_admin_api::{
    Ack, ApiError, BackupKey, BackupRow, CONTENT_TYPE, CreatedInvite, CreatedOrg, NewInvite,
    NewOrg, prost::Message as Proto,
};
use oniontato_client_core::{
    AccountId, Action, AppState, Client, ClientConfig, Id,
    action::OrgAction,
    state::{
        Account, Body, Connection, Conversation, ConversationKind, Delivery, KitStatus, KitStep,
        Link, Membership, Message, Secret, Transfer,
    },
};
use oniontato_policy::Value as Setting;
use oniontato_protocol::{InviteLink, VERSIONS, Versions};
use oniontato_server::backup::{self, Occupied};
use oniontato_server::{
    App, Db, admin,
    config::Config,
    db::STEPS,
    helper::Programs,
    limits::{Limits, Rates},
    reach, router,
};
use oniontato_tunnel::Options;
use reqwest::Method;
use tempfile::TempDir;
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;

/// Only a failure waits this long. A hosted test machine is several times slower than a desk, one with Windows most of
/// all. Elsewhere it stays short: a wait that the apps themselves cause shows up here.
pub const PATIENCE: Duration = Duration::from_secs(if cfg!(windows) { 90 } else { 30 });
const INVITE: &str = "oniontato://join/";

/// What a release of the server would bring: its schema and the protocol versions it speaks.
#[derive(Clone, Copy)]
pub struct Release {
    pub steps: &'static [(i64, &'static str)],
    pub versions: Versions,
}

impl Default for Release {
    fn default() -> Self {
        Self {
            steps: &STEPS,
            versions: VERSIONS,
        }
    }
}

pub struct Server {
    pub release: Release,
    pub app: Arc<App>,
    pub dir: TempDir,
    /// Its own, so that a crash ends everything it does.
    runtime: Option<Runtime>,
    /// Ends when the server has stopped by itself.
    serving: JoinHandle<()>,
    options: Options,
    /// What the server may run as a tunnel, in place of the pinned programs.
    programs: Option<Programs>,
    http: reqwest::Client,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.crash();
    }
}

impl Server {
    pub async fn start() -> Self {
        Self::start_with(|_, _| {}, Options::default()).await
    }

    /// A server whose configuration `configure` may change (it gets the data folder), dialling its relay as `options`
    /// say.
    pub async fn start_with(configure: impl FnOnce(&mut Config, &Path), options: Options) -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self::open(dir, free_port(), configure, options, Rates::default(), None).await
    }

    /// A server that may run `programs` as its tunnels, over a data folder that may hold one already.
    pub async fn start_running(
        dir: TempDir,
        port: u16,
        configure: impl FnOnce(&mut Config, &Path),
        programs: Programs,
    ) -> Self {
        let options = Options::default();
        Self::open(
            dir,
            port,
            configure,
            options,
            Rates::default(),
            Some(programs),
        )
        .await
    }

    /// A server with its own rate limits.
    pub async fn start_limited(rates: Rates) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let options = Options::default();
        Self::open(dir, free_port(), |_, _| {}, options, rates, None).await
    }

    /// A server over a data folder that may hold one already.
    pub async fn start_in(
        dir: TempDir,
        port: u16,
        configure: impl FnOnce(&mut Config, &Path),
        options: Options,
    ) -> Self {
        Self::open(dir, port, configure, options, Rates::default(), None).await
    }

    async fn open(
        dir: TempDir,
        port: u16,
        configure: impl FnOnce(&mut Config, &Path),
        options: Options,
        rates: Rates,
        programs: Option<Programs>,
    ) -> Self {
        // `RUST_LOG=warn` shows what both sides say; a second start keeps the first logger.
        let _ = env_logger::builder().is_test(true).try_init();
        let mut config = Config::default();
        config.0.listen = format!("127.0.0.1:{port}");
        config.0.data_dir = dir.path().to_string_lossy().into_owned();
        config.0.max_orgs = 4;
        configure(&mut config, dir.path());
        let release = Release::default();
        let run = Self::run(
            config,
            dir.path(),
            rates,
            options.clone(),
            programs.clone(),
            release,
        );
        let (app, runtime, serving) = run.await;
        let server = Self {
            release,
            app,
            dir,
            runtime: Some(runtime),
            serving,
            options,
            programs,
            http: {
                // As the programs do before they build one.
                let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
                reqwest::Client::new()
            },
        };
        server.answers().await;
        server
    }

    async fn run(
        config: Config,
        dir: &Path,
        rates: Rates,
        options: Options,
        programs: Option<Programs>,
        release: Release,
    ) -> (Arc<App>, Runtime, JoinHandle<()>) {
        let runtime = Runtime::new().unwrap();
        let dir = dir.to_owned();
        let app = runtime
            .spawn(async move {
                let db = Db::open_with(&dir.join("oniontato.db"), release.steps).unwrap();
                let mut app = App::new(config, db, dir.join("blobs"), Limits::new(rates))
                    .await
                    .unwrap();
                Arc::get_mut(&mut app).unwrap().versions = release.versions;
                app
            })
            .await
            .unwrap();
        if let Some(programs) = programs {
            app.tunnels.programs.set(programs).unwrap();
        }
        let serving = app.clone();
        let task = runtime.spawn(async move {
            // The port may still be held by the one before.
            while reach::serve_with(serving.clone(), router(serving.clone()), options.clone())
                .await
                .is_err()
            {
                tokio::task::yield_now().await;
            }
        });
        (app, runtime, task)
    }

    async fn answers(&self) {
        let url = self.url("status");
        let mut failed = None;
        let answered = tokio::time::timeout(PATIENCE, async {
            while let Err(error) = self.http.get(&url).send().await {
                failed = Some(error);
                tokio::task::yield_now().await;
            }
        })
        .await;
        assert!(answered.is_ok(), "the server answers at {url}: {failed:?}");
    }

    /// Stops at once, as when the power fails.
    pub fn crash(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
        self.app.db.let_go();
    }

    /// Starts again on the same data folder and port.
    pub async fn restart(&mut self) {
        self.restart_as(|_| {}).await;
    }

    /// Starts again on the same data folder, with what `configure` changes.
    pub async fn restart_as(&mut self, configure: impl FnOnce(&mut Config)) {
        self.crash();
        let mut config = Config(self.app.cfg.0.clone());
        configure(&mut config);
        let rates = self.app.limits.rates;
        let (options, programs) = (self.options.clone(), self.programs.clone());
        let run = Self::run(
            config,
            self.dir.path(),
            rates,
            options,
            programs,
            self.release,
        );
        let (app, runtime, serving) = run.await;
        (self.app, self.runtime, self.serving) = (app, Some(runtime), serving);
        self.answers().await;
    }

    /// Stops as the program does when asked to: what is under way is finished first, then everything goes.
    pub async fn end(&mut self) {
        self.app.stopping.send_replace(true);
        tokio::time::timeout(PATIENCE, &mut self.serving)
            .await
            .expect("the server stops")
            .unwrap();
        self.crash();
    }

    /// Ends the server and waits for its port to close.
    pub async fn stop(&mut self) {
        self.crash();
        let listen = self.local();
        tokio::time::timeout(PATIENCE, async {
            while tokio::net::TcpStream::connect(&listen).await.is_ok() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the port closes");
        // Its database is free to be replaced, as when its process has ended.
        let mut databases = held(self.dir.path());
        databases.retain(|name| name.contains(".db"));
        assert!(databases.is_empty(), "still held: {databases:?}");
    }

    /// Where this computer reaches the server: one that listens to all is not dialled as `0.0.0.0`, which Windows
    /// refuses.
    fn local(&self) -> String {
        local(&self.app.cfg.listen)
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}/admin/api/{path}", self.local())
    }

    /// One admin request, as the dashboard makes it.
    pub async fn admin<T: Proto + Default>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: impl Proto,
    ) -> T {
        let answer = self.try_admin(method, path, body).await;
        answer.unwrap_or_else(|(status, error)| panic!("{path}: {status} {}", error.message))
    }

    /// One admin request that may be refused: then the status and why.
    pub async fn try_admin<T: Proto + Default>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: impl Proto,
    ) -> Result<T, (u16, ApiError)> {
        let listen = &self.app.cfg.listen;
        admin_at(&self.http, listen, self.dir.path(), method, path, body).await
    }

    /// Makes an org and returns its owner's invite.
    pub async fn org(&self, slug: &str) -> String {
        let new = NewOrg {
            slug: slug.into(),
            name: slug.into(),
            description: String::new(),
        };
        let made: CreatedOrg = self.admin(reqwest::Method::POST, "orgs", new).await;
        made.owner_invite.unwrap().link
    }

    pub async fn invite(&self, slug: &str) -> String {
        let path = format!("orgs/{slug}/invites");
        let made: CreatedInvite = self
            .admin(reqwest::Method::POST, &path, NewInvite::default())
            .await;
        made.link
    }
}

fn local(listen: &str) -> String {
    listen.replace("0.0.0.0", "127.0.0.1")
}

/// One admin request to the server listening at `listen` over the data folder `dir`.
pub async fn admin_at<T: Proto + Default>(
    http: &reqwest::Client,
    listen: &str,
    dir: &Path,
    method: reqwest::Method,
    path: &str,
    body: impl Proto,
) -> Result<T, (u16, ApiError)> {
    let listen = local(listen);
    let answer = http
        .request(method, format!("http://{listen}/admin/api/{path}"))
        .bearer_auth(admin::token(dir).unwrap())
        .header(reqwest::header::CONTENT_TYPE, CONTENT_TYPE)
        .body(body.encode_to_vec())
        .send()
        .await
        .unwrap();
    let status = answer.status();
    let bytes = answer.bytes().await.unwrap();
    match status.is_success() {
        true => Ok(T::decode(bytes).unwrap()),
        false => Err((status.as_u16(), ApiError::decode(bytes).unwrap())),
    }
}

/// The same invite, leading to `address` and nowhere else.
pub fn readdressed(link: &str, address: &str) -> String {
    let mut invite = read_invite(link);
    invite.addresses = vec![address.to_owned()];
    format!("{INVITE}{}", URL_SAFE_NO_PAD.encode(invite.encode_to_vec()))
}

/// This computer's address on its network. Nothing is sent to find it; the address asked for is reserved for
/// documentation.
pub fn lan() -> std::net::IpAddr {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    socket
        .connect("192.0.2.1:9")
        .expect("a network besides loopback");
    socket.local_addr().unwrap().ip()
}

/// The same invite, read.
pub fn read_invite(link: &str) -> InviteLink {
    let code = link.strip_prefix(INVITE).unwrap();
    InviteLink::decode(URL_SAFE_NO_PAD.decode(code).unwrap().as_slice()).unwrap()
}

/// A port nobody listens on, to be bound a little later. Tests run as many processes at once, so each port is
/// reserved by holding a second one for as long as the process lives. Both are below those the system hands out by
/// itself (from 32768), which any connection could take in between.
pub fn free_port() -> u16 {
    const PORTS: u16 = 10_000;
    static NEXT: AtomicU32 = AtomicU32::new(0);
    loop {
        // Where to start looking differs from process to process, so that few are tried twice.
        let at = std::process::id() * 16 + NEXT.fetch_add(1, Ordering::Relaxed);
        let port = PORTS + u16::try_from(at % u32::from(PORTS)).unwrap();
        let Ok(reserved) = std::net::TcpListener::bind(("127.0.0.1", port + PORTS)) else {
            continue;
        };
        let tcp = std::net::TcpListener::bind(("127.0.0.1", port));
        if tcp.is_ok() && std::net::UdpSocket::bind(("127.0.0.1", port)).is_ok() {
            std::mem::forget(reserved);
            return port;
        }
    }
}

/// What this process holds open under `dir`; a deleted file's name ends in " (deleted)". Windows neither deletes nor
/// replaces what is held. Only Linux can tell; elsewhere the list is empty.
fn held(dir: &Path) -> Vec<String> {
    std::fs::read_dir("/proc/self/fd")
        .into_iter()
        .flatten()
        .filter_map(|fd| std::fs::read_link(fd.ok()?.path()).ok())
        .filter_map(|held| held.strip_prefix(dir).ok()?.to_str().map(str::to_owned))
        .collect()
}

/// What would have stayed on a Windows disk: deleted under `dir`, and still held.
pub fn deleted_but_held(dir: &Path) -> Vec<String> {
    let mut held = held(dir);
    held.retain(|name| name.ends_with(" (deleted)"));
    held
}

/// A client's engine over this folder, as a restart finds it.
pub struct Person {
    pub client: Client,
    pub dir: TempDir,
    /// Where the stand-in of a stopped app lives. Its engine writes there, so the folder lasts as long as it does.
    pub away: Option<TempDir>,
    pub name: &'static str,
}

impl Person {
    /// Where the client keeps its databases and downloads.
    pub fn dir(&self) -> &Path {
        self.dir.path()
    }

    pub fn new(name: &'static str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self {
            client: Self::client(dir.path()),
            dir,
            away: None,
            name,
        }
    }

    /// Quits the app; until [`Person::start`] another one runs in its place, on an empty folder.
    pub fn stop(&mut self) {
        let empty = tempfile::tempdir().unwrap();
        self.client = Self::client(empty.path());
        self.away = Some(empty);
    }

    /// [`Person::stop`] without a word to the server, as when the app crashes.
    pub fn vanish(&mut self) {
        let empty = tempfile::tempdir().unwrap();
        std::mem::replace(&mut self.client, Self::client(empty.path())).vanish();
        self.away = Some(empty);
    }

    /// Opens the app again on the same folder.
    pub fn start(&mut self) {
        self.stop();
        self.client = Self::client(self.dir.path());
    }

    pub fn client(dir: &Path) -> Client {
        Client::start(ClientConfig {
            data_dir: dir.to_owned(),
            storage_key: [7; 32],
            device_name: "Test".into(),
        })
    }

    /// From the next start, this device believes it to be `ahead_ms` later than it is.
    pub fn set_clock(&self, ahead_ms: i64) {
        oniontato_client_core::set_test_clock(self.dir.path(), ahead_ms);
    }

    /// Ends this app and starts it again on the same data.
    pub async fn restart(&mut self) {
        // The old engine lets go of the data before the new one reads it: two at once would lose what one of them takes.
        self.start();
    }

    /// Waits until `find` finds something in the state.
    pub async fn until<T>(&self, what: &str, find: impl Fn(&AppState) -> Option<T>) -> T {
        let mut changes = self.client.changes();
        let found = tokio::time::timeout(PATIENCE, async {
            loop {
                if let Some(found) = find(&self.client.state()) {
                    return found;
                }
                changes.next().await.expect("the client runs");
            }
        });
        let Ok(found) = found.await else {
            let state = self.client.state();
            panic!(
                "{} waited for: {what}\n{:?}\n{:?}\n{:?}\n{:?}",
                self.name, state.join, state.notices, state.call, state.accounts
            );
        };
        found
    }

    /// Joins by an invite link; returns once online.
    pub async fn join(&self, link: String) -> AccountId {
        let known: Vec<AccountId> = self.client.state().accounts.iter().map(|a| a.id).collect();
        self.client.send(Action::Join {
            link,
            username: self.name.into(),
            display_name: self.name.into(),
            rules: String::new(),
            session_only: false,
        });
        self.until("joining", |s| {
            s.accounts
                .iter()
                .find(|a| !known.contains(&a.id) && a.connection == Connection::Online)
                .map(|a| a.id)
        })
        .await
    }

    pub fn act(&self, account: AccountId, action: OrgAction) {
        self.client.send(Action::Org(account, action));
    }

    pub async fn member(&self, account: AccountId, username: &str) -> Id {
        self.until(&format!("the member {username}"), |s| {
            in_account(s, account)?
                .members
                .values()
                .find(|m| m.username == username)
                .map(|m| m.id)
        })
        .await
    }

    pub async fn conversation(
        &self,
        account: AccountId,
        what: &str,
        is: impl Fn(&Conversation) -> bool,
    ) -> Id {
        self.until(what, |s| {
            in_account(s, account)?
                .conversations
                .iter()
                .find(|c| is(c))
                .map(|c| c.id)
        })
        .await
    }

    pub fn say(&self, account: AccountId, conversation: Id, text: &str) {
        self.act(
            account,
            OrgAction::Send {
                conversation,
                text: text.into(),
                reply_to: None,
                files: Vec::new(),
            },
        );
    }

    /// Opens the conversation and waits for a message with this text.
    pub async fn reads(&self, account: AccountId, conversation: Id, text: &str) -> Message {
        self.conversation(account, "the conversation", |c| c.id == conversation)
            .await;
        self.act(
            account,
            OrgAction::Open(oniontato_client_core::state::OrgPage::Conversation(
                conversation,
            )),
        );
        self.until(&format!("the message {text:?}"), |s| {
            let timeline = in_account(s, account)?.timelines.get(&conversation)?;
            timeline
                .messages
                .iter()
                .find(|m| matches!(&m.body, Body::Text { text: t, .. } if t == text))
                .cloned()
        })
        .await
    }
}

/// Links `new`'s device to the account `from` holds, and returns the account there.
pub async fn link(new: &Person, from: &Person, account: AccountId, invite: String) -> AccountId {
    new.client.send(Action::StartLink {
        invite,
        session_only: false,
    });
    let code = new
        .until("the link code", |s| match &s.link {
            Link::Showing { code, .. } => Some(code.clone()),
            _ => None,
        })
        .await;
    from.client.send(Action::ReadLinkCode { account, code });
    from.until("the question", |s| {
        matches!(s.link, Link::Confirm { .. }).then_some(())
    })
    .await;
    from.client.send(Action::ApproveLink);
    new.until("the second device", |s| s.accounts.first().map(|a| a.id))
        .await
}

/// Someone in one org, with what tests do most.
pub struct Seat {
    pub person: Person,
    pub account: AccountId,
}

impl Seat {
    pub async fn new(name: &'static str, link: String) -> Self {
        let person = Person::new(name);
        let account = person.join(link).await;
        Self { person, account }
    }

    /// The first is the org's owner; everyone knows everyone when this returns.
    pub async fn org<const N: usize>(server: &Server, names: [&'static str; N]) -> [Self; N] {
        let owner = server.org("home").await;
        Self::org_from(server, owner, names).await
    }

    /// [`Seat::org`] for an org already made, with its owner's invite.
    pub async fn org_from<const N: usize>(
        server: &Server,
        mut link: String,
        names: [&'static str; N],
    ) -> [Self; N] {
        let mut seats = Vec::new();
        for name in names {
            seats.push(Self::new(name, link).await);
            link = server.invite("home").await;
        }
        for seat in &seats {
            for name in names {
                seat.id(name).await;
            }
        }
        seats.try_into().ok().unwrap()
    }

    pub fn act(&self, action: OrgAction) {
        self.person.act(self.account, action);
    }

    pub async fn id(&self, name: &str) -> Id {
        self.person.member(self.account, name).await
    }

    /// Waits until `find` finds something in the account.
    pub async fn sees<T>(&self, what: &str, find: impl Fn(&Account) -> Option<T>) -> T {
        self.person
            .until(what, |s| find(in_account(s, self.account)?))
            .await
    }

    /// Waits for a notice with these words, and dismisses it.
    pub async fn told(&self, words: &str) {
        let id = self
            .person
            .until(&format!("the notice {words:?}"), |s| {
                let notice = s.notices.iter().find(|n| n.text.contains(words));
                notice.map(|n| n.id)
            })
            .await;
        self.person.client.send(Action::DismissNotice(id));
        self.person
            .until("the notice to go", |s| {
                s.notices.iter().all(|n| n.id != id).then_some(())
            })
            .await;
    }

    /// Changes the org's settings, as an admin, and waits until they are in force here.
    pub async fn set(&self, settings: &[(&str, Setting)]) {
        let changes: Vec<_> = settings
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect();
        self.act(OrgAction::ChangePolicy(changes));
        self.has(settings).await;
    }

    pub async fn has(&self, settings: &[(&str, Setting)]) {
        self.sees("the settings", |a| {
            settings
                .iter()
                .all(|(key, value)| a.policy.get(key).as_ref() == Some(value))
                .then_some(())
        })
        .await;
    }

    /// Opens a conversation this account may read, and returns when it can send there.
    pub async fn enters(&self, conversation: Id) {
        self.sees("the keys", |a| {
            let c = a.conversations.iter().find(|c| c.id == conversation)?;
            (c.membership == Membership::Joined).then_some(())
        })
        .await;
        self.act(OrgAction::Open(
            oniontato_client_core::state::OrgPage::Conversation(conversation),
        ));
        self.sees("the timeline", |a| a.timelines.get(&conversation).map(drop))
            .await;
    }

    pub async fn direct(&self, name: &str) -> Id {
        let other = self.id(name).await;
        self.act(OrgAction::OpenDirect(other));
        let direct = self
            .sees("the direct chat", |a| {
                let direct = |c: &&Conversation| {
                    c.kind == ConversationKind::Direct && c.members.contains(&other)
                };
                a.conversations.iter().find(direct).map(|c| c.id)
            })
            .await;
        self.enters(direct).await;
        direct
    }

    /// Makes a group (`readable` is None) or a channel, with these members.
    pub async fn makes(&self, name: &str, readable: Option<bool>, members: &[&str]) -> Id {
        let mut ids = Vec::new();
        for member in members {
            ids.push(self.id(member).await);
        }
        self.act(OrgAction::CreateConversation {
            kind: match readable {
                None => ConversationKind::Group,
                Some(_) => ConversationKind::Channel,
            },
            name: name.into(),
            topic: String::new(),
            private: false,
            announcement: false,
            server_readable: readable == Some(true),
            members: ids,
        });
        let made = self.named(name).await;
        self.enters(made).await;
        made
    }

    pub async fn named(&self, title: &str) -> Id {
        self.sees(&format!("the conversation {title}"), |a| {
            a.conversations
                .iter()
                .find(|c| c.title == title)
                .map(|c| c.id)
        })
        .await
    }

    /// Waits for a message in an open timeline.
    pub async fn finds(
        &self,
        conversation: Id,
        what: &str,
        is: impl Fn(&Message) -> bool,
    ) -> Message {
        self.sees(what, |a| {
            let timeline = a.timelines.get(&conversation)?;
            timeline.messages.iter().find(|m| is(m)).cloned()
        })
        .await
    }

    pub async fn reads(&self, conversation: Id, text: &str) -> Message {
        self.finds(conversation, &format!("the message {text:?}"), |m| {
            said(m) == Some(text)
        })
        .await
    }

    /// Says something and waits until the server took it or refused.
    pub async fn says(&self, conversation: Id, text: &str) -> Message {
        self.person.say(self.account, conversation, text);
        self.finds(conversation, &format!("an answer to {text:?}"), |m| {
            said(m) == Some(text) && m.delivery != Delivery::Sending
        })
        .await
    }

    /// The texts of an open timeline, oldest first; None for what can't be read or was deleted. Without the notes a
    /// device made itself.
    pub fn timeline(&self, conversation: Id) -> Vec<Option<String>> {
        let state = self.person.client.state();
        let account = in_account(&state, self.account).unwrap();
        let messages = &account.timelines[&conversation].messages;
        messages
            .iter()
            .filter(|m| !matches!(m.body, Body::Note(_)))
            .map(|m| said(m).map(str::to_owned))
            .collect()
    }
}

pub fn said(message: &Message) -> Option<&str> {
    match &message.body {
        Body::Text { text, .. } => Some(text),
        _ => None,
    }
}

pub fn in_account(state: &AppState, account: AccountId) -> Option<&Account> {
    state
        .accounts
        .iter()
        .find(|a| a.id == account)
        .map(|a| &**a)
}

/// Makes a kit, types the asked groups back and saves it. Returns the code.
pub async fn make_kit(who: &Person, path: &Path) -> Secret {
    who.client.send(Action::MakeKit);
    let (code, ask) = who
        .until("the code", |s| match &s.kit_step {
            KitStep::Showing { code, ask } => Some((code.clone(), *ask)),
            _ => None,
        })
        .await;
    let groups: Vec<&str> = code.expose().split('-').collect();
    who.client.send(Action::SaveKit {
        typed: ask.map(|at| Secret::from(groups[at])),
        path: path.to_owned(),
    });
    who.until("the kit saved", |s| {
        matches!(s.kit, KitStatus::Saved(_)).then_some(())
    })
    .await;
    code
}

/// Opens the kit and brings back what isn't there. Returns the accounts it brought.
pub async fn use_kit(
    who: &Person,
    path: &Path,
    code: &Secret,
    sign_out_others: bool,
) -> Vec<AccountId> {
    who.client.send(Action::OpenKit {
        path: path.to_owned(),
        code: code.clone(),
    });
    who.until("what is in the kit", |s| {
        matches!(s.kit_step, KitStep::Opened { .. }).then_some(())
    })
    .await;
    who.client.send(Action::Restore { sign_out_others });
    who.until("the accounts back", |s| match &s.kit_step {
        KitStep::Restored { accounts } => Some(accounts.clone()),
        _ => None,
    })
    .await
}

pub fn kit_file() -> (TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kit");
    (dir, path)
}

pub async fn back_up(server: &Server) -> (tempfile::TempDir, PathBuf, [u8; 32]) {
    let row: BackupRow = server.admin(Method::POST, "backups", Ack {}).await;
    let key: BackupKey = server.admin(Method::GET, "backup-key", Ack {}).await;
    let held = tempfile::tempdir().unwrap();
    let file = held.path().join(&row.file);
    std::fs::copy(server.dir.path().join("backups").join(&row.file), &file).unwrap();
    (held, file, backup::read_key(&key.key).unwrap())
}

/// The stopped server's computer dies, and the backup is restored into a new, empty folder.
pub fn go_back(server: &Server, backup_file: &Path, key: [u8; 32]) {
    let dir = server.dir.path();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        match path.is_dir() {
            true => std::fs::remove_dir_all(path).unwrap(),
            false => std::fs::remove_file(path).unwrap(),
        }
    }
    backup::restore(backup_file, Some(key), dir, Occupied::Refuse).unwrap();
}

pub fn content(message: &Message) -> Option<(Id, &Transfer)> {
    match &message.body {
        Body::Text { files, .. } => files.first().map(|file| (file.id, &file.transfer)),
        _ => None,
    }
}

/// `from` sends a file in the direct chat with `to`, who downloads it and finds it unchanged.
pub async fn a_file_arrives(
    from: &Seat,
    to: &Seat,
    names: [&'static str; 2],
    text: &str,
    contents: &[u8],
) {
    let [from_name, to_name] = names;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("recipe.txt");
    std::fs::write(&path, contents).unwrap();
    let direct = from.direct(to_name).await;
    from.act(OrgAction::Send {
        conversation: direct,
        text: text.into(),
        reply_to: None,
        files: vec![path],
    });
    assert_eq!(to.direct(from_name).await, direct);
    let message = to.reads(direct, text).await;
    let (file, _) = content(&message).unwrap();
    to.act(OrgAction::Download {
        conversation: direct,
        message: message.key,
        file,
    });
    let kept = to
        .sees("the download", |a| {
            let messages = &a.timelines.get(&direct)?.messages;
            match messages
                .iter()
                .find_map(|m| content(m).filter(|c| c.0 == file))?
                .1
            {
                Transfer::Local(kept) => Some(kept.clone()),
                _ => None,
            }
        })
        .await;
    assert!(std::fs::read(kept).unwrap() == contents, "{text}");
}
