//! The app lock: a PIN, kept as a salted Argon2 hash among the client's sealed records. It keeps someone at an open
//! computer out of the app; what is on disk is sealed by the storage key, not by the PIN.

use argon2::Argon2;

use crate::{
    ctx::{Error, random},
    db::{Db, Table},
    state::Lock,
};

const KEY: &[u8] = b"pin";
const SHORTEST: usize = 4;
const SALT: usize = 16;

fn hash(pin: &str, salt: &[u8]) -> Result<[u8; 32], Error> {
    let mut hash = [0; 32];
    Argon2::default()
        .hash_password_into(pin.as_bytes(), salt, &mut hash)
        .map_err(|_| Error::Invalid("The PIN could not be checked."))?;
    Ok(hash)
}

pub(crate) fn exists(db: &Db) -> Result<bool, Error> {
    Ok(db.read(Table::Meta, KEY)?.is_some())
}

/// Passes when there is no PIN, or this is it.
pub(crate) fn check(db: &Db, pin: &str) -> Result<(), Error> {
    let Some(kept) = db.read(Table::Meta, KEY)? else {
        return Ok(());
    };
    let (salt, wanted) = kept
        .split_at_checked(SALT)
        .ok_or(Error::Storage("the PIN record is cut short".into()))?;
    match hash(pin, salt)?[..] == *wanted {
        true => Ok(()),
        false => Err(Error::Invalid("That PIN is not right.")),
    }
}

/// Sets, changes or, with an empty `new`, removes the PIN. `old` must be the one there is.
pub(crate) fn set(db: &Db, old: &str, new: &str) -> Result<Lock, Error> {
    check(db, old)?;
    if new.is_empty() {
        db.remove(Table::Meta, KEY)?;
        return Ok(Lock::Off);
    }
    if new.chars().count() < SHORTEST {
        return Err(Error::Invalid("A PIN has at least 4 characters."));
    }
    let salt = random::<SALT>()?;
    db.write(
        Table::Meta,
        KEY,
        0,
        &[&salt[..], &hash(new, &salt)?].concat(),
    )?;
    Ok(Lock::Open)
}
