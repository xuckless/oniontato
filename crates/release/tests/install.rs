//! `scripts/install.sh` run for real: releases signed with keys made here, served from this computer, installed into
//! a home folder that is made for the test and has a space in its path.

#![cfg(unix)]

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use oniontato_protocol::sign::{Keys, SEED};
use oniontato_release::sign;

const SCRIPT: &str = include_str!("../../../scripts/install.sh");
const CHECKER: &str = env!("CARGO_BIN_EXE_oniontato-release");
const OS: &str = if cfg!(target_os = "macos") {
    "macos"
} else {
    "linux"
};
const ARCH: &str = std::env::consts::ARCH;
/// What the server sends only half of.
type Cut = Arc<Mutex<Option<String>>>;

fn run(command: &mut Command) {
    let status = command.status().expect("the command starts");
    assert!(status.success(), "{command:?}");
}

fn write(path: &Path, bytes: impl AsRef<[u8]>, mode: u32) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
    fs::write(path, bytes).expect("written");
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("mode");
}

fn serve(root: PathBuf, cut: Cut) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("an address"));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().expect("a stream"));
            let mut request = String::new();
            if reader.read_line(&mut request).is_err() {
                continue;
            }
            let mut header = String::new();
            while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                header.clear();
            }
            let path = request.split(' ').nth(1).unwrap_or_default();
            let (status, body) = match fs::read(root.join(path.trim_start_matches('/'))) {
                Ok(body) => ("200 OK", body),
                Err(_) => ("404 Not Found", Vec::new()),
            };
            let half = cut
                .lock()
                .expect("the cut")
                .as_ref()
                .is_some_and(|name| path.ends_with(name.as_str()));
            let sent = if half { body.len() / 2 } else { body.len() };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            // The script may hang up first.
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body[..sent]);
        }
    });
    address
}

/// A release key: the half ssh-keygen holds, and the half `oniontato-release` checks.
struct Key {
    ssh: PathBuf,
    public: String,
    hybrid: Keys,
}

struct World {
    root: tempfile::TempDir,
    url: String,
    cut: Cut,
    old: Key,
    new: Key,
}

