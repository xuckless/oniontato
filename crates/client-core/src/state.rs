//! What the interface draws. Immutable from outside: only the reducer makes a new one.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::Arc,
};

use oniontato_media::{Access, Chosen, DeviceKind, Devices};
use oniontato_policy::keys;
use zeroize::Zeroizing;

use crate::{AccountId, Id};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppState {
    /// Orgs joined, in the band's order.
    pub accounts: Vec<Arc<Account>>,
    pub route: Route,
    pub join: Join,
    pub link: Link,
    /// The one call this device is in, or that rings.
    pub call: Option<Call>,
    pub notices: Vec<Notice>,
    /// How many there ever were: a notice's id, so that no two are ever the same.
    pub notices_made: u64,
    pub settings: LocalSettings,
    pub lock: Lock,
    /// Whether this app has made a recovery kit.
    pub kit: KitStatus,
    /// What is under way with one.
    pub kit_step: KitStep,
}

/// Whether the person has a recovery kit. Unasked -(first message)-> Offered -(later)-> Later; (Offered or Later)
/// -(never)-> Refused; (any) -(saved, or used)-> Saved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum KitStatus {
    #[default]
    Unasked,
    Offered,
    Later,
    Refused,
    /// With these accounts in it: one joined since is not.
    Saved(Vec<AccountId>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KitEvent {
    Wrote,
    Later,
    Never,
}

impl KitStatus {
    /// Every transition that an action makes by itself is a row here; saving replaces the status.
    pub fn after(&self, event: KitEvent) -> Self {
        match (self, event) {
            (Self::Unasked, KitEvent::Wrote) => Self::Offered,
            (Self::Offered | Self::Later, KitEvent::Later) => Self::Later,
            (Self::Offered | Self::Later, KitEvent::Never) => Self::Refused,
            (status, _) => status.clone(),
        }
    }
}

/// What the person should hear about their kit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KitDue {
    /// Ask whether to make one.
    Offer,
    /// A quiet reminder.
    Remind,
    /// An org joined since the kit was saved is not in it.
    OutOfDate,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum KitStep {
    #[default]
    Idle,
    /// Made: the code is shown, then the groups at `ask` are typed back. Shown once, never stored.
    Showing { code: Secret, ask: [usize; 2] },
    /// A kit was opened: what is in it.
    Opened { orgs: Vec<KitOrg> },
    /// These accounts came back; each signs itself in, and shows the person's other devices.
    Restored { accounts: Vec<AccountId> },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct KitOrg {
    pub name: String,
    pub username: String,
    /// On this device already, so it is left as it is.
    pub already: bool,
}

/// A recovery code, or part of one: wiped when the last copy goes, and never printed.
#[derive(Clone, Default, PartialEq)]
pub struct Secret(Arc<Zeroizing<String>>);

impl Secret {
    pub fn new(text: Zeroizing<String>) -> Self {
        Self(Arc::new(text))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Secret {
    fn from(text: &str) -> Self {
        Self::new(Zeroizing::new(text.to_owned()))
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret")
    }
}

/// A device that a recovery kit added to the account after this one was.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecoveryWarning {
    pub device_id: Vec<u8>,
    pub device_name: String,
    pub at: i64,
    /// An admin has yet to let it in.
    pub pending: bool,
}

/// The app lock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lock {
    /// There is no PIN.
    #[default]
    Off,
    Open,
    /// Nothing is connected or shown until the PIN is given.
    Locked,
}

/// How much a notification says, strictest last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NotificationText {
    Full,
    /// Who it is from.
    Sender,
    /// Only that there is something.
    Hidden,
}

impl AppState {
    pub fn kit_due(&self) -> Option<KitDue> {
        // Accounts that can be in a kit: kept here and known to their server.
        let mut eligible = self
            .accounts
            .iter()
            .filter(|a| !a.session_only && a.me != Id::default());
        match &self.kit {
            KitStatus::Offered => eligible.next().map(|_| KitDue::Offer),
            KitStatus::Later => eligible.next().map(|_| KitDue::Remind),
            KitStatus::Saved(kept) => eligible
                .any(|a| !kept.contains(&a.id))
                .then_some(KitDue::OutOfDate),
            KitStatus::Unasked | KitStatus::Refused => None,
        }
    }

    /// The org wants a PIN before it is shown, and there is none.
    pub fn needs_pin(&self, account: &Account) -> bool {
        self.lock == Lock::Off && account.policy.flag(keys::SECURITY_APP_LOCK)
    }

    /// The person's level, or the org's if that is stricter.
    pub fn privacy(&self, account: &Account) -> Privacy {
        let least = match account.policy.text(keys::SECURITY_MIN_PRIVACY).as_str() {
            "private" => Privacy::Private,
            _ => Privacy::Standard,
        };
        self.settings.privacy.max(least)
    }

    /// Whether messages are padded to fixed sizes: where the org says so, and always at the private level.
    pub fn pads(&self, account: &Account) -> bool {
        account.policy.flag(keys::SECURITY_PAD_MESSAGES)
            || self.privacy(account) == Privacy::Private
    }

    /// The strictest of what the person, the org and the privacy level allow.
    pub fn notification_text(&self, account: &Account) -> NotificationText {
        use NotificationText::{Full, Hidden, Sender};
        let person = match self.settings.notifications_show_text {
            true => Full,
            false => Sender,
        };
        let org = match account
            .policy
            .text(keys::SECURITY_NOTIFICATION_TEXT)
            .as_str()
        {
            "full" => Full,
            "hidden" => Hidden,
            _ => Sender,
        };
        let level = match self.privacy(account) {
            Privacy::Standard => Full,
            Privacy::Private => Sender,
        };
        let pin = if self.needs_pin(account) {
            Hidden
        } else {
            Full
        };
        person.max(org).max(level).max(pin)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Route {
    /// Nothing joined yet, or "+" in the band.
    #[default]
    Welcome,
    Org {
        account: AccountId,
        page: OrgPage,
    },
    AppSettings,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum OrgPage {
    /// The list, with nothing chosen.
    #[default]
    Home,
    Conversation(Id),
    Profile(Id),
    People,
    /// For those who receive reports.
    Reports,
    Devices,
    Invites,
    /// Admins: the policy form.
    OrgSettings,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Join {
    #[default]
    Idle,
    /// A link was read: what it leads to.
    Preview {
        link: String,
        org_name: String,
        address: String,
        /// To show and have accepted; empty: none.
        rules: String,
        /// The org's greeting; empty: none.
        welcome: String,
        /// The link holds no invite and the org lets people in one by one: joining means waiting for an admin.
        waits: bool,
        /// Why the last try was refused.
        problem: Option<String>,
    },
    Working,
    Failed {
        message: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Link {
    #[default]
    Idle,
    /// This new device waits: show `code` as a QR and as text.
    Showing {
        code: String,
        expires_at: i64,
    },
    /// This device was given a code: ask before approving.
    Confirm {
        account: AccountId,
        code: String,
        device_name: String,
    },
    Working,
    Done,
    Failed {
        message: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Account {
    pub id: AccountId,
    pub org_name: String,
    pub org_slug: String,
    pub org_icon: Option<Arc<[u8]>>,
    pub org_banner: Option<Arc<[u8]>>,
    pub address: String,
    pub connection: Connection,
    /// Leaves no trace: nothing is written to disk, and the device is signed out when the app closes.
    pub session_only: bool,
    pub me: Id,
    pub members: BTreeMap<Id, Member>,
    pub conversations: Vec<Conversation>,
    /// Loaded ones only.
    pub timelines: BTreeMap<Id, Arc<Timeline>>,
    pub devices: Vec<Device>,
    /// Times a recovery kit was used on this account after this device was added.
    pub recoveries: Vec<RecoveryWarning>,
    pub invites: Vec<Invite>,
    /// Admins only: who waits to be let in.
    pub join_requests: Vec<JoinRequest>,
    /// The org's own roles.
    pub custom_roles: Vec<CustomRole>,
    /// The link made last, shown once.
    pub new_invite_link: Option<String>,
    /// The org's address and server key without an invite, for linking one's own devices; filled when the devices
    /// page opens.
    pub own_link: String,
    /// Values by `oniontato-policy` key.
    pub policy: Arc<oniontato_policy::Policy>,
    pub keeps: Keeps,
    /// The server is reached here in a way that can't help connect calls: between homes they may not connect.
    pub calls_may_fail: bool,
    pub search: Search,
    /// The list beside the conversation, when one is open.
    pub aside: Option<Aside>,
    /// For those who receive reports, once asked for; newest first.
    pub reports: Vec<Report>,
}

/// Messages picked out of one conversation.
#[derive(Clone, Debug, PartialEq)]
pub struct Aside {
    pub conversation: Id,
    pub kind: AsideKind,
    /// Oldest first; pins: newest pin first.
    pub messages: Vec<Message>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AsideKind {
    Pins,
    /// The message with this seq and what was said under it.
    Thread(u64),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub id: Id,
    pub conversation: Id,
    pub seq: u64,
    /// In an encrypted conversation this and `text` are only the reporter's word.
    pub author: Id,
    pub reporter: Id,
    pub reason: String,
    /// Empty when the reporter didn't send it.
    pub text: String,
    pub created_at: i64,
}

/// How long the server keeps what no org setting governs, in hours. Both are 0 until the server has said.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keeps {
    /// Backups may still hold deleted data this long; 0 with `unfinished_upload_hours` set means until the server's
    /// owner removes them.
    pub backup_hours: u32,
    /// An upload that was never finished is dropped after this long.
    pub unfinished_upload_hours: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Connection {
    #[default]
    Offline,
    Connecting,
    Online,
    /// An admin has yet to let this account or device in.
    Waiting,
    /// Won't be tried again by itself: signed out elsewhere, suspended, too old, or the server's key changed.
    Refused {
        message: String,
    },
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum Role {
    Guest,
    #[default]
    Member,
    Moderator,
    Admin,
    Owner,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Member {
    pub id: Id,
    pub username: String,
    pub display_name: String,
    pub role: Role,
    pub online: bool,
    pub last_seen_at: i64,
    pub avatar: Option<Arc<[u8]>>,
    pub suspended: bool,
    /// Suspended, and a recovery kit was used on the account: restoring lets whoever holds it back in.
    pub kit_used: bool,
    /// Adds to `role`.
    pub custom_role: Option<Id>,
    /// Guests: when their time is over.
    pub leaves_at: Option<i64>,
    pub trust: Trust,
    /// 60 digits; filled when their profile is open.
    pub safety_number: Option<String>,
    /// Blocked by this person, on this device: their messages are hidden and they can't ring or write here directly.
    /// They aren't told.
    pub blocked: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Trust {
    #[default]
    Unverified,
    /// The person compared the safety number, out of band.
    Verified,
    /// Their account key is not the one we knew.
    KeyChanged,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ConversationKind {
    #[default]
    Direct,
    Group,
    Channel,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Conversation {
    pub id: Id,
    pub kind: ConversationKind,
    /// The server can read it. Always shown in the header.
    pub server_readable: bool,
    /// For a direct one, the other person's name.
    pub title: String,
    pub topic: String,
    pub private: bool,
    pub announcement: bool,
    pub members: Vec<Id>,
    pub membership: Membership,
    pub my_role: Role,
    pub unread: u32,
    pub mentions: u32,
    pub muted: bool,
    pub last_message: Option<Preview>,
    pub typing: Vec<Id>,
    /// As chosen here; `account.policy.timer(..)` of it is the timer in force.
    pub disappear_after_ms: i64,
    /// Seqs, newest pin first.
    pub pinned: Vec<u64>,
    pub active_call: Option<Id>,
    pub draft: String,
    /// Encrypted, and no other member has a device in its group yet: messages stay `Sending` until one does.
    pub unreached: bool,
    /// Encrypted, and something was said before this device could read along.
    pub missed_history: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Membership {
    /// A public channel that can be joined.
    NotJoined,
    /// E2EE, but nobody has added this device to the group yet: sending waits.
    WaitingForKeys,
    /// The server doesn't know it any more, say after going back to a backup: it can be read here, nothing can be
    /// sent, and leaving or deleting it removes only this copy.
    Gone,
    #[default]
    Joined,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    pub sender: Id,
    pub text: String,
    pub sent_at: i64,
}

/// Oldest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    pub messages: Vec<Message>,
    pub older: Older,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Older {
    #[default]
    None,
    Available,
    Loading,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    /// Stable from the moment it is written.
    pub key: Id,
    /// 0 until the server has it.
    pub seq: u64,
    pub sender: Id,
    pub sent_at: i64,
    pub body: Body,
    pub reply_to: Option<u64>,
    /// The seq of the message whose thread this belongs to.
    pub thread: Option<u64>,
    pub forwarded: bool,
    pub edited: bool,
    /// Emoji, and who.
    pub reactions: Vec<(String, Vec<Id>)>,
    pub delivery: Delivery,
    pub disappears_at: Option<i64>,
    pub mentions_me: bool,
}

impl Message {
    /// Where it stands in a timeline: by the server's time and number. Those it hasn't accepted come after all it has.
    pub(crate) fn order(&self) -> (bool, i64, u64) {
        let unsent = self.seq == 0 && !matches!(self.body, Body::Note(_));
        (unsent, self.sent_at, self.seq)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    /// Markdown, and files.
    Text {
        text: String,
        files: Vec<File>,
    },
    Deleted,
    Call {
        video: bool,
        outcome: CallOutcome,
        end: CallEnd,
    },
    /// "Ana joined"
    Note(String),
    /// Could not be decrypted.
    Unreadable,
}

pub use oniontato_protocol::CallEnd;

/// Why a call ended, for the person who didn't choose it. None: somebody chose.
pub fn call_end_words(end: CallEnd) -> Option<&'static str> {
    Some(match end {
        CallEnd::HungUp => return None,
        CallEnd::Declined => "The call was declined.",
        CallEnd::NoAnswer => "Nobody answered.",
        CallEnd::TooLong => "The call reached the longest this org allows.",
        CallEnd::ServerLost => "A device lost its connection to the server.",
        CallEnd::Removed => "Someone in it may no longer be in this conversation.",
        CallEnd::PathLost => "The connection was lost and could not be found again.",
        CallEnd::NoPath => "Couldn't connect: the two networks don't allow a direct connection.",
        CallEnd::Failed => "Something went wrong with the call on a device.",
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallOutcome {
    Missed,
    Ended { duration_ms: i64 },
}

impl Default for Body {
    fn default() -> Self {
        Self::Text {
            text: String::new(),
            files: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct File {
    pub id: Id,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub thumbnail: Option<Arc<[u8]>>,
    pub transfer: Transfer,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Transfer {
    #[default]
    Remote,
    /// 0 to 1, either way.
    Running(f32),
    Local(PathBuf),
    Expired,
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Delivery {
    Sending,
    #[default]
    Sent,
    /// Everyone else has read it.
    Read,
    /// In plain words; it can be sent again.
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub id: Vec<u8>,
    pub name: String,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub current: bool,
    /// An admin has yet to approve it.
    pub pending: bool,
    /// It came with a recovery kit.
    pub recovery: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Invite {
    pub id: Id,
    pub created_by: String,
    pub expires_at: i64,
    pub uses_left: u32,
    pub role: Role,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct JoinRequest {
    pub id: Id,
    /// None: someone new; else a new device of this member.
    pub member: Option<Id>,
    pub username: String,
    pub display_name: String,
    pub device_name: String,
    pub created_at: i64,
    /// The new device came with a recovery kit.
    pub recovery: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CustomRole {
    pub id: Id,
    pub name: String,
    /// Whom its holders outrank.
    pub base: Role,
    /// "Who may" settings it is let through besides, from `oniontato_policy::GRANTS`.
    pub grants: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Search {
    pub query: String,
    pub members: Vec<Id>,
    /// Conversation, message key, and the text around the match.
    pub messages: Vec<(Id, Id, String)>,
    /// Matches in server-readable channels that this device doesn't hold; `OrgAction::ShowMessage` loads up to one.
    pub on_server: Vec<Found>,
    pub running: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub conversation: Id,
    pub seq: u64,
    pub sender: Id,
    pub sent_at: i64,
    /// The text around the match.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub account: AccountId,
    pub conversation: Id,
    pub id: Id,
    pub phase: CallPhase,
    pub video: bool,
    pub microphone: bool,
    pub camera: bool,
    pub screen: bool,
    pub peers: Vec<CallPeer>,
    /// When it stops ringing or reaches the org's longest call; 0: never.
    pub expires_at: i64,
    /// Emoji to show now, oldest first; each goes by itself.
    pub reactions: Vec<CallReaction>,
    /// What there is to choose from, once `RefreshCallDevices` asked. What is chosen is in the settings.
    pub devices: Devices,
    /// The speaker, microphone and camera that aren't open, and why.
    pub access: HashMap<DeviceKind, Access>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallReaction {
    pub id: Id,
    pub from: Id,
    pub emoji: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallPhase {
    RingingIn,
    RingingOut,
    Connecting,
    Active { since: i64 },
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallPeer {
    pub user: Id,
    pub device: Vec<u8>,
    pub connected: bool,
    pub microphone: bool,
    pub camera: bool,
    pub screen: bool,
    pub speaking: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub id: u64,
    pub text: String,
    pub problem: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Privacy {
    #[default]
    Standard,
    /// Calls always go through the server; no previews, no automatic downloads.
    Private,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocalSettings {
    pub privacy: Privacy,
    pub notifications_show_text: bool,
    pub read_receipts: bool,
    pub device_name: String,
    /// The camera, microphone, speaker and screen for calls, by name.
    pub call_devices: Chosen,
}
