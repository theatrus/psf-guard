//! Handlers for clearing generated masters, a project's calibration report and calibrated copies.

use crate::api::*;
use crate::frame_files::find_fits_file;
use crate::organized::{OrganizedCatalog, RouteCatalog};
use axum::{
    extract::{Path, Query, State},
    Json,
};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::image_artifacts::resolve_image_meta;
use psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags;
use psf_stacking::models::GradingStatus;
use serde::Deserialize;
use std::sync::Arc;

pub async fn clear_calibration_masters<H: psf_guard_stack_preview::host::StackHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
) -> Result<Json<ApiResponse<psf_stacking::calibration::CalibrationMutationOutcome>>, AppError> {
    let _permit = state
        .stack_previews()
        .acquire_maintenance_permit()
        .await
        .map_err(AppError::Conflict)?;
    let master_root = psf_guard_core::storage::calibration_masters(&ctx.catalog().calibration_root);
    if master_root.exists() {
        tokio::fs::remove_dir_all(&master_root)
            .await
            .map_err(|error| {
                AppError::InternalError(format!(
                    "removing cached calibration masters at {}: {error}",
                    master_root.display()
                ))
            })?;
    }
    let conn = ctx.catalog().db();
    let conn = conn.lock().map_err(AppError::db)?;
    let outcome =
        psf_stacking::calibration::clear_generated_masters(&conn).map_err(AppError::db)?;
    Ok(Json(ApiResponse::success(outcome)))
}

/// `GET /api/db/{db_id}/projects/{project_id}/calibration-report` — how the
/// calibration library covers one project's lights: what matches, how old
/// it is, and whether each night has its own flats.
pub async fn get_project_calibration_report(
    ctx: RouteCatalog,
    Path((_db_id, project_id)): Path<(String, i32)>,
    Query(query): Query<CalibrationReportQuery>,
) -> Result<Json<ApiResponse<psf_stacking::calibration::ProjectCalibrationReport>>, AppError> {
    let directory_tree = crate::refresh::directory_tree(&*ctx)
        .map_err(|error| AppError::InternalError(format!("indexing image folders: {error}")))?;
    let database_path = ctx.catalog().database_path.clone();
    let report = tokio::task::spawn_blocking(move || {
        let conn = open_scheduler_connection_with_flags(
            &database_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|error| anyhow::anyhow!("opening {database_path}: {error}"))?;
        psf_stacking::calibration::project_calibration_report(
            &conn,
            psf_stacking::ids::ProjectId(project_id),
            &directory_tree,
            query.include_rejected,
            crate::routes::nights_view(query.nights.as_deref()),
        )
    })
    .await
    .map_err(|error| AppError::InternalError(format!("report task: {error}")))?
    .map_err(|error| AppError::InternalError(format!("calibration report: {error:#}")))?;
    Ok(Json(ApiResponse::success(report)))
}

/// Read the project's lights against the library on a blocking thread, from
/// a read-only connection, as the report does.
async fn project_calibration_gaps(
    ctx: &dyn OrganizedCatalog,
    project_id: psf_stacking::ids::ProjectId,
    nights: Option<psf_stacking::calibration::LightNightSplit>,
) -> Result<psf_stacking::calibration::ProjectCalibrationGaps, AppError> {
    let directory_tree = crate::refresh::directory_tree(ctx)
        .map_err(|error| AppError::InternalError(format!("indexing image folders: {error}")))?;
    let database_path = ctx.catalog().database_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = open_scheduler_connection_with_flags(
            &database_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|error| anyhow::anyhow!("opening {database_path}: {error}"))?;
        psf_stacking::calibration::project_calibration_gaps(
            &conn,
            project_id,
            &directory_tree,
            nights,
        )
    })
    .await
    .map_err(|error| AppError::InternalError(format!("calibration check task: {error}")))?
    .map_err(|error| AppError::InternalError(format!("calibration check: {error:#}")))
}

/// `GET /api/db/{db_id}/projects/{project_id}/calibration-report/rejects` —
/// every light, rejected ones aside, that a stack leaves out because the
/// library cannot calibrate it properly, with a digest naming the list.
pub async fn get_project_calibration_gaps(
    ctx: RouteCatalog,
    Path((_db_id, project_id)): Path<(String, i32)>,
    Query(query): Query<NightsQuery>,
) -> Result<Json<ApiResponse<psf_stacking::calibration::ProjectCalibrationGaps>>, AppError> {
    Ok(Json(ApiResponse::success(
        project_calibration_gaps(
            &*ctx,
            psf_stacking::ids::ProjectId(project_id),
            crate::routes::nights_view(query.nights.as_deref()),
        )
        .await?,
    )))
}

