//! A database changes only by numbered steps, each in one transaction. Before the first step, and before another
//! version of the program first runs, a copy is made. Until whoever opened it says the result is good, any failure
//! puts the copy back, also after a kill: nothing may use the database in between.
//!
//! Copies wait in `<database>.before/<unix ms>/`; the file `unfinished` there names the one of an update under way.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

pub const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const MARKER: &str = "unfinished";

/// What a program knows about its database.
pub struct Schema<'a> {
    /// The version each step makes, and its SQL, oldest first. A step that was released never changes.
    pub steps: &'a [(i64, &'a str)],
    /// The version of the program.
    pub program: &'a str,
    /// Files beside the database that are copied and put back with it.
    pub beside: &'a [&'a str],
    /// At most so many copies stay, each at most so long.
    pub keep: usize,
    pub keep_ms: i64,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "The database was made by a newer version of Oniontato. Update this one; nothing was changed."
    )]
    Newer,
    #[error("The database is in use by another program. Stop that one first; nothing was changed.")]
    InUse,
    #[error(
        "No copy of the data could be made before the update, so nothing was changed. Free disk space, or check the \
         folder's permissions: {0}"
    )]
    Copy(String),
    #[error(
        "The update failed: {why} Your data is as it was before. Run the version of Oniontato that you had until now."
    )]
    Failed { why: String },
    #[error("The database can't be opened: {0}")]
    Unreadable(String),
}

fn unreadable(error: impl std::fmt::Display) -> Error {
    Error::Unreadable(error.to_string())
}

/// An open database: ready, or updated and waiting to be judged.
pub enum Opened {
    /// Hold the file for as long as the database is open: it keeps another program from updating it meanwhile.
    Ready(File),
    OnTrial(Trial),
}

/// An update whose result nobody has used yet. Dropped unjudged, it is taken up again at the next opening.
pub struct Trial {
    db: PathBuf,
    copy: PathBuf,
    beside: Vec<String>,
    program: String,
    lock: File,
}

impl Trial {
    /// The database as it was before.
    pub fn before(&self) -> PathBuf {
        self.copy.join(self.db.file_name().unwrap_or_default())
    }

    /// The update stands.
    pub fn passed(self) -> Result<File, Error> {
        record(&connect(&self.db)?, &self.program)?;
        remove(&self.db_folder().join(MARKER)).map_err(unreadable)?;
        shared(&self.lock)?;
        Ok(self.lock)
    }

    /// The update is no good: puts the copy back. Close the database first.
    pub fn failed(self, why: impl std::fmt::Display) -> Error {
        let why = why.to_string();
        match put_back(&self.db, &self.copy, &self.beside) {
            Ok(()) => Error::Failed { why },
            // The marker stays, so the next opening tries again.
            Err(error) => Error::Unreadable(format!(
                "the update failed ({why}) and the data from before it could not be put back yet ({error}). It is in \
                 {}",
                self.copy.display()
            )),
        }
    }

    fn db_folder(&self) -> PathBuf {
        folder(&self.db)
    }
}

/// Whether a program has the database at `path` open.
pub fn in_use(path: &Path) -> bool {
    File::options()
        .write(true)
        .open(suffixed(path, ".lock"))
        .is_ok_and(|lock| lock.try_lock().is_err())
}

/// Where the copies of `db` wait.
pub fn folder(db: &Path) -> PathBuf {
    suffixed(db, ".before")
}

