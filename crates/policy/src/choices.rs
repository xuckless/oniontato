//! The values of every [`crate::Kind::Choice`] setting, each with its label.

pub type Choices = &'static [(&'static str, &'static str)];

/// Read with [`crate::Policy::who`].
pub const WHO: Choices = &[
    ("owner", "Owner only"),
    ("admins", "Admins"),
    ("everyone", "Everyone"),
];
pub const JOIN_MODES: Choices = &[
    ("invite", "Invite only"),
    ("approval", "Approval"),
    ("open", "Open"),
];
pub const JOIN_ROLES: Choices = &[("guest", "Guest"), ("member", "Member")];
pub const DIRECTORY: Choices = &[
    ("all", "Everyone"),
    ("shared_channels", "People in shared channels"),
    ("admins", "Admins"),
];
pub const DIRECT: Choices = &[
    ("everyone", "Everyone"),
    ("shared_channels", "People in shared channels"),
    ("off", "Off"),
];
pub const DISAPPEARING: Choices = &[
    ("off", "Off"),
    ("optional", "Optional"),
    ("forced", "Forced"),
];
pub const RECEIPTS: Choices = &[
    ("off", "Off"),
    ("optional", "Each person chooses"),
    ("on", "Always on"),
];
pub const WHEN_FULL: Choices = &[
    ("refuse", "Refuse new files"),
    ("delete_oldest", "Delete the oldest files"),
];
pub const QUALITY: Choices = &[("original", "Original"), ("high", "High"), ("low", "Low")];
pub const ROUTES: Choices = &[
    ("peer", "Peer to peer allowed"),
    ("server", "Always through the server"),
];
pub const KEY_CHANGE: Choices = &[("warn", "Warn"), ("block", "Block until verified")];
pub const NOTIFICATION: Choices = &[
    ("full", "Full text"),
    ("sender", "Sender only"),
    ("hidden", "Hidden"),
];
pub const PRIVACY: Choices = &[("standard", "Standard"), ("private", "Private")];
pub const ON_LEAVE: Choices = &[("keep", "Keep"), ("erase", "Erase")];
pub const REPORTS: Choices = &[("owner", "Owner"), ("moderators", "Moderators")];
pub const CERTIFICATE: Choices = &[("automatic", "Automatic"), ("own", "Your own")];
pub const UPDATES: Choices = &[("automatic", "Automatic"), ("ask", "Ask first")];
pub const DASHBOARD: Choices = &[("local", "This computer"), ("network", "This network")];
pub const LOG_LEVELS: Choices = &[
    ("error", "Errors"),
    ("warn", "Warnings"),
    ("info", "Normal"),
    ("debug", "Detailed"),
];
pub const LINK_SCOPE: Choices = &[
    ("messages", "Messages only"),
    ("files", "Messages and files"),
    ("all", "Messages, calls and files"),
];
pub const FIRST_CONTACT: Choices = &[
    ("request", "Ask the person"),
    ("allowed", "Allowed"),
    ("blocked", "Blocked"),
];
