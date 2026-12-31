//! Org settings as data: the server enforces them, and both interfaces draw their forms from them.
//! The list is `docs/org-settings.md`; a test keeps the two the same.
//!
//! Read a value with the typed getters and the [`keys`] constants:
//! `policy.number(keys::FILES_MAX_BYTES)`, `policy.who(keys::CHANNELS_WHO_MAY_CREATE).allows(role)`.
//!
//! Conventions: a number of 0 means "no limit" or "off" where the setting's help says so (see [`Policy::limit`]);
//! lists are comma separated text (see [`Policy::list`]).

use std::collections::BTreeMap;

use oniontato_protocol as protocol;
use serde::{Deserialize, Serialize};

/// Declares [`keys`] and [`SETTINGS`] together, so that no key is written twice.
macro_rules! settings {
    ($($konst:ident = $key:literal, $group:ident, $by:ident, $works:literal, $label:literal, $help:literal,
       $kind:expr, $default:expr;)*) => {
        /// Every setting's key.
        pub mod keys {
            $(pub const $konst: &str = $key;)*
        }

        /// Every setting, in the order forms show them.
        pub static SETTINGS: &[Setting] = &[$(Setting {
            key: $key,
            group: Group::$group,
            label: $label,
            help: $help,
            kind: $kind,
            default: $default,
            enforced_by: EnforcedBy::$by,
            works: $works,
        }),*];
    };
}

pub mod choices;
mod rules;
mod settings;
pub use rules::{Refusal, Said};
mod syntax;
pub use settings::{SETTINGS, keys};
pub use syntax::{IpRange, version};

pub const KIB: i64 = 1024;
pub const MIB: i64 = 1024 * KIB;
pub const GIB: i64 = 1024 * MIB;
pub const MINUTE_MS: i64 = 60_000;
pub const HOUR_MS: i64 = 60 * MINUTE_MS;
pub const DAY_MS: i64 = 24 * HOUR_MS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Flag(bool),
    Number(i64),
    Text(String),
}

impl TryFrom<&serde_json::Value> for Value {
    type Error = ();

    /// Fails on null, fractions, numbers past `i64`, arrays and objects.
    fn try_from(json: &serde_json::Value) -> Result<Self, ()> {
        match json {
            serde_json::Value::Bool(flag) => Ok(Self::Flag(*flag)),
            serde_json::Value::Number(number) => number.as_i64().map(Self::Number).ok_or(()),
            serde_json::Value::String(text) => Ok(Self::Text(text.clone())),
            _ => Err(()),
        }
    }
}

