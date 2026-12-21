//! The `/sync/v1` API that another PSF Guard server or the N.I.N.A. plugin calls.

use crate::*;
use psf_guard_sync::remote_sync;

/// Routes under `/api`.
pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/sync/v1/capabilities", get(remote_sync::capabilities))
        .route(
            "/sync/v1/flat-history/snapshot",
            post(psf_guard_sync::flat_history::snapshot).layer(DefaultBodyLimit::max(
                psf_guard_core::flat_history::MAX_BODY_BYTES,
            )),
        )
        .route(
            "/sync/v1/flat-history/pending",
            post(psf_guard_sync::flat_history::pending).layer(DefaultBodyLimit::max(
                psf_guard_core::flat_history::MAX_BODY_BYTES,
            )),
        )
        .route(
            "/sync/v1/flat-history/acknowledge",
            post(psf_guard_sync::flat_history::acknowledge).layer(DefaultBodyLimit::max(
                psf_guard_core::flat_history::MAX_BODY_BYTES,
            )),
        )
        .route("/sync/v1/pair", post(psf_guard_sync::pairing::pair_route))
        .route(
            "/sync/v1/star-detection/profile",
            post(psf_guard_settings::star_detection::plugin_profile::<AppState>).layer(
                DefaultBodyLimit::max(
                    psf_guard_quality::star_detection::plugin_snapshot::MAX_PLUGIN_BODY_BYTES,
                ),
            ),
        )
        .route(
            "/sync/v1/previews",
            post(remote_sync::create_preview)
                .layer(DefaultBodyLimit::max(remote_sync::MAX_SYNC_BODY_BYTES)),
        )
        .route(
            "/sync/v1/previews/{preview_id}",
            get(remote_sync::get_preview),
        )
        .route(
            "/sync/v1/previews/{preview_id}/apply",
            post(remote_sync::apply_preview),
        )
        .route(
            "/sync/v1/previews/{preview_id}/refresh",
            post(remote_sync::refresh_preview),
        )
        .route("/sync/v1/exports", post(remote_sync::create_export))
        .route(
            "/sync/v1/sequence-status",
            post(psf_guard_sync::sync_sequence::report::<AppState>),
        )
        .route("/sync/v1/exports/{export_id}", get(remote_sync::get_export))
        .route("/sync/v1/jobs/{job_id}", get(remote_sync::get_preview_job))
}
