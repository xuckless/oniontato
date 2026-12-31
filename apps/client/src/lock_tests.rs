//! The app lock: getting into an org that asks for a PIN, and a locked app showing nothing.

use std::sync::Arc;

use oniontato_client_core::{
    Action, Id,
    state::{AppState, Lock, OrgPage},
};
use oniontato_policy::{Value, keys};
use parallax::gpui::{self, TestAppContext};

use crate::{
    app_tests::at,
    testing::{
        Core as _, Screen,
        Step::{self, *},
        WIDE, open,
    },
};

/// What only the org itself would show.
const ORG_S_OWN: [&str; 3] = ["announcements", "garden", "Send again"];

fn shows_nothing_of_the_org(screen: &mut Screen) {
    for own in ORG_S_OWN {
        assert!(!screen.says(own), "{own}: {:#?}", screen.words());
    }
}

/// The demo at a conversation of an org that requires a PIN, with the lock as given.
fn demanding(lock: Lock) -> AppState {
    let mut state = at(OrgPage::Conversation(Id([10; 16])), |a| {
        Arc::make_mut(&mut a.policy)
            .set(keys::SECURITY_APP_LOCK, Value::Flag(true))
            .expect("a flag");
    });
    state.lock = lock;
    // The demo's toast would lie over the form.
    state.notices.clear();
    state
}

fn set_pin(new: &str) -> Action {
    Action::SetPin {
        old: String::new(),
        new: new.into(),
    }
}

#[gpui::test]
fn a_person_gets_in_from_an_org_that_requires_a_pin(cx: &mut TestAppContext) {
    let mut screen = open(cx, demanding(Lock::Off), WIDE);
    assert!(screen.says("asks for a PIN"));
    shows_nothing_of_the_org(&mut screen);

    // Two PINs that differ send nothing.
    for step in [
        Click("New PIN"),
        Type("2468"),
        Click("New PIN again"),
        Type("246"),
    ] {
        screen.act(&step);
    }
    screen.click("Set PIN");
    assert!(screen.says("The two PINs differ."));
    assert_eq!(screen.taken(), []);

    screen.click("New PIN again");
    screen.type_text("8");
    screen.click("Set PIN");
    assert_eq!(screen.taken(), [set_pin("2468")]);

    // As the core says once it has kept it.
    screen.show(demanding(Lock::Open));
    screen.draw();
    for own in ["announcements", "garden"] {
        assert!(screen.says(own), "{own}: {:#?}", screen.words());
    }
}

#[gpui::test]
fn a_locked_app_shows_nothing_and_takes_the_pin(cx: &mut TestAppContext) {
    let mut screen = open(cx, demanding(Lock::Open), WIDE);
    screen.click("Privacy and retention");
    // The core drops the orgs on locking; nothing of them is drawn even if a state still held them.
    screen.show(demanding(Lock::Locked));
    screen.draw();
    assert!(screen.says("Oniontato is locked"));
    shows_nothing_of_the_org(&mut screen);
    for gone in [
        "Privacy and retention",
        "How long this org keeps things",
        "Settings",
    ] {
        assert!(!screen.says(gone), "{gone}: {:#?}", screen.words());
    }
    screen.press("ctrl-k");
    assert!(!screen.says("Search conversations"), "no palette");

    for step in [Click("PIN"), Type("2468"), Press("enter")] {
        screen.act(&step);
    }
    assert_eq!(screen.taken(), [Action::Unlock { pin: "2468".into() }]);
    // And no PIN stays in the field.
    screen.click("Unlock");
    assert_eq!(screen.taken(), []);
}

#[gpui::test]
fn the_pin_is_changed_removed_and_locked_from_settings(cx: &mut TestAppContext) {
    let settings = || {
        let mut state = demanding(Lock::Open);
        state.route = oniontato_client_core::state::Route::AppSettings;
        state
    };
    let change = |old: &str, new: &str| Action::SetPin {
        old: old.into(),
        new: new.into(),
    };
    let rows: [(&[Step], Action); 4] = [
        (
            &[
                Click("Current PIN"),
                Type("1111"),
                Click("New PIN"),
                Type("2222"),
                Click("New PIN again"),
                Type("2222"),
                Click("Change PIN"),
            ],
            change("1111", "2222"),
        ),
        (
            &[Click("Current PIN"), Type("1111"), Click("Remove PIN")],
            change("1111", ""),
        ),
        (&[Click("Lock now")], Action::Lock),
        // The band's button.
        (&[Click("Lock")], Action::Lock),
    ];
    for (row, (steps, sent)) in rows.into_iter().enumerate() {
        let mut screen = open(cx, settings(), WIDE);
        screen.tall();
        steps.iter().for_each(|step| screen.act(step));
        assert_eq!(screen.taken(), [sent], "row {row}");
        screen.close();
    }
}
