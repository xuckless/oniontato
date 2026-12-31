//! The engine on its own thread: one queue in, the reducer, then the effects. Each account has a socket task and a
//! worker that takes its jobs one at a time, so the outbox and the MLS groups see no races.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use futures::{Stream, StreamExt};
use oniontato_crypto::Core;
use oniontato_media::{CallMedia, MediaConfig, MediaEvent};
use oniontato_protocol::{self as protocol, client_frame, server_frame};
use tokio::{
    sync::{mpsc, watch},
    task::AbortHandle,
    time::timeout,
};

use crate::{
    AccountId, Action, Id,
    action::OrgAction,
    conversations,
    ctx::{Ctx, Error},
    db::{Db, Table},
    event::{Change, Emit, Event, Input},
    features, join, lock, messages,
    net::{Conn, Link},
    reducer,
    state::{self, AppState, Join, LocalSettings, Lock, OrgPage, Privacy, Route},
};

const EXPIRY_EVERY: Duration = Duration::from_secs(5);
const TYPING_SHOWS: Duration = Duration::from_secs(6);
const SIGN_OUT_WAIT: Duration = Duration::from_secs(5);

pub struct ClientConfig {
    pub data_dir: PathBuf,
    pub storage_key: [u8; 32],
    /// What other devices call this one, until the person changes it.
    pub device_name: String,
}

pub type MediaEvents = Arc<dyn Fn(MediaEvent) + Send + Sync>;
/// Makes the media engine for one call.
pub type MediaFactory = Arc<
    dyn Fn(MediaConfig, MediaEvents) -> Result<Arc<dyn CallMedia>, oniontato_media::Error>
        + Send
        + Sync,
>;

pub(crate) enum Job {
    Connected(Box<protocol::Challenge>, Box<protocol::Session>),
    Push(Box<server_frame::Body>),
    Action(OrgAction),
}

/// The handle the interface holds. Dropping it stops the engine.
pub struct Client {
    input: mpsc::UnboundedSender<Input>,
    states: watch::Receiver<Arc<AppState>>,
    media: Arc<Mutex<Option<MediaFactory>>>,
}

impl Client {
    pub fn start(config: ClientConfig) -> Self {
        // Already installed is fine.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let (input, queue) = mpsc::unbounded_channel();
        let (publish, states) = watch::channel(Arc::new(AppState::default()));
        let media = Arc::new(Mutex::new(None));
        let (emit, factory) = (Emit(input.clone()), media.clone());
        std::thread::spawn(move || {
            match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(run(config, queue, publish, emit, factory)),
                Err(error) => log::error!("the engine did not start: {error}"),
            }
        });
        Self {
            input,
            states,
            media,
        }
    }

    /// The newest snapshot.
    pub fn state(&self) -> Arc<AppState> {
        self.states.borrow().clone()
    }

    /// Yields when the state changed; changes in between are one.
    pub fn changes(&self) -> impl Stream<Item = ()> + Send + Unpin + 'static {
        let states = self.states.clone();
        futures::stream::unfold(states, |mut states| async move {
            states.changed().await.ok()?;
            Some(((), states))
        })
        .boxed()
    }

    pub fn send(&self, action: Action) {
        // Fails only if the engine is gone.
        let _ = self.input.send(Input::Action(action));
    }

    pub fn media(&self, factory: MediaFactory) {
        *self.media.lock().unwrap_or_else(PoisonError::into_inner) = Some(factory);
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.input.send(Input::Stop);
    }
}

struct Running {
    ctx: Arc<Ctx>,
    jobs: mpsc::UnboundedSender<Job>,
    tasks: [AbortHandle; 2],
}

struct Engine {
    config: ClientConfig,
    /// Settings and the list of accounts, in the band's order.
    local: Db,
    emit: Emit,
    publish: watch::Sender<Arc<AppState>>,
    media: Arc<Mutex<Option<MediaFactory>>>,
    http: reqwest::Client,
    accounts: BTreeMap<AccountId, Running>,
    order: Vec<AccountId>,
    /// The stores of accounts that are in memory only: they last as long as the app, locked or not.
    kept: BTreeMap<AccountId, (Db, Arc<Mutex<Core>>)>,
    /// The join or link under way.
    attempt: Option<AbortHandle>,
}

