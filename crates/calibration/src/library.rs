//! The calibration library's frames: its summary and details, forgetting
//! frames, and the choices that mark frames valid or keep them out.

use crate::host::CalibrationHost;
use axum::extract::{Path, State};
use axum::Json;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_stack_preview::catalog::RouteCatalog;
use psf_stacking::ids::DatabaseId;
use std::sync::Arc;

/// Summarize PSF Guard's calibration library in this scheduler database.
/// Reading an untouched database does not create any sibling tables.
pub async fn get_calibration_library(
    ctx: RouteCatalog,
) -> Result<Json<ApiResponse<psf_stacking::calibration::CalibrationLibrarySummary>>, AppError> {
    let summary = ctx
        .catalog()
        .read(|conn| psf_stacking::calibration::library_summary(conn).map_err(AppError::db))
        .await?;
    Ok(Json(ApiResponse::success(summary)))
}

pub async fn get_calibration_library_details(
    ctx: RouteCatalog,
) -> Result<Json<ApiResponse<psf_stacking::calibration::CalibrationLibraryDetails>>, AppError> {
    let details = ctx
        .catalog()
        .read(|conn| psf_stacking::calibration::library_details(conn).map_err(AppError::db))
        .await?;
    // A frame outside the database's folders reads as missing; see
    // `ReadableRoots`.
    let roots = crate::browser::ReadableRoots::of(&ctx);
    let details = tokio::task::spawn_blocking(move || {
        let mut details = details;
        for frame in &mut details.frames {
            frame.source_exists = roots.holds(std::path::Path::new(&frame.source_path));
        }
        details
    })
    .await
    .map_err(|error| {
        AppError::InternalError(format!("calibration source check failed: {error}"))
    })?;
    Ok(Json(ApiResponse::success(details)))
}

pub async fn forget_calibration_frame<H: CalibrationHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Path((_db_id, frame_uuid)): Path<(DatabaseId, String)>,
) -> Result<Json<ApiResponse<psf_stacking::calibration::CalibrationMutationOutcome>>, AppError> {
    let (rigs, outcome) = ctx
        .catalog()
        .write(move |conn| {
            // Its rig, read before the row goes: its flat session is
            // measured again, from the flats left.
            let rigs = crate::flat_measure::rigs_of_frames(conn, std::slice::from_ref(&frame_uuid));
            let outcome =
                psf_stacking::calibration::forget_frame(conn, &frame_uuid).map_err(AppError::db)?;
            Ok::<_, AppError>((rigs, outcome))
        })
        .await?;
    // A forgotten frame may have been a peer the others were judged by.
    crate::quality::request(&state, &ctx.catalog().key());
    crate::flat_measure::queue(
        &state,
        &ctx.catalog().key(),
        psf_stacking::calibration::flat_groups::job::Scope::flats(rigs),
    );
    if outcome.frames_removed == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(ApiResponse::success(outcome)))
}

#[derive(Debug, serde::Deserialize)]
pub struct ForgetCalibrationFramesRequest {
    pub frame_uuids: Vec<String>,
}

/// DELETE /api/db/{db}/calibrations/frames — forget several catalog records
/// (a whole night of a kind) in one transaction. Files are never touched.
pub async fn forget_calibration_frames<H: CalibrationHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Json(request): Json<ForgetCalibrationFramesRequest>,
) -> Result<Json<ApiResponse<psf_stacking::calibration::CalibrationMutationOutcome>>, AppError> {
    if request.frame_uuids.is_empty() {
        return Err(AppError::BadRequest("no frames given".into()));
    }
    let (rigs, outcome) = ctx
        .catalog()
        .write(move |conn| {
            // Their rigs, read before the rows go: their flat sessions are
            // measured again, from the flats left.
            let rigs = crate::flat_measure::rigs_of_frames(conn, &request.frame_uuids);
            let outcome = psf_stacking::calibration::forget_frames(conn, &request.frame_uuids)
                .map_err(AppError::db)?;
            Ok::<_, AppError>((rigs, outcome))
        })
        .await?;
    // A forgotten frame may have been a peer the others were judged by.
    crate::quality::request(&state, &ctx.catalog().key());
    crate::flat_measure::queue(
        &state,
        &ctx.catalog().key(),
        psf_stacking::calibration::flat_groups::job::Scope::flats(rigs),
    );
    if outcome.frames_removed == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(ApiResponse::success(outcome)))
}

