//! Forms. The org settings keep what is being typed, commit it on Enter or when the field is left and follow the
//! server where nothing is typed; selects work by key.

use std::sync::Arc;

use oniontato_client_core::{
    Action, Id,
    action::OrgAction,
    state::{AppState, Notice, OrgPage, Role},
};
use oniontato_policy::{Kind, Policy, SETTINGS, Value, keys};
use parallax::gpui::{self, TestAppContext};

use crate::{
    app_tests::{at, home},
    testing::{
        Core as _, Screen,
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
        screen.tall();
        steps.iter().for_each(|step| screen.act(step));
        assert_eq!(screen.taken(), sent, "{what}");
        screen.close();
    }
}

#[gpui::test]
fn leaving_the_page_commits(cx: &mut TestAppContext) {
    let mut screen = open(cx, settings(&[]), WIDE);
    screen.tall();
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
    screen.tall();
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
    screen.tall();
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

/// Every page scrolls, and a scroll view takes the arrow keys for itself unless a select claims them back. A
/// select's list is painted, so a test chooses by key.
#[gpui::test]
fn a_select_on_a_page_is_worked_with_the_keys(cx: &mut TestAppContext) {
    let policy = |key: &str, value: &str| {
        let changes = vec![(key.to_owned(), Value::Text(value.into()))];
        Action::Org(home(), OrgAction::ChangePolicy(changes))
    };
    let ana = Id([2; 16]);
    let role = |role| Action::Org(home(), OrgAction::SetRole { member: ana, role });
    let rows = [
        (
            OrgPage::OrgSettings,
            "Who may invite",
            "up",
            policy(keys::JOINING_WHO_MAY_INVITE, "owner"),
        ),
        (
            OrgPage::OrgSettings,
            "Who may invite",
            "end",
            policy(keys::JOINING_WHO_MAY_INVITE, "everyone"),
        ),
        (OrgPage::Profile(ana), "Role", "up", role(Role::Moderator)),
        (OrgPage::Profile(ana), "Role", "home", role(Role::Guest)),
    ];
    for (page, select, key, sent) in rows {
        let mut screen = open(cx, at(page, |_| {}), WIDE);
        screen.click(select);
        screen.press(key);
        screen.press("enter");
        assert_eq!(screen.taken(), [sent], "{select} {key}");
        screen.close();
    }
}

/// The timers offered follow the org's limits, also while the panel is open.
#[gpui::test]
fn a_timer_is_the_one_its_label_says_after_the_limits_change(cx: &mut TestAppContext) {
    let general = Id([10; 16]);
    let chat = |shortest| {
        at(OrgPage::Conversation(general), |a| {
            let mut policy = Policy::default();
            let value = Value::Number(shortest);
            let set = policy.set(keys::MESSAGES_DISAPPEAR_MIN_MS, value);
            assert_eq!(set, Ok(()));
            a.policy = Arc::new(policy);
        })
    };
    let mut screen = open(cx, chat(60_000), WIDE);
    screen.click("Details");
    screen.show(chat(3_600_000));
    screen.draw();
    screen.click("Messages vanish after");
    // The last of what is offered now. A list left over from before has one row more, and its last means nothing.
    for key in ["end", "enter"] {
        screen.press(key);
    }
    let sent = OrgAction::UpdateConversation {
        conversation: general,
        name: None,
        topic: None,
        announcement: None,
        disappear_after_ms: Some(90 * 86_400_000),
    };
    assert_eq!(screen.taken(), [Action::Org(home(), sent)]);
}

/// The org's refusal arrives as a problem and no new policy.
#[gpui::test]
fn a_refused_change_shows_the_org_s_value_again(cx: &mut TestAppContext) {
    let flag = SETTINGS
        .iter()
        .find(|s| s.works && s.kind == Kind::Flag)
        .expect("a switch that works")
        .label;
    // A typed setting, a switch and a choice: the control and what is done to it.
    let rows: [(&str, &[Step]); 3] = [
        (TTL, &[Click(TTL), Type("0"), Press("enter")]),
        (flag, &[Click(flag)]),
        (
            "Who may invite",
            &[Click("Who may invite"), Press("up"), Press("enter")],
        ),
    ];
    for (control, steps) in rows {
        let holds = |screen: &mut Screen| {
            let nodes = screen.nodes();
            let node = nodes
                .iter()
                .find(|node| node.label() == Some(control))
                .expect("the control");
            format!("{:?} {:?}", node.value(), node.toggled())
        };
        let mut screen = open(cx, settings(&[]), WIDE);
        screen.tall();
        let before = holds(&mut screen);
        steps.iter().for_each(|step| screen.act(step));
        assert_eq!(screen.taken().len(), 1, "{control}");
        assert_ne!(holds(&mut screen), before, "{control}: what was asked for");
        let mut refused = settings(&[]);
        refused.notices_made += 1;
        refused.notices.push(Notice {
            id: refused.notices_made,
            text: "Your role does not allow this.".into(),
            problem: true,
        });
        screen.show(refused);
        screen.draw();
        assert_eq!(holds(&mut screen), before, "{control}: what the org has");
        assert_eq!(screen.taken(), [], "{control}");
        screen.close();
    }
}
