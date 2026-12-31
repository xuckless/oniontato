//! The admin API of `oniontato-admin-api`, for the dashboard: from this computer unless the owner opened it to the
//! network, never through the relay, and with the admin token.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{
    ConnectInfo, FromRequest, FromRequestParts, Path as UrlPath, Query, Request, State,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use oniontato_admin_api::{
    ApiError, AuditLog, BackupKey, BackupKit, BackupRow, Backups, CONTENT_TYPE, ChannelRow,
    Channels, CreatedInvite, CreatedOrg, DashboardAccess, Direct, Health, InviteRow, Invites, Live,
    LogLevel, LogLines, MemberChange, MemberRow, Members, NewChannel, NewInvite, NewOrg, OrgPatch,
    OrgSummary, Orgs, PATH, PolicyValues, ServerConfig, Status, TunnelStatus, WayChoice,
};
use oniontato_policy::Policy;
use oniontato_protocol::address::{self, Span};
use oniontato_protocol::prost::Message;
use oniontato_protocol::{self as protocol, Ack, ErrorCode};

use crate::app::{App, hex, secret_file};
use crate::config::Config;
use crate::conversations::id16;
use crate::directory::{Holder, share};
use crate::limits::per_minute;
use crate::reach::NoAdmin;
use crate::session::ct_eq;
use crate::{
    Error, audit, backup, conversations, health, helper, invites, logs, members, orgs, policy,
    reach, stats,
};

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
        (self.0, Proto(self.1)).into_response()
    }
}

/// A protobuf body, either way.
struct Proto<T>(T);

impl<T: Message> IntoResponse for Proto<T> {
    fn into_response(self) -> Response {
        (
            [(header::CONTENT_TYPE, CONTENT_TYPE)],
            self.0.encode_to_vec(),
        )
            .into_response()
    }
}

impl<T: Message + Default, S: Send + Sync> FromRequest<S> for Proto<T> {
    type Rejection = Failure;

    async fn from_request(request: Request, state: &S) -> Result<Self, Failure> {
        let typed = request
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|kind| kind == CONTENT_TYPE);
        let body = Bytes::from_request(request, state).await;
        body.ok()
            .filter(|_| typed)
            .and_then(|body| T::decode(body).ok())
            .map(Self)
            .ok_or_else(|| Error::bad_request(format!("Send the body as {CONTENT_TYPE}.")).into())
    }
}

type Answer<T> = Result<Proto<T>, Failure>;

/// The admin token, made on first use in a file only its owner may read.
pub fn token(data_dir: &Path) -> Result<String, Error> {
    secret_file(&data_dir.join(TOKEN_FILE))
}

fn holds_token(app: &App, headers: &HeaderMap) -> Result<(), Error> {
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    let expected = token(Path::new(&app.cfg.data_dir))?;
    if given.is_some_and(|given| ct_eq(given.as_bytes(), expected.as_bytes())) {
        Ok(())
    } else {
        Err(Error::unauthenticated(
            "The admin token is missing or wrong.",
        ))
    }
}

/// Proof that the request carries the admin token.
struct Owner;

impl FromRequestParts<Arc<App>> for Owner {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Failure> {
        holds_token(app, &parts.headers)?;
        Ok(Self)
    }
}

/// Whether the request was meant for this computer by name: what a tunnel that adds no header still gives away, since
/// its visitors ask for its public name.
fn asks_for_this_computer(request: &Request) -> bool {
    let host = request.headers().get(header::HOST);
    let host = host.and_then(|host| host.to_str().ok());
    host.or_else(|| request.uri().authority().map(|a| a.as_str()))
        .is_some_and(|host| address::span(&format!("http://{host}")) == Ok(Span::Loopback))
}

/// Nobody who came through the relay or a proxy may ask. This computer may, asking for itself. Another one only when
/// the owner opened the dashboard to the network, the server has a certificate (so it speaks TLS to it) and it shows
/// the token, whatever it asks.
fn admitted(app: &App, request: &Request) -> Result<(), Error> {
    let refused = || Error::forbidden("The admin API answers this computer only.");
    if request.extensions().get::<NoAdmin>().is_some() {
        return Err(refused());
    }
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|peer| peer.0.ip().to_canonical());
    if peer.is_some_and(|ip| ip.is_loopback()) {
        return asks_for_this_computer(request)
            .then_some(())
            .ok_or_else(refused);
    }
    let open =
        app.cfg.dashboard_access() == DashboardAccess::Network && app.cfg.certificate.is_some();
    let peer = peer.filter(|_| open).ok_or_else(refused)?;
    app.rate("admin-remote", peer.to_string().as_bytes(), per_minute(120))?;
    holds_token(app, request.headers())
}

async fn guard(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    match admitted(&app, &request) {
        Ok(()) => next.run(request).await,
        Err(error) => Failure::from(error).into_response(),
    }
}

