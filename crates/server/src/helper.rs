//! A way in that the server runs a program for: a Cloudflare quick tunnel or Tailscale Funnel. The server fetches
//! cloudflared (one pinned release, checked before every run), runs it with nothing but what it needs, reads the address
//! it gives, asks that address whether it leads back here, and starts it again when it ends. Nothing runs until the
//! owner has chosen it.

use std::ffi::OsString;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use oniontato_admin_api::tunnel_status::State;
use oniontato_admin_api::{Direct, Tunnel, TunnelStatus, WayChoice, way_choice::Way};
use oniontato_protocol::Ack;
use oniontato_protocol::address::{self, Span};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Notify, mpsc, watch};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::app::{App, asked_to_stop, hex};
use crate::config::Config;
use crate::{Error, reach};

/// The folder in the data folder: the program, its licence, and which process is ours.
const FOLDER: &str = "helpers";
const RUNNING: &str = "running";
const VERSION: &str = "2026.12.2";
/// No release of cloudflared comes near this.
const LARGEST: u64 = 200 * 1024 * 1024;
const DOWNLOAD: Duration = Duration::from_secs(600);
/// Failed tests of an address, or pauses, after which it is called a problem and tried less often.
pub(crate) const PATIENT: u32 = 30;

/// Every system a release is pinned for: its asset at cloudflared's GitHub releases, the SHA-256 of that file and of
/// the program in it (the same file, unless it is an archive). To move to another version, change `VERSION` and every
/// row, from the release's own page.
const PINNED: [(&str, &str, &str, &str, &str); 5] = [
    (
        "linux",
        "x86_64",
        "cloudflared-linux-amd64",
        "758796d8fdea3c095a6899865e50a7a80b99d12d63a6e0e881ac14dcb1da51c2",
        "758796d8fdea3c095a6899865e50a7a80b99d12d63a6e0e881ac14dcb1da51c2",
    ),
    (
        "linux",
        "aarch64",
        "cloudflared-linux-arm64",
        "4dcab96c353485a9b7f3919c2762f2875560553469460c821a696b6f16e2d947",
        "4dcab96c353485a9b7f3919c2762f2875560553469460c821a696b6f16e2d947",
    ),
    (
        "macos",
        "x86_64",
        "cloudflared-darwin-amd64.tgz",
        "f64432dc7b116f78f70853900cc2bb2fd8bc2d9b38acd704b23dcdce2cacfa97",
        "9baf2bba0c2d8e7cf4e78e7a452cd69a045d4c02d4b46e2267d2bb8e5230bbe7",
    ),
    (
        "macos",
        "aarch64",
        "cloudflared-darwin-arm64.tgz",
        "9a01239dc2fbdb1af4b7ea7230db612069ae2e6a2ca4466ee70e18b04b7156e3",
        "fc141a98e7ea45a691b9c5b72fde614b1e5f17bf4ae3e499084a8da6d6595082",
    ),
    (
        "windows",
        "x86_64",
        "cloudflared-windows-amd64.exe",
        "6957105acaf646bd45a85f651057bde93738a7124dc41d6324f8abfe530a7264",
        "6957105acaf646bd45a85f651057bde93738a7124dc41d6324f8abfe530a7264",
    ),
];

/// Where GitHub's releases are, and where they send a download on to.
const RELEASE_HOSTS: [&str; 3] = [
    "github.com",
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];

/// A program to fetch.
#[derive(Clone, Debug)]
pub struct Release {
    /// What it is kept as in the data folder's `helpers`. A file put there beforehand, by an installer, is used as it
    /// is and nothing is fetched.
    pub file: String,
    pub url: String,
    /// SHA-256 of the download, and of the program in it.
    pub download: String,
    pub program: String,
    pub archived: bool,
}

