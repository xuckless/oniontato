//! The keys of one call's signals. Each comes from one epoch of the conversation's MLS group, so whoever is removed
//! can't make the next one. Devices reach a new epoch at slightly different moments; meanwhile the last key still
//! opens for a little while, and what is sealed with a key we don't have yet waits.

use std::collections::{BTreeMap, HashMap};

use oniontato_crypto::{CallKey, CallRoute, Core};
use oniontato_protocol::{
    self as protocol, CallSignalContent, SignedCallSignal, prost::Message as _,
};
use zeroize::Zeroizing;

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

/// The numbers of signals. A device's own only rise, also across its restarts as long as its clock does not go back;
/// of the others' the highest taken is kept for each call, longer than the call's keys, so that joining a call again
/// takes nothing twice.
#[derive(Default)]
pub(crate) struct Numbers {
    sent: u64,
    taken: HashMap<(Id, Vec<u8>), u64>,
}

impl Numbers {
    pub(super) fn next(&mut self, now: i64) -> u64 {
        self.sent = (self.sent + 1).max(now.unsigned_abs());
        self.sent
    }

    /// False: this one, or a later one, has been taken.
    pub(super) fn take(&mut self, call: Id, from: &[u8], number: u64) -> bool {
        let last = self.taken.entry((call, from.to_vec())).or_default();
        let new = number > *last;
        *last = number.max(*last);
        new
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

    /// Signed by this device, then sealed, so that the server sees neither.
    pub(super) fn seal(
        &self,
        core: &Core,
        from: &[u8],
        to: &[u8],
        content: &CallSignalContent,
    ) -> Result<protocol::CallSignal, Error> {
        let (key, _) = self
            .ring
            .keys
            .get(&self.ring.newest)
            .ok_or(Error::Protocol)?;
        let route = CallRoute {
            conversation: self.conversation.0,
            call: self.call.0,
            epoch: self.ring.newest,
            from,
            to,
        };
        let content = content.encode_to_vec();
        let signed = SignedCallSignal {
            signature: core.sign_call_signal(&route, &content)?.into(),
            content: content.into(),
        };
        let signed = Zeroizing::new(signed.encode_to_vec());
        Ok(protocol::CallSignal {
            call_id: self.call.0.to_vec().into(),
            device_id: to.to_vec().into(),
            sealed: key.seal(from, to, &signed)?.into(),
            epoch: self.ring.newest,
        })
    }

    /// The content, when the sender's own device signed it for here. None: it waits for the key of its epoch.
    pub(super) fn open(
        &mut self,
        core: &Core,
        me: &[u8],
        signal: &protocol::CallSignal,
        now: i64,
    ) -> Result<Option<CallSignalContent>, Error> {
        match self.ring.look(signal.epoch, now) {
            Look::Open(key) => {
                let plain = key.open(&signal.device_id, me, &signal.sealed)?;
                let signed =
                    SignedCallSignal::decode(plain.as_slice()).map_err(|_| Error::Protocol)?;
                let route = CallRoute {
                    conversation: self.conversation.0,
                    call: self.call.0,
                    epoch: signal.epoch,
                    from: &signal.device_id,
                    to: me,
                };
                core.verify_call_signal(&route, &signed.content, &signed.signature)?;
                let content = CallSignalContent::decode(signed.content);
                content.map(Some).map_err(|_| Error::Protocol)
            }
            Look::Wait if self.held.len() < HELD => {
                self.held.push((signal.clone(), now + OVERLAP_MS));
                Ok(None)
            }
            Look::Wait => Err(Error::Invalid("too many call signals wait for a key")),
            Look::TooOld => Err(Error::Invalid("a call signal of an epoch long gone")),
        }
    }

    /// Those that waited and whose epoch has now come, in the order they came.
    pub(super) fn held(&mut self, now: i64) -> Vec<protocol::CallSignal> {
        self.held.retain(|(_, until)| *until > now);
        let newest = self.ring.newest;
        self.held
            .extract_if(.., |(signal, _)| signal.epoch <= newest)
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

    #[test]
    fn a_number_is_taken_once() {
        let (one, two) = (Id([1; 16]), Id([2; 16]));
        let mut numbers = Numbers::default();
        for (name, call, from, number, wanted) in [
            ("the first", one, b"a", 5, true),
            ("the same again", one, b"a", 5, false),
            ("an older one", one, b"a", 4, false),
            ("a later one", one, b"a", 9, true),
            ("another device's", one, b"b", 5, true),
            ("another call's", two, b"a", 5, true),
            ("unnumbered", two, b"b", 0, false),
        ] {
            assert_eq!(numbers.take(call, from, number), wanted, "{name}");
        }
        // Its own rise with the clock, and without it.
        assert_eq!(numbers.next(100), 100);
        assert_eq!(numbers.next(100), 101);
        assert_eq!(numbers.next(50), 102);
        assert_eq!(numbers.next(200), 200);
    }

    const CHAT: [u8; 16] = [3; 16];
    const CALL: Id = Id([4; 16]);

    /// An account with a device, as a group knows it.
    struct Member {
        core: Core,
        device: Vec<u8>,
        listed: oniontato_crypto::MemberDevice,
    }

    impl Member {
        fn new(user: u8) -> Self {
            let mut core = Core::open(&[user; 32], Vec::new()).unwrap();
            let account = core.create_account([9; 16]).unwrap();
            let listed = oniontato_crypto::MemberDevice {
                user_id: vec![user; 16].into(),
                account_key: account.account_key.into(),
                device: Some(account.device.clone()),
            };
            Self {
                device: account.device.device_id.to_vec(),
                core,
                listed,
            }
        }
    }

    /// Ann, ben and cat in one group.
    fn group() -> [Member; 3] {
        let mut members = [1, 2, 3].map(Member::new);
        let listed: Vec<_> = members.iter().map(|m| m.listed.clone()).collect();
        let packages: Vec<_> = members[1..]
            .iter_mut()
            .map(|m| {
                let package = m.core.generate_key_packages(1).unwrap().remove(0);
                (m.device.clone(), package)
            })
            .collect();
        let [ann, others @ ..] = &mut members;
        ann.core.create_group(CHAT).unwrap();
        let commit = ann
            .core
            .reconcile(CHAT, &listed, &packages)
            .unwrap()
            .unwrap();
        ann.core.commit_accepted(CHAT).unwrap();
        for other in others {
            other.core.set_devices(CHAT, &listed).unwrap();
            other.core.join(&commit.welcome, CHAT).unwrap();
        }
        members
    }

    fn muted() -> CallSignalContent {
        CallSignalContent {
            body: Some(protocol::call_signal_content::Body::Restart(true)),
            sequence: 1,
        }
    }

    #[test]
    fn only_the_senders_own_signature_is_taken() {
        let [ann, ben, cat] = group();
        let mut keys = Keys::new(&ben.core, Id(CHAT), CALL).unwrap();
        let epoch = ben.core.epoch(CHAT).unwrap();
        let route = CallRoute {
            conversation: CHAT,
            call: CALL.0,
            epoch,
            from: &ann.device,
            to: &ben.device,
        };
        let content = muted().encode_to_vec();
        let mut altered = muted();
        altered.sequence = 2;
        let altered = altered.encode_to_vec();
        // Each is sealed as ann's signal to ben in this call, which every member of the group can do.
        for (name, signer, signed, sent, taken) in [
            ("ann's own", &ann, Some(route), &content, true),
            ("cat posing as ann", &cat, Some(route), &content, false),
            ("no signature", &ann, None, &content, false),
            (
                "moved from another call",
                &ann,
                Some(CallRoute {
                    call: [5; 16],
                    ..route
                }),
                &content,
                false,
            ),
            (
                "moved from another conversation",
                &ann,
                Some(CallRoute {
                    conversation: [5; 16],
                    ..route
                }),
                &content,
                false,
            ),
            (
                "moved from another receiver",
                &ann,
                Some(CallRoute {
                    to: &cat.device,
                    ..route
                }),
                &content,
                false,
            ),
            (
                "moved from another epoch",
                &ann,
                Some(CallRoute {
                    epoch: epoch + 1,
                    ..route
                }),
                &content,
                false,
            ),
            ("altered content", &ann, Some(route), &altered, false),
        ] {
            let signature = signed.map_or_else(Vec::new, |signed| {
                signer.core.sign_call_signal(&signed, &content).unwrap()
            });
            let signal = forged(&cat.core, &route, sent, signature);
            let opened = keys.open(&ben.core, &ben.device, &signal, 0);
            assert_eq!(opened.is_ok(), taken, "{name}");
        }
    }

    /// A signal sealed with the group's call key by whoever holds `core`, saying it goes `route`.
    fn forged(
        core: &Core,
        route: &CallRoute,
        content: &[u8],
        signature: Vec<u8>,
    ) -> protocol::CallSignal {
        let signed = SignedCallSignal {
            content: content.to_vec().into(),
            signature: signature.into(),
        };
        let key = core.call_key(route.conversation, route.call).unwrap();
        let sealed = key
            .seal(route.from, route.to, &signed.encode_to_vec())
            .unwrap();
        protocol::CallSignal {
            call_id: route.call.to_vec().into(),
            device_id: route.from.to_vec().into(),
            sealed: sealed.into(),
            epoch: route.epoch,
        }
    }

    #[test]
    fn a_device_removed_from_the_group_is_not_heard_while_its_key_still_opens() {
        let [mut ann, mut ben, cat] = group();
        let mut keys = Keys::new(&ben.core, Id(CHAT), CALL).unwrap();
        let theirs = Keys::new(&cat.core, Id(CHAT), CALL).unwrap();
        let signal = theirs
            .seal(&cat.core, &cat.device, &ben.device, &muted())
            .unwrap();
        // The server names the sender to the receiver.
        let signal = protocol::CallSignal {
            device_id: cat.device.clone().into(),
            ..signal
        };
        let opened = keys.open(&ben.core, &ben.device, &signal, 0).unwrap();
        assert_eq!(opened, Some(muted()));

        let listed = [ann.listed.clone(), ben.listed.clone()];
        let commit = ann.core.reconcile(CHAT, &listed, &[]).unwrap().unwrap();
        ann.core.commit_accepted(CHAT).unwrap();
        ben.core.decrypt(CHAT, &commit.commit).unwrap();
        assert!(keys.follow(&ben.core, 0), "a new epoch");
        assert!(keys.open(&ben.core, &ben.device, &signal, 1).is_err());
    }

    #[test]
    fn each_device_has_a_frame_key_of_its_own_for_each_epoch() {
        let [mut ann, mut ben, cat] = group();
        let key = |who: &Member, call: Id, of: &Member| {
            who.core.media_key(CHAT, call.0, &of.device).unwrap()
        };
        let first = key(&ann, CALL, &ann);
        for (name, other, same) in [
            ("as another member derives it", key(&ben, CALL, &ann), true),
            ("another device's", key(&ann, CALL, &ben), false),
            ("another call's", key(&ann, Id([5; 16]), &ann), false),
        ] {
            assert_eq!(other.0, first.0, "{name}");
            assert_eq!(*other.1 == *first.1, same, "{name}");
        }

        let listed = [ann.listed.clone(), ben.listed.clone()];
        let commit = ann.core.reconcile(CHAT, &listed, &[]).unwrap().unwrap();
        ann.core.commit_accepted(CHAT).unwrap();
        ben.core.decrypt(CHAT, &commit.commit).unwrap();
        let next = key(&ann, CALL, &ann);
        assert_eq!(next.0, first.0 + 1);
        assert_ne!(*next.1, *first.1);
        assert_eq!(*next.1, *key(&ben, CALL, &ann).1);
        // Cat, removed, is left with the epoch it was in.
        assert_eq!(key(&cat, CALL, &ann).0, first.0);
    }
}