pub fn routes(app: &Arc<App>) -> Router<Arc<App>> {
    let api = Router::new()
        .route("/status", get(status))
        .route("/live", get(live))
        .route("/health", get(get_health))
        .route("/logs", get(get_logs))
        .route("/log-level", put(put_log_level))
        .route("/config", get(get_config).put(put_config))
        .route("/way", put(put_way))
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
        .route("/backup-key", get(backup_key))
        .route("/backup-kit", get(backup_kit).post(backup_kit_saved))
        .route_layer(middleware::from_fn_with_state(app.clone(), guard));
    Router::new().nest(PATH, api)
}

async fn org_id(app: &App, slug: &str) -> Result<[u8; 16], Error> {
    let org = orgs::by_slug(app, slug).await?;
    Ok(org
        .ok_or_else(|| Error::not_found("There is no org with that name here."))?
        .id)
}

fn created(app: &App, org: &str, row: InviteRow, invite: protocol::Invite) -> CreatedInvite {
    let directory = id16(&invite.invite_id)
        .ok()
        .and_then(|id| share(app, &Holder::Invite(id)));
    let addresses = reach::addresses(app);
    let warning = reach::invite_warning(&addresses).map(str::to_owned);
    let link = protocol::InviteLink {
        addresses,
        org: org.to_owned(),
        code: invite.code,
        server_key: app.key.id().to_vec().into(),
        directory,
    };
    CreatedInvite {
        invite: Some(row),
        link: format!(
            "{}{}",
            oniontato_protocol::invite::APP,
            URL_SAFE_NO_PAD.encode(link.encode_to_vec())
        ),
        warning,
    }
}

async fn status(_: Owner, State(app): State<Arc<App>>) -> Answer<Status> {
    let asked = Arc::clone(&app);
    let (storage_used, disk_free) = tokio::task::spawn_blocking(move || {
        let dir = Path::new(&asked.cfg.data_dir);
        Ok::<_, Error>((asked.stats.storage(dir), fs2::available_space(dir)?))
    })
    .await
    .map_err(Error::internal)??;
    Ok(Proto(Status {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        started_at: app.started_at,
        server_key: hex(&app.key.id()),
        addresses: reach::addresses(&app),
        reach: Some(reach::state(&app)),
        online_devices: app.registry.online_devices(),
        active_calls: app.calls.active(),
        storage_used,
        disk_free,
        tunnel: Some(reach::tunnel_status(&app)),
        led_here: reach::led_here(&app),
        backups: Some(backup::health(&app).await?),
        people_in_calls: app.calls.people(),
        files_moving: app.stats.files.count(),
        worst: health::check(&app).await?.into_iter().next(),
        router: Some(app.portmap.outcome().status()),
        address_private: app.directory.keeps_private(),
    }))
}

#[derive(serde::Deserialize)]
struct Since {
    #[serde(default)]
    since: u64,
}

async fn live(_: Owner, State(app): State<Arc<App>>, Query(from): Query<Since>) -> Answer<Live> {
    Ok(Proto(stats::live(&app, from.since).await?))
}

async fn get_health(_: Owner, State(app): State<Arc<App>>) -> Answer<Health> {
    let checks = health::check(&app).await?;
    Ok(Proto(Health { checks }))
}

async fn get_logs(_: Owner, Query(from): Query<Since>) -> Answer<LogLines> {
    Ok(Proto(logs::lines(from.since)))
}

/// Until the server stops; `server.json` keeps what the next start uses.
async fn put_log_level(_: Owner, Proto(level): Proto<LogLevel>) -> Answer<LogLevel> {
    logs::set_level(&level.level)?;
    Ok(Proto(level))
}

/// What the next start will use.
async fn get_config(_: Owner, State(app): State<Arc<App>>) -> Answer<ServerConfig> {
    Ok(Proto(Config::load(Path::new(&app.cfg.data_dir))?.0))
}

async fn put_config(
    _: Owner,
    State(app): State<Arc<App>>,
    Proto(mut config): Proto<ServerConfig>,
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
    // What runs a tunnel is a click of its own, and saving settings read before it must not undo it.
    let kept = Config::load(Path::new(&app.cfg.data_dir))?.0;
    config.tunnel = kept.tunnel;
    config.keep_address_private = kept.keep_address_private;
    let router = Direct::Router as i32;
    if config.direct == router || kept.direct == router {
        config.direct = kept.direct;
    }
    // A new backup folder is marked as the chosen one, and used at once.
    if config.backup_folder != kept.backup_folder {
        backup::choose(&app, config.backup_folder.clone())?;
    }
    let config = Config(config);
    config.save()?;
    Ok(Proto(config.0))
}

/// Lets people in by the way the owner clicked, or stops that.
async fn put_way(
    _: Owner,
    State(app): State<Arc<App>>,
    Proto(choice): Proto<WayChoice>,
) -> Answer<TunnelStatus> {
    Ok(Proto(helper::choose(&app, choice).await?))
}