#[derive(Debug, Deserialize)]
pub struct RejectUncalibratedRequest {
    /// The digest of the list the person saw.
    pub digest: String,
}

/// `POST /api/db/{db_id}/projects/{project_id}/calibration-report/rejects` —
/// reject the lights that cannot be calibrated, so Target Scheduler shoots
/// them again. Refuses with 409 when the list is no longer the one shown.
pub async fn reject_uncalibrated_lights<H: crate::routes::images::GradingHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Path((_db_id, project_id)): Path<(String, i32)>,
    Json(request): Json<RejectUncalibratedRequest>,
) -> Result<Json<ApiResponse<BatchGradeResponse>>, AppError> {
    // The digest is the same whichever split names the nights.
    let gaps = project_calibration_gaps(&*ctx, psf_stacking::ids::ProjectId(project_id), None).await?;
    if gaps.digest != request.digest {
        return Err(AppError::Conflict(
            "The lights that cannot be calibrated changed since the check; check again".into(),
        ));
    }
    let updates = gaps
        .lights
        .into_iter()
        .map(|light| {
            (
                light.image_id,
                GradingStatus::Rejected,
                Some(format!("Cannot be calibrated: {}", light.reason)),
            )
        })
        .collect::<Vec<_>>();
    Ok(Json(ApiResponse::success(
        crate::routes::images::apply_grades(&state, &*ctx, &updates)?,
    )))
}

/// `GET /api/db/{db_id}/images/{image_id}/calibration` — why the light got
/// the masters it did: every frame the library holds for its camera, used,
/// matching but unused, or refused with the readings that disagree.
pub async fn get_image_calibration(
    ctx: RouteCatalog,
    Path((_db_id, image_id)): Path<(String, i32)>,
    Query(query): Query<NightsQuery>,
) -> Result<Json<ApiResponse<psf_stacking::calibration::CalibrationExplanation>>, AppError> {
    let (image, filename, target_name) = resolve_image_meta(ctx.catalog(), psf_stacking::ids::ImageId(image_id))?;
    let path = find_fits_file(&*ctx, &image, &target_name, &filename)?;
    // The light's night as the grid names it, so the panel's same-night
    // flats and nights apart count from the night the light was opened in.
    let light_night = {
        let conn = ctx.catalog().db();
        let conn = conn.lock().map_err(AppError::db)?;
        let nights = psf_guard_core::exposure_groups::cached_light_nights(
            ctx.stack_catalog().exposure_groups_cache(),
            &conn,
            crate::routes::nights_view(query.nights.as_deref()),
        )?;
        image
            .acquired_date
            .map(|at| nights.night_of(image.profile_id.as_deref(), at))
    };
    let database_path = ctx.catalog().database_path.clone();
    let explanation = tokio::task::spawn_blocking(move || {
        let conn = open_scheduler_connection_with_flags(
            &database_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|error| anyhow::anyhow!("opening {database_path}: {error}"))?;
        let light = psf_stacking::frame_headers::read_frame_meta(&path);
        psf_stacking::calibration::explain_calibration(&conn, &light)
    })
    .await
    .map_err(|error| AppError::InternalError(format!("calibration explanation task: {error}")))?
    .map_err(|error| AppError::InternalError(format!("explaining calibration: {error:#}")))?;
    let mut explanation = explanation;
    if light_night.is_some() {
        explanation.light.night = light_night;
    }
    Ok(Json(ApiResponse::success(explanation)))
}

#[derive(Debug, Deserialize)]
pub struct CalibrationReportQuery {
    /// Count rejected lights too; the report leaves them out by default.
    #[serde(default)]
    pub include_rejected: bool,
    /// The view's night split, `rig` or `catalog`, over the `light_nights`
    /// setting, so the report names the nights the view groups by.
    #[serde(default)]
    pub nights: Option<String>,
}

/// A view's night split from its link, over the `light_nights` setting.
#[derive(Debug, Default, Deserialize)]
pub struct NightsQuery {
    #[serde(default)]
    pub nights: Option<String>,
}
