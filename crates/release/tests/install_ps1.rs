//! `scripts/install.ps1` run for real by Windows PowerShell 5.1: releases signed with keys made here, served from this
//! computer, installed under folders made for the test. `APPDATA` and `LOCALAPPDATA` point there. The registry can't
//! be pointed elsewhere, so the script's two places in it are swapped for a key of this test's own, which goes after.

#![cfg(windows)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use oniontato_release::sign;

mod common;
use common::{CHECKER, Key, World, run, write};

const SCRIPT: &str = include_str!("../../../scripts/install.ps1");

/// The test's own key under `HKCU\Software`, gone when the test ends, however it ends.
struct Registry(String);

impl Registry {
    fn new() -> Self {
        Self(format!("OniontatoInstallTest-{}", std::process::id()))
    }

    fn reg(&self, args: &[&str], under: &str) -> bool {
        Command::new("reg")
            .arg(args[0])
            .arg(format!("HKCU\\Software\\{}{under}", self.0))
            .args(&args[1..])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("reg")
            .success()
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        self.reg(&["delete", "/f"], "");
    }
}

/// A program that is killed with the test.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `from` must be there: a script that changed must never be left pointing at the real places.
fn swap(script: &str, from: &str, to: &str) -> String {
    assert!(script.contains(from), "the script no longer holds {from}");
    script.replace(from, to)
}

fn script(world: &World, registry: &Registry, keys: &Key) -> String {
    let own = format!("'HKCU:\\Software\\{}\\", registry.0);
    let swaps = [
        (
            "https://github.com/xuckless/oniontato/releases",
            world.url.clone(),
        ),
        ("@SSH_KEY@", keys.public.clone()),
        ("@HYBRID_KEY@", STANDARD.encode(keys.hybrid.public())),
        (
            "$scheme = 'HKCU:\\Software\\Classes\\oniontato'",
            format!("$scheme = {own}Classes\\oniontato'"),
        ),
        (
            "$runKey = 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run'",
            format!("$runKey = {own}Run'"),
        ),
    ];
    swaps.iter().fold(SCRIPT.to_owned(), |script, (from, to)| {
        swap(&script, from, to)
    })
}

fn archive(name: &str, version: &str) -> String {
    format!("oniontato-{name}-{version}-windows-x86_64.zip")
}

/// Both archives of `version`, whose installer holds `carries`, signed with `signed`, as the newest release and as
/// what the page's command gets.
fn publish(world: &World, registry: &Registry, version: &str, signed: &Key, carries: &Key) {
    let folder = world.folder(version);
    fs::create_dir_all(&folder).expect("folder");
    let system = std::env::var("SystemRoot").expect("SystemRoot");
    for (name, programs) in [
        ("app", &["oniontato.exe"][..]),
        (
            "server",
            &["oniontato-dashboard.exe", "oniontato-server.exe"],
        ),
    ] {
        let files = world.root.path().join(format!("build/{version}/{name}"));
        for file in programs.iter().chain(&["oniontato.ico"]) {
            write(&files.join(file), version);
        }
        fs::copy(CHECKER, files.join("oniontato-release.exe")).expect("the checker");
        // The system's own tar writes zips; another one earlier in the path may not.
        run(Command::new(format!("{system}\\System32\\tar.exe"))
            .arg("-a")
            .arg("-cf")
            .arg(folder.join(archive(name, version)))
            .arg("-C")
            .arg(&files)
            .args(programs)
            .args(["oniontato.ico", "oniontato-release.exe"]));
    }
    let script = script(world, registry, carries);
    write(&folder.join("install.ps1"), &script);
    world.seal(version, signed);
    write(
        &world.root.path().join("site/latest/download/install.ps1"),
        script,
    );
}

fn local(world: &World) -> PathBuf {
    world.root.path().join("home dir").join("Local")
}

fn roaming(world: &World) -> PathBuf {
    world.root.path().join("home dir/Roaming")
}

