//! Every route in every state it can be in renders, wide and narrow, and offers a way on.

use std::sync::Arc;

use oniontato_client_core::{
    AccountId, Action, Id, fixtures,
    state::{
        Account, AppState, Connection, ConversationKind, Join, Keeps, Link, Member, Membership,
        OrgPage, Privacy, RecoveryWarning, Role, Route,
    },
};
use oniontato_policy::{Value, keys};
use oniontato_ui_kit::text::{KIT_RESTORE, READABLE_WARNING, SESSION_ONLY};
use parallax::gpui::{self, TestAppContext};
use parallax_permissions::PermissionAnswer;

use crate::{
    action_tests::administered,
    app::{Boot, Front},
    shell::Permitted,
    testing::{Core as _, NARROW, WIDE, open, open_view},
};

type Condition = fn(&mut Account);

pub fn home() -> AccountId {
    AccountId([1; 16])
}

/// The demo, at `page` of its first org, after `change`.
pub fn at(page: OrgPage, change: impl FnOnce(&mut Account)) -> AppState {
    let mut state = fixtures::demo();
    state.route = Route::Org {
        account: home(),
        page,
    };
    change(Arc::make_mut(&mut state.accounts[0]));
    state
}

#[gpui::test]
fn every_route_renders_in_every_state(cx: &mut TestAppContext) {
    let general = Id([10; 16]);
    let pages = [
        OrgPage::Home,
        OrgPage::Conversation(general),
        OrgPage::Conversation(Id([11; 16])),
        OrgPage::Conversation(Id([12; 16])),
        OrgPage::Conversation(Id([13; 16])),
        OrgPage::Conversation(Id([14; 16])),
        OrgPage::Conversation(Id([99; 16])),
        OrgPage::Profile(Id([1; 16])),
        OrgPage::Profile(Id([2; 16])),
        OrgPage::Profile(Id([3; 16])),
        OrgPage::Profile(Id([99; 16])),
        OrgPage::People,
        OrgPage::Reports,
        OrgPage::Devices,
        OrgPage::Invites,
        OrgPage::OrgSettings,
    ];
    let conditions: [(&str, Condition); 5] = [
        ("as it is", |_| {}),
        ("empty", |a| {
            a.members.retain(|id, _| *id == a.me);
            a.conversations.clear();
            a.timelines.clear();
            a.devices.clear();
            a.invites.clear();
        }),
        ("loading", |a| {
            a.connection = Connection::Connecting;
            a.timelines.clear();
        }),
        ("offline", |a| {
            a.connection = Connection::Offline;
            a.timelines.clear();
        }),
        ("refused", |a| {
            a.connection = Connection::Refused {
                message: "You were removed.".into(),
            };
        }),
    ];
    let mut screen = open(cx, fixtures::demo(), WIDE);
    let mut states: Vec<AppState> = Vec::new();
    for page in &pages {
        for (_, condition) in conditions {
            states.push(at(page.clone(), condition));
        }
    }
    let outside = |route: Route, link: Link, join: Join| AppState {
        route,
        link,
        join,
        ..fixtures::demo()
    };
    for route in [Route::Welcome, Route::AppSettings] {
        for link in [
            Link::Idle,
            Link::Showing {
                code: "oniontato-link:abc".into(),
                expires_at: 0,
            },
            Link::Confirm {
                account: home(),
                code: "c".into(),
                device_name: "Phone".into(),
            },
            Link::Working,
            Link::Done,
            Link::Failed {
                message: "No.".into(),
            },
        ] {
            states.push(outside(route.clone(), link, Join::Idle));
        }
        for join in [
            Join::Preview {
                link: "l".into(),
                org_name: "Farm".into(),
                address: "a".into(),
                rules: String::new(),
                welcome: String::new(),
                waits: false,
                problem: None,
            },
            Join::Working,
            Join::Failed {
                message: "No.".into(),
            },
        ] {
            states.push(outside(route.clone(), Link::Idle, join));
        }
    }
    states.push(AppState::default());
    for width in [WIDE, NARROW] {
        screen.cx.simulate_resize(parallax::gpui::size(
            parallax::prelude::px(width),
            parallax::prelude::px(700.),
        ));
        for state in &states {
            let what = format!("{:?} {:?} {:?}", state.route, state.link, state.join);
            screen.show(state.clone());
            assert!(!screen.words().is_empty(), "{what}");
        }
    }
}

