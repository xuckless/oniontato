//! Orgs: what `Hello` looks up, and what the dashboard manages.

use std::sync::{Arc, PoisonError};

use oniontato_admin_api::{InviteRow, NewOrg, OrgPatch, OrgSummary};
use oniontato_policy::{Policy, Value, keys};
use oniontato_protocol::{self as protocol, JoinMode, OrgPicture, Role, server_frame};
use rusqlite::{Connection, params};

use crate::app::{App, hex, random};
use crate::session::Session;
use crate::{Error, Reply, audit, conversations, files, invites, members, policy};

const DESCRIPTION_MAX: usize = 500;

pub struct Org {
    pub id: [u8; 16],
    pub slug: String,
    pub name: String,
    pub description: String,
    pub icon: Option<Vec<u8>>,
    pub created_at: i64,
}

impl Org {
    pub(crate) fn info(&self, policy: &Policy) -> protocol::OrgInfo {
        let mode = match policy.text(keys::JOINING_MODE).as_str() {
            "open" => JoinMode::Open,
            "approval" => JoinMode::Approval,
            _ => JoinMode::Invite,
        };
        protocol::OrgInfo {
            org_id: self.id.to_vec().into(),
            slug: self.slug.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            icon: self.icon.clone().unwrap_or_default().into(),
            join_mode: mode as i32,
            rules: policy.text(keys::JOINING_RULES),
            welcome_message: policy.text(keys::JOINING_WELCOME_MESSAGE),
        }
    }
}

