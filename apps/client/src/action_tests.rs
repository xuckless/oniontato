//! Every `Action` the core takes has a control that sends it. Each row acts on a screen as a person would.

use std::{collections::BTreeSet, sync::Arc};

use oniontato_client_core::{
    Action, Id,
    action::OrgAction,
    state::{
        AppState, Aside, AsideKind, Body, CallPhase, Connection, CustomRole, Delivery, Join,
        JoinRequest, KitOrg, KitStatus, KitStep, Link, Lock, OrgPage, RecoveryWarning, Report,
        Role, Route, Transfer,
    },
};
use oniontato_policy::{Kind, Policy, SETTINGS, Value, keys};
use parallax::gpui::{self, TestAppContext};

use crate::{
    app_tests::{at, home},
    call::tests::{call_window, in_call},
    testing::{
        Core as _,
        Step::{self, *},
        WIDE, open,
    },
};

/// The variant's name. A new variant doesn't compile until it has one: add it to an area below, with its row.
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
        A::MakeKit => "MakeKit",
        A::SaveKit { .. } => "SaveKit",
        A::PostponeKit => "PostponeKit",
        A::RefuseKit => "RefuseKit",
        A::CloseKit => "CloseKit",
        A::OpenKit { .. } => "OpenKit",
        A::Restore { .. } => "Restore",
        A::SetPin { .. } => "SetPin",
        A::Lock => "Lock",
        A::Unlock { .. } => "Unlock",
        A::Org(_, org) => match org {
            O::Open(_) => "Open",
            O::Reconnect => "Reconnect",
            O::LookForServer => "LookForServer",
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
            O::RecoveryWasMine { .. } => "RecoveryWasMine",
            O::EndCall => "EndCall",
            O::SetMicrophone(_) => "SetMicrophone",
            O::SetCamera(_) => "SetCamera",
            O::SetScreen(_) => "SetScreen",
            O::ReactInCall(_) => "ReactInCall",
            O::RefreshCallDevices => "RefreshCallDevices",
            // The core sends it itself after `ChangeSettings`: it has no control.
            O::UseCallDevices => "UseCallDevices",
            O::CaptureCall { .. } => "CaptureCall",
            O::SetCustomRole { .. } => "SetCustomRole",
            O::ShareLink => "ShareLink",
            O::AnswerJoinRequest { .. } => "AnswerJoinRequest",
            O::SaveCustomRole { .. } => "SaveCustomRole",
            O::DeleteCustomRole(_) => "DeleteCustomRole",
            O::SetOrgPicture { .. } => "SetOrgPicture",
            // The core sends it itself for small files: it has no control.
            O::AutoDownload { .. } => "AutoDownload",
            O::CancelUpload { .. } => "CancelUpload",
            O::ExportAccount(_) => "ExportAccount",
            O::DeleteAccount => "DeleteAccount",
            O::WithdrawRequest => "WithdrawRequest",
            O::SendInThread { .. } => "SendInThread",
            O::Forward { .. } => "Forward",
            O::Pin { .. } => "Pin",
            O::OpenAside { .. } => "OpenAside",
            O::CloseAside => "CloseAside",
            O::ShowMessage { .. } => "ShowMessage",
            O::Report { .. } => "Report",
            O::LoadReports => "LoadReports",
            O::CloseReport(_) => "CloseReport",
            O::Block { .. } => "Block",
        },
    }
}

