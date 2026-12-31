//! MLS groups. The group id is the conversation id, every leaf is a device and its credential is the device id.
//! A group's own lifecycle (operational, commit pending, removed) is OpenMLS's, kept in its storage.

use std::collections::BTreeMap;

use oniontato_protocol::{Content, SignedCallSignal, context, sign};
use openmls::prelude::{
    tls_codec::{Deserialize as _, Serialize as _},
    *,
};
use openmls_basic_credential::SignatureKeyPair;
use prost::{Message, encoding::encoded_len_varint};
use zeroize::Zeroizing;

use crate::{CallKey, Core, Error, MemberDevice, Result, identity::signed};

/// 0x004D: X-Wing hybrid post-quantum KEM, ChaCha20-Poly1305, SHA-256, Ed25519.
const CIPHERSUITE: Ciphersuite = Ciphersuite::MLS_256_XWING_CHACHA20POLY1305_SHA256_Ed25519;
/// Late messages still decrypt: this many epochs back, and this far out of order.
const PAST_EPOCHS: usize = 5;
const OUT_OF_ORDER: u32 = 100;
const FORWARD_DISTANCE: u32 = 1000;
const MAX_KEY_PACKAGES: u32 = 100;
/// Encoded content sizes; beyond the last, multiples of it.
const PAD_STEPS: [usize; 4] = [256, 1024, 4096, 16384];

/// A device as a leaf has it: its id, then the half of its key that MLS signs with.
const LEAF: usize = 32 + sign::CLASSICAL_PUBLIC;

/// For `SendCommit`; then [`Core::commit_accepted`] or [`Core::commit_refused`].
#[derive(Clone, Debug)]
pub struct PendingCommit {
    pub epoch: u64,
    pub commit: Vec<u8>,
    /// Empty when nobody was added.
    pub welcome: Vec<u8>,
    pub welcome_device_ids: Vec<Vec<u8>>,
}

/// Where one call signal belongs. All of it is signed, so none can be moved elsewhere.
#[derive(Clone, Copy, Debug)]
pub struct CallRoute<'a> {
    pub conversation: [u8; 16],
    pub call: [u8; 16],
    pub epoch: u64,
    /// Device ids.
    pub from: &'a [u8],
    pub to: &'a [u8],
}

impl CallRoute<'_> {
    fn bytes(&self, content: &[u8]) -> Result<Vec<u8>> {
        let device = |id: &[u8]| {
            <[u8; 32]>::try_from(id).map_err(|_| Error::InvalidInput("device id length"))
        };
        Ok([
            &self.call[..],
            &self.conversation,
            &self.epoch.to_be_bytes(),
            &device(self.from)?,
            &device(self.to)?,
            content,
        ]
        .concat())
    }
}

#[derive(Debug)]
pub enum Received {
    Content {
        device_id: Vec<u8>,
        content: Content,
    },
    /// A commit was applied. `removed`: it took this device out, and the group is gone.
    Commit { device_id: Vec<u8>, removed: bool },
}

/// Zeros in `padding` so the encoded size is exactly a step.
pub(crate) fn pad(content: &Content) -> Vec<u8> {
    let mut content = content.clone();
    content.padding = Default::default();
    let base = content.encoded_len();
    let last = PAD_STEPS[PAD_STEPS.len() - 1];
    let larger = (1..).map(|n| n * last).skip(1);
    // The field costs a tag, a length and the zeros; a few sizes can't be hit, so the next step is tried.
    let zeros = PAD_STEPS
        .into_iter()
        .chain(larger)
        .filter(|step| *step >= base)
        .find_map(|step| {
            let gap = step - base;
            match gap {
                0 => Some(0),
                _ => (1..gap)
                    .rev()
                    .take(6)
                    .find(|zeros| 1 + encoded_len_varint(*zeros as u64) + zeros == gap),
            }
        });
    content.padding = vec![0; zeros.unwrap_or(0)].into();
    content.encode_to_vec()
}

fn group_id(conversation: [u8; 16]) -> GroupId {
    GroupId::from_slice(&conversation)
}

