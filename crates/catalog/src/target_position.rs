//! Fix a target's stored position from where its frames' pixel solves place
//! it.
//!
//! A target can be stored somewhere its frames never pointed. Folder imports
//! used to take the position the mount reported, and a mount centered by
//! offset rather than synced can report a position a degree or more from the
//! sky. Astrometry grading then marks every frame as off target. The repair
//! moves the target row to the center its solved frames agree on, in place,
//! so the frames, grades and exposure plans stay on it.
//!
//! Only fresh pixel-derived solves count. A FITS header or embedded WCS does
//! not prove where the pixels are.

use axum::extract::Path as AxumPath;
use axum::Json;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_quality::astrometry::AstrometryEvidenceCache;
use psf_guard_quality::quality_merge::matching_pixel_analysis;
use psf_guard_stack_preview::catalog::{RouteCatalog, StackCatalog};
use psf_stacking::db::Database;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The reject reason sequence analysis gives a frame whose solve places the
/// target outside it. A frame rejected with it returns to Pending when the
/// target moves to where that frame points; no other grade changes.
pub const OFF_TARGET_REASON_PREFIX: &str = "[Auto] Astrometry: Off target";

/// Solves within this share of the field's short side of the frames' median
/// center agree on where the target is.
const AGREEMENT_RADIUS_FIELDS: f64 = 0.25;
/// The share of solved frames that must agree before the repair is offered.
/// Fewer means a mosaic under one target, a drift or a meridian problem,
/// where no one center is right.
const AGREEING_SHARE: f64 = 0.8;
/// A target this close to the agreed center, as a share of the field's short
/// side, is already where its frames point.
const SMALLEST_MOVE_FIELDS: f64 = 0.1;
/// How far the agreed center may differ from the one the preview showed
/// before a move is refused as out of date.
const PREVIEW_TOLERANCE_ARCSEC: f64 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct SkyPosition {
    pub ra_deg: f64,
    pub dec_deg: f64,
}

/// One frame's pixel solve: its center and the length of its field's short
/// side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameSolve {
    pub image_id: psf_stacking::ids::ImageId,
    pub center: SkyPosition,
    pub short_side_arcsec: f64,
}

/// Where most of a target's solved frames point.
#[derive(Debug, Clone, PartialEq)]
pub struct Agreement {
    pub center: SkyPosition,
    /// The solved frames within the agreement radius of the median center.
    pub agreeing: Vec<psf_stacking::ids::ImageId>,
    /// The farthest agreeing frame's distance from the center.
    pub spread_arcsec: f64,
    /// The median short side of the solved frames' fields.
    pub short_side_arcsec: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "TargetPositionStatus")]
#[serde(rename_all = "snake_case")]
pub enum RepairStatus {
    /// The frames agree on a center away from the stored target.
    Ready,
    /// No frame of the target has a current pixel solve.
    NoSolves,
    /// The solved frames point at places too far apart to name one center.
    FramesDisagree,
    /// The target is already within a tenth of a field of the agreed center.
    AlreadyThere,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct TargetPositionPreview {
    pub target_id: psf_stacking::ids::TargetId,
    pub target_name: String,
    pub status: RepairStatus,
    /// The target's stored position in ICRS degrees. None when the row has
    /// no usable coordinates.
    pub stored: Option<SkyPosition>,
    /// Lights of the target.
    pub frames: usize,
    /// Lights with a current pixel solve.
    pub solved: usize,
    /// Solved lights that agree on the measured center.
    pub agreeing: usize,
    /// The center the agreeing solves point at.
    pub measured: Option<SkyPosition>,
    pub spread_arcsec: Option<f64>,
    pub short_side_arcsec: Option<f64>,
    /// How far the target would move.
    pub move_arcsec: Option<f64>,
    /// Agreeing frames rejected as off target, which return to Pending on a
    /// move.
    pub off_target_rejects: usize,
    /// Frames rejected as off target that point elsewhere or have no current
    /// solve. They keep their grade.
    pub off_target_kept: usize,
    /// The frames counted in `off_target_rejects`.
    #[serde(skip)]
    pub returning: Vec<psf_stacking::ids::ImageId>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct MoveRequest {
    /// The stored position the preview showed.
    pub from: Option<SkyPosition>,
    /// The measured position the preview showed.
    pub to: SkyPosition,
}

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "TargetPositionOutcome")]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum MoveOutcome {
    Moved {
        preview: TargetPositionPreview,
        /// Frames whose off-target reject returned to Pending.
        returned_to_pending: usize,
    },
    /// The target or its frames changed since the preview; the current
    /// preview is returned to review again.
    Changed { preview: TargetPositionPreview },
}

