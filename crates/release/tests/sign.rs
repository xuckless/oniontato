//! `scripts/sign-release.sh` run for real, with a `gh` that answers from a folder and a `cargo` that hands over the
//! built tool.

#![cfg(unix)]

use std::{
    fs,
    io::Write as _,
    os::unix::fs::{PermissionsExt as _, symlink},
    path::Path,
    process::{Command, Stdio},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use oniontato_release::{keygen, verify};

const SCRIPT: &str = include_str!("../../../scripts/sign-release.sh");
const TOOL: &str = env!("CARGO_BIN_EXE_oniontato-release");

fn git(root: &Path, args: &[&str]) -> String {
    let done = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false", "-C"])
        .arg(root)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", root)
        .output()
        .expect("git");
    assert!(done.status.success(), "git {args:?}");
    String::from_utf8_lossy(&done.stdout).trim().to_owned()
}

/// A checkout with an `origin` whose main has one commit, and that commit.
fn repository(root: &Path) -> String {
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["commit", "-q", "--allow-empty", "-m", "released"]);
    git(root, &["init", "-q", "--bare", "origin.git"]);
    git(root, &["remote", "add", "origin", "origin.git"]);
    git(root, &["push", "-q", "origin", "main"]);
    git(root, &["rev-parse", "HEAD"])
}

/// The workflow's run is said to have built `commit`.
fn built_from(root: &Path, commit: &str) {
    let log = fs::read_to_string(root.join("log")).expect("the log");
    let was = fs::read_to_string(root.join("run")).expect("the run");
    let was = was.trim().rsplit(' ').next().expect("a commit");
    fs::write(root.join("log"), log.replace(was, commit)).expect("written");
    fs::write(root.join("run"), format!("Release success {commit}\n")).expect("written");
}

