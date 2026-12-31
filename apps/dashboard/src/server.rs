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

/// The child process. Dropping it stops the server.
pub struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        // The server stops when this closes: on every system, and also when the dashboard dies without getting here.
        drop(self.0.stdin.take());
        // Asked first. Not one that has ended already: its number may be another process's by now.
        #[cfg(unix)]
        if matches!(self.0.try_wait(), Ok(None)) {
            let child = rustix::process::Pid::from_child(&self.0);
            // It fails only when the process has just ended.
            let _ = rustix::process::kill_process(child, rustix::process::Signal::TERM);
        }
        let until = Instant::now() + GRACE;
        while matches!(self.0.try_wait(), Ok(None)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        // It fails only when the process has already ended.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A server kept on this computer: its program and the folder of its data.
#[derive(Clone, Debug)]
pub struct Here {
    pub program: PathBuf,
    pub data: PathBuf,
}

impl Here {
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

pub enum Link {
    Off { problem: Option<String> },
    Connecting { host: Host, problem: Option<String> },
    Up { host: Host, seen: Seen },
}

pub enum LinkEvent {
    Start(Host),
    Reached(Seen),
    Missed(String),
    Exited(String),
    Stop,
}

impl Default for Link {
    fn default() -> Self {
        Self::Off { problem: None }
    }
}

impl Link {
    /// Every transition. The host is dropped, and a child stopped, on the way to `Off`.
    pub fn on(self, event: LinkEvent) -> Self {
        use LinkEvent::*;
        match (self, event) {
            (_, Start(host)) => Self::Connecting {
                host,
                problem: None,
            },
            (_, Stop) => Self::default(),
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
            (off @ Self::Off { .. }, Reached(_) | Missed(_) | Exited(_)) => off,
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
        let status = process.0.try_wait().ok().flatten()?;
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
            Self::Off { .. } => return None,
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
                    let port = std::fs::read(here.data.join("server.json"))
                        .ok()
                        .and_then(|json| serde_json::from_slice::<ServerConfig>(&json).ok())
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
        process: Process(child),
        here,
    })
}

#[cfg(test)]
mod tests;
