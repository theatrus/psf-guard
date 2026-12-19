//! Handlers for the calibration library, a project's calibration report and calibrated copies.

use super::*;

/// Summarize PSF Guard's calibration library in this scheduler database.
/// Reading an untouched database does not create any sibling tables.
pub async fn get_calibration_library(
    ctx: DbContext,
) -> Result<Json<ApiResponse<psf_stacking::calibration::CalibrationLibrarySummary>>, AppError> {
    let conn = ctx.db();
    let conn = conn.lock().map_err(AppError::db)?;
    let summary = psf_stacking::calibration::library_summary(&conn).map_err(AppError::db)?;
    Ok(Json(ApiResponse::success(summary)))
}

pub async fn get_calibration_library_details(
    ctx: DbContext,
) -> Result<Json<ApiResponse<psf_stacking::calibration::CalibrationLibraryDetails>>, AppError> {
    let details = {
        let conn = ctx.db();
        let conn = conn.lock().map_err(AppError::db)?;
        psf_stacking::calibration::library_details(&conn).map_err(AppError::db)?
    };
    // A frame outside the database's folders reads as missing; see
    // `ReadableRoots`.
    let roots = crate::server::calibration_browser::ReadableRoots::of(&ctx);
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

pub async fn forget_calibration_frame(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db_id, frame_uuid)): Path<(String, String)>,
) -> Result<Json<ApiResponse<psf_stacking::calibration::CalibrationMutationOutcome>>, AppError> {
    let conn = ctx.db();
    let mut conn = conn.lock().map_err(AppError::db)?;
    // Its rig, read before the row goes: its flat session is measured
    // again, from the flats left.
    let rigs = psf_guard_calibration::flat_measure::rigs_of_frames(
        &conn,
        std::slice::from_ref(&frame_uuid),
    );
    let outcome =
        psf_stacking::calibration::forget_frame(&mut conn, &frame_uuid).map_err(AppError::db)?;
    // A forgotten frame may have been a peer the others were judged by.
    psf_guard_calibration::quality::request(&state, &ctx.key());
    psf_guard_calibration::flat_measure::queue(
        &state,
        &ctx.key(),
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
pub async fn forget_calibration_frames(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Json(request): Json<ForgetCalibrationFramesRequest>,
) -> Result<Json<ApiResponse<psf_stacking::calibration::CalibrationMutationOutcome>>, AppError> {
    if request.frame_uuids.is_empty() {
        return Err(AppError::BadRequest("no frames given".into()));
    }
    let conn = ctx.db();
    let mut conn = conn.lock().map_err(AppError::db)?;
    // Their rigs, read before the rows go: their flat sessions are
    // measured again, from the flats left.
    let rigs = psf_guard_calibration::flat_measure::rigs_of_frames(&conn, &request.frame_uuids);
    let outcome = psf_stacking::calibration::forget_frames(&mut conn, &request.frame_uuids)
        .map_err(AppError::db)?;
    // A forgotten frame may have been a peer the others were judged by.
    psf_guard_calibration::quality::request(&state, &ctx.key());
    psf_guard_calibration::flat_measure::queue(
        &state,
        &ctx.key(),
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
pub async fn set_calibration_validity(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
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
    let conn = ctx.db();
    let conn = conn.lock().map_err(AppError::db)?;
    let updated =
        psf_stacking::calibration::set_frames_validity(&conn, &request.frame_uuids, direction)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
    if updated == 0 {
        return Err(AppError::NotFound);
    }
    // What each project's lights get has changed.
    psf_guard_calibration::health::request(&state, &ctx.key());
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
pub async fn set_calibration_quality_override(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Json(request): Json<SetCalibrationQualityOverrideRequest>,
) -> Result<Json<ApiResponse<SetCalibrationValidityResponse>>, AppError> {
    let choice = quality_choice(&request.choice)?;
    if request.frame_uuids.is_empty() {
        return Err(AppError::BadRequest("no frames named".into()));
    }
    let updated = apply_quality_choice(&state, &ctx, &request.frame_uuids, choice)?;
    Ok(Json(ApiResponse::success(SetCalibrationValidityResponse {
        updated,
    })))
}

/// A frame choice as a request spells it: `use`, `exclude` or `clear`.
pub(crate) fn quality_choice(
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
pub(crate) fn apply_quality_choice(
    state: &Arc<AppState>,
    ctx: &DbContext,
    frame_uuids: &[String],
    choice: Option<psf_stacking::calibration::QualityOverride>,
) -> Result<usize, AppError> {
    let conn = ctx.db();
    let conn = conn.lock().map_err(AppError::db)?;
    let updated = psf_stacking::calibration::set_overrides(&conn, frame_uuids, choice)
        .map_err(|error| AppError::BadRequest(error.to_string()))?;
    if updated == 0 {
        return Err(AppError::NotFound);
    }
    // What each project's lights get has changed.
    psf_guard_calibration::health::request(state, &ctx.key());
    // A flat kept out or let back in changes its session's response.
    psf_guard_calibration::flat_measure::queue(
        state,
        &ctx.key(),
        psf_stacking::calibration::flat_groups::job::Scope::flats(
            psf_guard_calibration::flat_measure::rigs_of_frames(&conn, frame_uuids),
        ),
    );
    Ok(updated)
}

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
    let directory_tree = ctx
        .get_directory_tree()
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
    let directory_tree = ctx
        .get_directory_tree()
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
    let path = find_fits_file(&ctx, &image, &target_name, &filename)?;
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