/// What can be run, and what is believed about it. Tests give their own.
#[derive(Clone, Debug)]
pub struct Programs {
    /// None on a system no release is pinned for.
    pub cloudflared: Option<Release>,
    /// Where an installed Tailscale may be.
    pub tailscale: Vec<PathBuf>,
    /// The end of the host in the address each gives.
    pub cloudflare_domain: String,
    pub tailscale_domain: String,
    /// Hosts a download may come from, and be sent on to.
    pub hosts: Vec<String>,
    /// Believed besides the web's authorities.
    pub roots: Vec<Vec<u8>>,
    /// Between two tests of an address, and before a program that ended is started again.
    pub pause: Duration,
}

impl Default for Programs {
    fn default() -> Self {
        let pinned = PINNED
            .iter()
            .find(|row| (row.0, row.1) == (std::env::consts::OS, std::env::consts::ARCH));
        let cloudflared = pinned.map(|&(_, _, asset, download, program)| Release {
            // A name no other program on this computer has.
            file: format!(
                "oniontato-cloudflared-{VERSION}{}",
                std::env::consts::EXE_SUFFIX
            ),
            url: format!(
                "https://github.com/cloudflare/cloudflared/releases/download/{VERSION}/{asset}"
            ),
            download: download.to_owned(),
            program: program.to_owned(),
            archived: asset.ends_with(".tgz"),
        });
        let name = format!("tailscale{}", std::env::consts::EXE_SUFFIX);
        let path = std::env::var_os("PATH").unwrap_or_default();
        // An app started from the desktop often has a short PATH.
        let elsewhere = [
            "/usr/local/bin/tailscale",
            "/opt/homebrew/bin/tailscale",
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            r"C:\Program Files\Tailscale\tailscale.exe",
        ];
        let tailscale = std::env::split_paths(&path)
            .map(|folder| folder.join(&name))
            .chain(elsewhere.map(PathBuf::from))
            .collect();
        Self {
            cloudflared,
            tailscale,
            cloudflare_domain: ".trycloudflare.com".into(),
            tailscale_domain: ".ts.net".into(),
            hosts: RELEASE_HOSTS.map(str::to_owned).to_vec(),
            roots: Vec::new(),
            pause: Duration::from_secs(2),
        }
    }
}

/// What the server holds of this: which way the owner chose, and what may be run.
pub struct Tunnels {
    pub(crate) choice: watch::Sender<Tunnel>,
    /// Set before serving, or the pinned ones are used.
    pub programs: OnceLock<Programs>,
    /// The owner's own addresses changed: ask them again now.
    pub(crate) retest: Notify,
}

impl Tunnels {
    pub(crate) fn new(chosen: Tunnel) -> Self {
        Self {
            choice: watch::Sender::new(chosen),
            programs: OnceLock::new(),
            retest: Notify::new(),
        }
    }

    pub(crate) fn programs(&self) -> &Programs {
        self.programs.get_or_init(Programs::default)
    }
}

/// How each tunnel's program is run and read.
struct Kind {
    tunnel: Tunnel,
    name: &'static str,
    /// Given the server's own address and the folder.
    arguments: fn(&str, &Path) -> Vec<OsString>,
    /// Said once the address is worth asking; else it is asked as soon as it is read.
    ready: Option<&'static str>,
    /// A page it wants the owner to open.
    visit: Option<&'static str>,
    /// What is in a line of its output, and what to tell the owner of it.
    hints: &'static [(&'static str, &'static str)],
}

const KINDS: [Kind; 2] = [
    Kind {
        tunnel: Tunnel::Cloudflare,
        name: "cloudflared",
        // A configuration file of its own, so that none found on this computer changes what it does.
        arguments: |to, folder| {
            let config = folder.join("cloudflared.yml").into_os_string();
            let mut arguments: Vec<OsString> = vec!["tunnel".into(), "--config".into(), config];
            arguments.extend(["--no-autoupdate", "--url", to].map(OsString::from));
            arguments
        },
        ready: Some("Registered tunnel connection"),
        visit: None,
        hints: &[(
            "failed to request quick Tunnel",
            "Cloudflare gave no address. Check this computer's internet connection; the server keeps trying.",
        )],
    },
    Kind {
        tunnel: Tunnel::Tailscale,
        name: "Tailscale Funnel",
        arguments: |to, _| vec!["funnel".into(), to.into()],
        ready: None,
        visit: Some("https://login.tailscale.com/"),
        hints: &[(
            "Access denied",
            "Tailscale wants permission: run `sudo tailscale set --operator=$USER` once, then try again.",
        )],
    },
];

