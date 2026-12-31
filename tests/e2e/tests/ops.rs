//! Updates: the protocol version two ends agree on, the database's steps, the copy made before them and the way back.

mod common;

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use common::{PATIENCE, Person, Release, Seat, Server, meddler::Proxy};
use oniontato_client_core::{
    Action, Id,
    action::OrgAction,
    set_test_versions,
    state::{Connection, Join},
};
use oniontato_protocol::{Versions, client_frame};
use oniontato_server::{App, Db, config::Config, db::STEPS, limits::Limits};
use rusqlite::Connection as Sql;

/// The schema a later release might have.
const NEXT: [(i64, &str); 2] = [STEPS[0], (2, "ALTER TABLE users ADD COLUMN later TEXT")];

const fn spoken(min: u32, max: u32) -> Versions {
    Versions { min, max }
}

fn look(db: &Path, sql: &str) -> i64 {
    let conn = Sql::open(db).unwrap();
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

/// The copies made before updates of `db`, oldest first.
fn copies(db: &Path) -> Vec<PathBuf> {
    let Ok(all) = std::fs::read_dir(oniontato_schema::folder(db)) else {
        return Vec::new();
    };
    let name = db.file_name().unwrap();
    let mut copies: Vec<_> = all
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.path().join(name))
        .collect();
    copies.sort();
    copies
}

#[tokio::test(flavor = "multi_thread")]
async fn both_ends_use_the_highest_version_they_share() {
    const APP_OLDER: Option<&str> = Some("Update the app.");
    const SERVER_OLDER: Option<&str> = Some("server is older than this app");
    // The server's versions, the app's, what someone in between makes of the app's newest, and the refusal.
    let rows = [
        ("today", spoken(3, 3), spoken(3, 3), None, None),
        ("a newer server", spoken(3, 4), spoken(3, 3), None, None),
        ("a newer app", spoken(3, 3), spoken(3, 4), None, None),
        ("both newer", spoken(3, 4), spoken(3, 4), None, None),
        (
            "app left behind",
            spoken(4, 4),
            spoken(3, 3),
            None,
            APP_OLDER,
        ),
        (
            "server left behind",
            spoken(3, 3),
            spoken(4, 4),
            None,
            SERVER_OLDER,
        ),
        (
            "lowered on the way",
            spoken(3, 4),
            spoken(3, 4),
            Some(3),
            Some("bad signature"),
        ),
    ];
    for (name, server_speaks, app_speaks, lowered, refusal) in rows {
        let mut server = Server::start().await;
        let link = server.org("home").await;
        server.release = Release {
            versions: server_speaks,
            ..Release::default()
        };
        server.restart().await;
        let proxy = Proxy::start(&server).await;
        if let Some(to) = lowered {
            proxy.change(move |frame| {
                if let Some(client_frame::Body::Hello(hello)) = &mut frame.body {
                    hello.protocol_version = to;
                }
            });
        }
        let mut ann = Person::new("ann");
        set_test_versions(ann.dir(), app_speaks);
        ann.start();
        let link = proxy.through(&link);
        let Some(words) = refusal else {
            ann.join(link).await;
            continue;
        };
        ann.client.send(Action::Join {
            link,
            username: "ann".into(),
            display_name: "ann".into(),
            rules: String::new(),
            session_only: false,
        });
        let said = ann
            .until(name, |s| match &s.join {
                Join::Failed { message } => Some(message.clone()),
                _ => None,
            })
            .await;
        assert!(said.contains(words), "{name}: {said}");
        assert!(ann.client.state().accounts.is_empty(), "{name}");
    }
}

/// An org where two have said something in an encrypted and a readable place.
async fn lived_in(server: &Server) -> ([Seat; 2], [Id; 2]) {
    let [ann, ben] = Seat::org(server, ["ann", "ben"]).await;
    let direct = ann.direct("ben").await;
    ben.enters(direct).await;
    ann.says(direct, "kept in secret").await;
    ben.reads(direct, "kept in secret").await;
    let group = ann.makes("kitchen", None, &["ben"]).await;
    ben.enters(group).await;
    ben.says(group, "kept in the kitchen").await;
    ann.reads(group, "kept in the kitchen").await;
    ([ann, ben], [direct, group])
}

