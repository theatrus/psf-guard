//! The route that serves a project's mosaic, with each panel's sky preview.
//! The panels themselves are `psf_guard_director::mosaic_scope`.

use super::extract::DbContext;
use axum::{extract::Path, Json};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_catalog::sky_coverage::previews_for;
use psf_guard_core::sky_preview::SkyPreview;
use psf_guard_director::mosaic_scope::*;
use psf_stacking::ids::DatabaseId;
use psf_stacking::ids::{ProjectId, StackTarget};
use std::collections::HashMap;

/// GET /api/db/{db}/projects/{project_id}/mosaic
pub async fn get_project_mosaic(
    ctx: DbContext,
    Path((_db_id, project_id)): Path<(DatabaseId, ProjectId)>,
) -> Result<Json<ApiResponse<ProjectMosaicResponse>>, AppError> {
    let mosaic = {
        let conn = ctx.db();
        let conn = conn.lock().map_err(AppError::db)?;
        project_mosaic(&conn, project_id)?
    };
    let Some(mut mosaic) = mosaic else {
        return Ok(Json(ApiResponse::success(ProjectMosaicResponse {
            mosaic: None,
        })));
    };
    let context = ctx.0.clone();
    let previews = tokio::task::spawn_blocking(move || previews_for(&context))
        .await
        .map_err(|error| AppError::InternalError(format!("mosaic preview task failed: {error}")))?;
    attach_previews(&mut mosaic, previews);
    Ok(Json(ApiResponse::success(ProjectMosaicResponse {
        mosaic: Some(mosaic),
    })))
}

fn attach_previews(mosaic: &mut ProjectMosaic, mut previews: HashMap<StackTarget, SkyPreview>) {
    for panel in &mut mosaic.panels {
        panel.preview = previews.remove(&StackTarget::from(panel.target_id));
    }
}