async fn run(
    config: ClientConfig,
    mut queue: mpsc::UnboundedReceiver<Input>,
    publish: watch::Sender<Arc<AppState>>,
    emit: Emit,
    media: Arc<Mutex<Option<MediaFactory>>>,
) {
    let local = std::fs::create_dir_all(&config.data_dir)
        .map_err(Error::from)
        .and_then(|()| Db::open(&config.data_dir.join("client.db"), &config.storage_key));
    let local = match local {
        Ok(local) => local,
        Err(error) => {
            let text = error.to_string();
            publish.send_modify(|s| {
                reducer::apply(
                    Arc::make_mut(s),
                    Event::Notice {
                        text,
                        problem: true,
                    },
                )
            });
            return;
        }
    };
    let mut engine = Engine {
        config,
        local,
        emit,
        publish,
        media,
        http: crate::trust::http(),
        accounts: BTreeMap::new(),
        order: Vec::new(),
        kept: BTreeMap::new(),
        attempt: None,
    };
    if let Err(error) = engine.load() {
        engine.emit.problem(error);
    }
    while let Some(input) = queue.recv().await {
        match input {
            Input::Action(action) => {
                let refusal = reducer::refusal(&engine.publish.borrow(), &action);
                if let Some(why) = refusal {
                    engine.emit.problem(why);
                    continue;
                }
                let asked = engine.publish.borrow().link.clone();
                engine
                    .publish
                    .send_modify(|s| reducer::act(Arc::make_mut(s), &action));
                if let Err(error) = engine.effect(action, asked).await {
                    engine.emit.problem(error);
                }
            }
            Input::Event(event) => {
                // Removed, suspended or revoked: the server can no longer tell us that our call is over.
                if let Event::Change(
                    account,
                    Change::Connection(state::Connection::Refused { .. }),
                ) = &event
                {
                    engine.job(*account, OrgAction::EndCall);
                }
                engine.apply(event);
            }
            Input::Start(joined) => {
                if let Err(error) = engine.add(*joined) {
                    engine.emit.problem(error);
                }
            }
            Input::Stop => break,
        }
    }
    // What leaves no trace here shouldn't leave a device at its server either.
    for account in engine.kept.keys().copied().collect::<Vec<_>>() {
        if let Err(error) = engine.sign_out(account).await {
            log::warn!("signing out: {error}");
        }
    }
}

impl Engine {
    fn apply(&self, event: Event) {
        self.publish
            .send_modify(|s| reducer::apply(Arc::make_mut(s), event));
    }

    fn load(&mut self) -> Result<(), Error> {
        let mut settings = match self.local.read(Table::Meta, b"settings")? {
            // Privacy, show text, read receipts, then the device's name.
            Some(bytes) if bytes.len() >= 3 => LocalSettings {
                privacy: if bytes[0] == 1 {
                    Privacy::Private
                } else {
                    Privacy::Standard
                },
                notifications_show_text: bytes[1] == 1,
                read_receipts: bytes[2] == 1,
                device_name: String::from_utf8_lossy(&bytes[3..]).into_owned(),
                ..LocalSettings::default()
            },
            _ => LocalSettings {
                read_receipts: true,
                device_name: self.config.device_name.clone(),
                ..LocalSettings::default()
            },
        };
        if let Some(chosen) = self.local.read(Table::Meta, b"call_devices")? {
            settings.call_devices = features::calls::chosen(&chosen)?;
        }
        self.apply(Event::Settings(settings));
        let order = self
            .local
            .read(Table::Meta, b"accounts")?
            .unwrap_or_default();
        self.order = order
            .as_chunks()
            .0
            .iter()
            .map(|id| AccountId(*id))
            .collect();
        join::sweep(&self.config.data_dir, &self.config.storage_key, &self.order)?;
        match lock::exists(&self.local)? {
            true => self.apply(Event::Lock(Lock::Locked)),
            false => self.start_all(),
        }
        Ok(())
    }

    fn start_all(&mut self) {
        for account in self.order.clone() {
            if let Err(error) = self.start(account) {
                self.emit.problem(error);
            }
        }
    }

    fn add(&mut self, joined: join::Joined) -> Result<(), Error> {
        let account = joined.account;
        if let Some((db, core)) = joined.kept {
            self.kept.insert(account, (db, Arc::new(Mutex::new(core))));
        }
        self.order.push(account);
        self.save_order()?;
        // One that was finished just as the app locked starts when it is unlocked.
        match self.publish.borrow().lock {
            Lock::Locked => return Ok(()),
            Lock::Off | Lock::Open => {}
        }
        self.start(account)
    }

    /// Ends an account's call and its tasks.
    async fn stop(running: Running) {
        let end = features::handle(running.ctx.clone(), OrgAction::EndCall);
        // The call goes with the tasks whatever the server says.
        let _ = timeout(SIGN_OUT_WAIT, end).await;
        running.tasks.iter().for_each(AbortHandle::abort);
        // Nothing may write a download again once its account is stopped.
        running.ctx.transfers.stop_all().await;
    }

