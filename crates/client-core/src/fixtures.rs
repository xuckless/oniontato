//! A rich `AppState` for interface tests. Nothing here is real.

use std::{collections::BTreeMap, sync::Arc};

use crate::{AccountId, Id, state::*};

const T: i64 = 1_798_700_000_000;

fn id(n: u8) -> Id {
    Id([n; 16])
}

/// Two orgs: one online with every kind of conversation and message, one offline and empty.
pub fn demo() -> AppState {
    let (me, ana, ben) = (id(1), id(2), id(3));
    let members: BTreeMap<_, _> = [
        (me, "sam", "Sam", Role::Owner, true, Trust::Verified),
        (ana, "ana", "Ana", Role::Admin, true, Trust::Unverified),
        (ben, "ben", "Ben", Role::Member, false, Trust::KeyChanged),
    ]
    .map(|(id, username, display_name, role, online, trust)| {
        let member = Member {
            id,
            username: username.into(),
            display_name: display_name.into(),
            role,
            online,
            last_seen_at: T,
            trust,
            ..Member::default()
        };
        (id, member)
    })
    .into();

    let conversations = [
        (
            10,
            ConversationKind::Channel,
            false,
            "general",
            "Everything else",
            Membership::Joined,
            0,
            0,
            "See you there",
        ),
        (
            11,
            ConversationKind::Channel,
            true,
            "announcements",
            "Server-readable",
            Membership::Joined,
            3,
            1,
            "@sam hi",
        ),
        (
            12,
            ConversationKind::Channel,
            true,
            "garden",
            "",
            Membership::NotJoined,
            0,
            0,
            "",
        ),
        (
            13,
            ConversationKind::Group,
            false,
            "Weekend",
            "",
            Membership::WaitingForKeys,
            0,
            0,
            "",
        ),
        (
            14,
            ConversationKind::Direct,
            false,
            "Ana",
            "",
            Membership::Joined,
            1,
            0,
            "Lunch?",
        ),
    ]
    .map(
        |(n, kind, server_readable, title, topic, membership, unread, mentions, last)| {
            Conversation {
                id: id(n),
                kind,
                server_readable,
                title: title.into(),
                topic: topic.into(),
                members: vec![me, ana, ben],
                membership,
                my_role: Role::Owner,
                unread,
                mentions,
                last_message: (!last.is_empty()).then(|| Preview {
                    sender: ana,
                    text: last.into(),
                    sent_at: T,
                }),
                ..Conversation::default()
            }
        },
    )
    .into();

    let photo = File {
        id: id(40),
        name: "potato.jpg".into(),
        mime: "image/jpeg".into(),
        size: 183_000,
        width: 1200,
        height: 800,
        ..File::default()
    };
    let archive = File {
        id: id(41),
        name: "seeds.zip".into(),
        mime: "application/zip".into(),
        size: 9_000_000,
        transfer: Transfer::Running(0.4),
        ..File::default()
    };
    let text = |text: &str, files| Body::Text {
        text: text.into(),
        files,
    };
    let messages = [
        (ana, Body::Note("Ana joined".into()), Delivery::Sent),
        (
            ana,
            text("**Harvest** is on Saturday. Bring a `basket`.", Vec::new()),
            Delivery::Sent,
        ),
        (
            me,
            text("Here is one from last year", vec![photo, archive]),
            Delivery::Read,
        ),
        (ben, Body::Deleted, Delivery::Sent),
        (
            ana,
            Body::Call {
                video: true,
                outcome: CallOutcome::Ended {
                    duration_ms: 754_000,
                },
                end: Default::default(),
            },
            Delivery::Sent,
        ),
        (
            ben,
            Body::Call {
                video: false,
                outcome: CallOutcome::Missed,
                end: Default::default(),
            },
            Delivery::Sent,
        ),
        (ben, Body::Unreadable, Delivery::Sent),
        (me, text("On my way", Vec::new()), Delivery::Sending),
        (
            me,
            text("This one did not go", Vec::new()),
            Delivery::Failed("The message is too large.".into()),
        ),
    ];
    let messages = (0u8..)
        .zip(messages)
        .map(|(i, (sender, body, delivery))| Message {
            key: id(100 + i),
            seq: if delivery == Delivery::Sending {
                0
            } else {
                u64::from(i) + 1
            },
            sender,
            sent_at: T - 600_000 + i64::from(i) * 60_000,
            body,
            reply_to: (i == 2).then_some(2),
            edited: i == 1,
            reactions: if i == 1 {
                vec![("🥔".into(), vec![me, ben])]
            } else {
                Vec::new()
            },
            delivery,
            ..Message::default()
        })
        .collect();

    let home = Account {
        id: AccountId([1; 16]),
        org_name: "Potato Farm".into(),
        org_slug: "farm".into(),
        address: "https://farm.example.com".into(),
        connection: Connection::Online,
        me,
        members,
        conversations,
        timelines: [(
            id(10),
            Arc::new(Timeline {
                messages,
                older: Older::Available,
            }),
        )]
        .into(),
        devices: vec![Device {
            id: vec![7; 32],
            name: "Sam's laptop".into(),
            created_at: T,
            last_seen_at: T,
            current: true,
            pending: false,
            recovery: false,
        }],
        invites: vec![Invite {
            id: id(50),
            created_by: "sam".into(),
            expires_at: T + 7 * 86_400_000,
            uses_left: 1,
            role: Role::Member,
        }],
        ..Account::default()
    };
    let away = Account {
        id: AccountId([2; 16]),
        org_name: "Book Club".into(),
        org_slug: "books".into(),
        address: "https://books.example.org".into(),
        connection: Connection::Offline,
        me,
        ..Account::default()
    };

    AppState {
        route: Route::Org {
            account: home.id,
            page: OrgPage::Conversation(id(10)),
        },
        accounts: vec![Arc::new(home), Arc::new(away)],
        notices: vec![Notice {
            id: 1,
            text: "Could not reach Book Club.".into(),
            problem: true,
        }],
        notices_made: 1,
        settings: LocalSettings {
            read_receipts: true,
            device_name: "Sam's laptop".into(),
            ..LocalSettings::default()
        },
        ..AppState::default()
    }
}