impl World {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a folder");
        let cut = Cut::default();
        let url = serve(root.path().join("site"), Arc::clone(&cut));
        fs::create_dir_all(root.path().join("home dir")).expect("home");
        let key = |name: &str| {
            let ssh = root.path().join(name);
            run(Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-C", "", "-f"])
                .arg(&ssh));
            let public = fs::read_to_string(ssh.with_extension("pub")).expect("public");
            let mut seed = [0; SEED];
            getrandom::getrandom(&mut seed).expect("randomness");
            Key {
                ssh,
                public: public.trim().to_owned(),
                hybrid: Keys::from_seed(&seed).expect("a seed"),
            }
        };
        let (old, new) = (key("old"), key("new"));
        Self {
            root,
            url,
            cut,
            old,
            new,
        }
    }

    fn home(&self) -> PathBuf {
        self.root.path().join("home dir")
    }

    fn script(&self, keys: &Key) -> String {
        SCRIPT
            .replace("https://github.com/xuckless/oniontato/releases", &self.url)
            .replace("@SSH_KEY@", &keys.public)
            .replace("@HYBRID_KEY@", &STANDARD.encode(keys.hybrid.public()))
    }

    fn folder(&self, version: &str) -> PathBuf {
        self.root.path().join(format!("site/download/v{version}"))
    }

    /// Both archives of `version`, whose installer holds `carries`, signed with `signed`, as the newest release.
    fn publish(&self, version: &str, signed: &Key, carries: &Key) {
        let folder = self.folder(version);
        for (name, title, programs) in [
            ("app", "Oniontato", &["oniontato"][..]),
            (
                "server",
                "Oniontato Server",
                &["oniontato-dashboard", "oniontato-server"],
            ),
        ] {
            let files = self.root.path().join(format!("build/{version}/{name}"));
            let programs_in = match OS {
                "macos" => files.join(format!("{title}.app/Contents/MacOS")),
                _ => files.clone(),
            };
            for program in programs {
                write(
                    &programs_in.join(program),
                    format!("#!/bin/sh\necho {version}\n"),
                    0o755,
                );
            }
            write(&files.join("icon.svg"), "<svg/>", 0o644);
            fs::copy(CHECKER, files.join("oniontato-release")).expect("the checker");
            fs::create_dir_all(&folder).expect("folder");
            run(Command::new("tar")
                .arg("-czf")
                .arg(folder.join(format!("oniontato-{name}-{version}-{OS}-{ARCH}.tar.gz")))
                .arg("-C")
                .arg(&files)
                .arg("."));
        }
        write(&folder.join("install.sh"), self.script(carries), 0o644);
        self.seal(version, signed);
    }

    /// Writes the list of what the folder of `version` holds now, and signs it.
    fn seal(&self, version: &str, signed: &Key) {
        let folder = self.folder(version);
        let mut names: Vec<PathBuf> = fs::read_dir(&folder)
            .expect("folder")
            .map(|entry| entry.expect("entry").path())
            .filter(|path| !path.to_string_lossy().contains("SHA256SUMS"))
            .collect();
        names.sort();
        let list = Command::new(CHECKER)
            .args(["list", version, "2026-12-31"])
            .args(names)
            .output()
            .expect("the list");
        assert!(list.status.success());
        self.sign(version, &list.stdout, signed);
        self.newest(version);
    }

    /// Offers the list of `version` as the newest.
    fn newest(&self, version: &str) {
        let to = self.root.path().join("site/latest/download");
        fs::create_dir_all(&to).expect("folder");
        for file in ["SHA256SUMS", "SHA256SUMS.sig", "SHA256SUMS.hybrid"] {
            fs::copy(self.folder(version).join(file), to.join(file)).expect("copied");
        }
    }

    fn sign(&self, version: &str, list: &[u8], signed: &Key) {
        let folder = self.folder(version);
        write(&folder.join("SHA256SUMS"), list, 0o644);
        let _ = fs::remove_file(folder.join("SHA256SUMS.sig"));
        run(Command::new("ssh-keygen")
            .args(["-q", "-Y", "sign", "-n", "oniontato-release", "-f"])
            .arg(&signed.ssh)
            .arg(folder.join("SHA256SUMS"))
            .stderr(Stdio::null()));
        let hybrid = sign(&signed.hybrid, list).expect("signed");
        write(&folder.join("SHA256SUMS.hybrid"), hybrid, 0o644);
    }

    /// `sh` with these arguments, `input` on its standard input, and nothing of this computer's own settings.
    fn sh(&self, args: &[&str], input: &str, path: &str) -> (bool, String) {
        let mut child = Command::new("sh")
            .args(args)
            .env_clear()
            .env("HOME", self.home())
            .env("PATH", path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("sh");
        // A script that stops early closes its input.
        let _ = child
            .stdin
            .take()
            .expect("input")
            .write_all(input.as_bytes());
        let done = child.wait_with_output().expect("sh ends");
        let said = [done.stdout, done.stderr].concat();
        (
            done.status.success(),
            String::from_utf8_lossy(&said).into_owned(),
        )
    }

    /// The command the download page shows: the script piped in.
    fn web(&self, keys: &Key, args: &[&str]) -> (bool, String) {
        let args = [&["-s", "--"], args].concat();
        self.sh(&args, &self.script(keys), "/usr/bin:/bin")
    }

    /// The folder an install of `name` keeps its own things in.
    fn dest(&self, name: &str) -> PathBuf {
        let under = match OS {
            "macos" => "Library/Application Support",
            _ => ".local/share",
        };
        self.home().join(under).join("oniontato").join(name)
    }

    /// The copy of the installer that an install keeps.
    fn kept(&self, name: &str, args: &[&str]) -> (bool, String) {
        let script = self.dest(name).join("install.sh");
        let script = script.to_string_lossy();
        let args = [&[&*script, name], args].concat();
        self.sh(&args, "", "/usr/bin:/bin")
    }

    fn installed(&self, name: &str) -> Option<String> {
        let version = fs::read_to_string(self.dest(name).join("VERSION")).ok()?;
        version.split(' ').next().map(str::to_owned)
    }

    /// Nothing half done is left beside the installs.
    fn tidy(&self) -> bool {
        let folder = self.dest("app");
        fs::read_dir(folder.parent().expect("a folder")).map_or(true, |entries| {
            entries
                .flatten()
                .all(|entry| ["app", "server"].contains(&&*entry.file_name().to_string_lossy()))
        })
    }
}

#[track_caller]
fn expect(
    world: &World,
    name: &str,
    step: &str,
    ran: (bool, String),
    ok: bool,
    says: &str,
    version: Option<&str>,
) {
    let (good, said) = ran;
    assert_eq!(good, ok, "{step}: {said}");
    assert!(said.contains(says), "{step}: wanted {says:?} in: {said}");
    assert_eq!(world.installed(name).as_deref(), version, "{step}: {said}");
    assert!(world.tidy(), "{step}: something half done is left");
}