async fn list_orgs(_: Owner, State(app): State<Arc<App>>) -> Answer<Orgs> {
    Ok(Proto(Orgs {
        orgs: orgs::admin_list(&app).await?,
    }))
}

async fn create_org(
    _: Owner,
    State(app): State<Arc<App>>,
    Proto(new): Proto<NewOrg>,
) -> Answer<CreatedOrg> {
    app.rate("admin-create", b"org", per_minute(30))?;
    let (org, row, invite) = orgs::admin_create(&app, new).await?;
    let owner_invite = created(&app, &org.slug, row, invite);
    Ok(Proto(CreatedOrg {
        org: Some(org),
        owner_invite: Some(owner_invite),
    }))
}

async fn get_org(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
) -> Answer<OrgSummary> {
    Ok(Proto(orgs::admin_get(&app, &slug).await?))
}

async fn patch_org(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
    Proto(patch): Proto<OrgPatch>,
) -> Answer<OrgSummary> {
    Ok(Proto(orgs::admin_patch(&app, &slug, patch).await?))
}

async fn delete_org(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
) -> Answer<Ack> {
    orgs::admin_delete(&app, &slug).await?;
    Ok(Proto(Ack {}))
}

/// Every value in effect, as the dashboard shows them.
fn in_effect(policy: &Policy) -> PolicyValues {
    let values = policy.effective();
    PolicyValues {
        settings: Policy { values }.to_wire(),
    }
}

async fn get_policy(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
) -> Answer<PolicyValues> {
    let policy = policy::of(&app, org_id(&app, &slug).await?).await?;
    Ok(Proto(in_effect(&policy)))
}

async fn put_policy(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
    Proto(changes): Proto<PolicyValues>,
) -> Answer<PolicyValues> {
    let org = org_id(&app, &slug).await?;
    let policy = policy::update(&app, org, "", move |policy| {
        policy.apply_wire(&changes.settings)?;
        Ok(changes
            .settings
            .into_iter()
            .map(|setting| setting.key)
            .collect())
    })
    .await?;
    Ok(Proto(in_effect(&policy)))
}

async fn list_members(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
) -> Answer<Members> {
    let members = members::admin_list(&app, org_id(&app, &slug).await?).await?;
    Ok(Proto(Members { members }))
}

async fn change_member(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath((slug, username)): UrlPath<(String, String)>,
    Proto(change): Proto<MemberChange>,
) -> Answer<MemberRow> {
    Ok(Proto(
        members::admin_change(&app, org_id(&app, &slug).await?, &username, change).await?,
    ))
}

async fn list_invites(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
) -> Answer<Invites> {
    let invites = invites::admin_list(&app, org_id(&app, &slug).await?).await?;
    Ok(Proto(Invites { invites }))
}

async fn create_invite(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
    Proto(new): Proto<NewInvite>,
) -> Answer<CreatedInvite> {
    app.rate("admin-create", b"invite", per_minute(60))?;
    let (row, invite) = invites::admin_create(&app, org_id(&app, &slug).await?, new).await?;
    Ok(Proto(created(&app, &slug, row, invite)))
}

async fn revoke_invite(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath((slug, id)): UrlPath<(String, String)>,
) -> Answer<Ack> {
    invites::admin_revoke(&app, org_id(&app, &slug).await?, &id).await?;
    Ok(Proto(Ack {}))
}

async fn list_channels(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
) -> Answer<Channels> {
    let channels = conversations::admin_list(&app, org_id(&app, &slug).await?).await?;
    Ok(Proto(Channels { channels }))
}

async fn create_channel(
    _: Owner,
    State(app): State<Arc<App>>,
    UrlPath(slug): UrlPath<String>,
    Proto(new): Proto<NewChannel>,
) -> Answer<ChannelRow> {
    Ok(Proto(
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
) -> Answer<AuditLog> {
    let entries = audit::list(&app, org_id(&app, &slug).await?, page.before, 100).await?;
    Ok(Proto(AuditLog { entries }))
}

async fn list_backups(_: Owner, State(app): State<Arc<App>>) -> Answer<Backups> {
    let backups = backup::list(&app).await?;
    Ok(Proto(Backups { backups }))
}

async fn backup_key(_: Owner, State(app): State<Arc<App>>) -> Answer<BackupKey> {
    let key = backup::key(Path::new(&app.cfg.data_dir))?;
    Ok(Proto(BackupKey { key: hex(&key) }))
}

async fn backup_kit(_: Owner, State(app): State<Arc<App>>) -> Answer<BackupKit> {
    Ok(Proto(BackupKit {
        text: backup::kit(&app)?,
    }))
}

async fn backup_kit_saved(_: Owner, State(app): State<Arc<App>>) -> Answer<Ack> {
    backup::kit_saved(&app).await?;
    Ok(Proto(Ack {}))
}

async fn create_backup(_: Owner, State(app): State<Arc<App>>) -> Answer<BackupRow> {
    Ok(Proto(backup::run(&app).await?))
}
