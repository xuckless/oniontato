//! What the tests of both installers share: releases signed with keys made here, served from this computer.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

use oniontato_protocol::sign::{Keys, SEED};
use oniontato_release::sign;

pub const CHECKER: &str = env!("CARGO_BIN_EXE_oniontato-release");

/// What the server sends only half of.
pub type Cut = Arc<Mutex<Option<String>>>;

pub fn run(command: &mut Command) {
    let status = command.status().expect("the command starts");
    assert!(status.success(), "{command:?}");
}

pub fn write(path: &Path, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
    fs::write(path, bytes).expect("written");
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
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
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
pub struct Key {
    pub ssh: PathBuf,
    pub public: String,
    pub hybrid: Keys,
}

pub struct World {
    pub root: tempfile::TempDir,
    pub url: String,
    // Only the shell script's tests cut a download.
    #[cfg_attr(windows, allow(dead_code))]
    pub cut: Cut,
    pub old: Key,
    pub new: Key,
}

impl World {
    pub fn new() -> Self {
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

    pub fn folder(&self, version: &str) -> PathBuf {
        self.root.path().join(format!("site/download/v{version}"))
    }

    /// Writes the list of what the folder of `version` holds now, and signs it.
    pub fn seal(&self, version: &str, signed: &Key) {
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
    pub fn newest(&self, version: &str) {
        let to = self.root.path().join("site/latest/download");
        fs::create_dir_all(&to).expect("folder");
        for file in ["SHA256SUMS", "SHA256SUMS.sig", "SHA256SUMS.hybrid"] {
            fs::copy(self.folder(version).join(file), to.join(file)).expect("copied");
        }
    }

    pub fn sign(&self, version: &str, list: &[u8], signed: &Key) {
        let folder = self.folder(version);
        write(&folder.join("SHA256SUMS"), list);
        let _ = fs::remove_file(folder.join("SHA256SUMS.sig"));
        run(Command::new("ssh-keygen")
            .args(["-q", "-Y", "sign", "-n", "oniontato-release", "-f"])
            .arg(&signed.ssh)
            .arg(folder.join("SHA256SUMS"))
            .stderr(Stdio::null()));
        let hybrid = sign(&signed.hybrid, list).expect("signed");
        write(&folder.join("SHA256SUMS.hybrid"), hybrid);
    }
}