const NOT_INSTALLED: &str = "Tailscale isn't on this computer. Install it from https://tailscale.com/download, sign in, then try again.";
const NOT_SIGNED_IN: &str =
    "Tailscale is here but not signed in. Open it, sign in, then try again.";

/// What one line of a program's output says.
#[derive(Debug, PartialEq, Eq)]
enum Said {
    Address(String),
    Visit(String),
    Ready,
    Hint(&'static str),
    Nothing,
}

fn read(line: &str, kind: &Kind, domain: &str) -> Said {
    if let Some(at) = kind.visit.and_then(|page| line.find(page)) {
        let url = line[at..].split_whitespace().next().unwrap_or_default();
        return Said::Visit(url.to_owned());
    }
    let address = line.match_indices("https://").find_map(|(at, scheme)| {
        let rest = &line[at + scheme.len()..];
        let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':');
        let authority = rest
            .split(|c| !part(c))
            .next()?
            .trim_end_matches(['.', ':']);
        let host = authority.split(':').next()?;
        // Errors name the service that gives addresses, under the same domain.
        (host.ends_with(domain) && !host.starts_with("api."))
            .then(|| format!("https://{authority}"))
    });
    if let Some(address) = address {
        return Said::Address(address);
    }
    if kind.ready.is_some_and(|ready| line.contains(ready)) {
        return Said::Ready;
    }
    kind.hints
        .iter()
        .find(|(needle, _)| line.contains(needle))
        .map_or(Said::Nothing, |(_, hint)| Said::Hint(hint))
}

/// Every outgoing HTTPS request of the server is made by a client built here.
pub(crate) fn client(programs: &Programs) -> reqwest::ClientBuilder {
    // Which cryptography TLS uses has to be said once in a process; saying it again changes nothing.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let builder = reqwest::Client::builder()
        .user_agent("oniontato")
        .connect_timeout(Duration::from_secs(10));
    programs
        .roots
        .iter()
        .filter_map(|der| reqwest::Certificate::from_der(der).ok())
        .fold(builder, reqwest::ClientBuilder::add_root_certificate)
}

fn may_fetch(url: &reqwest::Url, hosts: &[String]) -> bool {
    url.scheme() == "https" && url.host_str().is_some_and(|h| hosts.iter().any(|o| o == h))
}

/// The SHA-256 of a file, as hex. None when there is no file to read.
async fn digest(path: &Path) -> Option<String> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut hash = Sha256::new();
        std::io::copy(&mut std::fs::File::open(path).ok()?, &mut hash).ok()?;
        Some(hex(&hash.finalize()))
    })
    .await
    .ok()
    .flatten()
}

const TAMPERED: &str = "The downloaded program isn't the one expected, so it was deleted and not run. Try again; if it happens again, don't use this way in.";

/// The pinned program, checked: fetched into `folder` unless it is there already.
async fn fetch(programs: &Programs, folder: &Path) -> Result<PathBuf, String> {
    let release = programs.cloudflared.as_ref().ok_or(
        "There is no cloudflared for this kind of computer here. Use Tailscale or your own address.",
    )?;
    let kept = folder.join(&release.file);
    match digest(&kept).await {
        Some(found) if found == release.program => return Ok(kept),
        Some(_) => {
            std::fs::remove_file(&kept).map_err(|e| e.to_string())?;
            return Err(TAMPERED.to_owned());
        }
        None => {}
    }
    let partial = folder.join("download.partial");
    let fetched = download(programs, release, &partial).await;
    let made = match fetched {
        Ok(()) => unpack(release, &partial, folder).await,
        Err(problem) => Err(problem),
    };
    // Gone already when it was the program itself.
    let _ = std::fs::remove_file(&partial);
    made?;
    let licence = format!(
        "cloudflared {VERSION}, by Cloudflare, unchanged, from {}\nUnder the Apache License 2.0:\n\n{}",
        release.url,
        include_str!("../../../licenses/Apache-2.0.txt")
    );
    std::fs::write(folder.join("cloudflared-LICENSE.txt"), licence).map_err(|e| e.to_string())?;
    Ok(kept)
}

