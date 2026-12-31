//! The small things that make the app usable day to day: blocking, what a newcomer is told, linking without an invite,
//! taking a request back, and drafts.

mod common;

use common::{Person, Seat, Server, in_account, link, said};
use oniontato_client_core::{
    Action,
    action::OrgAction,
    state::{Body, Connection, Join, OrgPage},
};
use oniontato_policy::{Value, keys};

/// What a conversation says, oldest first, notes included.
fn lines(seat: &Seat, conversation: oniontato_client_core::Id) -> Vec<String> {
    let state = seat.person.client.state();
    let account = in_account(&state, seat.account).unwrap();
    let messages = &account.timelines[&conversation].messages;
    messages
        .iter()
        .map(|m| match &m.body {
            Body::Note(note) => format!("({note})"),
            _ => said(m).unwrap_or("?").to_owned(),
        })
        .collect()
}

async fn block(seat: &Seat, name: &str, blocked: bool) {
    let member = seat.id(name).await;
    seat.act(OrgAction::Block { member, blocked });
    seat.sees("the block", |a| {
        (a.members.get(&member)?.blocked == blocked).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_person_is_quiet_here_and_is_not_told() {
    let server = Server::start().await;
    let [ann, ben, cat] = Seat::org(&server, ["ann", "ben", "cat"]).await;
    let group = ben.makes("shed", None, &["ann", "cat"]).await;
    ann.enters(group).await;
    cat.enters(group).await;
    let direct = ann.direct("ben").await;
    ben.enters(direct).await;
    ann.says(direct, "old news").await;
    ben.reads(direct, "old news").await;
    let summary = async |conversation, unread, last: &str| {
        ben.sees(&format!("{unread} unread after {last:?}"), |a| {
            let c = a.conversations.iter().find(|c| c.id == conversation)?;
            let text = c.last_message.as_ref().map(|m| m.text.as_str());
            (c.unread == unread && text == Some(last)).then_some(())
        })
        .await;
    };
    ben.act(OrgAction::Open(OrgPage::Home));

    block(&ben, "ann", true).await;
    ben.sees("nothing unread from them", |a| {
        a.conversations
            .iter()
            .find(|c| c.id == direct && c.unread == 0)
            .map(drop)
    })
    .await;
    let delivered = ann.says(direct, "potato").await;
    assert!(!matches!(
        delivered.delivery,
        oniontato_client_core::state::Delivery::Failed(_)
    ));
    ann.says(group, "onion in the shed").await;
    // What someone else says afterwards shows that ann's was taken in.
    cat.says(group, "carrot").await;
    ben.reads(group, "carrot").await;
    ben.reads(direct, "potato").await;
    ben.act(OrgAction::Open(OrgPage::Home));
    summary(group, 1, "carrot").await;
    summary(direct, 0, "old news").await;

    // Nothing is said to them, and search leaves their words out; shared conversations stay open to both.
    ben.person.say(ben.account, direct, "no");
    ben.told("You blocked this person.").await;
    ben.says(group, "still here").await;
    cat.reads(group, "still here").await;
    ben.act(OrgAction::Search("onion".into()));
    ben.sees("the search", |a| {
        (a.search.query == "onion" && !a.search.running).then_some(())
    })
    .await;
    let state = ben.person.client.state();
    assert!(
        in_account(&state, ben.account)
            .unwrap()
            .search
            .messages
            .is_empty()
    );

    // A device linked afterwards blocks them too.
    let second = Person::new("ben");
    let account = link(
        &second,
        &ben.person,
        ben.account,
        server.invite("home").await,
    )
    .await;
    second
        .until("the block on the new device", |s| {
            in_account(s, account)?
                .members
                .values()
                .find(|m| m.username == "ann" && m.blocked)
                .map(drop)
        })
        .await;

    block(&ben, "ann", false).await;
    ben.says(direct, "hello again").await;
    ann.reads(direct, "hello again").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_came_before_is_said_and_so_is_who_joined() {
    let server = Server::start().await;
    let [ann, mut ben] = Seat::org(&server, ["ann", "ben"]).await;
    let group = ann.makes("cellar", None, &["ben"]).await;
    ben.enters(group).await;
    let missed = |seat: &Seat| {
        let state = seat.person.client.state();
        let account = in_account(&state, seat.account).unwrap();
        let c = account.conversations.iter().find(|c| c.id == group);
        c.unwrap().missed_history
    };
    assert!(!missed(&ann) && !missed(&ben), "a new conversation");

    // A member who was only away reads all of it, and missed nothing.
    ben.person.stop();
    let late = ann.makes("attic", None, &["ben"]).await;
    ann.says(late, "while you were out").await;
    ben.person.start();
    ben.enters(late).await;
    ben.reads(late, "while you were out").await;
    ben.sees("nothing missed", |a| {
        a.conversations
            .iter()
            .find(|c| c.id == late && !c.missed_history)
            .map(drop)
    })
    .await;

    ann.says(group, "before").await;
    ben.enters(group).await;
    ben.reads(group, "before").await;
    let cat = Seat::new("cat", server.invite("home").await).await;
    let cat_id = ann.id("cat").await;
    ann.act(OrgAction::ChangeMembers {
        conversation: group,
        add: vec![cat_id],
        remove: vec![],
    });
    cat.enters(group).await;
    ben.finds(group, "who joined", |m| {
        m.body == Body::Note("cat joined".into())
    })
    .await;
    ann.says(group, "after").await;
    cat.reads(group, "after").await;
    ben.reads(group, "after").await;
    assert!(missed(&cat) && !missed(&ben));
    assert_eq!(lines(&cat, group), ["after"]);
    assert_eq!(lines(&ben, group), ["before", "(cat joined)", "after"]);

    // Older messages still load past the note.
    ben.act(OrgAction::Open(OrgPage::Home));
    ben.enters(group).await;
    assert_eq!(lines(&ben, group), ["before", "(cat joined)", "after"]);

    // A newly linked device is as new as a newcomer.
    let second = Person::new("ben");
    let account = link(
        &second,
        &ben.person,
        ben.account,
        server.invite("home").await,
    )
    .await;
    second
        .until("nothing from before on the new device", |s| {
            in_account(s, account)?
                .conversations
                .iter()
                .find(|c| c.id == group && c.missed_history)
                .map(drop)
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_who_may_not_invite_links_a_device_by_the_orgs_own_link() {
    let server = Server::start().await;
    let [ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    ann.set(&[(keys::JOINING_WHO_MAY_INVITE, Value::Text("admins".into()))])
        .await;
    ben.has(&[(keys::JOINING_WHO_MAY_INVITE, Value::Text("admins".into()))])
        .await;
    ben.act(OrgAction::Open(OrgPage::Devices));
    let own = ben
        .sees("the org's link", |a| {
            (!a.own_link.is_empty()).then(|| a.own_link.clone())
        })
        .await;

    // It holds no invite: nobody can join by it.
    let stranger = Person::new("mallory");
    stranger
        .client
        .send(Action::OpenInvite { link: own.clone() });
    stranger
        .until("the preview", |s| {
            matches!(s.join, Join::Preview { .. }).then_some(())
        })
        .await;
    stranger.client.send(Action::Join {
        link: own.clone(),
        username: "mallory".into(),
        display_name: "Mallory".into(),
        rules: String::new(),
        session_only: false,
    });
    stranger
        .until("the refusal", |s| {
            matches!(
                &s.join,
                Join::Preview {
                    problem: Some(_),
                    ..
                }
            )
            .then_some(())
        })
        .await;

    let second = Person::new("ben");
    let account = link(&second, &ben.person, ben.account, own).await;
    second
        .until("online", |s| {
            (in_account(s, account)?.connection == Connection::Online).then_some(())
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_while_waiting_takes_the_request_back() {
    let mut server = Server::start().await;
    let [ann] = Seat::org(&server, ["ann"]).await;
    ann.set(&[(keys::JOINING_MODE, Value::Text("approval".into()))])
        .await;
    ann.act(OrgAction::ShareLink);
    let shared = ann
        .sees("the shared link", |a| a.new_invite_link.clone())
        .await;

    // Kept on disk, or in memory only.
    for (name, session_only) in [("ben", false), ("cat", true)] {
        let who = Person::new(name);
        who.client.send(Action::Join {
            link: shared.clone(),
            username: name.into(),
            display_name: name.into(),
            rules: String::new(),
            session_only,
        });
        let account = who
            .until("waiting", |s| {
                s.accounts
                    .iter()
                    .find(|a| a.connection == Connection::Waiting)
                    .map(|a| a.id)
            })
            .await;
        ann.sees("the request", |a| {
            a.join_requests
                .iter()
                .find(|r| r.username == name)
                .map(drop)
        })
        .await;
        who.act(account, OrgAction::SignOut);
        ann.sees("the request gone", |a| {
            a.join_requests.is_empty().then_some(())
        })
        .await;
    }

    // Signed out while the server can't be reached: it hears once it can.
    let dan = Person::new("dan");
    dan.client.send(Action::Join {
        link: shared,
        username: "dan".into(),
        display_name: "dan".into(),
        rules: String::new(),
        session_only: false,
    });
    let account = dan
        .until("waiting", |s| {
            s.accounts
                .iter()
                .find(|a| a.connection == Connection::Waiting)
                .map(|a| a.id)
        })
        .await;
    ann.sees("the request", |a| {
        a.join_requests
            .iter()
            .find(|r| r.username == "dan")
            .map(drop)
    })
    .await;
    server.stop().await;
    dan.until("offline", |s| {
        (in_account(s, account)?.connection == Connection::Offline).then_some(())
    })
    .await;
    dan.act(account, OrgAction::SignOut);
    dan.until("the org forgotten", |s| s.accounts.is_empty().then_some(()))
        .await;
    server.restart().await;
    ann.act(OrgAction::Reconnect);
    ann.sees("the request gone after all", |a| {
        (a.connection == Connection::Online && a.join_requests.is_empty()).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_draft_is_there_after_a_restart() {
    let server = Server::start().await;
    let [mut ann, _ben] = Seat::org(&server, ["ann", "ben"]).await;
    let direct = ann.direct("ben").await;
    ann.act(OrgAction::SetDraft {
        conversation: direct,
        text: "half a potato".into(),
    });
    ann.sees("the draft", |a| {
        a.conversations
            .iter()
            .find(|c| c.id == direct && c.draft == "half a potato")
            .map(drop)
    })
    .await;
    // Something done after it shows that it was written down.
    ann.says(ann.makes("notes", None, &[]).await, "later").await;
    ann.person.restart().await;
    ann.sees("the draft again", |a| {
        a.conversations
            .iter()
            .find(|c| c.id == direct && c.draft == "half a potato")
            .map(drop)
    })
    .await;
}
