//! The keys of one call's signals. Each comes from one epoch of the conversation's MLS group, so whoever is removed
//! can't make the next one. Devices reach a new epoch at slightly different moments; meanwhile the last key still
//! opens for a little while, and what is sealed with a key we don't have yet waits.

use std::collections::BTreeMap;

use oniontato_crypto::{CallKey, Core};
use oniontato_protocol::{self as protocol, CallSignalContent};

use crate::{Id, ctx::Error};

/// How long an older epoch's key goes on opening signals, and how long a newer one's signals wait. A device that is
/// further behind than this has no connection.
const OVERLAP_MS: i64 = 30_000;
/// Signals that may wait.
const HELD: usize = 256;

/// What to do with a signal of some epoch.
#[derive(Debug, PartialEq, Eq)]
enum Look<K> {
    Open(K),
    Wait,
    TooOld,
}

struct Ring<K> {
    newest: u64,
    /// Each epoch's key; those before the newest with when they end.
    keys: BTreeMap<u64, (K, i64)>,
}

impl<K> Ring<K> {
    fn new(epoch: u64, key: K) -> Self {
        Self {
            newest: epoch,
            keys: BTreeMap::from([(epoch, (key, i64::MAX))]),
        }
    }

    fn turn(&mut self, epoch: u64, key: K, now: i64) {
        for (_, until) in self.keys.values_mut() {
            *until = (*until).min(now + OVERLAP_MS);
        }
        self.newest = epoch;
        self.keys.insert(epoch, (key, i64::MAX));
    }

    fn look(&mut self, epoch: u64, now: i64) -> Look<&K> {
        self.keys.retain(|_, (_, until)| *until > now);
        match self.keys.get(&epoch) {
            Some((key, _)) => Look::Open(key),
            None if epoch > self.newest => Look::Wait,
            None => Look::TooOld,
        }
    }
}

pub(crate) struct Keys {
    conversation: Id,
    call: Id,
    ring: Ring<CallKey>,
    /// Signals of an epoch still to come, with when they are given up.
    held: Vec<(protocol::CallSignal, i64)>,
}

impl Keys {
    pub(super) fn new(core: &Core, conversation: Id, call: Id) -> Result<Self, Error> {
        let epoch = core.epoch(conversation.0).ok_or(Error::Invalid(
            "This device is still waiting for this conversation's keys.",
        ))?;
        let key = core.call_key(conversation.0, call.0)?;
        Ok(Self {
            conversation,
            call,
            ring: Ring::new(epoch, key),
            held: Vec::new(),
        })
    }

    /// Takes the key of the epoch the group is now in. True: it is a new one.
    pub(crate) fn follow(&mut self, core: &Core, now: i64) -> bool {
        // No epoch: this device was removed, and the call ends for it.
        let Some(epoch) = core
            .epoch(self.conversation.0)
            .filter(|epoch| *epoch != self.ring.newest)
        else {
            return false;
        };
        match core.call_key(self.conversation.0, self.call.0) {
            Ok(key) => {
                self.ring.turn(epoch, key, now);
                true
            }
            Err(error) => {
                log::warn!("a call's next key: {error}");
                false
            }
        }
    }

    pub(super) fn seal(
        &self,
        from: &[u8],
        to: &[u8],
        content: &CallSignalContent,
    ) -> Result<protocol::CallSignal, Error> {
        let (key, _) = self
            .ring
            .keys
            .get(&self.ring.newest)
            .ok_or(Error::Protocol)?;
        Ok(protocol::CallSignal {
            call_id: self.call.0.to_vec().into(),
            device_id: to.to_vec().into(),
            sealed: key.seal(from, to, content)?.into(),
            epoch: self.ring.newest,
        })
    }

    /// None: it waits for the key of its epoch.
    pub(super) fn open(
        &mut self,
        me: &[u8],
        signal: &protocol::CallSignal,
        now: i64,
    ) -> Result<Option<CallSignalContent>, Error> {
        match self.ring.look(signal.epoch, now) {
            Look::Open(key) => Ok(Some(key.open(&signal.device_id, me, &signal.sealed)?)),
            Look::Wait if self.held.len() < HELD => {
                self.held.push((signal.clone(), now + OVERLAP_MS));
                Ok(None)
            }
            Look::Wait => Err(Error::Invalid("too many call signals wait for a key")),
            Look::TooOld => Err(Error::Invalid("a call signal of an epoch long gone")),
        }
    }

    /// What waited, in the order it came; those whose key is still missing come back to wait.
    pub(super) fn held(&mut self, now: i64) -> Vec<protocol::CallSignal> {
        self.held.retain(|(_, until)| *until > now);
        std::mem::take(&mut self.held)
            .into_iter()
            .map(|(signal, _)| signal)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_opens_in_its_time() {
        let mut ring = Ring::new(4, "four");
        assert_eq!(ring.look(5, 0), Look::Wait);
        ring.turn(5, "five", 1000);
        for (name, epoch, now, wanted) in [
            ("the newest", 5, 1000, Look::Open(&"five")),
            ("the one before, at once", 4, 1000, Look::Open(&"four")),
            (
                "and for a while",
                4,
                1000 + OVERLAP_MS - 1,
                Look::Open(&"four"),
            ),
            ("one to come", 6, 1000, Look::Wait),
            ("one from before the call", 3, 1000, Look::TooOld),
            (
                "the one before, too late",
                4,
                1000 + OVERLAP_MS,
                Look::TooOld,
            ),
            (
                "the newest doesn't end",
                5,
                i64::MAX - 1,
                Look::Open(&"five"),
            ),
        ] {
            assert_eq!(ring.look(epoch, now), wanted, "{name}");
        }
    }

    #[test]
    fn a_second_turn_gives_an_old_key_no_more_time() {
        let mut ring = Ring::new(1, 'a');
        ring.turn(2, 'b', 0);
        ring.turn(3, 'c', OVERLAP_MS - 1);
        assert_eq!(ring.look(1, OVERLAP_MS), Look::TooOld);
        assert_eq!(ring.look(2, OVERLAP_MS), Look::Open(&'b'));
    }
}
