//! A server with its admin API, and people with real clients. Everything waits on conditions, never on time.
// Each test binary uses its own part of this.
#![allow(dead_code)]

use std::{path::Path, sync::Arc, time::Duration};

use futures::StreamExt as _;
use oniontato_admin_api::{
    CONTENT_TYPE, CreatedInvite, CreatedOrg, NewInvite, NewOrg, prost::Message as Proto,
};
use oniontato_client_core::{
    AccountId, Action, AppState, Client, ClientConfig, Id,
    action::OrgAction,
    state::{Account, Body, Connection, Conversation, Message},
};
use oniontato_server::{App, admin, config::Config, reach, router};
use oniontato_tunnel::Options;
use tempfile::TempDir;
use tokio::task::JoinHandle;

pub const PATIENCE: Duration = Duration::from_secs(10);

pub struct Server {
    pub app: Arc<App>,
    pub dir: TempDir,
    task: JoinHandle<()>,
    http: reqwest::Client,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    pub async fn start() -> Self {
        Self::start_with(|_, _| {}, Options::default()).await
    }

    /// A server whose configuration `configure` may change (it gets the data folder), dialling its relay as `options`
    /// say.
    pub async fn start_with(configure: impl FnOnce(&mut Config, &Path), options: Options) -> Self {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        Self::start_in(tempfile::tempdir().unwrap(), port, configure, options).await
    }

    /// A server over a data folder that may hold one already.
    pub async fn start_in(
        dir: TempDir,
        port: u16,
        configure: impl FnOnce(&mut Config, &Path),
        options: Options,
    ) -> Self {
        // `RUST_LOG=warn` shows what both sides say; a second start keeps the first logger.
        let _ = env_logger::builder().is_test(true).try_init();
        let mut config = Config::default();
        config.0.listen = format!("127.0.0.1:{port}");
        config.0.data_dir = dir.path().to_string_lossy().into_owned();
        config.0.max_orgs = 4;
        configure(&mut config, dir.path());
        let app = App::open(config, dir.path()).await.unwrap();
        let serving = app.clone();
        let task = tokio::spawn(async move {
            reach::serve_with(serving.clone(), router(serving), options)
                .await
                .unwrap()
        });
        let server = Self {
            app,
            dir,
            task,
            http: reqwest::Client::new(),
        };
        tokio::time::timeout(PATIENCE, async {
            while server.http.get(server.url("status")).send().await.is_err() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the server answers");
        server
    }

    /// Ends the server: nobody new gets in. Sockets that are open have to be closed by the caller.
    pub async fn stop(&mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
        let listen = self.app.cfg.listen.clone();
        tokio::time::timeout(PATIENCE, async {
            while tokio::net::TcpStream::connect(&listen).await.is_ok() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the port closes");
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}/admin/api/{path}", self.app.cfg.listen)
    }

    /// One admin request, as the dashboard makes it.
    pub async fn admin<T: Proto + Default>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: impl Proto,
    ) -> T {
        let token = admin::token(self.dir.path()).unwrap();
        let answer = self
            .http
            .request(method, self.url(path))
            .bearer_auth(token)
            .header(reqwest::header::CONTENT_TYPE, CONTENT_TYPE)
            .body(body.encode_to_vec())
            .send()
            .await
            .unwrap();
        let status = answer.status();
        let bytes = answer.bytes().await.unwrap();
        assert!(status.is_success(), "{path}: {status}");
        T::decode(bytes).unwrap()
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

/// A client's engine over this folder, as a restart finds it.
pub struct Person {
    pub client: Client,
    pub dir: TempDir,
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
            name,
        }
    }

    pub fn client(dir: &Path) -> Client {
        Client::start(ClientConfig {
            data_dir: dir.to_owned(),
            storage_key: [7; 32],
            device_name: "Test".into(),
        })
    }

    /// Ends this app and starts it again on the same data.
    pub async fn restart(&mut self) {
        let mut old = self.client.changes();
        self.client = Self::client(self.dir.path());
        // The old engine has let go of the data once its changes end.
        tokio::time::timeout(PATIENCE, async { while old.next().await.is_some() {} })
            .await
            .expect("the old client ends");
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

pub fn in_account(state: &AppState, account: AccountId) -> Option<&Account> {
    state
        .accounts
        .iter()
        .find(|a| a.id == account)
        .map(|a| &**a)
}