/// Great-circle distance in arcseconds.
pub fn separation_arcsec(a: SkyPosition, b: SkyPosition) -> f64 {
    let (ra1, dec1, ra2, dec2) = (
        a.ra_deg.to_radians(),
        a.dec_deg.to_radians(),
        b.ra_deg.to_radians(),
        b.dec_deg.to_radians(),
    );
    let half_dec = ((dec2 - dec1) / 2.0).sin();
    let half_ra = ((ra2 - ra1) / 2.0).sin();
    let h = half_dec * half_dec + dec1.cos() * dec2.cos() * half_ra * half_ra;
    2.0 * h.sqrt().min(1.0).asin().to_degrees() * 3600.0
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    values.retain(|value| value.is_finite());
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    Some(if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    })
}

/// The mean direction of the positions, which is right across RA 0h and
/// near the poles where averaging RA is not.
fn mean_direction(positions: &[SkyPosition]) -> Option<SkyPosition> {
    let (mut x, mut y, mut z) = (0.0, 0.0, 0.0);
    for position in positions {
        let (ra, dec) = (position.ra_deg.to_radians(), position.dec_deg.to_radians());
        x += dec.cos() * ra.cos();
        y += dec.cos() * ra.sin();
        z += dec.sin();
    }
    let horizontal = x.hypot(y);
    if positions.is_empty() || (horizontal == 0.0 && z == 0.0) {
        return None;
    }
    Some(SkyPosition {
        ra_deg: y.atan2(x).to_degrees().rem_euclid(360.0),
        dec_deg: z.atan2(horizontal).to_degrees(),
    })
}

/// Where the solves agree the target is: the mean of the solves within a
/// quarter field of their median center, or that median when none is.
/// None when there are no solves.
pub fn agreement(solves: &[FrameSolve]) -> Option<Agreement> {
    let first = solves.first()?;
    // RA is unwrapped around the first solve so a field across 0h has one
    // median rather than one near 0° and one near 360°.
    let unwrapped =
        |ra: f64| first.center.ra_deg + (ra - first.center.ra_deg + 540.0) % 360.0 - 180.0;
    let median_center = SkyPosition {
        ra_deg: median(solves.iter().map(|s| unwrapped(s.center.ra_deg)).collect())?
            .rem_euclid(360.0),
        dec_deg: median(solves.iter().map(|s| s.center.dec_deg).collect())?,
    };
    let short_side_arcsec = median(solves.iter().map(|s| s.short_side_arcsec).collect())?;
    let radius = AGREEMENT_RADIUS_FIELDS * short_side_arcsec;
    let agreeing: Vec<&FrameSolve> = solves
        .iter()
        .filter(|solve| separation_arcsec(solve.center, median_center) <= radius)
        .collect();
    let centers: Vec<SkyPosition> = agreeing.iter().map(|solve| solve.center).collect();
    // Two equal groups put the median between them, where no solve agrees;
    // that is frames that disagree, not frames without solves.
    let center = mean_direction(&centers).unwrap_or(median_center);
    let spread_arcsec = centers
        .iter()
        .map(|position| separation_arcsec(*position, center))
        .fold(0.0, f64::max);
    Some(Agreement {
        center,
        agreeing: agreeing.iter().map(|solve| solve.image_id).collect(),
        spread_arcsec,
        short_side_arcsec,
    })
}

