//! The server's commands for backups: the key, a backup, and restoring one into an empty folder.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::process::Command;

fn server(data_dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_oniontato-server"))
        .arg("--data-dir")
        .arg(data_dir)
        .args(args)
        .output()
        .unwrap();
    let said = [out.stdout, out.stderr].concat();
    (
        out.status.success(),
        String::from_utf8_lossy(&said).trim().to_owned(),
    )
}

#[test]
fn a_backup_opens_with_its_key_into_an_empty_folder() {
    let home = tempfile::tempdir().unwrap();
    let (old, new) = (home.path().join("old"), home.path().join("new"));
    let (ok, key) = server(&old, &["backup-key"]);
    assert!(ok && key.len() == 64, "{key}");
    let (ok, file) = server(&old, &["backup"]);
    assert!(ok, "{file}");
    let backup = old.join("backups").join(file.lines().last().unwrap());
    let backup = backup.to_str().unwrap();
    let key_file = home.path().join("key");
    std::fs::write(&key_file, format!("{key}\n")).unwrap();
    let key_file = key_file.to_str().unwrap();

    // Arguments, whether it works, what it says.
    for (name, args, works, says) in [
        ("without the key", vec![backup], false, "encrypted"),
        ("with it", vec![backup, "--key", key_file], true, "Restored"),
        (
            "onto a server",
            vec![backup, "--key", key_file],
            false,
            "empty folder",
        ),
    ] {
        let (ok, said) = server(&new, &[&["restore"][..], &args].concat());
        assert_eq!(ok, works, "{name}: {said}");
        assert!(said.contains(says), "{name}: {said}");
    }
    assert!(new.join("oniontato.db").exists());
    assert_eq!(
        server(&new, &["backup-key"]).1,
        key,
        "the key moved with it"
    );
}