/// Tries a removal or a rename again for a second and a half. Windows refuses both while a virus scanner or a search
/// indexer looks at the file, which it does right after it was written.
pub fn persist<T>(mut what: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut done = what();
    for wait in [50, 100, 200, 400, 800] {
        match &done {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                std::thread::sleep(Duration::from_millis(wait));
                done = what();
            }
            _ => break,
        }
    }
    done
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn remove(path: &Path) -> std::io::Result<()> {
    match persist(|| fs::remove_file(path)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

fn shared(lock: &File) -> Result<(), Error> {
    lock.unlock().map_err(unreadable)?;
    lock.try_lock_shared().map_err(|_| Error::InUse)
}

fn alone(lock: &File) -> Result<(), Error> {
    lock.unlock().map_err(unreadable)?;
    lock.try_lock().map_err(|_| Error::InUse)
}

fn connect(path: &Path) -> Result<Connection, Error> {
    let conn = Connection::open(path).map_err(unreadable)?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(unreadable)?;
    // A step that rebuilds a table must not take the rows that point at it along; what is left dangling is checked
    // before each commit.
    conn.execute_batch(
        "PRAGMA foreign_keys = OFF; PRAGMA synchronous = FULL; PRAGMA fullfsync = ON;",
    )
    .map_err(unreadable)?;
    Ok(conn)
}

fn number(conn: &Connection, sql: &str) -> Result<i64, Error> {
    conn.query_row(sql, [], |row| row.get(0))
        .map_err(unreadable)
}

fn record(conn: &Connection, program: &str) -> Result<(), Error> {
    let tx = conn.unchecked_transaction().map_err(unreadable)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS ran_by (version TEXT NOT NULL); DELETE FROM ran_by;",
    )
    .and_then(|()| tx.execute("INSERT INTO ran_by (version) VALUES (?1)", [program]))
    .map_err(unreadable)?;
    tx.commit().map_err(unreadable)
}

/// Runs the steps the database doesn't have yet, each in one transaction of its own. A newer database is refused.
pub fn migrate(conn: &mut Connection, steps: &[(i64, &str)]) -> Result<(), Error> {
    for &(to, sql) in steps {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(unreadable)?;
        if number(&tx, "PRAGMA user_version")? >= to {
            continue;
        }
        let failed = |why: String| Error::Failed {
            why: format!("step {to} did not work ({why})."),
        };
        tx.execute_batch(sql).map_err(|e| failed(e.to_string()))?;
        if number(&tx, "SELECT count(*) FROM pragma_foreign_key_check")? > 0 {
            return Err(failed("rows would point at nothing".into()));
        }
        tx.pragma_update(None, "user_version", to)
            .and_then(|()| tx.commit())
            .map_err(|e| failed(e.to_string()))?;
    }
    let newest = steps.last().map_or(0, |&(to, _)| to);
    match number(conn, "PRAGMA user_version")? > newest {
        true => Err(Error::Newer),
        false => Ok(()),
    }
}

/// Whether SQLite finds the database whole.
fn quick_check(conn: &Connection) -> Result<(), Error> {
    let answer: String = conn
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(unreadable)?;
    match answer.as_str() {
        "ok" => Ok(()),
        _ => Err(Error::Failed {
            why: format!("the database did not pass its check ({answer})."),
        }),
    }
}

fn newest(steps: &[(i64, &str)]) -> i64 {
    steps.last().map_or(0, |&(to, _)| to)
}

/// What opening a database asks for.
enum Found {
    New,
    Current,
    /// A step is due, or another version of the program ran last.
    Changed,
    /// An update was cut off or could not be undone; its copy is in this folder.
    Unfinished(PathBuf),
}

fn found(conn: &Connection, db: &Path, schema: &Schema) -> Result<Found, Error> {
    let version = number(conn, "PRAGMA user_version")?;
    let newest = newest(schema.steps);
    if version > newest {
        return Err(Error::Newer);
    }
    if let Some(copy) = marked(db) {
        return Ok(Found::Unfinished(copy));
    }
    if number(
        conn,
        "SELECT count(*) FROM sqlite_master WHERE type = 'table'",
    )? == 0
    {
        return Ok(Found::New);
    }
    let ran: Option<String> = match number(
        conn,
        "SELECT count(*) FROM sqlite_master WHERE name = 'ran_by'",
    )? {
        0 => None,
        _ => conn
            .query_row("SELECT version FROM ran_by", [], |row| row.get(0))
            .optional()
            .map_err(unreadable)?,
    };
    Ok(
        match version < newest || ran.as_deref() != Some(schema.program) {
            true => Found::Changed,
            false => Found::Current,
        },
    )
}

/// The copy of an update under way.
fn marked(db: &Path) -> Option<PathBuf> {
    let name = fs::read_to_string(folder(db).join(MARKER)).ok()?;
    Some(folder(db).join(name))
}

/// Copies the database and what is beside it into a new folder, and marks an update as under way.
fn set_aside(conn: &Connection, db: &Path, schema: &Schema, now: i64) -> std::io::Result<PathBuf> {
    let into = folder(db).join(format!("{now:013}"));
    // Named for what it is until all of it is there.
    let partial = suffixed(&into, ".partial");
    let made = (|| {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&partial)?;
        let database = partial.join(db.file_name().unwrap_or_default());
        conn.execute("VACUUM INTO ?1", [database.to_string_lossy()])
            .map_err(std::io::Error::other)?;
        File::options().write(true).open(&database)?.sync_all()?;
        for name in schema.beside {
            let from = db.with_file_name(name);
            if from.exists() {
                fs::copy(from, partial.join(name))?;
            }
        }
        persist(|| fs::rename(&partial, &into))?;
        let marker = folder(db).join(MARKER);
        let half = suffixed(&marker, ".partial");
        fs::write(
            &half,
            into.file_name().unwrap_or_default().as_encoded_bytes(),
        )?;
        File::options().write(true).open(&half)?.sync_all()?;
        persist(|| fs::rename(&half, &marker))
    })();
    if made.is_err() {
        // The error that counts is the one above.
        let _ = fs::remove_dir_all(&partial);
        let _ = fs::remove_dir_all(&into);
    }
    made.map(|()| into)
}

