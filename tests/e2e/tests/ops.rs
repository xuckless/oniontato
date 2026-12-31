//! Updates: the protocol version two ends agree on, the database's steps, the copy made before them and the way back.
//! Backups: where they are kept, the emergency kit, and a server that goes back to one.

mod common;

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use common::{
    PATIENCE, Person, Release, Seat, Server, back_up, go_back,
    meddler::{Proxy, Verdict},
};
use oniontato_admin_api::{
    Ack, BackupKey, BackupKit, BackupPlace, BackupRow, Health, ServerConfig, Status,
};
use oniontato_client_core::{
    Action, Id,
    action::OrgAction,
    set_test_versions,
    state::{Connection, Delivery, Join, Membership, OrgPage},
};
use oniontato_policy::{Value, keys};
use oniontato_protocol::{Versions, client_frame};
use oniontato_server::{
    App, Db, backup, backup::Occupied, config::Config, db::STEPS, jobs, limits::Limits,
};
use reqwest::Method;
use rusqlite::Connection as Sql;

/// The schema a later release might have.
const NEXT: [(i64, &str); 6] = [
    STEPS[0],
    STEPS[1],
    STEPS[2],
    STEPS[3],
    STEPS[4],
    (6, "ALTER TABLE users ADD COLUMN later TEXT"),
];
/// Undoes the fifth step.
macro_rules! without_directory {
    () => {
        "DROP TRIGGER link_after_sign_out; DROP TRIGGER link_after_moderation;
         ALTER TABLE users DROP COLUMN kit_directory; ALTER TABLE orgs DROP COLUMN link_generation;"
    };
}
/// Takes today's database back to an older step's schema, with its data. The first step's also has no record of which
/// version ran it.
const OLDER: [(i64, &str); 4] = [
    (4, without_directory!()),
    (3, concat!(without_directory!(), "DROP TABLE secret;")),
    (
        2,
        concat!(
            without_directory!(),
            "DROP TABLE secret;
             ALTER TABLE devices DROP COLUMN recovered_at; ALTER TABLE approvals DROP COLUMN recovery;"
        ),
    ),
    (
        1,
        concat!(
            without_directory!(),
            "DROP TABLE secret;
             ALTER TABLE devices DROP COLUMN recovered_at; ALTER TABLE approvals DROP COLUMN recovery;
             DROP TABLE removals; DROP TABLE ran_by;"
        ),
    ),
];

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

    for (from, back) in OLDER {
        server.stop().await;
        Sql::open(&db)
            .unwrap()
            .execute_batch(&format!("{back} PRAGMA user_version = {from}"))
            .unwrap();
        server.restart().await;
        still_lived_in(&seats, chats, &format!("after the steps from {from}")).await;
        assert_eq!(look(&db, "PRAGMA user_version"), 5);
        let copy = copies(&db).pop().unwrap();
        assert_eq!(look(&copy, "PRAGMA user_version"), from);
    }
    let first = copies(&db).pop().unwrap();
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
    assert!(!kept.contains(&first));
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
        let steps = [STEPS[0], STEPS[1], STEPS[2], STEPS[3], STEPS[4], (6, step)];
        let error = tried(&server, &steps).await.expect_err(name);
        assert!(error.contains(said), "{name}: {error}");
        assert_eq!(look(&db, "PRAGMA user_version"), 5, "{name}");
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
        STEPS[1],
        STEPS[2],
        STEPS[3],
        STEPS[4],
        (
            6,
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
    assert_eq!(look(&db, "PRAGMA user_version"), 5);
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
    // A copy would keep what is deleted from now on: it goes once the updated app has signed in.
    let gone = tokio::time::timeout(PATIENCE, async {
        while !copies(&db).is_empty() {
            tokio::task::yield_now().await;
        }
    });
    gone.await.expect("the copy goes");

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

/// A backup made now, kept outside the server's folder, and its key.
async fn online(seat: &Seat) {
    seat.sees("the connection", |a| {
        (a.connection == Connection::Online).then_some(())
    })
    .await;
}

/// The texts of a conversation on this device, once it is opened.
async fn texts(seat: &Seat, conversation: Id) -> Vec<String> {
    seat.act(OrgAction::Open(OrgPage::Conversation(conversation)));
    seat.sees("the timeline", |a| a.timelines.get(&conversation).map(drop))
        .await;
    seat.timeline(conversation).into_iter().flatten().collect()
}

async fn is_gone(seat: &Seat, conversation: Id) {
    seat.sees("that the server no longer has it", |a| {
        let c = a.conversations.iter().find(|c| c.id == conversation)?;
        (c.membership == Membership::Gone).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_gone_back_to_a_backup_costs_no_client_what_it_has() {
    let mut server = Server::start().await;
    let [ann, ben, mut cat] = Seat::org(&server, ["ann", "ben", "cat"]).await;
    ann.set(&[(keys::SECURITY_READABLE_CHANNELS, Value::Flag(true))])
        .await;
    let kitchen = ann.makes("kitchen", None, &["ben", "cat"]).await;
    let board = ann.makes("board", Some(true), &["ben"]).await;
    let porch = ann.makes("porch", None, &["ben"]).await;
    for seat in [&ben, &cat] {
        seat.enters(kitchen).await;
    }
    ben.enters(board).await;
    ben.enters(porch).await;
    for (conversation, text) in [(kitchen, "in the kitchen"), (board, "on the board")] {
        ann.says(conversation, text).await;
        ben.reads(conversation, text).await;
    }
    cat.reads(kitchen, "in the kitchen").await;
    // Cat is away from before the backup until after the restore, with mail waiting.
    cat.person.stop();
    ann.says(kitchen, "waiting for cat").await;
    ben.reads(kitchen, "waiting for cat").await;
    let (_held, file, key) = back_up(&server).await;

    // After the backup: more is said, the group's keys move on, and there are a new group and a new member.
    let dan = Seat::new("dan", server.invite("home").await).await;
    ann.id("dan").await;
    let later = ann.makes("later", None, &["ben", "dan"]).await;
    ben.enters(later).await;
    dan.enters(later).await;
    ann.says(later, "said later").await;
    ben.reads(later, "said later").await;
    dan.reads(later, "said later").await;
    let dans = ann.id("dan").await;
    for (add, remove, said) in [
        (vec![dans], vec![], "with dan"),
        (vec![], vec![dans], "without dan"),
    ] {
        ann.act(OrgAction::ChangeMembers {
            conversation: kitchen,
            add,
            remove,
        });
        ann.says(kitchen, said).await;
        ben.reads(kitchen, said).await;
    }
    for (conversation, text) in [(kitchen, "since the backup"), (board, "also since")] {
        ann.says(conversation, text).await;
        ben.reads(conversation, text).await;
    }
    let before = ben.reads(kitchen, "since the backup").await.seq;
    // Taken out after the backup: the server says so, and the copy goes.
    ann.act(OrgAction::ChangeMembers {
        conversation: porch,
        add: vec![],
        remove: vec![ann.id("ben").await],
    });
    ben.sees("to be out", |a| {
        a.conversations.iter().all(|c| c.id != porch).then_some(())
    })
    .await;
    let had = [texts(&ben, kitchen).await, texts(&ben, board).await];

    server.stop().await;
    // Said while there is no server: it waits.
    ben.person.say(ben.account, kitchen, "queued meanwhile");
    go_back(&server, &file, key);
    server.restart().await;
    online(&ann).await;
    online(&ben).await;

    // The removal is undone with the rest, and the group works again. Who joined since is no member any more.
    ben.enters(porch).await;
    ann.says(porch, "back on the porch").await;
    ben.reads(porch, "back on the porch").await;
    ann.sees("who the members are", |a| {
        a.members
            .values()
            .all(|m| m.username != "dan")
            .then_some(())
    })
    .await;

    // What the server never heard of is kept, and closed.
    is_gone(&ann, later).await;
    is_gone(&ben, later).await;
    assert_eq!(texts(&ben, later).await, ["said later"]);
    ben.act(OrgAction::Send {
        conversation: later,
        text: "into the void".into(),
        reply_to: None,
        files: vec![],
    });
    ben.told("no longer has this conversation").await;
    // Whoever joined since the backup is unknown to the server, and keeps what is on their device.
    dan.sees("the refusal", |a| {
        matches!(a.connection, Connection::Refused { .. }).then_some(())
    })
    .await;
    assert_eq!(texts(&dan, later).await, ["said later"]);

    // Nobody is stuck: the queued message arrives, and new ones carry higher numbers than any seen.
    ann.reads(kitchen, "queued meanwhile").await;
    let after = ann.says(kitchen, "after the restore").await;
    assert_eq!(after.delivery, Delivery::Sent);
    assert!(after.seq > before, "{} {before}", after.seq);
    ben.reads(kitchen, "after the restore").await;
    ben.says(kitchen, "ben too").await;
    ann.reads(kitchen, "ben too").await;
    ann.says(board, "board goes on").await;
    ben.reads(board, "board goes on").await;
    // Nothing had is lost, and nothing is taken twice.
    for (conversation, had) in [(kitchen, &had[0]), (board, &had[1])] {
        let now = texts(&ben, conversation).await;
        assert!(had.iter().all(|text| now.contains(text)), "{had:?} {now:?}");
        let mut once = now.clone();
        once.sort();
        once.dedup();
        assert_eq!(once.len(), now.len(), "{now:?}");
    }

    // The one who was away reads the mail from before, then joins the new group, and misses nothing said meanwhile.
    ann.says(kitchen, "before cat is back").await;
    cat.person.start();
    online(&cat).await;
    cat.enters(kitchen).await;
    cat.reads(kitchen, "waiting for cat").await;
    cat.reads(kitchen, "before cat is back").await;
    ann.says(kitchen, "welcome back").await;
    cat.reads(kitchen, "welcome back").await;
    cat.says(kitchen, "cat is here").await;
    ben.reads(kitchen, "cat is here").await;
    ann.reads(kitchen, "cat is here").await;

    // The closed state lasts past a restart, and the person can delete the copy, also with no server.
    let mut ben = ben;
    ben.person.start();
    online(&ben).await;
    is_gone(&ben, later).await;
    ben.enters(kitchen).await;
    server.stop().await;
    ben.act(OrgAction::DeleteConversation(later));
    ben.sees("the copy gone", |a| {
        a.conversations.iter().all(|c| c.id != later).then_some(())
    })
    .await;

    // The same backup once more: numbers still only go up.
    go_back(&server, &file, key);
    server.restart().await;
    online(&ann).await;
    online(&ben).await;
    let again = ann.says(kitchen, "after the second").await;
    assert!(again.seq > after.seq);
    ben.reads(kitchen, "after the second").await;
    ben.says(kitchen, "still talking").await;
    ann.reads(kitchen, "still talking").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_servers_word_that_someone_is_out_removes_their_copy() {
    let mut server = Server::start().await;
    let [ann, mut ben] = Seat::org(&server, ["ann", "ben"]).await;
    let mut chats = Vec::new();
    for name in ["removed", "deleted", "forgotten"] {
        let chat = ann.makes(name, None, &["ben"]).await;
        ben.enters(chat).await;
        ann.says(chat, name).await;
        ben.reads(chat, name).await;
        chats.push(chat);
    }
    ben.person.stop();
    ann.act(OrgAction::ChangeMembers {
        conversation: chats[0],
        add: vec![],
        remove: vec![ann.id("ben").await],
    });
    ann.act(OrgAction::DeleteConversation(chats[1]));
    ann.sees("both done", |a| {
        let removed = a.conversations.iter().find(|c| c.id == chats[0])?;
        let deleted = a.conversations.iter().all(|c| c.id != chats[1]);
        (removed.members.len() == 1 && deleted).then_some(())
    })
    .await;
    // The mail that said so is older than the org keeps mail.
    server.app.advance_clock(40 * 24 * 60 * 60 * 1000);
    jobs::once(&server.app).await.unwrap();
    server.stop().await;
    let db = server.dir.path().join("oniontato.db");
    let left: i64 = look(&db, "SELECT count(*) FROM mailbox");
    assert_eq!(left, 0);
    // The third one is simply not there: nothing says anybody left it.
    let conn = Sql::open(&db).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    conn.execute(
        "DELETE FROM conversations WHERE id = ?1",
        [chats[2].0.as_slice()],
    )
    .unwrap();
    drop(conn);
    server.restart().await;

    ben.person.start();
    ben.sees("what is out", |a| {
        let has = |id| a.conversations.iter().any(|c| c.id == id);
        (!has(chats[0]) && !has(chats[1])).then_some(())
    })
    .await;
    is_gone(&ben, chats[2]).await;
    assert_eq!(texts(&ben, chats[2]).await, ["forgotten"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn backups_are_kept_where_chosen_and_a_missing_folder_is_told_at_once() {
    let server = Server::start().await;
    server.org("home").await;
    let health = async || {
        let status: Status = server.admin(Method::GET, "status", Ack {}).await;
        status.backups.unwrap()
    };
    let at_first = health().await;
    assert_eq!(at_first.place(), BackupPlace::SameDisk);
    assert!(!at_first.kit_saved);

    let same = tempfile::tempdir().unwrap();
    // Another device than the server's temporary folder: the disk when that is in memory, memory when it isn't.
    #[cfg(target_os = "linux")]
    let other = {
        let mounts = std::fs::read_to_string("/proc/mounts").unwrap();
        let outside = match mounts.contains(" /tmp tmpfs ") {
            true => env!("CARGO_TARGET_TMPDIR"),
            false => "/dev/shm",
        };
        tempfile::tempdir_in(outside).unwrap()
    };
    let rows: &[(&Path, BackupPlace)] = &[
        (same.path(), BackupPlace::SameDisk),
        #[cfg(target_os = "linux")]
        (other.path(), BackupPlace::OtherDisk),
    ];
    let choose = async |folder: &str| {
        let mut config: ServerConfig = server.admin(Method::GET, "config", Ack {}).await;
        config.backup_folder = Some(folder.to_owned());
        server
            .try_admin::<ServerConfig>(Method::PUT, "config", config)
            .await
    };
    assert_eq!(choose("backups/here").await.unwrap_err().0, 400);
    for &(parent, place) in rows {
        let folder = parent.join("backups");
        choose(folder.to_str().unwrap()).await.unwrap();
        assert_eq!(health().await.place(), place, "{folder:?}");
        let made: BackupRow = server.admin(Method::POST, "backups", Ack {}).await;
        assert!(folder.join(made.file).is_file());

        // The disk is unplugged: nothing is written into the empty place it leaves.
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(health().await.place(), BackupPlace::Missing);
        let checks: Health = server.admin(Method::GET, "health", Ack {}).await;
        let last = checks.checks.iter().find(|c| c.title == "Last backup");
        assert!(last.unwrap().means.contains("is missing"));
        let refused = server.try_admin::<BackupRow>(Method::POST, "backups", Ack {});
        assert!(refused.await.unwrap_err().1.message.contains("is missing"));
        assert!(!folder.exists());
    }

    let kit: BackupKit = server.admin(Method::GET, "backup-kit", Ack {}).await;
    let key: BackupKey = server.admin(Method::GET, "backup-key", Ack {}).await;
    assert_eq!(
        backup::read_key(&kit.text).unwrap(),
        backup::read_key(&key.key).unwrap()
    );
    let _: Ack = server.admin(Method::POST, "backup-kit", Ack {}).await;
    assert!(health().await.kit_saved);
}

/// Every file under a folder and its bytes.
fn contents(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        match path.is_dir() {
            true => found.extend(contents(&path)),
            false => found.push((path.clone(), std::fs::read(path).unwrap())),
        }
    }
    found.sort();
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restore_touches_nothing_unless_the_whole_backup_is_good() {
    let mut server = Server::start().await;
    server.org("home").await;
    let (held, good, key) = back_up(&server).await;
    // One made by a later release.
    server.stop().await;
    server.release.steps = &NEXT;
    server.restart().await;
    let (_later, newer, _) = back_up(&server).await;
    server.stop().await;

    let bytes = std::fs::read(&good).unwrap();
    let damaged = held.path().join("damaged");
    let mut changed = bytes.clone();
    changed[bytes.len() / 2] ^= 1;
    std::fs::write(&damaged, changed).unwrap();
    let cut = held.path().join("cut");
    std::fs::write(&cut, &bytes[..bytes.len() - 100]).unwrap();

    // A folder that holds a server already.
    let place = tempfile::tempdir().unwrap();
    let data = place.path().join("data");
    backup::restore(&good, Some(key), &data, Occupied::Refuse).unwrap();
    std::fs::write(data.join("mine"), "since").unwrap();
    let untouched = contents(place.path());
    let rows: [(&str, &Path, [u8; 32], Occupied); 6] = [
        ("an existing server", &good, key, Occupied::Refuse),
        ("damaged", &damaged, key, Occupied::PutAside),
        ("cut short", &cut, key, Occupied::PutAside),
        ("another key", &good, [7; 32], Occupied::PutAside),
        ("a newer backup", &newer, key, Occupied::PutAside),
        ("not a backup", &data.join("mine"), key, Occupied::PutAside),
    ];
    for (name, file, key, occupied) in rows {
        assert!(
            backup::restore(file, Some(key), &data, occupied).is_err(),
            "{name}"
        );
        assert_eq!(contents(place.path()), untouched, "{name}");
    }
    // While a server has it open.
    let open = Db::open(&data.join("oniontato.db")).unwrap();
    let running = backup::restore(&good, Some(key), &data, Occupied::PutAside).unwrap_err();
    assert!(running.to_string().contains("running"), "{running}");
    drop(open);
    // With no room to build it, here a folder that takes nothing new.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |mode| {
            std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let untouched = contents(place.path());
        mode(0o500);
        let refused = backup::restore(&good, Some(key), &data, Occupied::PutAside);
        mode(0o700);
        assert!(refused.is_err());
        assert_eq!(contents(place.path()), untouched);
    }

    let info = backup::inspect(&good, Some(key)).unwrap();
    assert_eq!(info.orgs, ["home"]);
    let aside = backup::restore(&good, Some(key), &data, Occupied::PutAside)
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read(aside.join("mine")).unwrap(), b"since");
    assert!(aside.starts_with(place.path()));
    assert!(data.join("oniontato.db").is_file() && !data.join("mine").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_cut_off_through_a_restore_says_nothing_under_its_old_keys() {
    let mut server = Server::start().await;
    let owner = server.org("home").await;
    let proxy = Proxy::start(&server).await;
    let ann = Seat::new("ann", owner).await;
    let ben = Seat::new("ben", server.invite("home").await).await;
    let cat = Seat::new("cat", proxy.through(&server.invite("home").await)).await;
    ann.id("ben").await;
    ann.id("cat").await;
    // Made in one commit, as the group after the restore will be: both have the same number.
    let den = ann.makes("den", None, &["ben", "cat"]).await;
    ben.enters(den).await;
    cat.enters(den).await;
    ann.says(den, "before").await;
    ben.reads(den, "before").await;
    cat.reads(den, "before").await;
    // The backup holds no key package of cat's, so the new group starts without it: cat is in step by the number
    // alone, and by nothing else.
    server
        .app
        .db
        .write(|c| {
            c.execute(
                "DELETE FROM key_packages WHERE device_id IN
                 (SELECT d.id FROM devices d JOIN users u ON u.id = d.user_id WHERE u.username = 'cat')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let (_held, file, key) = back_up(&server).await;

    proxy.filter(|_| Verdict::Cut);
    server.stop().await;
    cat.sees("that it is cut off", |a| {
        (a.connection != Connection::Online).then_some(())
    })
    .await;
    cat.person.say(cat.account, den, "queued by cat");
    go_back(&server, &file, key);
    server.restart().await;
    online(&ann).await;
    online(&ben).await;
    // The others are in the new group before cat is back.
    ann.says(den, "new keys").await;
    ben.reads(den, "new keys").await;

    proxy.filter(|_| Verdict::Pass);
    cat.act(OrgAction::Reconnect);
    online(&cat).await;
    ann.reads(den, "queued by cat").await;
    ben.reads(den, "queued by cat").await;
    ann.says(den, "all three").await;
    cat.reads(den, "all three").await;
}
