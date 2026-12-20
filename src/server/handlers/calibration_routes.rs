//! Calibrated-copy pairing and scanning, database settings.

use super::*;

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
