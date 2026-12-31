//! Cmd/Ctrl+K, Escape and Up, from wherever the focus is.

use oniontato_client_core::{Action, Id, action::OrgAction, state::OrgPage};
use parallax::gpui::{self, TestAppContext};

use crate::{
    app_tests::{at, home},
    testing::{
        Core as _,
        Step::{self, *},
        WIDE, open,
    },
};

const PALETTE: &str = if cfg!(target_os = "macos") {
    "cmd-k"
} else {
    "ctrl-k"
};

/// What is open or focused first, the key, what it sends, what it brings up and what it takes away.
type Row = (
    &'static str,
    &'static [Step],
    &'static str,
    Option<OrgAction>,
    Option<&'static str>,
    Option<&'static str>,
);

#[gpui::test]
fn keys_act_on_the_innermost_thing(cx: &mut TestAppContext) {
    let leave = || Some(OrgAction::Open(OrgPage::Home));
    // A line only the palette shows, one only the details panel shows and one only a message's menu shows.
    let (palette, details, menu) = ("general · Potato Farm", "Delete conversation", "Copy text");
    // The composer says what it is doing in plain text, which tests can't read; its Cancel button they can.
    let editing = "Cancel";
    let rows: [Row; 15] = [
        ("composer", &[], PALETTE, None, Some(palette), None),
        (
            "search",
            &[Click("Search")],
            PALETTE,
            None,
            Some(palette),
            None,
        ),
        (
            "details field",
            &[Click("Details"), Click("Topic")],
            PALETTE,
            None,
            Some(palette),
            None,
        ),
        (
            "palette",
            &[Press(PALETTE)],
            "escape",
            None,
            None,
            Some(palette),
        ),
        ("composer", &[], "escape", leave(), None, None),
        ("edit", &[Press("up")], "escape", None, None, Some(editing)),
        (
            "edit left",
            &[Press("up"), Press("escape")],
            "escape",
            leave(),
            None,
            None,
        ),
        (
            "details",
            &[Click("Details")],
            "escape",
            None,
            None,
            Some(details),
        ),
        (
            "details closed",
            &[Click("Details"), Press("escape")],
            "escape",
            leave(),
            None,
            None,
        ),
        (
            "details field",
            &[Click("Details"), Click("Topic")],
            "escape",
            None,
            None,
            Some(details),
        ),
        (
            "menu",
            &[RightClick("Send again")],
            "escape",
            None,
            None,
            Some(menu),
        ),
        (
            "dialog",
            &[Click("New group")],
            "escape",
            None,
            None,
            Some("Create"),
        ),
        ("empty composer", &[], "up", None, Some(editing), None),
        ("written composer", &[Type("hi")], "up", None, None, None),
        ("search", &[Click("Search")], "up", None, None, None),
    ];
    for (what, setup, key, sent, brings, takes) in rows {
        let what = format!("{what} + {key}");
        let mut screen = open(cx, at(OrgPage::Conversation(Id([10; 16])), |_| {}), WIDE);
        setup.iter().for_each(|step| screen.act(step));
        screen.taken();
        if let Some(line) = brings {
            assert!(!screen.says(line), "{what}: {line} before the key");
        }
        if let Some(line) = takes {
            assert!(
                screen.says(line),
                "{what}: {line} missing: {:#?}",
                screen.words()
            );
        }
        screen.press(key);
        let sent: Vec<_> = sent
            .map(|action| Action::Org(home(), action))
            .into_iter()
            .collect();
        assert_eq!(screen.taken(), sent, "{what}");
        if let Some(line) = brings {
            assert!(
                screen.says(line),
                "{what}: {line} missing: {:#?}",
                screen.words()
            );
        }
        if let Some(line) = takes {
            assert!(!screen.says(line), "{what}: {line} still there");
        }
        screen.close();
    }
}
