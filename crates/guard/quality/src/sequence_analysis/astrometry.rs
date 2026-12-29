//! A frame's astrometry evidence: the metrics read from a plate solve, and
//! the field's rotation from its CD matrix.

use super::target_context::cataloged_extended_emission;
use super::AstrometryFrameMetrics;

pub fn astrometry_metrics_from_analysis(
    analysis: &crate::astrometry::AstrometryAnalysis,
) -> Option<AstrometryFrameMetrics> {
    use crate::astrometry::{
        AstrometryAnalysisStatus, AstrometryAttemptOutcome, AstrometrySolveMode,
    };

    let attempt = analysis.solve_attempt.as_ref()?;
    let pixel_solved = analysis.status == AstrometryAnalysisStatus::Solved
        && matches!(
            analysis.mode,
            Some(AstrometrySolveMode::Hinted | AstrometrySolveMode::Blind)
        )
        && attempt.outcome == AstrometryAttemptOutcome::Solved;
    let solve_failed = analysis.status == AstrometryAnalysisStatus::Failed
        && attempt.outcome != AstrometryAttemptOutcome::Solved;
    let field_short_axis_arcsec = analysis.solution.as_ref().map(|solution| {
        solution.pixel_scale_arcsec_per_pixel
            * f64::from(solution.image_width.min(solution.image_height))
    });
    let rotation = if pixel_solved {
        analysis
            .solution
            .as_ref()
            .and_then(|solution| field_rotation_from_cd(solution.wcs.cd))
    } else {
        None
    };
    let cataloged_extended_emission = if pixel_solved {
        analysis
            .solution
            .as_ref()
            .map(cataloged_extended_emission)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Some(AstrometryFrameMetrics {
        pixel_solved,
        solve_failed,
        image_quality_evidence: attempt.image_quality_evidence,
        solved_geometry: analysis
            .solution
            .as_ref()
            .filter(|_| pixel_solved)
            .map(|s| {
                (
                    s.pixel_scale_arcsec_per_pixel,
                    s.image_width,
                    s.image_height,
                )
            }),
        solved_center_ra_deg: analysis.solution.as_ref().map(|s| s.center_ra_deg),
        solved_center_dec_deg: analysis.solution.as_ref().map(|s| s.center_dec_deg),
        east_offset_arcsec: analysis
            .pointing
            .as_ref()
            .and_then(|p| p.east_offset_arcsec),
        north_offset_arcsec: analysis
            .pointing
            .as_ref()
            .and_then(|p| p.north_offset_arcsec),
        separation_arcsec: analysis.pointing.as_ref().map(|p| p.separation_arcsec),
        target_in_frame: analysis.pointing.as_ref().map(|p| p.target_in_frame),
        field_short_axis_arcsec,
        matched_stars: analysis.solution.as_ref().map(|s| s.matched_stars),
        rms_arcsec: analysis.solution.as_ref().map(|s| s.rms_arcsec),
        field_rotation_deg: rotation.map(|(degrees, _)| degrees),
        field_mirrored: rotation.map(|(_, mirrored)| mirrored),
        planned_rotation_deg: None,
        rotator_position_deg: None,
        cataloged_extended_emission,
        error: analysis.error.clone(),
    })
}

/// Camera field rotation from a WCS CD matrix: the direction of celestial
/// north from image up, in degrees, positive toward image right, in
/// (-180, 180]; and whether the field is mirrored (east and west swapped
/// compared with the sky). The same arithmetic the image detail view uses.
pub fn field_rotation_from_cd(cd: [[f64; 2]; 2]) -> Option<(f64, bool)> {
    let [[cd11, cd12], [cd21, cd22]] = cd;
    let det = cd11 * cd22 - cd12 * cd21;
    if !det.is_finite() || det == 0.0 {
        return None;
    }
    // inv(CD) · (0, 1): pixel displacement per degree of declination.
    let north_x = -cd12 / det;
    let north_y = cd11 / det;
    if north_x == 0.0 && north_y == 0.0 {
        return None;
    }
    // Image up is -y; positive angles turn toward +x.
    let degrees = north_x.atan2(-north_y).to_degrees();
    Some((degrees, det < 0.0))
}

#[cfg(test)]
mod tests;
