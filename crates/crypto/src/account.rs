//! The account's lifecycle: creating it, or linking this device to one.

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use oniontato_protocol::{
    Challenge, DeviceCert, KnownKey, LinkBundle, LinkOffer, LinkOffered, LinkPayload, Recover,
    SealedBox, context, sign,
};
use openmls::prelude::{
    HpkeAeadType, HpkeCiphertext, HpkeConfig, HpkeKdfType, HpkeKemType, OpenMlsCrypto as _,
    OpenMlsProvider as _,
};
use prost::Message;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{
    Core, Error, KitAccount, Result,
    identity::{
        challenge_parts, keys, new_key_seed, new_seed, safety_number, sign_device_cert, signed,
    },
    random,
};

const LINK_PREFIX: &str = "oniontato-link:";
/// The bundle carries the account's private key past the server, so it gets the hybrid of ML-KEM-768 and X25519.
pub(crate) const LINK_HPKE: HpkeConfig = HpkeConfig(
    HpkeKemType::XWingKemDraft6,
    HpkeKdfType::HkdfSha256,
    HpkeAeadType::ChaCha20Poly1305,
);
/// An X-Wing public key.
const LINK_KEY: usize = 1216;
const MAX_LINK_CODE: usize = 4096;

#[derive(Clone, PartialEq, Message, Zeroize, ZeroizeOnDrop)]
#[prost(skip_debug)]
pub(crate) struct AccountRecord {
    #[prost(bytes = "vec", tag = "1")]
    pub seed: Vec<u8>,
    /// Empty until the server has registered the account.
    #[prost(bytes = "vec", tag = "2")]
    pub user_id: Vec<u8>,
    #[prost(string, tag = "3")]
    pub username: String,
    #[prost(bytes = "vec", tag = "4")]
    pub org_id: Vec<u8>,
}

#[derive(Clone, PartialEq, Message, Zeroize, ZeroizeOnDrop)]
#[prost(skip_debug)]
pub(crate) struct DeviceRecord {
    #[prost(bytes = "vec", tag = "1")]
    pub seed: Vec<u8>,
}

#[derive(Clone, PartialEq, Message, Zeroize, ZeroizeOnDrop)]
#[prost(skip_debug)]
pub(crate) struct PendingLinkRecord {
    #[prost(bytes = "vec", tag = "1")]
    pub link_id: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub hpke_private: Vec<u8>,
}

pub(crate) enum Stage {
    Empty,
    Linking {
        device: DeviceRecord,
        link: PendingLinkRecord,
    },
    Member {
        device: DeviceRecord,
        account: AccountRecord,
    },
}

enum Step {
    Link(DeviceRecord, PendingLinkRecord),
    Cancel,
    Enroll(DeviceRecord, AccountRecord),
}