/// What a move would do, from the stored position, the lights' solves and
/// the lights rejected as off target.
pub fn assess(
    target_id: psf_stacking::ids::TargetId,
    target_name: String,
    stored: Option<SkyPosition>,
    frames: usize,
    solves: &[FrameSolve],
    off_target: &[psf_stacking::ids::ImageId],
) -> TargetPositionPreview {
    let found = agreement(solves);
    let move_arcsec = found
        .as_ref()
        .zip(stored)
        .map(|(found, stored)| separation_arcsec(found.center, stored));
    let status = match &found {
        None => RepairStatus::NoSolves,
        Some(found) if (found.agreeing.len() as f64) < AGREEING_SHARE * solves.len() as f64 => {
            RepairStatus::FramesDisagree
        }
        Some(found)
            if move_arcsec
                .is_some_and(|moved| moved <= SMALLEST_MOVE_FIELDS * found.short_side_arcsec) =>
        {
            RepairStatus::AlreadyThere
        }
        Some(_) => RepairStatus::Ready,
    };
    // Only a frame that points where the target moves stops being off target.
    let returning: Vec<psf_stacking::ids::ImageId> = off_target
        .iter()
        .copied()
        .filter(|id| {
            found
                .as_ref()
                .is_some_and(|found| found.agreeing.contains(id))
        })
        .collect();
    TargetPositionPreview {
        target_id,
        target_name,
        status,
        stored,
        frames,
        solved: solves.len(),
        agreeing: found.as_ref().map_or(0, |found| found.agreeing.len()),
        measured: found.as_ref().map(|found| found.center),
        spread_arcsec: found.as_ref().map(|found| found.spread_arcsec),
        short_side_arcsec: found.as_ref().map(|found| found.short_side_arcsec),
        move_arcsec,
        off_target_rejects: returning.len(),
        off_target_kept: off_target.len() - returning.len(),
        returning,
    }
}

fn is_off_target_reject(grading_status: i32, reason: Option<&str>) -> bool {
    grading_status == 2 && reason.is_some_and(|reason| reason.starts_with(OFF_TARGET_REASON_PREFIX))
}

/// The target's name and stored position. None when there is no such target.
fn stored_target(
    conn: &Connection,
    target_id: psf_stacking::ids::TargetId,
) -> rusqlite::Result<Option<(String, Option<SkyPosition>)>> {
    conn.query_row(
        "SELECT name, ra, dec FROM target WHERE Id = ?1",
        [target_id],
        |row| {
            Ok((
                row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                row.get::<_, Option<f64>>(1)?,
                row.get::<_, Option<f64>>(2)?,
            ))
        },
    )
    .optional()
    .map(|found| {
        found.map(|(name, ra_hours, dec_deg)| {
            let stored = ra_hours
                .zip(dec_deg)
                .and_then(|(ra, dec)| {
                    psf_guard_quality::astrometry::target_scheduler_coordinates(ra, dec)
                })
                .map(|(ra_deg, dec_deg)| SkyPosition { ra_deg, dec_deg });
            (name, stored)
        })
    })
}

/// What the catalog records for one target: its name, stored position and
/// lights. Read under the database lock; the solves are read after it.
pub struct TargetRows {
    target_id: psf_stacking::ids::TargetId,
    name: String,
    stored: Option<SkyPosition>,
    images: Vec<psf_stacking::models::AcquiredImage>,
    mapped: psf_guard_frames::remote_mappings::MappedLightSources,
}

/// The target's row and lights. None when the target does not exist.
pub fn read_rows(
    conn: &Connection,
    image_roots: &[PathBuf],
    target_id: psf_stacking::ids::TargetId,
) -> Result<Option<TargetRows>, AppError> {
    let Some((name, stored)) = stored_target(conn, target_id).map_err(AppError::db)? else {
        return Ok(None);
    };
    let images: Vec<_> = Database::new(conn)
        .query_images_scoped(None, None, Some(target_id), None, 0)
        .map_err(AppError::db)?
        .into_iter()
        .map(|(image, _, _)| image)
        .collect();
    let mapped =
        psf_guard_frames::remote_mappings::mapped_light_sources(conn, image_roots, &images)?;
    Ok(Some(TargetRows {
        target_id,
        name,
        stored,
        images,
        mapped,
    }))
}

