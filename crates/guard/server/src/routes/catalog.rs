//! A catalog's caches, paused jobs, GUIDs, duplicate rows and file organization.

use crate::*;

/// Routes under `/api/db/{db_id}`.
pub(super) fn db_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/refresh-cache",
            put(psf_guard_catalog::routes::cache::refresh_file_cache),
        )
        .route(
            "/cache-progress",
            get(psf_guard_catalog::routes::cache::get_cache_refresh_progress),
        )
        .route(
            "/refresh-directory-cache",
            put(psf_guard_catalog::routes::cache::refresh_directory_tree_cache),
        )
        .route(
            "/organization/preview",
            post(psf_guard_catalog::organization::preview),
        )
        .route(
            "/organization/apply",
            post(psf_guard_catalog::organization::apply::<AppState>),
        )
        .route(
            "/organization/destinations",
            get(psf_guard_catalog::organization::destinations),
        )
        .route(
            "/plugin-history",
            get(psf_guard_sync::sync_sequence::history::<AppState>),
        )
        .route("/jobs/paused", get(databases::catalog_jobs::get_paused))
        .route(
            "/jobs/{job}/pause",
            post(databases::catalog_jobs::post_pause),
        )
        .route(
            "/jobs/{job}/resume",
            post(databases::catalog_jobs::post_resume),
        )
        .route(
            "/guids",
            get(psf_guard_catalog::routes::projects::missing_guids_route),
        )
        .route(
            "/guids/fill",
            post(psf_guard_catalog::routes::projects::fill_guids_route),
        )
        .route(
            "/renamed-lights",
            get(psf_guard_catalog::routes::renamed_lights::report::<AppState>),
        )
        .route(
            "/renamed-lights/merge",
            post(psf_guard_catalog::routes::renamed_lights::merge::<AppState>),
        )
        .route(
            "/imported-copies",
            get(psf_guard_catalog::routes::imported_copies::report::<AppState>),
        )
        .route(
            "/imported-copies/merge",
            post(psf_guard_catalog::routes::imported_copies::merge::<AppState>),
        )
}
