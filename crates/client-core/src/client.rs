//! The engine on its own thread: one queue in, the reducer, then the effects. Each account has a socket task and a
//! worker that takes its jobs one at a time, so the outbox and the MLS groups see no races.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    thread::JoinHandle,
    time::Duration,
};

use futures::{Stream, StreamExt};
use oniontato_crypto::{Core, KitAccount};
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
    ctx::{Ctx, Due, Error},
    db::{Db, Table},
    event::{Change, Emit, Event, Input},
    features, gone, join, lock, messages,
    net::{Ask, Conn, Farewell, Link},
    reducer,
    state::{
        self, AppState, CallPhase, Connection, Join, KitStatus, KitStep, LocalSettings, Lock,
        OrgPage, Privacy, Route,
    },
};

const TYPING_SHOWS: Duration = Duration::from_secs(6);
/// How long stopping an account waits for its server to hear that a call is over.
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
    /// The last is where this session's server takes QUIC.
    Connected(
        Box<protocol::Challenge>,
        Box<protocol::Session>,
        Option<(String, u16)>,
    ),
    Push(Box<server_frame::Body>),
    Action(OrgAction),
    /// A lasting action, written down under the key; see `messages::accept`.
    Accepted(Id, OrgAction),
}

/// The handle the interface holds. Dropping it stops the engine.
pub struct Client {
    input: mpsc::UnboundedSender<Input>,
    states: watch::Receiver<Arc<AppState>>,
    media: Arc<Mutex<Option<MediaFactory>>>,
    engine: Option<JoinHandle<()>>,
}

