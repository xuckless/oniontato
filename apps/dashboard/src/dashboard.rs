//! The dashboard's state: the link to the server, the page shown, what was loaded for it and what is typed.

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use oniontato_admin_api::{
    ApiError, AuditLog, AuditRow, BackupRow, Backups, ChannelRow, Channels, Check, CreatedInvite,
    Health, InviteRow, Invites, Live, LogLines, MemberRow, Members, NewInvite, OrgSummary, Orgs,
    PolicyValues, ServerConfig, Status,
};
use oniontato_policy::Policy;
use oniontato_ui_kit::policy_form::PolicyForm;
use parallax::{
    gpui::{AsyncApp, Task},
    prelude::*,
};
use parallax_app_storage::app_folders;

use crate::{
    APP_ID,
    api::{Answer, Api, plain},
    backups::Restore,
    computer::Computer,
    leave::{Choice, Leave},
    letin::{Invites as LetIn, Setup, Step},
    live::{MINUTES, SECONDS},
    server::{self, Ended, Here, Host, Link, LinkEvent, Then},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Live,
    Health,
    Logs,
    Orgs,
    Members,
    Invites,
    Channels,
    Settings,
    Audit,
    Backups,
    Server,
}

/// What a page was loaded with.
// One value for the whole window: its size doesn't matter.
#[allow(clippy::large_enum_variant)]
pub enum Data {
    /// The page draws from the link alone.
    Link,
    /// What the server counts, asked for again and again.
    Numbers(Box<Live>),
    Checks(Vec<Check>),
    Logs(LogLines),
    Members(Vec<MemberRow>),
    Invites(Vec<InviteRow>),
    Channels(Vec<ChannelRow>),
    Policy(PolicyValues),
    Audit(Vec<AuditRow>),
    /// The backups, and the settings that say where they are.
    Backups(Vec<BackupRow>, ServerConfig),
    /// Edited in place until saved.
    Config(ServerConfig),
}

impl Data {
    /// The number to go on from, when a page asks for what is new since it last asked.
    fn since(&self) -> Option<u64> {
        match self {
            Self::Numbers(live) => live.seconds.last().map(|sample| sample.n),
            Self::Logs(logs) => logs.lines.last().map(|line| line.n),
            _ => None,
        }
    }

    /// Takes in what was asked for again: samples and lines are added to, the rest is replaced.
    fn take(&mut self, mut newer: Self) {
        if let (Self::Numbers(had), Self::Numbers(new)) = (&mut *self, &mut newer) {
            for (had, new, most) in [
                (&mut had.seconds, &mut new.seconds, SECONDS),
                (&mut had.minutes, &mut new.minutes, MINUTES),
            ] {
                had.append(new);
                had.drain(..had.len().saturating_sub(most));
                std::mem::swap(had, new);
            }
        }
        if let (Self::Logs(had), Self::Logs(new)) = (&mut *self, &mut newer) {
            had.lines.append(&mut new.lines);
            had.lines.drain(..had.lines.len().saturating_sub(LINES));
            std::mem::swap(&mut had.lines, &mut new.lines);
        }
        *self = newer;
    }
}

// One value for the whole window: its size doesn't matter.
#[allow(clippy::large_enum_variant)]
pub enum Load {
    Loading,
    Failed(String),
    Ready(Data),
}

pub struct PageRow {
    pub page: Page,
    pub title: &'static str,
    /// It shows one org's things.
    pub of_org: bool,
    /// Arguments: the org's slug and a number: for the audit log the entry to go back from, for a page that asks
    /// again the one to go on from.
    load: fn(&Api, &str, Option<u64>) -> Answer<Data>,
    /// How often it is asked again while it is shown.
    every: Option<Duration>,
}

const EVERY_SECOND: Option<Duration> = Some(Duration::from_secs(1));

/// As many lines as the server keeps.
const LINES: usize = 2000;

fn numbers(api: &Api, _: &str, since: Option<u64>) -> Answer<Data> {
    api.get(&format!("live?since={}", since.unwrap_or(0)))
        .map(|live: Live| Data::Numbers(Box::new(live)))
}

