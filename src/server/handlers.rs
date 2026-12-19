use crate::server::registry_edits::*;
use axum::{
    extract::{Extension, Path, Query, State},
    Json,
};
pub use export_routes::{
    export_archive_route, export_local_route, get_server_export_progress,
    start_server_export_route, stop_server_export_route, CalibrationReportQuery, NightsQuery,
};
pub use import_routes::{
    get_autoimport_status, get_import_folders, get_import_progress, run_autoimport_now,
    start_import_route, stop_import_route, ImportFolder,
};
use import_routes::{sanitize_file_stem, unique_db_file};
use psf_guard_catalog::frame_files::*;
use psf_guard_catalog::import_run::*;
use psf_guard_core::image_artifacts::*;
use psf_guard_quality::quality_merge::*;
use psf_guard_stack_preview::catalog::resolve_astrometry_input;
use psf_guard_sync::scheduler_sync_run::*;
pub use quality_scan_routes::{get_spatial_scan_progress, start_spatial_scan};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
pub use sync_routes::{
    apply_sync_database_preview_route, delete_sync_database_preview_route,
    get_sync_database_preview_route, list_sync_database_previews_route,
    preview_sync_database_route, refresh_sync_database_preview_route, sync_database_route,
};

use crate::server::api::*;
use crate::server::database_context::DatabaseContext;
use crate::server::extract::DbContext;
use crate::server::state::AppState;
use psf_guard_api::response::ApiResponse;
use psf_guard_catalog::api::*;
use psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags;
use psf_guard_sync::scheduler_sync::*;
use psf_stacking::db::Database;
use psf_stacking::models::GradingStatus;

mod astrometry_routes;
mod calibration_routes;
mod database_routes;
mod quality_backfill_routes;

pub use astrometry_routes::*;
pub use calibration_routes::*;
pub use database_routes::*;
use psf_guard_api::error::AppError;
pub use quality_backfill_routes::*;

pub mod alert_routes;
mod export_routes;
mod import_routes;
mod quality_scan_routes;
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
mod file_resolution_tests;
