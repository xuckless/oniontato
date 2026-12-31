//! Orgs: what `Hello` looks up, and what the dashboard manages.

use std::sync::{Arc, PoisonError};

use oniontato_admin_api::{InviteRow, NewOrg, OrgPatch, OrgSummary};
use oniontato_policy::{Policy, keys};
use oniontato_protocol::{self as protocol, Role};
use rusqlite::{Connection, params};

use crate::app::{App, random};
use crate::{Error, conversations, files, invites, members};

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
    pub(crate) fn info(&self) -> protocol::OrgInfo {
        protocol::OrgInfo {
            org_id: self.id.to_vec().into(),
            slug: self.slug.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            icon: self.icon.clone().unwrap_or_default().into(),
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

/// Makes the org and the invite its owner joins with. Returns the invite's code, for the link.
pub async fn admin_create(
    app: &Arc<App>,
    new: NewOrg,
) -> Result<(OrgSummary, InviteRow, String), Error> {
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
    let (invite, code) = app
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
            Ok((row, invite.code))
        })
        .await?;
    Ok((admin_get(app, &slug).await?, invite, code))
}

pub async fn admin_patch(app: &Arc<App>, slug: &str, patch: OrgPatch) -> Result<OrgSummary, Error> {
    let name = patch.name.as_deref().map(members::valid_name).transpose()?;
    let description = patch.description.as_deref().map(description).transpose()?;
    let stored = slug.to_owned();
    app.db
        .write(move |c| {
            let changed = c.execute(
                "UPDATE orgs SET name = coalesce(?2, name), description = coalesce(?3, description) WHERE slug = ?1",
                params![stored, name, description],
            )?;
            if changed == 0 { Err(missing()) } else { Ok(()) }
        })
        .await?;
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