fn dest(world: &World, name: &str) -> PathBuf {
    // Written as Windows and the app write it: the installer compares it with what is in the registry.
    local(world).join("Programs").join("Oniontato").join(name)
}

/// Windows PowerShell 5.1, with the test's folders as the person's.
fn powershell(world: &World, args: &[&str]) -> (bool, String) {
    let system = std::env::var("SystemRoot").expect("SystemRoot");
    let path = std::env::var("PATH").expect("PATH");
    let done = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
        ])
        .args(args)
        .current_dir(world.root.path())
        .env("APPDATA", roaming(world))
        .env("LOCALAPPDATA", local(world))
        // As the person's own computer has it: the client that comes with Windows first.
        .env("PATH", format!("{system}\\System32\\OpenSSH;{path}"))
        // Inherited from a newer PowerShell, this hides 5.1's own modules from it.
        .env_remove("PSModulePath")
        .stdin(Stdio::null())
        .output()
        .expect("powershell");
    let said = [done.stdout, done.stderr].concat();
    (
        done.status.success(),
        String::from_utf8_lossy(&said).into_owned(),
    )
}

/// The command the download page shows, with this computer in GitHub's place.
fn web(world: &World, name: &str) -> (bool, String) {
    let url = &world.url;
    let command =
        format!("& ([scriptblock]::Create((irm {url}/latest/download/install.ps1))) {name}");
    powershell(world, &["-Command", &command])
}

/// The copy of the installer that an install keeps.
fn kept(world: &World, name: &str, args: &[&str]) -> (bool, String) {
    let script = dest(world, name).join("install.ps1");
    let script = script.to_string_lossy();
    powershell(world, &[&["-File", &*script, name], args].concat())
}

fn installed(world: &World, name: &str) -> Option<String> {
    let version = fs::read_to_string(dest(world, name).join("VERSION")).ok()?;
    version.split(' ').next().map(str::to_owned)
}

/// PowerShell breaks its error text into lines as it likes, so blanks are not compared.
fn says(said: &str, part: &str) -> bool {
    let bare = |text: &str| text.split_whitespace().collect::<String>();
    bare(said).contains(&bare(part))
}

#[track_caller]
fn expect(
    world: &World,
    name: &str,
    step: &str,
    ran: (bool, String),
    ok: bool,
    part: &str,
    version: Option<&str>,
) {
    let (good, said) = ran;
    assert_eq!(good, ok, "{step}: {said}");
    assert!(says(&said, part), "{step}: wanted {part:?} in: {said}");
    assert_eq!(installed(world, name).as_deref(), version, "{step}: {said}");
    let parent = dest(world, name);
    let left = fs::read_dir(parent.parent().expect("a folder"))
        .expect("folder")
        .flatten()
        .any(|entry| entry.file_name().to_string_lossy().contains('.'));
    assert!(!left, "{step}: something half done is left");
}

fn exists(path: &Path) -> bool {
    path.try_exists().expect("looked")
}

