//! Every `Action` the core takes has a control that sends it. Each row acts on a screen as a person would.

use std::collections::BTreeSet;

use oniontato_client_core::{
    Action, Id,
    action::OrgAction,
    state::{AppState, CallPhase, Join, Link, OrgPage, Route},
};
use oniontato_policy::{Kind, SETTINGS};
use parallax::gpui::{self, TestAppContext};

use crate::{
    app_tests::{at, home},
    call::tests::{call_window, in_call},
    testing::{
        Step::{self, *},
        WIDE, open,
    },
};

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
        // No screen draws these yet, so they have no row in `ALL`.
        A::SetPin { .. } => "SetPin",
        A::Lock => "Lock",
        A::Unlock { .. } => "Unlock",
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
            O::ReactInCall(_) => "ReactInCall",
            O::RefreshCallDevices => "RefreshCallDevices",
            // The core sends it itself after `ChangeSettings`: it has no control.
            O::UseCallDevices => "UseCallDevices",
            O::CaptureCall { .. } => "CaptureCall",
            // No screen draws these yet either.
            O::SetCustomRole { .. } => "SetCustomRole",
            O::ShareLink => "ShareLink",
            O::AnswerJoinRequest { .. } => "AnswerJoinRequest",
            O::SaveCustomRole { .. } => "SaveCustomRole",
            O::DeleteCustomRole(_) => "DeleteCustomRole",
            O::SetOrgPicture { .. } => "SetOrgPicture",
            // The core sends it itself for small files: it has no control.
            O::AutoDownload { .. } => "AutoDownload",
            // TODO: these three have no control yet; each joins `ALL` with the one that sends it.
            O::CancelUpload { .. } => "CancelUpload",
            O::ExportAccount(_) => "ExportAccount",
            O::DeleteAccount => "DeleteAccount",
            // TODO: threads, forwarding, pins and reports have no control yet either.
            O::SendInThread { .. } => "SendInThread",
            O::Forward { .. } => "Forward",
            O::Pin { .. } => "Pin",
            O::OpenAside { .. } => "OpenAside",
            O::CloseAside => "CloseAside",
            O::ShowMessage { .. } => "ShowMessage",
            O::Report { .. } => "Report",
            O::LoadReports => "LoadReports",
            O::CloseReport(_) => "CloseReport",
        },
    }
}

/// Every name `name` can give that a control sends.
const ALL: [&str; 52] = [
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
    "SetRole",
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
    "EndCall",
    "SetMicrophone",
    "SetCamera",
    "SetScreen",
    "ReactInCall",
    "RefreshCallDevices",
    "CaptureCall",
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
            rules: String::new(),
            welcome: String::new(),
            waits: false,
            problem: None,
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

    let ringing = || in_call(CallPhase::RingingIn, |_| {});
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
        (ana(), vec![Click("Role"), Press("home"), Press("enter")]),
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
        (
            at(OrgPage::OrgSettings, |_| {}),
            vec![Wheel("Who may invite", -300.), Click(flag)],
        ),
        (chat(), vec![Click("Call")]),
        (ringing(), vec![Click("Answer")]),
        (ringing(), vec![Click("Decline")]),
    ];

    let mut sent = BTreeSet::new();
    for (row, (state, steps)) in rows.into_iter().enumerate() {
        // A window of its own, so no view keeps what the last row did.
        let long = matches!(
            &state.route,
            Route::Org {
                page: OrgPage::OrgSettings,
                ..
            }
        );
        let mut screen = open(cx, state, WIDE);
        if long {
            screen.tall();
        }
        let mut seen: Vec<Action> = screen.taken();
        steps.iter().for_each(|step| screen.act(step));
        seen.extend(screen.taken());
        assert!(!seen.is_empty(), "row {row} sent nothing");
        sent.extend(seen.iter().map(name));
        screen.close();
    }
    let buttons = [
        "Mute",
        "Stop video",
        "Share screen",
        "Leave",
        "🎉",
        "Devices",
        "Capture",
    ];
    for button in buttons {
        let state = in_call(CallPhase::Connecting, |call| call.camera = true);
        let (mut screen, _media) = call_window(cx, state);
        screen.click(button);
        sent.extend(screen.taken().iter().map(name));
        screen.close();
    }
    let missing: Vec<_> = ALL.iter().filter(|name| !sent.contains(**name)).collect();
    assert!(missing.is_empty(), "no control sends {missing:?}");
}
