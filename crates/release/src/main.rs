//! `oniontato-release`: shipped with every install, so that the next update is checked against both signatures by a
//! program that is already there.

use std::{
    collections::BTreeMap,
    io::{IsTerminal as _, stdin},
    path::Path,
    process::{Command, ExitCode},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use oniontato_release::{List, Version, keygen, open_key, sign, verify};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

const USAGE: &str = "usage:
  oniontato-release verify <public key> <list> <signature>
  oniontato-release list <version> <date> <file>...
  oniontato-release keygen <key file>
  oniontato-release sign <key file> <list> <signature>
keygen and sign read the passphrase from standard input.";

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

/// One line of standard input. Somebody typing it is asked, and what they type is not shown.
fn passphrase(asked: &str) -> Result<Zeroizing<String>, String> {
    let typing = stdin().is_terminal();
    let echo = |setting: &str| {
        if typing && cfg!(unix) {
            // Without `stty` it shows, which is no reason to stop.
            let _ = Command::new("stty").arg(setting).status();
        }
    };
    if typing {
        eprint!("{asked}: ");
    }
    echo("-echo");
    let mut line = Zeroizing::new(String::new());
    let read = stdin().read_line(&mut line);
    echo("echo");
    if typing {
        eprintln!();
    }
    read.map_err(|e| e.to_string())?;
    let length = line.trim_end_matches(['\r', '\n']).len();
    line.truncate(length);
    Ok(line)
}

fn run(args: &[&str]) -> Result<String, String> {
    match args {
        ["verify", public, list, signature] => {
            let public = STANDARD
                .decode(public)
                .map_err(|_| "the public key can't be read")?;
            let list = verify(&public, &read(list)?, &read(signature)?)?;
            Ok(format!("{} {}\n", list.version, list.date))
        }
        ["list", version, date, paths @ ..] => {
            let mut files = BTreeMap::new();
            for path in paths {
                let name = Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or_else(|| format!("{path}: not a file name"))?;
                let hash = Sha256::digest(read(path)?);
                let hex = hash.iter().map(|byte| format!("{byte:02x}")).collect();
                if files.insert(name.to_owned(), hex).is_some() {
                    return Err(format!("{name}: given twice"));
                }
            }
            let version = Version::parse(version).ok_or("the version can't be read")?;
            let text = List {
                version,
                date: (*date).to_owned(),
                files,
            }
            .to_string();
            List::parse(&text)?;
            Ok(text)
        }
        ["keygen", path] => {
            let first = passphrase("A passphrase for the new key")?;
            // A typing mistake would shut the key away for good.
            if stdin().is_terminal() && *passphrase("The same again")? != *first {
                return Err("the two differ: nothing was written".to_owned());
            }
            let public = keygen(Path::new(path), first.as_bytes())?;
            Ok(format!("{}\n", STANDARD.encode(public)))
        }
        ["sign", key, list, signature] => {
            let bytes = read(list)?;
            List::parse(std::str::from_utf8(&bytes).map_err(|_| "not a list")?)?;
            let given = passphrase("Passphrase of the post-quantum key")?;
            let keys = open_key(Path::new(key), given.as_bytes())?;
            let signed = sign(&keys, &bytes).ok_or("signing failed")?;
            std::fs::write(signature, signed).map_err(|e| format!("{signature}: {e}"))?;
            Ok(String::new())
        }
        _ => Err(USAGE.to_owned()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(said) => {
            print!("{said}");
            ExitCode::SUCCESS
        }
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}
