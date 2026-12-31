//! Backups: one folder each, holding a consistent copy of the database and the file chunks. Not encrypted.

use std::io;
use std::path::{Path, PathBuf};

use oniontato_admin_api::BackupRow;

use crate::Error;
use crate::app::App;

const PREFIX: &str = "oniontato-";

fn folder(app: &App) -> PathBuf {
    match &app.cfg.backups.folder {
        Some(folder) => PathBuf::from(folder),
        None => Path::new(&app.cfg.data_dir).join("backups"),
    }
}

/// The bytes in a file or folder. What can't be read counts as nothing.
pub(crate) fn size(path: &Path) -> u64 {
    match std::fs::read_dir(path) {
        Ok(entries) => entries.flatten().map(|entry| size(&entry.path())).sum(),
        Err(_) => std::fs::metadata(path).map_or(0, |meta| meta.len()),
    }
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if !from.is_dir() {
        return std::fs::copy(from, to).map(drop);
    }
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        match copy(&entry.path(), &to.join(entry.file_name())) {
            // A chunk that expired meanwhile is no longer part of the server.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            result => result?,
        }
    }
    Ok(())
}

/// Finished backups, newest first.
fn rows(folder: &Path) -> Result<Vec<BackupRow>, Error> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut rows: Vec<BackupRow> = entries
        .flatten()
        .filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            let at = file.strip_prefix(PREFIX)?.parse().ok()?;
            Some(BackupRow {
                at,
                size: size(&entry.path()),
                file,
            })
        })
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.at));
    Ok(rows)
}

pub async fn list(app: &App) -> Result<Vec<BackupRow>, Error> {
    let folder = folder(app);
    tokio::task::spawn_blocking(move || rows(&folder))
        .await
        .map_err(Error::internal)?
}

/// Makes a backup now and drops the oldest beyond the number kept.
pub async fn run(app: &App) -> Result<BackupRow, Error> {
    let folder = folder(app);
    let at = app.now();
    let file = format!("{PREFIX}{at}");
    let partial = folder.join(format!("{file}.partial"));
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&partial)?;
    let database = partial.join("oniontato.db").to_string_lossy().into_owned();
    app.db
        .read(move |c| {
            c.execute("VACUUM INTO ?1", [database])?;
            Ok(())
        })
        .await?;
    let blobs = app.blobs.clone();
    let keep = app.cfg.backups.keep.max(1) as usize;
    tokio::task::spawn_blocking(move || {
        copy(&blobs, &partial.join("blobs"))?;
        let done = folder.join(&file);
        std::fs::rename(partial, &done)?;
        for old in rows(&folder)?.into_iter().skip(keep) {
            std::fs::remove_dir_all(folder.join(old.file))?;
        }
        Ok(BackupRow {
            at,
            size: size(&done),
            file,
        })
    })
    .await
    .map_err(Error::internal)?
}

/// Makes the backup the schedule asks for, if one is due. 0 hours turns the schedule off.
pub async fn run_if_due(app: &App) -> Result<(), Error> {
    let every = i64::from(app.cfg.backups.every_hours) * oniontato_policy::HOUR_MS;
    if every > 0
        && list(app)
            .await?
            .first()
            .is_none_or(|last| app.now() - last.at >= every)
    {
        run(app).await?;
    }
    Ok(())
}