fn put_back(db: &Path, copy: &Path, beside: &[String]) -> std::io::Result<()> {
    let name = db
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    if !copy.join(&name).is_file() {
        return Err(std::io::Error::other("the copy is missing"));
    }
    // The log belongs to what is being replaced: applied to the copy it would damage it.
    for suffix in ["-wal", "-shm"] {
        remove(&suffixed(db, suffix))?;
    }
    for name in beside.iter().chain([&name]) {
        let from = copy.join(name);
        if from.is_file() {
            let to = db.with_file_name(name);
            let partial = suffixed(&to, ".partial");
            fs::copy(from, &partial)?;
            File::options().write(true).open(&partial)?.sync_all()?;
            persist(|| fs::rename(&partial, &to))?;
        }
    }
    remove(&folder(db).join(MARKER))
}

/// Removes the copies beyond the number and the age kept, never the one of an update under way.
pub fn expire(db: &Path, keep: usize, keep_ms: i64, now: i64) -> std::io::Result<()> {
    let marked = marked(db);
    let entries = match fs::read_dir(folder(db)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut copies = Vec::new();
    for entry in entries {
        let path = entry?.path();
        match path
            .file_name()
            .and_then(|name| name.to_str()?.parse::<i64>().ok())
        {
            Some(at) => copies.push((at, path)),
            // Half a copy, left by a kill.
            None if path.is_dir() => fs::remove_dir_all(path)?,
            None => {}
        }
    }
    copies.sort_by_key(|&(at, _)| std::cmp::Reverse(at));
    for (place, (at, path)) in copies.into_iter().enumerate() {
        if marked.as_ref() != Some(&path) && (place >= keep || now - at >= keep_ms) {
            fs::remove_dir_all(path)?;
        }
    }
    Ok(())
}

/// Opens the database at `path`, which must exist or be free to make, and brings it up to date.
pub fn open(path: &Path, schema: &Schema, now: i64) -> Result<Opened, Error> {
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(suffixed(path, ".lock"))
        .map_err(unreadable)?;
    lock.try_lock_shared().map_err(|_| Error::InUse)?;
    let beside: Vec<String> = schema.beside.iter().map(|&name| name.to_owned()).collect();
    // An update was cut off and left what this program can't read: nobody has used it since the copy was made, so the
    // copy comes back. This is also the way back for the program from before.
    let readable = connect(path).and_then(|c| number(&c, "PRAGMA user_version"));
    if let Some(copy) = marked(path)
        && readable.map_or(true, |version| version > newest(schema.steps))
    {
        alone(&lock)?;
        put_back(path, &copy, &beside).map_err(unreadable)?;
        shared(&lock)?;
    }
    let mut conn = connect(path)?;
    let state = found(&conn, path, schema)?;
    // Old copies that can't be removed now are tried again at the next opening, and stop nothing.
    let tidy = || drop(expire(path, schema.keep, schema.keep_ms, now));
    if matches!(state, Found::Current) {
        tidy();
        return Ok(Opened::Ready(lock));
    }
    // Changing it takes it alone.
    alone(&lock)?;
    let copy = match state {
        Found::Current | Found::New => None,
        Found::Unfinished(copy) => Some(copy),
        Found::Changed => {
            let made =
                set_aside(&conn, path, schema, now).map_err(|e| Error::Copy(e.to_string()))?;
            tidy();
            Some(made)
        }
    };
    let Some(copy) = copy else {
        migrate(&mut conn, schema.steps)?;
        record(&conn, schema.program)?;
        drop(conn);
        shared(&lock)?;
        return Ok(Opened::Ready(lock));
    };
    let checked = migrate(&mut conn, schema.steps).and_then(|()| quick_check(&conn));
    drop(conn);
    let trial = Trial {
        db: path.to_owned(),
        copy,
        beside,
        program: schema.program.to_owned(),
        lock,
    };
    match checked {
        Ok(()) => Ok(Opened::OnTrial(trial)),
        Err(Error::Failed { why }) => Err(trial.failed(why)),
        Err(other) => Err(trial.failed(other)),
    }
}

#[cfg(test)]
mod tests;
