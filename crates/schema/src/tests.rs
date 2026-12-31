use super::*;

const ONE: &str = "CREATE TABLE a (id INTEGER PRIMARY KEY, v TEXT NOT NULL);
                   CREATE TABLE b (a INTEGER REFERENCES a (id));";
const FIRST: &[(i64, &str)] = &[(1, ONE)];
const SECOND: &[(i64, &str)] = &[(1, ONE), (2, "ALTER TABLE a ADD COLUMN w TEXT")];
/// Its third step fails after it has written.
const BROKEN: &[(i64, &str)] = &[
    (1, ONE),
    (2, "ALTER TABLE a ADD COLUMN w TEXT"),
    (3, "DELETE FROM a; INSERT INTO nowhere VALUES (1)"),
];
/// Its step runs out of disk part way.
const FULL: &[(i64, &str)] = &[
    (1, ONE),
    (
        2,
        "DELETE FROM a; PRAGMA max_page_count = 1;
         CREATE TABLE c AS WITH RECURSIVE n(x) AS (VALUES (1) UNION ALL SELECT x + 1 FROM n WHERE x < 100000)
         SELECT x FROM n",
    ),
];
const DANGLING: &[(i64, &str)] = &[(1, ONE), (2, "INSERT INTO b (a) VALUES (99)")];

fn schema<'a>(steps: &'a [(i64, &'a str)], program: &'a str) -> Schema<'a> {
    Schema {
        steps,
        program,
        beside: &["settings"],
        keep: 2,
        keep_ms: DAY_MS,
    }
}

/// A database of the first version holding one row, and settings beside it.
fn seeded() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("a folder");
    let path = dir.path().join("db");
    assert!(matches!(
        open(&path, &schema(FIRST, "1"), 1),
        Ok(Opened::Ready(_))
    ));
    look(&path, "INSERT INTO a (v) VALUES ('kept') RETURNING 0");
    fs::write(dir.path().join("settings"), "old").expect("written");
    (dir, path)
}

fn look(path: &Path, sql: &str) -> i64 {
    let conn = Connection::open(path).expect("opens");
    conn.query_row(sql, [], |row| row.get(0)).expect("read")
}

/// The version, the rows and the settings.
fn state(path: &Path) -> (i64, i64, String) {
    (
        look(path, "PRAGMA user_version"),
        look(path, "SELECT count(*) FROM a WHERE v = 'kept'"),
        fs::read_to_string(path.with_file_name("settings")).unwrap_or_default(),
    )
}

fn copies(path: &Path) -> usize {
    fs::read_dir(folder(path)).map_or(0, |all| all.flatten().filter(|e| e.path().is_dir()).count())
}

fn trial(path: &Path, schema: &Schema, now: i64) -> Trial {
    match open(path, schema, now) {
        Ok(Opened::OnTrial(trial)) => trial,
        _ => panic!("an update on trial"),
    }
}

#[test]
fn a_step_that_does_not_work_changes_nothing() {
    for (name, steps) in [
        ("fails half way", BROKEN),
        ("the disk fills", FULL),
        ("leaves rows pointing at nothing", DANGLING),
    ] {
        let (_dir, path) = seeded();
        let refused = open(&path, &schema(steps, "2"), 2);
        assert!(matches!(refused, Err(Error::Failed { .. })), "{name}");
        assert_eq!(state(&path), (1, 1, "old".into()), "{name}");
        // And the program from before opens it as ever.
        let again = open(&path, &schema(FIRST, "1"), 3);
        assert!(matches!(again, Ok(Opened::Ready(_))), "{name}");
    }
}