    fn save_order(&self) -> Result<(), Error> {
        let stored = self.order.iter().filter(|a| !self.kept.contains_key(a));
        let bytes: Vec<u8> = stored.flat_map(|a| a.0).collect();
        self.local.write(Table::Meta, b"accounts", 0, &bytes)
    }

    fn start(&mut self, account: AccountId) -> Result<(), Error> {
        let kept = self.kept.get(&account);
        let session_only = kept.is_some();
        let (db, core) = match kept {
            Some(store) => store.clone(),
            None => {
                let (db, core) =
                    join::open(&self.config.data_dir, &self.config.storage_key, account)?;
                (db, Arc::new(Mutex::new(core)))
            }
        };
        let facts = join::Facts::load(&db)?;
        let (conn, wire) = Conn::new();
        let ctx = Arc::new(Ctx {
            account,
            conn,
            db,
            core,
            emit: self.emit.clone(),
            http: self.http.clone(),
            dir: self.config.data_dir.clone(),
            media: self.media.clone(),
            states: self.publish.subscribe(),
            sending: tokio::sync::Mutex::default(),
            call: tokio::sync::Mutex::default(),
            transfers: features::files::Transfers::default(),
            call_keys: Mutex::default(),
            call_numbers: Mutex::default(),
            new_call_key: Arc::default(),
        });
        let mut loaded = join::load(&ctx, &facts)?;
        loaded.session_only = session_only;
        self.apply(Event::Account(Box::new(loaded)));
        features::files::interrupted(&ctx)?;
        let (jobs, queue) = mpsc::unbounded_channel();
        let link = Link {
            account,
            facts,
            core: ctx.core.clone(),
            emit: self.emit.clone(),
            jobs: jobs.clone(),
        };
        let tasks = [
            tokio::spawn(link.run(wire)).abort_handle(),
            tokio::spawn(work(ctx.clone(), queue)).abort_handle(),
        ];
        self.accounts.insert(account, Running { ctx, jobs, tasks });
        Ok(())
    }

    /// Joining or linking: at most one at a time, ending in a new account or a message.
    fn attempt(&mut self, task: impl Future<Output = ()> + Send + 'static) {
        if let Some(old) = self.attempt.replace(tokio::spawn(task).abort_handle()) {
            old.abort();
        }
    }

