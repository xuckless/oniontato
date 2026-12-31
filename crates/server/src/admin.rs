//! The admin API of `oniontato-admin-api`, for the dashboard: from this computer only, and with the admin token.

use std::io::Write as _;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use axum::extract::{ConnectInfo, FromRequestParts, Path as UrlPath, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use oniontato_admin_api::{
    ApiError, AuditRow, BackupRow, ChannelRow, CreatedInvite, CreatedOrg, InviteRow, MemberChange,
    MemberRow, NewChannel, NewInvite, NewOrg, OrgPatch, OrgSummary, PATH, PolicyValues,
    ServerConfig, Status,
};
use oniontato_protocol::prost::Message as _;
use oniontato_protocol::{self as protocol, ErrorCode};

use crate::app::{App, hex, random};
use crate::config::Config;
use crate::limits::per_minute;
use crate::session::ct_eq;
use crate::{Error, audit, backup, conversations, invites, members, orgs, policy, reach};

const TOKEN_FILE: &str = "admin-token";

const STATUSES: [(ErrorCode, StatusCode); 8] = [
    (ErrorCode::Unauthenticated, StatusCode::UNAUTHORIZED),
    (ErrorCode::Forbidden, StatusCode::FORBIDDEN),
    (ErrorCode::Policy, StatusCode::FORBIDDEN),
    (ErrorCode::NotFound, StatusCode::NOT_FOUND),
    (ErrorCode::Conflict, StatusCode::CONFLICT),
    (ErrorCode::Quota, StatusCode::CONFLICT),
    (ErrorCode::RateLimited, StatusCode::TOO_MANY_REQUESTS),
    (ErrorCode::Internal, StatusCode::INTERNAL_SERVER_ERROR),
];

struct Failure(StatusCode, ApiError);

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        let status = STATUSES.iter().find(|(code, _)| *code == error.code());
        if status.is_some_and(|(_, status)| status.is_server_error()) {
            log::error!("admin: {error}");
        }
        let wire = error.to_wire();
        let field = (!wire.setting.is_empty()).then_some(wire.setting);
        Self(
            status.map_or(StatusCode::BAD_REQUEST, |(_, status)| *status),
            ApiError {
                message: wire.message,
                field,
            },
        )
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, Json(self.1)).into_response()
    }
}

type Answer<T> = Result<Json<T>, Failure>;

/// The admin token, made on first use in a file only its owner may read.
pub fn token(data_dir: &Path) -> Result<String, Error> {
    let path = data_dir.join(TOKEN_FILE);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    match options.open(&path) {
        Ok(mut file) => {
            let token = hex(&random::<32>()?);
            file.write_all(token.as_bytes())?;
            Ok(token)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            Ok(std::fs::read_to_string(path)?.trim().to_owned())
        }
        Err(e) => Err(e.into()),
    }
}

/// Proof that the request carries the admin token.
struct Owner;

impl FromRequestParts<Arc<App>> for Owner {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Failure> {
        let given = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "));
        let expected = token(Path::new(&app.cfg.data_dir))?;
        if given.is_some_and(|given| ct_eq(given.as_bytes(), expected.as_bytes())) {
            Ok(Self)
        } else {
            Err(Error::unauthenticated("The admin token is missing or wrong.").into())
        }
    }
}

async fn local_only(request: Request, next: Next) -> Response {
    let local = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|peer| peer.0.ip().is_loopback());
    if local {
        next.run(request).await
    } else {
        Failure::from(Error::forbidden(
            "The admin API answers this computer only.",
        ))
        .into_response()
    }
}

pub fn routes() -> Router<Arc<App>> {
    let api = Router::new()
        .route("/status", get(status))
        .route("/config", get(get_config).put(put_config))
        .route("/orgs", get(list_orgs).post(create_org))
        .route(
            "/orgs/{slug}",
            get(get_org).patch(patch_org).delete(delete_org),
        )
        .route("/orgs/{slug}/policy", get(get_policy).put(put_policy))
        .route("/orgs/{slug}/members", get(list_members))
        .route("/orgs/{slug}/members/{username}", post(change_member))
        .route(
            "/orgs/{slug}/invites",
            get(list_invites).post(create_invite),
        )
        .route("/orgs/{slug}/invites/{id}", delete(revoke_invite))
        .route(
            "/orgs/{slug}/channels",
            get(list_channels).post(create_channel),
        )
        .route("/orgs/{slug}/audit", get(list_audit))
        .route("/backups", get(list_backups).post(create_backup))
        .route_layer(middleware::from_fn(local_only));
    Router::new().nest(PATH, api)
}

async fn org_id(app: &App, slug: &str) -> Result<[u8; 16], Error> {
    let org = orgs::by_slug(app, slug).await?;
    Ok(org
        .ok_or_else(|| Error::not_found("There is no org with that name here."))?
        .id)
}

fn created(app: &App, org: &str, invite: InviteRow, code: String) -> CreatedInvite {
    let addresses = reach::addresses(app);
    let warning = reach::invite_warning(&addresses).map(str::to_owned);
    let link = protocol::InviteLink {
        addresses,
        org: org.to_owned(),
        code,
        server_key: app.key.public().to_vec().into(),
    };
    CreatedInvite {
        invite,
        link: format!(
            "oniontato://join/{}",
            URL_SAFE_NO_PAD.encode(link.encode_to_vec())
        ),
        warning,
    }
}