const GH: &str = r##"#!/bin/sh
here=${0%/*}/..
case "$1 $2 $*" in
'run view '*--log) cat "$here/log" ;;
'run view '*) cat "$here/run" ;;
'release view '*) cat "$here/draft-state" ;;
'release download '*--pattern*)
    for dir; do :; done
    [ -f "$here/published/install.sh" ] && cp "$here/published/install.sh" "$dir" ;;
'release download '*)
    for dir; do :; done
    cp "$here"/draft/* "$dir" ;;
'release upload '*)
    shift 3
    mkdir -p "$here/uploaded" && cp "$@" "$here/uploaded" ;;
*) exit 9 ;;
esac
"##;

struct Key {
    ssh: std::path::PathBuf,
    ssh_public: String,
    public: Vec<u8>,
}

fn key(folder: &Path, name: &str) -> Key {
    let ssh = folder.join(name);
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "", "-f"])
        .arg(&ssh)
        .status()
        .expect("ssh-keygen");
    assert!(made.success());
    let public = keygen(&ssh.with_extension("hybrid"), b"open sesame").expect("a key");
    Key {
        ssh_public: fs::read_to_string(ssh.with_extension("pub"))
            .expect("public")
            .trim()
            .to_owned(),
        ssh,
        public,
    }
}

fn installer(holds: &Key) -> String {
    format!(
        "    ssh_key='{}'\n    hybrid_key='{}'\n",
        holds.ssh_public,
        STANDARD.encode(&holds.public)
    )
}

fn program(path: &Path, text: &str) {
    fs::write(path, text).expect("written");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("mode");
}

/// A draft as the workflow leaves it, built from `commit`, whose installer holds `carries`, and the run's log.
fn draft(root: &Path, carries: &Key, commit: &str) {
    for folder in ["bin", "scripts", "draft", "published", "target/release"] {
        fs::create_dir_all(root.join(folder)).expect("folder");
    }
    program(&root.join("scripts/sign-release.sh"), SCRIPT);
    program(&root.join("bin/gh"), GH);
    let target = root.join("target");
    program(
        &root.join("bin/cargo"),
        &format!(
            "#!/bin/sh\n[ \"$1\" != metadata ] || echo '{{\"target_directory\":\"{}\"}}'\n",
            target.display()
        ),
    );
    let tool = target.join("release/oniontato-release");
    // A draft made again, for other keys, links it again.
    let _ = fs::remove_file(&tool);
    symlink(TOOL, tool).expect("linked");
    fs::write(root.join("draft/install.sh"), installer(carries)).expect("written");
    fs::write(root.join("draft/oniontato-app.tar.gz"), "an archive").expect("written");
    let sums = Command::new(TOOL)
        .args([
            "list",
            "1.2.3",
            "2026-12-31",
            "install.sh",
            "oniontato-app.tar.gz",
        ])
        .current_dir(root.join("draft"))
        .output()
        .expect("the sums");
    let mut log = format!("draft\tstep\t2026-12-31T00:00:00Z RELEASE 1.2.3 {commit}\n");
    // The list without its first line is what `sha256sum` prints.
    for line in String::from_utf8_lossy(&sums.stdout).lines().skip(1) {
        log.push_str(&format!("draft\tstep\t2026-12-31T00:00:00Z SUM {line}\n"));
    }
    fs::write(root.join("log"), log).expect("written");
    fs::write(root.join("run"), format!("Release success {commit}\n")).expect("written");
    fs::write(root.join("draft-state"), "true\n").expect("written");
}

fn sign(root: &Path, with: &Key, typed: &str) -> (bool, String) {
    let path = format!("{}:/usr/bin:/bin", root.join("bin").display());
    // Relative key paths, from the folder the keys are in.
    let ssh = with.ssh.file_name().expect("a name");
    let mut child = Command::new("sh")
        .arg(root.join("scripts/sign-release.sh"))
        .arg("42")
        .args([Path::new(ssh), &Path::new(ssh).with_extension("hybrid")])
        .current_dir(with.ssh.parent().expect("a folder"))
        .env_clear()
        .env("PATH", path)
        .env("HOME", root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("sh");
    let _ = child
        .stdin
        .take()
        .expect("input")
        .write_all(typed.as_bytes());
    let done = child.wait_with_output().expect("sh ends");
    let said = [done.stdout, done.stderr].concat();
    (
        done.status.success(),
        String::from_utf8_lossy(&said).into_owned(),
    )
}

#[test]
fn a_draft_is_signed_only_as_the_run_built_it() {
    type Spoil = fn(&Path, &Key, &Key);
    const YES: &str = "sign\nopen sesame\n";
    let keys = tempfile::tempdir().expect("a folder");
    let (old, new) = (key(keys.path(), "old"), key(keys.path(), "new"));
    let cases: [(&str, Spoil, &str, Option<&str>); 13] = [
        ("as built", |_, _, _| {}, YES, None),
        (
            "a bridge to new keys, signed with the old ones",
            |root, _, new| {
                let commit = git(root, &["rev-parse", "HEAD"]);
                draft(root, new, &commit);
            },
            YES,
            None,
        ),
        (
            "an older commit of main, fetched only now",
            |root, _, _| {
                git(root, &["commit", "-q", "--allow-empty", "-m", "later"]);
                git(root, &["push", "-q", "origin", "main"]);
                git(root, &["update-ref", "-d", "refs/remotes/origin/main"]);
            },
            YES,
            None,
        ),
        (
            "a commit that is not on main",
            |root, _, _| {
                git(root, &["commit", "-q", "--allow-empty", "-m", "elsewhere"]);
                built_from(root, &git(root, &["rev-parse", "HEAD"]));
            },
            YES,
            Some("is not on origin/main"),
        ),
        (
            "a commit nobody has",
            |root, _, _| built_from(root, &"0123456789".repeat(4)),
            YES,
            Some("is not on origin/main"),
        ),
        (
            "no origin to ask",
            |root, _, _| {
                fs::remove_dir_all(root.join("origin.git")).expect("removed");
            },
            YES,
            Some("could not fetch main"),
        ),
        (
            "a swapped file",
            |root, _, _| fs::write(root.join("draft/oniontato-app.tar.gz"), "x").expect("written"),
            YES,
            Some("does not hold exactly what the run built"),
        ),
        (
            "an added file",
            |root, _, _| fs::write(root.join("draft/more"), "x").expect("written"),
            YES,
            Some("does not hold exactly what the run built"),
        ),
        (
            "another workflow's run",
            |root, _, _| {
                let run = fs::read_to_string(root.join("run")).expect("the run");
                fs::write(root.join("run"), run.replace("Release", "CI")).expect("written");
            },
            YES,
            Some("not a Release run"),
        ),
        (
            "published already",
            |root, _, _| fs::write(root.join("draft-state"), "false\n").expect("written"),
            YES,
            Some("is not a draft"),
        ),
        (
            "installed copies hold other keys",
            |root, _, new| {
                fs::write(root.join("published/install.sh"), installer(new)).expect("written");
            },
            YES,
            Some("installed copies would refuse this"),
        ),
        (
            "not agreed to",
            |_, _, _| {},
            "no\n",
            Some("nothing was signed"),
        ),
        (
            "a wrong passphrase",
            |_, _, _| {},
            "sign\nopen says me\n",
            Some("does not open this key"),
        ),
    ];
    for (name, spoil, typed, refused) in cases {
        let root = tempfile::tempdir().expect("a folder");
        let root = root.path();
        let commit = repository(root);
        draft(root, &old, &commit);
        fs::write(root.join("published/install.sh"), installer(&old)).expect("written");
        spoil(root, &old, &new);
        let (ok, said) = sign(root, &old, typed);
        let uploaded = root.join("uploaded");
        assert_eq!(ok, refused.is_none(), "{name}: {said}");
        assert_eq!(uploaded.exists(), refused.is_none(), "{name}: {said}");
        if let Some(refused) = refused {
            assert!(said.contains(refused), "{name}: {said}");
            continue;
        }
        assert!(
            said.contains(&commit) && said.contains("1.2.3"),
            "{name}: {said}"
        );
        let read = |file: &str| fs::read(uploaded.join(file)).expect(file);
        let list =
            verify(&old.public, &read("SHA256SUMS"), &read("SHA256SUMS.hybrid")).expect("signed");
        assert_eq!(list.files.len(), 2, "{name}");
        assert!(uploaded.join("SHA256SUMS.sig").exists(), "{name}");
    }
}