/// Every page, in the order of the sidebar, which is the order of [`Page`].
pub static PAGES: [PageRow; 12] = [
    PageRow {
        page: Page::Overview,
        title: "Overview",
        of_org: false,
        load: numbers,
        every: EVERY_SECOND,
    },
    PageRow {
        page: Page::Live,
        title: "Live",
        of_org: false,
        load: numbers,
        every: EVERY_SECOND,
    },
    PageRow {
        page: Page::Health,
        title: "Health",
        of_org: false,
        load: |api, _, _| {
            api.get("health")
                .map(|health: Health| Data::Checks(health.checks))
        },
        every: Some(Duration::from_secs(5)),
    },
    PageRow {
        page: Page::Logs,
        title: "Logs",
        of_org: false,
        load: |api, _, since| {
            api.get(&format!("logs?since={}", since.unwrap_or(0)))
                .map(Data::Logs)
        },
        every: EVERY_SECOND,
    },
    PageRow {
        page: Page::Orgs,
        title: "Orgs",
        of_org: false,
        load: |_, _, _| Ok(Data::Link),
        every: None,
    },
    PageRow {
        page: Page::Members,
        title: "Members",
        of_org: true,
        load: |api, org, _| {
            api.get(&format!("orgs/{org}/members"))
                .map(|list: Members| Data::Members(list.members))
        },
        every: None,
    },
    PageRow {
        page: Page::Invites,
        title: "Invites",
        of_org: true,
        load: |api, org, _| {
            api.get(&format!("orgs/{org}/invites"))
                .map(|list: Invites| Data::Invites(list.invites))
        },
        every: None,
    },
    PageRow {
        page: Page::Channels,
        title: "Channels",
        of_org: true,
        load: |api, org, _| {
            api.get(&format!("orgs/{org}/channels"))
                .map(|list: Channels| Data::Channels(list.channels))
        },
        every: None,
    },
    PageRow {
        page: Page::Settings,
        title: "Org settings",
        of_org: true,
        load: |api, org, _| api.get(&format!("orgs/{org}/policy")).map(Data::Policy),
        every: None,
    },
    PageRow {
        page: Page::Audit,
        title: "Audit log",
        of_org: true,
        load: |api, org, before| {
            let query = before.map_or(String::new(), |id| format!("?before={id}"));
            api.get(&format!("orgs/{org}/audit{query}"))
                .map(|log: AuditLog| Data::Audit(log.entries))
        },
        every: None,
    },
    PageRow {
        page: Page::Backups,
        title: "Backups",
        of_org: false,
        load: |api, _, _| {
            let list: Backups = api.get("backups")?;
            Ok(Data::Backups(list.backups, api.get("config")?))
        },
        every: None,
    },
    PageRow {
        page: Page::Server,
        title: "Server settings",
        of_org: false,
        load: |api, _, _| api.get("config").map(Data::Config),
        every: None,
    },
];

/// A change asked of the server. It answers with what is now to be shown.
pub type Job = Arc<dyn Fn(&Api) -> Result<Shown, ApiError> + Send + Sync>;

/// What the server handed over to be shown until the person moves on.
#[derive(Default)]
pub enum Shown {
    #[default]
    Nothing,
    /// An invite just made for `org`, and what it was made with, for another like it.
    Invite {
        org: String,
        made: CreatedInvite,
        new: NewInvite,
    },
    BackupKey(String),
    /// What "Let people in" made.
    LetIn(Box<LetIn>),
}

pub struct Dashboard {
    computer: Computer,
    /// Holds the computer awake for the server kept here, until it is dropped.
    awake: Task<()>,
    /// Where a server of this computer's own lives, or why there is nowhere.
    pub(crate) here: Answer<Here>,
    pub link: Link,
    pub page: Page,
    slug: Option<String>,
    pub load: Load,
    pub before: Option<u64>,
    /// Text fields and choices of the page shown, by id.
    pub drafts: BTreeMap<&'static str, SharedString>,
    pub picks: BTreeMap<&'static str, usize>,
    pub shown: Shown,
    /// What went wrong last, and the setting it names if it does.
    pub notice: Option<ApiError>,
    pub form: Option<Entity<PolicyForm>>,
    /// Org settings changed and not yet saved.
    pub changes: Policy,
    /// A stop or restart that is asked about, or waits.
    pub leaving: Leave,
    /// "Let people in", while it is under way.
    pub letin: Setup,
    pub restore: Restore,
    /// The pause before a crashed server is started again the first time.
    pub first_pause: Duration,
    heartbeat: Task<()>,
    loader: Task<()>,
}