async fn download(programs: &Programs, release: &Release, to: &Path) -> Result<(), String> {
    let failed = |error: &dyn std::fmt::Display| {
        format!(
            "cloudflared can't be downloaded ({error}). Check this computer's internet connection."
        )
    };
    let url = reqwest::Url::parse(&release.url).map_err(|e| failed(&e))?;
    let hosts = programs.hosts.clone();
    if !may_fetch(&url, &hosts) {
        return Err(failed(&"its address isn't one of GitHub's"));
    }
    let redirects = reqwest::redirect::Policy::custom(move |next| {
        if next.previous().len() <= 5 && may_fetch(next.url(), &hosts) {
            next.follow()
        } else {
            next.error("sent on to somewhere that isn't GitHub")
        }
    });
    let client = client(programs)
        .redirect(redirects)
        .timeout(DOWNLOAD)
        .build()
        .map_err(|e| failed(&e))?;
    let mut answer = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        // The address it was sent on to carries a short-lived token.
        .map_err(|e| failed(&e.without_url()))?;
    let _ = std::fs::remove_file(to);
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(to).await.map_err(|e| failed(&e))?;
    let (mut hash, mut size) = (Sha256::new(), 0);
    while let Some(chunk) = answer.chunk().await.map_err(|e| failed(&e.without_url()))? {
        size += chunk.len() as u64;
        if size > LARGEST {
            return Err(failed(&"it is far larger than it should be"));
        }
        hash.update(&chunk);
        file.write_all(&chunk).await.map_err(|e| failed(&e))?;
    }
    file.flush().await.map_err(|e| failed(&e))?;
    (hex(&hash.finalize()) == release.download)
        .then_some(())
        .ok_or_else(|| TAMPERED.to_owned())
}

/// Gives the verified program its name and the right to run.
async fn unpack(release: &Release, downloaded: &Path, folder: &Path) -> Result<(), String> {
    let said = |error: std::io::Error| format!("cloudflared can't be saved: {error}");
    let staging = folder.join("unpacked");
    let program = if release.archived {
        std::fs::create_dir_all(&staging).map_err(said)?;
        let status = Command::new("/usr/bin/tar")
            .arg("-xzf")
            .arg(downloaded)
            .arg("-C")
            .arg(&staging)
            .arg("cloudflared")
            .status()
            .await
            .map_err(said)?;
        let program = staging.join("cloudflared");
        if !status.success() || digest(&program).await.as_ref() != Some(&release.program) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(TAMPERED.to_owned());
        }
        program
    } else {
        downloaded.to_owned()
    };
    #[cfg(unix)]
    std::fs::set_permissions(
        &program,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .map_err(said)?;
    std::fs::rename(program, folder.join(&release.file)).map_err(said)?;
    let _ = std::fs::remove_dir_all(staging);
    Ok(())
}