#[gpui::test]
fn settings_can_be_reached_and_left_before_any_org(cx: &mut TestAppContext) {
    let mut screen = open(cx, AppState::default(), NARROW);
    for (click, route) in [
        ("Settings", Route::AppSettings),
        ("Join an org", Route::Welcome),
    ] {
        screen.click(click);
        assert_eq!(screen.taken(), [Action::Go(route.clone())], "{click}");
        screen.show(AppState {
            route,
            ..AppState::default()
        });
    }
}

#[gpui::test]
fn what_is_protected_is_said_where_it_matters(cx: &mut TestAppContext) {
    let readable = Id([11; 16]);
    let mut screen = open(cx, at(OrgPage::Conversation(readable), |_| {}), WIDE);
    assert!(
        screen.says(READABLE_WARNING),
        "before writing in a server-readable channel"
    );
    screen.show(at(OrgPage::Conversation(Id([10; 16])), |_| {}));
    assert!(!screen.says(READABLE_WARNING), "not in an encrypted one");
    screen.click("Privacy and retention");
    for line in [
        "Files on the server: 30 days",
        "Access log with IP addresses: not recorded",
        "other members, who then see your IP address",
    ] {
        assert!(screen.says(line), "{line}: {:#?}", screen.words());
    }
}

#[gpui::test]
fn notifications_say_no_more_than_allowed(cx: &mut TestAppContext) {
    // The org's setting, the person's two switches, and what is posted.
    let named = "announcements · Potato Farm";
    let rows = [
        ("full", true, Privacy::Standard, named, "@sam secret"),
        ("full", false, Privacy::Standard, named, "New message"),
        ("full", true, Privacy::Private, named, "New message"),
        ("sender", true, Privacy::Standard, named, "New message"),
        (
            "hidden",
            true,
            Privacy::Standard,
            "Oniontato",
            "New message",
        ),
    ];
    let state = |org: &str, show: bool, privacy, unread| {
        let mut state = at(OrgPage::Home, |a| {
            let mut policy = (*a.policy).clone();
            let value = Value::Text(org.into());
            assert!(policy.set(keys::SECURITY_NOTIFICATION_TEXT, value).is_ok());
            a.policy = Arc::new(policy);
            let conversation = a.conversations.iter_mut().find(|c| c.id == Id([11; 16]));
            if let Some(c) = conversation {
                c.unread = unread;
                if let Some(last) = &mut c.last_message {
                    last.text = "@sam secret".into();
                }
            }
        });
        state.settings.notifications_show_text = show;
        state.settings.privacy = privacy;
        state
    };
    let mut screen = open(cx, fixtures::demo(), WIDE);
    for (unread, (org, show, privacy, title, body)) in (4..).zip(rows) {
        screen.show(state(org, show, privacy, unread));
        let posted = screen.cx.platform().shown_system_notifications();
        let last = posted.last().map(|n| (n.title.as_ref(), n.body.as_ref()));
        assert_eq!(last, Some((title, body)), "{org} {show} {privacy:?}");
    }
    // Being read in the window in front: nothing is posted.
    let open_there = |unread| {
        let mut state = state("full", true, Privacy::Standard, unread);
        state.route = Route::Org {
            account: home(),
            page: OrgPage::Conversation(Id([11; 16])),
        };
        state
    };
    screen.show(open_there(20));
    screen.draw();
    let posted = screen.cx.platform().shown_system_notifications().len();
    screen.show(open_there(21));
    assert_eq!(
        screen.cx.platform().shown_system_notifications().len(),
        posted
    );
}

