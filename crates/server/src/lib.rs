//! See `description` in Cargo.toml.

pub mod account;
pub mod admin;
pub mod app;
pub mod approvals;
pub mod audit;
pub mod backup;
pub mod bandwidth;
pub mod calls;
pub mod config;
pub mod conversations;
pub mod db;
pub mod delivery;
pub mod devices;
pub mod directory;
pub mod disk;
pub mod error;
pub mod files;
pub mod health;
pub mod helper;
pub mod history;
pub mod invites;
pub mod jobs;
pub mod keys;
pub mod limits;
pub mod linking;
pub mod logs;
pub mod mailbox;
pub mod members;
pub mod orgs;
pub mod policy;
pub mod portmap;
mod quic;
pub mod reach;
pub mod recovery;
pub mod reports;
pub mod roles;
pub mod session;
pub mod socket;
pub mod stats;
pub mod tickets;
pub mod tls;
pub mod turn;

use std::sync::Arc;

use axum::http::HeaderValue;
use axum::http::header::CACHE_CONTROL;
use axum::middleware::map_response;
use axum::response::Response;

pub use app::{App, Outbound, Registry};
pub use db::Db;
pub use error::Error;
pub use session::Session;

/// What a request handler answers.
pub type Reply = Result<oniontato_protocol::server_frame::Body, Error>;

/// Everything the server answers. Serve it with `into_make_service_with_connect_info::<SocketAddr>()`.
pub fn router(app: Arc<App>) -> axum::Router {
    socket::routes()
        .merge(files::routes())
        .merge(admin::routes(&app))
        .merge(reach::routes())
        // A proxy or tunnel in front must not keep an answer for whoever asks next.
        .layer(map_response(no_store))
        .with_state(app)
}

async fn no_store(mut response: Response) -> Response {
    let value = HeaderValue::from_static("no-store");
    response.headers_mut().insert(CACHE_CONTROL, value);
    response
}
