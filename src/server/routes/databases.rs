//! The list of databases, sync between them, Target Scheduler sync and peers.

use crate::server::*;
use psf_guard_sync::peers;

/// Routes under `/api`.
pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/databases",
            get(handlers::list_databases).post(handlers::add_database_route),
        )
        // Static segment must be declared alongside the {db_id} capture; axum
        // prefers the literal match, so a database slugged "create" can still
        // be updated/deleted (only POST collides, and POST /databases/create
        // is exactly this route).
        .route("/databases/create", post(handlers::create_database_route))
        .route(
            "/databases/import-ts",
            post(psf_guard_sync::ts_sync_run::import_route),
        )
        .route("/ts-sync", get(psf_guard_sync::ts_sync_run::status_route))
        .route(
            "/ts-sync/{job_id}/stop",
            post(psf_guard_sync::ts_sync_run::stop_route),
        )
        .route(
            "/databases/{db_id}/sync",
            post(handlers::sync_database_route),
        )
        .route(
            "/databases/{db_id}/sync/preview",
            post(handlers::preview_sync_database_route),
        )
        .route(
            "/databases/{db_id}/sync/previews",
            get(handlers::list_sync_database_previews_route),
        )
        .route(
            "/databases/{db_id}/pairing-token",
            post(psf_guard_sync::pairing::issue_pairing_token_route),
        )
        .route(
            "/databases/{db_id}/clients/{client_uuid}",
            delete(psf_guard_sync::pairing::revoke_client_route),
        )
        .route(
            "/databases/{db_id}/sync/previews/{preview_id}/apply",
            post(handlers::apply_sync_database_preview_route),
        )
        .route(
            "/databases/{db_id}/sync/previews/{preview_id}/refresh",
            post(handlers::refresh_sync_database_preview_route),
        )
        .route(
            "/databases/{db_id}/sync/previews/{preview_id}",
            get(handlers::get_sync_database_preview_route)
                .delete(handlers::delete_sync_database_preview_route),
        )
        .route(
            "/databases/{db_id}",
            put(handlers::update_database_route).delete(handlers::remove_database_route),
        )
        .route("/peers", get(peers::list_peers).post(peers::add_peer))
        .route(
            "/peers/{peer_id}",
            put(peers::update_peer).delete(peers::remove_peer),
        )
        .route("/peers/{peer_id}/check", post(peers::check_peer))
        .route(
            "/databases/{db_id}/sync/remote",
            post(peers::sync_with_peer),
        )
}
