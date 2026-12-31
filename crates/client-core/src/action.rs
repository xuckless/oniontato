//! What the interface can ask for. The core's own results are a separate, private type.

use std::path::PathBuf;

use oniontato_media::Source;
use oniontato_policy::Value;

use crate::{
    AccountId, Id,
    state::{AsideKind, ConversationKind, LocalSettings, OrgPage, Role, Route, Secret},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Picture {
    Icon,
    Banner,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Go(Route),
    DismissNotice(u64),
    ChangeSettings(LocalSettings),

    // Joining
    OpenInvite {
        link: String,
    },
    Join {
        link: String,
        username: String,
        display_name: String,
        /// The rules the person was shown and accepted; empty when there were none.
        rules: String,
        /// Nothing of this account is written to disk, and it ends when the app closes.
        session_only: bool,
    },
    CancelJoin,
    /// This device wants into an existing account; `invite` is any link of the org or its address and slug.
    StartLink {
        invite: String,
        session_only: bool,
    },
    ReadLinkCode {
        account: AccountId,
        code: String,
    },
    ApproveLink,
    CancelLink,

    // The recovery kit
    /// Makes one and shows its code.
    MakeKit,
    /// Writes the file, once the two groups asked for are typed back.
    SaveKit {
        typed: [Secret; 2],
        path: PathBuf,
    },
    PostponeKit,
    /// Never offer it again.
    RefuseKit,
    /// Forgets the kit being made or used.
    CloseKit,
    OpenKit {
        path: PathBuf,
        code: Secret,
    },
    /// Brings back the accounts of the opened kit that aren't here.
    Restore {
        /// Sign every other device of each account out: lost or stolen ones.
        sign_out_others: bool,
    },

    // The app lock
    /// Sets or changes the PIN; an empty `new` removes it.
    SetPin {
        old: String,
        new: String,
    },
    /// "Lock and clear": closes every connection and drops what was decrypted.
    Lock,
    Unlock {
        pin: String,
    },

    /// Everything inside one org.
    Org(AccountId, OrgAction),
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum OrgAction {
    Open(OrgPage),
    Reconnect,
    /// Reconnect, and ask the public directory even at the private privacy level: its computers then see this device's
    /// address.
    LookForServer,
    /// Leaves the org on this device and wipes its data here.
    SignOut,
    Search(String),

    // Conversations
    OpenDirect(Id),
    CreateConversation {
        kind: ConversationKind,
        name: String,
        topic: String,
        private: bool,
        announcement: bool,
        server_readable: bool,
        members: Vec<Id>,
    },
    UpdateConversation {
        conversation: Id,
        name: Option<String>,
        topic: Option<String>,
        announcement: Option<bool>,
        disappear_after_ms: Option<i64>,
    },
    ChangeMembers {
        conversation: Id,
        add: Vec<Id>,
        remove: Vec<Id>,
    },
    JoinChannel(Id),
    Leave(Id),
    DeleteConversation(Id),
    Mute {
        conversation: Id,
        muted: bool,
    },

    // Messages. A message is named by its `key`.
    SetDraft {
        conversation: Id,
        text: String,
    },
    Send {
        conversation: Id,
        text: String,
        reply_to: Option<u64>,
        files: Vec<PathBuf>,
    },
    Retry {
        conversation: Id,
        message: Id,
    },
    Edit {
        conversation: Id,
        message: Id,
        text: String,
    },
    Delete {
        conversation: Id,
        message: Id,
    },
    /// Moderators: takes someone else's message away.
    Remove {
        conversation: Id,
        message: Id,
    },
    React {
        conversation: Id,
        message: Id,
        emoji: String,
    },
    /// Says something in the thread of the message with the seq `thread`.
    SendInThread {
        conversation: Id,
        thread: u64,
        text: String,
    },
    /// Sends a copy to another conversation. Its files must have been downloaded.
    Forward {
        conversation: Id,
        message: Id,
        to: Id,
    },
    Pin {
        conversation: Id,
        message: Id,
        pinned: bool,
    },
    /// Fills `Account::aside`.
    OpenAside {
        conversation: Id,
        kind: AsideKind,
    },
    CloseAside,
    LoadOlder(Id),
    /// Loads older pages until the message is in the timeline.
    ShowMessage {
        conversation: Id,
        seq: u64,
    },
    /// The person saw the newest message.
    MarkRead(Id),
    Download {
        conversation: Id,
        message: Id,
        file: Id,
    },
    /// `Download` that nobody asked for: a failure shows on the file and raises no notice. The core sends it itself.
    AutoDownload {
        conversation: Id,
        message: Id,
        file: Id,
    },
    /// Stops the upload of an unsent message's files; `Retry` takes it up again, `Delete` drops the message.
    CancelUpload {
        conversation: Id,
        message: Id,
    },
    /// Saves a copy of what the server holds about one's account.
    ExportAccount(PathBuf),
    /// Leaves the org for good: the server erases one's data, this device wipes its own.
    DeleteAccount,
    /// Takes back the request of a device that waits for an admin, and forgets the org here.
    WithdrawRequest,

    // Reports
    /// `include_text`: the person agreed to send the message's text along, readable by the server.
    Report {
        conversation: Id,
        message: Id,
        reason: String,
        include_text: bool,
    },
    /// Fills `Account::reports`.
    LoadReports,
    CloseReport(Id),

    // People
    UpdateProfile {
        display_name: Option<String>,
        avatar: Option<Vec<u8>>,
    },
    SetVerified {
        member: Id,
        verified: bool,
    },
    SetRole {
        member: Id,
        role: Role,
    },
    Suspend {
        member: Id,
        suspended: bool,
    },
    Kick(Id),
    Ban(Id),
    /// Hides a person on this device; see `Member::blocked`.
    Block {
        member: Id,
        blocked: bool,
    },
    SetCustomRole {
        member: Id,
        role: Id,
    },

    // Org
    CreateInvite {
        ttl_hours: Option<u32>,
        uses: Option<u32>,
        role: Option<Role>,
    },
    ForgetInviteLink,
    /// A link without an invite, for orgs that take people without one. Shown as `new_invite_link`.
    ShareLink,
    RevokeInvite(Id),
    AnswerJoinRequest {
        request: Id,
        accept: bool,
    },
    /// The owner: `role` None makes a new one.
    SaveCustomRole {
        role: Option<Id>,
        name: String,
        base: Role,
        grants: Vec<String>,
    },
    DeleteCustomRole(Id),
    /// Admins; an empty image takes the picture away.
    SetOrgPicture {
        picture: Picture,
        image: Vec<u8>,
    },
    ChangePolicy(Vec<(String, Value)>),
    RevokeDevice(Vec<u8>),
    /// The person's own answer to a warning that their recovery kit was used: this device was them. Kept on this
    /// device alone, since a thief's device could otherwise answer for them.
    RecoveryWasMine {
        device: Vec<u8>,
        at: i64,
    },

    // Calls
    StartCall {
        conversation: Id,
        video: bool,
    },
    AnswerCall {
        video: bool,
    },
    /// Declines, leaves or cancels.
    EndCall,
    SetMicrophone(bool),
    SetCamera(bool),
    SetScreen(bool),
    /// An emoji everyone in the call sees for a moment.
    ReactInCall(String),
    /// Lists the cameras, microphones, speakers and screens into `Call::devices`.
    RefreshCallDevices,
    /// The call takes the devices now chosen in the settings. `ChangeSettings` does this by itself.
    UseCallDevices,
    /// Saves a picture and a short clip of `source` in `folder`. The person captured is told, unless the org says not to.
    /// Never written down (see `messages::lasting`), and `Source` can't be.
    #[serde(skip)]
    CaptureCall {
        source: Source,
        folder: PathBuf,
    },
}
