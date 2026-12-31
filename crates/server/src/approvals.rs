//! Who waits for an admin: newcomers where the org approves each one, and new devices where it approves those.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use oniontato_protocol::{self as protocol, Role, server_frame};
use rusqlite::{Connection, OptionalExtension, Row, params};
use tokio::sync::mpsc;

use crate::app::{App, Outbound, QUEUE, random};
use crate::conversations::id16;
use crate::members::{self, Newcomer};
use crate::session::Session;
use crate::{Error, Reply, audit, conversations, devices, policy, recovery};

/// Open requests in one org. How long one stays is `retention.join_request_days`.
const MOST: i64 = 200;

type Waiting = HashMap<u64, ([u8; 32], mpsc::Sender<Outbound>)>;

/// The sockets of devices that wait, by a number of their own.
#[derive(Default)]
pub(crate) struct Lobby {
    waiting: Mutex<Waiting>,
    next: AtomicU64,
}

impl Lobby {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn enter(&self, device: [u8; 32]) -> (u64, mpsc::Receiver<Outbound>) {
        let (tx, rx) = mpsc::channel(QUEUE);
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.lock().insert(id, (device, tx));
        (id, rx)
    }

    pub(crate) fn leave(&self, id: u64) {
        self.lock().remove(&id);
    }

    /// Tells the device and lets go of it: its socket may sign in again.
    pub(crate) fn decided(&self, device: &[u8; 32], accepted: bool) {
        self.lock().retain(|_, (waiting, tx)| {
            if waiting != device {
                return true;
            }
            let body = server_frame::Body::JoinDecided(protocol::JoinDecided { accepted });
            // A full queue is a socket that isn't reading; it learns when it signs in again.
            let _ = tx.try_send(Outbound::Frame(Box::new(protocol::ServerFrame {
                request_id: 0,
                body: Some(body),
            })));
            false
        });
    }
}

struct Request {
    id: [u8; 16],
    /// None: someone new.
    user: Option<[u8; 16]>,
    who: Newcomer,
    created_at: i64,
    /// Came with a recovery kit; true: the member's other devices go when it is let in.
    recovery: Option<bool>,
}

const COLUMNS: &str = "id, user_id, username, display_name, account_key, device_id, device_key, cert, device_name, platform, created_at";

impl Request {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            user: row.get(1)?,
            who: Newcomer {
                username: row.get(2)?,
                display_name: row.get(3)?,
                account_key: row.get(4)?,
                device: row.get(5)?,
                device_key: row.get(6)?,
                cert: row.get(7)?,
                device_name: row.get(8)?,
                platform: row.get(9)?,
            },
            created_at: row.get(10)?,
            recovery: row.get(11)?,
        })
    }

    fn wire(self) -> protocol::JoinRequest {
        protocol::JoinRequest {
            request_id: self.id.to_vec().into(),
            user_id: self.user.map(|id| id.to_vec()).unwrap_or_default().into(),
            username: self.who.username,
            display_name: self.who.display_name,
            device_name: self.who.device_name,
            created_at: self.created_at,
            recovery: self.recovery.is_some(),
        }
    }
}

/// Puts a request before the admins. Call inside the transaction that checked it; then [`tell_admins`].
pub(crate) fn insert(
    c: &Connection,
    org: [u8; 16],
    user: Option<[u8; 16]>,
    who: &Newcomer,
    now: i64,
) -> Result<(), Error> {
    let open: i64 = c.query_row(
        "SELECT count(*) FROM approvals WHERE org_id = ?1",
        [org],
        |row| row.get(0),
    )?;
    if open >= MOST {
        return Err(Error::quota(
            "Too many people are waiting to be let in. Try again later.",
        ));
    }
    c.execute(
        &format!(
            "INSERT INTO approvals ({COLUMNS}, org_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"
        ),
        params![
            random::<16>()?,
            user,
            who.username,
            who.display_name,
            who.account_key,
            who.device,
            who.device_key,
            who.cert,
            who.device_name,
            who.platform,
            now,
            org
        ],
    )?;
    Ok(())
}

/// Whether this device waits for an admin.
pub(crate) fn waits(c: &Connection, device: &[u8; 32]) -> Result<bool, Error> {
    Ok(c.query_row(
        "SELECT EXISTS (SELECT 1 FROM approvals WHERE device_id = ?1)",
        [device],
        |row| row.get(0),
    )?)
}

