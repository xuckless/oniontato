//! Every route in every state it can be in renders, wide and narrow, and offers a way on.

use std::sync::Arc;

use oniontato_client_core::{
    AccountId, Action, Id, fixtures,
    state::{Account, AppState, Connection, Join, Link, OrgPage, Privacy, Route},
};
use oniontato_policy::{Value, keys};
use oniontato_ui_kit::text::READABLE_WARNING;
use parallax::gpui::{self, TestAppContext};

use crate::testing::{NARROW, WIDE, open};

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
}
