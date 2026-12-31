//! Every page in a headless window, against a real server that this dashboard keeps and another looks after.

use std::{
    cell::RefCell,
    path::Path,
    rc::Rc,
    sync::atomic::{AtomicUsize, Ordering},
};

use oniontato_admin_api::{Invites, MemberRow, ServerConfig};
use oniontato_policy::{Value, keys};
use oniontato_ui_kit::{
    testing::{self, Screen},
    text::KIT_RESTORE,
};
use parallax::gpui::{self, Entity, TestAppContext, px, size};
use tempfile::TempDir;

use crate::{
    backups::Restore,
    computer::{Awake, Computer},
    dashboard::{Dashboard, Data, Load, Page, Shown},
    leave::{Choice, Ending, Leave},
    letin::Setup,
    server::{
        Here, Link, Then,
        tests::{attached, own_folder, seen, until},
    },
    settings::{NETWORK_RISK, PLAIN_BACKUP_RISK, PLAIN_HTTP_RISK, WAYS_IN},
};

/// How many times over the computer is being kept awake.
static AWAKE: AtomicUsize = AtomicUsize::new(0);

struct Held;

impl Drop for Held {
    fn drop(&mut self) {
        AWAKE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A computer that is not asked anything of: tests set nothing on the real one.
pub fn stand_in() -> Computer {
    Computer {
        start_at_login: |_, _| parallax::gpui::Task::ready(Ok(())),
        stay_awake: || {
            AWAKE.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Held) as Awake)
        },
    }
}

/// A dashboard in a window tall enough that nothing has to be scrolled to.
struct Window {
    screen: Screen,
    dashboard: Entity<Dashboard>,
}

impl Window {
    fn open(here: Result<Here, String>, cx: &mut TestAppContext) -> Self {
        let made = Rc::new(RefCell::new(None));
        let slot = made.clone();
        let mut screen = testing::open(
            cx,
            1100.,
            |_| {},
            move |_, cx| {
                *slot.borrow_mut() = Some(cx.entity());
                Dashboard::new(here, stand_in(), cx)
            },
        );
        screen.cx.simulate_resize(size(px(1100.), px(12000.)));
        screen.draw();
        let dashboard = made.borrow_mut().take().expect("made");
        Self { screen, dashboard }
    }

    /// Lets the server answer until `done`, then draws what came of it.
    fn wait(&mut self, what: &str, done: impl Fn(&Dashboard) -> bool) {
        until(what, || {
            self.screen.frames(2);
            self.screen.cx.cx.read(|cx| done(self.dashboard.read(cx)))
        });
        self.screen.draw();
    }

    fn loaded(&mut self, what: &str) {
        self.wait(what, |dashboard| matches!(dashboard.load, Load::Ready(_)));
    }

    fn page(&mut self, title: &str) {
        self.screen.click(title);
        self.loaded(title);
    }

    fn fill(&mut self, field: &str, text: &str) {
        self.screen.click(field);
        self.screen.type_text(text);
    }

    fn says(&mut self, part: &str) {
        assert!(
            self.screen.says(part),
            "not said: {part:?} in {:#?}",
            self.screen.words()
        );
    }

    fn read<T>(&mut self, look: impl FnOnce(&Dashboard) -> T) -> T {
        self.screen.cx.cx.read(|cx| look(self.dashboard.read(cx)))
    }

    /// The link of the invite on show.
    fn invite(&mut self) -> Option<String> {
        self.read(|dashboard| match &dashboard.shown {
            Shown::Invite { made, .. } => Some(made.link.clone()),
            _ => None,
        })
    }
}

fn seconds(dashboard: &Dashboard) -> usize {
    match &dashboard.load {
        Load::Ready(Data::Numbers(live)) => live.seconds.len(),
        _ => 0,
    }
}

fn lines(dashboard: &Dashboard) -> usize {
    match &dashboard.load {
        Load::Ready(Data::Logs(logs)) => logs.lines.len(),
        _ => 0,
    }
}