impl Client {
    pub fn start(config: ClientConfig) -> Self {
        crate::trust::install_provider();
        let (input, queue) = mpsc::unbounded_channel();
        let (publish, states) = watch::channel(Arc::new(AppState::default()));
        let media = Arc::new(Mutex::new(None));
        let (emit, factory) = (Emit(input.clone()), media.clone());
        let engine = std::thread::spawn(move || {
            #[cfg(feature = "test-roots")]
            crate::trust::use_test_clock(&config.data_dir);
            match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => {
                    runtime.block_on(run(config, queue, publish, emit, factory));
                    // A look-up of the server's name may hang; quitting doesn't wait for it.
                    runtime.shutdown_background();
                }
                Err(error) => log::error!("the engine did not start: {error}"),
            }
        });
        Self {
            input,
            states,
            media,
            engine: Some(engine),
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

    /// For tests: the app is gone without a word to anyone, as when it crashes or loses its power.
    #[cfg(feature = "test-roots")]
    pub fn vanish(self) {
        let _ = self.input.send(Input::Vanish);
    }

    pub fn media(&self, factory: MediaFactory) {
        *self.media.lock().unwrap_or_else(PoisonError::into_inner) = Some(factory);
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.input.send(Input::Stop);
        // Its files are closed when this returns.
        if self
            .engine
            .take()
            .is_some_and(|engine| engine.join().is_err())
        {
            log::error!("the engine ended badly");
        }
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
    /// The recovery kit being made or used.
    kit: features::recovery::Held,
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
        kit: Default::default(),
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
                let (asked, kit) = {
                    let state = engine.publish.borrow();
                    (state.link.clone(), state.kit.clone())
                };
                engine
                    .publish
                    .send_modify(|s| reducer::act(Arc::make_mut(s), &action));
                if let Err(error) = engine.effect(action, asked).await {
                    engine.emit.problem(error);
                }
                if let Err(error) = engine.keep_kit_status(&kit) {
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
            // No goodbye: sockets close with the runtime.
            #[cfg(feature = "test-roots")]
            Input::Vanish => return,
        }
    }
    // Quitting hangs up. A call that only rings here is left to ring: quitting declines nothing.
    let state = engine.publish.borrow().clone();
    let calling = state
        .call
        .as_ref()
        .filter(|c| c.phase != CallPhase::RingingIn);
    if let Some(running) = calling.and_then(|c| engine.accounts.get(&c.account)) {
        hang_up(running).await;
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
        self.apply(Event::Kit(features::recovery::status(&self.local)?));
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
        // Before anything is opened: what an earlier run could not delete.
        gone::sweep(&self.config.data_dir)?;
        join::sweep(&self.config.data_dir, &self.config.storage_key, &self.order)?;
        match lock::exists(&self.local)? {
            true => self.apply(Event::Lock(Lock::Locked)),
            false => self.start_all(),
        }
        // Devices signed out here that their servers haven't heard of yet.
        for (row, farewell) in Farewell::all(&self.local)? {
            let say = farewell.say(
                self.local.clone(),
                row,
                self.config.storage_key,
                self.may_look(),
            );
            tokio::spawn(say);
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
        hang_up(&running).await;
        running.tasks.iter().for_each(AbortHandle::abort);
        // Nothing may write a download again once its account is stopped.
        running.ctx.transfers.stop_all().await;
        running.ctx.db.close();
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
            dir: self.config.data_dir.clone(),
            media: self.media.clone(),
            states: self.publish.subscribe(),
            sending: tokio::sync::Mutex::default(),
            due: watch::Sender::default(),
            call: tokio::sync::Mutex::default(),
            transfers: features::files::Transfers::default(),
            call_keys: Mutex::default(),
            call_numbers: Mutex::default(),
            call_why: Mutex::default(),
            new_call_key: Arc::default(),
        });
        let mut loaded = join::load(&ctx, &facts)?;
        loaded.session_only = session_only;
        self.apply(Event::Account(Box::new(loaded)));
        features::files::interrupted(&ctx)?;
        // What was accepted last time, before anything new is.
        messages::resume(&ctx, |action| {
            let action = Action::Org(account, action.clone());
            self.publish
                .send_modify(|s| reducer::act(Arc::make_mut(s), &action));
        })?;
        let (jobs, queue) = mpsc::unbounded_channel();
        let link = Link {
            account,
            facts,
            db: ctx.db.clone(),
            core: ctx.core.clone(),
            emit: self.emit.clone(),
            jobs: jobs.clone(),
            http: self.http.clone(),
            states: self.publish.subscribe(),
            carried: None,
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

    /// Whether the link is to an org an account here is in: then it only says where the server is now. An account the
    /// server turned away joins as anyone does.
    fn readdress(&self, link: &str) -> Result<bool, Error> {
        // A link that can't be read is the preview's to report.
        let Ok(to) = join::invite(link) else {
            return Ok(false);
        };
        let mut known = false;
        for (id, running) in &self.accounts {
            let connection = {
                let state = self.publish.borrow();
                let account = state.accounts.iter().find(|a| a.id == *id);
                account.map(|a| a.connection.clone())
            };
            if matches!(connection, Some(Connection::Refused { .. })) {
                continue;
            }
            let connected = connection == Some(Connection::Online);
            let Some((org, addresses)) = join::newer(&running.ctx.db, &to, connected)? else {
                continue;
            };
            known = true;
            let text = if connected {
                format!("You are already in {org}, and it is connected.")
            } else {
                running.ctx.conn.move_to(addresses);
                format!("You are already in {org}. Trying the address in this link.")
            };
            self.emit.send(Event::Notice {
                text,
                problem: false,
            });
        }
        Ok(known)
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
            Action::OpenInvite { link } => {
                if self.readdress(&link)? {
                    emit.send(Event::Join(Join::Idle));
                } else {
                    let may_look = self.may_look();
                    self.attempt(async move {
                        let preview = join::preview(link, may_look, None).await;
                        emit.send(preview.map_or_else(failed, Event::Join));
                    });
                }
            }
            Action::Join {
                link,
                username,
                display_name,
                rules,
                session_only,
            } => {
                let may_look = self.may_look();
                self.attempt(async move {
                    let who = join::Newcomer {
                        link: link.clone(),
                        username,
                        display_name,
                        device_name,
                        rules,
                        session_only,
                        may_look,
                    };
                    match join::register(&dir, &key, who).await {
                        Ok(joined) => {
                            let _ = emit.0.send(Input::Start(Box::new(joined)));
                        }
                        // Back to the form as the org now stands, so that the person can try again.
                        Err(error) => {
                            let form = join::preview(link, may_look, Some(error.to_string())).await;
                            emit.send(form.map_or_else(|_| failed(error), Event::Join));
                        }
                    }
                });
            }
            Action::CancelJoin | Action::CancelLink => {
                if let Some(attempt) = self.attempt.take() {
                    attempt.abort();
                }
            }
            Action::StartLink {
                invite,
                session_only,
            } => {
                let may_look = self.may_look();
                self.attempt(async move {
                    let started = features::linking::start(
                        dir,
                        key,
                        invite,
                        device_name,
                        session_only,
                        may_look,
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
                });
            }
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
            Action::MakeKit
            | Action::SaveKit { .. }
            | Action::OpenKit { .. }
            | Action::Restore { .. } => self.kit_effect(action).await?,
            Action::CloseKit => self.kit = Default::default(),
            Action::PostponeKit | Action::RefuseKit => {}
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
                self.kit = Default::default();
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
            Action::Org(account, OrgAction::Reconnect) => self.retry(account, Ask::Reconnect),
            Action::Org(account, OrgAction::LookForServer) => self.retry(account, Ask::Look),
            Action::Org(account, action) => self.job(account, action),
        }
        Ok(())
    }

    fn keep_kit_status(&self, before: &KitStatus) -> Result<(), Error> {
        let now = self.publish.borrow().kit.clone();
        match now == *before {
            true => Ok(()),
            false => features::recovery::keep_status(&self.local, &now),
        }
    }

    /// Making and using a recovery kit.
    async fn kit_effect(&mut self, action: Action) -> Result<(), Error> {
        use features::recovery::{self, Held};
        match action {
            Action::MakeKit => {
                let kept = self.accounts.iter();
                let kept = kept.filter(|(id, _)| !self.kept.contains_key(id));
                self.kit = recovery::make(kept.map(|(_, running)| &running.ctx)).await?;
                if let Held::Made { code, ask, .. } = &self.kit {
                    let (code, ask) = (code.clone(), *ask);
                    self.apply(Event::KitStep(KitStep::Showing { code, ask }));
                }
            }
            Action::SaveKit { typed, path } => {
                let saved = recovery::save(&self.kit, &typed, &path)?;
                self.kit = Held::Nothing;
                self.apply(Event::Kit(saved));
                self.apply(Event::KitStep(KitStep::Idle));
                self.emit.send(Event::Notice {
                    text: "Your recovery kit is saved. Keep the file and the code apart."
                        .to_owned(),
                    problem: false,
                });
            }
            Action::OpenKit { path, code } => {
                let entries = recovery::open(&path, &code)?;
                let orgs = recovery::listed(&entries, |entry| self.has_org(entry));
                self.kit = Held::Opened(entries);
                self.apply(Event::KitStep(KitStep::Opened { orgs }));
            }
            Action::Restore { sign_out_others } => self.restore(sign_out_others)?,
            _ => {}
        }
        Ok(())
    }

    /// Whether an account here is in the entry's org. One the server turned away doesn't count: it is why a kit is
    /// used.
    fn has_org(&self, entry: &KitAccount) -> bool {
        let state = self.publish.borrow();
        self.accounts.iter().any(|(id, running)| {
            let refused = state
                .accounts
                .iter()
                .any(|a| a.id == *id && matches!(a.connection, Connection::Refused { .. }));
            !refused
                && join::Facts::load(&running.ctx.db).is_ok_and(|facts| {
                    facts.server_key == entry.server_id && facts.org == entry.org
                })
        })
    }

    fn restore(&mut self, sign_out_others: bool) -> Result<(), Error> {
        use features::recovery::{self, Held};
        let Held::Opened(entries) = std::mem::take(&mut self.kit) else {
            return Err(Error::Invalid("Open a recovery kit first."));
        };
        let device_name = self.publish.borrow().settings.device_name.clone();
        let mut restored = Vec::new();
        for entry in &entries {
            // Also one a kit holds twice.
            if self.has_org(entry) {
                self.emit.send(Event::Notice {
                    text: format!("You are already in {}.", recovery::org_name(entry)),
                    problem: false,
                });
                continue;
            }
            let brought = recovery::restore(
                &self.config.data_dir,
                &self.config.storage_key,
                entry,
                sign_out_others,
                device_name.clone(),
            )
            .and_then(|joined| {
                restored.push(joined.account);
                self.add(joined)
            });
            // One org's trouble holds up no other.
            if let Err(error) = brought {
                self.emit.problem(error);
            }
        }
        if restored.is_empty() {
            self.apply(Event::KitStep(KitStep::Idle));
            return Ok(());
        }
        // The kit just used holds these: no need to ask for one.
        self.apply(Event::Kit(KitStatus::Saved(restored.clone())));
        self.apply(Event::KitStep(KitStep::Restored { accounts: restored }));
        Ok(())
    }

    /// The person asks for the connection to be tried again now.
    fn retry(&self, account: AccountId, ask: Ask) {
        if let Some(running) = self.accounts.get(&account) {
            running.ctx.conn.ask(ask);
        }
    }

    /// Whether the public directory may be asked without the person saying so: it shows this device's address.
    fn may_look(&self) -> bool {
        self.publish.borrow().settings.privacy != Privacy::Private
    }

    fn job(&self, account: AccountId, action: OrgAction) {
        if let Some(running) = self.accounts.get(&account) {
            let job = if messages::lasting(&action) {
                // On disk before anything else happens, so that neither a busy worker nor the end of the app loses it.
                match messages::accept(&running.ctx, &action) {
                    Ok(key) => Job::Accepted(key, action),
                    Err(error) => return self.emit.problem(error),
                }
            } else {
                Job::Action(action)
            };
            // The worker lives as long as its entry here.
            let _ = running.jobs.send(job);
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

    /// Wipes this device's copy, and tells the server now or once it can be reached.
    async fn sign_out(&mut self, account: AccountId) -> Result<(), Error> {
        let Some(running) = self.accounts.remove(&account) else {
            return Ok(());
        };
        if self.kept.contains_key(&account) {
            // What leaves no trace here can't leave a note for later: the server hears it now or not at all.
            let waiting = self
                .publish
                .borrow()
                .accounts
                .iter()
                .any(|a| a.id == account && a.connection == state::Connection::Waiting);
            let goodbye = match (running.ctx.conn.online(), waiting) {
                (true, _) => Some(client_frame::Body::SignOut(protocol::SignOut {})),
                // A device no admin has let in yet takes its request back, so that nobody answers it.
                (false, true) => Some(client_frame::Body::WithdrawJoinRequest(
                    protocol::WithdrawJoinRequest {},
                )),
                (false, false) => None,
            };
            if let Some(body) = goodbye {
                let _ = timeout(SIGN_OUT_WAIT, running.ctx.conn.request(body)).await;
            }
        } else {
            match Farewell::keep(&running.ctx, &self.local) {
                Ok((row, farewell)) => drop(tokio::spawn(farewell.say(
                    self.local.clone(),
                    row,
                    self.config.storage_key,
                    self.may_look(),
                ))),
                // The wipe goes on.
                Err(error) => self.emit.problem(error),
            }
        }
        Self::stop(running).await;
        self.kept.remove(&account);
        self.order.retain(|a| *a != account);
        // Out of the list first: an account still listed would be given a new, empty database at the next start.
        let saved = self.save_order();
        join::remove(&self.config.data_dir, account);
        self.apply(Event::Change(account, Change::Removed));
        saved
    }
}

/// Ends this account's call, if it has one, and waits a moment for the server to hear it.
async fn hang_up(running: &Running) {
    let end = features::handle(running.ctx.clone(), OrgAction::EndCall);
    // The call goes with the tasks whatever the server says.
    let _ = timeout(SIGN_OUT_WAIT, end).await;
}

/// Whether pushed events may be applied: Open -> (one failed for now) Held -> (signed in again) Open. Held ones come
/// again; applying a later one first would acknowledge them all.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Intake {
    Open,
    Held,
}

/// Takes one account's jobs in order, does what is due, and removes messages whose time is up.
async fn work(ctx: Arc<Ctx>, mut jobs: mpsc::UnboundedReceiver<Job>) {
    let mut intake = Intake::Open;
    loop {
        // `asked`: the person did this, so they hear how it failed.
        let (result, asked) = tokio::select! {
            job = jobs.recv() => {
                let Some(job) = job else { return };
                let asked = matches!(job, Job::Action(_) | Job::Accepted(..));
                let events = matches!(&job, Job::Push(body) if matches!(**body, server_frame::Body::Events(_)));
                match job {
                    Job::Connected(..) => intake = Intake::Open,
                    _ if events && intake == Intake::Held => continue,
                    _ => {}
                }
                let connects = matches!(job, Job::Connected(..));
                let catches_up = events || connects;
                let mut result = do_job(&ctx, job).await;
                if connects && result.is_ok() {
                    result = features::files::resume(&ctx);
                }
                if catches_up && matches!(result, Err(Error::Offline | Error::Storage(_))) {
                    intake = Intake::Held;
                    ctx.conn.reconnect();
                }
                (result, asked)
            }
            due = ctx.next_due() => (do_due(&ctx, due).await, false),
            () = tokio::time::sleep(messages::next_expiry(&ctx)) => (messages::expire(&ctx), false),
        };
        match result {
            Err(error) if asked => ctx.emit.problem(error),
            Err(error) => log::warn!("{error}"),
            Ok(()) => {}
        }
    }
}

async fn do_due(ctx: &Ctx, due: Due) -> Result<(), Error> {
    // The next connection looks at everything again.
    if !ctx.conn.online() {
        return Ok(());
    }
    let done = match due {
        Due::Reconcile(conversation) => conversations::reconcile(ctx, conversation).await,
        Due::Rejoin(conversation) => conversations::rejoin(ctx, conversation).await,
        Due::Flush => Ok(()),
    };
    // Also after a failure: a commit of ours may have been accepted before it.
    messages::flush(ctx).await?;
    done
}

/// Where this would say something, a call included.
fn speaks_in(ctx: &Ctx, action: &OrgAction) -> Option<Id> {
    use OrgAction as A;
    match action {
        A::Send { conversation, .. }
        | A::SendInThread { conversation, .. }
        | A::Edit { conversation, .. }
        | A::Retry { conversation, .. }
        | A::React { conversation, .. }
        | A::StartCall { conversation, .. }
        | A::Forward {
            to: conversation, ..
        } => Some(*conversation),
        A::AnswerCall { .. } => ctx.state().call.as_ref().map(|call| call.conversation),
        _ => None,
    }
}

/// Refuses what would be said where it must not be. The text is not lost: it goes back to the composer.
pub(crate) fn allowed(ctx: &Ctx, action: &OrgAction) -> Result<(), Error> {
    let Some(conversation) = speaks_in(ctx, action) else {
        return Ok(());
    };
    let refused = conversations::may_speak(ctx, conversation);
    if refused.is_err()
        && let OrgAction::Send { text, .. } = action
    {
        let text = text.clone();
        ctx.emit
            .change(ctx.account, Change::Draft { conversation, text });
    }
    refused
}

pub(crate) async fn do_job(ctx: &Arc<Ctx>, job: Job) -> Result<(), Error> {
    use OrgAction as A;
    if let Job::Action(action) = &job {
        allowed(ctx, action)?;
    }
    match job {
        Job::Connected(challenge, session, quic) => {
            features::calls::connected(ctx).await;
            join::connected(ctx, *challenge, *session, quic).await
        }
        Job::Push(body) => push(ctx, *body).await,
        Job::Accepted(key, action) => messages::carry_out(ctx, key, action).await,
        Job::Action(action) => match action {
            A::Open(OrgPage::Conversation(conversation)) => messages::open(ctx, conversation),
            A::OpenDirect(_)
            | A::CreateConversation { .. }
            | A::UpdateConversation { .. }
            | A::ChangeMembers { .. }
            | A::JoinChannel(_)
            | A::Leave(_)
            | A::DeleteConversation(_)
            | A::Pin { .. }
            | A::Mute { .. } => conversations::handle(ctx, action).await,
            A::Retry {
                conversation,
                message,
            } if features::files::pending(ctx, message) => {
                features::files::retry(ctx, conversation, message)
            }
            A::Retry { .. }
            | A::Remove { .. }
            | A::React { .. }
            | A::OpenAside { .. }
            | A::ShowMessage { .. }
            | A::LoadOlder(_)
            | A::MarkRead(_) => messages::handle(ctx, action).await,
            // In the worker, in turn with the warnings that arrive.
            A::RecoveryWasMine { device, at } => features::recovery::was_mine(ctx, device, at),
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
        B::Policy(policy) => {
            join::set_policy(ctx, policy.settings).await?;
            // It may show or hide who is online.
            conversations::fetch_members(ctx).await
        }
        B::KeyPackageCount(left) => join::key_packages(ctx, left.count, false).await,
        B::Addresses(moved) => {
            features::calls_reached(ctx, &moved.no_call_help);
            join::moved(ctx, &moved)
        }
        B::Typing(typing) => {
            let ids = Id::from_slice(&typing.conversation_id).zip(Id::from_slice(&typing.user_id));
            if let Some((conversation, user)) = ids
                && !conversations::blocked(&ctx.db, user)?
            {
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