/// Everything from [`lived_in`] is still there, and both can still talk.
async fn still_lived_in([ann, ben]: &[Seat; 2], [direct, group]: [Id; 2], word: &str) {
    for seat in [ann, ben] {
        seat.sees("the connection", |a| {
            (a.connection == Connection::Online).then_some(())
        })
        .await;
    }
    ann.says(direct, word).await;
    ben.reads(direct, word).await;
    ben.reads(direct, "kept in secret").await;
    ann.reads(group, "kept in the kitchen").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_keeps_everything_and_copies_it_first() {
    let mut server = Server::start().await;
    let (seats, chats) = lived_in(&server).await;
    let db = server.dir.path().join("oniontato.db");
    assert_eq!(
        copies(&db),
        Vec::<PathBuf>::new(),
        "a new server has nothing to copy"
    );

    server.stop().await;
    server.release.steps = &NEXT;
    server.restart().await;
    still_lived_in(&seats, chats, "after the step").await;
    assert_eq!(look(&db, "PRAGMA user_version"), 2);
    let first = copies(&db);
    assert_eq!(first.len(), 1);
    assert_eq!(look(&first[0], "PRAGMA user_version"), 1);

    // Another version of the program, with no step to run: copied too, and the newest two are kept.
    for version in ["0.0.1", "0.0.2"] {
        server.stop().await;
        look(
            &db,
            &format!("UPDATE ran_by SET version = '{version}' RETURNING 0"),
        );
        server.restart().await;
    }
    still_lived_in(&seats, chats, "after another version").await;
    let kept = copies(&db);
    assert_eq!(kept.len(), 2);
    assert!(!kept.contains(&first[0]));
}

/// Opens the stopped server's database as a release with these steps would.
async fn tried(server: &Server, steps: &[(i64, &str)]) -> Result<(), String> {
    let dir = server.dir.path();
    let db = Db::open_with(&dir.join("oniontato.db"), steps).map_err(|e| e.to_string())?;
    let config = Config(server.app.cfg.0.clone());
    App::new(config, db, dir.join("blobs"), Limits::default())
        .await
        .map(drop)
        .map_err(|e| e.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_that_does_not_work_leaves_the_server_as_it_was() {
    const UNDONE: &str = "Your data is as it was before";
    let rows: [(&str, &str, &str); 5] = [
        (
            "a step fails half way",
            "DELETE FROM users; INSERT INTO nowhere VALUES (1)",
            UNDONE,
        ),
        (
            "the disk fills",
            "DELETE FROM users; PRAGMA max_page_count = 1;
             CREATE TABLE junk AS WITH RECURSIVE n(x) AS (VALUES (1) UNION ALL SELECT x + 1 FROM n WHERE x < 100000)
             SELECT x FROM n",
            UNDONE,
        ),
        (
            "the server can't answer",
            "ALTER TABLE orgs RENAME COLUMN name TO title",
            UNDONE,
        ),
        (
            "the server's key is gone",
            "DELETE FROM meta WHERE key = 'server_key'",
            UNDONE,
        ),
        ("no copy can be made", "", "No copy of the data could be made"),
    ];
    let mut server = Server::start().await;
    let (seats, chats) = lived_in(&server).await;
    let db = server.dir.path().join("oniontato.db");
    server.stop().await;
    for (name, step, said) in rows {
        let folder = oniontato_schema::folder(&db);
        // Where the copies go is taken by a file.
        if step.is_empty() {
            std::fs::remove_dir_all(&folder).unwrap();
            std::fs::write(&folder, "").unwrap();
        }
        let steps = [STEPS[0], (2, step)];
        let error = tried(&server, &steps).await.expect_err(name);
        assert!(error.contains(said), "{name}: {error}");
        assert_eq!(look(&db, "PRAGMA user_version"), 1, "{name}");
        assert_eq!(look(&db, "SELECT count(*) FROM users"), 2, "{name}");
        if step.is_empty() {
            std::fs::remove_file(&folder).unwrap();
        }
    }
    server.restart().await;
    still_lived_in(&seats, chats, "after all that").await;
}

/// Run by [`a_server_killed_during_an_update_loses_nothing`] in a process of its own, which it kills.
#[test]
#[ignore = "a helper process of another test"]
fn updating_until_killed() {
    let Ok(dir) = std::env::var("ONIONTATO_TEST_UPDATE") else {
        return;
    };
    let steps = [
        STEPS[0],
        (
            2,
            "DELETE FROM users;
             CREATE TABLE junk AS WITH RECURSIVE n(x) AS (VALUES (1) UNION ALL SELECT x + 1 FROM n LIMIT 1000000)
             SELECT x, zeroblob(1000) FROM n",
        ),
    ];
    let _ = Db::open_with(&Path::new(&dir).join("oniontato.db"), &steps);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_killed_during_an_update_loses_nothing() {
    let mut server = Server::start().await;
    let (seats, chats) = lived_in(&server).await;
    let db = server.dir.path().join("oniontato.db");
    server.stop().await;
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "updating_until_killed"])
        .env("ONIONTATO_TEST_UPDATE", server.dir.path())
        .spawn()
        .unwrap();
    // The step is under way once it has written a good deal.
    let log = server.dir.path().join("oniontato.db-wal");
    tokio::time::timeout(PATIENCE, async {
        while std::fs::metadata(&log).map_or(0, |log| log.len()) < 4 << 20 {
            assert_eq!(child.try_wait().unwrap(), None, "the update ended early");
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the step writes");
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(oniontato_schema::folder(&db).join("unfinished").exists());

    // The program from before finds its data.
    server.restart().await;
    still_lived_in(&seats, chats, "after the kill").await;
    assert_eq!(look(&db, "PRAGMA user_version"), 1);
    // And the update can be tried again.
    server.stop().await;
    server.release.steps = &NEXT;
    server.restart().await;
    still_lived_in(&seats, chats, "updated after all").await;
}

/// The database of the one account in this folder.
fn account_db(dir: &Path) -> PathBuf {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            name.len() == 35 && name.ends_with(".db")
        })
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_copies_its_database_before_an_update_and_refuses_a_newer_one() {
    let server = Server::start().await;
    let (mut seats, [direct, _]) = lived_in(&server).await;
    let ben = &mut seats[1];
    let db = account_db(ben.person.dir());
    ben.person.stop();
    // As the app from before versions left it.
    look(&db, "PRAGMA user_version");
    Sql::open(&db)
        .unwrap()
        .execute_batch("PRAGMA user_version = 0; DROP TABLE ran_by;")
        .unwrap();
    ben.person.start();
    ben.person
        .reads(ben.account, direct, "kept in secret")
        .await;
    assert_eq!(copies(&db).len(), 1);

    ben.person.stop();
    look(&db, "PRAGMA user_version");
    Sql::open(&db)
        .unwrap()
        .execute_batch("PRAGMA user_version = 99")
        .unwrap();
    ben.person.start();
    ben.person
        .until("the refusal", |s| {
            let newer = s.notices.iter().any(|n| n.text.contains("newer version"));
            newer.then_some(())
        })
        .await;
    assert_eq!(look(&db, "PRAGMA user_version"), 99);
    assert!(look(&db, "SELECT count(*) FROM messages") > 0, "left alone");

    ben.person.stop();
    Sql::open(&db)
        .unwrap()
        .execute_batch("PRAGMA user_version = 1")
        .unwrap();
    ben.person.start();
    ben.person
        .reads(ben.account, direct, "kept in secret")
        .await;
    // Signing out takes the copies along.
    ben.act(OrgAction::SignOut);
    ben.person
        .until("signed out", |s| s.accounts.is_empty().then_some(()))
        .await;
    let folder = oniontato_schema::folder(&db);
    tokio::time::timeout(PATIENCE, async {
        while db.exists() || folder.exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("nothing of the account stays");
}
