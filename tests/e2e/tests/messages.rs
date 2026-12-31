mod common;

use common::{Person, Server};
use oniontato_client_core::{
    action::OrgAction,
    state::{ConversationKind, Membership},
};

#[tokio::test(flavor = "multi_thread")]
async fn direct_messages_and_groups_reach_everyone_and_stay_unread_by_the_server() {
    let server = Server::start().await;
    let owner_link = server.org("home").await;
    let (ann, ben, cat) = (Person::new("ann"), Person::new("ben"), Person::new("cat"));
    let a = ann.join(owner_link).await;
    let b = ben.join(server.invite("home").await).await;
    let c = cat.join(server.invite("home").await).await;

    let ben_id = ann.member(a, "ben").await;
    ann.act(a, OrgAction::OpenDirect(ben_id));
    let direct = ann
        .conversation(a, "the direct chat", |c| c.kind == ConversationKind::Direct)
        .await;
    ann.say(a, direct, "secret-one");
    ben.conversation(b, "ben's keys", |c| {
        c.id == direct && c.membership == Membership::Joined
    })
    .await;
    let got = ben.reads(b, direct, "secret-one").await;
    assert_eq!(got.sender, ben.member(b, "ann").await);
    ben.say(b, direct, "secret-two");
    ann.reads(a, direct, "secret-two").await;

    let members = vec![ben_id, ann.member(a, "cat").await];
    ann.act(
        a,
        OrgAction::CreateConversation {
            kind: ConversationKind::Group,
            name: "trio".into(),
            topic: String::new(),
            private: true,
            announcement: false,
            server_readable: false,
            members,
        },
    );
    let trio = ann
        .conversation(a, "the group", |c| c.title == "trio")
        .await;
    ann.say(a, trio, "secret-three");
    for (who, account) in [(&ben, b), (&cat, c)] {
        who.reads(account, trio, "secret-three").await;
    }
    cat.say(c, trio, "secret-four");
    for (who, account) in [(&ann, a), (&ben, b)] {
        who.reads(account, trio, "secret-four").await;
    }

    for file in ["oniontato.db", "oniontato.db-wal"] {
        let bytes = std::fs::read(server.dir.path().join(file)).unwrap();
        assert!(
            !bytes.windows(7).any(|w| w == b"secret-"),
            "{file} holds a message in the clear"
        );
    }
}
