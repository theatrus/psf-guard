//! Handlers for clearing generated masters, a project's calibration report and calibrated copies.

use super::*;

pub async fn clear_calibration_masters(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
) -> Result<Json<ApiResponse<psf_stacking::calibration::CalibrationMutationOutcome>>, AppError> {
    let _permit = state
        .jobs
        .stack_previews
        .acquire_maintenance_permit()
        .await
        .map_err(AppError::Conflict)?;
    let master_root = psf_guard_core::storage::calibration_masters(&ctx.calibration_root);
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
    let conn = ctx.db();
    let conn = conn.lock().map_err(AppError::db)?;
    let outcome =
        psf_stacking::calibration::clear_generated_masters(&conn).map_err(AppError::db)?;
    Ok(Json(ApiResponse::success(outcome)))
}

pub(super) fn nights_view(raw: Option<&str>) -> Option<psf_stacking::calibration::LightNightSplit> {
    raw.and_then(|text| {
        text.parse::<psf_stacking::calibration::LightNightSplit>()
            .ok()
    })
}

/// `GET /api/db/{db_id}/projects/{project_id}/calibration-report` — how the
/// calibration library covers one project's lights: what matches, how old
/// it is, and whether each night has its own flats.
pub async fn get_project_calibration_report(
    ctx: DbContext,
    Path((_db_id, project_id)): Path<(String, i32)>,
    Query(query): Query<CalibrationReportQuery>,
) -> Result<Json<ApiResponse<psf_stacking::calibration::ProjectCalibrationReport>>, AppError> {
    let directory_tree = psf_guard_catalog::refresh::directory_tree(&*ctx)
        .map_err(|error| AppError::InternalError(format!("indexing image folders: {error}")))?;
    let database_path = ctx.database_path.clone();
    let report = tokio::task::spawn_blocking(move || {
        let conn = open_scheduler_connection_with_flags(
            &database_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|error| anyhow::anyhow!("opening {database_path}: {error}"))?;
        psf_stacking::calibration::project_calibration_report(
            &conn,
            project_id,
            &directory_tree,
            query.include_rejected,
            nights_view(query.nights.as_deref()),
        )
    })
    .await
    .map_err(|error| AppError::InternalError(format!("report task: {error}")))?
    .map_err(|error| AppError::InternalError(format!("calibration report: {error:#}")))?;
    Ok(Json(ApiResponse::success(report)))
}

/// Read the project's lights against the library on a blocking thread, from
/// a read-only connection, as the report does.
pub(super) async fn project_calibration_gaps(
    ctx: &DbContext,
    project_id: i32,
    nights: Option<psf_stacking::calibration::LightNightSplit>,
) -> Result<psf_stacking::calibration::ProjectCalibrationGaps, AppError> {
    let directory_tree = psf_guard_catalog::refresh::directory_tree(&*ctx.0)
        .map_err(|error| AppError::InternalError(format!("indexing image folders: {error}")))?;
    let database_path = ctx.database_path.clone();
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
    ctx: DbContext,
    Path((_db_id, project_id)): Path<(String, i32)>,
    Query(query): Query<NightsQuery>,
) -> Result<Json<ApiResponse<psf_stacking::calibration::ProjectCalibrationGaps>>, AppError> {
    Ok(Json(ApiResponse::success(
        project_calibration_gaps(&ctx, project_id, nights_view(query.nights.as_deref())).await?,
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
pub async fn reject_uncalibrated_lights(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db_id, project_id)): Path<(String, i32)>,
    Json(request): Json<RejectUncalibratedRequest>,
) -> Result<Json<ApiResponse<BatchGradeResponse>>, AppError> {
    // The digest is the same whichever split names the nights.
    let gaps = project_calibration_gaps(&ctx, project_id, None).await?;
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
    Ok(Json(ApiResponse::success(apply_grades(
        &state, &ctx, &updates,
    )?)))
}

/// `GET /api/db/{db_id}/images/{image_id}/calibration` — why the light got
/// the masters it did: every frame the library holds for its camera, used,
/// matching but unused, or refused with the readings that disagree.
pub async fn get_image_calibration(
    ctx: DbContext,
    Path((_db_id, image_id)): Path<(String, i32)>,
    Query(query): Query<NightsQuery>,
) -> Result<Json<ApiResponse<psf_stacking::calibration::CalibrationExplanation>>, AppError> {
    let (image, filename, target_name) = resolve_image_meta(&ctx, image_id)?;
    let path = find_fits_file(&*ctx.0, &image, &target_name, &filename)?;
    // The light's night as the grid names it, so the panel's same-night
    // flats and nights apart count from the night the light was opened in.
    let light_night = {
        let conn = ctx.db();
        let conn = conn.lock().map_err(AppError::db)?;
        let nights = psf_guard_core::exposure_groups::cached_light_nights(
            &ctx.exposure_groups_cache,
            &conn,
            nights_view(query.nights.as_deref()),
        )?;
        image
            .acquired_date
            .map(|at| nights.night_of(image.profile_id.as_deref(), at))
    };
    let database_path = ctx.database_path.clone();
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

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "CalibratedCopies")]
pub struct CalibratedCopiesResponse {
    /// Pair calibrated and registered copies with their lights.
    pub pair: bool,
    /// Measure quality on calibrated copies instead of raw files.
    pub scan_calibrated: bool,
    pub counts: psf_guard_frames::frame_derivatives::PairingCounts,
}

#[derive(Debug, Deserialize)]
pub struct CalibratedCopiesRequest {
    #[serde(default)]
    pub pair: Option<bool>,
    #[serde(default)]
    pub scan_calibrated: Option<bool>,
}

/// `GET /api/db/{db}/calibrated-copies` — whether this database pairs
/// calibrated and registered copies with their lights, and how many it has.
pub async fn get_calibrated_copies(
    ctx: DbContext,
) -> Result<Json<ApiResponse<CalibratedCopiesResponse>>, AppError> {
    let path = ctx.database_path.clone();
    let counts = tokio::task::spawn_blocking(move || {
        let conn = psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )?;
        psf_guard_frames::frame_derivatives::pairing_counts(&conn)
    })
    .await
    .map_err(|error| AppError::InternalError(format!("counting pairings: {error}")))?
    .map_err(|error| AppError::InternalError(format!("counting pairings: {error:#}")))?;
    Ok(Json(ApiResponse::success(CalibratedCopiesResponse {
        pair: ctx.settings.pair_calibrated_copies.is_on(),
        scan_calibrated: ctx.settings.scan_calibrated_copies.is_on(),
        counts,
    })))
}

/// `PUT /api/db/{db}/calibrated-copies` — turn pairing, or quality
/// measured on calibrated copies, on or off. Database settings, so they sit
/// behind database management. A field left out keeps its value.
pub async fn update_calibrated_copies(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Json(request): Json<CalibratedCopiesRequest>,
) -> Result<Json<ApiResponse<CalibratedCopiesResponse>>, AppError> {
    let mut values = std::collections::BTreeMap::new();
    if let Some(value) = request.pair {
        values.insert("pair_calibrated_copies".into(), Some(value));
    }
    if let Some(value) = request.scan_calibrated {
        values.insert("scan_calibrated_copies".into(), Some(value));
    }
    crate::server::processing_settings::save(
        &state,
        crate::server::processing_settings::UpdateProcessing {
            database_id: Some(ctx.id.clone()),
            values,
        },
    )
    .await?;
    let current = state.get_database(&ctx.id).unwrap_or(ctx.0);
    get_calibrated_copies(DbContext(current)).await
}
