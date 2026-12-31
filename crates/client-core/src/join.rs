//! Invite links, registering, what is kept about an account, and catching up after signing in.

use std::{collections::BTreeMap, path::Path, path::PathBuf, sync::Arc};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use oniontato_crypto::{Core, Record};
use oniontato_policy::Policy;
use oniontato_protocol::{self as protocol, client_frame, prost::Message as _};
use serde::{Deserialize, Serialize};

use crate::{
    AccountId, Id, conversations,
    ctx::{Ctx, Error, random, reply},
    db::{Db, Table},
    event::Change,
    messages, net,
    state::{Account, Join, Keeps},
};

pub(crate) const INVITE_PREFIX: &str = "oniontato://join/";
/// Uploaded at joining, and again when the server says fewer than `FEW` are left.
const KEY_PACKAGES: u32 = 50;
const FEW: u32 = 10;

/// What is needed to reach and draw an account before the server answers.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Facts {
    pub addresses: Vec<String>,
    pub org: String,
    pub server_key: Vec<u8>,
    pub org_name: String,
    pub org_icon: Vec<u8>,
    pub user_id: [u8; 16],
    pub device_id: Vec<u8>,
    pub token: String,
    /// Values set by the org, as the wire `Policy`.
    pub policy: Vec<u8>,
    /// The wire `ServerKeeps`.
    pub keeps: Vec<u8>,
}

impl Facts {
    pub(crate) fn load(db: &Db) -> Result<Self, Error> {
        let bytes = db
            .read(Table::Meta, b"account")?
            .ok_or(Error::Invalid("This account was never finished."))?;
        serde_json::from_slice(&bytes).map_err(|e| Error::Storage(e.to_string()))
    }

    pub(crate) fn save(&self, db: &Db) -> Result<(), Error> {
        let bytes = serde_json::to_vec(self).map_err(|e| Error::Storage(e.to_string()))?;
        db.write(Table::Meta, b"account", 0, &bytes)
    }

    fn set_org(&mut self, org: Option<&protocol::OrgInfo>) {
        if let Some(org) = org {
            self.org_name.clone_from(&org.name);
            self.org_icon = org.icon.to_vec();
        }
    }

    pub(crate) fn policy(&self) -> Arc<Policy> {
        let wire = protocol::Policy::decode(self.policy.as_slice()).unwrap_or_default();
        Arc::new(Policy::from_wire(&wire.settings))
    }

    fn keeps(&self) -> Keeps {
        let wire = protocol::ServerKeeps::decode(self.keeps.as_slice()).unwrap_or_default();
        Keeps {
            backup_hours: wire.backup_hours,
            unfinished_upload_hours: wire.unfinished_upload_hours,
        }
    }

    fn icon(&self) -> Option<Arc<[u8]>> {
        (!self.org_icon.is_empty()).then(|| self.org_icon.as_slice().into())
    }
}

pub(crate) fn database(dir: &Path, account: AccountId) -> PathBuf {
    dir.join(format!("{:032x}.db", u128::from_be_bytes(account.0)))
}

