//! What a target's frames share: the planned and typical rotation, whether
//! the rotator agrees with the solves, and the cataloged emission in the field.

use super::scoring::percentile;
use super::{AstrometryFrameMetrics, CatalogedExtendedEmission, ImageMetrics};
use psf_stacking::hosted::wrap_half_turn;
use std::collections::HashMap;

/// The rotation, modulo a half turn, that the fewest degrees separate the
/// others from: the sample that minimizes the summed wrapped distance, so a
/// single skewed frame cannot pull the center toward itself.
/// What the whole target and filter says about each frame, beyond the
/// session it was shot in: its best stars, and how its rotator's reported
/// angle relates to the solved field. Built once from every frame.
#[derive(Debug, Clone, Default)]
pub(super) struct TargetContext {
    /// The robust best HFR of each capture profile: the 10th percentile of
    /// its measured frames, once it has enough of them to trust.
    best_hfr: HashMap<Option<String>, f64>,
    /// The field rotation most frames share, modulo a half turn.
    framing_deg: Option<f64>,
    rotator: Option<RotatorAgreement>,
}

/// How this rig's solved field rotation follows the angle its rotator
/// reported, when most frames agree on it.
#[derive(Debug, Clone, Copy)]
struct RotatorAgreement {
    /// +1 when the reported angle turns the way the field does, -1 when it
    /// turns the other way; capture software has its own convention.
    sign: f64,
    /// The usual solved-minus-reported rotation, modulo a half turn.
    offset_deg: f64,
}

/// Frames a capture profile needs before its best HFR is trusted.
const BEST_HFR_MIN_FRAMES: usize = 10;
/// Frames that must carry both a solve and a rotator angle before their
/// agreement is trusted.
const ROTATOR_MIN_FRAMES: usize = 5;
/// How far a frame must turn from the target's framing, and from what its
/// rotator reported, before it counts as a slip. Above the 2° skew
/// tolerance on purpose: across five catalogs, frames between 2° and 3° were
/// marginal and harmless, while every real slip sat 10° or more away.
const ROTATOR_SLIP_MIN_DEG: f64 = 5.0;
/// How far a frame's solved rotation may sit from the target's planned
/// rotation, modulo a half turn, before it counts as off plan. Fresh solves
/// of on-plan frames from four rigs sat within 1.6° of their plans, and
/// frames shot at the wrong angle sat 5° to 90° away.
pub(super) const PLANNED_ROTATION_MIN_DEG: f64 = 5.0;

impl TargetContext {
    pub(super) fn from_images(images: &[ImageMetrics], rotation_tolerance_deg: f64) -> Self {
        let mut hfr_by_profile: HashMap<Option<String>, Vec<f64>> = HashMap::new();
        for image in images {
            if let Some(hfr) = image.hfr.filter(|hfr| hfr.is_finite() && *hfr > 0.0) {
                hfr_by_profile
                    .entry(image.capture_profile.clone())
                    .or_default()
                    .push(hfr);
            }
        }
        let best_hfr = hfr_by_profile
            .into_iter()
            .filter(|(_, values)| values.len() >= BEST_HFR_MIN_FRAMES)
            .filter_map(|(profile, values)| Some((profile, percentile(&values, 0.10)?)))
            .collect();
        let solved: Vec<f64> = images
            .iter()
            .filter_map(|image| sky_rotation(image.astrometry.as_ref()?))
            .collect();
        let pairs: Vec<(f64, f64)> = images
            .iter()
            .filter_map(|image| solved_and_reported_rotation(image.astrometry.as_ref()?))
            .collect();
        Self {
            best_hfr,
            framing_deg: (solved.len() >= ROTATOR_MIN_FRAMES).then(|| half_turn_median(&solved)),
            rotator: rotator_agreement(&pairs, rotation_tolerance_deg),
        }
    }

    /// This frame's HFR as a multiple of its profile's best, with the best.
    pub(super) fn hfr_ratio(&self, image: &ImageMetrics) -> Option<(f64, f64, f64)> {
        let hfr = image.hfr.filter(|hfr| hfr.is_finite())?;
        let best = *self.best_hfr.get(&image.capture_profile)?;
        (best > 0.0).then(|| (hfr, best, hfr / best))
    }

    /// How far the solved rotation sits from the rotator's reported angle,
    /// beyond the rig's usual offset, when the field also turned away from
    /// the target's framing. Both are needed: a rotator whose reading drifts
    /// while the camera holds still turns nothing in the pixels, and a turn
    /// the rotator reported is framing someone chose.
    pub(super) fn rotator_slip(&self, astrometry: &AstrometryFrameMetrics) -> Option<f64> {
        let agreement = self.rotator?;
        let (solved, reported) = solved_and_reported_rotation(astrometry)?;
        let skew = wrap_half_turn(solved - agreement.sign * reported - agreement.offset_deg);
        let departure = wrap_half_turn(solved - self.framing_deg?);
        (skew.abs() > ROTATOR_SLIP_MIN_DEG && departure.abs() > ROTATOR_SLIP_MIN_DEG)
            .then_some(skew)
    }
}

/// A solved frame's field rotation, turned to sky handedness.
fn sky_rotation(astrometry: &AstrometryFrameMetrics) -> Option<f64> {
    if !astrometry.pixel_solved {
        return None;
    }
    let solved = astrometry
        .field_rotation_deg
        .filter(|value| value.is_finite())?;
    // A mirrored field turns the other way for the same position angle.
    Some(if astrometry.field_mirrored == Some(true) {
        -solved
    } else {
        solved
    })
}

