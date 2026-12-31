//! The dashboard's live numbers: what real clients send is what is counted, and the dashboard's own questions aren't.

mod common;

use common::{PATIENCE, Seat, Server};
use oniontato_admin_api::{Ack, CheckState, Flow, Health, Live, Status, Traffic};
use oniontato_client_core::{
    action::OrgAction,
    state::{Body, Transfer},
};
use reqwest::Method;

const SIZE: u64 = 3 * 1024 * 1024;
/// The first bytes of a request arrive before it has said what it is.
const HEAD: u64 = 64 * 1024;

async fn live(server: &Server, since: u64) -> Live {
    server
        .admin(Method::GET, &format!("live?since={since}"), Ack {})
        .await
}

async fn live_when(server: &Server, what: &str, is: impl Fn(&Live) -> bool) -> Live {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let live = live(server, 0).await;
            if is(&live) {
                return live;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never {what}"))
}

fn total(live: &Live, traffic: Traffic) -> Flow {
    let split = live.splits.iter().find(|s| s.traffic == traffic as i32);
    split.and_then(|s| s.total).unwrap()
}

#[tokio::test]
async fn what_passes_the_server_is_counted_and_looking_is_not() {
    let server = Server::start().await;
    let [ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    let direct = ann.direct("ben").await;
    ben.enters(direct).await;
    let before = live(&server, 0).await;

    let path = ann.person.dir().join("holiday-photo.bin");
    std::fs::write(&path, vec![7; SIZE as usize]).unwrap();
    ann.act(OrgAction::Send {
        conversation: direct,
        text: "the plan".into(),
        reply_to: None,
        files: vec![path],
    });
    let message = ben.person.reads(ben.account, direct, "the plan").await;
    let Body::Text { files, .. } = &message.body else {
        panic!("{message:?}");
    };
    ben.act(OrgAction::Download {
        conversation: direct,
        message: message.key,
        file: files[0].id,
    });
    ben.sees("the file", |a| {
        let timeline = a.timelines.get(&direct)?;
        timeline.messages.iter().find_map(|m| match &m.body {
            Body::Text { files, .. } => files
                .iter()
                .find_map(|f| matches!(f.transfer, Transfer::Local(_)).then_some(())),
            _ => None,
        })
    })
    .await;

    // Both ways of the file, counted as ciphertext on the wire: its size and a little framing.
    let after = live_when(&server, "the file counted, and nothing moving", |live| {
        live.files_moving == 0 && live.messages_last_minute >= 1 && !live.seconds.is_empty()
    })
    .await;
    let moved = |flow: fn(Flow) -> u64| {
        flow(total(&after, Traffic::Files)) - flow(total(&before, Traffic::Files))
    };
    for counted in [moved(|f| f.down), moved(|f| f.up)] {
        assert!(
            (SIZE - HEAD..SIZE + SIZE / 10).contains(&counted),
            "{counted} for {SIZE}"
        );
    }
    let messages = total(&after, Traffic::Messages);
    assert!(messages.up > 0 && messages.down > 0);
    // The splits are the whole, cut two ways.
    let whole = after.total.unwrap();
    for cut in [
        &[
            Traffic::Messages,
            Traffic::Files,
            Traffic::Calls,
            Traffic::Other,
        ][..],
        &[Traffic::Direct, Traffic::Relay, Traffic::Tunnel],
    ] {
        let sum = cut.iter().map(|t| total(&after, *t));
        assert_eq!(
            sum.map(|f| f.up + f.down).sum::<u64>(),
            whole.up + whole.down
        );
    }
    assert_eq!(total(&after, Traffic::Direct), whole);
    assert_eq!(after.today, after.total);
    assert_eq!((after.connections, after.online_devices), (2, 2));
    assert_eq!((after.active_calls, after.people_in_calls), (0, 0));
    assert!(after.peak.unwrap().up > 0);
    assert!(after.answers.unwrap().of > 0 && after.writes.unwrap().of > 0);
    assert!(after.memory_bytes > 0 && after.database_bytes > 0);
    live_when(&server, "the file in the data folder's size", |live| {
        live.storage_used > SIZE
    })
    .await;

    // Samples after the last one seen, and no older.
    let last = after.seconds.last().unwrap().n;
    let next = live_when(&server, "another second", |live| {
        live.seconds.last().is_some_and(|s| s.n > last)
    })
    .await;
    assert!(next.seconds.len() <= 300);
    assert!(live(&server, last).await.seconds.iter().all(|s| s.n > last));

    // A tunnel's word about its visitor makes it a way in of its own.
    let url = format!("http://{}/v2/key", server.app.cfg.listen);
    let through = reqwest::Client::new()
        .get(url)
        .header("x-forwarded-for", "203.0.113.9");
    assert!(through.send().await.unwrap().status().is_success());
    let tunnelled = total(&live(&server, 0).await, Traffic::Tunnel);
    assert!(tunnelled.up > 0);

    drop((ann, ben));
    let gone = live_when(&server, "everybody gone", |live| {
        live.connections == 0 && live.online_devices == 0
    })
    .await;
    // Asking again and again adds nothing.
    let mut seen = gone.total;
    for _ in 0..3 {
        let again = live(&server, 0).await.total;
        assert_eq!(seen, again);
        seen = again;
    }
}

#[tokio::test]
async fn health_names_what_is_wrong_worst_first_and_status_carries_the_worst() {
    let server = Server::start().await;
    let health: Health = server.admin(Method::GET, "health", Ack {}).await;
    let found: Vec<(&str, i32)> = health
        .checks
        .iter()
        .map(|check| (check.title.as_str(), check.state))
        .collect();
    // No call port was opened here, nothing leads here from outside and no backup was made.
    assert_eq!(found[0], ("Call port", CheckState::Broken as i32));
    for (title, state) in [
        ("Reachable from outside", CheckState::Look),
        ("Last backup", CheckState::Look),
        ("Database", CheckState::Fine),
        ("Clock", CheckState::Fine),
    ] {
        assert!(found.contains(&(title, state as i32)), "{title}: {found:?}");
    }
    let status: Status = server.admin(Method::GET, "status", Ack {}).await;
    assert_eq!(status.worst.as_ref(), health.checks.first());
}

/// A check that fails is something to say, never a status that can't be had.
#[tokio::test]
async fn an_unreadable_backup_folder_is_a_finding_and_status_still_answers() {
    let server = Server::start_with(
        |config, dir| {
            let file = dir.join("not-a-folder");
            std::fs::write(&file, "").unwrap();
            config.0.backup_folder = Some(file.to_string_lossy().into_owned());
        },
        Default::default(),
    )
    .await;
    let status: Status = server.admin(Method::GET, "status", Ack {}).await;
    let health: Health = server.admin(Method::GET, "health", Ack {}).await;
    let backup = health.checks.iter().find(|c| c.title == "Last backup");
    assert_eq!(backup.unwrap().state(), CheckState::Broken);
    assert!(status.worst.is_some());
}