/// What each test's rows must send: together, every name `name` can give that a control sends. One table is split so
/// that the tests run side by side.
const JOINING: [&str; 16] = [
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
    "RevokeDevice",
    "Reconnect",
    "LookForServer",
    "SignOut",
    "ExportAccount",
    "DeleteAccount",
];
const CONVERSATIONS: [&str; 10] = [
    "Open",
    "Search",
    "OpenDirect",
    "CreateConversation",
    "UpdateConversation",
    "ChangeMembers",
    "JoinChannel",
    "Leave",
    "DeleteConversation",
    "Mute",
];
const MESSAGES: [&str; 20] = [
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
    "CancelUpload",
    "SendInThread",
    "Forward",
    "Pin",
    "OpenAside",
    "CloseAside",
    "ShowMessage",
    "Report",
    "LoadReports",
    "CloseReport",
];
const ORG: [&str; 18] = [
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
    "SetCustomRole",
    "ShareLink",
    "AnswerJoinRequest",
    "SaveCustomRole",
    "DeleteCustomRole",
    "SetOrgPicture",
    "WithdrawRequest",
    "Block",
];
const CALLS: [&str; 9] = [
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

const PIN: [&str; 3] = ["SetPin", "Lock", "Unlock"];
const KIT: [&str; 8] = [
    "MakeKit",
    "SaveKit",
    "PostponeKit",
    "RefuseKit",
    "CloseKit",
    "OpenKit",
    "Restore",
    "RecoveryWasMine",
];

#[test]
fn no_action_is_left_out_of_every_area() {
    let areas: [&[&str]; 7] = [
        &JOINING,
        &CONVERSATIONS,
        &MESSAGES,
        &ORG,
        &CALLS,
        &PIN,
        &KIT,
    ];
    let names: BTreeSet<_> = areas.into_iter().flatten().collect();
    assert_eq!(names.len(), 84);
}

/// Acts out every row, each in a window of its own so that no view keeps what the last row did, and gives what they
/// sent.
fn acted(cx: &mut TestAppContext, rows: Vec<(AppState, Vec<Step>)>) -> BTreeSet<&'static str> {
    let mut sent = BTreeSet::new();
    for (row, (state, steps)) in rows.into_iter().enumerate() {
        let long = matches!(
            &state.route,
            Route::AppSettings
                | Route::Org {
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
    sent
}

fn all_sent(sent: &BTreeSet<&str>, area: &[&str]) {
    let missing: Vec<_> = area.iter().filter(|name| !sent.contains(**name)).collect();
    assert!(missing.is_empty(), "no control sends {missing:?}");
}

fn welcome() -> AppState {
    AppState {
        route: Route::Welcome,
        ..AppState::default()
    }
}

fn chat() -> AppState {
    at(OrgPage::Conversation(Id([10; 16])), |_| {})
}

/// The chat with the message that carries files still on its way.
fn uploading() -> AppState {
    let mut state = chat();
    let account = Arc::make_mut(&mut state.accounts[0]);
    let timeline = Arc::make_mut(
        account
            .timelines
            .get_mut(&Id([10; 16]))
            .expect("the chat's messages"),
    );
    let sending = timeline.messages.iter_mut().find(|message| {
        matches!(&message.body, Body::Text { files, .. }
            if files.iter().any(|file| matches!(file.transfer, Transfer::Running(_))))
    });
    sending.expect("a file on its way").delivery = Delivery::Sending;
    state
}

#[gpui::test]
fn joining_and_devices_have_controls(cx: &mut TestAppContext) {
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
    let devices = |link: Link| {
        let mut state = at(OrgPage::Devices, |a| {
            let mut other = a.devices[0].clone();
            (other.id, other.current) = (vec![8; 32], false);
            a.devices.push(other);
        });
        state.link = link;
        state
    };
    let settings = || AppState {
        route: Route::AppSettings,
        ..chat()
    };
    let rows = vec![
        (welcome(), vec![Click("Settings")]),
        (chat(), vec![Click("Close"), Press("shift")]),
        (settings(), vec![Click("Send read receipts")]),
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
        (
            at(OrgPage::Home, |a| {
                a.connection = oniontato_client_core::state::Connection::Offline;
            }),
            vec![Click("Reconnect")],
        ),
        (
            at(OrgPage::Home, |a| {
                a.connection = oniontato_client_core::state::Connection::Offline;
                let private = Value::Text("private".into());
                let mut policy = Policy::default();
                policy.set(keys::SECURITY_MIN_PRIVACY, private).unwrap();
                a.policy = Arc::new(policy);
            }),
            vec![Click("Look for the server in the public directory")],
        ),
        (settings(), vec![Click("Sign out"), Over("Sign out")]),
        (
            settings(),
            vec![Click("Save a copy of my data"), Save("/tmp/copy.pb")],
        ),
        (
            settings(),
            vec![Click("Delete account"), Over("Delete account")],
        ),
    ];
    all_sent(&acted(cx, rows), &JOINING);
}

#[gpui::test]
fn conversations_have_controls(cx: &mut TestAppContext) {
    let ana = at(OrgPage::Profile(Id([2; 16])), |_| {});
    let rows = vec![
        (chat(), vec![Click("People")]),
        (chat(), vec![Click("Search"), Type("ha")]),
        (ana, vec![Click("Message")]),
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
    ];
    all_sent(&acted(cx, rows), &CONVERSATIONS);
}

/// The chat in an org with threads, its second message pinned, with `aside` open beside it.
pub fn threaded(aside: Option<AsideKind>) -> AppState {
    let mut state = at(OrgPage::Conversation(Id([10; 16])), |a| {
        Arc::make_mut(&mut a.policy)
            .set(keys::MESSAGES_THREADS, Value::Flag(true))
            .expect("a flag");
        a.conversations[0].pinned = vec![2];
        let message = a.timelines[&Id([10; 16])].messages[1].clone();
        a.aside = aside.map(|kind| Aside {
            conversation: Id([10; 16]),
            kind,
            messages: vec![message],
        });
    });
    state.notices.clear();
    state
}

/// The reports page, holding one about the chat's second message.
pub fn reported() -> AppState {
    let mut state = at(OrgPage::Reports, |a| {
        a.reports = vec![Report {
            id: Id([60; 16]),
            conversation: Id([10; 16]),
            seq: 2,
            author: Id([2; 16]),
            reporter: Id([3; 16]),
            reason: "rude".into(),
            text: "onions".into(),
            created_at: 0,
        }];
    });
    state.notices.clear();
    state
}

#[gpui::test]
fn messages_have_controls(cx: &mut TestAppContext) {
    let rows = vec![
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
        (uploading(), vec![Click("Cancel upload")]),
        (
            threaded(None),
            vec![RightClick("🥔 2"), Click("Reply in thread")],
        ),
        (
            threaded(Some(AsideKind::Thread(2))),
            vec![
                Click("Reply in thread"),
                Type("yes"),
                Click("Reply"),
                Click("Close"),
            ],
        ),
        (
            threaded(Some(AsideKind::Pins)),
            vec![Click("Show in conversation")],
        ),
        (threaded(None), vec![Click("Pins (1)")]),
        (threaded(None), vec![RightClick("🥔 2"), Click("Unpin")]),
        (
            threaded(None),
            vec![RightClick("🥔 2"), Click("Forward"), Over("announcements")],
        ),
        (
            threaded(None),
            vec![
                RightClick("🥔 2"),
                Click("Report"),
                Click("What is wrong"),
                Type("rude"),
                Click("Send report"),
            ],
        ),
        (reported(), vec![Click("Show message")]),
        (reported(), vec![Click("Close report")]),
    ];
    all_sent(&acted(cx, rows), &MESSAGES);
}

/// The demo as its owner sees it in an org with a role of its own, someone waiting, an icon and joining by approval.
pub fn administered(page: OrgPage) -> AppState {
    let mut state = at(page, |a| {
        let me = a.me;
        a.members.entry(me).and_modify(|m| m.role = Role::Owner);
        a.custom_roles = vec![CustomRole {
            id: Id([70; 16]),
            name: "Digger".into(),
            base: Role::Member,
            grants: Vec::new(),
        }];
        a.join_requests = vec![JoinRequest {
            id: Id([71; 16]),
            member: None,
            username: "moss".into(),
            display_name: "Moss".into(),
            device_name: "Laptop".into(),
            created_at: 0,
            recovery: false,
        }];
        a.org_icon = Some(vec![0].into());
        let policy = Arc::make_mut(&mut a.policy);
        policy
            .set(keys::CHANNELS_CUSTOM_ROLES, Value::Flag(true))
            .expect("a flag");
        policy
            .set(keys::JOINING_MODE, Value::Text("approval".into()))
            .expect("a choice");
    });
    state.notices.clear();
    state
}

#[gpui::test]
fn people_invites_and_settings_have_controls(cx: &mut TestAppContext) {
    let ana = || {
        at(OrgPage::Profile(Id([2; 16])), |a| {
            a.members
                .entry(Id([2; 16]))
                .and_modify(|m| m.safety_number = Some("1".repeat(60)));
        })
    };
    let invites = || at(OrgPage::Invites, |_| {});
    let flag = SETTINGS
        .iter()
        .find(|s| s.works && s.kind == Kind::Flag)
        .expect("a switch that works")
        .label;
    let rows = vec![
        (
            at(OrgPage::Profile(Id([1; 16])), |_| {}),
            vec![Click("Display name"), Type("!"), Click("Save name")],
        ),
        (ana(), vec![Click("Mark as verified")]),
        (ana(), vec![Click("Role"), Press("home"), Press("enter")]),
        (ana(), vec![Click("Suspend")]),
        (ana(), vec![Click("Remove"), Over("Remove")]),
        (ana(), vec![Click("Ban"), Over("Ban")]),
        (ana(), vec![Click("Block"), Over("Block")]),
        (invites(), vec![Click("Create invite")]),
        (
            at(OrgPage::Invites, |a| {
                a.new_invite_link = Some("oniontato://join/y".into())
            }),
            vec![Click("Done")],
        ),
        (invites(), vec![Click("Revoke"), Over("Revoke")]),
        (at(OrgPage::OrgSettings, |_| {}), vec![Click(flag)]),
        (administered(OrgPage::People), vec![Click("Let in")]),
        (
            administered(OrgPage::Profile(Id([2; 16]))),
            vec![Click("Custom role"), Press("end"), Press("enter")],
        ),
        (
            administered(OrgPage::Invites),
            vec![Click("Make a link without an invite")],
        ),
        (
            administered(OrgPage::OrgSettings),
            vec![
                Click("New role"),
                Click("Role name"),
                Type("Gardener"),
                Click("Save role"),
            ],
        ),
        (
            administered(OrgPage::OrgSettings),
            vec![Click("Delete role"), Over("Delete role")],
        ),
        (
            administered(OrgPage::OrgSettings),
            vec![Click("Remove icon")],
        ),
        (
            at(OrgPage::Home, |a| a.connection = Connection::Waiting),
            vec![Click("Withdraw request"), Over("Withdraw request")],
        ),
    ];
    all_sent(&acted(cx, rows), &ORG);
}

#[gpui::test]
fn calls_have_controls(cx: &mut TestAppContext) {
    let ringing = || in_call(CallPhase::RingingIn, |_| {});
    let rows = vec![
        (chat(), vec![Click("Call")]),
        (ringing(), vec![Click("Answer")]),
        (ringing(), vec![Click("Decline")]),
    ];
    let mut sent = acted(cx, rows);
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
    all_sent(&sent, &CALLS);
}

#[gpui::test]
fn the_lock_has_controls(cx: &mut TestAppContext) {
    let locked = AppState {
        lock: Lock::Locked,
        ..AppState::default()
    };
    let settings = |lock| AppState {
        route: Route::AppSettings,
        lock,
        ..chat()
    };
    let rows = vec![
        (
            settings(Lock::Off),
            vec![
                Click("New PIN"),
                Type("1234"),
                Click("New PIN again"),
                Type("1234"),
                Click("Set PIN"),
            ],
        ),
        (settings(Lock::Open), vec![Click("Lock now")]),
        (locked, vec![Click("PIN"), Type("1234"), Click("Unlock")]),
    ];
    all_sent(&acted(cx, rows), &PIN);
}

/// Signing the other devices out asks first, and a no sends nothing.
#[gpui::test]
fn signing_the_others_out_with_a_kit_asks_first(cx: &mut TestAppContext) {
    let mut state = at(OrgPage::Home, |_| {});
    state.kit_step = KitStep::Opened {
        orgs: vec![KitOrg {
            name: "Home".into(),
            username: "sam".into(),
            already: false,
        }],
    };
    let mut screen = open(cx, state, WIDE);
    screen.tall();
    screen.click("Sign out all my other devices: they are lost or stolen");
    screen.click("Bring them back");
    assert!(screen.says("Sign out all your other devices?"));
    screen.click_over("Cancel");
    assert_eq!(screen.taken().len(), 0);
    screen.click("Bring them back");
    screen.click_over("Sign them out");
    let restore = Action::Restore {
        sign_out_others: true,
    };
    assert!(matches!(&screen.taken()[..], [sent] if *sent == restore));
}

/// A call that rings while the code is on screen can be answered, and the code and what was typed stay.
#[gpui::test]
fn a_call_is_answered_over_the_kit_panel(cx: &mut TestAppContext) {
    let code = "AAAA-BBBB-CCCC-DDDD-EEEE-FFFF-GGGG";
    let state = |phase| {
        let mut state = in_call(phase, |_| {});
        state.kit_step = KitStep::Showing {
            code: code.into(),
            ask: [1, 3],
        };
        state
    };
    let mut screen = open(cx, state(CallPhase::RingingIn), WIDE);
    screen.tall();
    screen.click("First group asked for");
    screen.type_text("BBBB");
    screen.click("Answer");
    let answered = screen.taken();
    assert!(answered.iter().any(|a| name(a) == "AnswerCall"));
    screen.show(state(CallPhase::Connecting));
    screen.draw();
    assert!(screen.says(code), "{:#?}", screen.words());
    assert!(screen.says("BBBB"), "{:#?}", screen.words());
}

#[gpui::test]
fn the_recovery_kit_has_controls(cx: &mut TestAppContext) {
    let settings = || {
        let mut state = at(OrgPage::Home, |_| {});
        state.route = Route::AppSettings;
        state
    };
    let step = |step: KitStep| {
        let mut state = settings();
        state.kit_step = step;
        state
    };
    let offered = |status: KitStatus| {
        let mut state = at(OrgPage::Home, |_| {});
        state.kit = status;
        state
    };
    let showing = step(KitStep::Showing {
        code: "AAAA-BBBB-CCCC-DDDD-EEEE-FFFF-GGGG".into(),
        ask: [1, 3],
    });
    let opened = step(KitStep::Opened {
        orgs: vec![KitOrg {
            name: "Home".into(),
            username: "sam".into(),
            already: false,
        }],
    });
    let restored = || {
        let mut state = step(KitStep::Restored {
            accounts: vec![home()],
        });
        let account = Arc::make_mut(&mut state.accounts[0]);
        let mut other = account.devices[0].clone();
        (other.id, other.current) = (vec![8; 32], false);
        account.devices.push(other);
        state
    };
    let warned = || {
        at(OrgPage::Home, |a| {
            a.recoveries = vec![RecoveryWarning {
                device_id: vec![9; 32],
                device_name: "Stranger".into(),
                at: 0,
                pending: false,
            }];
        })
    };
    let rows = vec![
        (settings(), vec![Click("Make a recovery kit")]),
        (
            showing.clone(),
            vec![
                Click("First group asked for"),
                Type("BBBB"),
                Click("Second group asked for"),
                Type("DDDD"),
                Click("Save the file"),
                Save("/tmp/oniontato-recovery.kit"),
            ],
        ),
        (showing, vec![Click("Cancel")]),
        (
            settings(),
            vec![
                Click("Use a recovery kit"),
                Click("Choose the file"),
                Pick("/tmp/oniontato-recovery.kit"),
                Click("The kit's code"),
                Type("AAAA"),
                Click("Open the kit"),
            ],
        ),
        (opened.clone(), vec![Click("Bring them back")]),
        (offered(KitStatus::Offered), vec![Click("Later")]),
        (offered(KitStatus::Later), vec![Click("Don't remind me")]),
        (restored(), vec![Click("Done")]),
        (warned(), vec![Click("This was me")]),
    ];
    all_sent(&acted(cx, rows), &KIT);
    // What stands at the end of a recovery, and over the app once a kit was used on an account.
    let rows = vec![
        (restored(), vec![Click("Sign out that device")]),
        (warned(), vec![Click("See my devices")]),
    ];
    all_sent(&acted(cx, rows), &["RevokeDevice", "Open"]);
}
