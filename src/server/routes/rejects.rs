//! Removing rejected frames and restoring removed ones.

use crate::server::*;

/// Routes under `/api/db/{db_id}`.
pub(super) fn db_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/rejects/removal",
            get(psf_guard_catalog::reject_removal::get_status::<AppState>),
        )
        .route(
            "/rejects/removal/stop",
            post(psf_guard_catalog::reject_removal::stop_removal::<AppState>),
        )
        .route(
            "/rejects/removal/preview",
            post(psf_guard_catalog::reject_removal::preview::<AppState>),
        )
        .route(
            "/rejects/removal/apply",
            post(psf_guard_catalog::reject_removal::apply::<AppState>),
        )
        .route(
            "/rejects/removed",
            get(psf_guard_catalog::reject_removal::removed),
        )
        .route(
            "/rejects/removed/restore",
            post(psf_guard_catalog::reject_removal::restore::<AppState>),
        )
        .route(
            "/rejects/trash/empty",
            post(psf_guard_catalog::reject_removal::empty_trash::<AppState>),
        )
        .route(
            "/rejects/removed/purge",
            post(psf_guard_catalog::reject_removal::purge),
        )
}
