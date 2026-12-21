//! Imports, exports, AstroBin exports and stacking runs in another program.

use crate::*;
use psf_guard_catalog::routes::{export, import};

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
            post(import::start_import_route::<AppState>).get(import::get_import_progress),
        )
        .route("/import/stop", post(import::stop_import_route::<AppState>))
        .route(
            "/calibrated-copies",
            get(handlers::get_calibrated_copies).put(handlers::update_calibrated_copies),
        )
        .route(
            "/autoimport",
            get(import::get_autoimport_status::<AppState>),
        )
        .route(
            "/autoimport/run",
            post(import::run_autoimport_now::<AppState>),
        )
        .route("/import/folders", get(import::get_import_folders))
        .route("/export", get(export::export_archive_route))
        .route(
            "/astrobin-export",
            get(astrobin_export::get_astrobin_export),
        )
        .route(
            "/astrobin-export.csv",
            get(astrobin_export::get_astrobin_csv),
        )
        .route(
            "/astrobin/filters",
            get(astrobin_export::get_astrobin_filters)
                .put(astrobin_export::update_astrobin_filters),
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
        .route(
            "/export/local",
            post(export::export_local_route::<AppState>),
        )
        .route(
            "/export/server",
            post(export::start_server_export_route::<AppState>)
                .get(export::get_server_export_progress),
        )
        .route(
            "/export/server/stop",
            post(export::stop_server_export_route::<AppState>),
        )
}
