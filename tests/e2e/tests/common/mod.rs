//! A server with its admin API, and people with real clients. Everything waits on conditions, never on time.
// Each test binary uses its own part of this.
#![allow(dead_code)]

use std::{path::Path, sync::Arc, time::Duration};

use futures::StreamExt as _;
use oniontato_client_core::{
    AccountId, Action, AppState, Client, ClientConfig, Id,
    action::OrgAction,
    state::{Account, Body, Connection, Conversation, Message},
};
use oniontato_server::{App, admin, config::Config, reach, router};
use oniontato_tunnel::Options;
use serde_json::{Value, json};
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
        // `RUST_LOG=warn` shows what both sides say; a second start keeps the first logger.
        let _ = env_logger::builder().is_test(true).try_init();
        let dir = tempfile::tempdir().unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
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

    fn url(&self, path: &str) -> String {
        format!("http://{}/admin/api/{path}", self.app.cfg.listen)
    }

    /// One admin request, as the dashboard makes it.
    pub async fn admin(&self, method: reqwest::Method, path: &str, body: Value) -> Value {
        let token = admin::token(self.dir.path()).unwrap();
        let answer = self
            .http
            .request(method, self.url(path))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = answer.status();
        let text = answer.text().await.unwrap();
        assert!(status.is_success(), "{path}: {status} {text}");
        serde_json::from_str(&text).unwrap()
    }

    /// Makes an org and returns its owner's invite.
    pub async fn org(&self, slug: &str) -> String {
        let made = self
            .admin(
                reqwest::Method::POST,
                "orgs",
                json!({"slug": slug, "name": slug, "description": ""}),
            )
            .await;
        made["owner_invite"]["link"].as_str().unwrap().to_owned()
    }

    pub async fn invite(&self, slug: &str) -> String {
        let new = json!({"ttl_hours": null, "uses": null, "role": null});
        let made = self
            .admin(reqwest::Method::POST, &format!("orgs/{slug}/invites"), new)
            .await;
        made["link"].as_str().unwrap().to_owned()
    }
}

/// A client's engine over this folder, as a restart finds it.
pub struct Person {
    pub client: Client,
    pub dir: TempDir,
    pub name: &'static str,
}

impl Person {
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