/// The preview from a target's rows and its lights' persisted pixel solves.
/// Reads one cache file per light, so it runs without the database lock.
pub fn measure(
    rows: TargetRows,
    cache_dir: &Path,
    evidence: &AstrometryEvidenceCache,
) -> TargetPositionPreview {
    let mut solves = Vec::new();
    let mut off_target = Vec::new();
    for image in &rows.images {
        if is_off_target_reject(image.grading_status, image.reject_reason.as_deref()) {
            off_target.push(image.id);
        }
        let Some(analysis) = matching_pixel_analysis(
            cache_dir,
            image.id,
            &image.metadata,
            evidence,
            None,
            rows.mapped
                .get(&image.id)
                .map(|source| source.path.as_path()),
            rows.mapped.is_invalid(image.id),
        ) else {
            continue;
        };
        let pixel_solved =
            psf_guard_quality::sequence_analysis::astrometry_metrics_from_analysis(&analysis)
                .is_some_and(|metrics| metrics.pixel_solved);
        let Some(solution) = analysis.solution.filter(|_| pixel_solved) else {
            continue;
        };
        let short_side_arcsec = solution.pixel_scale_arcsec_per_pixel
            * f64::from(solution.image_width.min(solution.image_height));
        if solution.center_ra_deg.is_finite()
            && solution.center_dec_deg.is_finite()
            && short_side_arcsec.is_finite()
            && short_side_arcsec > 0.0
        {
            solves.push(FrameSolve {
                image_id: image.id,
                center: SkyPosition {
                    ra_deg: solution.center_ra_deg,
                    dec_deg: solution.center_dec_deg,
                },
                short_side_arcsec,
            });
        }
    }
    assess(
        rows.target_id,
        rows.name,
        rows.stored,
        rows.images.len(),
        &solves,
        &off_target,
    )
}

/// [`read_rows`] then [`measure`], on one connection.
pub fn preview(
    conn: &Connection,
    cache_dir: &Path,
    image_roots: &[PathBuf],
    evidence: &AstrometryEvidenceCache,
    target_id: psf_stacking::ids::TargetId,
) -> Result<Option<TargetPositionPreview>, AppError> {
    Ok(read_rows(conn, image_roots, target_id)?.map(|rows| measure(rows, cache_dir, evidence)))
}

fn same_position(a: Option<SkyPosition>, b: Option<SkyPosition>, tolerance_arcsec: f64) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => separation_arcsec(a, b) <= tolerance_arcsec,
        _ => false,
    }
}

