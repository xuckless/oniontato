//! What every effect gets, one for each signed-in account, and the errors effects return.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use oniontato_crypto::Core;
use oniontato_protocol as protocol;
use tokio::{sync::watch, time::Instant};

use crate::{
    AccountId, Id, MediaFactory,
    db::{Db, Table},
    event::Emit,
    net::Conn,
    state::{Account, AppState},
};

/// `Display` is shown to the person, so it never holds keys, tokens or message text.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("Could not read or write local data: {0}")]
    Storage(String),
    #[error(transparent)]
    Crypto(#[from] oniontato_crypto::Error),
    #[error("{}", .0.message)]
    Server(protocol::Error),
    #[error("Not connected to the server.")]
    Offline,
    #[error("The server answered with something unexpected.")]
    Protocol,
    #[error("{0}")]
    Invalid(&'static str),
    #[error("The transfer failed.")]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Media(#[from] oniontato_media::Error),
    #[error(transparent)]
    Kit(#[from] oniontato_crypto::KitError),
}

impl Error {
    /// The server's reason, when it gave one.
    pub(crate) fn code(&self) -> Option<protocol::ErrorCode> {
        match self {
            Self::Server(error) => Some(error.code()),
            _ => None,
        }
    }
}

/// The reply named beside a request: `reply!(ctx.conn.request(body).await?, Member)`.
macro_rules! reply {
    ($body:expr, $variant:ident) => {
        match $body {
            oniontato_protocol::server_frame::Body::$variant(value) => Ok(value),
            _ => Err($crate::ctx::Error::Protocol),
        }
    };
}
pub(crate) use reply;

/// Unix milliseconds, by this device's clock.
pub(crate) fn now() -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    #[cfg(feature = "test-roots")]
    let now = now + crate::trust::clock_error();
    now
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes)
        .map_err(|_| Error::Invalid("This system gives no random numbers."))?;
    Ok(bytes)
}

/// What an account's worker does later, at most once each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Due {
    /// Compare a conversation's group with its members.
    Reconcile(Id),
    /// The group is ahead of this device, and what would bring it there has not come: ask to be added again.
    Rejoin(Id),
    /// Send what waits.
    Flush,
}

pub(crate) struct Ctx {
    pub account: AccountId,
    pub conn: Conn,
    pub db: Db,
    pub core: Arc<Mutex<Core>>,
    pub emit: Emit,
    pub http: reqwest::Client,
    /// The client's data folder.
    pub dir: PathBuf,
    /// Set by `Client::media`; calls need it.
    pub media: Arc<Mutex<Option<MediaFactory>>>,
    pub states: watch::Receiver<Arc<AppState>>,
    /// One delivery at a time, so the outbox goes out in order.
    pub sending: tokio::sync::Mutex<()>,
    pub due: watch::Sender<BTreeMap<Due, Instant>>,
    /// The call this account rings with or is in.
    pub call: tokio::sync::Mutex<Option<crate::features::calls::Live>>,
    pub transfers: crate::features::files::Transfers,
    /// The keys of that call's signals, which follow the group's epochs.
    pub call_keys: Mutex<Option<crate::features::calls::Keys>>,
    /// The numbers of call signals, sent and taken.
    pub call_numbers: Mutex<crate::features::calls::Numbers>,
    /// Why the call with this id ends, as far as this device or another in it said; the last one that did.
    pub call_why: Mutex<Option<(Id, crate::state::CallEnd)>>,
    /// Told when `call_keys` gained one.
    pub new_call_key: Arc<tokio::sync::Notify>,
}

impl Ctx {
    /// Keeps how far this device's clock is from the server's, as the server says on signing in.
    pub(crate) fn heard_clock(&self, server_time: i64) -> Result<(), Error> {
        let ahead = server_time - now();
        self.db
            .write(Table::Meta, b"server_clock", 0, &ahead.to_be_bytes())
    }

    /// The server's time, as near as this device knows it: for what is compared with times the server gave.
    pub(crate) fn server_now(&self) -> i64 {
        let ahead = self.db.read(Table::Meta, b"server_clock").ok().flatten();
        now()
            + ahead
                .and_then(|b| b.try_into().ok())
                .map_or(0, i64::from_be_bytes)
    }

    /// Has the worker do this after `wait`, or when it was due already if that is sooner.
    pub(crate) fn later(&self, what: Due, wait: Duration) {
        let at = Instant::now() + wait;
        self.due.send_modify(|due| {
            due.entry(what)
                .and_modify(|old| *old = at.min(*old))
                .or_insert(at);
        });
    }

    /// Whether it was due; it no longer is.
    pub(crate) fn cancel(&self, what: Due) -> bool {
        let mut was = false;
        self.due
            .send_modify(|due| was = due.remove(&what).is_some());
        was
    }

    /// Waits for the next thing that is due, and takes it. Safe to drop while waiting.
    pub(crate) async fn next_due(&self) -> Due {
        let mut changes = self.due.subscribe();
        loop {
            let next = changes
                .borrow_and_update()
                .iter()
                .map(|(what, at)| (*at, *what))
                .min();
            // The sender lives in `self`, so `changed` always comes back with a change.
            match next {
                None => drop(changes.changed().await),
                Some((at, what)) => tokio::select! {
                    () = tokio::time::sleep_until(at) => {
                        self.cancel(what);
                        return what;
                    }
                    _ = changes.changed() => {}
                },
            }
        }
    }

    /// Runs a crypto call and persists whatever it changed, also when it failed halfway.
    pub(crate) fn crypto<T>(
        &self,
        f: impl FnOnce(&mut Core) -> oniontato_crypto::Result<T>,
    ) -> Result<T, Error> {
        let mut core = self.core();
        let out = f(&mut core);
        self.db.persist(&mut core)?;
        // Now, or never: the group forgets how to make the key of an epoch it has left.
        if let Some(keys) = self.call_keys().as_mut()
            && keys.follow(&core, now())
        {
            self.new_call_key.notify_one();
        }
        Ok(out?)
    }

    pub(crate) fn call_numbers(&self) -> MutexGuard<'_, crate::features::calls::Numbers> {
        self.call_numbers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Taken after [`Ctx::core`] where both are needed.
    pub(crate) fn call_keys(&self) -> MutexGuard<'_, Option<crate::features::calls::Keys>> {
        self.call_keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn core(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn state(&self) -> Arc<AppState> {
        self.states.borrow().clone()
    }

    /// This account as the interface sees it.
    pub(crate) fn me(&self) -> Option<Arc<Account>> {
        self.state()
            .accounts
            .iter()
            .find(|a| a.id == self.account)
            .cloned()
    }
}
