//! Imports, exports, AstroBin exports and stacking runs in another program.

use crate::*;
use psf_guard_catalog::routes::astrobin;

/// Routes under `/api`.
pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/wbpp/activity",
            get(psf_guard_stack_preview::wbpp_run::get_wbpp_activity),
        )
        .route(
            "/wbpp/queue/{queue_id}/move",
            post(psf_guard_stack_preview::wbpp_run::move_queued_wbpp_run),
        )
}

/// Routes under `/api/db/{db_id}`.
pub(super) fn db_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/import",
            post(handlers::start_import_route).get(handlers::get_import_progress),
        )
        .route("/import/stop", post(handlers::stop_import_route))
        .route(
            "/calibrated-copies",
            get(handlers::get_calibrated_copies).put(handlers::update_calibrated_copies),
        )
        .route("/autoimport", get(handlers::get_autoimport_status))
        .route("/autoimport/run", post(handlers::run_autoimport_now))
        .route("/import/folders", get(handlers::get_import_folders))
        .route("/export", get(handlers::export_archive_route))
        .route(
            "/astrobin-export",
            get(astrobin::get_astrobin_export::<AppState>),
        )
        .route(
            "/astrobin-export.csv",
            get(astrobin::get_astrobin_csv::<AppState>),
        )
        .route(
            "/astrobin/filters",
            get(astrobin::get_astrobin_filters).put(astrobin::update_astrobin_filters),
        )
        .route(
            "/wbpp/runs",
            post(psf_guard_stack_preview::wbpp_run::start_wbpp_run),
        )
        .route(
            "/wbpp/runs/current",
            get(psf_guard_stack_preview::wbpp_run::get_wbpp_run)
                .delete(psf_guard_stack_preview::wbpp_run::cancel_wbpp_run),
        )
        .route(
            "/wbpp/runs/current/publish",
            post(psf_guard_stack_preview::wbpp_run::publish_wbpp_run),
        )
        .route(
            "/wbpp/runs/current/dismiss",
            post(psf_guard_stack_preview::wbpp_run::dismiss_wbpp_run),
        )
        .route(
            "/wbpp/runs/queue/{queue_id}",
            delete(psf_guard_stack_preview::wbpp_run::remove_queued_wbpp_run),
        )
        .route(
            "/wbpp/runs/current/files/{*path}",
            get(psf_guard_stack_preview::wbpp_run::get_wbpp_run_file),
        )
        .route("/export/local", post(handlers::export_local_route))
        .route(
            "/export/server",
            post(handlers::start_server_export_route).get(handlers::get_server_export_progress),
        )
        .route(
            "/export/server/stop",
            post(handlers::stop_server_export_route),
        )
}