async fn status(State(app): State<Arc<App>>) -> Answer<Status> {
    let data_dir = app.cfg.data_dir.clone();
    let (storage_used, disk_free) = tokio::task::spawn_blocking(move || {
        Ok::<_, Error>((
            backup::size(Path::new(&data_dir)),
            fs2::available_space(&data_dir)?,
        ))
    })
    .await
    .map_err(Error::internal)??;
    Ok(Json(Status {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        started_at: app.started_at,
        server_key: hex(&app.key.public()),
        addresses: reach::addresses(&app),
        reach: reach::state(&app),
        online_devices: app.registry.online_devices(),
        active_calls: app.calls.active(),
        storage_used,
        disk_free,
    }))
}

/// What the next start will use.
async fn get_config(_: Owner, State(app): State<Arc<App>>) -> Answer<ServerConfig> {
    Ok(Json(Config::load(Path::new(&app.cfg.data_dir))?.0))
}

async fn put_config(
    _: Owner,
    State(app): State<Arc<App>>,
    Json(mut config): Json<ServerConfig>,
) -> Answer<ServerConfig> {
    if let Some((field, message)) = Config::problem(&config) {
        let error = ApiError {
            message: message.to_owned(),
            field: Some(field.to_owned()),
        };
        return Err(Failure(StatusCode::BAD_REQUEST, error));
    }
    // The folder is where this file lives; it is not moved from here.
    config.data_dir.clone_from(&app.cfg.data_dir);
    let config = Config(config);
    config.save()?;
    Ok(Json(config.0))
}

async fn list_orgs(_: Owner, State(app): State<Arc<App>>) -> Answer<Vec<OrgSummary>> {
    Ok(Json(orgs::admin_list(&app).await?))
}

async fn create_org(
    _: Owner,
    State(app): State<Arc<App>>,
    Json(new): Json<NewOrg>,
) -> Answer<CreatedOrg> {
    app.rate("admin-create", b"org", per_minute(30))?;
    let (org, invite, code) = orgs::admin_create(&app, new).await?;
    let owner_invite = created(&app, &org.slug, invite, code);
    Ok(Json(CreatedOrg { org, owner_invite }))
}

async fn get_org(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
) -> Answer<OrgSummary> {
    Ok(Json(orgs::admin_get(&app, &slug).await?))
}

async fn patch_org(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
    Json(patch): Json<OrgPatch>,
) -> Answer<OrgSummary> {
    Ok(Json(orgs::admin_patch(&app, &slug, patch).await?))
}

async fn delete_org(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
) -> Answer<()> {
    Ok(Json(orgs::admin_delete(&app, &slug).await?))
}

async fn get_policy(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
) -> Answer<PolicyValues> {
    Ok(Json(
        policy::of(&app, org_id(&app, &slug).await?)
            .await?
            .to_json(),
    ))
}

async fn put_policy(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
    Json(changes): Json<PolicyValues>,
) -> Answer<PolicyValues> {
    let org = org_id(&app, &slug).await?;
    let policy = policy::update(&app, org, "", move |policy| {
        policy.apply_json(&changes)?;
        Ok(changes.into_keys().collect())
    })
    .await?;
    Ok(Json(policy.to_json()))
}

async fn list_members(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
) -> Answer<Vec<MemberRow>> {
    Ok(Json(
        members::admin_list(&app, org_id(&app, &slug).await?).await?,
    ))
}

async fn change_member(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath((slug, username)): UrlPath<(String, String)>,
    Json(change): Json<MemberChange>,
) -> Answer<MemberRow> {
    Ok(Json(
        members::admin_change(&app, org_id(&app, &slug).await?, &username, change).await?,
    ))
}

async fn list_invites(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
) -> Answer<Vec<InviteRow>> {
    Ok(Json(
        invites::admin_list(&app, org_id(&app, &slug).await?).await?,
    ))
}

async fn create_invite(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
    Json(new): Json<NewInvite>,
) -> Answer<CreatedInvite> {
    app.rate("admin-create", b"invite", per_minute(60))?;
    let (invite, code) = invites::admin_create(&app, org_id(&app, &slug).await?, new).await?;
    Ok(Json(created(&app, &slug, invite, code)))
}

async fn revoke_invite(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath((slug, id)): UrlPath<(String, String)>,
) -> Answer<()> {
    Ok(Json(
        invites::admin_revoke(&app, org_id(&app, &slug).await?, &id).await?,
    ))
}

async fn list_channels(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
) -> Answer<Vec<ChannelRow>> {
    Ok(Json(
        conversations::admin_list(&app, org_id(&app, &slug).await?).await?,
    ))
}

async fn create_channel(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
    Json(new): Json<NewChannel>,
) -> Answer<ChannelRow> {
    Ok(Json(
        conversations::admin_create(&app, org_id(&app, &slug).await?, new).await?,
    ))
}

#[derive(serde::Deserialize)]
struct Page {
    before: Option<u64>,
}

async fn list_audit(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
    Query(page): Query<Page>,
) -> Answer<Vec<AuditRow>> {
    Ok(Json(
        audit::list(&app, org_id(&app, &slug).await?, page.before, 100).await?,
    ))
}

async fn list_backups(_: Owner, State(app): State<Arc<App>>) -> Answer<Vec<BackupRow>> {
    Ok(Json(backup::list(&app).await?))
}

async fn create_backup(_: Owner, State(app): State<Arc<App>>) -> Answer<BackupRow> {
    Ok(Json(backup::run(&app).await?))
}