/// Every org, or the one with this slug.
fn select(c: &Connection, slug: Option<&str>) -> Result<Vec<Org>, Error> {
    let mut statement = c.prepare(
        "SELECT id, slug, name, description, icon, created_at FROM orgs WHERE ?1 IS NULL OR slug = ?1 ORDER BY slug",
    )?;
    let rows = statement.query_map([slug], |row| {
        Ok(Org {
            id: row.get(0)?,
            slug: row.get(1)?,
            name: row.get(2)?,
            description: row.get(3)?,
            icon: row.get(4)?,
            created_at: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub async fn by_slug(app: &App, slug: &str) -> Result<Option<Org>, Error> {
    let slug = slug.to_owned();
    app.db
        .read(move |c| Ok(select(c, Some(&slug))?.pop()))
        .await
}

/// Every org, or the one with this slug, as the dashboard lists them.
async fn summaries(app: &Arc<App>, slug: Option<String>) -> Result<Vec<OrgSummary>, Error> {
    let registry = Arc::clone(app);
    app.db
        .read(move |c| {
            select(c, slug.as_deref())?
                .into_iter()
                .map(|org| {
                    let members = c.query_row(
                        "SELECT count(*) FROM users WHERE org_id = ?1 AND removed_at IS NULL",
                        [org.id],
                        |row| row.get(0),
                    )?;
                    Ok(OrgSummary {
                        members,
                        online: registry.registry.online_users(&org.id),
                        channels: conversations::channel_count(c, org.id)?,
                        storage_used: files::storage_used(c, org.id, None)?,
                        slug: org.slug,
                        name: org.name,
                        description: org.description,
                        created_at: org.created_at,
                    })
                })
                .collect()
        })
        .await
}

/// Each picture's columns and the most it may weigh.
fn picture(wanted: i32) -> Result<(&'static str, usize), Error> {
    match OrgPicture::try_from(wanted) {
        Ok(OrgPicture::Icon) => Ok(("icon", 256 * 1024)),
        Ok(OrgPicture::Banner) => Ok(("banner", 512 * 1024)),
        _ => Err(Error::bad_request("There is no such picture.")),
    }
}

pub async fn set_org_picture(app: &Arc<App>, s: &Session, req: protocol::SetOrgPicture) -> Reply {
    policy::require_role(s, Role::Admin)?;
    app.rate("profile", &s.user, app.limits.rates.profile)?;
    let (column, most) = picture(req.picture)?;
    let mut id = String::new();
    if !req.image.is_empty() {
        members::check_picture(&req.image, most)?;
        id = hex(&random::<16>()?);
    }
    let (org, admin, now) = (s.org, s.username.clone(), app.now());
    app.db
        .write(move |c| {
            c.execute(
                &format!("UPDATE orgs SET {column} = ?2, {column}_id = ?3 WHERE id = ?1"),
                params![org, (!id.is_empty()).then(|| req.image.to_vec()), id],
            )?;
            audit::record(c, org, &admin, &format!("changed the org's {column}"), now)
        })
        .await?;
    let policy = policy::publish(app, org).await?;
    Ok(server_frame::Body::Policy(policy::wire(&policy)))
}

pub async fn get_org_picture(app: &Arc<App>, s: &Session, req: protocol::GetOrgPicture) -> Reply {
    let (org, (column, _)) = (s.org, picture(req.picture)?);
    let image: Option<Vec<u8>> = app
        .db
        .read(move |c| {
            Ok(c.query_row(
                &format!("SELECT {column} FROM orgs WHERE id = ?1"),
                [org],
                |row| row.get(0),
            )?)
        })
        .await?;
    Ok(server_frame::Body::OrgPicture(protocol::OrgPictureData {
        picture: req.picture,
        image: image.unwrap_or_default().into(),
    }))
}

fn missing() -> Error {
    Error::not_found("There is no org with that name here.")
}

fn description(text: &str) -> Result<String, Error> {
    let text = text.trim();
    if text.chars().count() <= DESCRIPTION_MAX {
        Ok(text.to_owned())
    } else {
        Err(Error::bad_request(
            "A description has at most 500 characters.",
        ))
    }
}

pub async fn admin_list(app: &Arc<App>) -> Result<Vec<OrgSummary>, Error> {
    summaries(app, None).await
}

pub async fn admin_get(app: &Arc<App>, slug: &str) -> Result<OrgSummary, Error> {
    summaries(app, Some(slug.to_owned()))
        .await?
        .pop()
        .ok_or_else(missing)
}

/// Makes the org and the invite its owner joins with. Returns the invite, with its code, for the link.
pub async fn admin_create(
    app: &Arc<App>,
    new: NewOrg,
) -> Result<(OrgSummary, InviteRow, protocol::Invite), Error> {
    let slug = new.slug;
    let letters = slug
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !(2..=32).contains(&slug.len()) || !letters {
        return Err(Error::bad_request(
            "A short name has 2 to 32 of a-z, 0-9 and -.",
        ));
    }
    let name = members::valid_name(&new.name)?;
    let description = description(&new.description)?;
    let id: [u8; 16] = random()?;
    let (most, now) = (app.cfg.max_orgs, app.now());
    let stored = slug.clone();
    let (row, invite) = app
        .db
        .write(move |c| {
            let orgs = select(c, None)?;
            if orgs.iter().any(|org| org.slug == stored) {
                return Err(Error::conflict("There is already an org with that short name."));
            }
            if orgs.len() >= most as usize {
                return Err(Error::quota("This server has as many orgs as it allows."));
            }
            c.execute(
                "INSERT INTO orgs (id, slug, name, description, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, stored, name, description, now],
            )?;
            let ttl = u32::try_from(Policy::default().number(keys::JOINING_INVITE_TTL_HOURS)).map_err(Error::internal)?;
            let (invite, row) = invites::insert(c, id, None, "", invites::New { ttl_hours: ttl, uses: 1, role: Role::Owner }, now)?;
            Ok((row, invite))
        })
        .await?;
    Ok((admin_get(app, &slug).await?, row, invite))
}

pub async fn admin_patch(app: &Arc<App>, slug: &str, patch: OrgPatch) -> Result<OrgSummary, Error> {
    let org = by_slug(app, slug).await?.ok_or_else(missing)?.id;
    let changes = [
        (keys::ORG_NAME, patch.name),
        (keys::ORG_DESCRIPTION, patch.description),
    ];
    let changes: Vec<_> = changes
        .into_iter()
        .filter_map(|(key, text)| Some((key.to_owned(), Value::Text(text?))))
        .collect();
    if !changes.is_empty() {
        policy::update(app, org, "", move |policy| {
            let keys = changes.iter().map(|(key, _)| key.clone()).collect();
            policy.apply(changes)?;
            Ok(keys)
        })
        .await?;
    }
    admin_get(app, slug).await
}

pub async fn admin_delete(app: &App, slug: &str) -> Result<(), Error> {
    let org = by_slug(app, slug).await?.ok_or_else(missing)?.id;
    app.db
        .write(move |c| {
            c.execute("DELETE FROM orgs WHERE id = ?1", [org])?;
            Ok(())
        })
        .await?;
    app.policies
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&org);
    app.registry.close_org(&org);
    Ok(())
}