fn open_invites(dashboard: &Dashboard) -> usize {
    let Link::Up { seen, .. } = &dashboard.link else {
        return 0;
    };
    let invites: Result<Invites, _> = seen.api.get("orgs/farm/invites");
    invites.map_or(0, |invites| invites.invites.len())
}

pub fn walk(program: &Path, cx: &mut TestAppContext) {
    let (_folder, here, port) = own_folder(program);
    let mut app = Window::open(Ok(here.clone()), cx);

    // First start: nothing is set up until the person says so.
    app.screen.click("Run a server here");
    app.wait("the server is up", |d| matches!(d.link, Link::Up { .. }));
    app.loaded("the overview");
    app.says("Upload now");
    app.page("Live");
    app.says("calls that go directly between devices");
    app.says("No bandwidth limit is set");
    app.says("Upload, last 5 minutes");
    // It asks again by itself, and adds to what it has.
    let had = app.read(seconds);
    app.wait("more seconds", |d| seconds(d) > had + 1);
    app.says("Answer time");
    app.page("Health");
    app.says("Database");
    app.says("Fine. The database answers.");
    app.says("Last backup");
    app.page("Logs");
    app.says("leaves out people's addresses");
    app.says("listening on port");
    // It goes on asking, and adds to what it has.
    let had = app.read(lines);
    app.screen.click("Pause");
    app.screen.click("Go on");
    app.fill("Find in the lines", "no such words");
    app.screen.click("Copy");
    assert!(had > 0);
    app.page("Overview");
    app.says("Health: ");
    // With somebody in a call, stopping is asked about first; calling it off leaves all as it was.
    app.dashboard.update(&mut app.screen.cx.cx, |d, cx| {
        if let Link::Up { seen, .. } = &mut d.link {
            seen.status.people_in_calls = 3;
        }
        d.leave(Choice::Ask(Ending::Stop(Then::Nothing)), cx);
    });
    app.wait("the question", |d| matches!(d.leaving, Leave::Asking(_)));
    app.says("Stop the server?");
    app.says("When the");
    app.screen.click("Cancel");
    assert!(app.read(|d| d.leaving == Leave::Stay && matches!(d.link, Link::Up { .. })));
    app.screen.click("Create your first org");
    app.loaded("the orgs");

    app.fill("Short name, permanent (a-z, 0-9, -)", "farm");
    app.fill("Name", "Farm");
    app.screen.click("Create org and owner invite");
    app.wait("the owner's invite", |d| {
        matches!(d.shown, Shown::Invite { .. })
    });
    app.says("isn't shown again");
    app.says("only works on the server's own computer");
    let first = app.invite().expect("a link");
    app.says(&first);
    app.screen.click("Copy link");
    app.screen.click("Make a new invite in its place");
    app.wait(
        "another invite",
        |d| matches!(&d.shown, Shown::Invite { made, .. } if made.link != first),
    );
    assert_eq!(app.read(open_invites), 1, "the one replaced is gone");

    app.page("Members");
    app.says("Nothing here yet.");

    app.page("Invites");
    app.says("Joins as Owner");
    app.screen.click("Create invite");
    app.wait(
        "a member's invite",
        |d| matches!(&d.shown, Shown::Invite { new, .. } if new.role.is_none()),
    );
    app.loaded("the invites");
    app.says("Joins as Member");

    app.page("Channels");
    app.fill("Name", "yard");
    app.screen
        .click("Server-readable: the server can read its messages");
    app.screen.click("Create channel");
    app.wait("the channel's refusal", |d| d.notice.is_some());
    // Off unless the org turns it on, and the page says which setting it is.
    app.says("Server-readable channels: This is turned off in this org.");
    app.screen
        .click("Server-readable: the server can read its messages");
    app.screen.click("Create channel");
    app.wait("the channel", |d| {
        matches!(&d.load, Load::Ready(Data::Channels(list)) if list.iter().any(|c| c.name == "yard"))
    });
    app.says("yard");

    // A refusal that names its setting loses that change alone.
    app.page("Org settings");
    app.dashboard.update(&mut app.screen.cx.cx, |d, _| {
        let changes = &mut d.changes.values;
        changes.insert(keys::JOINING_INVITE_TTL_HOURS.into(), Value::Number(-1));
        changes.insert(keys::JOINING_INVITE_USES.into(), Value::Number(5));
    });
    app.screen.click("Save changes");
    app.wait("the refusal", |d| d.notice.is_some());
    app.loaded("the settings again");
    let (field, kept) = app.read(|d| {
        let field = d.notice.as_ref().and_then(|refused| refused.field.clone());
        (field, d.changes.values.keys().cloned().collect::<Vec<_>>())
    });
    assert_eq!(field.as_deref(), Some(keys::JOINING_INVITE_TTL_HOURS));
    assert_eq!(kept, [keys::JOINING_INVITE_USES]);
    app.screen.click("Save changes");
    app.wait("saved", |d| {
        d.changes.values.is_empty() && d.notice.is_none() && matches!(d.load, Load::Ready(_))
    });
    let saved = app.read(|d| match &d.load {
        Load::Ready(Data::Policy(values)) => {
            oniontato_policy::Policy::from_wire(&values.settings).number(keys::JOINING_INVITE_USES)
        }
        _ => 0,
    });
    assert_eq!(saved, 5);

    app.page("Audit log");
    app.says("changed settings");
    app.screen.click("Older");
    app.loaded("older entries");
    app.screen.click("Newest");
    app.loaded("the newest");

    app.page("Backups");
    app.says("keep it somewhere else");
    app.screen.click("Back up now");
    app.wait(
        "the backup",
        |d| matches!(&d.load, Load::Ready(Data::Backups(rows, _)) if !rows.is_empty()),
    );
    app.screen.click("Show the backup key");
    app.wait("the key", |d| matches!(d.shown, Shown::BackupKey(_)));
    app.loaded("the backups");
    let key = app.read(|d| match &d.shown {
        Shown::BackupKey(key) => key.clone(),
        _ => String::new(),
    });
    let printed = here.command("backup-key").output().expect("runs");
    assert_eq!(String::from_utf8_lossy(&printed.stdout).trim(), key);
    app.says(&key);
    app.screen.click("Copy key");
    restores(&mut app, &here, &key);

    app.page("Server settings");
    app.fill("Bandwidth limit (Mbit/s, 0 is none)", "2");
    app.says(WAYS_IN[0]);
    // Names that resolve nowhere: the server asks them after the restart below.
    app.fill(
        "Addresses of your tunnel or proxy (commas between)",
        "https://chat.invalid, http://100.64.0.1:8443",
    );
    app.fill(
        "Proxy on another computer or container (its IP)",
        "172.18.0.5",
    );
    for (control, risk) in [
        ("Let other computers use plain HTTP", PLAIN_HTTP_RISK),
        ("Encrypt backups", PLAIN_BACKUP_RISK),
    ] {
        assert!(!app.screen.says(risk), "{control}");
        app.screen.click(control);
        app.says(risk);
    }
    app.screen.click("Who may use the dashboard");
    app.screen.press("end");
    app.screen.press("enter");
    app.says(NETWORK_RISK);
    app.screen
        .click("Keep this computer awake while the server runs");
    app.screen.click("Start when I log in");
    app.screen.click("Save");
    app.wait(
        "saved",
        |d| matches!(&d.load, Load::Ready(Data::Config(config)) if config.keep_awake),
    );
    let written = std::fs::read(here.data.join("server.json")).expect("written");
    let written: ServerConfig = serde_json::from_slice(&written).expect("read");
    assert_eq!(written.bandwidth_bps, 2_000_000);
    assert!(written.plain_http_for_others && !written.backup_encrypted);
    assert!(written.start_at_login && written.keep_awake);
    assert_eq!(
        written.public_origins,
        ["https://chat.invalid", "http://100.64.0.1:8443"]
    );
    assert_eq!(written.proxy.as_deref(), Some("172.18.0.5"));
    assert_eq!(written.dashboard_access, 1);

    // Another dashboard looks after it from outside, with its token.
    let token = here.command("admin-token").output().expect("runs");
    let mut other = Window::open(Err("no program here".into()), cx);
    other.fill("Server address", &format!("http://127.0.0.1:{port}"));
    other.fill("Admin token", String::from_utf8_lossy(&token.stdout).trim());
    other.screen.click("Connect");
    other.wait("attached", |d| matches!(d.link, Link::Up { .. }));
    other.page("Server settings");
    other.says("set in the dashboard on the server's own computer");
    other.screen.click("Start when I log in");
    assert!(other.read(|d| matches!(&d.load, Load::Ready(Data::Config(c)) if c.start_at_login)));
    other.page("Overview");
    other.screen.click("Disconnect");
    other.says("Run a server here");
    other.screen.close();

    // Asked for in the settings, so the computer is kept awake from the next start until the server is stopped.
    assert_eq!(AWAKE.load(Ordering::SeqCst), 0);
    app.screen.click("Restart the server");
    app.wait("up again", |d| matches!(d.link, Link::Up { .. }));
    until("kept awake", || {
        app.screen.frames(2);
        AWAKE.load(Ordering::SeqCst) == 1
    });
    app.loaded("the page again");
    app.page("Overview");
    app.screen.click("Stop the server");
    app.wait("stopped", |d| matches!(d.link, Link::Off { .. }));
    assert_eq!(AWAKE.load(Ordering::SeqCst), 0);
    app.screen.close();
}