/// The member's devices that wait: id, name, platform and since when.
pub(crate) fn devices_of(c: &Connection, user: [u8; 16]) -> Result<Vec<protocol::Device>, Error> {
    let mut statement = c.prepare(
        "SELECT device_id, device_name, platform, created_at, recovery IS NOT NULL FROM approvals
         WHERE user_id = ?1 ORDER BY created_at",
    )?;
    let rows = statement.query_map([user], |row| {
        Ok(protocol::Device {
            device_id: row.get::<_, Vec<u8>>(0)?.into(),
            name: row.get(1)?,
            platform: row.get(2)?,
            created_at: row.get(3)?,
            pending: true,
            recovery: row.get(4)?,
            ..Default::default()
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Takes back requests for the member's devices, one or all. Returns how many.
pub(crate) fn withdraw(
    c: &Connection,
    user: [u8; 16],
    device: Option<[u8; 32]>,
) -> Result<usize, Error> {
    Ok(c.execute(
        "DELETE FROM approvals WHERE user_id = ?1 AND (?2 IS NULL OR device_id = ?2)",
        params![user, device],
    )?)
}

/// Takes back the request of one waiting device, at its own asking.
pub(crate) async fn withdraw_own(app: &App, org: [u8; 16], device: [u8; 32]) -> Reply {
    let now = app.now();
    let member = app
        .db
        .write(move |c| {
            let (username, member): (String, Option<[u8; 16]>) = c
                .query_row(
                    "DELETE FROM approvals WHERE org_id = ?1 AND device_id = ?2 RETURNING username, user_id",
                    params![org, device],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?
                .ok_or_else(|| Error::not_found("Someone has already answered this."))?;
            audit::record(c, org, &username, "withdrew a request", now)?;
            Ok(member)
        })
        .await?;
    if let Some(member) = member {
        recovery::warn(app, member).await?;
    }
    tell_admins(app, org).await?;
    Ok(server_frame::Body::Ack(protocol::Ack {}))
}

fn list(c: &Connection, org: [u8; 16]) -> Result<server_frame::Body, Error> {
    let mut statement = c.prepare(&format!(
        "SELECT {COLUMNS}, recovery FROM approvals WHERE org_id = ?1 ORDER BY created_at, id"
    ))?;
    let rows = statement.query_map([org], |row| Ok(Request::read(row)?.wire()))?;
    Ok(server_frame::Body::JoinRequests(protocol::JoinRequests {
        requests: rows.collect::<Result<_, _>>()?,
    }))
}

pub(crate) async fn tell_admins(app: &App, org: [u8; 16]) -> Result<(), Error> {
    let (requests, admins) = app
        .db
        .read(move |c| Ok((list(c, org)?, members::admins(c, org)?)))
        .await?;
    for admin in admins {
        app.registry.push_user(&admin, requests.clone());
    }
    Ok(())
}

pub async fn list_join_requests(
    app: &Arc<App>,
    s: &Session,
    _req: protocol::ListJoinRequests,
) -> Reply {
    policy::require_role(s, Role::Admin)?;
    let org = s.org;
    app.db.read(move |c| list(c, org)).await
}

pub async fn answer_join_request(
    app: &Arc<App>,
    s: &Session,
    req: protocol::AnswerJoinRequest,
) -> Reply {
    policy::require_role(s, Role::Admin)?;
    let (id, accept) = (id16(&req.request_id)?, req.accept);
    let (org, admin, now) = (s.org, s.username.clone(), app.now());
    let (user, known, device, gone) = app
        .db
        .write(move |c| {
            let request = c
                .query_row(
                    &format!(
                        "DELETE FROM approvals WHERE id = ?1 AND org_id = ?2 RETURNING {COLUMNS}, recovery"
                    ),
                    params![id, org],
                    Request::read,
                )
                .optional()?
                .ok_or_else(|| Error::not_found("Someone has already answered this."))?;
            let (known, who) = (request.user, request.who);
            let what = match known {
                Some(_) => format!("a device of {}", who.username),
                None => who.username.clone(),
            };
            let mut gone = Vec::new();
            let user = match (accept, known) {
                (false, _) => None,
                (true, Some(user)) => {
                    if let Some(replace) = request.recovery {
                        if members::find(c, org, user)?.check_standing(now).is_err() {
                            return Err(Error::forbidden(
                                "That account can't sign in now. Restore it first, or turn the request away.",
                            ));
                        }
                        gone = recovery::admit(c, org, user, &who, replace, now)?;
                    } else {
                        devices::insert(c, org, user, &who, now)?;
                    }
                    Some(user)
                }
                (true, None) => {
                    let policy = policy::load(c, org)?;
                    let role = members::default_role(&policy);
                    Some(members::enroll(c, org, &policy, &who, role, now)?)
                }
            };
            let verb = if accept { "let in" } else { "turned away" };
            audit::record(c, org, &admin, &format!("{verb} {what}"), now)?;
            Ok((user, known.map(|user| (user, request.recovery)), who.device, gone))
        })
        .await?;
    // Also when turned away: the warning about the request goes.
    if let Some((member, Some(_))) = known {
        recovery::tell(app, org, member, &gone).await?;
    }
    match user {
        Some(user) if known.is_some() => conversations::devices_changed(app, org, user).await?,
        Some(user) => {
            conversations::member_joined(app, org, user).await?;
            members::announce(app, org, user).await?;
        }
        None => {}
    }
    app.lobby.decided(&device, accept);
    tell_admins(app, org).await?;
    app.db.read(move |c| list(c, org)).await
}