impl Stage {
    /// Every transition is a row here.
    fn next(&self, step: Step) -> Result<Option<Stage>> {
        // An account the server never accepted (a taken username) can be made again.
        let open = !matches!(self, Stage::Member { account, .. } if !account.user_id.is_empty());
        match (self, step) {
            (Stage::Empty | Stage::Linking { .. }, Step::Link(device, link)) => {
                Ok(Some(Stage::Linking { device, link }))
            }
            (_, Step::Enroll(device, account)) if open => {
                Ok(Some(Stage::Member { device, account }))
            }
            (Stage::Linking { .. }, Step::Cancel) => Ok(Some(Stage::Empty)),
            (_, Step::Cancel) => Ok(None),
            _ => Err(Error::State("this device already has an account")),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// Empty, with `username`, until [`Core::set_account_info`].
    pub user_id: Vec<u8>,
    pub username: String,
    /// The public key, as the server has it.
    pub account_key: Vec<u8>,
    pub device_id: Vec<u8>,
    /// The public key `device_id` is the hash of.
    pub device_key: Vec<u8>,
}

/// For `Register`.
#[derive(Clone, Debug)]
pub struct NewAccount {
    pub account_key: Vec<u8>,
    pub device: DeviceCert,
}

#[derive(Clone, Debug)]
pub struct LinkStart {
    pub link_id: [u8; 16],
    pub device_id: Vec<u8>,
    /// For `LinkOpen`: the public key `device_id` is the hash of.
    pub device_key: Vec<u8>,
    /// Show as a QR code and as text.
    pub code: String,
}

fn valid_username(name: &str) -> bool {
    (3..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
}

impl Core {
    fn step(&mut self, step: Step) -> Result<()> {
        if let Some(next) = self.stage.next(step)? {
            self.stage = next;
        }
        Ok(())
    }

    /// Present while linking too, so the new device can open a link.
    pub(crate) fn device_keys(&self) -> Result<sign::Keys> {
        match &self.stage {
            Stage::Linking { device, .. } | Stage::Member { device, .. } => keys(&device.seed),
            Stage::Empty => Err(Error::State("no device key")),
        }
    }

    pub(crate) fn account(&self) -> Result<&AccountRecord> {
        match &self.stage {
            Stage::Member { account, .. } => Ok(account),
            _ => Err(Error::State("no account")),
        }
    }

    pub fn has_account(&self) -> bool {
        self.account().is_ok()
    }

    pub fn identity(&self) -> Result<Option<Identity>> {
        let Ok(account) = self.account() else {
            return Ok(None);
        };
        Ok(Some(Identity {
            user_id: account.user_id.clone(),
            username: account.username.clone(),
            account_key: keys(&account.seed)?.public().to_vec(),
            device_id: self.device_keys()?.id().to_vec(),
            device_key: self.device_keys()?.public().to_vec(),
        }))
    }

    /// New account and device keys for the org.
    pub fn create_account(&mut self, org_id: [u8; 16]) -> Result<NewAccount> {
        let (device_seed, seed) = (new_key_seed()?, new_key_seed()?);
        let device = keys(&device_seed[..])?;
        let account = keys(&seed[..])?;
        let cert = sign_device_cert(&account, &org_id, &device.id())?;
        self.step(Step::Enroll(
            DeviceRecord {
                seed: device_seed.to_vec(),
            },
            AccountRecord {
                seed: seed.to_vec(),
                user_id: vec![],
                username: String::new(),
                org_id: org_id.to_vec(),
            },
        ))?;
        Ok(NewAccount {
            account_key: account.public().to_vec(),
            device: DeviceCert {
                device_id: device.id().to_vec().into(),
                cert: cert.into(),
                key: device.public().to_vec().into(),
            },
        })
    }

    /// The server's id for the account, and its username.
    pub fn set_account_info(&mut self, user_id: &[u8], username: &str) -> Result<()> {
        if user_id.len() != 16 || !valid_username(username) {
            return Err(Error::InvalidInput("account info"));
        }
        let Stage::Member { account, .. } = &mut self.stage else {
            return Err(Error::State("no account"));
        };
        if !account.user_id.is_empty()
            && (account.user_id != user_id || account.username != username)
        {
            return Err(Error::State("account info is already set and differs"));
        }
        account.user_id = user_id.to_vec();
        account.username = username.to_owned();
        Ok(())
    }

    /// The device's signature for `Authenticate` and `Register`. Verify the challenge first
    /// ([`crate::verify_server_hello`]).
    pub fn sign_challenge(
        &self,
        challenge: &Challenge,
        client_nonce: &[u8; 32],
    ) -> Result<Vec<u8>> {
        let (server_key, org_id, server_nonce) = challenge_parts(challenge)?;
        if self.account().is_ok_and(|account| account.org_id != org_id) {
            return Err(Error::Crypto("the server names another org"));
        }
        let server = sign::id(server_key);
        signed(
            &self.device_keys()?,
            context::AUTH,
            &[&server, org_id, client_nonce, server_nonce],
        )
    }

    /// This account for a recovery kit: where it is, and whom the person verified there.
    pub fn kit_account(
        &self,
        server_id: Vec<u8>,
        org: String,
        org_name: String,
        addresses: Vec<String>,
        verified: Vec<KnownKey>,
        directory: Vec<u8>,
    ) -> Result<KitAccount> {
        let account = self.account()?;
        if account.user_id.is_empty() {
            return Err(Error::State("account info not set yet"));
        }
        Ok(KitAccount {
            seed: account.seed.clone(),
            server_id,
            org_id: account.org_id.clone(),
            org,
            org_name,
            addresses,
            username: account.username.clone(),
            verified,
            directory,
        })
    }

    /// A new device for an account out of a recovery kit. The server registers it when it takes [`Core::recovery`].
    pub fn restore(&mut self, kit: &KitAccount) -> Result<Identity> {
        let device_seed = new_key_seed()?;
        self.step(Step::Enroll(
            DeviceRecord {
                seed: device_seed.to_vec(),
            },
            AccountRecord {
                seed: kit.seed.clone(),
                user_id: vec![],
                username: kit.username.clone(),
                org_id: kit.org_id.clone(),
            },
        ))?;
        self.identity()?.ok_or(Error::State("no account"))
    }

    /// For `Recover`: the account certifies this device and proves itself to the greeted server, for this connection.
    /// Verify the challenge first ([`crate::verify_server_hello`]).
    pub fn recovery(
        &self,
        challenge: &Challenge,
        client_nonce: &[u8; 32],
        replace_devices: bool,
    ) -> Result<Recover> {
        let (server_key, org_id, server_nonce) = challenge_parts(challenge)?;
        let account = self.account()?;
        let account_keys = keys(&account.seed)?;
        let device = self.device_keys()?;
        let (server, device_id) = (sign::id(server_key), device.id());
        let proof = sign::recovery_parts(
            &server,
            org_id,
            client_nonce,
            server_nonce,
            &device_id,
            replace_devices,
        );
        Ok(Recover {
            account_key: account_keys.public().to_vec().into(),
            device: Some(DeviceCert {
                device_id: device.id().to_vec().into(),
                cert: self.device_cert_for(&device.id())?.into(),
                key: device.public().to_vec().into(),
            }),
            signature: self.sign_challenge(challenge, client_nonce)?.into(),
            proof: signed(&account_keys, context::RECOVERY, &proof)?.into(),
            replace_devices,
            ..Default::default()
        })
    }

    pub fn device_cert_for(&self, device_id: &[u8]) -> Result<Vec<u8>> {
        let account = self.account()?;
        sign_device_cert(&keys(&account.seed)?, &account.org_id, device_id)
    }

    pub fn safety_number(&self, their_account_id: &[u8]) -> Result<String> {
        safety_number(&keys(&self.account()?.seed)?.id(), their_account_id)
    }

    /// New device: makes its keys and the code to show. Replaces a pending link.
    pub fn link_start(
        &mut self,
        addresses: Vec<String>,
        org: String,
        server_id: &[u8],
        device_name: String,
    ) -> Result<LinkStart> {
        let seed = new_key_seed()?;
        let device = keys(&seed[..])?;
        let device_id = device.id().to_vec();
        let link_id = random::<16>()?;
        let keys = self
            .provider
            .crypto()
            .derive_hpke_keypair(LINK_HPKE, &new_seed()?[..])
            .map_err(|_| Error::Crypto("hpke key"))?;
        let payload = LinkPayload {
            addresses,
            org,
            server_key: server_id.to_vec().into(),
            link_id: link_id.to_vec().into(),
            hpke_key: keys.public.clone().into(),
            device_id: device_id.clone().into(),
            device_name,
        };
        self.step(Step::Link(
            DeviceRecord {
                seed: seed.to_vec(),
            },
            PendingLinkRecord {
                link_id: link_id.to_vec(),
                hpke_private: keys.private.to_vec(),
            },
        ))?;
        let code = format!(
            "{LINK_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(payload.encode_to_vec())
        );
        Ok(LinkStart {
            link_id,
            device_id,
            device_key: device.public().to_vec(),
            code,
        })
    }

    pub fn link_cancel(&mut self) -> Result<()> {
        self.step(Step::Cancel)
    }

    /// Existing device: reads a code without changing anything. Check `server_key` and `org` are ours, and show
    /// `device_name`, before approving.
    pub fn link_parse(code: &str) -> Result<LinkPayload> {
        let bytes = Some(code.trim())
            .filter(|code| code.len() <= MAX_LINK_CODE)
            .and_then(|code| code.strip_prefix(LINK_PREFIX))
            .and_then(|code| URL_SAFE_NO_PAD.decode(code).ok())
            .ok_or(Error::InvalidInput("not a link code"))?;
        let payload =
            LinkPayload::decode(bytes.as_slice()).map_err(|_| Error::InvalidInput("link code"))?;
        if payload.link_id.len() != 16
            || payload.hpke_key.len() != LINK_KEY
            || payload.server_key.len() != 32
            || payload.device_id.len() != 32
        {
            return Err(Error::InvalidInput("link code field lengths"));
        }
        Ok(payload)
    }

    /// Existing device: certifies the new one and seals the account to it, with the other members' keys as `known` here.
    pub fn link_approve(&self, code: &str, known: Vec<KnownKey>) -> Result<LinkOffer> {
        let payload = Self::link_parse(code)?;
        let account = self.account()?;
        if account.user_id.is_empty() {
            return Err(Error::State("account info not set yet"));
        }
        if payload.device_id[..] == self.device_keys()?.id() {
            return Err(Error::InvalidInput("cannot link this device to itself"));
        }
        let cert = self.device_cert_for(&payload.device_id)?;
        let bundle = LinkBundle {
            account_secret: account.seed.clone().into(),
            user_id: account.user_id.clone().into(),
            username: account.username.clone(),
            org_id: account.org_id.clone().into(),
            known,
        };
        let plain = Zeroizing::new(bundle.encode_to_vec());
        let sealed = self
            .provider
            .crypto()
            .hpke_seal(
                LINK_HPKE,
                &payload.hpke_key,
                context::LINK,
                &payload.link_id,
                &plain,
            )
            .map_err(|_| Error::Crypto("sealing the link bundle"))?;
        Ok(LinkOffer {
            link_id: payload.link_id,
            device: Some(DeviceCert {
                device_id: payload.device_id,
                cert: cert.into(),
                key: Default::default(),
            }),
            bundle: Some(SealedBox {
                enc: Vec::<u8>::from(sealed.kem_output).into(),
                ciphertext: Vec::<u8>::from(sealed.ciphertext).into(),
            }),
        })
    }

    /// New device: opens the bundle from `LinkOffered`, for the org whose server was greeted. Also returns the member
    /// keys the other device knows.
    pub fn link_finish(
        &mut self,
        offered: &LinkOffered,
        org_id: [u8; 16],
    ) -> Result<(Identity, Vec<KnownKey>)> {
        let Stage::Linking { device, link } = &self.stage else {
            return Err(Error::State("no pending link"));
        };
        let sealed = offered
            .bundle
            .as_ref()
            .filter(|_| offered.link_id[..] == link.link_id[..])
            .ok_or(Error::InvalidInput("not the pending link"))?;
        let input = HpkeCiphertext {
            kem_output: sealed.enc.to_vec().into(),
            ciphertext: sealed.ciphertext.to_vec().into(),
        };
        let plain = Zeroizing::new(
            self.provider
                .crypto()
                .hpke_open(
                    LINK_HPKE,
                    &input,
                    &link.hpke_private,
                    context::LINK,
                    &link.link_id,
                )
                .map_err(|_| Error::Crypto("link bundle could not be opened"))?,
        );
        let bundle =
            LinkBundle::decode(plain.as_slice()).map_err(|_| Error::InvalidInput("link bundle"))?;
        if bundle.user_id.len() != 16
            || bundle.org_id[..] != org_id
            || !valid_username(&bundle.username)
        {
            return Err(Error::InvalidInput("link bundle account info"));
        }
        keys(&bundle.account_secret)?;
        let device = device.clone();
        self.step(Step::Enroll(
            device,
            AccountRecord {
                seed: bundle.account_secret.to_vec(),
                user_id: bundle.user_id.to_vec(),
                username: bundle.username,
                org_id: bundle.org_id.to_vec(),
            },
        ))?;
        let identity = self.identity()?.ok_or(Error::State("no account"))?;
        Ok((identity, bundle.known))
    }
}
