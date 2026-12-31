//! The one place where roles and org settings decide whether a request may go ahead.

use std::sync::{Arc, PoisonError};

use oniontato_policy::{Policy, Value, keys};
use oniontato_protocol::{self as protocol, Role, SetPolicy, server_frame};
use rusqlite::Connection;

use crate::app::App;
use crate::session::Session;
use crate::{Error, Reply, audit};

/// Settings only the org owner may change: they decide what the server can read.
const OWNER_ONLY: [&str; 2] = [
    keys::SECURITY_READABLE_CHANNELS,
    keys::SECURITY_WHO_MAY_CREATE_READABLE,
];

pub(crate) fn load(c: &Connection, org: [u8; 16]) -> Result<Policy, Error> {
    let mut statement =
        c.prepare_cached("SELECT key, value FROM policy_values WHERE org_id = ?1")?;
    let rows = statement.query_map([org], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut policy = Policy::default();
    for row in rows {
        let (key, json) = row?;
        // A value that no longer reads is left out, so its default applies.
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&json)
            && let Ok(value) = Value::try_from(&json)
        {
            policy.values.insert(key, value);
        }
    }
    Ok(policy)
}

/// The org's settings, cached until [`update`] changes them.
pub async fn of(app: &App, org: [u8; 16]) -> Result<Arc<Policy>, Error> {
    if let Some(policy) = cached(app, org) {
        return Ok(policy);
    }
    let policy = Arc::new(app.db.read(move |c| load(c, org)).await?);
    app.policies
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(org, Arc::clone(&policy));
    Ok(policy)
}

/// [`of`], if it was asked for since the server started. Signing in asks for it.
pub(crate) fn cached(app: &App, org: [u8; 16]) -> Option<Arc<Policy>> {
    app.policies
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&org)
        .cloned()
}

pub fn require_role(s: &Session, lowest: Role) -> Result<(), Error> {
    if s.role as i32 >= lowest as i32 {
        Ok(())
    } else {
        Err(Error::forbidden("Your role does not allow this."))
    }
}

/// For "who may" settings, e.g. `keys::CHANNELS_WHO_MAY_CREATE`.
pub async fn require_who(app: &App, s: &Session, key: &'static str) -> Result<(), Error> {
    if of(app, s.org).await?.who(key).allows(s.role) {
        Ok(())
    } else {
        Err(Error::policy(
            key,
            "Your role does not allow this in this org.",
        ))
    }
}

/// For on/off settings, e.g. `keys::FILES_ENABLED`.
pub async fn require_on(app: &App, org: [u8; 16], key: &'static str) -> Result<(), Error> {
    if of(app, org).await?.flag(key) {
        Ok(())
    } else {
        Err(Error::policy(key, "This is turned off in this org."))
    }
}

/// Changes an org's settings, records who did it and tells everyone. `actor` is None for the dashboard.
pub async fn update(
    app: &App,
    org: [u8; 16],
    actor: &str,
    change: impl FnOnce(&mut Policy) -> Result<Vec<String>, Error> + Send + 'static,
) -> Result<Arc<Policy>, Error> {
    let now = app.now();
    let actor = actor.to_owned();
    let policy = app
        .db
        .write(move |c| {
            let mut policy = load(c, org)?;
            let changed = change(&mut policy)?;
            for key in &changed {
                let Some(value) = policy.values.get(key) else {
                    continue;
                };
                let json = serde_json::Value::from(value.clone()).to_string();
                c.execute(
                    "INSERT INTO policy_values (org_id, key, value) VALUES (?1, ?2, ?3)
                     ON CONFLICT (org_id, key) DO UPDATE SET value = excluded.value",
                    rusqlite::params![org, key, json],
                )?;
            }
            audit::record(
                c,
                org,
                &actor,
                &format!("changed settings: {}", changed.join(", ")),
                now,
            )?;
            Ok(policy)
        })
        .await?;
    let policy = Arc::new(policy);
    app.policies
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(org, Arc::clone(&policy));
    app.registry
        .push_org(&org, server_frame::Body::Policy(wire(&policy)));
    Ok(policy)
}

pub(crate) fn wire(policy: &Policy) -> protocol::Policy {
    protocol::Policy {
        settings: policy.to_wire(),
    }
}

pub async fn set_policy(app: &Arc<App>, s: &Session, req: SetPolicy) -> Reply {
    require_role(s, Role::Admin)?;
    if s.role != Role::Owner
        && req
            .settings
            .iter()
            .any(|setting| OWNER_ONLY.contains(&setting.key.as_str()))
    {
        return Err(Error::forbidden(
            "Only the org owner may change what the server can read.",
        ));
    }
    if req.settings.is_empty() {
        return Err(Error::bad_request("No setting was given."));
    }
    let policy = update(app, s.org, &s.username, move |policy| {
        policy.apply_wire(&req.settings)?;
        Ok(req
            .settings
            .into_iter()
            .map(|setting| setting.key)
            .collect())
    })
    .await?;
    Ok(server_frame::Body::Policy(wire(&policy)))
}