/// The member panel offers exactly what the server would let this person do (`RIGHTS` in its conversations.rs).
#[gpui::test]
fn conversation_controls_follow_the_rights(cx: &mut TestAppContext) {
    use ConversationKind::{Channel, Direct, Group};
    // The kind and the person's role there; may they change its settings, add, remove, delete.
    let rows = [
        (Direct, Role::Member, [true, false, false, true]),
        (Group, Role::Member, [true, true, false, false]),
        (Group, Role::Moderator, [true, true, false, false]),
        (Group, Role::Admin, [true, true, true, true]),
        (Group, Role::Owner, [true, true, true, true]),
        (Channel, Role::Member, [false; 4]),
        (Channel, Role::Moderator, [false; 4]),
        (Channel, Role::Admin, [true; 4]),
        (Channel, Role::Owner, [true; 4]),
    ];
    let general = Id([10; 16]);
    for (kind, role, rights) in rows {
        let state = at(OrgPage::Conversation(general), |a| {
            // Someone not in it yet, who could be added.
            let outsider = Member {
                id: Id([4; 16]),
                display_name: "Cara".into(),
                ..Member::default()
            };
            a.members.insert(outsider.id, outsider);
            for c in a.conversations.iter_mut().filter(|c| c.id == general) {
                (c.kind, c.my_role, c.membership) = (kind, role, Membership::Joined);
            }
        });
        let mut screen = open(cx, state, WIDE);
        screen.click("Details");
        let words = screen.words();
        let offered = [
            "Messages vanish after",
            "Add",
            "Remove",
            "Delete conversation",
        ]
        .map(|control| words.iter().any(|word| word == control));
        assert_eq!(offered, rights, "{kind:?} {role:?}");
        screen.close();
    }
}

#[gpui::test]
fn linking_can_be_refused_and_says_why(cx: &mut TestAppContext) {
    let failed = Link::Failed {
        message: "That code has already been used.".into(),
    };
    let asked = |account| Link::Confirm {
        account,
        code: "c".into(),
        device_name: "Phone".into(),
    };
    let devices = |link: &Link| AppState {
        link: link.clone(),
        ..at(OrgPage::Devices, |_| {})
    };
    let welcome = |link: &Link| AppState {
        route: Route::Welcome,
        link: link.clone(),
        ..AppState::default()
    };
    let away = AccountId([2; 16]);
    // What is on screen, the way out, and what must be said before taking it.
    let rows = [
        (devices(&failed), "Try again", "already been used"),
        (welcome(&failed), "Try again", "already been used"),
        (
            devices(&asked(home())),
            "Cancel",
            "Let “Phone” into your account?",
        ),
    ];
    for (state, way_out, says) in rows {
        let mut screen = open(cx, state, WIDE);
        assert!(screen.says(says), "{says}: {:#?}", screen.words());
        screen.click(way_out);
        assert_eq!(screen.taken(), [Action::CancelLink], "{says}");
        screen.close();
    }
    // A code another org is being asked about can't be approved here.
    let mut screen = open(cx, devices(&asked(away)), WIDE);
    assert!(!screen.says("Approve"), "{:#?}", screen.words());
}

/// What is offered only where it can work, and the hours the server itself gives.
#[gpui::test]
fn the_server_s_own_answers_show(cx: &mut TestAppContext) {
    // Saving and deleting are the org's to allow.
    let settings = |allowed: bool| {
        let mut state = at(OrgPage::Home, |_| {});
        for account in &mut state.accounts {
            let policy = Arc::make_mut(&mut Arc::make_mut(account).policy);
            for key in [keys::RETENTION_MEMBER_EXPORT, keys::RETENTION_MEMBER_DELETE] {
                policy.set(key, Value::Flag(allowed)).expect("a flag");
            }
        }
        state.route = Route::AppSettings;
        state
    };
    let mut screen = open(cx, settings(true), WIDE);
    for allowed in [true, false] {
        screen.show(settings(allowed));
        screen.draw();
        for control in ["Save a copy of my data", "Delete account"] {
            assert_eq!(screen.says(control), allowed, "{control}");
        }
    }

    // Only an upload still on its way can be cancelled: the demo's is of a message already sent.
    screen.show(at(OrgPage::Conversation(Id([10; 16])), |_| {}));
    screen.draw();
    assert!(!screen.says("Cancel upload"));

    screen.show(at(OrgPage::Conversation(Id([10; 16])), |a| {
        a.keeps = Keeps {
            backup_hours: 168,
            unfinished_upload_hours: 24,
        };
    }));
    screen.draw();
    screen.click("Privacy and retention");
    for line in [
        "in this server's backups for about 7 days while the server is running",
        "Uploads that are never finished are removed after 24 hours.",
    ] {
        assert!(screen.says(line), "{line}: {:#?}", screen.words());
    }
}