/// The server this computer would run: the program found beside this one, its data in the app's folder.
pub fn installed() -> Answer<Here> {
    let data = app_folders(APP_ID)
        .map(|folders| folders.data.join("server"))
        .map_err(|error| error.to_string())?;
    let program = server::program(std::env::current_exe().ok().as_deref());
    Ok(Here { program, data })
}

impl Dashboard {
    pub fn new(here: Answer<Here>, computer: Computer, cx: &mut Context<Self>) -> Self {
        cx.on_app_quit(|this: &mut Self, _| {
            this.quit();
            async {}
        })
        .detach();
        // A server that was set up here before starts with the dashboard.
        let set_up = here
            .as_ref()
            .is_ok_and(|here| here.data.join("oniontato.db").exists());
        let mut this = Self {
            computer,
            awake: Task::ready(()),
            here,
            link: Link::default(),
            page: Page::Overview,
            slug: None,
            load: Load::Loading,
            before: None,
            drafts: BTreeMap::new(),
            picks: BTreeMap::new(),
            shown: Shown::Nothing,
            notice: None,
            form: None,
            changes: Policy::default(),
            leaving: Leave::default(),
            letin: Setup::default(),
            restore: Restore::default(),
            first_pause: Duration::from_secs(1),
            heartbeat: Task::ready(()),
            loader: Task::ready(()),
        };
        if set_up {
            this.run_here(cx);
        }
        this
    }

    /// A server could be kept here and none ever was.
    pub fn never_set_up(&self) -> bool {
        self.here
            .as_ref()
            .is_ok_and(|here| !here.data.join("oniontato.db").exists())
    }

    pub fn run_here(&mut self, cx: &mut Context<Self>) {
        match self.here.clone().and_then(server::start) {
            Ok(host) => self.connect(host, cx),
            Err(problem) => {
                self.link = Link::Off {
                    problem: Some(problem),
                };
                cx.notify();
            }
        }
    }