#[test]
fn install_update_and_remove_both() {
    let world = World::new();
    let key = &world.old;
    for name in ["app", "server"] {
        world.publish("1.9.0", key, key);
        let first = world.web(key, &[name]);
        expect(
            &world,
            name,
            "first install",
            first,
            true,
            "released 2026-12-31",
            Some("1.9.0"),
        );
        expect(
            &world,
            name,
            "twice",
            world.web(key, &[name]),
            true,
            "Nothing was changed",
            Some("1.9.0"),
        );
        // Ten is newer than nine: the numbers are compared as numbers.
        world.publish("1.10.0", key, key);
        let update = world.kept(name, &["--update"]);
        expect(
            &world,
            name,
            "update",
            update,
            true,
            "1.10.0 is installed",
            Some("1.10.0"),
        );
        world.publish("1.9.0", key, key);
        let back = world.kept(name, &["--update"]);
        expect(
            &world,
            name,
            "an older one offered",
            back,
            false,
            "older than the installed",
            Some("1.10.0"),
        );
        let asked = world.kept(name, &["--version", "1.9.0"]);
        expect(
            &world,
            name,
            "an older one asked for",
            asked,
            true,
            "is older than 1.10.0",
            Some("1.9.0"),
        );
        let none = world.kept(name, &["--version", "3.0.0"]);
        expect(
            &world,
            name,
            "no such release",
            none,
            false,
            "could not download",
            Some("1.9.0"),
        );
        let odd = world.kept(name, &["--version", "../.."]);
        expect(
            &world,
            name,
            "not a version",
            odd,
            false,
            "not a version",
            Some("1.9.0"),
        );
    }

    if OS == "linux" {
        let share = world.home().join(".local/share");
        let entry = fs::read_to_string(share.join("applications/com.oniontato.oniontato.desktop"))
            .expect("entry");
        let program = world.dest("app").join("oniontato");
        assert!(
            entry.contains(&format!("Exec=\"{}\" %u", program.display())),
            "{entry}"
        );
        assert!(
            entry.contains("MimeType=x-scheme-handler/oniontato;"),
            "{entry}"
        );
        assert!(
            share
                .join("icons/hicolor/scalable/apps/com.oniontato.oniontato.svg")
                .exists()
        );
        // What the app itself adds while it runs.
        let start = world.home().join(".config/autostart/Oniontato.desktop");
        write(&start, format!("Exec={}\n", program.display()), 0o644);
        write(
            &share.join("applications/com.oniontato.oniontato-handler.desktop"),
            "x",
            0o644,
        );
        write(
            &world.home().join(".config/mimeapps.list"),
            "[Default Applications]\nx-scheme-handler/oniontato=com.oniontato.oniontato-handler.desktop;\nx-scheme-handler/https=browser.desktop;\n",
            0o644,
        );
    }

    let data = |id: &str| match OS {
        "macos" => world.home().join("Library/Application Support").join(id),
        _ => world.home().join(".local/share").join(id),
    };
    let (app_data, server_data) = (
        data("com.oniontato.oniontato"),
        data("com.oniontato.dashboard"),
    );
    write(&app_data.join("account"), "kept", 0o600);
    write(&server_data.join("server/oniontato.db"), "kept", 0o600);

    let gone = world.kept("app", &["--uninstall"]);
    assert!(
        gone.0 && gone.1.contains("Your data was kept"),
        "{}",
        gone.1
    );
    assert!(gone.1.contains(&*app_data.to_string_lossy()), "{}", gone.1);
    assert!(app_data.join("account").exists() && !world.dest("app").exists());
    let again = world.web(key, &["app", "--uninstall"]);
    assert!(
        again.0 && again.1.contains("is not installed"),
        "{}",
        again.1
    );
    if OS == "linux" {
        assert!(
            !world
                .home()
                .join(".config/autostart/Oniontato.desktop")
                .exists()
        );
        let list = fs::read_to_string(world.home().join(".config/mimeapps.list")).expect("list");
        assert!(
            !list.contains("oniontato") && list.contains("browser.desktop"),
            "{list}"
        );
        let apps = world.home().join(".local/share/applications");
        assert!(
            !apps
                .join("com.oniontato.oniontato-handler.desktop")
                .exists()
        );
        assert!(
            apps.join("com.oniontato.dashboard.desktop").exists(),
            "the server stays"
        );
    }

    let wiped = world.kept("server", &["--uninstall", "--delete-data"]);
    assert!(
        wiped.0 && wiped.1.contains("its data are removed"),
        "{}",
        wiped.1
    );
    assert!(
        !server_data.exists() && app_data.join("account").exists(),
        "only its own data"
    );
}

