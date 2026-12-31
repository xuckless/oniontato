//! What the screens say and offer: what the org turned off, blocked people, what can't be read, and closing the window.

use std::sync::Arc;

use oniontato_client_core::{
    Action, Id,
    action::OrgAction,
    state::{Account, AsideKind, Found, Link, OrgPage, Route},
};
use oniontato_policy::{Value, keys};
use parallax::gpui::{self, ClipboardKind, TestAppContext};

use crate::{
    action_tests::{reported, threaded},
    app_tests::{at, home},
    background::{self, Closing},
    conversation::watched,
    shell::pages::picture,
    testing::{Core as _, Screen, Step::RightClick, WIDE, open},
};

const GENERAL: Id = Id([10; 16]);
const ANA: Id = Id([2; 16]);
const DIRECT: Id = Id([14; 16]);

fn chat(change: impl FnOnce(&mut Account)) -> oniontato_client_core::state::AppState {
    let mut state = at(OrgPage::Conversation(GENERAL), change);
    state.notices.clear();
    state
}

fn set(account: &mut Account, key: &str, value: Value) {
    Arc::make_mut(&mut account.policy)
        .set(key, value)
        .expect("a value of its kind");
}

/// Opens a message's menu and says what it offers.
fn offered(screen: &mut Screen, words: &str) -> bool {
    screen.act(&RightClick("🥔 2"));
    let found = screen.words().iter().any(|word| word == words);
    screen.press("escape");
    found
}

#[gpui::test]
fn what_the_org_turned_off_is_not_offered(cx: &mut TestAppContext) {
    let on = [
        (keys::MESSAGES_COPYING, "Copy text"),
        (keys::MESSAGES_REPLIES, "Reply"),
        (keys::MESSAGES_THREADS, "Reply in thread"),
        (keys::MESSAGES_REACTIONS, "React"),
        (keys::MESSAGES_FORWARDING, "Forward"),
    ];
    for (key, item) in on {
        for allowed in [true, false] {
            let state = chat(|a| set(a, key, Value::Flag(allowed)));
            let mut screen = open(cx, state, WIDE);
            assert_eq!(offered(&mut screen, item), allowed, "{key} {allowed}");
            screen.close();
        }
    }
    // A member of a channel may not pin there, and nobody where the org allows none.
    for (name, role, pins, allowed) in [
        ("a moderator", true, 50, true),
        ("a member", false, 50, false),
        ("no pins", true, 0, false),
    ] {
        let state = chat(|a| {
            set(a, keys::MESSAGES_PINS_PER_CHANNEL, Value::Number(pins));
            if !role {
                a.conversations[0].my_role = oniontato_client_core::state::Role::Member;
            }
        });
        let mut screen = open(cx, state, WIDE);
        assert_eq!(offered(&mut screen, "Pin"), allowed, "{name}");
        screen.close();
    }
}

#[gpui::test]
fn a_blocked_persons_message_shows_only_when_asked(cx: &mut TestAppContext) {
    let state = chat(|a| {
        a.members.entry(ANA).and_modify(|m| m.blocked = true);
    });
    let mut screen = open(cx, state, WIDE);
    assert!(screen.says("Message from someone you blocked."));
    assert!(!screen.says("Harvest"));
    screen.click("Show");
    assert!(screen.says("Harvest"));
    screen.close();

    let mut state = chat(|a| {
        a.members.entry(ANA).and_modify(|m| m.blocked = true);
        a.conversations[4].members = vec![a.me, ANA];
    });
    state.route = Route::Org {
        account: home(),
        page: OrgPage::Conversation(DIRECT),
    };
    let mut screen = open(cx, state, WIDE);
    assert!(screen.says("You blocked this person."));
    assert!(!screen.words().iter().any(|word| word == "Call"));
    screen.close();
}

/// Each row: what is changed about `general`, and words the screen then says.
#[gpui::test]
fn what_cannot_be_read_or_reached_is_said(cx: &mut TestAppContext) {
    type Row = (&'static str, OrgPage, fn(&mut Account), &'static str);
    const CHAT: OrgPage = OrgPage::Conversation(GENERAL);
    const MISSED: &str = "Messages from before you joined can't be read on this device.";
    fn empty(account: &mut Account) {
        account.timelines.insert(GENERAL, Arc::default());
    }
    let rows: [Row; 6] = [
        ("a new conversation", CHAT, empty, "No messages yet"),
        (
            "nothing from before",
            CHAT,
            |a| {
                empty(a);
                a.conversations[0].missed_history = true;
            },
            MISSED,
        ),
        (
            "above what came since",
            CHAT,
            |a| {
                a.conversations[0].missed_history = true;
                let timeline = a.timelines.get_mut(&GENERAL).expect("messages");
                Arc::make_mut(timeline).older = Default::default();
                Arc::make_mut(timeline).messages.truncate(1);
            },
            MISSED,
        ),
        (
            "nobody else has been here",
            CHAT,
            |a| a.conversations[0].unreached = true,
            "Messages wait until another member has been online once.",
        ),
        (
            "a draft marked in the list",
            CHAT,
            |a| a.conversations[0].draft = "half a potato".into(),
            "Draft: half a potato",
        ),
        (
            "the org's link on the devices page",
            OrgPage::Devices,
            |a| a.own_link = "oniontato://join/own".into(),
            "It holds no invite.",
        ),
    ];
    for (name, page, change, words) in rows {
        let mut state = chat(change);
        state.route = Route::Org {
            account: home(),
            page,
        };
        let mut screen = open(cx, state, WIDE);
        assert!(screen.says(words), "{name}: {:?}", screen.words());
        screen.close();
    }
}