    pub fn connect(&mut self, host: Host, cx: &mut Context<Self>) {
        self.send(LinkEvent::Start(host), cx);
        // Replacing the task ends the one for the previous host.
        self.heartbeat = cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some(probe)) = this.update(cx, |this, cx| {
                    if let Some(problem) = this.link.exited() {
                        this.send(LinkEvent::Exited(problem), cx);
                    }
                    this.link.probe()
                }) else {
                    break;
                };
                let seen = cx.background_executor().spawn(async move { probe() }).await;
                let Ok(wait) = this.update(cx, |this, cx| {
                    let (event, wait) = match seen {
                        Ok(seen) => (LinkEvent::Reached(seen), 3000),
                        Err(problem) => (LinkEvent::Missed(problem), 500),
                    };
                    this.send(event, cx);
                    // What a person is waiting on is looked at more often.
                    if this.letin.idle() {
                        wait
                    } else {
                        wait.min(300)
                    }
                }) else {
                    break;
                };
                cx.background_executor()
                    .timer(Duration::from_millis(wait))
                    .await;
            }
        });
    }

    pub fn send(&mut self, event: LinkEvent, cx: &mut Context<Self>) {
        let was_up = matches!(self.link, Link::Up { .. });
        let was_stopping = matches!(self.link, Link::Stopping { .. });
        let had_crashed = matches!(self.link, Link::Crashed { .. });
        let start_again = matches!(
            (&self.link, &event),
            (
                Link::Stopping {
                    then: Then::StartAgain,
                    ..
                },
                LinkEvent::Gone
            )
        );
        self.link = std::mem::take(&mut self.link).on(event);
        if !was_up && matches!(self.link, Link::Up { .. }) {
            self.reload(cx);
            self.stay_awake(cx);
        }
        if matches!(self.link, Link::Off { .. } | Link::Stopping { .. }) {
            self.awake = Task::ready(());
        }
        if !was_stopping && matches!(self.link, Link::Stopping { .. }) {
            self.watch_stop(cx);
        }
        if !had_crashed && matches!(self.link, Link::Crashed { .. }) {
            self.start_after_a_pause(cx);
        }
        // Only now is its port free for the next one.
        if start_again {
            self.run_here(cx);
        }
        self.follow_link(cx);
        // What was asked about or waited for may be due, or past.
        match self.link {
            Link::Up { .. } => self.leave(Choice::Seen, cx),
            _ => self.leave(Choice::Gone, cx),
        }
    }

    /// Tells "Let people in" what became of the server.
    fn follow_link(&mut self, cx: &mut Context<Self>) {
        let step = match &self.link {
            Link::Up { seen, .. } => Step::Seen(Box::new(seen.status.clone())),
            Link::Off {
                problem: Some(problem),
            } => Step::Lost(problem.clone()),
            _ => return,
        };
        self.let_in(step, cx);
    }

    /// For a server kept here whose settings ask for it: the computer stays awake while it runs.
    fn stay_awake(&mut self, cx: &mut Context<Self>) {
        let Link::Up {
            host: Host::Child { here, .. },
            ..
        } = &self.link
        else {
            return;
        };
        if !here.config().is_some_and(|config| config.keep_awake) {
            self.awake = Task::ready(());
            return;
        }
        let ask = self.computer.stay_awake;
        self.awake = cx.spawn(async move |this, cx| {
            match cx.background_executor().spawn(async move { ask() }).await {
                // Held until this task is dropped.
                Ok(_held) => std::future::pending().await,
                Err(problem) => {
                    // Fails only when the dashboard is gone.
                    let _ = this.update(cx, |this, cx| {
                        this.problem(format!("This computer may still sleep: {problem}"), cx);
                    });
                }
            }
        });
    }

    pub fn problem(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.notice = Some(plain(message));
        cx.notify();
    }

    /// A crashed server is started again, in place of the heartbeat.
    fn start_after_a_pause(&mut self, cx: &mut Context<Self>) {
        let Link::Crashed { crashes, .. } = &self.link else {
            return;
        };
        let pause = crashes.pause(self.first_pause);
        self.heartbeat = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(pause).await;
            // Fails only when the dashboard is gone.
            let _ = this.update(cx, |this, cx| {
                let Link::Crashed { here, .. } = &this.link else {
                    return;
                };
                match server::start(here.clone()) {
                    Ok(host) => this.connect(host, cx),
                    Err(problem) => this.send(
                        LinkEvent::Exited(Ended {
                            problem,
                            again: false,
                            at: Instant::now(),
                        }),
                        cx,
                    ),
                }
            });
        });
    }

    /// Looks for the end of a stopping child, in place of the heartbeat: the window goes on working meanwhile.
    fn watch_stop(&mut self, cx: &mut Context<Self>) {
        self.heartbeat = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let waiting = this.update(cx, |this, cx| {
                    if this.link.stopped() {
                        this.send(LinkEvent::Gone, cx);
                    }
                    matches!(this.link, Link::Stopping { .. })
                });
                if !waiting.unwrap_or(false) {
                    break;
                }
            }
        });
    }

    /// The app is ending: here the server is waited for, as nothing would be left to do it later.
    pub fn quit(&mut self) {
        self.link = Link::default();
    }

    pub fn orgs(&self) -> &[OrgSummary] {
        match &self.link {
            Link::Up { seen, .. } => &seen.orgs,
            _ => &[],
        }
    }

    /// The org chosen, else the first.
    pub fn org(&self) -> Option<&OrgSummary> {
        let orgs = self.orgs();
        orgs.iter()
            .find(|org| Some(&org.slug) == self.slug.as_ref())
            .or_else(|| orgs.first())
    }

    pub fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.before = None;
        self.notice = None;
        self.shown = Shown::Nothing;
        self.reset(cx);
    }

    pub fn choose_org(&mut self, slug: String, cx: &mut Context<Self>) {
        self.slug = Some(slug);
        self.go(self.page, cx);
    }

    /// Forgets what was typed and loads the page again.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.drafts.clear();
        self.picks.clear();
        self.changes.values.clear();
        self.reload(cx);
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let row = &PAGES[self.page as usize];
        self.load = Load::Loading;
        self.form = None;
        cx.notify();
        let Link::Up { seen, .. } = &self.link else {
            return;
        };
        let slug = self.org().map(|org| org.slug.clone());
        if row.of_org && slug.is_none() {
            self.load = Load::Failed("Create an org first, on the Orgs page.".to_owned());
            return;
        }
        let (api, load, every) = (seen.api.clone(), row.load, row.every);
        let (slug, before) = (slug.unwrap_or_default(), self.before);
        let ask = move |since, cx: &mut AsyncApp| {
            let (api, slug) = (api.clone(), slug.clone());
            cx.background_executor()
                .spawn(async move { load(&api, &slug, since) })
        };
        self.loader = cx.spawn(async move |this, cx| {
            let data = ask(before, cx).await;
            // Fails only when the dashboard is gone.
            let _ = this.update(cx, |this, cx| this.loaded(data, cx));
            let Some(every) = every else { return };
            loop {
                cx.background_executor().timer(every).await;
                // Not while nobody can see it, and not from a server that is gone: the link loads the page again.
                let Ok(Some(since)) = this.update(cx, |this, cx| {
                    let seen = !cx.windows().is_empty() && this.picked("pause") == 0;
                    matches!(this.link, Link::Up { .. }).then(|| match &this.load {
                        Load::Ready(data) if seen => Some(data.since()),
                        _ => None,
                    })
                }) else {
                    break;
                };
                let Some(since) = since else { continue };
                // One answer missed leaves what is shown.
                if let Ok(newer) = ask(since, cx).await {
                    let _ = this.update(cx, |this, cx| {
                        if let Load::Ready(data) = &mut this.load {
                            data.take(newer);
                            cx.notify();
                        }
                    });
                }
            }
        });
    }

    fn loaded(&mut self, data: Answer<Data>, cx: &mut Context<Self>) {
        if let Ok(Data::Policy(values)) = &data {
            let values: &PolicyValues = values;
            let mut shown = Policy::from_wire(&values.settings);
            // What was changed and not yet saved stays on the form.
            shown.values.extend(self.changes.values.clone());
            let dashboard = cx.weak_entity();
            self.form = Some(cx.new(|_| {
                PolicyForm::new(shown, move |key, value, _, cx| {
                    // Fails only when the dashboard is gone.
                    let _ = dashboard.update(cx, |this, cx| {
                        this.changes.values.insert(key.to_owned(), value);
                        cx.notify();
                    });
                })
            }));
        }
        self.load = data.map_or_else(Load::Failed, Load::Ready);
        cx.notify();
    }

    /// Asks the server for a change, then loads the page again.
    pub fn act(&mut self, job: Job, cx: &mut Context<Self>) {
        let Link::Up { seen, .. } = &self.link else {
            return;
        };
        let api = seen.api.clone();
        let work = cx.background_executor().spawn(async move {
            let done = job(&api)?;
            // So the org list and the way in are right at once, not at the next heartbeat.
            let orgs = api.get::<Orgs>("orgs").map_err(plain)?.orgs;
            Ok::<_, ApiError>((done, orgs, api.get::<Status>("status").map_err(plain)?))
        });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            // Fails only when the dashboard is gone.
            let _ = this.update(cx, |this, cx| match done {
                Ok((shown, orgs, status)) => {
                    if let Link::Up { seen, .. } = &mut this.link {
                        (seen.orgs, seen.status) = (orgs, status);
                    }
                    this.notice = None;
                    this.shown = shown;
                    this.reset(cx);
                }
                Err(refused) => {
                    // A refused value must not stay on the form as if it held, so ask again for what does. What else
                    // was changed is kept when the server says which setting it was.
                    if matches!(this.load, Load::Ready(Data::Policy(_))) {
                        match &refused.field {
                            Some(key) => drop(this.changes.values.remove(key)),
                            None => this.changes.values.clear(),
                        }
                        this.reload(cx);
                    }
                    this.notice = Some(refused);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The server's own settings are saved, and starting at login, which is this app's to do, is set.
    pub fn save_config(&mut self, config: ServerConfig, cx: &mut Context<Self>) {
        let child = matches!(
            &self.link,
            Link::Up {
                host: Host::Child { .. },
                ..
            }
        );
        if child {
            let at_login = (self.computer.start_at_login)(config.start_at_login, cx);
            cx.spawn(async move |this, cx| {
                if let Err(error) = at_login.await {
                    // Fails only when the dashboard is gone.
                    let _ = this.update(cx, |this, cx| {
                        this.problem(format!("Start at login can't be set: {error}"), cx);
                    });
                }
            })
            .detach();
        }
        self.act(
            Arc::new(move |api| {
                api.call::<ServerConfig>(reqwest::Method::PUT, "config", Some(&config))?;
                Ok(Shown::Nothing)
            }),
            cx,
        );
    }
}