/// A solved frame's field rotation, turned to sky handedness, and the angle
/// its rotator reported.
fn solved_and_reported_rotation(astrometry: &AstrometryFrameMetrics) -> Option<(f64, f64)> {
    let solved = sky_rotation(astrometry)?;
    let reported = astrometry
        .rotator_position_deg
        .filter(|value| value.is_finite())?;
    Some((solved, reported))
}

/// The rotator convention and offset most frames agree on, or None when too
/// few frames carry both angles or no majority agrees: a rotator whose angle
/// means nothing must not condemn every frame.
fn rotator_agreement(pairs: &[(f64, f64)], tolerance_deg: f64) -> Option<RotatorAgreement> {
    if pairs.len() < ROTATOR_MIN_FRAMES {
        return None;
    }
    [1.0, -1.0]
        .into_iter()
        .map(|sign| {
            let offsets: Vec<f64> = pairs
                .iter()
                .map(|(solved, reported)| wrap_half_turn(solved - sign * reported))
                .collect();
            let offset_deg = half_turn_median(&offsets);
            let agreeing = offsets
                .iter()
                .filter(|offset| wrap_half_turn(**offset - offset_deg).abs() <= tolerance_deg)
                .count();
            (RotatorAgreement { sign, offset_deg }, agreeing)
        })
        // The first sign wins a tie: with a rotator that never moved, both
        // conventions agree equally and the offset is the same either way.
        .reduce(|best, candidate| {
            if candidate.1 > best.1 {
                candidate
            } else {
                best
            }
        })
        .filter(|(_, agreeing)| agreeing * 2 > pairs.len())
        .map(|(agreement, _)| agreement)
}

pub(super) fn half_turn_median(rotations: &[f64]) -> f64 {
    rotations
        .iter()
        .copied()
        .min_by(|left, right| {
            let cost = |candidate: f64| {
                rotations
                    .iter()
                    .map(|rotation| wrap_half_turn(rotation - candidate).abs())
                    .sum::<f64>()
            };
            cost(*left).total_cmp(&cost(*right))
        })
        .unwrap_or(0.0)
}

/// Split rotations, in capture order, into runs of consecutive frames that
/// agree within `tolerance` of the run's own center (modulo a half turn).
/// Returns `(first, last, center)` index ranges into `rotations`.
///
/// Every member of a run sits within the tolerance of its center, so the
/// members unwrap about the run's first sample onto one line, and the
/// center is a plain median of those unwrapped values kept in sorted order.
/// That keeps a thousand-frame session to a few million moves rather than
/// a sample-median per appended frame.
pub(super) fn rotation_runs(rotations: &[f64], tolerance: f64) -> Vec<(usize, usize, f64)> {
    let mut runs: Vec<(usize, usize, f64)> = Vec::new();
    let Some(&first_value) = rotations.first() else {
        return runs;
    };
    let mut first = 0usize;
    let mut origin = first_value;
    let mut sorted: Vec<f64> = vec![0.0];
    let center = |origin: f64, sorted: &[f64]| origin + sorted[sorted.len() / 2];
    for (index, &rotation) in rotations.iter().enumerate().skip(1) {
        let unwrapped = wrap_half_turn(rotation - origin);
        let current = center(origin, &sorted);
        if wrap_half_turn(rotation - current).abs() <= tolerance {
            let at = sorted.partition_point(|value| *value < unwrapped);
            sorted.insert(at, unwrapped);
        } else {
            runs.push((first, index - 1, wrap_half_turn(current)));
            first = index;
            origin = rotation;
            sorted = vec![0.0];
        }
    }
    runs.push((
        first,
        rotations.len() - 1,
        wrap_half_turn(center(origin, &sorted)),
    ));
    runs
}

pub(super) fn cataloged_extended_emission(
    solution: &crate::astrometry::AstrometrySolutionResponse,
) -> Vec<CatalogedExtendedEmission> {
    cataloged_extended_emission_objects(solution)
        .into_iter()
        .map(|object| CatalogedExtendedEmission {
            name: if object.common_name.is_empty() {
                object.name.clone()
            } else {
                object.common_name.clone()
            },
            kind: object.kind.clone(),
            x: object.x,
            y: object.y,
            semi_major_px: object.semi_major_px,
            semi_minor_px: object.semi_minor_px,
            angle_deg: object.angle_deg,
        })
        .collect()
}

/// Return solved catalog objects large enough to affect a background model.
/// Grading and stack correction share this filter so they protect the same
/// real emission instead of making separate guesses.
pub(crate) fn cataloged_extended_emission_objects(
    solution: &crate::astrometry::AstrometrySolutionResponse,
) -> Vec<&crate::astrometry::OverlayObjectResponse> {
    let width = f64::from(solution.image_width);
    let height = f64::from(solution.image_height);
    let short_axis = width.min(height);

    solution
        .objects
        .iter()
        .filter(|object| {
            matches!(
                object.kind.as_str(),
                "nebula"
                    | "planetary-nebula"
                    | "hii-region"
                    | "supernova-remnant"
                    | "cluster-nebula"
            )
        })
        // A source must span enough pixels to alter an 8x6 background cell.
        // Small planetary nebulae and compact catalog objects cannot explain
        // a cell-wide median shift.
        .filter(|object| {
            object.semi_major_px * 2.0 >= short_axis / 6.0
                && object.semi_minor_px * 2.0 >= short_axis / 12.0
        })
        .filter(|object| {
            let radius = object.semi_major_px.max(object.semi_minor_px);
            object.x + radius >= 0.0
                && object.x - radius <= width
                && object.y + radius >= 0.0
                && object.y - radius <= height
        })
        .collect()
}

#[cfg(test)]
mod tests;