/// The account's database and the crypto core with its records.
pub(crate) fn open(dir: &Path, key: &[u8; 32], account: AccountId) -> Result<(Db, Core), Error> {
    let db = Db::open(&database(dir, account), key)?;
    let records = db
        .scan(Table::Crypto)?
        .into_iter()
        .map(|row| {
            let key = String::from_utf8(row.key).map_err(|e| Error::Storage(e.to_string()))?;
            Ok(Record {
                key,
                value: row.value,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok((db, Core::open(key, records)?))
}

pub(crate) fn invite(link: &str) -> Result<protocol::InviteLink, Error> {
    link.trim()
        .strip_prefix(INVITE_PREFIX)
        .and_then(|code| URL_SAFE_NO_PAD.decode(code).ok())
        .and_then(|bytes| protocol::InviteLink::decode(bytes.as_slice()).ok())
        .ok_or(Error::Invalid("That is not an invite link."))
}

/// What the link leads to, asked of the server itself.
pub(crate) async fn preview(link: String) -> Result<Join, Error> {
    let to = invite(&link)?;
    let greeted = net::greet(&to.addresses, &to.org, &to.server_key).await?;
    let org_name = greeted
        .challenge
        .org
        .map(|o| o.name)
        .unwrap_or_else(|| to.org.clone());
    Ok(Join::Preview {
        link,
        org_name,
        address: greeted.address,
    })
}

pub(crate) struct Newcomer {
    pub link: String,
    pub username: String,
    pub display_name: String,
    pub device_name: String,
}

/// Registers and writes the new account to disk. On failure nothing stays behind.
pub(crate) async fn register(
    dir: &Path,
    key: &[u8; 32],
    who: Newcomer,
) -> Result<AccountId, Error> {
    let account = AccountId(random()?);
    let result = async {
        let to = invite(&who.link)?;
        let (db, mut core) = open(dir, key, account)?;
        let mut greeted = net::greet(&to.addresses, &to.org, &to.server_key).await?;
        let org_id = Id::from_slice(&greeted.challenge.org_id)
            .ok_or(Error::Protocol)?
            .0;
        let new = core.create_account(org_id)?;
        let device_id = new.device.device_id.to_vec();
        let signature = core.sign_challenge(&greeted.challenge, &greeted.client_nonce)?;
        let register = protocol::Register {
            invite_code: to.code,
            username: who.username.trim().to_lowercase(),
            display_name: who.display_name.trim().to_owned(),
            account_key: new.account_key.into(),
            device: Some(new.device),
            signature: signature.into(),
            device_name: who.device_name,
            platform: protocol::Platform::Desktop as i32,
        };
        let session = reply!(
            greeted
                .socket
                .call(client_frame::Body::Register(register))
                .await?,
            Session
        )?;
        let me = session.me.ok_or(Error::Protocol)?;
        let user_id = Id::from_slice(&me.user_id).ok_or(Error::Protocol)?.0;
        core.set_account_info(&me.user_id, &me.username)?;
        db.persist(&mut core)?;
        conversations::keep_member(&db, &me)?;
        let mut facts = Facts {
            addresses: to.addresses,
            org: to.org,
            server_key: to.server_key.to_vec(),
            user_id,
            device_id,
            token: session.token,
            policy: protocol::Policy {
                settings: session.policy,
            }
            .encode_to_vec(),
            ..Facts::default()
        };
        facts.set_org(greeted.challenge.org.as_ref());
        facts.save(&db)
    }
    .await;
    match result {
        Ok(()) => Ok(account),
        Err(error) => {
            remove(dir, account);
            Err(error)
        }
    }
}

/// Deletes an account's database and its journal.
pub(crate) fn remove(dir: &Path, account: AccountId) {
    let path = database(dir, account);
    // Its downloads go with it; there may be none.
    let _ = std::fs::remove_dir_all(crate::features::files::folder(dir, account));
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.clone().into_os_string();
        file.push(suffix);
        if let Err(error) = std::fs::remove_file(file)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::error!("removing an account's data: {error}");
        }
    }
}

/// The account as disk knows it.
pub(crate) fn load(ctx: &Ctx, facts: &Facts) -> Result<Account, Error> {
    let members: BTreeMap<_, _> = conversations::members(&ctx.db)?
        .into_iter()
        .map(|m| (m.id, m))
        .collect();
    Ok(Account {
        id: ctx.account,
        org_name: facts.org_name.clone(),
        org_slug: facts.org.clone(),
        org_icon: facts.icon(),
        address: facts.addresses.first().cloned().unwrap_or_default(),
        me: Id(facts.user_id),
        members,
        conversations: conversations::all(ctx)?,
        policy: facts.policy(),
        keeps: facts.keeps(),
        ..Account::default()
    })
}

/// Keeps and shows the org's settings.
pub(crate) fn set_policy(ctx: &Ctx, settings: Vec<protocol::Setting>) -> Result<(), Error> {
    let mut facts = Facts::load(&ctx.db)?;
    facts.policy = protocol::Policy { settings }.encode_to_vec();
    facts.save(&ctx.db)?;
    ctx.emit.change(ctx.account, Change::Policy(facts.policy()));
    Ok(())
}

pub(crate) async fn key_packages(ctx: &Ctx, left: u32) -> Result<(), Error> {
    if left >= FEW {
        return Ok(());
    }
    let packages = ctx.crypto(|core| core.generate_key_packages(KEY_PACKAGES))?;
    let upload = protocol::UploadKeyPackages {
        key_packages: packages.into_iter().map(Into::into).collect(),
    };
    ctx.conn
        .request(client_frame::Body::UploadKeyPackages(upload))
        .await?;
    Ok(())
}

/// After every sign-in: what changed while away, then what waits to go out.
pub(crate) async fn connected(
    ctx: &Ctx,
    challenge: protocol::Challenge,
    session: protocol::Session,
) -> Result<(), Error> {
    let mut facts = Facts::load(&ctx.db)?;
    facts.token = session.token;
    facts.set_org(challenge.org.as_ref());
    facts.keeps = session.keeps.unwrap_or_default().encode_to_vec();
    facts.save(&ctx.db)?;
    ctx.emit.change(ctx.account, Change::Keeps(facts.keeps()));
    ctx.emit.change(
        ctx.account,
        Change::Org {
            name: facts.org_name.clone(),
            icon: facts.icon(),
            me: Id(facts.user_id),
        },
    );
    set_policy(ctx, session.policy)?;

    // The server doesn't say how many are left at sign-in, only when few are; upload once for a new device.
    if ctx.db.read(Table::Meta, b"key_packages")?.is_none() {
        key_packages(ctx, 0).await?;
        ctx.db.write(Table::Meta, b"key_packages", 0, &[1])?;
    }

    conversations::fetch_members(ctx).await?;
    conversations::sync(ctx).await?;
    messages::flush(ctx).await
}