/// One test, as the runs share the registry key.
#[test]
fn windows_install_update_refuse_and_remove() {
    let world = World::new();
    let registry = Registry::new();
    let old = &world.old;
    let menu = roaming(&world).join("Microsoft/Windows/Start Menu/Programs");
    fs::create_dir_all(&menu).expect("the Start menu");
    fs::create_dir_all(local(&world)).expect("folder");
    let app =
        |step, ran, ok, part, version| expect(&world, "app", step, ran, ok, part, Some(version));

    publish(&world, &registry, "1.9.0", old, old);
    app(
        "the page's command",
        web(&world, "app"),
        true,
        "released 2026-12-31",
        "1.9.0",
    );
    assert!(exists(&menu.join("Oniontato.lnk")));
    assert!(registry.reg(&["query"], "\\Classes\\oniontato\\shell\\open\\command"));
    app(
        "twice",
        web(&world, "app"),
        true,
        "Nothing was changed",
        "1.9.0",
    );

    publish(&world, &registry, "1.10.0", old, old);
    app(
        "update",
        kept(&world, "app", &["--update"]),
        true,
        "1.10.0 is installed",
        "1.10.0",
    );
    publish(&world, &registry, "1.9.0", old, old);
    app(
        "an older one offered",
        kept(&world, "app", &["--update"]),
        false,
        "older than the installed",
        "1.10.0",
    );
    let asked = kept(&world, "app", &["--version", "1.9.0"]);
    app(
        "an older one asked for",
        asked,
        true,
        "is older than 1.10.0",
        "1.9.0",
    );

    type Spoil = fn(&World, &Registry);
    let spoils: [(&str, Spoil, &str); 3] = [
        (
            "a changed archive",
            |w, _| write(&w.folder("1.10.0").join(archive("app", "1.10.0")), "not it"),
            "does not match the signed list",
        ),
        (
            "signed by somebody else",
            |w, registry| publish(w, registry, "1.10.0", &w.new, &w.new),
            "not signed with the key",
        ),
        (
            "only the classical signature right",
            |w, _| {
                let list = fs::read(w.folder("1.10.0").join("SHA256SUMS")).expect("sums");
                let forged = sign(&w.new.hybrid, &list).expect("signed");
                write(
                    &w.root.path().join("site/latest/download/SHA256SUMS.hybrid"),
                    forged,
                );
            },
            "not signed with the key",
        ),
    ];
    for (step, spoil, part) in spoils {
        publish(&world, &registry, "1.10.0", old, old);
        spoil(&world, &registry);
        app(
            step,
            kept(&world, "app", &["--update"]),
            false,
            part,
            "1.9.0",
        );
    }

    // A running program of the server's: any of ours that waits will do.
    publish(&world, &registry, "1.10.0", old, old);
    let server =
        |step, ran, ok, part, version| expect(&world, "server", step, ran, ok, part, version);
    server(
        "the server",
        web(&world, "server"),
        true,
        "is installed",
        Some("1.10.0"),
    );
    publish(&world, &registry, "1.11.0", old, old);
    let program = dest(&world, "server").join("oniontato-server.exe");
    fs::copy(CHECKER, &program).expect("a program");
    let running = Running(
        Command::new(&program)
            .arg("keygen")
            .arg(world.root.path().join("never-made"))
            .stdin(Stdio::piped())
            .spawn()
            .expect("started"),
    );
    for args in [&["--update"][..], &["--uninstall", "--delete-data"]] {
        server(
            args[0],
            kept(&world, "server", args),
            false,
            "is running",
            Some("1.10.0"),
        );
    }
    drop(running);
    server(
        "once stopped",
        kept(&world, "server", &["--update"]),
        true,
        "is installed",
        Some("1.11.0"),
    );

    let app_data = roaming(&world).join("com.oniontato.oniontato/account");
    let server_data = roaming(&world).join("com.oniontato.dashboard/server/oniontato.db");
    write(&app_data, "kept");
    write(&server_data, "kept");
    // What the app itself adds when somebody asks it to start at login.
    let started = dest(&world, "app").join("oniontato.exe");
    let value = [
        "add",
        "/v",
        "Oniontato",
        "/d",
        &started.to_string_lossy(),
        "/f",
    ];
    assert!(registry.reg(&value, "\\Run"));

    let gone = kept(&world, "app", &["--uninstall"]);
    assert!(gone.0 && says(&gone.1, "Your data was kept"), "{}", gone.1);
    assert!(exists(&app_data) && !exists(&dest(&world, "app")));
    assert!(!exists(&menu.join("Oniontato.lnk")));
    assert!(!registry.reg(&["query"], "\\Classes\\oniontato"));
    assert!(!registry.reg(&["query", "/v", "Oniontato"], "\\Run"));

    let wiped = kept(&world, "server", &["--uninstall", "--delete-data"]);
    assert!(
        wiped.0 && says(&wiped.1, "its data are removed"),
        "{}",
        wiped.1
    );
    assert!(
        !exists(&server_data) && exists(&app_data),
        "only its own data"
    );
}