impl From<Value> for serde_json::Value {
    fn from(value: Value) -> Self {
        match value {
            Value::Flag(flag) => flag.into(),
            Value::Number(number) => number.into(),
            Value::Text(text) => text.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Kind {
    Flag,
    Number {
        min: i64,
        max: i64,
        unit: Unit,
    },
    /// One of these values, each with its label.
    Choice(&'static [(&'static str, &'static str)]),
    Text {
        max_chars: u32,
    },
    /// The id of a picture that is sent and fetched by itself; empty: none.
    Picture,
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
    /// The server owner's settings. Listed for reference; their values live in the server's configuration, not in an
    /// org's [`Policy`].
    Server,
    /// Connections to other orgs, after 1.0.
    Connections,
}

impl Group {
    pub const ALL: [Self; 10] = [
        Self::Joining,
        Self::Channels,
        Self::Messages,
        Self::Files,
        Self::Calls,
        Self::Security,
        Self::Retention,
        Self::Moderation,
        Self::Server,
        Self::Connections,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Joining => "Identity and joining",
            Self::Channels => "Roles and channels",
            Self::Messages => "Messages",
            Self::Files => "Files",
            Self::Calls => "Calls",
            Self::Security => "Encryption and security",
            Self::Retention => "Retention and privacy",
            Self::Moderation => "Moderation",
            Self::Server => "Server",
            Self::Connections => "Connections to other orgs",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum DefaultValue {
    Flag(bool),
    Number(i64),
    Text(&'static str),
}

impl From<DefaultValue> for Value {
    fn from(default: DefaultValue) -> Self {
        match default {
            DefaultValue::Flag(flag) => Self::Flag(flag),
            DefaultValue::Number(number) => Self::Number(number),
            DefaultValue::Text(text) => Self::Text(text.to_owned()),
        }
    }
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
    pub default: DefaultValue,
    pub enforced_by: EnforcedBy,
    /// Server code or client code acts on it today. The forms show only these.
    pub works: bool,
}

impl Setting {
    /// Whether `value` has this setting's type and is within its limits.
    pub fn validate(&self, value: &Value) -> Result<(), PolicyError> {
        let problem = match (self.kind, value) {
            (Kind::Flag, Value::Flag(_)) => return Ok(()),
            (Kind::Number { min, max, .. }, Value::Number(number)) => {
                if (min..=max).contains(number) {
                    return Ok(());
                }
                format!("must be from {min} to {max}")
            }
            (Kind::Choice(choices), Value::Text(text)) => {
                if choices.iter().any(|(value, _)| value == text) {
                    return Ok(());
                }
                "is not one of the choices".to_owned()
            }
            (Kind::Text { max_chars }, Value::Text(text))
                if text.chars().count() > max_chars as usize =>
            {
                format!("is longer than {max_chars} characters")
            }
            (Kind::Text { .. } | Kind::Picture, Value::Text(text)) => {
                let rule = syntax::RULES.iter().find(|(key, ..)| *key == self.key);
                match rule {
                    Some((_, reads, problem)) if !text.is_empty() && !reads(text) => {
                        (*problem).to_owned()
                    }
                    _ => return Ok(()),
                }
            }
            (Kind::Flag, _) => "must be on or off".to_owned(),
            (Kind::Number { .. }, _) => "must be a whole number".to_owned(),
            (Kind::Choice(_) | Kind::Text { .. } | Kind::Picture, _) => "must be text".to_owned(),
        };
        Err(PolicyError::Invalid {
            key: self.key,
            problem: format!("{} {problem}.", self.label),
        })
    }
}

/// The setting named `key`.
pub fn find(key: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|setting| setting.key == key)
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PolicyError {
    #[error("There is no setting with that name.")]
    Unknown { key: String },
    #[error("This belongs to the server's configuration, not to an org.")]
    NotOrg { key: &'static str },
    /// `problem` is a whole sentence, safe to show.
    #[error("{problem}")]
    Invalid { key: &'static str, problem: String },
}

impl PolicyError {
    /// The setting at fault: for `Error.setting` on the wire and `ApiError.field`.
    pub fn key(&self) -> &str {
        match self {
            Self::Unknown { key } => key,
            Self::NotOrg { key } | Self::Invalid { key, .. } => key,
        }
    }
}

/// The setting `key` names, if an org may hold a value for it and `value` fits.
fn check(key: &str, value: &Value) -> Result<&'static Setting, PolicyError> {
    let setting = find(key).ok_or_else(|| PolicyError::Unknown {
        key: key.to_owned(),
    })?;
    if setting.group == Group::Server {
        return Err(PolicyError::NotOrg { key: setting.key });
    }
    setting.validate(value)?;
    Ok(setting)
}

/// For "who may" settings. [`Who::allows`] takes the protocol's role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Owner,
    Admins,
    /// Members and up; not guests.
    Everyone,
}

impl Who {
    pub fn lowest_role(self) -> protocol::Role {
        match self {
            Self::Owner => protocol::Role::Owner,
            Self::Admins => protocol::Role::Admin,
            Self::Everyone => protocol::Role::Member,
        }
    }

    pub fn allows(self, role: protocol::Role) -> bool {
        role as i32 >= self.lowest_role() as i32
    }
}

/// The "who may" settings a custom role can add to its base role. What the server may read stays the owner's.
pub const GRANTS: [&str; 5] = [
    keys::JOINING_WHO_MAY_INVITE,
    keys::CHANNELS_WHO_MAY_CREATE,
    keys::CHANNELS_WHO_MAY_CREATE_GROUPS,
    keys::CHANNELS_WHO_MAY_MENTION_EVERYONE,
    keys::CALLS_WHO_MAY_START_GROUP_CALLS,
];

/// An org's values. Keys not set answer their default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub values: BTreeMap<String, Value>,
}

impl Policy {
    /// The value in force: the one set if it is still valid, else the default. None for an unknown key.
    pub fn get(&self, key: &str) -> Option<Value> {
        let setting = find(key)?;
        match self.values.get(key) {
            Some(value) if setting.validate(value).is_ok() => Some(value.clone()),
            _ => Some(setting.default.into()),
        }
    }

    /// False for a key that is not a flag.
    pub fn flag(&self, key: &str) -> bool {
        self.get(key) == Some(Value::Flag(true))
    }

    /// 0 for a key that is not a number.
    pub fn number(&self, key: &str) -> i64 {
        match self.get(key) {
            Some(Value::Number(number)) => number,
            _ => 0,
        }
    }

    /// For numbers where 0 means "no limit": None then.
    pub fn limit(&self, key: &str) -> Option<u64> {
        u64::try_from(self.number(key))
            .ok()
            .filter(|number| *number > 0)
    }

    /// Text and choices; empty for a key that is neither.
    pub fn text(&self, key: &str) -> String {
        match self.get(key) {
            Some(Value::Text(text)) => text,
            _ => String::new(),
        }
    }

    /// A comma separated text, trimmed, without empty entries.
    pub fn list(&self, key: &str) -> Vec<String> {
        syntax::items(&self.text(key)).map(str::to_owned).collect()
    }

    /// A "who may" setting. Anything unreadable answers the strictest.
    pub fn who(&self, key: &str) -> Who {
        match self.text(key).as_str() {
            "everyone" => Who::Everyone,
            "admins" => Who::Admins,
            _ => Who::Owner,
        }
    }

    /// Whether someone with this role, and what their custom role adds, may do what a "who may" setting is about.
    pub fn allows(&self, key: &str, role: protocol::Role, grants: &[String]) -> bool {
        self.who(key).allows(role)
            || (self.flag(keys::CHANNELS_CUSTOM_ROLES) && grants.iter().any(|grant| grant == key))
    }

    /// Whether the org takes connections from `address`.
    pub fn admits(&self, address: std::net::IpAddr) -> bool {
        let within = |key| {
            syntax::items(&self.text(key))
                .filter_map(IpRange::parse)
                .any(|range| range.contains(address))
        };
        !within(keys::SECURITY_BLOCKED_IPS)
            && (self.text(keys::SECURITY_ALLOWED_IPS).is_empty()
                || within(keys::SECURITY_ALLOWED_IPS))
    }

    pub fn set(&mut self, key: &str, value: Value) -> Result<(), PolicyError> {
        self.apply([(key.to_owned(), value)])
    }

    /// Changes the keys given and no others. All or nothing: on an error the policy is as it was.
    pub fn apply(
        &mut self,
        changes: impl IntoIterator<Item = (String, Value)>,
    ) -> Result<(), PolicyError> {
        let mut next = self.clone();
        let mut changed = Vec::new();
        for (key, value) in changes {
            let setting = check(&key, &value)?;
            changed.push(setting.key);
            next.values.insert(key, value);
        }
        next.check_timers(&changed)?;
        *self = next;
        Ok(())
    }

    /// Shortest ≤ default ≤ longest disappearing timer.
    fn check_timers(&self, changed: &[&str]) -> Result<(), PolicyError> {
        let order = [
            keys::MESSAGES_DISAPPEAR_MIN_MS,
            keys::MESSAGES_DISAPPEAR_DEFAULT_MS,
            keys::MESSAGES_DISAPPEAR_MAX_MS,
        ];
        let Some(key) = order.into_iter().find(|key| changed.contains(key)) else {
            return Ok(());
        };
        if order.map(|key| self.number(key)).is_sorted() {
            return Ok(());
        }
        let problem =
            "The default disappearing timer must be between the shortest and the longest."
                .to_owned();
        Err(PolicyError::Invalid { key, problem })
    }

    /// Every org setting with the value in force.
    pub fn effective(&self) -> BTreeMap<String, Value> {
        SETTINGS
            .iter()
            .filter(|setting| setting.group != Group::Server)
            .filter_map(|setting| Some((setting.key.to_owned(), self.get(setting.key)?)))
            .collect()
    }

    /// Whether a server-readable channel takes a file of this name. The setting at fault otherwise.
    pub fn check_file_name(&self, name: &str) -> Result<(), &'static str> {
        // As it lands on disk: trailing dots and spaces are dropped.
        let name = name.trim_end_matches(['.', ' ']).to_lowercase();
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        let listed = |key| {
            self.text(key)
                .split(',')
                .map(|item| item.trim().trim_start_matches('.').to_lowercase())
                .filter(|item| !item.is_empty())
                .collect::<Vec<_>>()
        };
        let allowed = listed(keys::FILES_ALLOWED_TYPES);
        if !allowed.is_empty() && !allowed.iter().any(|item| item == extension) {
            return Err(keys::FILES_ALLOWED_TYPES);
        }
        if listed(keys::FILES_BLOCKED_TYPES)
            .iter()
            .any(|item| item == extension)
        {
            return Err(keys::FILES_BLOCKED_TYPES);
        }
        Ok(())
    }

    /// The values that were set, as the protocol's `Session.policy` and `Policy.settings`.
    pub fn to_wire(&self) -> Vec<protocol::Setting> {
        self.values
            .iter()
            .map(|(key, value)| wire_setting(key, value))
            .collect()
    }

    /// What a client received, or a server stored. Unknown keys (a newer peer) and bad values are dropped.
    pub fn from_wire(settings: &[protocol::Setting]) -> Self {
        let values = wire_values(settings)
            .filter(|(key, value)| check(key, value).is_ok())
            .collect();
        Self { values }
    }

    /// The server's `SetPolicy`: like [`Policy::apply`]. A setting without a value is refused.
    pub fn apply_wire(&mut self, settings: &[protocol::Setting]) -> Result<(), PolicyError> {
        if let Some(empty) = settings.iter().find(|setting| setting.value.is_none()) {
            return Err(PolicyError::Unknown {
                key: empty.key.clone(),
            });
        }
        self.apply(wire_values(settings))
    }
}

fn wire_setting(key: &str, value: &Value) -> protocol::Setting {
    use protocol::setting::Value as Wire;
    let value = match value {
        Value::Flag(flag) => Wire::Flag(flag.to_owned()),
        Value::Number(number) => Wire::Number(number.to_owned()),
        Value::Text(text) => Wire::Text(text.to_owned()),
    };
    protocol::Setting {
        key: key.to_owned(),
        value: Some(value),
    }
}

fn wire_values(settings: &[protocol::Setting]) -> impl Iterator<Item = (String, Value)> {
    use protocol::setting::Value as Wire;
    settings.iter().filter_map(|setting| {
        let value = match setting.value.as_ref()? {
            Wire::Flag(flag) => Value::Flag(*flag),
            Wire::Number(number) => Value::Number(*number),
            Wire::Text(text) => Value::Text(text.clone()),
        };
        Some((setting.key.clone(), value))
    })
}
