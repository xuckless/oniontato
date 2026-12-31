//! The recovery kit: made and saved from the accounts here, opened on a new device, and what the server says about the
//! times one was used. Restoring only writes the accounts down; each then signs itself in like any other (`net`), so an
//! org that can't be reached holds up none.

use std::io::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures::future::join_all;
use oniontato_crypto::{KIT_MOST, KitAccount, KitError, code_group_is, open_kit, seal_kit};
use oniontato_protocol::{self as protocol, client_frame, prost::Message as _, server_frame};
use tokio::time::timeout;
use zeroize::Zeroizing;

use crate::{
    AccountId, conversations,
    ctx::{Ctx, Error, random, reply},
    db::{Db, Table},
    event::Change,
    join::{Begun, Facts, Joined, Recovering},
    state::{KitOrg, KitStatus, RecoveryWarning, Secret},
};

/// How long making a kit waits for the servers.
const ASKING: Duration = Duration::from_secs(5);

/// What the engine holds while a kit is made or used. Never written down.
#[derive(Default)]
pub(crate) enum Held {
    #[default]
    Nothing,
    /// Made, and to be saved once the person has shown they wrote the code down.
    Made {
        code: Secret,
        ask: [usize; 2],
        file: Vec<u8>,
        accounts: Vec<AccountId>,
    },
    Opened(Vec<KitAccount>),
}

/// The member's own keys for a kit, if the server gives them before long.
async fn kit_directory(ctx: &Ctx) -> Option<protocol::Directory> {
    let ask = client_frame::Body::GetKitDirectory(protocol::GetKitDirectory {});
    let told = timeout(ASKING, ctx.conn.request(ask)).await.ok()?;
    let told = told.and_then(|body| reply!(body, KitDirectory)).ok()?;
    (!told.key.is_empty()).then_some(told)
}

/// A kit for every account that can be in one: those kept on this device that their server knows.
pub(crate) async fn make<'a>(accounts: impl Iterator<Item = &'a Arc<Ctx>>) -> Result<Held, Error> {
    let (mut entries, mut ids) = (Vec::new(), Vec::new());
    // All at once: the app does nothing else meanwhile.
    let asked = accounts.map(|ctx| async move { (ctx, kit_directory(ctx).await) });
    for (ctx, told) in join_all(asked).await {
        let facts = Facts::load(&ctx.db)?;
        if facts.user_id == [0; 16] {
            continue;
        }
        let mut verified = conversations::known_keys(&ctx.db)?;
        verified.retain(|known| known.verified);
        entries.push(ctx.core().kit_account(
            facts.server_key,
            facts.org,
            facts.org_name,
            facts.addresses,
            verified,
            // A server that can't be asked, or gives none: what this device has.
            told.map_or(facts.directory, |told| told.encode_to_vec()),
        )?);
        ids.push(ctx.account);
    }
    if entries.is_empty() {
        return Err(Error::Invalid(
            "There is no account yet that a kit could bring back.",
        ));
    }
    let (code, file) = seal_kit(entries)?;
    // Two different groups of the code to type back.
    let [first, second] = random::<2>()?.map(usize::from);
    let groups = code.split('-').count();
    let first = first % groups;
    let second = (first + 1 + second % (groups - 1)) % groups;
    Ok(Held::Made {
        code: Secret::new(code),
        ask: [first.min(second), first.max(second)],
        file,
        accounts: ids,
    })
}

/// Writes the file, if the groups typed back are the code's: readable by this person only, and on the disk before this
/// returns. An older file of that name stays as it was until the new one is whole.
pub(crate) fn save(held: &Held, typed: &[Secret; 2], path: &Path) -> Result<KitStatus, Error> {
    let Held::Made {
        code,
        ask,
        file,
        accounts,
    } = held
    else {
        return Err(Error::Invalid("Make a kit first."));
    };
    let right = ask
        .iter()
        .zip(typed)
        .all(|(&at, group)| code_group_is(code.expose(), at, group.expose()));
    if !right {
        return Err(Error::Invalid(
            "That isn't what the code says there. Look again at what you wrote down.",
        ));
    }
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // Made with mode 0600.
    let mut new = tempfile::NamedTempFile::new_in(folder)?;
    new.write_all(file)?;
    new.as_file().sync_all()?;
    new.persist(path).map_err(|e| e.error)?;
    #[cfg(unix)]
    std::fs::File::open(folder)?.sync_all()?;
    Ok(KitStatus::Saved(accounts.clone()))
}

/// The accounts in the kit at `path`.
pub(crate) fn open(path: &Path, code: &Secret) -> Result<Vec<KitAccount>, Error> {
    if std::fs::metadata(path)?.len() > KIT_MOST as u64 {
        return Err(KitError::NotAKit.into());
    }
    let file = Zeroizing::new(std::fs::read(path)?);
    Ok(open_kit(&file, code.expose())?)
}

/// What an org is called: its name, or else its slug.
pub(crate) fn org_name(account: &KitAccount) -> &str {
    match account.org_name.is_empty() {
        true => &account.org,
        false => &account.org_name,
    }
}

/// What the person is shown of the kit's accounts. `here`: whether the account is on this device already.
pub(crate) fn listed(kit: &[KitAccount], here: impl Fn(&KitAccount) -> bool) -> Vec<KitOrg> {
    kit.iter()
        .map(|account| KitOrg {
            name: org_name(account).to_owned(),
            username: account.username.clone(),
            already: here(account),
        })
        .collect()
}

