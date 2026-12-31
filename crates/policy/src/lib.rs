//! Org settings as data: the server enforces them, and both interfaces draw their forms from them.
//! The list is `docs/org-settings.md`; the agent that fills [`SETTINGS`] keeps the two the same.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Flag(bool),
    Number(i64),
    Text(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Kind {
    Flag,
    Number { min: i64, max: i64, unit: Unit },
    /// One of these values, each with its label.
    Choice(&'static [(&'static str, &'static str)]),
    Text { max_chars: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Unit {
    Count,
    Bytes,
    Milliseconds,
    Hours,
    Days,
    BitsPerSecond,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum EnforcedBy {
    /// The server guarantees it.
    Server,
    /// Clients are asked to honour it.
    Client,
    /// The server can, in server-readable channels only.
    ServerWhenReadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Group {
    Joining,
    Channels,
    Messages,
    Files,
    Calls,
    Security,
    Retention,
    Moderation,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Default_ {
    Flag(bool),
    Number(i64),
    Text(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Setting {
    /// "files.max_bytes". Never renamed once released.
    pub key: &'static str,
    pub group: Group,
    pub label: &'static str,
    /// One sentence, plain words.
    pub help: &'static str,
    pub kind: Kind,
    pub default: Default_,
    pub enforced_by: EnforcedBy,
    /// Server code or client code acts on it today. The forms show only these.
    pub works: bool,
}

/// An org's values. Keys not set answer their default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub values: BTreeMap<String, Value>,
}
