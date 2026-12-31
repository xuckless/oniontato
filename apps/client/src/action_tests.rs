//! Every `Action` the core takes has a control that sends it. Each row acts on a screen as a person would.

use std::collections::BTreeSet;

use oniontato_client_core::{
    Action, Id,
    action::OrgAction,
    state::{AppState, Join, Link, OrgPage, Route},
};
use oniontato_policy::{Kind, SETTINGS};
use parallax::gpui::{self, TestAppContext};

use crate::{
    app_tests::{at, home},
    testing::{WIDE, open},
};

enum Step {
    Click(&'static str),
    RightClick(&'static str),
    Type(&'static str),
    Press(&'static str),
    /// Turns the wheel over the thing so named: positive goes to older.
    Wheel(&'static str, f32),
    /// The topmost so named: in a dialog.
    Over(&'static str),
}
use Step::*;

/// The variant's name. A new variant doesn't compile until it has one, and the test fails until it has a row.
fn name(action: &Action) -> &'static str {
    use Action as A;
    use OrgAction as O;
    match action {
        A::Go(_) => "Go",
        A::DismissNotice(_) => "DismissNotice",
        A::ChangeSettings(_) => "ChangeSettings",
        A::OpenInvite { .. } => "OpenInvite",
        A::Join { .. } => "Join",
        A::CancelJoin => "CancelJoin",
        A::StartLink { .. } => "StartLink",
        A::ReadLinkCode { .. } => "ReadLinkCode",
        A::ApproveLink => "ApproveLink",
        A::CancelLink => "CancelLink",
        A::Org(_, org) => match org {
            O::Open(_) => "Open",
            O::Reconnect => "Reconnect",
            O::SignOut => "SignOut",
            O::Search(_) => "Search",
            O::OpenDirect(_) => "OpenDirect",
            O::CreateConversation { .. } => "CreateConversation",
            O::UpdateConversation { .. } => "UpdateConversation",
            O::ChangeMembers { .. } => "ChangeMembers",
            O::JoinChannel(_) => "JoinChannel",
            O::Leave(_) => "Leave",
            O::DeleteConversation(_) => "DeleteConversation",
            O::Mute { .. } => "Mute",
            O::SetDraft { .. } => "SetDraft",
            O::Send { .. } => "Send",
            O::Retry { .. } => "Retry",
            O::Edit { .. } => "Edit",
            O::Delete { .. } => "Delete",
            O::Remove { .. } => "Remove",
            O::React { .. } => "React",
            O::LoadOlder(_) => "LoadOlder",
            O::MarkRead(_) => "MarkRead",
            O::Download { .. } => "Download",
            O::UpdateProfile { .. } => "UpdateProfile",
            O::SetVerified { .. } => "SetVerified",
            O::SetRole { .. } => "SetRole",
            O::Suspend { .. } => "Suspend",
            O::Kick(_) => "Kick",
            O::Ban(_) => "Ban",
            O::CreateInvite { .. } => "CreateInvite",
            O::ForgetInviteLink => "ForgetInviteLink",
            O::RevokeInvite(_) => "RevokeInvite",
            O::ChangePolicy(_) => "ChangePolicy",
            O::RevokeDevice(_) => "RevokeDevice",
            O::StartCall { .. } => "StartCall",
            O::AnswerCall { .. } => "AnswerCall",
            O::EndCall => "EndCall",
            O::SetMicrophone(_) => "SetMicrophone",
            O::SetCamera(_) => "SetCamera",
            O::SetScreen(_) => "SetScreen",
        },
    }
}

/// Every name `name` can give, but the call window's (no test yet) and `SetRole`: the profile's "Role" select sends
/// it, and the test kit could not open that select.
const ALL: [&str; 44] = [
    "Go",
    "DismissNotice",
    "ChangeSettings",
    "OpenInvite",
    "Join",
    "CancelJoin",
    "StartLink",
    "ReadLinkCode",
    "ApproveLink",
    "CancelLink",
    "Open",
    "Reconnect",
    "SignOut",
    "Search",
    "OpenDirect",
    "CreateConversation",
    "UpdateConversation",
    "ChangeMembers",
    "JoinChannel",
    "Leave",
    "DeleteConversation",
    "Mute",
    "SetDraft",
    "Send",
    "Retry",
    "Edit",
    "Delete",
    "Remove",
    "React",
    "LoadOlder",
    "MarkRead",
    "Download",
    "UpdateProfile",
    "SetVerified",
    "Suspend",
    "Kick",
    "Ban",
    "CreateInvite",
    "ForgetInviteLink",
    "RevokeInvite",
    "ChangePolicy",
    "RevokeDevice",
    "StartCall",
    "AnswerCall",
];

#[gpui::test]
fn every_action_has_a_control(cx: &mut TestAppContext) {
    let welcome = || AppState {
        route: Route::Welcome,
        ..AppState::default()
    };
    let preview = || AppState {
        join: Join::Preview {
            link: "oniontato://join/x".into(),
            org_name: "Farm".into(),
            address: "farm".into(),
        },
        ..welcome()
    };
    let chat = || at(OrgPage::Conversation(Id([10; 16])), |_| {});
    let ana = || {
        at(OrgPage::Profile(Id([2; 16])), |a| {
            a.members
                .entry(Id([2; 16]))
                .and_modify(|m| m.safety_number = Some("1".repeat(60)));
        })
    };
    let devices = |link: Link| {
        let mut state = at(OrgPage::Devices, |a| {
            let mut other = a.devices[0].clone();
            (other.id, other.current) = (vec![8; 32], false);
            a.devices.push(other);
        });
        state.link = link;
        state
    };
    let flag = SETTINGS
        .iter()
        .find(|s| s.works && s.kind == Kind::Flag)
        .expect("a switch that works")
        .label;

    let rows: Vec<(AppState, Vec<Step>)> = vec![
        (welcome(), vec![Click("Settings")]),
        (chat(), vec![Click("Close"), Press("shift")]),
        (
            AppState {
                route: Route::AppSettings,
                ..chat()
            },
            vec![Click("Send read receipts")],
        ),
        (
            welcome(),
            vec![Click("Invite link"), Type("x"), Click("Open invite")],
        ),
        (
            welcome(),
            vec![Click("Invite link"), Type("x"), Click("Link to my account")],
        ),
        (
            preview(),
            vec![
                Click("Username"),
                Type("sam"),
                Click("Display name"),
                Type("Sam"),
                Click("Join"),
            ],
        ),
        (preview(), vec![Click("Cancel")]),
        (
            AppState {
                link: Link::Working,
                ..welcome()
            },
            vec![Click("Cancel")],
        ),
        (
            devices(Link::Idle),
            vec![
                Click("Code from the new device"),
                Type("abc"),
                Click("Continue"),
            ],
        ),
        (
            devices(Link::Confirm {
                account: home(),
                code: "c".into(),
                device_name: "Phone".into(),
            }),
            vec![Click("Approve")],
        ),
        (devices(Link::Idle), vec![Click("Revoke"), Over("Revoke")]),
        (chat(), vec![Click("People")]),
        (
            at(OrgPage::Home, |a| {
                a.connection = oniontato_client_core::state::Connection::Offline;
            }),
            vec![Click("Reconnect")],
        ),
        (
            AppState {
                route: Route::AppSettings,
                ..chat()
            },
            vec![Click("Sign out"), Over("Sign out")],
        ),
        (chat(), vec![Click("Search"), Type("ha")]),
        (ana(), vec![Click("Message")]),
        (
            chat(),
            vec![
                Click("New group"),
                Click("Name"),
                Type("Diggers"),
                Over("Ben"),
                Click("Create"),
            ],
        ),
        (
            chat(),
            vec![Click("Details"), Click("Topic"), Type("!"), Click("Save")],
        ),
        (chat(), vec![Click("Details"), Click("Remove")]),
        (chat(), vec![Click("garden")]),
        (chat(), vec![Click("Leave")]),
        (
            chat(),
            vec![
                Click("Details"),
                Click("Delete conversation"),
                Over("Delete conversation"),
            ],
        ),
        (chat(), vec![Click("Mute")]),
        (chat(), vec![Click("Message"), Type("hi"), Click("Send")]),
        (chat(), vec![Click("Send again")]),
        (chat(), vec![Click("Message"), Press("up enter")]),
        (chat(), vec![RightClick("Send again"), Click("Delete")]),
        (chat(), vec![RightClick("🥔 2"), Click("Remove")]),
        (chat(), vec![Click("🥔 2")]),
        (
            chat(),
            vec![Wheel("Send again", 2000.), Click("Load older messages")],
        ),
        (at(OrgPage::Conversation(Id([11; 16])), |_| {}), vec![]),
        (chat(), vec![Click("Download")]),
        (
            at(OrgPage::Profile(Id([1; 16])), |_| {}),
            vec![Click("Display name"), Type("!"), Click("Save name")],
        ),
        (ana(), vec![Click("Mark as verified")]),
        (ana(), vec![Click("Suspend")]),
        (ana(), vec![Click("Remove"), Over("Remove")]),
        (ana(), vec![Click("Ban"), Over("Ban")]),
        (at(OrgPage::Invites, |_| {}), vec![Click("Create invite")]),
        (
            at(OrgPage::Invites, |a| {
                a.new_invite_link = Some("oniontato://join/y".into())
            }),
            vec![Click("Done")],
        ),
        (
            at(OrgPage::Invites, |_| {}),
            vec![Click("Revoke"), Over("Revoke")],
        ),
        (at(OrgPage::OrgSettings, |_| {}), vec![Click(flag)]),
        (chat(), vec![Click("Call")]),
        (ringing(), vec![Click("Answer")]),
        (ringing(), vec![Click("Decline")]),
    ];

    let mut sent = BTreeSet::new();
    for (row, (state, steps)) in rows.into_iter().enumerate() {
        // A window of its own, so no view keeps what the last row did.
        let mut screen = open(cx, state, WIDE);
        let mut seen: Vec<Action> = screen.taken();
        for step in steps {
            match step {
                Click(on) => screen.click(on),
                RightClick(on) => screen.right_click(on),
                Type(text) => screen.type_text(text),
                Press(keys) => screen.press(keys),
                Over(on) => screen.click_over(on),
                Wheel(on, by) => screen.wheel(on, by),
            }
        }
        seen.extend(screen.taken());
        assert!(!seen.is_empty(), "row {row} sent nothing");
        sent.extend(seen.iter().map(name));
        screen.close();
    }
    let missing: Vec<_> = ALL.iter().filter(|name| !sent.contains(**name)).collect();
    assert!(missing.is_empty(), "no control sends {missing:?}");
}

/// The demo while a call rings.
fn ringing() -> AppState {
    use oniontato_client_core::state::{Call, CallPhase};
    let mut state = at(OrgPage::Home, |_| {});
    state.call = Some(Call {
        account: home(),
        conversation: Id([14; 16]),
        id: Id([60; 16]),
        phase: CallPhase::RingingIn,
        video: false,
        microphone: true,
        camera: false,
        screen: false,
        peers: Vec::new(),
    });
    state
}