/// Writes one account of a kit down as a new one, with a new device to be let in.
pub(crate) fn restore(
    dir: &Path,
    key: &[u8; 32],
    entry: &KitAccount,
    replace_devices: bool,
    device_name: String,
) -> Result<Joined, Error> {
    let mut begun = Begun::new(dir, key, false)?;
    let identity = begun.core.restore(entry)?;
    conversations::keep_known(&begun.db, entry.verified.clone())?;
    begun.db.persist(&mut begun.core)?;
    let mut facts = Facts {
        org: entry.org.clone(),
        org_name: entry.org_name.clone(),
        server_key: entry.server_id.clone(),
        device_id: identity.device_id,
        directory: entry.directory.clone(),
        recovery: Some(Recovering {
            replace_devices,
            device_name,
        }),
        ..Facts::default()
    };
    facts.learn(&entry.addresses);
    if facts.addresses.is_empty() {
        return Err(Error::Invalid(
            "The kit has no address this app may use for that org.",
        ));
    }
    facts.save(&begun.db)?;
    Ok(begun.done())
}

/// Kept in the client's own database: one byte for the state, then the accounts a saved kit holds.
const STATUSES: [(u8, KitStatus); 4] = [
    (0, KitStatus::Unasked),
    (1, KitStatus::Offered),
    (2, KitStatus::Later),
    (3, KitStatus::Refused),
];
const SAVED: u8 = 4;
const ROW: &[u8] = b"kit";

pub(crate) fn keep_status(local: &Db, status: &KitStatus) -> Result<(), Error> {
    let bytes: Vec<u8> = match status {
        KitStatus::Saved(accounts) => [SAVED]
            .into_iter()
            .chain(accounts.iter().flat_map(|a| a.0))
            .collect(),
        status => STATUSES
            .iter()
            .filter(|(_, known)| known == status)
            .map(|(byte, _)| *byte)
            .collect(),
    };
    local.write(Table::Meta, ROW, 0, &bytes)
}

pub(crate) fn status(local: &Db) -> Result<KitStatus, Error> {
    let bytes = local.read(Table::Meta, ROW)?.unwrap_or_default();
    Ok(match bytes.split_first() {
        Some((&SAVED, ids)) => {
            KitStatus::Saved(ids.as_chunks().0.iter().map(|id| AccountId(*id)).collect())
        }
        Some((byte, _)) => STATUSES
            .iter()
            .find(|(known, _)| known == byte)
            .map(|(_, status)| status.clone())
            .unwrap_or_default(),
        None => KitStatus::default(),
    })
}

/// By device id, the time of the use the person answered: another use of the kit is another warning.
fn answered_key(device: &[u8]) -> Vec<u8> {
    [b"kit_mine".as_slice(), device].concat()
}

pub(crate) fn was_mine(ctx: &Ctx, device: Vec<u8>, at: i64) -> Result<(), Error> {
    ctx.db
        .write(Table::Extra, &answered_key(&device), 0, &at.to_be_bytes())?;
    ctx.emit
        .change(ctx.account, Change::RecoveryAnswered { device, at });
    Ok(())
}

pub(crate) fn on_push(ctx: &Ctx, body: &server_frame::Body) -> bool {
    let server_frame::Body::RecoveryWarnings(list) = body else {
        return false;
    };
    let warnings = list
        .warnings
        .iter()
        // A request that still waits can't have been answered. A database that can't be read hides nothing.
        .filter(|w| {
            let answer = ctx.db.read(Table::Extra, &answered_key(&w.device_id));
            w.pending
                || answer
                    .ok()
                    .flatten()
                    .is_none_or(|at| at != w.at.to_be_bytes())
        })
        .map(|w| RecoveryWarning {
            device_id: w.device_id.to_vec(),
            device_name: w.device_name.clone(),
            at: w.at,
            pending: w.pending,
        })
        .collect();
    ctx.emit.change(ctx.account, Change::Recoveries(warnings));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_is_kept() {
        let db = Db::in_memory(&[7; 32]).unwrap();
        assert_eq!(status(&db).unwrap(), KitStatus::Unasked);
        for kept in [
            KitStatus::Offered,
            KitStatus::Later,
            KitStatus::Refused,
            KitStatus::Saved(vec![AccountId([1; 16]), AccountId([2; 16])]),
            KitStatus::Saved(vec![]),
            KitStatus::Unasked,
        ] {
            keep_status(&db, &kept).unwrap();
            assert_eq!(status(&db).unwrap(), kept);
        }
    }

    /// The file is for this person only, whole, and in place of an older one only once it is.
    #[test]
    fn saving_takes_the_right_groups() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kit");
        std::fs::write(&path, b"older").unwrap();
        let held = Held::Made {
            code: "AAAA-BBBB-CCCC".into(),
            ask: [0, 2],
            file: b"newer".to_vec(),
            accounts: vec![AccountId([3; 16])],
        };
        let typed = |a: &str, b: &str| [a, b].map(Secret::from);
        for (first, second) in [("AAAA", "BBBB"), ("CCCC", "AAAA"), ("", "")] {
            assert!(save(&held, &typed(first, second), &path).is_err());
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"older");
        let saved = save(&held, &typed("aaaa", " cc cc"), &path).unwrap();
        assert_eq!(saved, KitStatus::Saved(vec![AccountId([3; 16])]));
        assert_eq!(std::fs::read(&path).unwrap(), b"newer");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