/// Joining or linking with nothing kept says what that costs, and asks for it.
#[gpui::test]
fn keeping_nothing_is_chosen_with_its_cost_said(cx: &mut TestAppContext) {
    let welcome = |join| AppState {
        route: Route::Welcome,
        join,
        ..AppState::default()
    };
    let preview = Join::Preview {
        link: "l".into(),
        org_name: "Farm".into(),
        address: "farm".into(),
        rules: "No slugs.".into(),
        welcome: "Hello.".into(),
        waits: true,
        problem: Some("That name is taken.".into()),
    };
    let mut screen = open(cx, welcome(preview), WIDE);
    screen.tall();
    for said in [
        "No slugs.",
        "Hello.",
        "An admin has to let you in",
        "That name is taken.",
        SESSION_ONLY,
    ] {
        assert!(screen.says(said), "{said}: {:#?}", screen.words());
    }
    for (field, typed) in [("Username", "sam"), ("Display name", "Sam")] {
        screen.click(field);
        screen.type_text(typed);
    }
    screen.click("Keep nothing on this computer");
    screen.click("Accept the rules and join");
    assert_eq!(
        screen.taken(),
        [Action::Join {
            link: "l".into(),
            username: "sam".into(),
            display_name: "Sam".into(),
            rules: "No slugs.".into(),
            session_only: true,
        }]
    );

    screen.show(welcome(Join::Idle));
    screen.draw();
    screen.click("Invite link");
    screen.type_text("l");
    screen.click("Link to my account");
    assert_eq!(
        screen.taken(),
        [Action::StartLink {
            invite: "l".into(),
            session_only: true,
        }]
    );

    // Nothing of such an org can be saved, so nothing offers to.
    let mut kept_nothing = at(OrgPage::Conversation(Id([10; 16])), |a| {
        a.session_only = true
    });
    screen.show(kept_nothing.clone());
    screen.draw();
    assert!(!screen.says("Download"), "{:#?}", screen.words());
    kept_nothing.route = Route::AppSettings;
    for account in &mut kept_nothing.accounts {
        Arc::make_mut(account).session_only = true;
    }
    screen.show(kept_nothing);
    screen.draw();
    assert!(!screen.says("Save a copy of my data"));
}

/// What an org says about its people and devices, and the level it asks for at least.
#[gpui::test]
fn what_the_org_says_of_people_and_devices_shows(cx: &mut TestAppContext) {
    let ana = Id([2; 16]);
    let said = |page: OrgPage| {
        let mut state = administered(page);
        let account = Arc::make_mut(&mut state.accounts[0]);
        account.members.entry(ana).and_modify(|m| {
            m.custom_role = Some(Id([70; 16]));
            m.leaves_at = Some(1_798_675_199_000);
        });
        account.devices[0].pending = true;
        Arc::make_mut(&mut account.policy)
            .set(keys::SECURITY_MIN_PRIVACY, Value::Text("private".into()))
            .expect("a choice");
        state
    };
    let mut screen = open(cx, said(OrgPage::People), WIDE);
    let rows: [(OrgPage, &[&str]); 4] = [
        (
            OrgPage::People,
            &["Moss (@moss) asks to join · Laptop", "Digger · access ends"],
        ),
        (OrgPage::Profile(ana), &["Digger · access ends"]),
        (OrgPage::Devices, &["Waiting for an admin to approve"]),
        (OrgPage::Invites, &["an admin decides"]),
    ];
    for (page, lines) in rows {
        screen.show(said(page.clone()));
        screen.draw();
        for line in lines {
            assert!(screen.says(line), "{page:?} {line}: {:#?}", screen.words());
        }
    }
    // The org's least level counts, whatever the person chose.
    screen.click("Privacy and retention");
    assert!(screen.says("don't see your IP address"));
}

