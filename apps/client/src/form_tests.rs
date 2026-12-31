//! The org settings form keeps what is being typed, commits it on Enter or when the field is left, and follows the
//! server where nothing is typed.

use std::sync::Arc;

use oniontato_client_core::{
    Action,
    action::OrgAction,
    state::{AppState, OrgPage},
};
use oniontato_policy::{Policy, Value, keys};
use parallax::gpui::{self, TestAppContext};

use crate::{
    app_tests::{at, home},
    testing::{
        Step::{self, *},
        WIDE, open,
    },
};

/// The fields' names, as the form says them.
const TTL: &str = "Invite lifetime (hours)";
const MEMBERS: &str = "Maximum members";

fn settings(changes: &[(&str, i64)]) -> AppState {
    at(OrgPage::OrgSettings, |a| {
        let mut policy = Policy::default();
        for (key, value) in changes {
            let set = policy.set(key, Value::Number(*value));
            assert_eq!(set, Ok(()), "{key}");
        }
        a.policy = Arc::new(policy);
    })
}

fn changed(key: &str, value: i64) -> Action {
    let changes = vec![(key.to_owned(), Value::Number(value))];
    Action::Org(home(), OrgAction::ChangePolicy(changes))
}

#[gpui::test]
fn typed_settings_commit_on_enter_or_on_leaving(cx: &mut TestAppContext) {
    let ttl = |value| vec![changed(keys::JOINING_INVITE_TTL_HOURS, value)];
    // What is done on the defaults (168 hours, no member limit) and what is sent.
    let rows: [(&str, &[Step], Vec<Action>); 5] = [
        ("typing alone", &[Click(TTL), Type("0")], vec![]),
        ("enter", &[Click(TTL), Type("0"), Press("enter")], ttl(1680)),
        (
            "another field",
            &[Click(TTL), Type("0"), Click(MEMBERS)],
            ttl(1680),
        ),
        (
            "left untouched",
            &[Click(TTL), Click(MEMBERS), Press("enter")],
            vec![],
        ),
        (
            "twice",
            &[
                Click(TTL),
                Type("0"),
                Press("enter"),
                Press("enter"),
                Click(MEMBERS),
            ],
            ttl(1680),
        ),
    ];
    for (what, steps, sent) in rows {
        let mut screen = open(cx, settings(&[]), WIDE);
        steps.iter().for_each(|step| screen.act(step));
        assert_eq!(screen.taken(), sent, "{what}");
        screen.close();
    }
}

#[gpui::test]
fn leaving_the_page_commits(cx: &mut TestAppContext) {
    let mut screen = open(cx, settings(&[]), WIDE);
    screen.click(TTL);
    screen.type_text("0");
    screen.show(at(OrgPage::People, |_| {}));
    screen.draw();
    assert_eq!(
        screen.taken(),
        [changed(keys::JOINING_INVITE_TTL_HOURS, 1680)]
    );
}

#[gpui::test]
fn a_refused_value_is_kept_and_explained(cx: &mut TestAppContext) {
    let refusal = Policy::default()
        .set(keys::JOINING_INVITE_TTL_HOURS, Value::Text("168x".into()))
        .err()
        .map(|problem| problem.to_string())
        .expect("letters are no number");
    let mut screen = open(cx, settings(&[]), WIDE);
    screen.click(TTL);
    screen.type_text("x");
    screen.press("enter");
    assert_eq!(screen.taken(), []);
    assert!(screen.says(&refusal), "{refusal}: {:#?}", screen.words());
    assert!(screen.says("168x"), "the draft stays");
    screen.press("backspace enter");
    assert!(!screen.says(&refusal), "gone with the mistake");
    assert_eq!(screen.taken(), [], "back to what is stored");
}

#[gpui::test]
fn new_values_from_the_org_take_neither_focus_nor_draft(cx: &mut TestAppContext) {
    let mut screen = open(cx, settings(&[]), WIDE);
    screen.click(MEMBERS);
    screen.type_text("4");
    screen.show(settings(&[
        (keys::JOINING_INVITE_TTL_HOURS, 24),
        (keys::JOINING_MAX_MEMBERS, 9),
    ]));
    screen.draw();
    assert!(screen.says("24"), "a field nobody typed in follows");
    assert!(screen.says("04"), "the draft stays: {:#?}", screen.words());
    screen.type_text("2");
    screen.press("enter");
    assert_eq!(screen.taken(), [changed(keys::JOINING_MAX_MEMBERS, 42)]);

    // Focused but untouched: it follows, and leaving it sends nothing back.
    screen.show(settings(&[(keys::JOINING_MAX_MEMBERS, 77)]));
    screen.draw();
    assert!(screen.says("77"), "{:#?}", screen.words());
    screen.click(TTL);
    assert_eq!(screen.taken(), []);
}