/// A program run with nothing of this server's environment but what it cannot do without.
fn command(program: &Path, keep: &[&str]) -> Command {
    let mut command = Command::new(program);
    command.env_clear().stdin(Stdio::null()).kill_on_drop(true);
    for name in ["SystemRoot", "windir"].iter().chain(keep) {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    // CREATE_NO_WINDOW: no console opens.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

/// The installed Tailscale, when it is signed in.
async fn tailscale(programs: &Programs) -> Result<PathBuf, String> {
    let program = programs
        .tailscale
        .iter()
        .find(|path| path.is_file())
        .ok_or(NOT_INSTALLED)?;
    let status = command(program, &["HOME", "USERPROFILE"])
        .args(["status", "--json"])
        .output();
    let running = timeout(Duration::from_secs(10), status)
        .await
        .ok()
        .and_then(Result::ok)
        .and_then(|out| serde_json::from_slice::<serde_json::Value>(&out.stdout).ok())
        .is_some_and(|status| status["BackendState"] == "Running");
    running
        .then(|| program.clone())
        .ok_or_else(|| NOT_SIGNED_IN.to_owned())
}

/// What tells one process from any other that had or will have its number: when it started. Linux counts that from
/// boot, so the boot is named too. Its command line would not do there: it reads empty for a moment after a start.
async fn identity(pid: u32) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let stat = tokio::fs::read_to_string(format!("/proc/{pid}/stat"))
            .await
            .ok()?;
        // The 22nd field; the second, the name, may hold spaces and ends with the last parenthesis.
        let started = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?;
        let boot = tokio::fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .await
            .ok()?;
        Some(format!("{} {started}", boot.trim()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let number = pid.to_string();
        #[cfg(unix)]
        let mut ask = {
            let mut ask = Command::new("/bin/ps");
            ask.args(["-ww", "-o", "lstart=,command=", "-p", &number]);
            ask
        };
        #[cfg(windows)]
        let mut ask = {
            let query = format!(
                "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={number}'; if ($p) {{ \"$($p.CreationDate) $($p.CommandLine)\" }}"
            );
            let mut ask = Command::new("powershell");
            ask.args(["-NoProfile", "-NonInteractive", "-Command", &query]);
            ask.creation_flags(0x0800_0000);
            ask
        };
        let out = ask.output().await.ok()?;
        let said = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        (!said.is_empty()).then_some(said)
    }
}

/// Notes which process is ours, for the next start to find if this one dies without ending it.
async fn note(folder: &Path, pid: u32) {
    if let Some(identity) = identity(pid).await
        && let Err(error) = std::fs::write(folder.join(RUNNING), format!("{pid}\n{identity}"))
    {
        log::warn!("noting the tunnel's program: {error}");
    }
}

/// Ends the program a server that crashed left running, and only that one.
async fn end_leftover(folder: &Path) {
    let note = folder.join(RUNNING);
    let Ok(noted) = std::fs::read_to_string(&note) else {
        return;
    };
    if let Some((pid, was)) = noted.split_once('\n')
        && let Ok(pid) = pid.parse::<u32>()
        && identity(pid).await.as_deref() == Some(was)
    {
        let number = pid.to_string();
        let (kill, arguments): (&str, &[&str]) = if cfg!(windows) {
            ("taskkill", &["/F", "/PID"])
        } else {
            ("kill", &["-9"])
        };
        match Command::new(kill)
            .args(arguments)
            .arg(&number)
            .status()
            .await
        {
            Ok(status) if status.success() => log::info!("ended a tunnel program left running"),
            _ => log::warn!("a tunnel program left running could not be ended: process {number}"),
        }
    }
    let _ = std::fs::remove_file(note);
}

/// Where the program reaches this server: over this computer, so that its visitors are told apart from it.
fn target(listening: SocketAddr) -> Result<String, String> {
    let ip = match listening.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        ip if ip.is_loopback() => ip,
        _ => {
            return Err(
                "This way in reaches the server over this computer itself. In Server settings, listen on 0.0.0.0."
                    .to_owned(),
            );
        }
    };
    Ok(format!("http://{}", SocketAddr::new(ip, listening.port())))
}

/// Every line of a stream, into `to`.
fn lines(from: impl AsyncRead + Unpin + Send + 'static, to: mpsc::Sender<String>) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(from).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if to.send(line).await.is_err() {
                return;
            }
        }
    });
}

