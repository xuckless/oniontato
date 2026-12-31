//! Conversations and messages between real clients and a real server.

mod common;

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use common::{
    PATIENCE, Person, Seat, Server,
    meddler::{Proxy, Verdict, events},
    said,
};
use oniontato_client_core::{
    Id,
    action::OrgAction,
    state::{Account, AsideKind, Body, Connection, Delivery, Membership, Message, OrgPage, Role},
};
use oniontato_policy::{DAY_MS, HOUR_MS, MINUTE_MS, Value, keys};
use oniontato_protocol::{ErrorCode, Event, event, server_frame};
use oniontato_server::{
    Session, jobs,
    limits::{Rates, per_hour, per_minute},
};

fn on(key: &'static str) -> (&'static str, Value) {
    (key, Value::Flag(true))
}

fn off(key: &'static str) -> (&'static str, Value) {
    (key, Value::Flag(false))
}

fn number(key: &'static str, number: i64) -> (&'static str, Value) {
    (key, Value::Number(number))
}

fn choice(key: &'static str, value: &str) -> (&'static str, Value) {
    (key, Value::Text(value.into()))
}

/// A signed-in member as the server knows them, to ask what their app would not.
async fn session_of(server: &Server, user: Id, role: oniontato_protocol::Role) -> Session {
    let of = move |c: &rusqlite::Connection| {
        let row = c.query_row(
            "SELECT d.id, u.org_id, u.username FROM devices d JOIN users u ON u.id = d.user_id WHERE u.id = ?1",
            [user.0],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        Ok(row)
    };
    let (device, org, username) = server.app.db.read(of).await.unwrap();
    Session {
        org,
        user: user.0,
        device,
        role,
        grants: Vec::new(),
        username,
        token_hash: [0; 32],
    }
}

/// Waits until nobody owes the org's own channel a commit, so that the next commit a test sees is its own.
async fn settled(seats: &[&Seat]) {
    for seat in seats {
        seat.sees("the keys to the org's channel", |a| {
            let general = a.conversations.iter().find(|c| c.title == "general")?;
            (general.membership == Membership::Joined).then_some(())
        })
        .await;
    }
}

/// One number from the server's database.
async fn stored(server: &Server, sql: &'static str) -> i64 {
    let count = move |c: &rusqlite::Connection| Ok(c.query_row(sql, [], |row| row.get(0))?);
    server.app.db.read(count).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_late_joiner_reads_what_came_before_only_where_the_server_can() {
    let server = Server::start().await;
    let [ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    let secret = ann.makes("secret", Some(false), &["ben"]).await;
    let open = ann.makes("open", Some(true), &["ben"]).await;
    ben.enters(secret).await;
    ben.enters(open).await;
    for channel in [secret, open] {
        ann.says(channel, "before").await;
        let gone = ann.says(channel, "a potato slipped out").await;
        let changed = ann.says(channel, "onoin").await;
        ben.reads(channel, "onoin").await;
        ann.act(OrgAction::Delete {
            conversation: channel,
            message: gone.key,
        });
        ann.act(OrgAction::Edit {
            conversation: channel,
            message: changed.key,
            text: "onion".into(),
        });
        let onion = ben.reads(channel, "onion").await;
        ben.act(OrgAction::React {
            conversation: channel,
            message: onion.key,
            emoji: "+".into(),
        });
        ann.finds(channel, "the reaction", |m| !m.reactions.is_empty())
            .await;
    }
    assert_eq!(
        stored(
            &server,
            "SELECT count(*) FROM history WHERE text LIKE '%potato%' OR text LIKE '%onoin%'"
        )
        .await,
        0
    );
    assert_eq!(stored(&server, "SELECT count(*) FROM history").await, 2);

    let cat = Seat::new("cat", server.invite("home").await).await;
    for channel in [secret, open] {
        cat.sees("the channel", |a| {
            a.conversations.iter().find(|c| c.id == channel).map(drop)
        })
        .await;
        cat.act(OrgAction::JoinChannel(channel));
        cat.enters(channel).await;
        ann.sees("cat", |a| {
            let c = a.conversations.iter().find(|c| c.id == channel)?;
            (c.members.len() == 3).then_some(())
        })
        .await;
        ann.says(channel, "after").await;
        cat.reads(channel, "after").await;
        cat.act(OrgAction::LoadOlder(channel));
    }
    cat.reads(open, "before").await;
    let onion = cat
        .finds(open, "the edited message and its reaction", |m| {
            said(m) == Some("onion") && !m.reactions.is_empty()
        })
        .await;
    assert!(onion.edited);
    assert_eq!(
        onion.reactions,
        [("+".to_owned(), vec![cat.id("ben").await])]
    );
    assert_eq!(
        cat.timeline(open),
        ["before", "onion", "after"].map(|t| Some(t.to_owned()))
    );
    assert!(
        !cat.timeline(secret)
            .iter()
            .flatten()
            .any(|text| text != "after")
    );

    // Search asks the server too, and what it finds can be shown.
    let dan = Seat::new("dan", server.invite("home").await).await;
    dan.sees("the channel", |a| {
        a.conversations.iter().find(|c| c.id == open).map(drop)
    })
    .await;
    dan.act(OrgAction::JoinChannel(open));
    dan.enters(open).await;
    dan.act(OrgAction::Search("ONION".into()));
    let found = dan
        .sees("a match on the server", |a| {
            a.search.on_server.first().cloned()
        })
        .await;
    assert_eq!(
        (found.conversation, found.text.as_str(), found.sender),
        (open, "onion", dan.id("ann").await)
    );
    dan.act(OrgAction::ShowMessage {
        conversation: open,
        seq: found.seq,
    });
    dan.reads(open, "onion").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn editing_deleting_reacting_replying_and_receipts() {
    let server = Server::start().await;
    let [ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    let direct = ann.direct("ben").await;
    let open = ann.makes("open", Some(true), &["ben"]).await;
    for chat in [direct, open] {
        ben.enters(chat).await;
        let first = ann.says(chat, "one").await;
        let theirs = ben.reads(chat, "one").await;
        assert_eq!((first.delivery, first.seq), (Delivery::Sent, theirs.seq));

        ben.act(OrgAction::Send {
            conversation: chat,
            text: "two".into(),
            reply_to: Some(theirs.seq),
            files: vec![],
        });
        assert_eq!(ann.reads(chat, "two").await.reply_to, Some(first.seq));

        // Reading tells the author, once everyone has read it.
        ben.act(OrgAction::MarkRead(chat));
        ann.finds(chat, "the receipt", |m| {
            m.key == first.key && m.delivery == Delivery::Read
        })
        .await;
        ben.sees("nothing unread", |a| {
            (a.conversations.iter().find(|c| c.id == chat)?.unread == 0).then_some(())
        })
        .await;

        for reacted in [true, false] {
            ben.act(OrgAction::React {
                conversation: chat,
                message: theirs.key,
                emoji: "+".into(),
            });
            ann.finds(chat, "the reaction", |m| {
                m.key == first.key && m.reactions.is_empty() != reacted
            })
            .await;
        }
        ann.act(OrgAction::Edit {
            conversation: chat,
            message: first.key,
            text: "uno".into(),
        });
        assert!(ben.reads(chat, "uno").await.edited);

        // Only one's own.
        ben.act(OrgAction::Edit {
            conversation: chat,
            message: theirs.key,
            text: "mine".into(),
        });
        ben.told("You can only change your own messages.").await;
        ben.act(OrgAction::Delete {
            conversation: chat,
            message: theirs.key,
        });
        ben.told("You can only change your own messages.").await;
        ben.reads(chat, "uno").await;

        ann.act(OrgAction::Delete {
            conversation: chat,
            message: first.key,
        });
        ben.finds(chat, "the deletion", |m| {
            m.key == theirs.key && m.body == Body::Deleted
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_receipt_covers_more_than_one_page() {
    let server = Server::start().await;
    let [ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    ann.set(&[number(keys::MESSAGES_PER_MINUTE, 600)]).await;
    let direct = ann.direct("ben").await;
    ben.enters(direct).await;
    let first = ann.says(direct, "0").await;
    // More than a page of 200, waiting for each batch to arrive rather than for all of them at once.
    for batch in (1..=220).collect::<Vec<u32>>().chunks(20) {
        for i in batch {
            ann.person.say(ann.account, direct, &i.to_string());
        }
        ben.reads(direct, &batch[batch.len() - 1].to_string()).await;
    }
    ben.act(OrgAction::MarkRead(direct));
    ann.finds(direct, "the first message read", |m| {
        m.key == first.key && m.delivery == Delivery::Read
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn moderators_remove_messages_everywhere() {
    let server = Server::start().await;
    let [ann, ben, cat] = Seat::org(&server, ["ann", "ben", "cat"]).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    for (name, readable) in [("secret", false), ("open", true)] {
        let channel = ann.makes(name, Some(readable), &["ben", "cat"]).await;
        ben.enters(channel).await;
        cat.enters(channel).await;
        cat.says(channel, "rude").await;
        let seen = ben.reads(channel, "rude").await;
        ben.act(OrgAction::Remove {
            conversation: channel,
            message: seen.key,
        });
        ben.told("Your role does not allow this.").await;
        let seen = ann.reads(channel, "rude").await;
        ann.act(OrgAction::Remove {
            conversation: channel,
            message: seen.key,
        });
        for who in [&ann, &ben, &cat] {
            who.sees("the message to go", |a| {
                let messages = &a.timelines.get(&channel)?.messages;
                messages
                    .iter()
                    .all(|m| said(m) != Some("rude"))
                    .then_some(())
            })
            .await;
        }
    }
    assert_eq!(stored(&server, "SELECT count(*) FROM history").await, 0);
    ann.set(&[off(keys::MESSAGES_MODERATOR_REMOVAL)]).await;
    let open = ann.named("open").await;
    let message = ann.says(open, "stays").await;
    ann.act(OrgAction::Remove {
        conversation: open,
        message: message.key,
    });
    ann.told("This is turned off in this org.").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_left_cannot_open_what_follows() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let (for_ben, for_cat) = (Proxy::start(&server).await, Proxy::start(&server).await);
    let ann = Seat::new("ann", owner).await;
    let ben = Seat::new("ben", for_ben.through(&server.invite("home").await)).await;
    let cat = Seat::new("cat", for_cat.through(&server.invite("home").await)).await;
    let group = ann.makes("trio", None, &["ben", "cat"]).await;
    ben.enters(group).await;
    cat.enters(group).await;
    ann.says(group, "for everyone").await;
    ben.reads(group, "for everyone").await;

    // Ben's client is never told that it is out, and is handed what Cat gets.
    for_ben.filter(|frame| {
        let told = events(frame)
            .iter()
            .any(|e| matches!(e.body, Some(event::Body::LeftConversation(_))));
        if told { Verdict::Drop } else { Verdict::Pass }
    });
    let taken: Arc<Mutex<Vec<Event>>> = Arc::default();
    let copy = taken.clone();
    for_cat.filter(move |frame| {
        copy.lock().unwrap().extend(
            events(frame)
                .iter()
                .filter(|e| matches!(e.body, Some(event::Body::MlsMessage(_))))
                .cloned(),
        );
        Verdict::Pass
    });
    ann.act(OrgAction::ChangeMembers {
        conversation: group,
        add: vec![],
        remove: vec![ann.id("ben").await],
    });
    ann.sees("ben gone", |a| {
        (a.conversations
            .iter()
            .find(|c| c.id == group)?
            .members
            .len()
            == 2)
            .then_some(())
    })
    .await;
    ann.says(group, "not for ben").await;
    cat.reads(group, "not for ben").await;
    let mut stolen = taken.lock().unwrap().pop().unwrap();
    stolen.event_id = 1 << 40;
    for_ben.inject(stolen);
    ben.finds(group, "something he can't open", |m| {
        m.body == Body::Unreadable
    })
    .await;
    assert_eq!(ben.timeline(group), [Some("for everyone".to_owned()), None]);

    // Kicked from the org: signed out for good.
    ann.act(OrgAction::Kick(ann.id("cat").await));
    cat.sees("the end", |a| {
        matches!(a.connection, Connection::Refused { .. }).then_some(())
    })
    .await;
    ann.sees("cat gone", |a| {
        (a.conversations
            .iter()
            .find(|c| c.id == group)?
            .members
            .len()
            == 1)
            .then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_and_deleting() {
    let server = Server::start().await;
    let [ann, ben, cat] = Seat::org(&server, ["ann", "ben", "cat"]).await;
    let gone = |seat: &Seat, id: Id| {
        let state = seat.person.client.state();
        common::in_account(&state, seat.account)
            .unwrap()
            .conversations
            .iter()
            .all(|c| c.id != id)
    };
    let channel = ann.makes("garden", Some(false), &["ben", "cat"]).await;
    for who in [&ben, &cat] {
        who.enters(channel).await;
    }
    ben.act(OrgAction::DeleteConversation(channel));
    ben.told("You may not do this in this conversation.").await;
    // A public channel can be joined again, with new keys.
    ben.act(OrgAction::Leave(channel));
    ann.sees("ben gone", |a| {
        (a.conversations
            .iter()
            .find(|c| c.id == channel)?
            .members
            .len()
            == 2)
            .then_some(())
    })
    .await;
    ann.says(channel, "while ben is out").await;
    ben.sees("no channel", |a| {
        a.conversations
            .iter()
            .all(|c| c.id != channel)
            .then_some(())
    })
    .await;
    ben.act(OrgAction::JoinChannel(channel));
    ben.enters(channel).await;
    ben.says(channel, "back").await;
    for who in [&ann, &cat] {
        who.reads(channel, "back").await;
    }
    assert!(
        !ben.timeline(channel)
            .contains(&Some("while ben is out".into()))
    );
    // Everybody leaves; whoever comes next starts anew.
    for who in [&ann, &ben, &cat] {
        who.act(OrgAction::Leave(channel));
        who.sees("no channel", |a| {
            a.conversations
                .iter()
                .all(|c| c.id != channel)
                .then_some(())
        })
        .await;
    }
    cat.act(OrgAction::JoinChannel(channel));
    cat.enters(channel).await;
    assert_eq!(cat.says(channel, "alone").await.delivery, Delivery::Sent);

    let group = ann.makes("trio", None, &["ben", "cat"]).await;
    ben.enters(group).await;
    ann.act(OrgAction::DeleteConversation(group));
    ben.sees("no group", |a| {
        a.conversations.iter().all(|c| c.id != group).then_some(())
    })
    .await;
    assert!(gone(&ben, group));
    assert_eq!(
        stored(&server, "SELECT count(*) FROM conversations WHERE kind = 2").await,
        0
    );
}

/// What an org's settings refuse, in the words people see.
#[tokio::test(flavor = "multi_thread")]
async fn settings_refuse_in_plain_words() {
    let server = Server::start().await;
    let [ann, ben, cat] = Seat::org(&server, ["ann", "ben", "cat"]).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    let group = ann.makes("trio", None, &["ben", "cat"]).await;
    let open = ann.makes("open", Some(true), &["ben", "cat"]).await;
    for who in [&ben, &cat] {
        who.enters(group).await;
        who.enters(open).await;
    }
    let ben_id = ann.id("ben").await;
    let create = |kind, name: &str, members: Vec<Id>, announcement| OrgAction::CreateConversation {
        kind,
        name: name.into(),
        topic: String::new(),
        private: false,
        announcement,
        server_readable: false,
        members,
    };
    use oniontato_client_core::state::ConversationKind::{Channel, Group};
    let refusals = vec![
        (
            off(keys::CHANNELS_ANNOUNCEMENTS_ALLOWED),
            create(Channel, "news", vec![], true),
            "This is turned off in this org.",
        ),
        (
            number(keys::CHANNELS_MAX_CHANNELS, 2),
            create(Channel, "more", vec![], false),
            "This org has as many channels as it allows.",
        ),
        (
            number(keys::CHANNELS_MAX_GROUPS, 1),
            create(Group, "more", vec![ben_id], false),
            "This org has as many group chats as it allows.",
        ),
        (
            number(keys::CHANNELS_MAX_GROUP_MEMBERS, 2),
            create(Group, "big", vec![ben_id, ann.id("cat").await], false),
            "This group chat would have too many people.",
        ),
        (
            choice(keys::CHANNELS_DIRECT_MESSAGES, "off"),
            OrgAction::OpenDirect(ben_id),
            "This org does not allow this direct message.",
        ),
    ];
    for (setting, action, words) in refusals {
        ann.set(std::slice::from_ref(&setting)).await;
        ann.act(action);
        ann.told(words).await;
        let default = oniontato_policy::find(setting.0).unwrap().default;
        ann.set(&[(setting.0, default.into())]).await;
    }
    ann.set(&[
        choice(keys::CHANNELS_WHO_MAY_CREATE, "admins"),
        choice(keys::CHANNELS_WHO_MAY_CREATE_GROUPS, "owner"),
    ])
    .await;
    for kind in [Channel, Group] {
        ben.act(create(kind, "mine", vec![], false));
        ben.told("Your role does not allow this in this org.").await;
    }

    // Asked of the app where the server can't see, and refused by the app before anything is sent.
    for chat in [group, open] {
        let theirs = ann.says(chat, "hello").await;
        let mine = ben.says(chat, "hi").await;
        let seen = ben.reads(chat, "hello").await;
        assert_eq!(theirs.seq, seen.seq);
        let send = |text: &str, reply_to| OrgAction::Send {
            conversation: chat,
            text: text.into(),
            reply_to,
            files: vec![],
        };
        let edit = || OrgAction::Edit {
            conversation: chat,
            message: mine.key,
            text: "ho".into(),
        };
        let delete = || OrgAction::Delete {
            conversation: chat,
            message: mine.key,
        };
        let refusals = vec![
            (
                off(keys::MESSAGES_EDITING),
                edit(),
                "Editing is turned off in this org.",
            ),
            (
                number(keys::MESSAGES_EDIT_WINDOW_MS, 1),
                edit(),
                "It is too late to edit this message.",
            ),
            (
                off(keys::MESSAGES_DELETING),
                delete(),
                "Deleting is turned off in this org.",
            ),
            (
                number(keys::MESSAGES_DELETE_WINDOW_MS, 1),
                delete(),
                "It is too late to delete this message.",
            ),
            (
                off(keys::MESSAGES_REACTIONS),
                OrgAction::React {
                    conversation: chat,
                    message: seen.key,
                    emoji: "+".into(),
                },
                "Reactions are turned off in this org.",
            ),
            (
                off(keys::MESSAGES_REPLIES),
                send("re", Some(seen.seq)),
                "Replies are turned off in this org.",
            ),
            (
                off(keys::MESSAGES_THREADS),
                OrgAction::SendInThread {
                    conversation: chat,
                    thread: seen.seq,
                    text: "aside".into(),
                },
                "Threads are turned off in this org.",
            ),
            (
                off(keys::MESSAGES_FORWARDING),
                OrgAction::Forward {
                    conversation: chat,
                    message: seen.key,
                    to: chat,
                },
                "Forwarding is turned off in this org.",
            ),
            (
                number(keys::MESSAGES_MAX_BYTES, 1024),
                send(&"x".repeat(1025), None),
                "This message is too large.",
            ),
            (
                number(keys::MODERATION_NEW_MEMBER_LIMITS_HOURS, 1),
                send("see https://a.example", None),
                "New members can't post links yet.",
            ),
        ];
        for (setting, action, words) in refusals {
            ann.set(std::slice::from_ref(&setting)).await;
            ben.has(std::slice::from_ref(&setting)).await;
            ben.act(action);
            ben.told(words).await;
            let default = [(
                setting.0,
                oniontato_policy::find(setting.0).unwrap().default.into(),
            )];
            ann.set(&default).await;
            ben.has(&default).await;
        }
        ben.reads(chat, "hi").await;
    }

    // Only where the server can read.
    ann.set(&[choice(keys::MESSAGES_BLOCKED_WORDS, "turnip")])
        .await;
    ben.has(&[choice(keys::MESSAGES_BLOCKED_WORDS, "turnip")])
        .await;
    ben.act(OrgAction::Send {
        conversation: open,
        text: "a Turnip!".into(),
        reply_to: None,
        files: vec![],
    });
    ben.told("This message has a word that this org blocks.")
        .await;
    assert_eq!(ben.says(group, "a turnip").await.delivery, Delivery::Sent);

    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("recipe.txt");
    std::fs::write(&file, "boil, then mash").unwrap();
    let limit = [number(keys::MODERATION_NEW_MEMBER_LIMITS_HOURS, 1)];
    ann.set(&limit).await;
    ben.has(&limit).await;
    for chat in [group, open] {
        ben.act(OrgAction::Send {
            conversation: chat,
            text: "a file".into(),
            reply_to: None,
            files: vec![file.clone()],
        });
        ben.told("New members can't post files yet.").await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_does_not_trust_the_app() {
    let server = Server::start().await;
    let [ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    let open = ann.makes("open", Some(true), &["ben"]).await;
    let secret = ann.makes("secret", Some(false), &["ben"]).await;
    let direct = ann.direct("ben").await;
    let theirs = ann.says(open, "original").await;

    // A signed-in socket of Ben's own making.
    let app = &server.app;
    let session = session_of(
        &server,
        ben.id("ben").await,
        oniontato_protocol::Role::Member,
    )
    .await;
    use oniontato_protocol::{
        Content, Delete, Edit, SendMessage, Text, content, prost::Message as _,
    };
    let say = |conversation: Id, body: content::Body, disappear_after_ms| {
        let content = Content {
            body: Some(body),
            disappear_after_ms,
            ..Default::default()
        }
        .encode_to_vec();
        let id = rand16();
        let (plaintext, ciphertext, epoch) = match conversation == open {
            true => (content.into(), Default::default(), 0),
            false => (Default::default(), content.into(), 1),
        };
        SendMessage {
            conversation_id: conversation.0.to_vec().into(),
            client_id: id.to_vec().into(),
            plaintext,
            ciphertext,
            epoch,
        }
    };
    let text = |text: &str| {
        content::Body::Text(Text {
            text: text.into(),
            ..Default::default()
        })
    };
    let seq = theirs.seq;
    let rows = vec![
        (
            "another's message edited",
            None,
            say(
                open,
                content::Body::Edit(Edit {
                    seq,
                    text: "forged".into(),
                }),
                0,
            ),
            "You can only change your own messages.",
        ),
        (
            "another's message deleted",
            None,
            say(open, content::Body::Delete(Delete { seq }), 0),
            "You can only change your own messages.",
        ),
        (
            "a message that isn't there",
            None,
            say(open, content::Body::Delete(Delete { seq: 999 }), 0),
            "The server doesn't have that message any more.",
        ),
        (
            "nothing",
            None,
            SendMessage {
                plaintext: vec![0x7a, 0].into(),
                ..say(open, text(""), 0)
            },
            "The message is empty.",
        ),
        (
            "a blocked word",
            Some(choice(keys::MESSAGES_BLOCKED_WORDS, "turnip")),
            say(open, text("turnip"), 0),
            "This message has a word that this org blocks.",
        ),
        (
            "a new member's link",
            Some(number(keys::MODERATION_NEW_MEMBER_LIMITS_HOURS, 1)),
            say(open, text("www.a.example"), 0),
            "New members can't post links yet.",
        ),
        (
            "no timer",
            Some(choice(keys::MESSAGES_DISAPPEARING, "forced")),
            say(open, text("x"), 0),
            "This org doesn't allow that disappearing timer.",
        ),
        (
            "too large",
            Some(number(keys::MESSAGES_MAX_BYTES, 1024)),
            say(open, text(&"x".repeat(1025)), 0),
            "This message is too large.",
        ),
        (
            "a direct message",
            Some(choice(keys::CHANNELS_DIRECT_MESSAGES, "off")),
            say(direct, text("x"), 0),
            "This org does not allow this direct message.",
        ),
    ];
    for (name, setting, message, words) in rows {
        if let Some(setting) = &setting {
            ann.set(std::slice::from_ref(setting)).await;
        }
        let refused = oniontato_server::delivery::send_message(app, &session, message)
            .await
            .unwrap_err();
        assert_eq!(refused.to_string(), words, "{name}");
        if let Some((key, _)) = setting {
            ann.set(&[(key, oniontato_policy::find(key).unwrap().default.into())])
                .await;
        }
    }
    assert_eq!(
        stored(
            &server,
            "SELECT count(*) FROM history WHERE text = 'original'"
        )
        .await,
        1
    );
    assert_eq!(stored(&server, "SELECT count(*) FROM history").await, 1);

    ann.set(&[number(keys::MODERATION_NEW_MEMBER_LIMITS_HOURS, 1)])
        .await;
    for channel in [open, secret] {
        let file = oniontato_protocol::CreateFile {
            conversation_id: channel.0.to_vec().into(),
            size: 10,
            chunks: 1,
        };
        let refused = oniontato_server::files::create_file(app, &session, file)
            .await
            .unwrap_err();
        assert_eq!(refused.to_string(), "New members can't post files yet.");
    }
    assert_eq!(stored(&server, "SELECT count(*) FROM files").await, 0);
    ann.set(&[number(keys::MODERATION_NEW_MEMBER_LIMITS_HOURS, 0)])
        .await;

    // Slow mode holds for everything a member sends where the server can't tell, and for what they say where it can.
    ann.set(&[number(keys::MESSAGES_SLOW_MODE_MS, HOUR_MS)])
        .await;
    for (channel, first) in [(open, "slowly"), (secret, "quietly")] {
        ben.enters(channel).await;
        assert_eq!(ben.says(channel, first).await.delivery, Delivery::Sent);
        let Delivery::Failed(why) = ben.says(channel, "too soon").await.delivery else {
            panic!("slow mode let it through");
        };
        assert!(
            why.starts_with("This channel is in slow mode. Wait "),
            "{why}"
        );
        // Moderators don't wait.
        for text in ["one", "two"] {
            assert_eq!(ann.says(channel, text).await.delivery, Delivery::Sent);
        }
    }
    server.app.advance_clock(HOUR_MS);
    assert_eq!(ben.says(open, "later").await.delivery, Delivery::Sent);
    let too_soon = ben
        .finds(open, "the refused message", |m| said(m) == Some("too soon"))
        .await;
    server.app.advance_clock(HOUR_MS);
    ben.act(OrgAction::Retry {
        conversation: open,
        message: too_soon.key,
    });
    ann.reads(open, "too soon").await;
}

fn rand16() -> [u8; 16] {
    oniontato_server::app::random().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn announcements_mentions_typing_presence_pins_threads_and_forwarding() {
    let server = Server::start().await;
    let [ann, ben, cat] = Seat::org(&server, ["ann", "ben", "cat"]).await;
    ann.set(&[
        on(keys::SECURITY_READABLE_CHANNELS),
        on(keys::MESSAGES_THREADS),
        number(keys::MESSAGES_PINS_PER_CHANNEL, 1),
    ])
    .await;
    ben.has(&[on(keys::MESSAGES_THREADS)]).await;
    for (name, readable) in [("secret", false), ("open", true)] {
        let channel = ann.makes(name, Some(readable), &["ben"]).await;
        ben.enters(channel).await;

        // Who may mention everyone.
        assert!(
            !ann.says(channel, "@everyone hello").await.mentions_me
                || name == "open"
                || name == "secret"
        );
        assert!(ben.reads(channel, "@everyone hello").await.mentions_me);
        ben.says(channel, "@everyone too").await;
        assert!(!ann.reads(channel, "@everyone too").await.mentions_me);
        ben.says(channel, "@ann you").await;
        assert!(ann.reads(channel, "@ann you").await.mentions_me);

        // Pins: moderators, up to the limit.
        let first = ann.reads(channel, "@everyone hello").await;
        let second = ann.reads(channel, "@ann you").await;
        let pin = |message, pinned| OrgAction::Pin {
            conversation: channel,
            message,
            pinned,
        };
        ann.act(pin(first.key, true));
        ann.sees("the pin", |a| {
            (a.conversations.iter().find(|c| c.id == channel)?.pinned == [first.seq]).then_some(())
        })
        .await;
        ann.act(pin(second.key, true));
        ann.told("This conversation has as many pins as the org allows.")
            .await;
        let seen = ben.reads(channel, "@everyone hello").await;
        ben.act(pin(seen.key, false));
        ben.told("You may not do this in this conversation.").await;
        ben.act(OrgAction::OpenAside {
            conversation: channel,
            kind: AsideKind::Pins,
        });
        let pins = |what: &'static str, texts: Vec<&'static str>| {
            let ben = &ben;
            async move {
                ben.sees(what, |a| {
                    let aside = a
                        .aside
                        .as_ref()
                        .filter(|x| x.conversation == channel && x.kind == AsideKind::Pins)?;
                    aside
                        .messages
                        .iter()
                        .filter_map(said)
                        .eq(texts.iter().copied())
                        .then_some(())
                })
                .await;
            }
        };
        pins("the pins", vec!["@everyone hello"]).await;
        ann.act(pin(first.key, false));
        pins("no pins", vec![]).await;

        // Threads.
        ben.act(OrgAction::OpenAside {
            conversation: channel,
            kind: AsideKind::Thread(seen.seq),
        });
        ann.act(OrgAction::SendInThread {
            conversation: channel,
            thread: first.seq,
            text: "under it".into(),
        });
        ben.sees("the thread", |a| {
            let aside = a
                .aside
                .as_ref()
                .filter(|x| x.conversation == channel && x.kind == AsideKind::Thread(seen.seq))?;
            aside
                .messages
                .iter()
                .filter_map(said)
                .eq(["@everyone hello", "under it"])
                .then_some(())
        })
        .await;
        ben.act(OrgAction::CloseAside);
        ben.sees("nothing beside", |a| a.aside.is_none().then_some(()))
            .await;

        // Forwarding.
        let direct = ben.direct("cat").await;
        ben.act(OrgAction::Forward {
            conversation: channel,
            message: seen.key,
            to: direct,
        });
        cat.enters(direct).await;
        assert!(cat.reads(direct, "@everyone hello").await.forwarded);

        // Announcements.
        let update = |announcement| OrgAction::UpdateConversation {
            conversation: channel,
            name: None,
            topic: None,
            announcement: Some(announcement),
            disappear_after_ms: None,
        };
        ann.act(update(true));
        ben.sees("announcements", |a| {
            a.conversations
                .iter()
                .find(|c| c.id == channel)?
                .announcement
                .then_some(())
        })
        .await;
        ben.act(OrgAction::Send {
            conversation: channel,
            text: "me too".into(),
            reply_to: None,
            files: vec![],
        });
        ben.told("Only moderators may post here.").await;
        let news = ann.says(channel, "news").await;
        ben.reads(channel, "news").await;
        ben.act(OrgAction::MarkRead(channel));
        if readable {
            ann.finds(channel, "the receipt", |m| {
                m.key == news.key && m.delivery == Delivery::Read
            })
            .await;
        }
        assert!(ben.person.client.state().notices.is_empty());
    }

    // Typing and presence, on and off.
    let open = ann.named("open").await;
    let typing = |a: &oniontato_client_core::state::Account| {
        a.conversations
            .iter()
            .find(|c| c.id == open)
            .is_some_and(|c| !c.typing.is_empty())
    };
    ben.act(OrgAction::SetDraft {
        conversation: open,
        text: "hm".into(),
    });
    ann.sees("typing", |a| typing(a).then_some(())).await;
    let ben_id = ann.id("ben").await;
    ann.sees("ben online", |a| {
        a.members.get(&ben_id)?.online.then_some(())
    })
    .await;
    ann.set(&[
        off(keys::MESSAGES_PRESENCE),
        off(keys::MESSAGES_TYPING_INDICATORS),
    ])
    .await;
    for who in [&ann, &ben] {
        who.sees("nobody online", |a| {
            a.members
                .values()
                .all(|m| !m.online && m.last_seen_at == 0)
                .then_some(())
        })
        .await;
    }
    let typed = Arc::new(Mutex::new(false));
    let proxy = Proxy::start(&server).await;
    let dan = Seat::new("dan", proxy.through(&server.invite("home").await)).await;
    let heard = typed.clone();
    proxy.filter(move |frame| {
        *heard.lock().unwrap() |= matches!(frame.body, Some(server_frame::Body::Typing(_)));
        Verdict::Pass
    });
    dan.sees("the channel", |a| {
        a.conversations.iter().find(|c| c.id == open).map(drop)
    })
    .await;
    dan.act(OrgAction::JoinChannel(open));
    dan.enters(open).await;
    cat.act(OrgAction::JoinChannel(open));
    // Past the app, which doesn't send it any more.
    let session = {
        let dan_id = ann.id("cat").await.0;
        server
            .app
            .db
            .read(move |c| {
                Ok(oniontato_server::Session {
                    org: c.query_row("SELECT id FROM orgs", [], |row| row.get(0))?,
                    user: dan_id,
                    device: c.query_row(
                        "SELECT id FROM devices WHERE user_id = ?1",
                        [dan_id],
                        |row| row.get(0),
                    )?,
                    role: oniontato_protocol::Role::Member,
                    grants: Vec::new(),
                    username: "cat".into(),
                    token_hash: [0; 32],
                })
            })
            .await
            .unwrap()
    };
    let typing = oniontato_protocol::Typing {
        conversation_id: open.0.to_vec().into(),
        user_id: Default::default(),
    };
    oniontato_server::delivery::typing(&server.app, &session, typing)
        .await
        .unwrap();
    ann.says(open, "after").await;
    dan.reads(open, "after").await;
    assert!(!*typed.lock().unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_reach_those_the_org_chose() {
    let server = Server::start().await;
    let [ann, ben, cat] = Seat::org(&server, ["ann", "ben", "cat"]).await;
    ann.act(OrgAction::SetRole {
        member: ann.id("ben").await,
        role: Role::Moderator,
    });
    ben.sees("the new role", |a| {
        (a.members.get(&a.me)?.role == Role::Moderator).then_some(())
    })
    .await;
    let group = ann.makes("trio", None, &["ben", "cat"]).await;
    cat.enters(group).await;
    ann.says(group, "awful").await;
    let seen = cat.reads(group, "awful").await;
    let report = |reason: &str, include_text| OrgAction::Report {
        conversation: group,
        message: seen.key,
        reason: reason.into(),
        include_text,
    };
    let rows = [
        ("agreed", true, true, "awful"),
        ("did not agree", true, false, ""),
        ("org says no", false, true, ""),
    ];
    for (reason, allowed, agrees, text) in rows {
        let setting = [(
            keys::MODERATION_REPORT_INCLUDES_MESSAGE,
            Value::Flag(allowed),
        )];
        ann.set(&setting).await;
        cat.has(&setting).await;
        cat.act(report(reason, agrees));
        for who in [&ann, &ben] {
            let got = who
                .sees("the report", |a| {
                    a.reports.iter().find(|r| r.reason == reason).cloned()
                })
                .await;
            assert_eq!(
                (
                    got.text.as_str(),
                    got.conversation,
                    got.seq,
                    got.author,
                    got.reporter
                ),
                (
                    text,
                    group,
                    seen.seq,
                    ann.id("ann").await,
                    ann.id("cat").await
                ),
                "{reason}"
            );
        }
    }
    cat.act(OrgAction::LoadReports);
    cat.told("Your role does not allow this.").await;
    let first = ben
        .sees("a report", |a| a.reports.first().map(|r| r.id))
        .await;
    ben.act(OrgAction::CloseReport(first));
    ben.sees("it closed", |a| (a.reports.len() == 2).then_some(()))
        .await;
    ann.act(OrgAction::LoadReports);
    ann.sees("it closed", |a| (a.reports.len() == 2).then_some(()))
        .await;
    // Owners only.
    ann.set(&[choice(keys::MODERATION_REPORTS_TO, "owner")])
        .await;
    ben.act(OrgAction::LoadReports);
    ben.told("Your role does not allow this.").await;
    cat.act(report("for the owner", false));
    ann.sees("the owner's report", |a| {
        a.reports
            .iter()
            .any(|r| r.reason == "for the owner")
            .then_some(())
    })
    .await;
    // Whatever was pushed to Ben came before this.
    ann.says(group, "since").await;
    ben.enters(group).await;
    ben.reads(group, "since").await;
    let told = |a: &Account| Some(a.reports.iter().any(|r| r.reason == "for the owner"));
    assert!(!ben.sees("the reports", told).await);
    ann.set(&[number(keys::RETENTION_AUDIT_LOG_DAYS, 1)]).await;
    server.app.advance_clock(2 * DAY_MS);
    jobs::once(&server.app).await.unwrap();
    assert_eq!(stored(&server, "SELECT count(*) FROM reports").await, 0);
}
/// Every text once and in the same order, for everyone.
async fn all_agree(seats: &[&Seat], conversation: Id, texts: usize) {
    let mut first = None;
    for seat in seats {
        seat.sees("every message", |a| {
            let messages = &a.timelines.get(&conversation)?.messages;
            let sent = messages.iter().filter(|m| !matches!(m.body, Body::Note(_)));
            (sent.clone().count() >= texts && sent.clone().all(|m| m.seq > 0)).then_some(())
        })
        .await;
        let timeline = seat.timeline(conversation);
        let unique: std::collections::BTreeSet<_> = timeline.iter().flatten().collect();
        assert_eq!(
            (timeline.len(), unique.len()),
            (texts, texts),
            "{timeline:?}"
        );
        assert_eq!(first.get_or_insert_with(|| timeline.clone()), &timeline);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn everyone_talks_at_once() {
    let server = Server::start().await;
    let [ann, ben, cat, dan] = Seat::org(&server, ["ann", "ben", "cat", "dan"]).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    let everyone = [&ann, &ben, &cat, &dan];
    let secret = ann.makes("crowd", None, &["ben", "cat", "dan"]).await;
    let open = ann.makes("open", Some(true), &["ben", "cat", "dan"]).await;
    for chat in [secret, open] {
        for who in everyone {
            who.enters(chat).await;
        }
        for i in 0..10 {
            for who in everyone {
                who.person
                    .say(who.account, chat, &format!("{} {i}", who.person.name));
            }
        }
        all_agree(&everyone, chat, 40).await;
    }
}

/// Closing the app while the server answers nothing: the account's worker is stuck on the first thing asked of it, and
/// everything asked after that waits behind it.
/// The server has the message, its answer got lost, and history brings the message before the answer comes again.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_history_brings_first_is_still_one_message() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let proxy = Proxy::start(&server).await;
    let ann = Seat::new("ann", owner).await;
    let ben = Seat::new("ben", proxy.through(&server.invite("home").await)).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    let chat = ann.makes("open", Some(true), &["ben"]).await;
    ben.enters(chat).await;
    // Nothing said live arrives either: ann's reaction, getting here first, would be newer than ben's unnumbered
    // message, and then only the resend's answer numbers it.
    proxy.filter(|frame| match frame.body {
        Some(server_frame::Body::MessageAccepted(_) | server_frame::Body::Events(_)) => {
            Verdict::Drop
        }
        _ => Verdict::Pass,
    });
    ben.person.say(ben.account, chat, "once");
    let sent = ann.reads(chat, "once").await;
    ann.act(OrgAction::React {
        conversation: chat,
        message: sent.key,
        emoji: "+".into(),
    });
    ben.act(OrgAction::Reconnect);
    ben.sees("what history brought", |a| {
        let messages = &a.timelines.get(&chat)?.messages;
        messages.iter().any(|m| m.seq > 0).then_some(())
    })
    .await;
    proxy.filter(|_| Verdict::Pass);
    ben.act(OrgAction::Reconnect);
    let shown = ben
        .sees("it sent, with the reaction", |a| {
            let messages = &a.timelines.get(&chat)?.messages;
            let settled = messages
                .iter()
                .all(|m| m.seq > 0 && m.delivery != Delivery::Sending && !m.reactions.is_empty());
            settled.then_some(messages.len())
        })
        .await;
    assert_eq!(shown, 1);
    assert_eq!(ben.timeline(chat), [Some("once".to_owned())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_accepted_survives_closing_the_app() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let proxy = Proxy::start(&server).await;
    let ann = Seat::new("ann", owner).await;
    let mut ben = Seat::new("ben", proxy.through(&server.invite("home").await)).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("recipe.txt");
    std::fs::write(&file, "boil, then mash").unwrap();

    for (name, readable) in [("secret", None), ("open", Some(true))] {
        let chat = ann.makes(name, readable, &["ben"]).await;
        ben.enters(chat).await;
        let kept = ben.says(chat, "to delete").await;
        let changed = ben.says(chat, "to edit").await;
        ann.reads(chat, "to edit").await;

        proxy.filter(|_| Verdict::Drop);
        ben.person.say(ben.account, chat, "1");
        let send = |text: &str, files| OrgAction::Send {
            conversation: chat,
            text: text.into(),
            reply_to: None,
            files,
        };
        ben.act(OrgAction::Edit {
            conversation: chat,
            message: changed.key,
            text: "edited".into(),
        });
        ben.act(OrgAction::Delete {
            conversation: chat,
            message: kept.key,
        });
        ben.act(send("2", vec![]));
        ben.act(send("with a file", vec![file.clone()]));
        ben.act(OrgAction::SetDraft {
            conversation: chat,
            text: "half a thou".into(),
        });
        let quit = std::time::Instant::now();
        ben.person.stop();
        assert!(quit.elapsed() < std::time::Duration::from_secs(5), "{name}");

        proxy.filter(|_| Verdict::Pass);
        ben.person.start();
        for text in ["1", "edited", "2", "with a file"] {
            ann.reads(chat, text).await;
        }
        ben.enters(chat).await;
        ben.sees("everything sent", |a| {
            let messages = &a.timelines.get(&chat)?.messages;
            (messages.len() == 5 && messages.iter().all(|m| m.seq > 0)).then_some(())
        })
        .await;
        // Once each, and the deleted one gone for both.
        let timeline = [
            None,
            Some("edited"),
            Some("1"),
            Some("2"),
            Some("with a file"),
        ]
        .map(|text| text.map(str::to_owned));
        assert_eq!(ann.timeline(chat), timeline, "{name}");
        assert_eq!(ben.timeline(chat), timeline, "{name}");
        ben.sees("the draft", |a| {
            let c = a.conversations.iter().find(|c| c.id == chat)?;
            (c.draft == "half a thou").then_some(())
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn crashes_and_restarts_lose_and_repeat_nothing() {
    let mut server = Server::start().await;
    let [mut ann, mut ben, cat] = Seat::org(&server, ["ann", "ben", "cat"]).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    let secret = ann.makes("trio", None, &["ben", "cat"]).await;
    let open = ann.makes("open", Some(true), &["ben", "cat"]).await;
    let chats = [secret, open];
    for chat in chats {
        ben.enters(chat).await;
        cat.enters(chat).await;
        ann.says(chat, "0").await;
        ben.reads(chat, "0").await;
    }
    // While Ben's app is closed.
    ben.act(OrgAction::SetDraft {
        conversation: secret,
        text: "half a thou".into(),
    });
    ben.act(OrgAction::SetDraft {
        conversation: open,
        text: "sent, so no draft".into(),
    });
    ben.act(OrgAction::Send {
        conversation: open,
        text: "1".into(),
        reply_to: None,
        files: vec![],
    });
    ben.person.stop();
    for chat in chats {
        ann.says(chat, "2").await;
    }
    // The power fails in the middle of a flood, and people go on writing.
    for i in 3..13 {
        for chat in chats {
            ann.person.say(ann.account, chat, &i.to_string());
        }
    }
    server.crash();
    for chat in chats {
        cat.person.say(cat.account, chat, "13");
        ann.person.say(ann.account, chat, "14");
    }
    ann.finds(open, "a message that waits", |m| {
        m.delivery == Delivery::Sending
    })
    .await;
    ann.person.start();
    ben.person.start();
    server.restart().await;
    let (mut ann_ids, mut ben_ids) = (vec![], vec![]);
    for (who, seen) in [(&ann, &mut ann_ids), (&ben, &mut ben_ids)] {
        who.sees("a connection", |a| {
            (a.connection == Connection::Online).then_some(())
        })
        .await;
        for chat in chats {
            who.enters(chat).await;
            seen.push(chat);
        }
    }
    all_agree(&[&ann, &ben, &cat], secret, 14).await;
    all_agree(&[&ann, &ben, &cat], open, 15).await;
    let drafts = |a: &oniontato_client_core::state::Account| {
        chats.map(|chat| {
            a.conversations
                .iter()
                .find(|c| c.id == chat)
                .unwrap()
                .draft
                .clone()
        })
    };
    assert_eq!(
        ben.sees("the drafts", |a| Some(drafts(a))).await,
        ["half a thou", ""]
    );
    // Still in step.
    for chat in chats {
        ben.says(chat, "end").await;
        ann.reads(chat, "end").await;
    }
    assert_eq!(
        stored(
            &server,
            "SELECT count(*) FROM pragma_integrity_check WHERE integrity_check <> 'ok'"
        )
        .await,
        0
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_answer_changes_nothing() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let proxy = Proxy::start(&server).await;
    let ann = Seat::new("ann", proxy.through(&owner)).await;
    let mut ben = Seat::new("ben", server.invite("home").await).await;
    let cat = Seat::new("cat", server.invite("home").await).await;
    let group = ann.makes("trio", None, &["ben"]).await;
    ben.enters(group).await;
    ann.says(group, "first").await;
    settled(&[&ann, &ben, &cat]).await;
    // With Ben's app closed, only Ann can commit: Cat has no keys yet.
    ben.person.stop();

    // The commit that adds Cat wins, but Ann never hears so. Until she is back, Ben goes on without her: he says
    // something and changes the group once more.
    let away = Arc::new(Mutex::new(false));
    let cut = away.clone();
    proxy.filter(move |frame| {
        let mut away = cut.lock().unwrap();
        *away |= matches!(frame.body, Some(server_frame::Body::CommitAccepted(_)));
        if *away { Verdict::Cut } else { Verdict::Pass }
    });
    ann.act(OrgAction::ChangeMembers {
        conversation: group,
        add: vec![ann.id("cat").await],
        remove: vec![],
    });
    cat.enters(group).await;
    ben.person.start();
    ben.enters(group).await;
    ben.sees("cat", |a| {
        (a.conversations
            .iter()
            .find(|c| c.id == group)?
            .members
            .len()
            == 3)
            .then_some(())
    })
    .await;
    ben.says(group, "second").await;
    cat.reads(group, "second").await;
    cat.act(OrgAction::Leave(group));
    let waiting = || stored(&server, "SELECT epoch FROM conversations WHERE kind = 2");
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while waiting().await < 3 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("ben takes cat out of the group");
    assert!(*away.lock().unwrap());
    ben.says(group, "third").await;
    proxy.filter(|_| Verdict::Pass);
    ann.act(OrgAction::Reconnect);
    ann.reads(group, "third").await;

    // The same for a message: it is sent again, and arrives once.
    proxy.filter({
        let mut lost = false;
        move |frame| {
            let accepted = matches!(frame.body, Some(server_frame::Body::MessageAccepted(_)));
            if accepted && !std::mem::replace(&mut lost, true) {
                Verdict::Cut
            } else {
                Verdict::Pass
            }
        }
    });
    ann.says(group, "fourth").await;
    ben.reads(group, "fourth").await;
    all_agree(&[&ann, &ben], group, 4).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_signature_says_who_wrote_it_not_the_server() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let proxy = Proxy::start(&server).await;
    let ann = Seat::new("ann", owner).await;
    let ben = Seat::new("ben", proxy.through(&server.invite("home").await)).await;
    let cat = Seat::new("cat", server.invite("home").await).await;
    let group = ann.makes("trio", None, &["ben", "cat"]).await;
    ben.enters(group).await;
    let mine = ann.says(group, "from ann").await;
    ben.reads(group, "from ann").await;
    // The server says Ann wrote what Cat did: a message, and a deletion of Ann's.
    let liar = ann.id("ann").await;
    proxy.filter(move |frame| {
        for event in events(frame) {
            if matches!(event.body, Some(event::Body::MlsMessage(_))) {
                event.sender_user_id = liar.0.to_vec().into();
            }
        }
        Verdict::Pass
    });
    cat.enters(group).await;
    cat.says(group, "from cat").await;
    assert_eq!(
        ben.reads(group, "from cat").await.sender,
        ben.id("cat").await
    );
    assert_eq!(
        ben.reads(group, "from ann").await.key,
        ben.finds(group, "ann's", |m| m.seq == mine.seq).await.key
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn fifty_people_change_a_group_without_a_storm() {
    let server = Server::start_limited(Rates {
        register: per_hour(1000),
        hello: per_minute(1000),
        ..Rates::default()
    })
    .await;
    let owner = server.org("home").await;
    let proxy = Proxy::start(&server).await;
    // Every commit that lost the race to another device.
    let refused = Arc::new(AtomicUsize::new(0));
    let count = refused.clone();
    proxy.filter(move |frame| {
        if let Some(server_frame::Body::Error(error)) = &frame.body
            && matches!(error.code(), ErrorCode::StaleEpoch | ErrorCode::Conflict)
        {
            count.fetch_add(1, Ordering::Relaxed);
        }
        Verdict::Pass
    });
    let ann = Seat::new("ann", proxy.through(&owner)).await;
    ann.set(&[
        choice(keys::CHANNELS_DEFAULT_CHANNELS, ""),
        number(keys::CHANNELS_MAX_GROUP_MEMBERS, 100),
    ])
    .await;
    let mut crowd = Vec::new();
    for i in 0..50 {
        let name: &'static str = format!("person{i}").leak();
        let invite = proxy.through(&server.invite("home").await);
        crowd.push(Seat::new(name, invite).await);
    }
    // Nobody can be added before their key packages are up.
    let without =
        "SELECT count(*) FROM devices WHERE id NOT IN (SELECT device_id FROM key_packages)";
    tokio::time::timeout(PATIENCE, async {
        while stored(&server, without).await > 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("everyone's key packages arrive");
    let names: Vec<&str> = crowd[..49].iter().map(|seat| seat.person.name).collect();
    let group = ann.makes("crowd", None, &names).await;
    for seat in &crowd[..49] {
        seat.enters(group).await;
    }
    ann.says(group, "hello").await;
    let packages = "SELECT count(*) FROM key_packages WHERE device_id IN
        (SELECT d.id FROM devices d JOIN users u ON u.id = d.user_id WHERE u.username = 'person49')";
    let before = stored(&server, packages).await;
    let last = ann.id("person49").await;
    for (add, remove, members) in [
        (vec![last], vec![], 51),
        (vec![], vec![last], 50),
        (vec![last], vec![], 51),
    ] {
        ann.act(OrgAction::ChangeMembers {
            conversation: group,
            add,
            remove,
        });
        for seat in crowd[..49].iter().chain([&ann]) {
            seat.sees("the change", |a| {
                (a.conversations
                    .iter()
                    .find(|c| c.id == group)?
                    .members
                    .len()
                    == members)
                    .then_some(())
            })
            .await;
        }
    }
    crowd[49].enters(group).await;
    crowd[49].says(group, "made it").await;
    for seat in &crowd[..49] {
        seat.reads(group, "made it").await;
    }
    // Each change has one commit that counts. Were every device to send its own, about 200 would be refused; as each
    // waits a turn and the first one settles it, far fewer are: some 20 where there is room. Fifty people share
    // one processor here, which on a small one delays the news of the first: `.config/nextest.toml` runs this alone.
    let lost = refused.load(Ordering::Relaxed);
    eprintln!("commits that lost the race: {lost}");
    assert!(lost < 150, "a storm: {lost} commits lost the race");
    // One commit made the group and one each change. A package was spent for each time they were added, and at most one
    // more: claimed by a device that hadn't heard of the removal yet. Lost commits waste none.
    assert_eq!(
        stored(&server, "SELECT epoch FROM conversations WHERE kind = 2").await,
        4
    );
    let spent = before - stored(&server, packages).await;
    assert!((2..=3).contains(&spent), "{spent} packages spent");
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_disappear_as_the_org_says() {
    let server = Server::start().await;
    let [ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    let secret = ann.direct("ben").await;
    let open = ann.makes("open", Some(true), &["ben"]).await;
    let timer = |conversation, ms| OrgAction::UpdateConversation {
        conversation,
        name: None,
        topic: None,
        announcement: None,
        disappear_after_ms: Some(ms),
    };
    let modes = [
        ("off", HOUR_MS, false),
        ("off", 0, true),
        ("optional", HOUR_MS, true),
        ("optional", 1000, false),
        ("optional", 91 * DAY_MS, false),
        ("optional", 0, true),
        ("forced", 0, false),
        ("forced", 2 * HOUR_MS, true),
    ];
    for (mode, ms, allowed) in modes {
        ann.set(&[choice(keys::MESSAGES_DISAPPEARING, mode)]).await;
        ann.act(timer(open, ms));
        if allowed {
            ann.sees("the timer", |a| {
                (a.conversations
                    .iter()
                    .find(|c| c.id == open)?
                    .disappear_after_ms
                    == ms)
                    .then_some(())
            })
            .await;
        } else {
            ann.told("This org doesn't allow that disappearing timer.")
                .await;
        }
    }
    // Forced where nobody chose a timer: the org's default, which is now a second.
    let forced = [
        number(keys::MESSAGES_DISAPPEAR_MIN_MS, 1000),
        number(keys::MESSAGES_DISAPPEAR_DEFAULT_MS, 1000),
        number(keys::MESSAGES_DISAPPEAR_MAX_MS, 1000),
    ];
    ann.set(&forced).await;
    ben.has(&forced).await;
    for chat in [secret, open] {
        ben.enters(chat).await;
        ann.says(chat, "gone soon").await;
        let got = ben.reads(chat, "gone soon").await;
        // It waits until it is read.
        assert_eq!(got.disappears_at, None);
        ann.sees("it gone here", |a| {
            a.timelines.get(&chat)?.messages.is_empty().then_some(())
        })
        .await;
        assert_eq!(ben.timeline(chat), [Some("gone soon".to_owned())]);
        ben.act(OrgAction::MarkRead(chat));
        ben.sees("it gone there", |a| {
            a.timelines.get(&chat)?.messages.is_empty().then_some(())
        })
        .await;
    }
    // Not in what the server keeps either.
    server.app.advance_clock(MINUTE_MS);
    jobs::once(&server.app).await.unwrap();
    assert_eq!(stored(&server, "SELECT count(*) FROM history").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_offline_reaches_the_server_later() {
    let mut server = Server::start().await;
    let [ann, mut ben] = Seat::org(&server, ["ann", "ben"]).await;
    let devices = "SELECT count(*) FROM devices WHERE revoked_at IS NULL";
    let direct = ann.direct("ben").await;
    ben.enters(direct).await;
    server.crash();
    ben.sees("no connection", |a| {
        (a.connection != Connection::Online).then_some(())
    })
    .await;
    ben.act(OrgAction::SignOut);
    ben.person
        .until("no account", |s| s.accounts.is_empty().then_some(()))
        .await;
    // Also when the app was closed in between.
    ben.person.start();
    server.restart().await;
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while stored(&server, devices).await > 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the server signs the device out");
    assert!(ben.person.client.state().accounts.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_ran_out_is_renewed_and_nothing_is_lost() {
    let server = Server::start().await;
    let [ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    let direct = ann.direct("ben").await;
    ben.enters(direct).await;
    server.app.advance_clock(2 * DAY_MS);
    ann.says(direct, "still me").await;
    ben.reads(direct, "still me").await;
    assert_eq!(
        ann.finds(direct, "it", |_| true).await.delivery,
        Delivery::Sent
    );
}

/// The commits a device missed name people who have left since.
#[tokio::test(flavor = "multi_thread")]
async fn someone_behind_follows_past_those_who_came_and_went() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let proxy = Proxy::start(&server).await;
    let ann = Seat::new("ann", owner).await;
    let mut ben = Seat::new("ben", proxy.through(&server.invite("home").await)).await;
    let cat = Seat::new("cat", server.invite("home").await).await;
    ben.id("cat").await;
    // The server also says that the device that left was Ann's, with a cert that is not hers.
    let author = ben.id("ann").await;
    proxy.filter(move |frame| {
        if let Some(server_frame::Body::ConversationDevices(list)) = &mut frame.body
            && let Some(gone) = list.former.first().cloned()
            && let Some(hers) = list.devices.iter().find(|d| d.user_id[..] == author.0)
        {
            let forged = oniontato_protocol::conversation_devices::One {
                device: gone.device,
                ..hers.clone()
            };
            list.former.push(forged);
        }
        Verdict::Pass
    });
    let group = ann.makes("pair", None, &["ben"]).await;
    ben.enters(group).await;
    ann.says(group, "before").await;
    ben.reads(group, "before").await;
    ben.person.stop();
    let cat_id = ann.id("cat").await;
    for (add, remove) in [(vec![cat_id], vec![]), (vec![], vec![cat_id])] {
        let joins = !add.is_empty();
        ann.act(OrgAction::ChangeMembers {
            conversation: group,
            add,
            remove,
        });
        if joins {
            cat.enters(group).await;
            cat.says(group, "passing through").await;
            ann.reads(group, "passing through").await;
        } else {
            cat.sees("cat out", |a| {
                a.conversations.iter().all(|c| c.id != group).then_some(())
            })
            .await;
        }
    }
    ann.says(group, "after").await;
    ben.person.start();
    ben.enters(group).await;
    let passing = ben.reads(group, "passing through").await;
    assert_eq!(passing.sender, ben.id("cat").await);
    ben.reads(group, "after").await;
}

/// The server, not a device's clock, says where a message stands, on the sender's screen as on everyone's.
#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_clock_misorders_nothing() {
    let mut server = Server::start().await;
    let [ann, mut ben] = Seat::org(&server, ["ann", "ben"]).await;
    let window = [number(keys::MESSAGES_EDIT_WINDOW_MS, 10 * MINUTE_MS)];
    ann.set(&window).await;
    let chat = ann.direct("ben").await;
    for (name, ahead) in [("fast", HOUR_MS), ("slow", -HOUR_MS)] {
        ben.person.set_clock(ahead);
        ben.person.restart().await;
        ben.sees("a connection", |a| {
            (a.connection == Connection::Online).then_some(())
        })
        .await;
        ben.has(&window).await;
        ben.enters(chat).await;
        let say = |text: &str| format!("{name} {text}");
        let first = ben.says(chat, &say("b1")).await;
        ann.reads(chat, &say("b1")).await;
        ann.says(chat, &say("a1")).await;
        ben.reads(chat, &say("a1")).await;
        ben.says(chat, &say("b2")).await;
        // Within the window by the server's time, whatever this clock says.
        ben.act(OrgAction::Edit {
            conversation: chat,
            message: first.key,
            text: say("b1, edited"),
        });
        ann.reads(chat, &say("b1, edited")).await;
        ben.reads(chat, &say("b1, edited")).await;
        ann.says(chat, &say("a2")).await;
        ben.reads(chat, &say("a2")).await;
        let expected = ["b1, edited", "a1", "b2", "a2"].map(|t| Some(say(t)));
        for who in [&ann, &ben] {
            let timeline = who.timeline(chat);
            assert_eq!(timeline[timeline.len() - 4..], expected, "{name}");
            who.sees("the newest in the list", |a| {
                let c = a.conversations.iter().find(|c| c.id == chat)?;
                (c.last_message.as_ref()?.text == say("a2")).then_some(())
            })
            .await;
        }
    }
    // What waits to be sent stays at the end, though by this clock it was written an hour ago.
    server.crash();
    ben.person.say(ben.account, chat, "waits");
    ben.reads(chat, "waits").await;
    assert_eq!(ben.timeline(chat).last().unwrap().as_deref(), Some("waits"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_absence_ends_well() {
    let server = Server::start().await;
    let [ann, mut ben, cat] = Seat::org(&server, ["ann", "ben", "cat"]).await;
    ann.set(&[
        on(keys::SECURITY_READABLE_CHANNELS),
        number(keys::RETENTION_UNDELIVERED_DAYS, 1),
        number(keys::SECURITY_SESSION_HOURS, 720),
    ])
    .await;
    let secret = ann.makes("trio", None, &["ben", "cat"]).await;
    let open = ann.makes("open", Some(true), &["ben", "cat"]).await;
    for chat in [secret, open] {
        ben.enters(chat).await;
        ann.says(chat, "before").await;
        ben.reads(chat, "before").await;
    }
    ben.person.stop();
    // Ben misses a commit and messages, and the server gives up on delivering them.
    ann.act(OrgAction::ChangeMembers {
        conversation: secret,
        add: vec![],
        remove: vec![ann.id("cat").await],
    });
    cat.sees("cat out", |a| {
        a.conversations.iter().all(|c| c.id != secret).then_some(())
    })
    .await;
    for chat in [secret, open] {
        ann.says(chat, "meanwhile").await;
    }
    server.app.advance_clock(2 * DAY_MS);
    jobs::once(&server.app).await.unwrap();
    // The others take his device out of the group and add it again, before he is back.
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while stored(&server, "SELECT epoch FROM conversations WHERE kind = 2").await < 4 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("ann adds ben again");
    ben.person.start();
    ben.enters(open).await;
    ben.enters(secret).await;
    ben.says(secret, "back").await;
    ann.reads(secret, "back").await;
    ann.says(secret, "welcome").await;
    ben.reads(secret, "welcome").await;
    // What the org keeps is fetched; what was encrypted is gone, as the org chose.
    ben.reads(open, "meanwhile").await;
    assert!(!ben.timeline(secret).contains(&Some("meanwhile".into())));
}

#[tokio::test(flavor = "multi_thread")]
async fn who_may_mention_everyone_is_who_the_org_says() {
    let server = Server::start().await;
    let [ann, ben, cat, dan] = Seat::org(&server, ["ann", "ben", "cat", "dan"]).await;
    ann.act(OrgAction::SetRole {
        member: ann.id("ben").await,
        role: Role::Admin,
    });
    ben.sees("the new role", |a| {
        (a.members.get(&a.me)?.role == Role::Admin).then_some(())
    })
    .await;
    let group = ann.makes("all", None, &["ben", "cat", "dan"]).await;
    for who in [&ben, &cat, &dan] {
        who.enters(group).await;
    }
    // Whose "@everyone" reaches Dan: the owner's, an admin's, a member's.
    let rows = [
        ("owner", [true, false, false]),
        ("admins", [true, true, false]),
        ("everyone", [true, true, true]),
    ];
    for (choice_of, reaches) in rows {
        let setting = [choice(keys::CHANNELS_WHO_MAY_MENTION_EVERYONE, choice_of)];
        ann.set(&setting).await;
        for who in [&ben, &cat, &dan] {
            who.has(&setting).await;
        }
        for (who, expected) in [&ann, &ben, &cat].into_iter().zip(reaches) {
            let text = format!("@everyone {choice_of} {}", who.person.name);
            who.says(group, &text).await;
            assert_eq!(
                dan.reads(group, &text).await.mentions_me,
                expected,
                "{text}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_device_of_the_same_person() {
    let server = Server::start().await;
    let [ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    let direct = ann.direct("ben").await;
    let group = ann.makes("pair", None, &["ben"]).await;
    let open = ann.makes("open", Some(true), &["ben"]).await;
    let chats = [direct, group, open];
    for chat in chats {
        ben.enters(chat).await;
        ben.says(chat, "from the phone").await;
    }

    let person = Person::new("ben");
    let invite = server.invite("home").await;
    let account = common::link(&person, &ben.person, ben.account, invite).await;
    let laptop = Seat { person, account };
    // Nobody reconnects: the new device is given its keys by those who are here.
    for chat in chats {
        laptop.enters(chat).await;
        ann.says(chat, "to both").await;
        ben.reads(chat, "to both").await;
        laptop.reads(chat, "to both").await;
        let mine = ben.says(chat, "said on the phone").await;
        let there = laptop.reads(chat, "said on the phone").await;
        assert_eq!(there.sender, mine.sender);
        // The same person's other device may change it.
        laptop.act(OrgAction::Edit {
            conversation: chat,
            message: there.key,
            text: "changed on the laptop".into(),
        });
        for who in [&ann, &ben, &laptop] {
            who.reads(chat, "changed on the laptop").await;
        }
        laptop.says(chat, "said on the laptop").await;
        ann.reads(chat, "said on the laptop").await;
        ben.reads(chat, "said on the laptop").await;
    }
}

/// The server refuses a commit made for a list that is not the current one, so a member it leaves out is not removed.
#[tokio::test(flavor = "multi_thread")]
async fn a_commit_for_an_old_list_is_refused_and_made_again() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let proxy = Proxy::start(&server).await;
    let ann = Seat::new("ann", proxy.through(&owner)).await;
    let mut ben = Seat::new("ben", server.invite("home").await).await;
    let cat = Seat::new("cat", server.invite("home").await).await;
    let group = ann.makes("trio", None, &["ben"]).await;
    ben.enters(group).await;
    settled(&[&ann, &ben, &cat]).await;
    ben.person.stop();

    let without = ann.id("ben").await;
    let refused = Arc::new(AtomicUsize::new(0));
    let count = refused.clone();
    let mut left_out = false;
    proxy.filter(move |frame| {
        match &mut frame.body {
            Some(server_frame::Body::ConversationDevices(list))
                if list.devices.len() == 3 && !std::mem::replace(&mut left_out, true) =>
            {
                list.devices.retain(|d| d.user_id[..] != without.0);
            }
            Some(server_frame::Body::Error(error)) if error.code() == ErrorCode::Conflict => {
                count.fetch_add(1, Ordering::Relaxed);
            }
            _ => {}
        }
        Verdict::Pass
    });
    ann.act(OrgAction::ChangeMembers {
        conversation: group,
        add: vec![ann.id("cat").await],
        remove: vec![],
    });
    cat.enters(group).await;
    assert_eq!(refused.load(Ordering::Relaxed), 1);
    ann.says(group, "all three").await;
    cat.reads(group, "all three").await;
    ben.person.start();
    ben.enters(group).await;
    ben.reads(group, "all three").await;
}

/// Someone whose device has no key packages can't be added yet: a direct message to them waits, and the commits of a
/// group they are in, which reach them all the same, do no harm.
#[tokio::test(flavor = "multi_thread")]
async fn someone_without_keys_yet() {
    let server = Server::start().await;
    let [ann, ben, mut cat, dan] = Seat::org(&server, ["ann", "ben", "cat", "dan"]).await;
    let cat_id = ann.id("cat").await;
    cat.person.stop();
    let take = move |c: &rusqlite::Connection| {
        c.execute(
            "DELETE FROM key_packages WHERE device_id IN (SELECT id FROM devices WHERE user_id = ?1)",
            [cat_id.0],
        )?;
        Ok(())
    };
    server.app.db.write(take).await.unwrap();

    let group = ann.makes("trio", None, &["ben", "cat", "dan"]).await;
    ben.enters(group).await;
    let direct = ann.direct("cat").await;
    ann.person.say(ann.account, direct, "for you");
    // A commit that Cat has no group for.
    ann.act(OrgAction::ChangeMembers {
        conversation: group,
        add: vec![],
        remove: vec![ann.id("dan").await],
    });
    dan.sees("to be out", |a| {
        a.conversations.iter().all(|c| c.id != group).then_some(())
    })
    .await;
    // Sent after the direct one, which the outbox passed over.
    assert_eq!(ann.says(group, "meanwhile").await.delivery, Delivery::Sent);
    let waiting = ann.finds(direct, "the direct message", |m| said(m) == Some("for you"));
    assert_eq!(waiting.await.delivery, Delivery::Sending);

    cat.person.start();
    cat.enters(direct).await;
    cat.reads(direct, "for you").await;
    cat.enters(group).await;
    ann.says(group, "welcome").await;
    cat.reads(group, "welcome").await;
    assert!(cat.person.client.state().notices.is_empty());
}

/// Nothing is ever shown as sent that nobody else can read: a new group or channel whose others can't be added yet
/// holds what is said until one of them can.
#[tokio::test(flavor = "multi_thread")]
async fn what_nobody_could_read_waits() {
    let server = Server::start().await;
    let [ann, mut ben, mut cat] = Seat::org(&server, ["ann", "ben", "cat"]).await;
    let ids = [ann.id("ben").await.0, ann.id("cat").await.0];
    ben.person.stop();
    cat.person.stop();
    let take = move |c: &rusqlite::Connection| {
        for id in ids {
            c.execute(
                "DELETE FROM key_packages WHERE device_id IN (SELECT id FROM devices WHERE user_id = ?1)",
                [id],
            )?;
        }
        Ok(())
    };
    server.app.db.write(take).await.unwrap();

    let group = ann.makes("group", None, &["ben", "cat"]).await;
    let channel = ann.makes("channel", Some(false), &["ben", "cat"]).await;
    let alone = ann.makes("alone", None, &[]).await;
    for chat in [group, channel] {
        ann.person.say(ann.account, chat, "anyone?");
    }
    // With nobody else in it there is nobody to wait for, and this went after the two that wait.
    assert_eq!(ann.says(alone, "just me").await.delivery, Delivery::Sent);
    for chat in [group, channel] {
        let waiting = ann.finds(chat, "the message", |m| said(m) == Some("anyone?"));
        assert_eq!(waiting.await.delivery, Delivery::Sending);
        ann.sees("that it waits for someone", |a| {
            a.conversations
                .iter()
                .find(|c| c.id == chat)?
                .unreached
                .then_some(())
        })
        .await;
    }

    // One of them is enough; the one added later is told there was something they can't read.
    ben.person.start();
    for chat in [group, channel] {
        ann.finds(chat, "it to go", |m| {
            said(m) == Some("anyone?") && m.delivery == Delivery::Sent
        })
        .await;
        ben.enters(chat).await;
        ben.reads(chat, "anyone?").await;
    }
    cat.person.start();
    for chat in [group, channel] {
        cat.enters(chat).await;
        ann.says(chat, "you too").await;
        cat.reads(chat, "you too").await;
        assert_eq!(cat.timeline(chat), [None, Some("you too".to_owned())]);
    }
}

/// What is sent the moment a conversation appears is read on the other side: it waits for the commit that adds them,
/// and leaves as soon as that is accepted, with nobody else around to stir anything.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_sent_at_once_is_read() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let proxy = Proxy::start(&server).await;
    let mut ann = Seat::new("ann", proxy.through(&owner)).await;
    let ben = Seat::new("ben", server.invite("home").await).await;
    let cat = Seat::new("cat", server.invite("home").await).await;
    let ben_id = ann.id("ben").await;
    let others = vec![ben_id, ann.id("cat").await];
    let create = |kind, name: &str, members: &[Id]| OrgAction::CreateConversation {
        kind,
        name: name.into(),
        topic: String::new(),
        private: false,
        announcement: false,
        server_readable: false,
        members: members.to_vec(),
    };
    use oniontato_client_core::state::ConversationKind::{Channel, Direct, Group};
    let texts = ["one", "two", "three", "four", "five"];
    // Whether the answer to the commit is lost, and the app closed, before the message can leave.
    let rows = [
        ("direct", OrgAction::OpenDirect(ben_id), Direct, &ben, false),
        ("group", create(Group, "group", &others), Group, &ben, false),
        (
            "channel",
            create(Channel, "channel", &others),
            Channel,
            &ben,
            false,
        ),
        ("lost", create(Group, "lost", &others), Group, &ben, true),
        (
            "second lost",
            OrgAction::OpenDirect(others[1]),
            Direct,
            &cat,
            true,
        ),
    ];
    for (name, action, kind, reader, lost) in rows {
        if lost {
            proxy.filter({
                let mut cut = false;
                move |frame| {
                    let accepted =
                        matches!(frame.body, Some(server_frame::Body::CommitAccepted(_)));
                    match accepted && !std::mem::replace(&mut cut, true) {
                        true => Verdict::Cut,
                        false => Verdict::Pass,
                    }
                }
            });
        }
        let known: Vec<Id> = ann
            .sees("the list", |a| {
                Some(a.conversations.iter().map(|c| c.id).collect())
            })
            .await;
        ann.act(action);
        let chat = ann
            .sees("the conversation", |a| {
                a.conversations
                    .iter()
                    .find(|c| c.kind == kind && !known.contains(&c.id))
                    .map(|c| c.id)
            })
            .await;
        for text in texts {
            ann.person.say(ann.account, chat, text);
        }
        if lost {
            ann.person.restart().await;
        }
        ann.sees("the connection", |a| {
            (a.connection == Connection::Online).then_some(())
        })
        .await;
        ann.act(OrgAction::Open(OrgPage::Conversation(chat)));
        for text in texts {
            ann.finds(chat, "it to be sent", |m| {
                said(m) == Some(text) && m.delivery == Delivery::Sent
            })
            .await;
        }
        reader.enters(chat).await;
        reader.reads(chat, "five").await;
        // The reader answers the moment they have it all.
        reader.says(chat, "got them").await;
        ann.reads(chat, "got them").await;
        assert_eq!(
            reader.timeline(chat)[..5],
            texts.map(|t| Some(t.to_owned())),
            "{name}"
        );
        proxy.filter(|_| Verdict::Pass);
    }
}

/// A device that loses a commit for good asks to be added again, after waiting half a minute for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_left_behind_asks_to_be_added_again() {
    let server = Server::start().await;
    let owner = server.org("home").await;
    let proxy = Proxy::start(&server).await;
    let ann = Seat::new("ann", owner).await;
    let ben = Seat::new("ben", proxy.through(&server.invite("home").await)).await;
    let cat = Seat::new("cat", server.invite("home").await).await;
    let group = ann.makes("pair", None, &["ben"]).await;
    ben.enters(group).await;
    // Ben hears of no commit, and gets no key package to make one of his own with.
    // He was welcomed once; the next welcome takes him in again.
    let welcomed = Arc::new(AtomicUsize::new(0));
    let count = welcomed.clone();
    proxy.filter(move |frame| {
        if let Some(server_frame::Body::ClaimedKeyPackages(claimed)) = &mut frame.body {
            claimed.packages.clear();
        }
        for event in events(frame) {
            match event.body {
                Some(event::Body::MlsCommit(_)) => event.body = None,
                Some(event::Body::MlsWelcome(_)) if event.conversation_id[..] == group.0 => {
                    count.fetch_add(1, Ordering::Relaxed);
                }
                _ => {}
            }
        }
        Verdict::Pass
    });
    ann.act(OrgAction::ChangeMembers {
        conversation: group,
        add: vec![ann.id("cat").await],
        remove: vec![],
    });
    cat.enters(group).await;
    // What he can't open tells him that he is behind. Ben out, then in again.
    ann.says(group, "not for his old keys").await;
    tokio::time::timeout(PATIENCE * 6, async {
        while welcomed.load(Ordering::Relaxed) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("ben asks to be added again");
    ann.says(group, "back in step").await;
    ben.reads(group, "back in step").await;
}

/// The frames of this lane take ids, and ids of another org open nothing.
#[tokio::test(flavor = "multi_thread")]
async fn another_orgs_ids_open_nothing() {
    let server = Server::start().await;
    let [ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    let eve = Seat::new("eve", server.org("other").await).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    let open = ann.makes("open", Some(true), &["ben"]).await;
    ben.enters(open).await;
    let message = ann.says(open, "ours").await;
    let seen = ben.reads(open, "ours").await;
    ben.act(OrgAction::Report {
        conversation: open,
        message: seen.key,
        reason: "ours too".into(),
        include_text: true,
    });
    let report = ann
        .sees("the report", |a| a.reports.first().map(|r| r.id))
        .await;

    let app = &server.app;
    let eve = session_of(
        &server,
        eve.id("eve").await,
        oniontato_protocol::Role::Owner,
    )
    .await;
    let conversation = || open.0.to_vec().into();
    use oniontato_protocol as wire;
    use oniontato_server::{conversations, history, reports};
    let refused = [
        conversations::pin_message(
            app,
            &eve,
            wire::PinMessage {
                conversation_id: conversation(),
                seq: message.seq,
                pinned: true,
            },
        )
        .await,
        conversations::rejoin_group(
            app,
            &eve,
            wire::RejoinGroup {
                conversation_id: conversation(),
            },
        )
        .await,
        conversations::get_conversation_devices(
            app,
            &eve,
            wire::GetConversationDevices {
                conversation_id: conversation(),
                after: Default::default(),
            },
        )
        .await,
        reports::report_message(
            app,
            &eve,
            wire::ReportMessage {
                conversation_id: conversation(),
                seq: message.seq,
                author_id: eve.user.to_vec().into(),
                reason: "not mine".into(),
                text: String::new(),
            },
        )
        .await,
        history::get_history(
            app,
            &eve,
            wire::GetHistory {
                conversation_id: conversation(),
                before_seq: 0,
                limit: 10,
            },
        )
        .await,
        history::search_history(
            app,
            &eve,
            wire::SearchHistory {
                conversation_id: conversation(),
                text: "ours".into(),
                limit: 10,
            },
        )
        .await,
    ];
    for (at, reply) in refused.into_iter().enumerate() {
        assert!(reply.is_err(), "request {at}: {reply:?}");
    }
    // An owner's requests about their own org's reports don't touch another's.
    let listed = reports::list_reports(app, &eve, wire::ListReports {}).await;
    let empty = server_frame::Body::Reports(wire::Reports { reports: vec![] });
    assert_eq!(listed.unwrap(), empty);
    let close = wire::CloseReport {
        report_id: report.0.to_vec().into(),
    };
    reports::close_report(app, &eve, close).await.unwrap();
    assert_eq!(stored(&server, "SELECT count(*) FROM reports").await, 1);
    assert_eq!(stored(&server, "SELECT count(*) FROM pins").await, 0);
}

/// Whether a live file of the server holds these bytes: the database, its log, anything but backups, which are copies of
/// an earlier day and are kept as long as the org keeps those.
fn on_disk(folder: &std::path::Path, needle: &str) -> bool {
    std::fs::read_dir(folder).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        match path.is_dir() {
            true => !path.ends_with("backups") && on_disk(&path, needle),
            false => std::fs::read(path)
                .is_ok_and(|bytes| bytes.windows(needle.len()).any(|w| w == needle.as_bytes())),
        }
    })
}

/// What someone deletes or edits away, and what the org lets expire, is gone from a readable channel's server, not just
/// from its answers. Ben is away, so his undelivered copies are on the server too.
#[tokio::test(flavor = "multi_thread")]
async fn deleted_text_leaves_the_servers_files() {
    let server = Server::start().await;
    let [ann, mut ben] = Seat::org(&server, ["ann", "ben"]).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    let open = ann.makes("open", Some(true), &["ben"]).await;
    ben.enters(open).await;
    ben.person.stop();
    // Long enough to spill over into pages of its own.
    let long = format!("swede{}", " and more".repeat(900));
    let deleted = ann.says(open, "parsnip pie").await;
    let spilled = ann.says(open, &long).await;
    let edited = ann.says(open, "beetroot soup").await;
    ann.says(open, "celeriac mash").await;
    for needle in ["parsnip", "swede", "beetroot", "celeriac"] {
        assert!(on_disk(server.dir.path(), needle), "{needle} was stored");
    }
    for message in [deleted, spilled] {
        ann.act(OrgAction::Delete {
            conversation: open,
            message: message.key,
        });
    }
    ann.act(OrgAction::Edit {
        conversation: open,
        message: edited.key,
        text: "kohlrabi soup".into(),
    });
    ann.reads(open, "kohlrabi soup").await;
    ann.sees("both deleted", |a| {
        let messages = &a.timelines.get(&open)?.messages;
        let gone = messages.iter().filter(|m| m.body == Body::Deleted);
        (gone.count() == 2).then_some(())
    })
    .await;
    // The deletions have reached the server when a later message has.
    ann.says(open, "done").await;
    jobs::once(&server.app).await.unwrap();
    for needle in ["parsnip", "swede", "beetroot"] {
        assert!(
            !on_disk(server.dir.path(), needle),
            "{needle} is still there"
        );
    }

    // And what is older than the org keeps history.
    ann.set(&[number(keys::RETENTION_READABLE_HISTORY_DAYS, 1)])
        .await;
    server.app.advance_clock(8 * DAY_MS);
    jobs::once(&server.app).await.unwrap();
    for needle in ["celeriac", "kohlrabi"] {
        assert!(
            !on_disk(server.dir.path(), needle),
            "{needle} is still there"
        );
    }
}

fn files(message: &Message) -> usize {
    match &message.body {
        Body::Text { files, .. } => files.len(),
        _ => 0,
    }
}

/// What is attached goes the same way as what is typed: once accepted it outlives the app, goes out when there is a
/// server again, and waits until somebody else can read it.
#[tokio::test(flavor = "multi_thread")]
async fn files_are_kept_and_wait_like_any_message() {
    let mut server = Server::start().await;
    let [mut ann, mut ben] = Seat::org(&server, ["ann", "ben"]).await;
    let group = ann.makes("pair", None, &["ben"]).await;
    ben.enters(group).await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("recipe.txt");
    std::fs::write(&file, "boil, then mash").unwrap();
    let send = |conversation, text: &str| OrgAction::Send {
        conversation,
        text: text.into(),
        reply_to: None,
        files: vec![file.clone()],
    };
    let sent = |text: &'static str| {
        move |m: &Message| said(m) == Some(text) && m.delivery == Delivery::Sent
    };

    server.crash();
    ann.act(send(group, "while away"));
    ann.person.stop();
    server.restart().await;
    ann.person.start();
    ann.enters(group).await;
    ann.finds(group, "the file to go", sent("while away")).await;
    assert_eq!(files(&ben.reads(group, "while away").await), 1);

    // Nobody else in it can be added yet.
    ben.person.stop();
    let id = ann.id("ben").await.0;
    let take = move |c: &rusqlite::Connection| {
        c.execute(
            "DELETE FROM key_packages WHERE device_id IN (SELECT id FROM devices WHERE user_id = ?1)",
            [id],
        )?;
        Ok(())
    };
    server.app.db.write(take).await.unwrap();
    let lonely = ann.makes("lonely", None, &["ben"]).await;
    ann.act(send(lonely, "for later"));
    ann.finds(lonely, "the message", |m| said(m) == Some("for later"))
        .await;
    // Said after it, where it can go: the other one has had its turn.
    ann.says(group, "meanwhile").await;
    let waiting = ann.finds(lonely, "the message", |m| said(m) == Some("for later"));
    assert_eq!(waiting.await.delivery, Delivery::Sending);
    ben.person.start();
    ann.finds(lonely, "the file to go", sent("for later")).await;
    ben.enters(lonely).await;
    assert_eq!(files(&ben.reads(lonely, "for later").await), 1);
}

/// Who leaves for good takes what they wrote: messages, their thread answers, reactions, pins on them and reports.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_takes_their_things_along() {
    let server = Server::start().await;
    let [ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    ann.set(&[
        on(keys::SECURITY_READABLE_CHANNELS),
        on(keys::MESSAGES_THREADS),
        on(keys::RETENTION_MEMBER_EXPORT),
        on(keys::RETENTION_MEMBER_DELETE),
    ])
    .await;
    ben.has(&[
        on(keys::RETENTION_MEMBER_DELETE),
        on(keys::MESSAGES_THREADS),
    ])
    .await;
    let open = ann.makes("open", Some(true), &["ben"]).await;
    ben.enters(open).await;
    let anns = ann.says(open, "from ann").await;
    let his = ben.reads(open, "from ann").await;
    ben.act(OrgAction::React {
        conversation: open,
        message: his.key,
        emoji: "+".into(),
    });
    ben.act(OrgAction::SendInThread {
        conversation: open,
        thread: anns.seq,
        text: "in the thread".into(),
    });
    ben.act(OrgAction::Report {
        conversation: open,
        message: his.key,
        reason: "ben says".into(),
        include_text: true,
    });
    let bens = ben.says(open, "from ben").await;
    let seen = ann.reads(open, "from ben").await;
    ann.act(OrgAction::Pin {
        conversation: open,
        message: seen.key,
        pinned: true,
    });
    ann.act(OrgAction::Report {
        conversation: open,
        message: seen.key,
        reason: "ann says".into(),
        include_text: true,
    });
    ann.sees("both reports and the pin", |a| {
        let pinned = &a.conversations.iter().find(|c| c.id == open)?.pinned;
        (a.reports.len() == 2 && *pinned == [bens.seq]).then_some(())
    })
    .await;

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("account");
    ben.act(OrgAction::ExportAccount(path.clone()));
    ben.told("was saved").await;
    use oniontato_protocol::prost::Message as _;
    let all =
        oniontato_protocol::AccountData::decode(std::fs::read(path).unwrap().as_slice()).unwrap();
    assert_eq!(
        (
            all.readable_messages.len(),
            all.reactions.len(),
            all.reports.len()
        ),
        (2, 1, 1)
    );
    assert_eq!(all.reports[0].reason, "ben says");

    ben.act(OrgAction::DeleteAccount);
    ben.person
        .until("the account is gone", |s| {
            s.accounts.is_empty().then_some(())
        })
        .await;
    let rows = [
        ("SELECT count(*) FROM history", 1),
        ("SELECT count(*) FROM history_reactions", 0),
        ("SELECT count(*) FROM pins", 0),
        ("SELECT count(*) FROM reports", 1),
        ("SELECT count(*) FROM reports WHERE text != ''", 0),
    ];
    for (sql, left) in rows {
        assert_eq!(stored(&server, sql).await, left, "{sql}");
    }
}

/// A server restored from a backup jumps its numbers far ahead. Messages keep their order, and who was away catches up.
#[tokio::test(flavor = "multi_thread")]
async fn numbers_that_jump_ahead_change_nothing() {
    let server = Server::start().await;
    let [ann, mut ben] = Seat::org(&server, ["ann", "ben"]).await;
    ann.set(&[on(keys::SECURITY_READABLE_CHANNELS)]).await;
    let open = ann.makes("open", Some(true), &["ben"]).await;
    let group = ann.makes("group", None, &["ben"]).await;
    for chat in [open, group] {
        ben.enters(chat).await;
        ann.says(chat, "before").await;
        ben.reads(chat, "before").await;
    }
    ben.person.stop();
    let jump = |c: &rusqlite::Connection| {
        for numbers in [
            "UPDATE sqlite_sequence SET seq = seq + (1 << 32) WHERE name = 'mailbox'",
            "UPDATE conversations SET last_seq = last_seq + (1 << 32)",
        ] {
            c.execute(numbers, [])?;
        }
        Ok(())
    };
    server.app.db.write(jump).await.unwrap();
    for chat in [open, group] {
        assert!(ann.says(chat, "after").await.seq > 1 << 32);
    }
    ben.person.start();
    for chat in [open, group] {
        ben.enters(chat).await;
        ben.reads(chat, "after").await;
        let texts = ["before", "after"].map(|t| Some(t.to_owned()));
        assert_eq!(ben.timeline(chat), texts);
        assert_eq!(ann.timeline(chat), texts);
        ben.says(chat, "back").await;
        ann.reads(chat, "back").await;
    }
}

/// What the app does on its own, such as taking out somebody who left, is not the person at it: it doesn't keep a
/// session from ending for want of use.
#[tokio::test(flavor = "multi_thread")]
async fn the_apps_own_work_is_not_activity() {
    let server = Server::start().await;
    let [ann, ben] = Seat::org(&server, ["ann", "ben"]).await;
    let group = ann.makes("pair", None, &["ben"]).await;
    ben.enters(group).await;
    settled(&[&ann, &ben]).await;
    let ann_id = ann.id("ann").await.0;
    let used = || {
        let last = move |c: &rusqlite::Connection| {
            let sql = "SELECT max(last_used_at) FROM sessions s JOIN devices d ON d.id = s.device_id WHERE d.user_id = ?1";
            Ok(c.query_row(sql, [ann_id], |row| row.get::<_, i64>(0))?)
        };
        let db = server.app.db.clone();
        async move { db.read(last).await.unwrap() }
    };
    let before = used().await;
    server.app.advance_clock(DAY_MS / 24);
    ben.act(OrgAction::Leave(group));
    // Only Ann is left to make the commit that takes him out.
    let epoch = || stored(&server, "SELECT epoch FROM conversations WHERE kind = 2");
    tokio::time::timeout(PATIENCE, async {
        while epoch().await < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("ann takes ben out");
    assert_eq!(used().await, before);
    ann.says(group, "still here").await;
    assert!(used().await > before);
}
