//! What effects tell the reducer. Private: the interface only sends `Action`s.

use std::sync::Arc;

use oniontato_policy::Policy;
use tokio::sync::mpsc;

use crate::{
    AccountId, Action, Id,
    features::FeatureEvent,
    join::Joined,
    state::{
        Account, Aside, Connection, Conversation, Join, Keeps, KitStatus, KitStep, Link,
        LocalSettings, Lock, Member, Message, Older, RecoveryWarning,
    },
};

/// Everything the engine takes in, in one queue.
pub(crate) enum Input {
    /// Ends the engine as a crash would.
    #[cfg(feature = "test-roots")]
    Vanish,
    Action(Action),
    Event(Event),
    /// An account is ready to run.
    Start(Box<Joined>),
    /// The interface let go of the client.
    Stop,
}

pub(crate) enum Event {
    Settings(LocalSettings),
    Notice {
        text: String,
        problem: bool,
    },
    Kit(KitStatus),
    KitStep(KitStep),
    Join(Join),
    Link(Link),
    Lock(Lock),
    /// An account as loaded from disk.
    Account(Box<Account>),
    Change(AccountId, Change),
    Feature(AccountId, FeatureEvent),
}

/// One change inside one account.
pub(crate) enum Change {
    Removed,
    Connection(Connection),
    Recoveries(Vec<RecoveryWarning>),
    /// The person said this use of their kit was them.
    RecoveryAnswered {
        device: Vec<u8>,
        at: i64,
    },
    Org {
        name: String,
        icon: Option<Arc<[u8]>>,
        banner: Option<Arc<[u8]>>,
        me: Id,
    },
    Policy(Arc<Policy>),
    Keeps(Keeps),
    CallsMayFail(bool),
    Members(Vec<Member>),
    MemberRemoved(Id),
    Conversation(Box<Conversation>),
    ConversationRemoved(Id),
    Open(Id),
    /// What was typed comes back to the composer.
    Draft {
        conversation: Id,
        text: String,
    },
    /// The newest page, replacing what was loaded.
    Timeline {
        conversation: Id,
        messages: Vec<Message>,
        older: Older,
    },
    /// A page before what is loaded.
    Older {
        conversation: Id,
        messages: Vec<Message>,
        older: Older,
    },
    Message {
        conversation: Id,
        message: Box<Message>,
    },
    MessageRemoved {
        conversation: Id,
        message: Id,
    },
    Aside(Aside),
    Typing {
        conversation: Id,
        user: Id,
        on: bool,
    },
}

#[derive(Clone)]
pub(crate) struct Emit(pub mpsc::UnboundedSender<Input>);

impl Emit {
    pub(crate) fn send(&self, event: Event) {
        // Fails only when the client is shutting down.
        let _ = self.0.send(Input::Event(event));
    }

    pub(crate) fn change(&self, account: AccountId, change: Change) {
        self.send(Event::Change(account, change));
    }

    pub(crate) fn problem(&self, error: impl std::fmt::Display) {
        self.send(Event::Notice {
            text: error.to_string(),
            problem: true,
        });
    }
}
