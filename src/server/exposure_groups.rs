//! Routes for a project's processing settings, and tests of the exposure
//! groups in `psf_guard_core::exposure_groups`.

use axum::{extract::Path, Json};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_stacking::ids::ProjectId;

use super::extract::DbContext;
use psf_guard_core::exposure_groups::{load_settings, save_settings, ProjectProcessingSettings};
use psf_stacking::ids::DatabaseId;

pub async fn get_project_settings(
    ctx: DbContext,
    Path((_db, project_id)): Path<(DatabaseId, ProjectId)>,
) -> Result<Json<ApiResponse<ProjectProcessingSettings>>, AppError> {
    let conn = ctx.db();
    let conn = conn.lock().map_err(AppError::db)?;
    Ok(Json(ApiResponse::success(load_settings(
        &conn, project_id,
    )?)))
}

pub async fn update_project_settings(
    ctx: DbContext,
    Path((_db, project_id)): Path<(DatabaseId, ProjectId)>,
    Json(settings): Json<ProjectProcessingSettings>,
) -> Result<Json<ApiResponse<ProjectProcessingSettings>>, AppError> {
    let conn = ctx.db();
    let mut conn = conn.lock().map_err(AppError::db)?;
    // A body that names only the grouping keeps the remembered folder.
    let mut settings = settings;
    if settings.process_folder.is_none() {
        settings.process_folder = load_settings(&conn, project_id)?.process_folder;
    }
    save_settings(&mut conn, project_id, settings.clone())?;
    Ok(Json(ApiResponse::success(settings)))
}
