//! The recovery kit, with real clients and a real server: made on one device, used on another.

mod common;

use common::{Person, Seat, Server, back_up, go_back, in_account, kit_file, make_kit, use_kit};
use oniontato_client_core::{
    AccountId, Action, AppState,
    action::OrgAction,
    state::{Account, Body, Connection, KitDue, KitStep, Membership, OrgPage, Trust},
};
use oniontato_policy::{Value, keys};
use oniontato_server::limits::{Rate, Rates};

async fn sees<T>(
    who: &Person,
    account: AccountId,
    what: &str,
    find: impl Fn(&Account) -> Option<T>,
) -> T {
    who.until(what, |s| find(in_account(s, account)?)).await
}

fn online(account: &Account) -> Option<()> {
    (account.connection == Connection::Online).then_some(())
}

fn refused_saying(words: &'static str) -> impl Fn(&Account) -> Option<()> {
    move |a| match &a.connection {
        Connection::Refused { message } => message.contains(words).then_some(()),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kit_brings_the_account_back_when_every_device_is_gone() {
    let server = Server::start().await;
    let [mut ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    let chat = ann.direct("ben").await;
    ben.enters(chat).await;
    ann.says(chat, "before").await;
    // The first thing written brings the offer.
    ann.person
        .until("the offer", |s| {
            (s.kit_due() == Some(KitDue::Offer)).then_some(())
        })
        .await;
    ann.person.client.send(Action::PostponeKit);
    ann.person
        .until("the reminder", |s| {
            (s.kit_due() == Some(KitDue::Remind)).then_some(())
        })
        .await;
    let ben_id = ann.id("ben").await;
    let ann_id = ben.id("ann").await;
    for (who, other) in [(&ann, ben_id), (&ben, ann_id)] {
        who.act(OrgAction::Open(OrgPage::Profile(other)));
        who.sees("the safety number", |a| {
            a.members[&other].safety_number.clone()
        })
        .await;
        who.act(OrgAction::SetVerified {
            member: other,
            verified: true,
        });
        who.sees("verified", |a| {
            (a.members[&other].trust == Trust::Verified).then_some(())
        })
        .await;
    }

    let (_dir, path) = kit_file();
    let code = make_kit(&ann.person, &path).await;
    assert_eq!(ann.person.client.state().kit_due(), None);
    let saved = std::fs::read(&path).unwrap();
    for hidden in ["ann", "home", "before"] {
        let found = saved.windows(hidden.len()).any(|w| w == hidden.as_bytes());
        assert!(!found || hidden.len() < 4, "{hidden} is in the clear");
    }
    // Her only device is lost.
    ann.person.stop();

    let new = Person::new("ann");
    let account = use_kit(&new, &path, &code, false).await[0];
    sees(&new, account, "online again", online).await;
    // Verified people stay verified, and nothing from before can be read.
    sees(&new, account, "ben still verified", |a| {
        a.members
            .get(&ben_id)?
            .trust
            .eq(&Trust::Verified)
            .then_some(())
    })
    .await;
    ben.sees("the note", |a| {
        let timeline = a.timelines.get(&chat)?;
        timeline
            .messages
            .iter()
            .any(|m| matches!(&m.body, Body::Note(words) if words == "ann signed in on a new device with a recovery kit"))
            .then_some(())
    })
    .await;
    // Her other devices are listed at the end, the lost one among them, to be signed out.
    let lost = sees(&new, account, "her devices", |a| {
        a.devices.iter().find(|d| !d.current).cloned()
    })
    .await;
    assert!(!lost.recovery);
    // Others' apps add the new device to its groups; what is written from then on is read, both ways.
    sees(&new, account, "the keys", |a| {
        let c = a.conversations.iter().find(|c| c.id == chat)?;
        (c.membership == Membership::Joined && c.missed_history).then_some(())
    })
    .await;
    ben.says(chat, "after").await;
    new.reads(account, chat, "after").await;
    new.say(account, chat, "it is me");
    ben.reads(chat, "it is me").await;
    let shown = new.client.state();
    let timeline = &in_account(&shown, account).unwrap().timelines[&chat];
    assert!(
        !timeline
            .messages
            .iter()
            .any(|m| matches!(&m.body, Body::Text { text, .. } if text == "before"))
    );
    new.act(account, OrgAction::RevokeDevice(lost.id));
    sees(&new, account, "one device", |a| {
        (a.devices.len() == 1).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_is_still_there_is_told_and_one_signed_out_is_told_why() {
    let server = Server::start().await;
    let [mut ann] = Seat::org(&server, ["ann"]).await;
    let (_dir, path) = kit_file();
    let code = make_kit(&ann.person, &path).await;

    let thief = Person::new("ann");
    let account = use_kit(&thief, &path, &code, false).await[0];
    sees(&thief, account, "online", online).await;
    let warning = ann
        .sees("the warning", |a| a.recoveries.first().cloned())
        .await;
    assert_eq!(
        (warning.device_name.as_str(), warning.pending),
        ("Test", false)
    );
    // "This was me" ends that warning, also once the server has sent its list again.
    ann.act(OrgAction::RecoveryWasMine {
        device: warning.device_id.clone(),
        at: warning.at,
    });
    ann.sees("no warning", |a| a.recoveries.is_empty().then_some(()))
        .await;
    ann.person.restart().await;

    // The owner, afterwards, without signing anyone out, sees which device came by the kit.
    let owner = Person::new("ann");
    let second = use_kit(&owner, &path, &code, false).await[0];
    sees(&owner, second, "the other two", |a| {
        let kits = a
            .devices
            .iter()
            .filter(|d| !d.current && d.recovery)
            .count();
        (a.devices.len() == 3 && kits == 1).then_some(())
    })
    .await;
    // Another use of the kit is another warning, and the only one there now.
    ann.sees("only the second", |a| {
        let ids: Vec<_> = a.recoveries.iter().map(|w| &w.device_id).collect();
        (ids.len() == 1 && *ids[0] != warning.device_id).then_some(())
    })
    .await;

    // Used once more, signing the others out.
    let last = Person::new("ann");
    let third = use_kit(&last, &path, &code, true).await[0];
    sees(&last, third, "online", online).await;
    sees(&last, third, "alone", |a| {
        (a.devices.len() == 1).then_some(())
    })
    .await;
    let words = "signed this device out. If that wasn't you, ask an admin of home to suspend your account now.";
    ann.sees("why", refused_saying(words)).await;
    // Nothing is wiped, and it says so again at every start.
    assert_eq!(ann.person.client.state().accounts.len(), 1);
    ann.person.restart().await;
    ann.sees("why, again", refused_saying(words)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_org_signs_in_on_its_own_and_one_that_is_away_holds_up_no_other() {
    let near = Server::start().await;
    let mut far = Server::start().await;
    let ann = Person::new("ann");
    ann.join(near.org("near").await).await;
    ann.join(far.org("far").await).await;
    let (_dir, path) = kit_file();
    let code = make_kit(&ann, &path).await;
    far.stop().await;

    let new = Person::new("ann");
    let accounts = use_kit(&new, &path, &code, false).await;
    let by_org = |slug: &'static str| {
        let accounts = accounts.clone();
        move |s: &AppState| {
            s.accounts
                .iter()
                .find(|a| accounts.contains(&a.id) && a.org_slug == slug)
                .map(|a| Account::clone(a))
        }
    };
    new.until("near is back", |s| online(&by_org("near")(s)?))
        .await;
    new.until("far is tried again", |s| {
        (by_org("far")(s)?.connection == Connection::Offline).then_some(())
    })
    .await;
    far.restart().await;
    new.until("far is back", |s| online(&by_org("far")(s)?))
        .await;

    // The same kit again: both are here already.
    new.client.send(Action::CloseKit);
    new.client.send(Action::OpenKit {
        path: path.clone(),
        code: code.clone(),
    });
    new.until("both are here", |s| match &s.kit_step {
        KitStep::Opened { orgs } => orgs.iter().all(|o| o.already).then_some(()),
        _ => None,
    })
    .await;
    new.client.send(Action::Restore {
        sign_out_others: false,
    });
    new.until("told", |s| {
        let told = |name: &str| {
            let words = format!("You are already in {name}.");
            s.notices.iter().any(|n| n.text == words)
        };
        (told("near") && told("far") && s.accounts.len() == 2).then_some(())
    })
    .await;

    // A wrong code, and a kit of an org joined since.
    new.client.send(Action::OpenKit {
        path: path.clone(),
        code: "0000-0000-0000-0000-0000-0000-0000".into(),
    });
    new.until("the wrong code", |s| {
        s.notices
            .iter()
            .any(|n| n.text.contains("does not open this file"))
            .then_some(())
    })
    .await;
    new.join(near.org("third").await).await;
    new.until("out of date", |s| {
        (s.kit_due() == Some(KitDue::OutOfDate)).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recovery_waits_for_an_admin_like_any_new_device() {
    let server = Server::start().await;
    let [owner, mut ben] = Seat::org(&server, ["olga", "ben"]).await;
    owner
        .set(&[(keys::SECURITY_DEVICE_APPROVAL, Value::Flag(true))])
        .await;
    let (_dir, path) = kit_file();
    let code = make_kit(&ben.person, &path).await;
    ben.person.stop();

    let mut new = Person::new("ben");
    let account = use_kit(&new, &path, &code, true).await[0];
    let waiting = |a: &Account| (a.connection == Connection::Waiting).then_some(());
    sees(&new, account, "waiting", waiting).await;
    // Also after the app was closed meanwhile.
    new.restart().await;
    sees(&new, account, "waiting still", waiting).await;
    let request = owner
        .sees("the request", |a| a.join_requests.first().cloned())
        .await;
    assert!(request.recovery);
    owner.act(OrgAction::AnswerJoinRequest {
        request: request.id,
        accept: true,
    });
    sees(&new, account, "let in", online).await;
    sees(&new, account, "alone", |a| {
        (a.devices.len() == 1).then_some(())
    })
    .await;

    // A request that still waits can't be answered as one's own: once let in, it warns.
    let other = Person::new("ben");
    use_kit(&other, &path, &code, false).await;
    let asks = sees(&new, account, "the request's warning", |a| {
        a.recoveries.iter().find(|w| w.pending).cloned()
    })
    .await;
    new.act(
        account,
        OrgAction::RecoveryWasMine {
            device: asks.device_id.clone(),
            at: asks.at,
        },
    );
    let request = owner
        .sees("the second request", |a| a.join_requests.first().cloned())
        .await;
    owner.act(OrgAction::AnswerJoinRequest {
        request: request.id,
        accept: true,
    });
    sees(&new, account, "the warning, let in", |a| {
        a.recoveries
            .iter()
            .any(|w| !w.pending && w.device_id == asks.device_id)
            .then_some(())
    })
    .await;
}

/// More orgs, or people, behind one address than the server takes in one go: the rest come a little later.
#[tokio::test(flavor = "multi_thread")]
async fn a_recovery_that_is_rate_limited_is_tried_again() {
    let server = Server::start_limited(Rates {
        recover: Rate {
            limit: 1,
            window_ms: 4_000,
        },
        ..Rates::default()
    })
    .await;
    let ann = Person::new("ann");
    ann.join(server.org("one").await).await;
    ann.join(server.org("two").await).await;
    let (_dir, path) = kit_file();
    let code = make_kit(&ann, &path).await;

    let new = Person::new("ann");
    let accounts = use_kit(&new, &path, &code, false).await;
    let states = |s: &AppState| -> Vec<Connection> {
        let of = |id: &AccountId| in_account(s, *id).map(|a| a.connection.clone());
        accounts.iter().filter_map(of).collect()
    };
    new.until("one in, one put off", |s| {
        let states = states(s);
        (states.contains(&Connection::Online) && states.contains(&Connection::Offline))
            .then_some(())
    })
    .await;
    new.until("both in", |s| {
        let states = states(s);
        assert!(
            !states
                .iter()
                .any(|c| matches!(c, Connection::Refused { .. })),
            "{states:?}"
        );
        states
            .iter()
            .all(|c| *c == Connection::Online)
            .then_some(())
    })
    .await;
}

/// A backup from before a kit was used knows nothing of the device the kit added. That device isn't signed up there,
/// and no kit is blamed for it; the kit itself still works.
#[tokio::test(flavor = "multi_thread")]
async fn a_kit_works_against_a_server_restored_from_a_backup() {
    let mut server = Server::start().await;
    let [mut ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    let chat = ann.direct("ben").await;
    ben.enters(chat).await;
    ann.says(chat, "before").await;
    let (_dir, path) = kit_file();
    let code = make_kit(&ann.person, &path).await;
    let (_held, file, key) = back_up(&server).await;

    let mut since = Person::new("ann");
    let added = use_kit(&since, &path, &code, true).await[0];
    sees(&since, added, "online", online).await;
    sees(
        &ann.person,
        ann.account,
        "why it was signed out",
        refused_saying("recovery kit"),
    )
    .await;
    server.stop().await;
    go_back(&server, &file, key);
    server.restart().await;

    sees(
        &since,
        added,
        "that it isn't signed up",
        refused_saying("not signed up"),
    )
    .await;
    // Her first device is there again, as the backup has it.
    ann.person.stop();
    ann.person.start();
    sees(&ann.person, ann.account, "online", online).await;
    ann.person.stop();
    since.stop();

    let new = Person::new("ann");
    let account = use_kit(&new, &path, &code, false).await[0];
    sees(&new, account, "online", online).await;
    sees(&new, account, "the chat", |a| {
        let c = a.conversations.iter().find(|c| c.id == chat)?;
        (c.membership == Membership::Joined).then_some(())
    })
    .await;
    ben.says(chat, "after the restore").await;
    new.reads(account, chat, "after the restore").await;
}
