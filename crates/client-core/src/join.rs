//! Invite links, registering, what is kept about an account, and catching up after signing in.

use std::{collections::BTreeMap, path::Path, path::PathBuf, sync::Arc};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use oniontato_crypto::{Core, Record};
use oniontato_policy::{Policy, keys};
use oniontato_protocol::{
    self as protocol, address, client_frame, prost::Message as _, server_frame,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::{
    AccountId, Id, conversations,
    ctx::{Ctx, Error, random, reply},
    db::{Db, Table},
    directory::Looks,
    event::Change,
    features, gone, messages, net,
    state::{Account, Join, Keeps},
};

/// Uploaded at joining, and again when the server says fewer than `FEW` are left.
const KEY_PACKAGES: u32 = 50;
const FEW: u32 = 10;

/// The addresses of one server kept at most: the newest first, and old ones to fall back on.
const ADDRESSES_KEPT: usize = 8;
/// What is needed to reach and draw an account before the server answers.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Facts {
    pub addresses: Vec<String>,
    pub org: String,
    pub server_key: Vec<u8>,
    pub org_name: String,
    pub org_icon: Vec<u8>,
    pub org_banner: Vec<u8>,
    /// The policy's ids of the pictures kept here.
    pub icon_id: String,
    pub banner_id: String,
    /// Zeros until the first session: an admin may have yet to let the account in.
    pub user_id: [u8; 16],
    pub device_id: Vec<u8>,
    pub token: String,
    /// Values set by the org, as the wire `Policy`.
    pub policy: Vec<u8>,
    /// The wire `ServerKeeps`.
    pub keeps: Vec<u8>,
    /// Until this device's first session: it came from a recovery kit, and asks to be let in with that proof.
    pub recovery: Option<Recovering>,
    /// The wire `Directory`: where to look when every address has failed. Secret, never logged.
    #[serde(default)]
    pub directory: Vec<u8>,
    /// The same, for links without an invite. None from a server that gives no device keys of its own.
    #[serde(default)]
    pub link_directory: Vec<u8>,
    /// The address the last session was at, and the port it offered QUIC on.
    #[serde(default)]
    pub quic: Option<(String, u16)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Recovering {
    pub replace_devices: bool,
    pub device_name: String,
}

fn read_directory(kept: &[u8]) -> Option<protocol::Directory> {
    let wire = protocol::Directory::decode(kept).ok()?;
    (!wire.key.is_empty()).then_some(wire)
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

    /// Where the server now says it is reached, ahead of what was known. Addresses no invite may give are dropped.
    pub(crate) fn learn(&mut self, told: &[String]) {
        let known = std::mem::take(&mut self.addresses);
        let told = told.iter().filter(|origin| address::span(origin).is_ok());
        for origin in told.chain(&known) {
            if self.addresses.len() < ADDRESSES_KEPT && !self.addresses.contains(origin) {
                self.addresses.push(origin.clone());
            }
        }
    }

    pub(crate) fn directory(&self) -> Option<protocol::Directory> {
        read_directory(&self.directory)
    }

    /// What a link without an invite says. A server from before there were link keys has one directory for all.
    pub(crate) fn link_directory(&self) -> Option<protocol::Directory> {
        read_directory(&self.link_directory).or_else(|| self.directory())
    }

    /// The server's places in the directory, this device's and the links', as it last said them. It says none while
    /// it lets nobody in, which takes nothing back.
    pub(crate) fn keep_directory(
        &mut self,
        own: Option<&protocol::Directory>,
        links: Option<&protocol::Directory>,
    ) {
        let kept = [
            (&mut self.directory, own),
            (&mut self.link_directory, links),
        ];
        for (kept, told) in kept {
            if let Some(told) = told {
                *kept = told.encode_to_vec();
            }
        }
    }

    /// Addresses from a link someone handed over: tried only after those already known, so that a link can't draw the
    /// app away from a server it still finds.
    fn also(&mut self, given: &[String]) {
        let mut new: Vec<String> = Vec::new();
        for origin in given {
            if new.len() < ADDRESSES_KEPT
                && address::span(origin).is_ok()
                && !self.addresses.contains(origin)
                && !new.contains(origin)
            {
                new.push(origin.clone());
            }
        }
        // The new ones are kept, and as many of the old as fit.
        self.addresses.truncate(ADDRESSES_KEPT - new.len());
        self.addresses.append(&mut new);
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

    /// What the band and the org's header show.
    fn shown(&self) -> Change {
        let picture = |image: &Vec<u8>| (!image.is_empty()).then(|| image.as_slice().into());
        Change::Org {
            name: self.org_name.clone(),
            icon: picture(&self.org_icon),
            banner: picture(&self.org_banner),
            me: Id(self.user_id),
        }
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
    protocol::invite::code(link)
        .and_then(|code| URL_SAFE_NO_PAD.decode(code).ok())
        .and_then(|bytes| protocol::InviteLink::decode(bytes.as_slice()).ok())
        .ok_or(Error::Invalid("That is not an invite link."))
}

pub(crate) fn invite_link(to: &protocol::InviteLink) -> String {
    format!(
        "{}{}",
        protocol::invite::APP,
        URL_SAFE_NO_PAD.encode(to.encode_to_vec())
    )
}

/// A newer link to an org this account is in already: it says where the server is reached now, and nothing is joined.
/// None: the link is to another org or server. Else the org's name, and the addresses to go by from now on, which are
/// none while connected, as the server says itself then.
pub(crate) fn newer(
    db: &Db,
    link: &protocol::InviteLink,
    connected: bool,
) -> Result<Option<(String, Vec<String>)>, Error> {
    let mut facts = Facts::load(db)?;
    if facts.org != link.org || facts.server_key != link.server_key[..] {
        return Ok(None);
    }
    if connected {
        return Ok(Some((facts.org_name, Vec::new())));
    }
    facts.also(&link.addresses);
    // As with addresses, a link can't replace what the server itself said.
    if facts.directory().is_none() {
        facts.keep_directory(link.directory.as_ref(), None);
    }
    facts.save(db)?;
    Ok(Some((facts.org_name, facts.addresses)))
}

/// What the link leads to, asked of the server itself. `problem`: why joining by it was just refused.
pub(crate) async fn preview(
    link: String,
    may_look: bool,
    problem: Option<String>,
) -> Result<Join, Error> {
    let to = invite(&link)?;
    let greeted = net::find(
        &to.addresses,
        &to.org,
        &to.server_key,
        to.directory.as_ref().filter(|_| may_look),
        &mut Looks::default(),
        None,
    )
    .await?;
    let org = greeted.challenge.org.unwrap_or_default();
    Ok(Join::Preview {
        waits: to.code.is_empty() && org.join_mode() == protocol::JoinMode::Approval,
        link,
        org_name: org.name,
        address: greeted.address,
        rules: org.rules,
        welcome: org.welcome_message,
        problem,
    })
}

pub(crate) struct Newcomer {
    pub link: String,
    pub username: String,
    pub display_name: String,
    pub device_name: String,
    /// What the person accepted.
    pub rules: String,
    pub session_only: bool,
    /// Whether the public directory may be asked for the server.
    pub may_look: bool,
}

/// A new account that is ready to run.
pub(crate) struct Joined {
    pub account: AccountId,
    /// Its store, when it is in memory only.
    pub kept: Option<(Db, Core)>,
}

/// A store being filled for a new account: a database in the data folder, or one in memory that leaves no trace.
pub(crate) struct Begun {
    pub db: Db,
    pub core: Core,
    account: AccountId,
    session_only: bool,
    unfinished: Unfinished,
}

impl Begun {
    pub(crate) fn new(dir: &Path, key: &[u8; 32], session_only: bool) -> Result<Self, Error> {
        let account = AccountId(random()?);
        let (db, core, unfinished) = match session_only {
            true => (
                Db::in_memory(key)?,
                Core::open(key, Vec::new())?,
                Unfinished(None),
            ),
            false => {
                let unfinished = Unfinished::new(dir, account);
                let (db, core) = open(dir, key, account)?;
                (db, core, unfinished)
            }
        };
        Ok(Self {
            db,
            core,
            account,
            session_only,
            unfinished,
        })
    }

    /// It is all there.
    pub(crate) fn done(mut self) -> Joined {
        self.unfinished.keep();
        Joined {
            account: self.account,
            kept: self.session_only.then_some((self.db, self.core)),
        }
    }
}

/// An account that isn't finished leaves nothing on disk, also when the attempt is cancelled.
struct Unfinished(Option<(PathBuf, AccountId)>);

impl Unfinished {
    fn new(dir: &Path, account: AccountId) -> Self {
        Self(Some((dir.to_owned(), account)))
    }

    fn keep(&mut self) {
        self.0 = None;
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some((dir, account)) = self.0.take() {
            remove(&dir, account);
        }
    }
}

/// Removes what a join or link that was stopped mid-way, by a crash, left behind: the databases that are in no list
/// and never got as far as saying whose they are.
pub(crate) fn sweep(dir: &Path, key: &[u8; 32], listed: &[AccountId]) -> Result<(), Error> {
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name();
        let account = name
            .to_str()
            .and_then(|name| name.strip_suffix(".db"))
            .filter(|hex| hex.len() == 32)
            .and_then(|hex| u128::from_str_radix(hex, 16).ok())
            .map(|id| AccountId(id.to_be_bytes()))
            .filter(|account| !listed.contains(account));
        // One that can't be opened, say from a newer app, is left alone.
        if let Some(account) = account
            && let Ok(db) = Db::open(&database(dir, account), key)
        {
            let unfinished = db.read(Table::Meta, b"account")?.is_none();
            db.close();
            if unfinished {
                remove(dir, account);
            }
        }
    }
    Ok(())
}

/// Registers and writes the new account to its store. On failure nothing stays behind.
pub(crate) async fn register(dir: &Path, key: &[u8; 32], who: Newcomer) -> Result<Joined, Error> {
    let to = invite(&who.link)?;
    let mut begun = Begun::new(dir, key, who.session_only)?;
    let mut greeted = net::find(
        &to.addresses,
        &to.org,
        &to.server_key,
        to.directory.as_ref().filter(|_| who.may_look),
        &mut Looks::default(),
        None,
    )
    .await?;
    let org_id = Id::from_slice(&greeted.challenge.org_id)
        .ok_or(Error::Protocol)?
        .0;
    let new = begun.core.create_account(org_id)?;
    let device_id = new.device.device_id.to_vec();
    let signature = begun
        .core
        .sign_challenge(&greeted.challenge, &greeted.client_nonce)?;
    let register = protocol::Register {
        invite_code: to.code,
        username: who.username.trim().to_lowercase(),
        display_name: who.display_name.trim().to_owned(),
        account_key: new.account_key.into(),
        device: Some(new.device),
        signature: signature.into(),
        device_name: who.device_name,
        platform: protocol::Platform::Desktop as i32,
        client_version: net::client_version(&greeted.challenge),
        accepted_rules: match who.rules.is_empty() {
            true => Default::default(),
            false => Sha256::digest(&who.rules).to_vec().into(),
        },
    };
    let mut facts = Facts {
        addresses: to.addresses,
        org: to.org,
        server_key: to.server_key.to_vec(),
        device_id,
        ..Facts::default()
    };
    facts.keep_directory(to.directory.as_ref(), None);
    // The one that answered goes first: it may be one the directory gave.
    facts.learn(std::slice::from_ref(&greeted.address));
    facts.set_org(greeted.challenge.org.as_ref());
    match greeted
        .socket
        .call(client_frame::Body::Register(register))
        .await?
    {
        // The account is kept: its socket waits for the admin, and signs in when let in.
        server_frame::Body::JoinPending(waits) => {
            facts.keep_directory(waits.directory.as_ref(), None);
            begun.db.persist(&mut begun.core)?;
        }
        body => {
            let session = reply!(body, Session)?;
            let me = session.me.ok_or(Error::Protocol)?;
            introduce(&begun.db, &mut begun.core, &mut facts, &me)?;
            facts.keep_directory(session.directory.as_ref(), session.link_directory.as_ref());
            facts.token = session.token;
            facts.policy = protocol::Policy {
                settings: session.policy,
            }
            .encode_to_vec();
        }
    }
    facts.save(&begun.db)?;
    Ok(begun.done())
}

/// Who the server says this account is, noted at its first session.
fn introduce(
    db: &Db,
    core: &mut Core,
    facts: &mut Facts,
    me: &protocol::Member,
) -> Result<(), Error> {
    facts.user_id = Id::from_slice(&me.user_id).ok_or(Error::Protocol)?.0;
    core.set_account_info(&me.user_id, &me.username)?;
    db.persist(core)?;
    conversations::keep_member(db, me)?;
    Ok(())
}

/// Deletes an account's database, its journal, its downloads and the copies made before updates.
pub(crate) fn remove(dir: &Path, account: AccountId) {
    let path = database(dir, account);
    let beside = ["", "-wal", "-shm", ".lock"].map(|suffix| {
        let mut file = path.clone().into_os_string();
        file.push(suffix);
        PathBuf::from(file)
    });
    let mut all = vec![
        crate::features::files::folder(dir, account),
        oniontato_schema::folder(&path),
    ];
    all.extend(beside);
    gone::delete(dir, &all);
}

/// The account as disk knows it.
pub(crate) fn load(ctx: &Ctx, facts: &Facts) -> Result<Account, Error> {
    let members: BTreeMap<_, _> = conversations::members(&ctx.db)?
        .into_iter()
        .map(|m| (m.id, m))
        .collect();
    let mut account = Account {
        id: ctx.account,
        org_slug: facts.org.clone(),
        address: facts.addresses.first().cloned().unwrap_or_default(),
        members,
        conversations: conversations::all(ctx)?,
        policy: facts.policy(),
        keeps: facts.keeps(),
        ..Account::default()
    };
    if let Change::Org {
        name,
        icon,
        banner,
        me,
    } = facts.shown()
    {
        (
            account.org_name,
            account.org_icon,
            account.org_banner,
            account.me,
        ) = (name, icon, banner, me);
    }
    Ok(account)
}

/// The server is reached elsewhere now.
pub(crate) fn moved(ctx: &Ctx, told: &protocol::Addresses) -> Result<(), Error> {
    let mut facts = Facts::load(&ctx.db)?;
    facts.learn(&told.addresses);
    facts.keep_directory(told.directory.as_ref(), told.link_directory.as_ref());
    facts.save(&ctx.db)
}

/// Keeps and shows the org's settings, with the name and pictures they stand for.
pub(crate) async fn set_policy(ctx: &Ctx, settings: Vec<protocol::Setting>) -> Result<(), Error> {
    let mut facts = Facts::load(&ctx.db)?;
    facts.policy = protocol::Policy { settings }.encode_to_vec();
    let policy = facts.policy();
    let name = policy.text(keys::ORG_NAME);
    if !name.is_empty() {
        facts.org_name = name;
    }
    let pictures = [
        (
            protocol::OrgPicture::Icon,
            keys::ORG_ICON,
            &mut facts.org_icon,
            &mut facts.icon_id,
        ),
        (
            protocol::OrgPicture::Banner,
            keys::ORG_BANNER,
            &mut facts.org_banner,
            &mut facts.banner_id,
        ),
    ];
    for (picture, key, image, kept) in pictures {
        let id = policy.text(key);
        if *kept == id {
            continue;
        }
        let get = protocol::GetOrgPicture {
            picture: picture as i32,
        };
        let body = client_frame::Body::GetOrgPicture(get);
        let answer = async { reply!(ctx.conn.request(body).await?, OrgPicture) };
        match answer.await {
            Ok(got) => (*image, *kept) = (got.image.to_vec(), id),
            // The settings count without it; the next time they come, it is asked for again.
            Err(error) => log::warn!("the org's picture: {error}"),
        }
    }
    facts.save(&ctx.db)?;
    ctx.emit.change(ctx.account, Change::Policy(policy));
    ctx.emit.change(ctx.account, facts.shown());
    Ok(())
}

/// Which restore floor the server's stock of this device's key packages was made under.
const PACKAGES_UNDER: &[u8] = b"packages_under";

/// Fills the server's stock when few are left; `replace` drops what it holds of this device's first.
pub(crate) async fn key_packages(ctx: &Ctx, left: u32, replace: bool) -> Result<(), Error> {
    if left >= FEW && !replace {
        return Ok(());
    }
    let packages = ctx.crypto(|core| core.generate_key_packages(KEY_PACKAGES))?;
    let upload = protocol::UploadKeyPackages {
        key_packages: packages.into_iter().map(Into::into).collect(),
        replace,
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
    quic: Option<(String, u16)>,
) -> Result<(), Error> {
    let mut facts = Facts::load(&ctx.db)?;
    facts.token = session.token;
    facts.quic = quic;
    let recovered = facts.recovery.take().is_some();
    facts.set_org(challenge.org.as_ref());
    facts.keeps = session.keeps.unwrap_or_default().encode_to_vec();
    facts.learn(&session.addresses);
    features::calls_reached(ctx, &session.no_call_help);
    facts.keep_directory(session.directory.as_ref(), session.link_directory.as_ref());
    let me = session.me.ok_or(Error::Protocol)?;
    // Let in while it waited: this is its first session.
    if facts.user_id == [0; 16] {
        introduce(&ctx.db, &mut ctx.core(), &mut facts, &me)?;
    }
    facts.save(&ctx.db)?;
    ctx.emit.change(ctx.account, Change::Keeps(facts.keeps()));
    // What the server held of this device's key packages before it went back is partly used up.
    let floor = session.restore_floor.to_be_bytes();
    let under = ctx.db.read(Table::Meta, PACKAGES_UNDER)?;
    if under.unwrap_or_else(|| 0u64.to_be_bytes().to_vec()) != floor {
        key_packages(ctx, 0, true).await?;
        ctx.db.write(Table::Meta, PACKAGES_UNDER, 0, &floor)?;
    }
    set_policy(ctx, session.policy).await?;
    ctx.heard_clock(challenge.server_time)?;
    features::signed_in(ctx, conversations::role(me.role)).await?;

    conversations::fetch_members(ctx).await?;
    // For the person to sign out, at the end of the recovery, the ones that shouldn't be there.
    if recovered {
        features::devices(ctx).await?;
    }
    conversations::sync(ctx).await?;
    conversations::catch_up(ctx).await?;
    // The updated database works. A copy from before it would keep what was deleted or disappeared since.
    let database = database(&ctx.dir, ctx.account);
    oniontato_schema::expire(&database, 0, 0, crate::ctx::now())
        .map_err(|e| Error::Storage(e.to_string()))?;
    messages::flush(ctx).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_addresses_go_first_and_old_ones_stay_to_fall_back_on() {
        let list = |addresses: &[&str]| addresses.iter().map(|a| (*a).to_owned()).collect();
        let many: Vec<String> = (0..10)
            .map(|n| format!("https://{n}.example.org"))
            .collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        const A: &str = "https://a.example.org";
        const B: &str = "https://b.example.org";
        const C: &str = "https://c.example.org";
        type Addresses = &'static [&'static str];
        let rows: [(&str, Addresses, Addresses, Addresses); 4] = [
            ("nothing told", &[A, B], &[], &[A, B]),
            ("a new one", &[A], &[B], &[B, A]),
            ("known ones move up", &[A, B, C], &[C, B], &[C, B, A]),
            (
                "plain HTTP abroad is dropped",
                &[A],
                &["http://evil.example.org", B],
                &[B, A],
            ),
        ];
        for (name, known, told, kept) in rows {
            let mut facts = Facts {
                addresses: list(known),
                ..Facts::default()
            };
            facts.learn(&list(told));
            assert_eq!(facts.addresses, list(kept), "{name}");
        }
        // No more than are kept, the newest ones.
        let mut facts = Facts {
            addresses: list(&[A]),
            ..Facts::default()
        };
        facts.learn(&list(&many));
        assert_eq!(facts.addresses, list(&many[..ADDRESSES_KEPT]));
    }

    #[test]
    fn a_link_s_addresses_are_tried_last() {
        let list = |addresses: &[&str]| addresses.iter().map(|a| (*a).to_owned()).collect();
        const A: &str = "https://a.example.org";
        const B: &str = "https://b.example.org";
        const C: &str = "https://c.example.org";
        type Addresses = &'static [&'static str];
        let rows: [(&str, Addresses, Addresses, Addresses); 3] = [
            ("nothing new", &[A, B], &[B, A], &[A, B]),
            ("a new one goes last", &[A, B], &[C, A, C], &[A, B, C]),
            (
                "plain HTTP abroad is dropped",
                &[A],
                &["http://evil.example.org"],
                &[A],
            ),
        ];
        for (name, known, given, kept) in rows {
            let mut facts = Facts {
                addresses: list(known),
                ..Facts::default()
            };
            facts.also(&list(given));
            assert_eq!(facts.addresses, list(kept), "{name}");
        }
        // A full list makes room for them.
        let many: Vec<String> = (0..ADDRESSES_KEPT)
            .map(|n| format!("https://{n}.example.org"))
            .collect();
        let mut facts = Facts {
            addresses: many.clone(),
            ..Facts::default()
        };
        facts.also(&list(&[C]));
        assert_eq!(
            facts.addresses[..ADDRESSES_KEPT - 1],
            many[..ADDRESSES_KEPT - 1]
        );
        assert_eq!(facts.addresses.last().map(String::as_str), Some(C));
    }

    #[test]
    fn what_a_crash_left_of_a_join_goes_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let key = [7; 32];
        let rows = [
            ("an account in the list", true, true, true),
            ("one finished but not listed", false, true, true),
            ("one that never got there", false, false, false),
        ];
        let mut listed = Vec::new();
        for (n, (_, in_list, finished, _)) in (1u8..).zip(rows) {
            let account = AccountId([n; 16]);
            let (db, _) = open(dir.path(), &key, account).unwrap();
            if finished {
                Facts::default().save(&db).unwrap();
            }
            if in_list {
                listed.push(account);
            }
        }
        let own = dir.path().join("client.db");
        std::fs::write(&own, b"").unwrap();
        sweep(dir.path(), &key, &listed).unwrap();
        for (n, (name, _, _, stays)) in (1u8..).zip(rows) {
            let database = database(dir.path(), AccountId([n; 16]));
            assert_eq!(database.exists(), stays, "{name}");
        }
        assert!(own.exists());
    }
}
