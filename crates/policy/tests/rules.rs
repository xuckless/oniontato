use oniontato_policy::{DAY_MS, HOUR_MS, MINUTE_MS, Policy, Said, Value, keys};
use oniontato_protocol::{
    Attachment, CallNote, Content, Delete, Edit, Reaction, Receipt, Role, Text, content::Body,
};

fn policy(values: &[(&str, Value)]) -> Policy {
    let mut policy = Policy::default();
    for (key, value) in values {
        assert_eq!(policy.set(key, value.clone()), Ok(()), "{key}");
    }
    policy
}

fn off(key: &'static str) -> Policy {
    policy(&[(key, Value::Flag(false))])
}

fn number(key: &'static str, number: i64) -> Policy {
    policy(&[(key, Value::Number(number))])
}

fn choice(key: &'static str, text: &str) -> Policy {
    policy(&[(key, Value::Text(text.into()))])
}

fn text(text: &str) -> Text {
    Text {
        text: text.into(),
        ..Default::default()
    }
}

#[test]
fn each_rule_refuses_what_it_names_and_nothing_else() {
    let say = |words: &str| Body::Text(text(words));
    let edit = || {
        Body::Edit(Edit {
            seq: 1,
            text: "x".into(),
        })
    };
    let delete = || Body::Delete(Delete { seq: 1 });
    let react = |remove| {
        Body::Reaction(Reaction {
            seq: 1,
            emoji: "+".into(),
            remove,
        })
    };
    let words = || choice(keys::MESSAGES_BLOCKED_WORDS, "Spam, bad word");
    let new = || number(keys::MODERATION_NEW_MEMBER_LIMITS_HOURS, 2);
    let small = || number(keys::MESSAGES_MAX_BYTES, 1024);
    let file = Text {
        attachments: vec![Attachment::default()],
        ..text("")
    };
    let reply = Text {
        reply_to_seq: Some(1),
        ..text("x")
    };
    let thread = Text {
        thread_seq: Some(1),
        ..text("x")
    };
    let forward = Text {
        forwarded: true,
        ..text("x")
    };
    // Every row: an hour a member, a message a minute old, a plain member in a server-readable channel.
    let rows: Vec<(&str, Policy, Body, Option<&str>)> = vec![
        ("defaults", Policy::default(), say("hello"), None),
        ("largest", small(), say(&"x".repeat(1024)), None),
        (
            "too large",
            small(),
            say(&"x".repeat(1025)),
            Some(keys::MESSAGES_MAX_BYTES),
        ),
        (
            "edit too large",
            small(),
            Body::Edit(Edit {
                seq: 1,
                text: "x".repeat(1025),
            }),
            Some(keys::MESSAGES_MAX_BYTES),
        ),
        ("edit", Policy::default(), edit(), None),
        (
            "edit off",
            off(keys::MESSAGES_EDITING),
            edit(),
            Some(keys::MESSAGES_EDITING),
        ),
        (
            "edit at the limit",
            number(keys::MESSAGES_EDIT_WINDOW_MS, MINUTE_MS),
            edit(),
            None,
        ),
        (
            "edit late",
            number(keys::MESSAGES_EDIT_WINDOW_MS, MINUTE_MS - 1),
            edit(),
            Some(keys::MESSAGES_EDIT_WINDOW_MS),
        ),
        ("delete", off(keys::MESSAGES_EDITING), delete(), None),
        (
            "delete off",
            off(keys::MESSAGES_DELETING),
            delete(),
            Some(keys::MESSAGES_DELETING),
        ),
        (
            "delete late",
            number(keys::MESSAGES_DELETE_WINDOW_MS, 1),
            delete(),
            Some(keys::MESSAGES_DELETE_WINDOW_MS),
        ),
        ("react", Policy::default(), react(false), None),
        (
            "react off",
            off(keys::MESSAGES_REACTIONS),
            react(false),
            Some(keys::MESSAGES_REACTIONS),
        ),
        (
            "take a reaction back",
            off(keys::MESSAGES_REACTIONS),
            react(true),
            None,
        ),
        ("reply", Policy::default(), Body::Text(reply.clone()), None),
        (
            "reply off",
            off(keys::MESSAGES_REPLIES),
            Body::Text(reply),
            Some(keys::MESSAGES_REPLIES),
        ),
        (
            "threads are off by default",
            Policy::default(),
            Body::Text(thread.clone()),
            Some(keys::MESSAGES_THREADS),
        ),
        (
            "thread",
            policy(&[(keys::MESSAGES_THREADS, Value::Flag(true))]),
            Body::Text(thread),
            None,
        ),
        (
            "forward",
            Policy::default(),
            Body::Text(forward.clone()),
            None,
        ),
        (
            "forward off",
            off(keys::MESSAGES_FORWARDING),
            Body::Text(forward),
            Some(keys::MESSAGES_FORWARDING),
        ),
        ("new: words", new(), say("hello"), None),
        (
            "new: link",
            new(),
            say("see https://a.example"),
            Some(keys::MODERATION_NEW_MEMBER_LIMITS_HOURS),
        ),
        (
            "new: file",
            new(),
            Body::Text(file.clone()),
            Some(keys::MODERATION_NEW_MEMBER_LIMITS_HOURS),
        ),
        (
            "not new any more",
            number(keys::MODERATION_NEW_MEMBER_LIMITS_HOURS, 1),
            Body::Text(file),
            None,
        ),
        (
            "blocked word",
            words(),
            say("Buy SPAM!"),
            Some(keys::MESSAGES_BLOCKED_WORDS),
        ),
        (
            "blocked words",
            words(),
            say("a bad word."),
            Some(keys::MESSAGES_BLOCKED_WORDS),
        ),
        ("part of a word", words(), say("spammer"), None),
        (
            "blocked in an edit",
            choice(keys::MESSAGES_BLOCKED_WORDS, "x"),
            edit(),
            Some(keys::MESSAGES_BLOCKED_WORDS),
        ),
        (
            "receipt",
            off(keys::MESSAGES_REACTIONS),
            Body::Receipt(Receipt { read_up_to_seq: 1 }),
            None,
        ),
        (
            "forced timer missing",
            choice(keys::MESSAGES_DISAPPEARING, "forced"),
            say("x"),
            Some(keys::MESSAGES_DISAPPEARING),
        ),
        (
            "forced timer missing on a call",
            choice(keys::MESSAGES_DISAPPEARING, "forced"),
            Body::Call(CallNote::default()),
            Some(keys::MESSAGES_DISAPPEARING),
        ),
        (
            "no timer on a reaction",
            choice(keys::MESSAGES_DISAPPEARING, "forced"),
            react(false),
            None,
        ),
    ];
    for (name, policy, body, wanted) in rows {
        let content = Content {
            body: Some(body),
            ..Default::default()
        };
        let said = Said {
            content: &content,
            role: Role::Member,
            member_for_ms: HOUR_MS,
            age_ms: MINUTE_MS,
            readable: true,
        };
        assert_eq!(policy.refuses(said).map(|r| r.key), wanted, "{name}");
    }
    // The server never sees the words of an encrypted message, and moderators are never new.
    let link = Content {
        body: Some(say("https://spam")),
        ..Default::default()
    };
    let said = Said {
        content: &link,
        role: Role::Moderator,
        member_for_ms: 0,
        age_ms: 0,
        readable: false,
    };
    let both = policy(&[
        (keys::MESSAGES_BLOCKED_WORDS, Value::Text("spam".into())),
        (keys::MODERATION_NEW_MEMBER_LIMITS_HOURS, Value::Number(2)),
    ]);
    assert_eq!(both.refuses(said), None);
}

#[test]
fn the_timer_in_force() {
    let rows = [
        ("off", 0, 0),
        ("off", HOUR_MS, 0),
        ("optional", 0, 0),
        ("optional", HOUR_MS, HOUR_MS),
        ("optional", 1, MINUTE_MS),
        ("optional", 365 * DAY_MS, 90 * DAY_MS),
        ("forced", 0, 7 * DAY_MS),
        ("forced", -5, 7 * DAY_MS),
        ("forced", HOUR_MS, HOUR_MS),
        ("forced", 1, MINUTE_MS),
    ];
    for (mode, chosen, wanted) in rows {
        let policy = choice(keys::MESSAGES_DISAPPEARING, mode);
        assert_eq!(policy.timer(chosen), wanted, "{mode} {chosen}");
        assert_eq!(policy.timer(wanted), wanted, "{mode} {chosen}: twice");
    }
}