/// What an admin and the person are told about recovery kits.
#[gpui::test]
fn what_is_said_about_recovery_kits_shows(cx: &mut TestAppContext) {
    let ana = Id([2; 16]);
    let state = |page: OrgPage, kit: bool| {
        let mut state = administered(page);
        let account = Arc::make_mut(&mut state.accounts[0]);
        account.members.entry(ana).and_modify(|m| {
            (m.suspended, m.kit_used) = (kit, kit);
        });
        account.join_requests[0].member = Some(ana);
        account.join_requests[0].recovery = kit;
        account.recoveries = vec![RecoveryWarning {
            device_id: vec![9; 32],
            device_name: "Stranger".into(),
            at: 0,
            pending: !kit,
        }];
        state
    };
    let mut screen = open(cx, state(OrgPage::People, true), WIDE);
    screen.tall();
    // What a page says, and whether only where a kit was used.
    for (page, line, with_kit) in [
        (OrgPage::Profile(ana), KIT_RESTORE, true),
        (
            OrgPage::People,
            "asks for a new device, with a recovery kit",
            true,
        ),
        // A request that waits can't be answered as one's own.
        (OrgPage::Home, "This was me", true),
        (OrgPage::Home, "Someone asks to sign in as you", false),
    ] {
        for kit in [true, false] {
            screen.show(state(page.clone(), kit));
            screen.draw();
            assert_eq!(
                screen.says(line),
                kit == with_kit,
                "{line}, {kit}: {:#?}",
                screen.words()
            );
        }
    }
}

/// macOS may ask the person before it hands out the key: there is a window that says what it waits for.
#[gpui::test]
fn the_window_is_there_before_the_app_has_started(cx: &mut TestAppContext) {
    let waiting = "Waiting for the system's keychain";
    // What starting came to, and what the window then says.
    type Row<'a> = (fn() -> Boot, &'a str);
    let rows: [Row; 3] = [
        (|| Boot::Waiting, waiting),
        (
            || Boot::Failed("The keychain refused.".into()),
            "Oniontato can't start",
        ),
        (|| Boot::Ready, "general"),
    ];
    for (came_to, says) in rows {
        let mut screen = open_view(cx, at(OrgPage::Home, |_| {}), WIDE, |window, cx| {
            cx.set_global(Boot::Waiting);
            Front::new(window, cx)
        });
        assert!(screen.says(waiting), "{:#?}", screen.words());
        screen.cx.update(|_, cx| cx.set_global(came_to()));
        screen.frames(2);
        assert!(screen.says(says), "{says}: {:#?}", screen.words());
        assert_eq!(screen.says(waiting), says == waiting);
        screen.close();
    }
}

#[gpui::test]
fn refused_notifications_are_said_in_the_settings(cx: &mut TestAppContext) {
    use PermissionAnswer as A;
    let rows = [
        (A::NotAsked, false),
        (A::Allowed, false),
        (A::Provisional, false),
        (A::Refused, true),
        (A::Blocked, true),
        (A::Restricted, true),
    ];
    let mut state = at(OrgPage::Home, |_| {});
    state.route = Route::AppSettings;
    let mut screen = open(cx, state, WIDE);
    for (answer, said) in rows {
        screen.cx.update(|_, cx| cx.set_global(Permitted(answer)));
        screen.frames(2);
        assert_eq!(
            screen.says("isn't letting Oniontato notify you"),
            said,
            "{answer:?}"
        );
    }
    screen.close();
}
