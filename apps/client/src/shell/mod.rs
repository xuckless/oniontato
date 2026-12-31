//! The frame around conversations and calls: org band, list, joining, notifications and the command palette.

mod band;
mod list;
mod lock;
mod notices;
pub mod pages;
mod palette;
mod privacy;
mod recovery;
mod welcome;

use oniontato_client_core::{
    AccountId, Action,
    action::OrgAction,
    state::{Account, ConversationKind, OrgPage, Role, Route},
};
use oniontato_policy::{Who, keys};
use parallax::gpui::{App, KeyBinding, Window, actions};

use crate::{conversation::open_create_dialog, store};

pub use band::band;
pub use list::ListPane;
pub use lock::PinForm;
pub use notices::{
    Announcer, Permitted, announce, destination, learn as learn_permission, plugin_reachable,
};
pub use palette::open as open_palette;
pub use recovery::{KitPanel, kit_bar};
pub use welcome::{Welcome, centred};

actions!(shell, [OpenPalette]);

pub fn init(cx: &mut App) {
    // GPUI's `secondary-` can't be bound, so it is spelled out.
    let palette = match cfg!(target_os = "macos") {
        true => "cmd-k",
        false => "ctrl-k",
    };
    cx.bind_keys([KeyBinding::new(palette, OpenPalette, None)]);
}

/// Something the person can choose in the band, the list or the palette.
#[derive(Clone)]
pub enum Run {
    Go(Route),
    Do(AccountId, OrgAction),
    Create(AccountId, ConversationKind),
    /// The panel on what is protected in an org and how long it keeps things.
    Privacy(AccountId),
}

impl Run {
    pub fn open(account: AccountId, page: OrgPage) -> Self {
        Self::Do(account, OrgAction::Open(page))
    }

    pub fn invoke(&self, window: &mut Window, cx: &mut App) {
        match self.clone() {
            Self::Go(route) => store::send(Action::Go(route), cx),
            Self::Do(account, action) => store::send(Action::Org(account, action), cx),
            Self::Create(account, kind) => open_create_dialog(account, kind, window, cx),
            Self::Privacy(account) => privacy::open(account, window, cx),
        }
    }
}

/// Who is offered a command. The server decides again.
#[derive(Clone, Copy)]
pub enum Gate {
    Anyone,
    Lowest(Role),
    Setting(&'static str),
    /// Those the org's reports go to.
    Reports,
}

impl Gate {
    pub fn allows(self, account: &Account) -> bool {
        let mine = account
            .members
            .get(&account.me)
            .map_or(Role::Guest, |me| me.role);
        mine >= match self {
            Self::Anyone => Role::Guest,
            Self::Lowest(role) => role,
            Self::Setting(key) => match account.policy.who(key) {
                Who::Owner => Role::Owner,
                Who::Admins => Role::Admin,
                Who::Everyone => Role::Member,
            },
            // As the server's `receiver` has it.
            Self::Reports => match account.policy.text(keys::MODERATION_REPORTS_TO).as_str() {
                "moderators" => Role::Moderator,
                _ => Role::Owner,
            },
        }
    }
}

const PAGES: [(&str, OrgPage, Gate); 5] = [
    ("People", OrgPage::People, Gate::Anyone),
    ("Reports", OrgPage::Reports, Gate::Reports),
    (
        "Invites",
        OrgPage::Invites,
        Gate::Setting(keys::JOINING_WHO_MAY_INVITE),
    ),
    ("Devices", OrgPage::Devices, Gate::Anyone),
    (
        "Org settings",
        OrgPage::OrgSettings,
        Gate::Lowest(Role::Admin),
    ),
];

const CREATE: [(&str, ConversationKind, Gate); 2] = [
    (
        "New channel",
        ConversationKind::Channel,
        Gate::Setting(keys::CHANNELS_WHO_MAY_CREATE),
    ),
    (
        "New group",
        ConversationKind::Group,
        Gate::Setting(keys::CHANNELS_WHO_MAY_CREATE_GROUPS),
    ),
];

/// What this person may do in an org, by name.
pub fn commands(account: &Account) -> impl Iterator<Item = (&'static str, Run)> {
    let id = account.id;
    let create = CREATE
        .into_iter()
        .filter(|(_, _, gate)| gate.allows(account));
    let pages = PAGES
        .into_iter()
        .filter(|(_, _, gate)| gate.allows(account));
    create
        .map(move |(label, kind, _)| (label, Run::Create(id, kind)))
        .chain(pages.map(move |(label, page, _)| (label, Run::open(id, page))))
        .chain([("Privacy and retention", Run::Privacy(id))])
}
