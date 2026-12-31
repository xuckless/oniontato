//! The server the dashboard looks after: its own child process, or one somewhere else.

use std::{
    fs::File,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use oniontato_admin_api::{OrgSummary, Orgs, ServerConfig, Status};

use crate::api::{Answer, Api};

/// How long a server asked to stop is given before it is killed.
const GRACE: Duration = Duration::from_secs(5);

/// The child process. Dropping it stops the server and waits until it has stopped.
pub struct Process {
    child: Child,
    /// When it was asked to stop.
    asked: Option<Instant>,
}

impl Process {
    pub fn new(child: Child) -> Self {
        Self { child, asked: None }
    }

    /// Asks the server to stop, without waiting for it. Asking twice is asking once.
    fn ask(&mut self) {
        if self.asked.is_some() {
            return;
        }
        self.asked = Some(Instant::now());
        // The server stops when this closes: on every system, and also when the dashboard dies without getting here.
        drop(self.child.stdin.take());
        // Not one that has ended already: its number may be another process's by now.
        #[cfg(unix)]
        if matches!(self.child.try_wait(), Ok(None)) {
            let child = rustix::process::Pid::from_child(&self.child);
            // It fails only when the process has just ended.
            let _ = rustix::process::kill_process(child, rustix::process::Signal::TERM);
        }
    }

    /// Whether there is nothing left to wait for: it has ended, or has had its time.
    fn done(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
            || self.asked.is_some_and(|asked| asked.elapsed() >= GRACE)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.ask();
        while !self.done() {
            std::thread::sleep(Duration::from_millis(20));
        }
        // It fails only when the process has already ended.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A server kept on this computer: its program and the folder of its data.
#[derive(Clone, Debug)]
pub struct Here {
    pub program: PathBuf,
    pub data: PathBuf,
}

impl Here {
    /// The server's settings as its folder holds them.
    pub fn config(&self) -> Option<ServerConfig> {
        let json = std::fs::read(self.data.join("server.json")).ok()?;
        serde_json::from_slice(&json).ok()
    }

    pub fn command(&self, subcommand: &str) -> Command {
        let mut command = Command::new(&self.program);
        command
            .arg(subcommand)
            .arg("--data-dir")
            .arg(&self.data)
            .stdin(Stdio::null());
        // CREATE_NO_WINDOW: no console opens beside the dashboard.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        command
    }
}

/// The server's program: beside `dashboard`, the program running this, else on the path.
pub fn program(dashboard: Option<&Path>) -> PathBuf {
    let name = format!("oniontato-server{}", std::env::consts::EXE_SUFFIX);
    dashboard
        .map(|exe| exe.with_file_name(&name))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| name.into())
}

pub enum Host {
    Child { process: Process, here: Here },
    Attached { url: String, token: String },
}

/// What a probe brings back.
pub struct Seen {
    pub api: Arc<Api>,
    pub status: Status,
    pub orgs: Vec<OrgSummary>,
}

// One value for the whole window: its size doesn't matter.
#[allow(clippy::large_enum_variant)]
pub enum Link {
    Off {
        problem: Option<String>,
    },
    Connecting {
        host: Host,
        problem: Option<String>,
    },
    Up {
        host: Host,
        seen: Seen,
    },
    /// A child has been asked to stop and may take a moment.
    Stopping {
        process: Process,
        then: Then,
    },
}

/// What follows once a stopping server has gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    Nothing,
    StartAgain,
}

pub enum LinkEvent {
    Start(Host),
    Reached(Seen),
    Missed(String),
    Exited(String),
    /// The person stops it, to leave it stopped or to start it again.
    Stop(Then),
    /// The stopping child has nothing left to wait for.
    Gone,
}

impl Default for Link {
    fn default() -> Self {
        Self::Off { problem: None }
    }
}

impl Link {
    /// Every transition. A child is asked to stop on the way to `Stopping`; its host is dropped on the way to `Off`,
    /// which waits for it unless it has gone already.
    pub fn on(self, event: LinkEvent) -> Self {
        use LinkEvent::*;
        match (self, event) {
            (_, Start(host)) => Self::Connecting {
                host,
                problem: None,
            },
            (Self::Connecting { host, .. } | Self::Up { host, .. }, Stop(then)) => match host {
                Host::Child { mut process, .. } => {
                    process.ask();
                    Self::Stopping { process, then }
                }
                Host::Attached { .. } => Self::default(),
            },
            (Self::Stopping { process, .. }, Stop(then)) => Self::Stopping { process, then },
            (Self::Stopping { .. }, Gone) => Self::default(),
            (Self::Connecting { host, .. } | Self::Up { host, .. }, Reached(seen)) => {
                Self::Up { host, seen }
            }
            (Self::Connecting { host, .. } | Self::Up { host, .. }, Missed(problem)) => {
                Self::Connecting {
                    host,
                    problem: Some(problem),
                }
            }
            (Self::Connecting { .. } | Self::Up { .. }, Exited(problem)) => Self::Off {
                problem: Some(problem),
            },
            (link @ Self::Off { .. }, Reached(_) | Missed(_) | Exited(_) | Stop(_) | Gone)
            | (link @ Self::Stopping { .. }, Reached(_) | Missed(_) | Exited(_))
            | (link @ (Self::Connecting { .. } | Self::Up { .. }), Gone) => link,
        }
    }

    /// Whether a stopping child has gone, or had its time.
    pub fn stopped(&mut self) -> bool {
        match self {
            Self::Stopping { process, .. } => process.done(),
            _ => false,
        }
    }

    /// Says whether a child has ended by itself, with the end of its log.
    pub fn exited(&mut self) -> Option<String> {
        let (Self::Connecting { host, .. } | Self::Up { host, .. }) = self else {
            return None;
        };
        let Host::Child { process, here } = host else {
            return None;
        };
        let status = process.child.try_wait().ok().flatten()?;
        let log = std::fs::read_to_string(here.data.join(LOG)).unwrap_or_default();
        let lines: Vec<&str> = log.lines().collect();
        let tail = lines[lines.len().saturating_sub(5)..].join("\n");
        Some(format!("The server stopped ({status}).\n{tail}"))
    }

    /// The next look at the server, to run off the main thread. None when there is nothing to look at.
    pub fn probe(&self) -> Option<impl FnOnce() -> Answer<Seen> + Send + use<>> {
        enum Source {
            Known(Arc<Api>),
            Local(Here),
            Typed(String, String),
        }
        let from = match self {
            Self::Off { .. } | Self::Stopping { .. } => return None,
            Self::Up { seen, .. } => Source::Known(seen.api.clone()),
            Self::Connecting {
                host: Host::Child { here, .. },
                ..
            } => Source::Local(here.clone()),
            Self::Connecting {
                host: Host::Attached { url, token },
                ..
            } => Source::Typed(url.clone(), token.clone()),
        };
        Some(move || {
            let api = match from {
                Source::Known(api) => api,
                Source::Typed(url, token) => Arc::new(Api::new(&url, &token)?),
                // The child's admin API: plain HTTP on this computer, with the token the server made.
                Source::Local(here) => {
                    let port = here
                        .config()
                        .and_then(|config| config.listen.rsplit_once(':')?.1.parse::<u16>().ok())
                        .unwrap_or(8443);
                    let output = here
                        .command("admin-token")
                        .output()
                        .map_err(|error| error.to_string())?;
                    if !output.status.success() {
                        return Err("The server hasn't made its admin token yet.".to_owned());
                    }
                    let token = String::from_utf8_lossy(&output.stdout);
                    Arc::new(Api::new(&format!("http://127.0.0.1:{port}"), token.trim())?)
                }
            };
            Ok(Seen {
                status: api.get("status")?,
                orgs: api.get::<Orgs>("orgs")?.orgs,
                api,
            })
        })
    }
}

const LOG: &str = "server.log";

pub fn start(here: Here) -> Answer<Host> {
    let spawn = || -> std::io::Result<Child> {
        std::fs::create_dir_all(&here.data)?;
        let log = File::create(here.data.join(LOG))?;
        here.command("serve")
            .arg("--until-stdin-closes")
            .stdin(Stdio::piped())
            .stdout(log.try_clone()?)
            .stderr(log)
            .spawn()
    };
    let child = spawn().map_err(|error| format!("The server can't be started: {error}"))?;
    Ok(Host::Child {
        process: Process::new(child),
        here,
    })
}

#[cfg(test)]
pub mod tests;