const SYSTEM: &str = "/usr/bin:/bin";
/// Does the damage, and says which PATH the update then runs with.
type Spoil = fn(&World) -> String;

fn archive() -> String {
    format!("oniontato-app-1.1.0-{OS}-{ARCH}.tar.gz")
}

fn sums(world: &World) -> String {
    fs::read_to_string(world.folder("1.1.0").join("SHA256SUMS")).expect("sums")
}

fn latest(world: &World, file: &str) -> PathBuf {
    world.root.path().join("site/latest/download").join(file)
}

/// The newest list as somebody who holds the keys would never make it.
fn publish_list(world: &World, list: String) -> String {
    world.sign("1.1.0", list.as_bytes(), &world.old);
    world.newest("1.1.0");
    SYSTEM.to_owned()
}

fn cut(world: &World, name: String) -> String {
    *world.cut.lock().expect("the cut") = Some(name);
    SYSTEM.to_owned()
}

/// What is done to release 1.1.0, or to this computer, before 1.0.0 is asked to update to it.
#[test]
fn a_failed_update_leaves_what_was_there() {
    let cases: [(&str, Spoil, &str); 14] = [
        (
            "a changed archive",
            |w| {
                write(&w.folder("1.1.0").join(archive()), "not it", 0o644);
                SYSTEM.to_owned()
            },
            "does not match the signed list",
        ),
        ("a cut archive", |w| cut(w, archive()), "download of"),
        (
            "a cut list",
            |w| cut(w, "latest/download/SHA256SUMS".into()),
            "could not download the list",
        ),
        (
            "a changed list",
            |w| {
                let changed = sums(w).replace("2026-12-31", "2027-01-01");
                write(&latest(w, "SHA256SUMS"), changed, 0o644);
                SYSTEM.to_owned()
            },
            "not signed with the key",
        ),
        (
            "signed by somebody else",
            |w| {
                w.publish("1.1.0", &w.new, &w.new);
                SYSTEM.to_owned()
            },
            "not signed with the key",
        ),
        (
            "only the classical signature right",
            |w| {
                let forged = sign(&w.new.hybrid, sums(w).as_bytes()).expect("signed");
                write(&latest(w, "SHA256SUMS.hybrid"), forged, 0o644);
                SYSTEM.to_owned()
            },
            "not signed with the key",
        ),
        (
            "no second signature",
            |w| {
                fs::remove_file(latest(w, "SHA256SUMS.hybrid")).expect("removed");
                SYSTEM.to_owned()
            },
            "second signature",
        ),
        (
            "a name with a folder",
            |w| publish_list(w, format!("{}{}  ../x\n", sums(w), "0".repeat(64))),
            "can not be read",
        ),
        (
            "a name twice",
            |w| {
                let list = sums(w);
                let line = list.lines().nth(1).expect("a line").to_owned();
                publish_list(w, format!("{list}{line}\n"))
            },
            "can not be read",
        ),
        (
            "a version that can't be read",
            |w| publish_list(w, sums(w).replace("oniontato 1.1.0", "oniontato 1.1")),
            "version that can't be read",
        ),
        (
            "no build for this system",
            |w| publish_list(w, sums(w).replace(&archive(), "other.tar.gz")),
            "no build for this system",
        ),
        (
            "no space",
            |w| {
                let bin = w.root.path().join("full");
                let tar = "#!/bin/sh\necho 'No space left on device' >&2\nexit 2\n";
                write(&bin.join("tar"), tar, 0o755);
                format!("{}:{SYSTEM}", bin.display())
            },
            "could not unpack",
        ),
        (
            "no write access",
            |w| {
                let folder = w.dest("app").parent().expect("a folder").to_path_buf();
                fs::set_permissions(folder, fs::Permissions::from_mode(0o555)).expect("mode");
                SYSTEM.to_owned()
            },
            "can't write",
        ),
        (
            "stopped between two renames, and then no release",
            |w| {
                let dest = w.dest("app");
                fs::rename(&dest, dest.with_extension("old")).expect("renamed");
                fs::remove_file(w.folder("1.1.0").join(archive())).expect("removed");
                SYSTEM.to_owned()
            },
            "download of",
        ),
    ];
    for (name, spoil, says) in cases {
        let world = World::new();
        let key = &world.old;
        world.publish("1.0.0", key, key);
        assert!(world.web(key, &["app"]).0);
        world.publish("1.1.0", key, key);
        let path = spoil(&world);
        // The copy that was kept, wherever a stopped run left it.
        let dest = world.dest("app");
        let kept = [dest.clone(), dest.with_extension("old")]
            .map(|folder| folder.join("install.sh"))
            .into_iter()
            .find(|script| script.exists())
            .expect("the kept installer");
        let script = match kept.starts_with(&dest) {
            true => kept.to_string_lossy().into_owned(),
            false => {
                let copy = world.root.path().join("copy.sh");
                fs::copy(&kept, &copy).expect("copied");
                copy.to_string_lossy().into_owned()
            }
        };
        let ran = world.sh(&[&script, "app", "--update"], "", &path);
        let folder = dest.parent().expect("a folder");
        fs::set_permissions(folder, fs::Permissions::from_mode(0o755)).expect("mode");
        expect(&world, "app", name, ran, false, says, Some("1.0.0"));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn nothing_is_changed_under_a_running_program() {
    let world = World::new();
    let key = &world.old;
    world.publish("1.0.0", key, key);
    assert!(world.web(key, &["server"]).0);
    world.publish("1.1.0", key, key);
    let server = world.dest("server").join("oniontato-server");
    fs::copy("/bin/sleep", &server).expect("a program");
    let mut running = Command::new(&server).arg("600").spawn().expect("started");
    for args in [&["--update"][..], &["--uninstall", "--delete-data"]] {
        let ran = world.kept("server", args);
        expect(
            &world,
            "server",
            args[0],
            ran,
            false,
            "is running",
            Some("1.0.0"),
        );
    }
    running.kill().expect("stopped");
    running.wait().expect("ended");
    let ran = world.kept("server", &["--update"]);
    expect(
        &world,
        "server",
        "once stopped",
        ran,
        true,
        "is installed",
        Some("1.1.0"),
    );
}

#[test]
fn a_new_key_arrives_through_a_release_signed_with_the_old_one() {
    for skips in [false, true] {
        let world = World::new();
        let (old, new) = (&world.old, &world.new);
        world.publish("1.0.0", old, old);
        assert!(world.web(old, &["app"]).0);
        // The bridge is signed with the old key and carries the new one.
        world.publish("1.1.0", old, new);
        if !skips {
            let ran = world.kept("app", &["--update"]);
            expect(
                &world,
                "app",
                "bridge",
                ran,
                true,
                "is installed",
                Some("1.1.0"),
            );
        }
        world.publish("1.2.0", new, new);
        if skips {
            let ran = world.kept("app", &["--update"]);
            expect(
                &world,
                "app",
                "skipped",
                ran,
                false,
                "missed the release that carries the new one",
                Some("1.0.0"),
            );
            let ran = world.kept("app", &["--version", "1.1.0"]);
            expect(
                &world,
                "app",
                "bridge after all",
                ran,
                true,
                "is installed",
                Some("1.1.0"),
            );
        }
        let ran = world.kept("app", &["--update"]);
        expect(
            &world,
            "app",
            "after the bridge",
            ran,
            true,
            "is installed",
            Some("1.2.0"),
        );
    }
}

#[test]
fn a_script_that_was_cut_short_runs_nothing() {
    let world = World::new();
    let key = &world.old;
    world.publish("1.0.0", key, key);
    let script = world.script(key);
    let end = script.len() - 1;
    let last_line = script.trim_end().rfind('\n').expect("lines") + 1;
    let cuts = (1..40).map(|part| end * part / 40).chain(last_line..end);
    for cut in cuts {
        let mut at = cut;
        while !script.is_char_boundary(at) {
            at -= 1;
        }
        world.sh(&["-s", "--", "app"], &script[..at], "/usr/bin:/bin");
        let left: Vec<_> = fs::read_dir(world.home())
            .expect("home")
            .flatten()
            .collect();
        assert!(left.is_empty(), "cut at {at}: {left:?}");
    }
}

#[test]
fn an_unpublished_copy_and_odd_words_are_refused() {
    let world = World::new();
    for (args, says) in [
        (&["app"][..], "no release key"),
        (&[], "say what to install"),
        (&["phone"], "not understood"),
        (&["app", "--update"], "no release key"),
    ] {
        let args = [&["-s", "--"], args].concat();
        let (ok, said) = world.sh(&args, SCRIPT, "/usr/bin:/bin");
        assert!(!ok && said.contains(says), "{args:?}: {said}");
    }
    assert_eq!(fs::read_dir(world.home()).expect("home").count(), 0);
}