/// Move the target to the measured center when the current preview still
/// shows what the request was made from. The target row and the grades
/// change in one transaction. None when the stored position changed after
/// `current` was measured, which needs a new measurement.
pub fn apply(
    conn: &Connection,
    current: TargetPositionPreview,
    request: &MoveRequest,
) -> Result<Option<MoveOutcome>, AppError> {
    let unchanged = current.status == RepairStatus::Ready
        && same_position(current.stored, request.from, 0.01)
        && same_position(current.measured, Some(request.to), PREVIEW_TOLERANCE_ARCSEC);
    let Some(to) = current.measured.filter(|_| unchanged) else {
        return Ok(Some(MoveOutcome::Changed { preview: current }));
    };
    let tx = conn.unchecked_transaction().map_err(AppError::db)?;
    let stored_now = stored_target(&tx, current.target_id)
        .map_err(AppError::db)?
        .ok_or(AppError::NotFound)?
        .1;
    if !same_position(stored_now, current.stored, 0.01) {
        return Ok(None);
    }
    // The solves are ICRS, which Target Scheduler records as J2000.
    let moved = tx
        .execute(
            "UPDATE target SET ra = ?2, dec = ?3, epochcode = 2 WHERE Id = ?1",
            params![current.target_id, to.ra_deg / 15.0, to.dec_deg],
        )
        .map_err(AppError::db)?;
    if moved != 1 {
        return Err(AppError::NotFound);
    }
    // Each frame is checked again: one regraded since the preview keeps
    // its new grade.
    let mut returned_to_pending = 0;
    {
        let mut reset = tx
            .prepare(
                "UPDATE acquiredimage SET gradingStatus = 0, rejectreason = NULL
                 WHERE Id = ?1 AND targetId = ?2 AND gradingStatus = 2
                   AND substr(rejectreason, 1, ?3) = ?4",
            )
            .map_err(AppError::db)?;
        for image_id in &current.returning {
            returned_to_pending += reset
                .execute(params![
                    image_id,
                    current.target_id,
                    OFF_TARGET_REASON_PREFIX.len() as i64,
                    OFF_TARGET_REASON_PREFIX
                ])
                .map_err(AppError::db)?;
        }
    }
    psf_stacking::db::reconcile_accepted_counts(&tx).map_err(AppError::db)?;
    psf_stacking::db::record_rejection_times(&tx).map_err(AppError::db)?;
    tx.commit().map_err(AppError::db)?;
    Ok(Some(MoveOutcome::Moved {
        preview: TargetPositionPreview {
            status: RepairStatus::AlreadyThere,
            stored: Some(to),
            move_arcsec: Some(0.0),
            off_target_rejects: 0,
            returning: Vec::new(),
            ..current
        },
        returned_to_pending,
    }))
}

/// The current preview: the rows under the database lock, the solves after
/// it.
fn current_preview(
    context: &dyn StackCatalog,
    target_id: psf_stacking::ids::TargetId,
) -> Result<TargetPositionPreview, AppError> {
    let rows = {
        let conn = context.catalog().db();
        let conn = conn.lock().map_err(AppError::db)?;
        read_rows(&conn, &context.catalog().image_dir_paths, target_id)?
    }
    .ok_or(AppError::NotFound)?;
    Ok(measure(
        rows,
        &context.catalog().cache_dir_path,
        context.astrometry_evidence(),
    ))
}

/// `GET /api/db/{db}/targets/{target_id}/position-from-frames`: where the
/// target's solved frames place it, and what a move would change.
pub async fn get_preview(
    ctx: RouteCatalog,
    AxumPath((_db, target_id)): AxumPath<(String, psf_stacking::ids::TargetId)>,
) -> Result<Json<ApiResponse<TargetPositionPreview>>, AppError> {
    let context = ctx.0.clone();
    let preview = tokio::task::spawn_blocking(move || current_preview(&*context, target_id))
        .await
        .map_err(|error| AppError::InternalError(error.to_string()))??;
    Ok(Json(ApiResponse::success(preview)))
}

/// `POST /api/db/{db}/targets/{target_id}/position-from-frames` with the
/// stored and measured positions the preview showed.
pub async fn move_target(
    ctx: RouteCatalog,
    AxumPath((_db, target_id)): AxumPath<(String, psf_stacking::ids::TargetId)>,
    Json(request): Json<MoveRequest>,
) -> Result<Json<ApiResponse<MoveOutcome>>, AppError> {
    let context = ctx.0.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let current = current_preview(&*context, target_id)?;
        let applied = {
            let conn = context.catalog().db();
            let conn = conn.lock().map_err(AppError::db)?;
            apply(&conn, current, &request)?
        };
        match applied {
            Some(outcome) => Ok::<_, AppError>(outcome),
            // The target moved while its solves were read.
            None => Ok(MoveOutcome::Changed {
                preview: current_preview(&*context, target_id)?,
            }),
        }
    })
    .await
    .map_err(|error| AppError::InternalError(error.to_string()))??;
    Ok(Json(ApiResponse::success(outcome)))
}

#[cfg(test)]
mod tests;