#[test]
fn an_update_is_copied_first_and_stands_only_once_it_passed() {
    let (_dir, path) = seeded();
    let first = trial(&path, &schema(SECOND, "2"), 10);
    assert_eq!(look(&first.before(), "PRAGMA user_version"), 1);
    fs::write(path.with_file_name("settings"), "new").expect("written");
    // Judged bad: the data and the settings come back.
    assert!(matches!(first.failed("no answer."), Error::Failed { .. }));
    assert_eq!(state(&path), (1, 1, "old".into()));
    trial(&path, &schema(SECOND, "2"), 11)
        .passed()
        .expect("stands");
    assert_eq!(state(&path), (2, 1, "old".into()));
    assert!(matches!(
        open(&path, &schema(SECOND, "2"), 12),
        Ok(Opened::Ready(_))
    ));
    // Another version of the program is an update too.
    trial(&path, &schema(SECOND, "3"), 13)
        .passed()
        .expect("stands");
    assert_eq!(copies(&path), 2);
}

#[test]
fn an_update_cut_off_is_taken_up_again_and_keeps_its_first_copy() {
    let (_dir, path) = seeded();
    drop(trial(&path, &schema(SECOND, "2"), 10));
    let again = trial(&path, &schema(SECOND, "2"), 20);
    assert_eq!(look(&again.before(), "PRAGMA user_version"), 1);
    assert_eq!(copies(&path), 1);
    drop(again);
    // The program from before, after a cut off update: the copy comes back.
    assert!(matches!(
        open(&path, &schema(FIRST, "1"), 30),
        Ok(Opened::OnTrial(_) | Opened::Ready(_))
    ));
    assert_eq!(state(&path), (1, 1, "old".into()));
    // Half put back, as a kill leaves it: the database is rubbish, the marker still there.
    let (_dir, path) = seeded();
    drop(trial(&path, &schema(SECOND, "2"), 10));
    for suffix in ["-wal", "-shm"] {
        remove(&suffixed(&path, suffix)).expect("removed");
    }
    fs::write(
        &path,
        "not a database at all, and long enough to be read as one",
    )
    .expect("written");
    trial(&path, &schema(SECOND, "2"), 20)
        .passed()
        .expect("stands");
    assert_eq!(state(&path), (2, 1, "old".into()));
}

#[test]
fn no_copy_no_update() {
    let (_dir, path) = seeded();
    // Where the copies go is taken by a file.
    fs::write(folder(&path), "").expect("written");
    let refused = open(&path, &schema(SECOND, "2"), 2);
    assert!(matches!(refused, Err(Error::Copy(_))));
    assert_eq!(state(&path), (1, 1, "old".into()));
}

#[test]
fn what_is_newer_or_in_use_is_refused_and_left_alone() {
    let (_dir, path) = seeded();
    let held = open(&path, &schema(FIRST, "1"), 2).expect("opens");
    assert!(matches!(
        open(&path, &schema(SECOND, "2"), 3),
        Err(Error::InUse)
    ));
    // A second opening of the same version is no trouble.
    assert!(matches!(
        open(&path, &schema(FIRST, "1"), 3),
        Ok(Opened::Ready(_))
    ));
    drop(held);
    trial(&path, &schema(SECOND, "2"), 4)
        .passed()
        .expect("stands");
    assert!(matches!(
        open(&path, &schema(FIRST, "1"), 5),
        Err(Error::Newer)
    ));
    assert_eq!(state(&path), (2, 1, "old".into()));
}

#[test]
fn copies_leave_when_there_are_too_many_or_they_are_old() {
    let (_dir, path) = seeded();
    // The seeding made none: a new database has nothing to lose.
    assert_eq!(copies(&path), 0);
    for (now, program, kept) in [(10, "2", 1), (20, "3", 2), (30, "4", 2)] {
        trial(&path, &schema(FIRST, program), now)
            .passed()
            .expect("stands");
        assert_eq!(copies(&path), kept, "{program}");
    }
    fs::create_dir(folder(&path).join("0000000000040.partial")).expect("made");
    for (now, kept) in [(30 + DAY_MS - 1, 1), (30 + DAY_MS, 0)] {
        open(&path, &schema(FIRST, "4"), now).expect("opens");
        assert_eq!(copies(&path), kept, "at {now}");
    }
}
