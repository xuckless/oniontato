//! What a person signed out of or deleted must leave the disk, and Windows refuses to delete what another program has
//! open. Each thing is written down first and struck off once it is gone; what is still written down goes at the next
//! start.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use oniontato_schema::persist;

use crate::ctx::{Error, random};

/// The extension of the notes, one file for each thing.
const NOTE: &str = "gone";

/// Deletes files and folders. Under `dir` they are written down as they lie in it, so that a moved folder still works.
pub(crate) fn delete(dir: &Path, paths: &[PathBuf]) {
    // All written down before any is touched: a crash between two must not lose the rest.
    let written: Vec<_> = paths
        .iter()
        .filter(|path| path.exists())
        .map(|path| (note(dir, path), path))
        .collect();
    for (note, path) in written {
        if let Err(error) = &note {
            log::error!("noting what is to be deleted: {error}");
        }
        strike(note.ok().as_deref(), path);
    }
}

/// Deletes what an earlier run could not.
pub(crate) fn sweep(dir: &Path) -> Result<(), Error> {
    for entry in fs::read_dir(dir)? {
        let note = entry?.path();
        if note.extension().is_some_and(|e| e == NOTE) {
            // A note cut short by a crash names nothing, and `dir` itself is never deleted.
            match fs::read_to_string(&note)?.as_str() {
                "" => fs::remove_file(&note)?,
                path => strike(Some(&note), &dir.join(path)),
            }
        }
    }
    Ok(())
}

fn note(dir: &Path, path: &Path) -> Result<PathBuf, Error> {
    let name = format!("{:032x}", u128::from_be_bytes(random()?));
    let note = dir.join(name).with_extension(NOTE);
    let written = path.strip_prefix(dir).unwrap_or(path);
    fs::write(&note, written.to_string_lossy().as_bytes())?;
    Ok(note)
}

/// Deletes `path`, and then its note.
fn strike(note: Option<&Path>, path: &Path) {
    let removed = persist(|| match path.is_dir() {
        true => fs::remove_dir_all(path),
        false => fs::remove_file(path),
    });
    let struck = match removed {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => note.map_or(Ok(()), fs::remove_file),
    };
    // It stays written down.
    if let Err(error) = struck {
        log::error!("deleting, to be tried again at the next start: {error}");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    /// A folder that can't be written to stands for a file another program holds: it can't be deleted now.
    #[test]
    fn what_cannot_be_deleted_now_goes_at_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let held = dir.path().join("held");
        let (file, free) = (held.join("account.db"), dir.path().join("free.db"));
        fs::create_dir(&held).unwrap();
        for path in [&file, &free] {
            fs::write(path, "kept").unwrap();
        }
        let writable = |mode| fs::set_permissions(&held, fs::Permissions::from_mode(mode)).unwrap();
        let notes = || {
            let entries = fs::read_dir(dir.path()).unwrap();
            let names = entries.map(|entry| entry.unwrap().path());
            names.filter(|path| path.extension().is_some_and(|e| e == NOTE))
        };

        writable(0o500);
        delete(dir.path(), &[file.clone(), free.clone()]);
        assert!(file.exists() && !free.exists());
        assert_eq!(notes().count(), 1);
        sweep(dir.path()).unwrap();
        assert!(file.exists(), "still held");

        writable(0o700);
        sweep(dir.path()).unwrap();
        assert!(!file.exists());
        assert_eq!(notes().count(), 0);
    }
}
