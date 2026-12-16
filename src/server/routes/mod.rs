//! The API's routes, one file for each part of the API.
//!
//! A file's `routes` are served under `/api`, and its `db_routes` under
//! `/api/db/{db_id}`. [`super::api_router`] adds the routers that other
//! modules build and the layers that apply to every route.

use std::sync::Arc;

use axum::Router;

use crate::server::state::AppState;

mod astrometry;
mod auth;
mod calibrations;
mod catalog;
mod databases;
mod images;
mod projects;
mod rejects;
mod remote_sync;
mod settings;
mod stack_previews;
mod status;
mod studio;
mod transfer;

/// Every route in this folder that is served under `/api`.
pub(super) fn server_routes() -> Router<Arc<AppState>> {
    Router::new()
        .merge(auth::routes())
        .merge(status::routes())
        .merge(settings::routes())
        .merge(databases::routes())
        .merge(remote_sync::routes())
        .merge(astrometry::routes())
        .merge(stack_previews::routes())
        .merge(transfer::routes())
}

/// Every route in this folder that is served under `/api/db/{db_id}`.
pub(super) fn database_routes() -> Router<Arc<AppState>> {
    Router::new()
        .merge(catalog::db_routes())
        .merge(projects::db_routes())
        .merge(images::db_routes())
        .merge(rejects::db_routes())
        .merge(calibrations::db_routes())
        .merge(stack_previews::db_routes())
        .merge(studio::db_routes())
        .merge(transfer::db_routes())
}