    /// `link`: the linking dialog as it was when the person acted.
    async fn effect(&mut self, action: Action, link: state::Link) -> Result<(), Error> {
        let emit = self.emit.clone();
        let (dir, key) = (self.config.data_dir.clone(), self.config.storage_key);
        let device_name = self.publish.borrow().settings.device_name.clone();
        let failed = |error: Error| {
            Event::Join(Join::Failed {
                message: error.to_string(),
            })
        };
        match action {
            Action::ChangeSettings(s) => {
                let flags = [
                    u8::from(s.privacy == Privacy::Private),
                    u8::from(s.notifications_show_text),
                    u8::from(s.read_receipts),
                ];
                self.local.write(
                    Table::Meta,
                    b"settings",
                    0,
                    &[&flags[..], s.device_name.as_bytes()].concat(),
                )?;
                let chosen = features::calls::chosen_bytes(&s.call_devices)?;
                self.local.write(Table::Meta, b"call_devices", 0, &chosen)?;
                let call = self.publish.borrow().call.as_ref().map(|c| c.account);
                if let Some(account) = call {
                    self.job(account, OrgAction::UseCallDevices);
                }
            }
            Action::OpenInvite { link } => self.attempt(async move {
                let preview = join::preview(link, None).await;
                emit.send(preview.map_or_else(failed, Event::Join));
            }),
            Action::Join {
                link,
                username,
                display_name,
                rules,
                session_only,
            } => self.attempt(async move {
                let who = join::Newcomer {
                    link: link.clone(),
                    username,
                    display_name,
                    device_name,
                    rules,
                    session_only,
                };
                match join::register(&dir, &key, who).await {
                    Ok(joined) => {
                        let _ = emit.0.send(Input::Start(Box::new(joined)));
                    }
                    // Back to the form as the org now stands, so that the person can try again.
                    Err(error) => {
                        let form = join::preview(link, Some(error.to_string())).await;
                        emit.send(form.map_or_else(|_| failed(error), Event::Join));
                    }
                }
            }),
            Action::CancelJoin | Action::CancelLink => {
                if let Some(attempt) = self.attempt.take() {
                    attempt.abort();
                }
            }
            Action::StartLink {
                invite,
                session_only,
            } => self.attempt(async move {
                let started = features::linking::start(
                    dir,
                    key,
                    invite,
                    device_name,
                    session_only,
                    emit.clone(),
                );
                match started.await {
                    Ok(joined) => {
                        let _ = emit.0.send(Input::Start(Box::new(joined)));
                    }
                    Err(error) => emit.send(Event::Link(state::Link::Failed {
                        message: error.to_string(),
                    })),
                }
            }),
            Action::ReadLinkCode { account, code } => {
                if let Some(running) = self.accounts.get(&account) {
                    let ctx = running.ctx.clone();
                    tokio::spawn(async move {
                        if let Err(error) = features::linking::read_code(ctx, code).await {
                            emit.problem(error);
                        }
                    });
                }
            }
            Action::ApproveLink => {
                if let state::Link::Confirm { account, code, .. } = link
                    && let Some(running) = self.accounts.get(&account)
                {
                    let ctx = running.ctx.clone();
                    tokio::spawn(async move {
                        if let Err(error) = features::linking::approve(ctx, code).await {
                            emit.problem(error);
                        }
                    });
                }
            }
            Action::SetPin { old, new } => {
                let lock = lock::set(&self.local, &old, &new)?;
                self.apply(Event::Lock(lock));
            }
            Action::Lock => {
                if let Some(attempt) = self.attempt.take() {
                    attempt.abort();
                }
                for running in std::mem::take(&mut self.accounts).into_values() {
                    Self::stop(running).await;
                }
                // Its idle connections close with it.
                self.http = crate::trust::http();
            }
            Action::Unlock { pin } => {
                lock::check(&self.local, &pin)?;
                self.apply(Event::Lock(Lock::Open));
                self.start_all();
            }
            Action::Go(Route::Org { account, page }) => self.job(account, OrgAction::Open(page)),
            Action::Go(_) | Action::DismissNotice(_) => {}
            Action::Org(account, OrgAction::SignOut) => self.sign_out(account).await?,
            Action::Org(account, OrgAction::DeleteAccount) => {
                let body = client_frame::Body::DeleteAccount(protocol::DeleteAccount {});
                self.sign_out_after(account, body);
            }
            Action::Org(account, OrgAction::WithdrawRequest) => {
                let body = protocol::WithdrawJoinRequest {};
                self.sign_out_after(account, client_frame::Body::WithdrawJoinRequest(body));
            }
            Action::Org(account, OrgAction::Reconnect) => {
                if let Some(running) = self.accounts.get(&account) {
                    running.ctx.conn.reconnect();
                }
            }
            Action::Org(account, action) => self.job(account, action),
        }
        Ok(())
    }

    fn job(&self, account: AccountId, action: OrgAction) {
        if let Some(running) = self.accounts.get(&account) {
            // The worker lives as long as its entry here.
            let _ = running.jobs.send(Job::Action(action));
        }
    }

    /// Has the server erase what it holds (an account, or a request to join), then wipes this device's copy. A
    /// refusal changes nothing. The engine does not wait for the server: offline, the answer is long in coming.
    fn sign_out_after(&self, account: AccountId, body: client_frame::Body) {
        let Some(running) = self.accounts.get(&account) else {
            return;
        };
        let ctx = running.ctx.clone();
        tokio::spawn(async move {
            match ctx.conn.request(body).await {
                Ok(_) => {
                    let wipe = Action::Org(account, OrgAction::SignOut);
                    // Fails only when the client is shutting down.
                    let _ = ctx.emit.0.send(Input::Action(wipe));
                }
                Err(error) => ctx.emit.problem(error),
            }
        });
    }

    /// Tells the server if it can, then wipes this device's copy.
    async fn sign_out(&mut self, account: AccountId) -> Result<(), Error> {
        let Some(running) = self.accounts.remove(&account) else {
            return Ok(());
        };
        if running.ctx.conn.online() {
            let body = client_frame::Body::SignOut(protocol::SignOut {});
            // The local wipe happens whatever the server says.
            let _ = timeout(SIGN_OUT_WAIT, running.ctx.conn.request(body)).await;
        }
        Self::stop(running).await;
        join::remove(&self.config.data_dir, account);
        self.kept.remove(&account);
        self.order.retain(|a| *a != account);
        self.apply(Event::Change(account, Change::Removed));
        self.save_order()
    }
}

