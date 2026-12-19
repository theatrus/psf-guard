//! Light frames: lists, previews, grades and analysis.

use crate::server::*;

/// Routes under `/api/db/{db_id}`.
pub(super) fn db_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/images", get(handlers::get_images))
        .route(
            "/images/upload",
            post(psf_guard_sync::remote_upload::upload_image).layer(DefaultBodyLimit::max(
                psf_guard_import::remote_upload_response::MAX_MULTIPART_BYTES,
            )),
        )
        .route(
            "/images/newest",
            get(psf_guard_catalog::routes::newest_lights::get_newest_lights),
        )
        .route("/images/{image_id}", get(handlers::get_image))
        .route(
            "/images/{image_id}/astrometry",
            get(handlers::get_image_astrometry).post(handlers::solve_image_astrometry),
        )
        .route(
            "/images/{image_id}/rig",
            get(psf_guard_calibration::settings::get_image_rig),
        )
        .route(
            "/images/{image_id}/satellites",
            get(handlers::get_image_satellites).post(handlers::predict_image_satellites),
        )
        .route(
            "/images/generation-status",
            post(psf_guard_catalog::routes::annotated::post_generation_status::<AppState>),
        )
        .route(
            "/images/{image_id}/preview",
            get(psf_guard_catalog::routes::image_files::get_image_preview::<AppState>),
        )
        .route(
            "/images/{image_id}/stars",
            get(psf_guard_catalog::routes::image_files::get_image_stars),
        )
        .route(
            "/images/{image_id}/window",
            get(psf_guard_catalog::routes::image_files::get_image_window),
        )
        .route(
            "/images/{image_id}/calibration",
            get(handlers::get_image_calibration),
        )
        .route(
            "/images/{image_id}/annotated",
            get(psf_guard_catalog::routes::annotated::get_annotated_image::<AppState>),
        )
        .route(
            "/images/{image_id}/psf",
            get(psf_guard_catalog::routes::annotated::get_psf_visualization),
        )
        .route(
            "/images/{image_id}/grade",
            put(handlers::update_image_grade),
        )
        .route("/images/grade", post(handlers::batch_update_image_grades))
        .route(
            "/analysis/sequence",
            get(psf_guard_catalog::routes::sequence::analyze_sequence),
        )
        .route(
            "/analysis/image/{image_id}",
            get(psf_guard_catalog::routes::sequence::get_image_quality),
        )
        .route(
            "/analysis/spatial-scan",
            post(handlers::start_spatial_scan).get(handlers::get_spatial_scan_progress),
        )
        .route(
            "/analysis/quality-scan",
            post(handlers::start_spatial_scan).get(handlers::get_spatial_scan_progress),
        )
        .route(
            "/analysis/quality-backfill",
            post(handlers::start_quality_backfill_route)
                .get(handlers::get_quality_backfill_progress),
        )
        .route(
            "/analysis/quality-backfill/new-frames",
            axum::routing::put(handlers::update_analyze_new_frames),
        )
}
