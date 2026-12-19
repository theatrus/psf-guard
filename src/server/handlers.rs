use crate::nina_metadata::filename_from_metadata;
pub use annotated::{
    get_annotated_image, get_psf_visualization, post_generation_status, GenStatusItem,
    GenerationStatusBatch, GenerationStatusRequest, PsfMultiOptions,
};
use anyhow::Context as _;
use axum::{
    extract::{Extension, Path, Query, State},
    http::{
        header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH},
        HeaderMap, HeaderValue, StatusCode,
    },
    response::{IntoResponse, Response},
    Json,
};
pub(crate) use export_routes::run_server_export;
pub use export_routes::{
    export_archive_route, export_local_route, get_server_export_progress,
    start_server_export_route, stop_server_export_route, CalibrationReportQuery, NightsQuery,
};
pub(crate) use image_files::find_fits_file_async;
use image_files::{
    canonical_image_roots, find_fits_file_cached_async, find_fits_file_cached_with_roots,
};
pub use image_files::{find_fits_file, get_image_preview, get_image_stars, get_image_window};
#[cfg(test)]
use image_files::{
    find_fits_file_cached, mapped_file_sha256, metadata_suffix_candidates,
    resolve_mapped_remote_image_with,
};
#[cfg(test)]
use image_routes::image_file_identity_cache_token;
pub(crate) use image_routes::{
    annotated_cache_key, artifact_cache_path, generating_response, preview_cache_key,
    rendered_artifact_mapping_revision, resolve_copy, resolve_image_meta, serve_cached_png,
    source_file_cache_token, with_copy, PreviewLook, ResolvedCopy,
};
use image_routes::{
    apply_grades, psf_multi_cache_key, resolve_copy_async, star_detection_cache_key,
    tracked_cache_matches_source, write_cache_atomic, PsfGridLook,
};
pub use image_routes::{batch_update_image_grades, get_image, get_images, update_image_grade};
use import_routes::{fill_missing_star_metadata, sanitize_file_stem, unique_db_file};
pub use import_routes::{
    get_autoimport_status, get_import_folders, get_import_progress, run_autoimport_now,
    start_import_route, stop_import_route, ImportFolder,
};
pub(crate) use import_routes::{
    run_import, spawn_import_job, spawn_import_job_with_trigger, spawn_quality_backfill,
};
pub use newest_lights::get_newest_lights;
pub use overview::{get_overall_stats, get_projects_overview, get_targets_overview};
#[cfg(test)]
use quality_scan_routes::quality_scan_source;
pub use quality_scan_routes::{get_spatial_scan_progress, start_spatial_scan};
pub(crate) use quality_scan_routes::{
    matching_pixel_analysis, merge_astrometry_metrics, merge_photometric_signals,
    merge_spatial_metrics, row_facts, scan_target, stored_entry_for, SolvedLight,
};
pub use sequence::{analyze_sequence, get_image_quality};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
pub use sync_routes::{
    apply_sync_database_preview_route, delete_sync_database_preview_route,
    get_sync_database_preview_route, list_sync_database_previews_route,
    preview_sync_database_route, refresh_sync_database_preview_route, sync_database_route,
};
pub(crate) use sync_routes::{execute_scheduler_sync_paths, SyncGuardMode};
use tokio::fs::File;
use tokio::io::AsyncReadExt;

use crate::db::Database;
use crate::models::{GradingStatus, OverallDesiredStats, ProjectDesiredStats};
use crate::scheduler_connection::open_scheduler_connection_with_flags;
use crate::scheduler_sync::*;
use crate::server::api::*;
use crate::server::database_context::{
    error_has_sqlite_failure, error_is_sqlite_contention, remote_image_file_identity,
    DatabaseContext,
};
use crate::server::extract::DbContext;
use crate::server::state::AppState;
use psf_guard_api::response::{ApiResponse, Updated};

// Helper function to format RA/Dec coordinates
fn format_coordinates(ra: Option<f64>, dec: Option<f64>) -> Option<String> {
    match (ra, dec) {
        (Some(ra_hours), Some(dec_deg)) => {
            // Target Scheduler stores RA in decimal hours and Dec in degrees.
            let ra_h = ra_hours.floor();
            let ra_m = ((ra_hours - ra_h) * 60.0).floor();
            let ra_s = ((ra_hours - ra_h) * 60.0 - ra_m) * 60.0;

            let dec_sign = if dec_deg >= 0.0 { "+" } else { "-" };
            let dec_abs = dec_deg.abs();
            let dec_d = dec_abs.floor();
            let dec_m = ((dec_abs - dec_d) * 60.0).floor();
            let dec_s = ((dec_abs - dec_d) * 60.0 - dec_m) * 60.0;

            Some(format!(
                "RA {:02.0}h {:02.0}m {:04.1}s, Dec {}{:02.0}° {:02.0}' {:04.1}\"",
                ra_h, ra_m, ra_s, dec_sign, dec_d, dec_m, dec_s
            ))
        }
        _ => None,
    }
}

mod annotated;
mod astrometry_routes;
mod cache_routes;
mod calibration_routes;
mod database_routes;
mod project_routes;
mod quality_backfill_routes;

pub use astrometry_routes::*;
pub use cache_routes::*;
pub use calibration_routes::*;
pub use database_routes::*;
pub use project_routes::*;
use psf_guard_api::error::AppError;
pub use quality_backfill_routes::*;

#[cfg(test)]
mod coordinate_format_tests;
mod export_routes;
mod image_files;
mod image_routes;
mod import_routes;
pub(in crate::server) mod newest_lights;
mod overview;
mod quality_scan_routes;
mod sequence;
mod sync_routes;

pub async fn get_server_info(
    State(state): State<Arc<AppState>>,
    access: Option<Extension<psf_guard_api::access::RequestAccess>>,
) -> Result<Json<ApiResponse<ServerInfo>>, AppError> {
    let manages = psf_guard_api::access::RequestAccess::manages(
        access.as_ref().map(|Extension(access)| access),
        state.access.database_management_allowed(),
    );
    let info = ServerInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        cache_directory: state.storage_roots.cache.display().to_string(),
        allow_database_management: manages,
        banner: state.access.site_banner(),
    };

    Ok(Json(ApiResponse::success(info)))
}

pub async fn get_update_notice(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResponse<crate::server::update_notice::UpdateNoticeStatus>>, AppError> {
    state.update_notices.refresh_in_background_if_stale();
    Ok(Json(ApiResponse::success(state.update_notices.snapshot())))
}

#[cfg(test)]
mod remote_image_layout_settings_tests;

#[cfg(test)]
mod preview_cache_key_tests;

#[cfg(test)]
mod file_resolution_tests;