/// One run of the program, until it ends: whether its address ever answered, and why it is over.
async fn once(app: &App, kind: &Kind, listening: SocketAddr, folder: &Path) -> (bool, String) {
    let mut answered = false;
    let ended = async {
        let programs = app.tunnels.programs();
        let to = target(listening)?;
        std::fs::write(folder.join("cloudflared.yml"), "{}\n").map_err(|e| e.to_string())?;
        let (program, keep, domain): (_, &[&str], _) = match kind.tunnel {
            Tunnel::Tailscale => (
                tailscale(programs).await?,
                &["HOME", "USERPROFILE"],
                &programs.tailscale_domain,
            ),
            _ => (
                fetch(programs, folder).await?,
                &[],
                &programs.cloudflare_domain,
            ),
        };
        let mut command = command(&program, keep);
        // A home of its own, where it finds no settings of anybody's.
        if keep.is_empty() {
            command.env("HOME", folder);
        }
        let mut child = command
            .args((kind.arguments)(&to, folder))
            .current_dir(folder)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("{} can't be started: {error}", kind.name))?;
        if let Some(pid) = child.id() {
            note(folder, pid).await;
        }
        let (to_reader, mut output) = mpsc::channel(64);
        if let Some(out) = child.stdout.take() {
            lines(out, to_reader.clone());
        }
        if let Some(err) = child.stderr.take() {
            lines(err, to_reader);
        }
        let http = reach::asker(programs)?;
        let (mut address, mut failures, mut hint) = (None::<String>, 0, None);
        // The address is asked at once when the program says it is ready, else after a while.
        let mut ask_at = Instant::now() + programs.pause * PATIENT;
        loop {
            tokio::select! {
                Some(line) = output.recv() => match read(&line, kind, domain) {
                    Said::Address(found) if address.as_ref() != Some(&found) => {
                        log::info!("{} gave a new address", kind.name);
                        reach::tunnel_address(app, kind.tunnel, &found).await;
                        address = Some(found);
                        if kind.ready.is_none() {
                            ask_at = Instant::now();
                        }
                    }
                    Said::Visit(page) => reach::tunnel_state(app, kind.tunnel, State::Visit(page)),
                    Said::Ready => ask_at = Instant::now(),
                    Said::Hint(found) => hint = Some(found),
                    Said::Address(_) | Said::Nothing => {}
                },
                status = child.wait() => {
                    let status = status.map_err(|error| error.to_string())?;
                    let next = hint.unwrap_or("The server starts it again.");
                    return Err::<(), String>(format!("{} stopped ({status}). {next}", kind.name));
                }
                () = sleep_until(ask_at), if address.is_some() => {
                    let origin = address.as_deref().unwrap_or_default();
                    let pause = match reach::leads_here(&http, origin, &app.key.id()).await {
                        Ok(()) => {
                            reach::tunnel_state(app, kind.tunnel, State::Online(Ack {}));
                            (answered, failures) = (true, 0);
                            programs.pause * PATIENT
                        }
                        Err(why) => {
                            failures += 1;
                            if answered || failures >= PATIENT {
                                let problem = format!(
                                    "{origin} can't be reached from this computer: {why}. The server keeps trying."
                                );
                                reach::tunnel_state(app, kind.tunnel, State::Problem(problem));
                            }
                            programs.pause * if failures >= PATIENT { PATIENT } else { 1 }
                        }
                    };
                    ask_at = Instant::now() + pause;
                }
            }
        }
    };
    let ended: Result<(), String> = ended.await;
    (answered, ended.err().unwrap_or_default())
}

/// Keeps the chosen tunnel's program running, with growing pauses.
async fn kept(app: &App, chosen: Tunnel, listening: SocketAddr, folder: &Path) {
    let Some(kind) = KINDS.iter().find(|kind| kind.tunnel == chosen) else {
        return std::future::pending().await;
    };
    let mut pauses = 1;
    loop {
        reach::tunnel_state(app, chosen, State::Starting(Ack {}));
        let (answered, problem) = once(app, kind, listening, folder).await;
        if answered {
            pauses = 1;
        }
        // What went wrong names the address: Health shows it.
        log::warn!("{} stopped or could not be reached; see Health", kind.name);
        log::debug!("{problem}");
        reach::tunnel_ended(app, chosen, problem);
        sleep(app.tunnels.programs().pause * pauses).await;
        pauses = (pauses * 2).min(PATIENT);
    }
}