#[derive(Debug, serde::Deserialize)]
pub struct SetCalibrationValidityRequest {
    pub frame_uuids: Vec<String>,
    /// "forward", "backward", or "both" (which clears the mark).
    pub direction: String,
}

#[derive(Debug, serde::Serialize)]
pub struct SetCalibrationValidityResponse {
    pub updated: usize,
}

/// PUT /api/db/{db}/calibrations/frames/validity — mark frames as usable
/// only for lights after them, only before them, or both again.
pub async fn set_calibration_validity<H: CalibrationHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Json(request): Json<SetCalibrationValidityRequest>,
) -> Result<Json<ApiResponse<SetCalibrationValidityResponse>>, AppError> {
    let direction = match request.direction.as_str() {
        "both" => None,
        "forward" => Some(psf_stacking::calibration::ValidDirection::Forward),
        "backward" => Some(psf_stacking::calibration::ValidDirection::Backward),
        other => {
            return Err(AppError::BadRequest(format!(
                "direction must be both, forward, or backward, not {other:?}"
            )));
        }
    };
    if request.frame_uuids.is_empty() {
        return Err(AppError::BadRequest("no frames given".into()));
    }
    let updated = ctx
        .catalog()
        .write(move |conn| {
            psf_stacking::calibration::set_frames_validity(conn, &request.frame_uuids, direction)
                .map_err(|error| AppError::BadRequest(error.to_string()))
        })
        .await?;
    if updated == 0 {
        return Err(AppError::NotFound);
    }
    // What each project's lights get has changed.
    crate::health::request(&state, &ctx.catalog().key());
    Ok(Json(ApiResponse::success(SetCalibrationValidityResponse {
        updated,
    })))
}

#[derive(Debug, serde::Deserialize)]
pub struct SetCalibrationQualityOverrideRequest {
    pub frame_uuids: Vec<String>,
    /// "use" (whatever its grade), "exclude" (keep it out), or "clear".
    pub choice: String,
}

/// PUT /api/db/{db}/calibrations/frames/quality — use frames whatever their
/// grade, keep them out of masters and exports, or clear that choice. A
/// kept-out frame stays in the library, so a rescan does not bring it back.
pub async fn set_calibration_quality_override<H: CalibrationHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Json(request): Json<SetCalibrationQualityOverrideRequest>,
) -> Result<Json<ApiResponse<SetCalibrationValidityResponse>>, AppError> {
    let choice = quality_choice(&request.choice)?;
    if request.frame_uuids.is_empty() {
        return Err(AppError::BadRequest("no frames named".into()));
    }
    let updated = apply_quality_choice(&state, &ctx, request.frame_uuids, choice).await?;
    Ok(Json(ApiResponse::success(SetCalibrationValidityResponse {
        updated,
    })))
}

/// A frame choice as a request spells it: `use`, `exclude` or `clear`.
pub fn quality_choice(
    choice: &str,
) -> Result<Option<psf_stacking::calibration::QualityOverride>, AppError> {
    match choice {
        "clear" => Ok(None),
        "use" => Ok(Some(psf_stacking::calibration::QualityOverride::Use)),
        "exclude" => Ok(Some(psf_stacking::calibration::QualityOverride::Exclude)),
        other => Err(AppError::BadRequest(format!(
            "choice must be use, exclude, or clear, not {other:?}"
        ))),
    }
}

/// Record one choice for `frame_uuids`, then queue what it changes: each
/// project's calibration health, and the flat measurements of their rigs.
/// Returns how many frames were updated.
pub async fn apply_quality_choice<H: CalibrationHost>(
    state: &Arc<H>,
    ctx: &RouteCatalog,
    frame_uuids: Vec<String>,
    choice: Option<psf_stacking::calibration::QualityOverride>,
) -> Result<usize, AppError> {
    let (updated, rigs) = ctx
        .catalog()
        .write(move |conn| {
            let updated = psf_stacking::calibration::set_overrides(conn, &frame_uuids, choice)
                .map_err(|error| AppError::BadRequest(error.to_string()))?;
            Ok::<_, AppError>((
                updated,
                crate::flat_measure::rigs_of_frames(conn, &frame_uuids),
            ))
        })
        .await?;
    if updated == 0 {
        return Err(AppError::NotFound);
    }
    // What each project's lights get has changed.
    crate::health::request(state, &ctx.catalog().key());
    // A flat kept out or let back in changes its session's response.
    crate::flat_measure::queue(
        state,
        &ctx.catalog().key(),
        psf_stacking::calibration::flat_groups::job::Scope::flats(rigs),
    );
    Ok(updated)
}