/// Takes one account's jobs in order, and removes messages whose time is up.
async fn work(ctx: Arc<Ctx>, mut jobs: mpsc::UnboundedReceiver<Job>) {
    let mut expiry = tokio::time::interval(EXPIRY_EVERY);
    loop {
        // `asked`: the person did this, so they hear how it failed.
        let (result, asked) = tokio::select! {
            job = jobs.recv() => {
                let Some(job) = job else { return };
                let asked = matches!(job, Job::Action(_));
                (do_job(&ctx, job).await, asked)
            }
            _ = expiry.tick() => (messages::expire(&ctx), false),
        };
        match result {
            Err(error) if asked => ctx.emit.problem(error),
            Err(error) => log::warn!("{error}"),
            Ok(()) => {}
        }
    }
}

/// Where this would say something, a call included.
fn speaks_in(ctx: &Ctx, action: &OrgAction) -> Option<Id> {
    use OrgAction as A;
    match action {
        A::Send { conversation, .. }
        | A::Edit { conversation, .. }
        | A::React { conversation, .. }
        | A::StartCall { conversation, .. } => Some(*conversation),
        A::AnswerCall { .. } => ctx.state().call.as_ref().map(|call| call.conversation),
        _ => None,
    }
}

pub(crate) async fn do_job(ctx: &Arc<Ctx>, job: Job) -> Result<(), Error> {
    use OrgAction as A;
    match job {
        Job::Connected(challenge, session) => {
            features::calls::connected(ctx).await;
            join::connected(ctx, *challenge, *session).await
        }
        Job::Push(body) => push(ctx, *body).await,
        Job::Action(action)
            if speaks_in(ctx, &action)
                .is_some_and(|c| conversations::may_speak(ctx, c).is_err()) =>
        {
            let Some(conversation) = speaks_in(ctx, &action) else {
                return Ok(());
            };
            // Not lost: the text goes back to the composer.
            if let A::Send { text, .. } = action {
                ctx.emit
                    .change(ctx.account, Change::Draft { conversation, text });
            }
            conversations::may_speak(ctx, conversation)
        }
        Job::Action(action) => match action {
            A::Open(OrgPage::Conversation(conversation)) => messages::open(ctx, conversation),
            A::OpenDirect(_)
            | A::CreateConversation { .. }
            | A::UpdateConversation { .. }
            | A::ChangeMembers { .. }
            | A::JoinChannel(_)
            | A::Leave(_)
            | A::DeleteConversation(_)
            | A::Mute { .. } => conversations::handle(ctx, action).await,
            A::Send {
                conversation,
                text,
                reply_to,
                files,
            } if !files.is_empty() => {
                features::files::send(ctx, conversation, text, reply_to, files)
            }
            A::Retry {
                conversation,
                message,
            } if features::files::pending(ctx, message) => {
                features::files::retry(ctx, conversation, message)
            }
            A::Send { .. }
            | A::SetDraft { .. }
            | A::Retry { .. }
            | A::Edit { .. }
            | A::Delete { .. }
            | A::Remove { .. }
            | A::React { .. }
            | A::LoadOlder(_)
            | A::MarkRead(_) => messages::handle(ctx, action).await,
            _ => {
                let ctx = ctx.clone();
                tokio::spawn(async move {
                    if let Err(error) = features::handle(ctx.clone(), action).await {
                        ctx.emit.problem(error);
                    }
                });
                Ok(())
            }
        },
    }
}

async fn push(ctx: &Arc<Ctx>, body: server_frame::Body) -> Result<(), Error> {
    use server_frame::Body as B;
    match body {
        B::Events(events) => messages::apply(ctx, events.events).await,
        B::Member(member) => conversations::members_changed(ctx, std::slice::from_ref(&member)),
        B::MemberRemoved(user) => conversations::member_removed(ctx, &user),
        B::Policy(policy) => join::set_policy(ctx, policy.settings).await,
        B::KeyPackageCount(left) => join::key_packages(ctx, left.count).await,
        B::Addresses(moved) => join::moved(ctx, &moved.addresses),
        B::Typing(typing) => {
            let ids = Id::from_slice(&typing.conversation_id).zip(Id::from_slice(&typing.user_id));
            if let Some((conversation, user)) = ids {
                let (emit, account) = (ctx.emit.clone(), ctx.account);
                emit.change(
                    account,
                    Change::Typing {
                        conversation,
                        user,
                        on: true,
                    },
                );
                tokio::spawn(async move {
                    tokio::time::sleep(TYPING_SHOWS).await;
                    emit.change(
                        account,
                        Change::Typing {
                            conversation,
                            user,
                            on: false,
                        },
                    );
                });
            }
            Ok(())
        }
        body => features::on_push(ctx.clone(), &body).await.map(drop),
    }
}