/// The links "Let people in" shows: the hoster's own, and the one for others.
fn let_in(dashboard: &Dashboard) -> Option<(Option<String>, String)> {
    match &dashboard.shown {
        Shown::LetIn(made) => Some((
            made.owner.as_ref().map(|owner| owner.link.clone()),
            made.others.link.clone(),
        )),
        _ => None,
    }
}

/// From a computer that never had a server to invites, by one button, and again without a second org.
pub fn first_start(program: &Path, cx: &mut TestAppContext) {
    let (_folder, here, _) = own_folder(program);
    let mut app = Window::open(Ok(here), cx);
    app.says("Create and get the invite");
    app.says("Cloudflare ends the connection's encryption");
    app.says("open a port for the server");
    app.says("Keep invites working when the address changes");
    app.says("Computers in BitTorrent's public network");
    app.fill("Org name", "The Farm");
    app.fill("Your name", "Ann");
    // Not the way chosen beforehand: that one fetches a program from the internet.
    app.screen.click("Who will join?");
    app.screen.press("down");
    app.screen.press("enter");
    app.says("works only on this computer");
    app.screen.click("Create and get the invite");
    app.wait("the invites", |d| let_in(d).is_some() && d.letin.idle());
    let (own, other) = app.read(let_in).expect("shown");
    let own = own.expect("the hoster's own, while the org has nobody");
    assert_ne!(own, other);
    for link in [&own, &other] {
        app.says(link);
    }
    app.says("only works on the server's own computer");
    app.loaded("the overview");
    app.says("No address for others");

    let slugs = |d: &Dashboard| {
        let orgs = d.orgs().iter();
        orgs.map(|org| org.slug.clone()).collect::<Vec<_>>()
    };
    assert_eq!(app.read(slugs), ["the-farm"]);

    // Their own address, which answers to nobody here: they need not wait for the test of it.
    app.screen.click("Who will join?");
    app.screen.press("end");
    app.screen.press("enter");
    app.fill("Your address (https://…)", "https://farm.localhost:1");
    app.screen.click("Let people in");
    app.wait("asking the address", |d| {
        matches!(d.letin, Setup::Waiting(_))
    });
    app.screen.click("Make the invite anyway");
    app.wait("more invites", |d| let_in(d).is_some() && d.letin.idle());
    let (_, again) = app.read(let_in).expect("shown");
    assert_ne!(again, other);
    assert_eq!(app.read(slugs), ["the-farm"], "no second org");
    app.wait(
        "the address in the status",
        |d| matches!(&d.link, Link::Up { seen, .. } if seen.status.addresses == ["https://farm.localhost:1"]),
    );
    app.loaded("the overview");
    app.says("People are let in at https://farm.localhost:1.");
    app.screen.close();
}

