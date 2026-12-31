//! `oniontato-release`: shipped with every install, so that the next update is checked against both signatures by a
//! program that is already there.

use std::{collections::BTreeMap, path::Path, process::ExitCode};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use oniontato_release::{List, Version, verify};
use sha2::{Digest as _, Sha256};

const USAGE: &str = "usage:
  oniontato-release verify <public key> <list> <signature>
  oniontato-release list <version> <date> <file>...";

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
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