/// Follows the owner's choice for as long as the server runs. Ending this ends the program with it.
pub(crate) async fn run(app: Arc<App>, listening: SocketAddr) {
    let folder = Path::new(&app.cfg.data_dir).join(FOLDER);
    if let Err(error) = std::fs::create_dir_all(&folder) {
        log::error!("{error}");
        return;
    }
    end_leftover(&folder).await;
    let mut choice = app.tunnels.choice.subscribe();
    let mut stopping = app.stopping.subscribe();
    loop {
        let chosen = *choice.borrow_and_update();
        reach::tunnel_chosen(&app, chosen);
        tokio::select! {
            () = kept(&app, chosen, listening, &folder) => {}
            changed = choice.changed() => if changed.is_err() { return },
            () = asked_to_stop(&mut stopping) => return,
        }
    }
}

/// Does what the owner clicked, at once, and keeps it for the next start. Nothing changes when it can't be done.
pub async fn choose(app: &App, choice: WayChoice) -> Result<TunnelStatus, Error> {
    let data_dir = Path::new(&app.cfg.data_dir);
    let mut config = Config::load(data_dir)?;
    let mut router = false;
    let chosen = match choice.way {
        Some(Way::Tunnel(tunnel)) => {
            Tunnel::try_from(tunnel).map_err(|_| Error::bad_request("There is no such way in."))?
        }
        Some(Way::Origin(origin)) => {
            let origin = origin.trim().trim_end_matches('/').to_owned();
            if address::span(&origin) != Ok(Span::Anywhere) {
                return Err(Error::bad_request(
                    "Write your address like https://chat.example.com, with nothing after.",
                ));
            }
            if !config.public_origins.contains(&origin) {
                config.0.public_origins.push(origin.clone());
            }
            reach::add_origin(app, origin);
            Tunnel::None
        }
        // The router's outcome decides whether a tunnel runs.
        Some(Way::Anywhere(_)) => {
            router = true;
            Tunnel::None
        }
        None => return Err(Error::bad_request("Choose a way in.")),
    };
    if chosen == Tunnel::Tailscale {
        tailscale(app.tunnels.programs())
            .await
            .map_err(Error::conflict)?;
    }
    config.0.tunnel = chosen as i32;
    if router {
        config.0.direct = Direct::Router as i32;
    } else if config.direct() == Direct::Router {
        config.0.direct = Direct::Off as i32;
    }
    if let Some(private) = choice.keep_address_private {
        config.0.keep_address_private = private;
    }
    config.save()?;
    reach::keep_private(app, config.keep_address_private);
    // Before the tunnel, so that nothing the router says from now on undoes it.
    if !router {
        app.portmap.want(false);
    }
    // A tunnel that already stands in for the router stays, and its address with it.
    let stands_in = router && *app.tunnels.choice.borrow() == Tunnel::Cloudflare;
    if !stands_in {
        // Said here too, so that what was true of the one before is never read as true of this one.
        reach::tunnel_chosen(app, chosen);
        app.tunnels.choice.send_replace(chosen);
    }
    // After it: a router that refuses names the tunnel, which must not be undone here.
    if router {
        app.portmap.want(true);
    }
    Ok(reach::tunnel_status(app))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_an_address_a_page_to_open_or_nothing() {
        let address = |a: &str| Said::Address(a.to_owned());
        for (tunnel, line, said) in [
            (
                Tunnel::Cloudflare,
                "INF |  https://tidy-old-words.trycloudflare.com   |",
                address("https://tidy-old-words.trycloudflare.com"),
            ),
            (
                Tunnel::Cloudflare,
                r#"ERR failed to request quick Tunnel: Post "https://api.trycloudflare.com/tunnel": EOF"#,
                Said::Hint(KINDS[0].hints[0].1),
            ),
            (
                Tunnel::Cloudflare,
                "INF see https://www.cloudflare.com/website-terms/",
                Said::Nothing,
            ),
            (
                Tunnel::Cloudflare,
                "https://trycloudflare.com.evil.example",
                Said::Nothing,
            ),
            (
                Tunnel::Cloudflare,
                "INF Registered tunnel connection connIndex=0",
                Said::Ready,
            ),
            (
                Tunnel::Tailscale,
                "https://box.tail1234.ts.net/",
                address("https://box.tail1234.ts.net"),
            ),
            (
                Tunnel::Tailscale,
                "https://box.tail1234.ts.net:8443",
                address("https://box.tail1234.ts.net:8443"),
            ),
            (
                Tunnel::Tailscale,
                "         https://login.tailscale.com/f/funnel?node=abc",
                Said::Visit("https://login.tailscale.com/f/funnel?node=abc".to_owned()),
            ),
            (
                Tunnel::Tailscale,
                "|-- proxy http://127.0.0.1:8443",
                Said::Nothing,
            ),
        ] {
            let kind = KINDS.iter().find(|k| k.tunnel == tunnel).expect("a row");
            let domain = match tunnel {
                Tunnel::Cloudflare => ".trycloudflare.com",
                _ => ".ts.net",
            };
            assert_eq!(read(line, kind, domain), said, "{line}");
        }
    }

    #[test]
    fn a_download_comes_from_github_over_https_and_nowhere_else() {
        let programs = Programs::default();
        for (url, allowed) in [
            ("https://github.com/cloudflare/cloudflared/releases/x", true),
            ("https://release-assets.githubusercontent.com/a?t=1", true),
            ("https://objects.githubusercontent.com/a", true),
            ("http://github.com/a", false),
            ("https://github.com.evil.example/a", false),
            ("https://raw.githubusercontent.com/a", false),
        ] {
            let url = reqwest::Url::parse(url).expect("an address");
            assert_eq!(may_fetch(&url, &programs.hosts), allowed, "{url}");
        }
        // Where there is a pinned release, it is one of them.
        if let Some(release) = programs.cloudflared {
            let url = reqwest::Url::parse(&release.url).expect("an address");
            assert!(may_fetch(&url, &programs.hosts));
            assert_eq!((release.download.len(), release.program.len()), (64, 64));
        }
    }

    #[test]
    fn a_program_reaches_the_server_over_this_computer() {
        for (listening, to) in [
            ("0.0.0.0:8443", Some("http://127.0.0.1:8443")),
            ("[::]:8443", Some("http://[::1]:8443")),
            ("127.0.0.1:9", Some("http://127.0.0.1:9")),
            ("192.168.1.2:8443", None),
        ] {
            let listening = listening.parse().expect("an address");
            assert_eq!(target(listening).ok().as_deref(), to, "{listening}");
        }
    }

    /// The noted process is ended; one that only has its number, or that nothing was noted of, is left alone.
    #[cfg(unix)]
    #[tokio::test]
    async fn only_the_program_left_running_is_ended() {
        let folder = tempfile::tempdir().expect("a folder");
        let spawn = || {
            Command::new("/bin/sleep")
                .arg("600")
                .kill_on_drop(true)
                .spawn()
                .expect("started")
        };
        let mut other = spawn();
        let pid = other.id().expect("running");
        for noted in [
            format!("{pid}\nsomebody else's"),
            "nonsense".to_owned(),
            String::new(),
        ] {
            std::fs::write(folder.path().join(RUNNING), &noted).expect("written");
            end_leftover(folder.path()).await;
            assert!(other.try_wait().expect("asked").is_none(), "{noted}");
        }
        let mut ours = spawn();
        note(folder.path(), ours.id().expect("running")).await;
        end_leftover(folder.path()).await;
        let status = timeout(Duration::from_secs(30), ours.wait())
            .await
            .expect("ended")
            .expect("waited");
        assert!(!status.success());
        assert!(other.try_wait().expect("asked").is_none());
        assert!(!folder.path().join(RUNNING).exists());
    }
}