/// The kit is saved, the server stopped, and it comes back from the backup by the first screen's button, with what was
/// there put aside.
fn restores(app: &mut Window, here: &Here, key: &str) {
    let folder = TempDir::new().expect("a folder");
    let kit = folder.path().join("kit.txt");
    app.says("same disk");
    app.screen.click("Save the emergency kit");
    app.screen.cx.cx.platform().simulate_new_path_selection({
        let kit = kit.clone();
        |_| Some(kit)
    });
    app.wait("the kit remembered", |d| {
        matches!(&d.link, Link::Up { seen, .. } if seen.status.backups.as_ref().is_some_and(|b| b.kit_saved))
    });
    let saved = std::fs::read_to_string(&kit).expect("saved");
    assert!(saved.contains(key));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&kit).expect("there").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    app.loaded("the backups");

    let made = app.read(|d| match &d.load {
        Load::Ready(Data::Backups(rows, _)) => rows[0].file.clone(),
        _ => String::new(),
    });
    let backup = folder.path().join(&made);
    std::fs::copy(here.data.join("backups").join(&made), &backup).expect("copied");
    app.page("Overview");
    app.screen.click("Stop the server");
    app.wait("stopped", |d| matches!(d.link, Link::Off { .. }));

    app.screen.click("Restore from a backup");
    app.fill("Backup file", backup.to_str().expect("a path"));
    app.screen.click("Check the backup");
    // Without a key it is refused, with the server's words.
    app.wait("the refusal", |d| d.notice.is_some());
    app.says("encrypted");
    app.fill(
        "Emergency kit or key file (none for a backup that isn't encrypted)",
        kit.to_str().expect("a path"),
    );
    app.screen.click("Check the backup");
    app.wait("what it holds", |d| matches!(d.restore, Restore::Looked(_)));
    app.says("What changed since");
    app.says("is let in again");
    app.says("It isn't deleted");
    app.screen.click("Restore");
    app.wait("the server back", |d| matches!(d.link, Link::Up { .. }));
    app.says("kept in");
    let beside = here.data.parent().expect("a parent");
    let aside = std::fs::read_dir(beside)
        .expect("listed")
        .flatten()
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .contains("-before-restore-")
        });
    assert!(aside);
    app.loaded("the overview");
    app.page("Backups");

    // Another folder for the backups, by its path.
    let chosen = folder.path().join("elsewhere");
    app.fill(
        "Another folder (its whole path)",
        chosen.to_str().expect("a path"),
    );
    app.screen.click("Keep backups there");
    app.wait("the folder in use", |d| {
        matches!(&d.link, Link::Up { seen, .. } if seen.status.backups.as_ref().is_some_and(|b| Path::new(&b.folder) == chosen))
    });
    assert!(chosen.is_dir());
    app.loaded("the backups");
}

/// Restoring a member whose account a stolen kit opened lets the thief back in: said where it is done.
#[gpui::test]
fn a_member_whose_kit_was_used_is_marked(cx: &mut TestAppContext) {
    let mut app = Window::open(Err("no server here".into()), cx);
    for kit_used in [true, false] {
        app.dashboard.update(&mut app.screen.cx, |dashboard, cx| {
            dashboard.link = Link::Up {
                host: attached("http://127.0.0.1:1"),
                seen: seen(),
            };
            dashboard.page = Page::Members;
            dashboard.load = Load::Ready(Data::Members(vec![MemberRow {
                username: "ann".into(),
                suspended: kit_used,
                kit_used,
                ..Default::default()
            }]));
            cx.notify();
        });
        app.screen.draw();
        assert_eq!(app.screen.says(KIT_RESTORE), kit_used, "{kit_used}");
    }
}