fn parse(bytes: &[u8]) -> Result<MlsMessageIn> {
    MlsMessageIn::tls_deserialize_exact(bytes)
        .map_err(|_| Error::InvalidInput("not an MLS message"))
}

/// The key each device of the group signs with, by its id.
fn leaves(group: &MlsGroup) -> BTreeMap<Vec<u8>, Vec<u8>> {
    group
        .members()
        .map(|member| {
            let device = member.credential.serialized_content().to_vec();
            (device, member.signature_key)
        })
        .collect()
}

impl Core {
    fn signer(&self) -> Result<(SignatureKeyPair, CredentialWithKey)> {
        let keys = self.device_keys()?;
        let public = keys.public()[..sign::CLASSICAL_PUBLIC].to_vec();
        let credential = CredentialWithKey {
            credential: BasicCredential::new(keys.id().to_vec()).into(),
            signature_key: public.clone().into(),
        };
        Ok((
            SignatureKeyPair::from_raw(
                CIPHERSUITE.signature_algorithm(),
                keys.classical_seed().to_vec(),
                public,
            ),
            credential,
        ))
    }

    fn load(&self, conversation: [u8; 16]) -> Result<Option<MlsGroup>> {
        MlsGroup::load(self.provider.storage(), &group_id(conversation))
            .map_err(|_| Error::Storage("loading the group"))
    }

    fn group(&self, conversation: [u8; 16]) -> Result<MlsGroup> {
        self.load(conversation)?
            .ok_or(Error::State("no group for this conversation"))
    }

    fn forget(&self, group: &mut MlsGroup) -> Result<()> {
        group
            .delete(self.provider.storage())
            .map_err(|_| Error::Storage("deleting the group"))
    }

    pub fn generate_key_packages(&mut self, n: u32) -> Result<Vec<Vec<u8>>> {
        if !(1..=MAX_KEY_PACKAGES).contains(&n) {
            return Err(Error::InvalidInput("key package count"));
        }
        self.account()?;
        let (signer, credential) = self.signer()?;
        (0..n)
            .map(|_| {
                KeyPackage::builder()
                    .build(CIPHERSUITE, &self.provider, &signer, credential.clone())
                    .map_err(|_| Error::Crypto("key package"))?
                    .key_package()
                    .tls_serialize_detached()
                    .map_err(|_| Error::Crypto("key package encoding"))
            })
            .collect()
    }

    /// Records who the server lists in the conversation; all certs must verify. Commits and welcomes are checked
    /// against this list.
    pub fn set_devices(&mut self, conversation: [u8; 16], wanted: &[MemberDevice]) -> Result<()> {
        let org_id = self
            .account()?
            .org_id
            .as_slice()
            .try_into()
            .map_err(|_| Error::Storage("org id"))?;
        let mut list = Vec::with_capacity(wanted.len() * LEAF);
        for member in wanted {
            let device = member
                .device
                .as_ref()
                .filter(|device| {
                    sign::device_cert_valid(
                        &member.account_key,
                        &org_id,
                        &device.device_id,
                        &device.key,
                        &device.cert,
                    )
                })
                .ok_or(Error::Crypto("device cert does not verify"))?;
            list.extend_from_slice(&device.device_id);
            list.extend_from_slice(&device.key[..sign::CLASSICAL_PUBLIC]);
        }
        self.devices.insert(conversation, list);
        Ok(())
    }

    /// Every leaf names a device and signs with that device's key, and each one not in `before` is listed.
    fn admit(
        &self,
        conversation: [u8; 16],
        group: &MlsGroup,
        before: &BTreeMap<Vec<u8>, Vec<u8>>,
    ) -> Result<()> {
        let keys = self.device_keys()?;
        let own = [&keys.id()[..], &keys.public()[..sign::CLASSICAL_PUBLIC]].concat();
        let list = self
            .devices
            .get(&conversation)
            .map_or(&[][..], Vec::as_slice);
        let admitted = group.members().all(|member| {
            let device = member.credential.serialized_content();
            let leaf = [device, &member.signature_key].concat();
            leaf == own
                || before.get(device) == Some(&member.signature_key)
                || list.chunks(LEAF).any(|listed| listed == leaf)
        });
        admitted.then_some(()).ok_or(Error::Unlisted)
    }