#[gpui::test]
fn a_match_on_the_server_is_shown_and_leads_to_the_message(cx: &mut TestAppContext) {
    let state = chat(|a| {
        a.search.on_server = vec![Found {
            conversation: Id([11; 16]),
            seq: 4,
            sender: ANA,
            sent_at: 0,
            text: "old onion".into(),
        }];
    });
    let mut screen = open(cx, state, WIDE);
    screen.click("Search");
    screen.type_text("onion");
    screen.taken();
    screen.click("announcements: old onion");
    let org = |action| Action::Org(home(), action);
    assert_eq!(
        screen.taken(),
        [
            org(OrgAction::Open(OrgPage::Conversation(Id([11; 16])))),
            org(OrgAction::ShowMessage {
                conversation: Id([11; 16]),
                seq: 4
            }),
        ]
    );
}

#[gpui::test]
fn reports_are_listed_for_those_they_go_to(cx: &mut TestAppContext) {
    let mut screen = open(cx, reported(), WIDE);
    for words in [
        "Ben reported a message by Ana in general",
        "Reason: rude",
        "The message: onions",
        "the author and text of a report are the reporter's word",
    ] {
        assert!(screen.says(words), "{words}: {:?}", screen.words());
    }
    screen.close();
    for (role, offered) in [
        (oniontato_client_core::state::Role::Moderator, true),
        (oniontato_client_core::state::Role::Member, false),
    ] {
        let state = chat(|a| {
            let me = a.me;
            a.members.entry(me).and_modify(|m| m.role = role);
        });
        let mut screen = open(cx, state, WIDE);
        let found = screen.words().iter().any(|word| word == "Reports");
        assert_eq!(found, offered, "{role:?}");
        screen.close();
    }
}

#[gpui::test]
fn pins_and_a_thread_are_read_beside_the_conversation(cx: &mut TestAppContext) {
    for (kind, title) in [
        (AsideKind::Pins, "Pinned messages"),
        (AsideKind::Thread(2), "Thread"),
    ] {
        let mut screen = open(cx, threaded(Some(kind)), WIDE);

        assert_eq!(screen.says("Unpin"), kind == AsideKind::Pins, "{title}");
        assert!(screen.says("Show in conversation"), "{title}");
        screen.taken();
        screen.press("escape");
        assert_eq!(
            screen.taken(),
            [Action::Org(home(), OrgAction::CloseAside)],
            "{title}"
        );
        screen.close();
    }
}

#[gpui::test]
fn closing_the_window_says_once_that_the_app_runs_on(cx: &mut TestAppContext) {
    // What there was when the window was asked to close, and whether it closes at once.
    for (closing, closes) in [
        (Closing::Quits, true),
        (Closing::Hides { told: true }, true),
        (Closing::Hides { told: false }, false),
    ] {
        let mut screen = open(cx, chat(|_| {}), WIDE);
        screen.cx.update(|window, cx| {
            cx.set_global(closing);
            background::guard(window, cx);
        });
        assert_eq!(screen.cx.simulate_close(), closes, "{closing:?}");
        if !closes {
            screen.draw();
            assert!(
                screen.says("Oniontato keeps running"),
                "{:?}",
                screen.words()
            );
            // Not `click`, which would draw the window that is about to go.
            let ok = screen.at("OK");
            screen.cx.simulate_click(ok, Default::default());
            screen.cx.run_until_parked();
            assert_eq!(screen.cx.windows().len(), 0, "the window closes after");
            // What arrives from now on is told of.
            screen
                .cx
                .cx
                .read(|cx| assert!(!watched(home(), GENERAL, cx)));
        } else {
            screen.close();
        }
    }
}

#[gpui::test]
fn a_thread_or_the_pins_go_over_the_members(cx: &mut TestAppContext) {
    let mut screen = open(cx, threaded(None), WIDE);
    screen.click("Details");
    screen.show(threaded(Some(AsideKind::Pins)));
    assert!(screen.says("Show in conversation"), "{:?}", screen.words());
    screen.taken();
    screen.press("escape");
    assert_eq!(screen.taken(), [Action::Org(home(), OrgAction::CloseAside)]);
}

/// A link code is about 1,800 characters since its key became post-quantum: it still has a picture, and is copied whole.
#[gpui::test]
fn a_long_link_code_is_drawn_and_copied_whole(cx: &mut TestAppContext) {
    let code = "abcdefghij".repeat(180);
    let mut state = chat(|_| {});
    state.route = Route::Org {
        account: home(),
        page: OrgPage::Devices,
    };
    state.link = Link::Showing {
        code: code.clone(),
        expires_at: 0,
    };
    assert!(picture(&code).is_some());
    let mut screen = open(cx, state, WIDE);
    screen.tall();
    screen.click("Copy code");
    let copied = screen.cx.cx.read(|cx| {
        let item = cx.read_clipboard(ClipboardKind::Standard);
        item.and_then(|item| item.text())
    });
    assert_eq!(copied, Some(code));
}