    /// Runs `f`; if it fails, OpenMLS's storage is as before, so the same bytes can be tried again.
    fn atomically<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let poisoned = |_| Error::State("poisoned");
        let before = self
            .provider
            .storage()
            .values
            .read()
            .map_err(poisoned)?
            .clone();
        let result = f(self);
        if result.is_err() {
            *self
                .provider
                .storage()
                .values
                .write()
                .map_err(|_| Error::State("poisoned"))? = before;
        }
        result
    }

    pub fn create_group(&mut self, conversation: [u8; 16]) -> Result<()> {
        let (signer, credential) = self.signer()?;
        MlsGroup::builder()
            .with_group_id(group_id(conversation))
            .ciphersuite(CIPHERSUITE)
            .use_ratchet_tree_extension(true)
            .max_past_epochs(PAST_EPOCHS)
            .sender_ratchet_configuration(SenderRatchetConfiguration::new(
                OUT_OF_ORDER,
                FORWARD_DISTANCE,
            ))
            .build(&self.provider, &signer, credential)
            .map_err(|_| Error::State("creating the group"))?;
        Ok(())
    }

    /// The listed devices that have no leaf yet: claim a key package for each.
    pub fn missing_devices(
        &self,
        conversation: [u8; 16],
        wanted: &[MemberDevice],
    ) -> Result<Vec<Vec<u8>>> {
        let present = self
            .load(conversation)?
            .map(|group| leaves(&group))
            .unwrap_or_default();
        Ok(wanted
            .iter()
            .filter_map(|member| member.device.as_ref())
            .map(|device| device.device_id.to_vec())
            .filter(|id| !present.contains_key(id))
            .collect())
    }

    /// Makes the leaves equal `wanted`; `packages` are (device id, key package). A missing device without a package
    /// stays missing. `None`: nothing to do. A group still at epoch 0 always commits, which creates it on the server.
    pub fn reconcile(
        &mut self,
        conversation: [u8; 16],
        wanted: &[MemberDevice],
        packages: &[(Vec<u8>, Vec<u8>)],
    ) -> Result<Option<PendingCommit>> {
        self.set_devices(conversation, wanted)?;
        let mut group = self.group(conversation)?;
        // A commit nobody answered for (a restart) is made again; the server refuses it if the first one won.
        group
            .clear_pending_commit(self.provider.storage())
            .map_err(|_| Error::Storage("clearing a commit"))?;
        let missing = self.missing_devices(conversation, wanted)?;
        let list = &self.devices[&conversation];
        let own = group.own_leaf_index();
        let removals: Vec<_> = group
            .members()
            .filter(|member| {
                let device = member.credential.serialized_content();
                member.index != own && !list.chunks(LEAF).any(|listed| &listed[..32] == device)
            })
            .map(|member| member.index)
            .collect();
        let mut added = Vec::new();
        let mut adds = Vec::new();
        for (device_id, bytes) in packages.iter().filter(|(id, _)| missing.contains(id)) {
            let package = KeyPackageIn::tls_deserialize_exact(bytes)
                .ok()
                .and_then(|package| {
                    package
                        .validate(self.provider.crypto(), ProtocolVersion::Mls10)
                        .ok()
                })
                .filter(|package| {
                    let leaf = package.leaf_node();
                    let device = leaf.credential().serialized_content();
                    let as_listed = [device, leaf.signature_key().as_slice()].concat();
                    package.ciphersuite() == CIPHERSUITE
                        && device == device_id
                        && list.chunks(LEAF).any(|listed| listed == as_listed)
                })
                .ok_or(Error::Crypto("key package does not verify"))?;
            added.push(device_id.clone());
            adds.push(package);
        }
        let epoch = group.epoch().as_u64();
        if epoch > 0 && adds.is_empty() && removals.is_empty() {
            return Ok(None);
        }
        let (signer, _) = self.signer()?;
        let failed = |_| Error::Crypto("commit");
        let bundle = group
            .commit_builder()
            .propose_removals(removals)
            .propose_adds(adds)
            .load_psks(self.provider.storage())
            .map_err(failed)?
            .build(
                self.provider.rand(),
                self.provider.crypto(),
                &signer,
                |_| true,
            )
            .map_err(failed)?
            .stage_commit(&self.provider)
            .map_err(|_| Error::Crypto("commit"))?;
        let encoding = |_| Error::Crypto("commit encoding");
        Ok(Some(PendingCommit {
            epoch,
            commit: bundle.commit().to_bytes().map_err(encoding)?,
            welcome: bundle
                .to_welcome_msg()
                .map(|welcome| welcome.to_bytes())
                .transpose()
                .map_err(encoding)?
                .unwrap_or_default(),
            welcome_device_ids: added,
        }))
    }

    pub fn commit_accepted(&mut self, conversation: [u8; 16]) -> Result<()> {
        self.group(conversation)?
            .merge_pending_commit(&self.provider)
            .map_err(|_| Error::Crypto("merging the commit"))
    }

    /// A group the server never got (epoch 0) is dropped: someone else's welcome is on its way.
    pub fn commit_refused(&mut self, conversation: [u8; 16]) -> Result<()> {
        let mut group = self.group(conversation)?;
        group
            .clear_pending_commit(self.provider.storage())
            .map_err(|_| Error::Storage("clearing a commit"))?;
        if group.epoch().as_u64() == 0 {
            self.forget(&mut group)?;
        }
        Ok(())
    }

    /// Drops the group and its keys, if there is one: this device left the conversation.
    pub fn forget_group(&mut self, conversation: [u8; 16]) -> Result<()> {
        self.devices.remove(&conversation);
        match self.load(conversation)? {
            Some(mut group) => self.forget(&mut group),
            None => Ok(()),
        }
    }

    pub fn join(&mut self, welcome: &[u8], conversation: [u8; 16]) -> Result<()> {
        let MlsMessageBodyIn::Welcome(welcome) = parse(welcome)?.extract() else {
            return Err(Error::InvalidInput("not a welcome"));
        };
        self.atomically(|core| {
            if let Some(mut old) = core.load(conversation)? {
                core.forget(&mut old)?;
            }
            let config = MlsGroupJoinConfig::builder()
                .use_ratchet_tree_extension(true)
                .max_past_epochs(PAST_EPOCHS)
                .sender_ratchet_configuration(SenderRatchetConfiguration::new(
                    OUT_OF_ORDER,
                    FORWARD_DISTANCE,
                ))
                .build();
            let staged = StagedWelcome::new_from_welcome(&core.provider, &config, welcome, None)
                .map_err(|_| Error::Crypto("welcome"))?;
            if staged.group_context().group_id() != &group_id(conversation) {
                return Err(Error::Crypto("welcome for another conversation"));
            }
            let group = staged
                .into_group(&core.provider)
                .map_err(|_| Error::Crypto("welcome"))?;
            core.admit(conversation, &group, &BTreeMap::new())
        })
    }

    /// Whether messages are padded to fixed sizes; on until told otherwise.
    pub fn set_padding(&mut self, on: bool) {
        self.padding = on;
    }

    pub fn encrypt(&mut self, conversation: [u8; 16], content: &Content) -> Result<Vec<u8>> {
        let (signer, _) = self.signer()?;
        let plain = Zeroizing::new(match self.padding {
            true => pad(content),
            false => content.encode_to_vec(),
        });
        self.group(conversation)?
            .create_message(&self.provider, &signer, &plain)
            .map_err(|_| Error::State("cannot encrypt now"))?
            .to_bytes()
            .map_err(|_| Error::Crypto("message encoding"))
    }

    pub fn decrypt(&mut self, conversation: [u8; 16], message: &[u8]) -> Result<Received> {
        let message = parse(message)?
            .try_into_protocol_message()
            .map_err(|_| Error::InvalidInput("not a group message"))?;
        self.atomically(|core| {
            let mut group = core.group(conversation)?;
            let processed = group
                .process_message(&core.provider, message)
                .map_err(|_| Error::Crypto("message could not be decrypted"))?;
            let device_id = processed.credential().serialized_content().to_vec();
            match processed.into_content() {
                ProcessedMessageContent::ApplicationMessage(message) => {
                    let plain = Zeroizing::new(message.into_bytes());
                    let mut content = Content::decode(plain.as_slice())
                        .map_err(|_| Error::InvalidInput("content"))?;
                    content.padding = Default::default();
                    Ok(Received::Content { device_id, content })
                }
                ProcessedMessageContent::StagedCommitMessage(commit) => {
                    let (removed, before) = (commit.self_removed(), leaves(&group));
                    group
                        .merge_staged_commit(&core.provider, *commit)
                        .map_err(|_| Error::Crypto("applying a commit"))?;
                    if removed {
                        core.forget(&mut group)?;
                    } else {
                        core.admit(conversation, &group, &before)?;
                    }
                    Ok(Received::Commit { device_id, removed })
                }
                _ => Err(Error::Crypto("unexpected MLS message")),
            }
        })
    }

    pub fn epoch(&self, conversation: [u8; 16]) -> Option<u64> {
        self.load(conversation)
            .ok()
            .flatten()
            .map(|group| group.epoch().as_u64())
    }

    /// One signal of a call, signed by this device for where it goes.
    pub fn sign_call_signal(&self, route: &CallRoute, content: &[u8]) -> Result<SignedCallSignal> {
        let keys = self.device_keys()?;
        let signature = signed(&keys, context::CALL_SIGNAL, &[&route.bytes(content)?])?;
        Ok(SignedCallSignal {
            content: content.to_vec().into(),
            signature: signature.into(),
            device_key: keys.public().to_vec().into(),
        })
    }

    /// Checks that `route.from` signed this for there, with the whole of its key, and that it is a device of the
    /// conversation's group. A device that isn't signs nothing here, whatever anyone says about it.
    pub fn verify_call_signal(&self, route: &CallRoute, signal: &SignedCallSignal) -> Result<()> {
        let group = self.group(route.conversation)?;
        let key = &signal.device_key;
        let in_group = key.len() == sign::PUBLIC
            && sign::id(key) == route.from
            && leaves(&group)
                .get(route.from)
                .is_some_and(|leaf| leaf[..] == key[..sign::CLASSICAL_PUBLIC]);
        if !in_group {
            return Err(Error::Crypto("not a device of the group"));
        }
        let signed = route.bytes(&signal.content)?;
        sign::verify(key, context::CALL_SIGNAL, &[&signed], &signal.signature)
            .then_some(())
            .ok_or(Error::Crypto("bad signature"))
    }

    /// From the current epoch: both ends of a signal must be in the same one.
    pub fn call_key(&self, conversation: [u8; 16], call_id: [u8; 16]) -> Result<CallKey> {
        let (_, key) = self.export(conversation, context::CALL_EXPORT, &call_id)?;
        Ok(CallKey { key, call_id })
    }

    /// The key `device_id` encrypts its frames of this call with in the current epoch, which is returned with it. Each
    /// device's differs, so that no two of them ever use one nonce under one key.
    pub fn media_key(
        &self,
        conversation: [u8; 16],
        call_id: [u8; 16],
        device_id: &[u8],
    ) -> Result<(u64, Zeroizing<[u8; 32]>)> {
        let of = [&call_id[..], device_id].concat();
        self.export(conversation, context::MEDIA_EXPORT, &of)
    }

    fn export(
        &self,
        conversation: [u8; 16],
        label: &str,
        of: &[u8],
    ) -> Result<(u64, Zeroizing<[u8; 32]>)> {
        let group = self.group(conversation)?;
        let secret = group
            .export_secret(self.provider.crypto(), label, of, 32)
            .map_err(|_| Error::State("cannot export a call key"))?;
        let key = secret
            .as_slice()
            .try_into()
            .map_err(|_| Error::Crypto("call key length"))?;
        Ok((group.epoch().as_u64(), Zeroizing::new(key)))
    }
}
