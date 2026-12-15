//! Absolute limits and score caps: the limits a person set, sensor
//! temperature, frames with no stars, and soft stars.

use super::analyzer::SequenceAnalyzer;
use super::stars::own_stars;
use super::target_context::TargetContext;
use super::{ImageMetrics, ImageQualityResult, IssueCategory};
use psf_stacking::stacking::StarSource;

impl SequenceAnalyzer {
    /// Enforce the absolute reject limits: the operator's HFR ceiling and
    /// star-count floor, and the sensor-temperature rule. Unlike the
    /// sequence-relative metrics these judge a frame on its own, so a
    /// violation both caps the score and proposes an `[Auto]` rejection. A
    /// frame without the measurement is exempt: grading must not punish an
    /// image because an optional scan has not run.
    pub(super) fn apply_absolute_metric_limits(
        &self,
        results: &mut [ImageQualityResult],
        images: &[ImageMetrics],
    ) {
        let session_temp = median_camera_temp(images);
        for (result, image) in results.iter_mut().zip(images) {
            for (category, detail, reason) in self.absolute_limit_violations(image, session_temp) {
                result.quality_score = result.quality_score.min(ABSOLUTE_LIMIT_SCORE_CAP);
                if !result.flags.contains(&category) {
                    result.flags.push(category.clone());
                }
                result.category.get_or_insert(category);
                prepend_detail(&mut result.details, &detail);
                append_regrade_reason(&mut result.regrade_reason, reason);
            }
        }
    }

    /// The operator limits this frame's measurements violate, as
    /// (category, details text, `[Auto]` reason). Empty when no limit is
    /// configured or the measurement is missing.
    fn absolute_limit_violations(
        &self,
        image: &ImageMetrics,
        session_temp: Option<f64>,
    ) -> Vec<(IssueCategory, String, String)> {
        let mut violations = Vec::new();
        if let Some((detail, reason)) = self.sensor_temperature_violation(image, session_temp) {
            violations.push((IssueCategory::SensorTemperature, detail, reason));
        }
        let own = own_stars(image);
        let sources = image.stars.unwrap_or_default();
        let from = |source: Option<StarSource>| {
            source
                .map(|source| format!(" ({})", source.label()))
                .unwrap_or_default()
        };
        if let (Some(limit), Some(hfr)) = (self.config.hfr_reject_above, own.hfr)
            && hfr > limit
        {
            let hfr = past_limit_text(hfr, limit);
            let from = from(sources.hfr_source);
            violations.push((
                IssueCategory::HfrAboveLimit,
                format!(
                    "HFR {hfr} px{from} is over the Max HFR limit of {limit}. \
                     Limits judge each frame on its own, whatever the rest of \
                     the sequence looks like."
                ),
                format!("[Auto] Max HFR - {hfr} px{from} over limit {limit}"),
            ));
        }
        if let (Some(limit), Some(stars)) = (self.config.star_count_reject_below, own.star_count)
            && stars < limit
        {
            let from = from(sources.star_count_source);
            violations.push((
                IssueCategory::StarCountBelowLimit,
                format!(
                    "{stars:.0} stars{from} is under the Min stars limit of {limit}. \
                     Limits judge each frame on its own, whatever the rest of \
                     the sequence looks like."
                ),
                format!("[Auto] Min stars - {stars:.0}{from} under limit {limit}"),
            ));
        }
        violations
    }

    /// Why a frame's sensor temperature condemns it, if it does: warmer than
    /// the session median by more than the tolerance, or warmer than the
    /// recorded set point by more than twice it. The second rule catches a
    /// whole session shot with the cooler off, which the first cannot see.
    fn sensor_temperature_violation(
        &self,
        image: &ImageMetrics,
        session_temp: Option<f64>,
    ) -> Option<(String, String)> {
        let temp = image.camera_temp.filter(|temp| temp.is_finite())?;
        let tolerance = self.config.sensor_temp_tolerance_c;
        let over_session = session_temp.filter(|median| temp - median > tolerance);
        let over_set_point = image
            .camera_target_temp
            .filter(|target| target.is_finite() && temp - target > 2.0 * tolerance);
        let (reference, label) = match (over_session, over_set_point) {
            (Some(median), _) => (median, "the session's"),
            (None, Some(target)) => (target, "its set point of"),
            (None, None) => return None,
        };
        let excess = temp - reference;
        Some((
            format!(
                "Sensor at {temp:.1} °C, {excess:.0} °C warmer than {label} {reference:.1} °C. \
                 Dark current and hot pixels rise steeply with temperature and no dark \
                 shot at the set point removes them, so this frame is judged on its own."
            ),
            format!("[Auto] Sensor warm - {temp:.1} °C vs {label} {reference:.1} °C"),
        ))
    }
}

/// A measurement past a limit, to two decimal places, or as many more as it
/// takes not to read the same as the limit: 2.55041 over 2.5504 must not
/// read "2.55 over 2.55".
fn past_limit_text(value: f64, limit: f64) -> String {
    (2..=6)
        .find(|&places| format!("{value:.places$}") != format!("{limit:.places$}"))
        .map(|places| format!("{value:.places$}"))
        .unwrap_or_else(|| value.to_string())
}

/// Score ceiling for a frame whose star measurement found zero stars —
/// low enough to read as condemned in every view, non-zero so temporal
/// and pointing evidence can still rank multiple ruined frames.
const ZERO_STAR_SCORE_CAP: f64 = 0.05;

/// Prepend new evidence text to a result's details, keeping existing text.
/// One helper so every cap and merge presents its evidence the same way.
pub(super) fn prepend_detail(details: &mut Option<String>, text: &str) {
    *details = Some(match details.take() {
        Some(existing) => format!("{text} {existing}"),
        None => text.to_string(),
    });
}

/// Append an `[Auto]` reason onto a result's reject recommendation;
/// multiple reasons join with "; ".
pub(super) fn append_regrade_reason(slot: &mut Option<String>, reason: String) {
    *slot = Some(match slot.take() {
        Some(existing) => format!("{existing}; {reason}"),
        None => reason,
    });
}

/// The score ceiling a flag carries. The target/filter rollup recomputes
/// scores from rollup-normalized metrics and uses this to re-apply every
/// absolute cap from the flags, so a new cap cannot silently escape there.
pub(super) fn absolute_cap_for(flag: &IssueCategory) -> Option<f64> {
    match flag {
        IssueCategory::NoStarsDetected => Some(ZERO_STAR_SCORE_CAP),
        IssueCategory::HfrAboveLimit
        | IssueCategory::StarCountBelowLimit
        | IssueCategory::SensorTemperature => Some(ABSOLUTE_LIMIT_SCORE_CAP),
        _ => None,
    }
}

/// Cap frames whose star measurement found zero stars. Runs after issue
/// classification so a more specific cause (a detected cloud event, say)
/// keeps the category while the score still drops. A MEASURED zero is
/// absolute pixel evidence of a ruined exposure, never a normalization
/// artifact — without this, a lone zero-star frame self-normalizes to a
/// perfect score. A missing measurement stays exempt: grading must not
/// punish an image because an optional scan has not run.
pub(super) fn apply_zero_star_cap(results: &mut [ImageQualityResult], images: &[ImageMetrics]) {
    for (result, image) in results.iter_mut().zip(images) {
        if own_stars(image).star_count != Some(0.0) {
            continue;
        }
        result.quality_score = result.quality_score.min(ZERO_STAR_SCORE_CAP);
        if !result.flags.contains(&IssueCategory::NoStarsDetected) {
            result.flags.push(IssueCategory::NoStarsDetected);
        }
        result
            .category
            .get_or_insert(IssueCategory::NoStarsDetected);
        prepend_detail(
            &mut result.details,
            "No stars detected: this frame was measured and zero stars were found, \
             which is direct pixel evidence of a ruined exposure (clouds, trailing, \
             or an obstructed aperture). The score is capped regardless of sequence \
             context.",
        );
    }
}

/// HFR this many times the target's best begins to cap a frame's score.
/// Across the 69 target/filter groups of one rig's catalog, 96.7% of frames
/// sat within 1.3x of their best and 1.5% beyond 1.5x.
const SOFT_STARS_START_RATIO: f64 = 1.5;
/// At this multiple the cap reaches the operator-limit ceiling.
const SOFT_STARS_FLOOR_RATIO: f64 = 2.0;
/// From this multiple the frame is recommended for rejection and left out
/// of stacks, as an operator limit would be.
const SOFT_STARS_REJECT_RATIO: f64 = 1.75;

/// The score ceiling for HFR at `ratio` times the target's best: none up to
/// the start, falling to the operator-limit ceiling at the floor.
fn soft_stars_cap(ratio: f64) -> Option<f64> {
    (ratio > SOFT_STARS_START_RATIO).then(|| {
        let reach = ((ratio - SOFT_STARS_START_RATIO)
            / (SOFT_STARS_FLOOR_RATIO - SOFT_STARS_START_RATIO))
            .clamp(0.0, 1.0);
        1.0 - reach * (1.0 - ABSOLUTE_LIMIT_SCORE_CAP)
    })
}

/// Cap a frame whose stars are far softer than this target's best in the
/// same filter. The comparison spans every night: against its own session a
/// whole night of poor seeing looks normal, and one soft-star measurement is
/// outvoted by the other parts of the score however bad it is.
pub(super) fn apply_soft_stars(
    result: &mut ImageQualityResult,
    image: &ImageMetrics,
    context: &TargetContext,
) {
    let Some((hfr, best, ratio)) = context.hfr_ratio(image) else {
        return;
    };
    let Some(cap) = soft_stars_cap(ratio) else {
        return;
    };
    result.quality_score = result.quality_score.min(cap);
    if result.flags.contains(&IssueCategory::SoftStars) {
        return;
    }
    result.flags.push(IssueCategory::SoftStars);
    result.category.get_or_insert(IssueCategory::SoftStars);
    prepend_detail(
        &mut result.details,
        &format!(
            "HFR {hfr:.2} px is {ratio:.1}× this target's best {best:.2} px in this filter, \
             across every night. Stars that soft blur the stack, however the rest of the \
             night looked."
        ),
    );
    if ratio >= SOFT_STARS_REJECT_RATIO {
        append_regrade_reason(
            &mut result.regrade_reason,
            format!(
                "[Auto] Soft stars - HFR {hfr:.2} px, {ratio:.1}× the target's best {best:.2} px"
            ),
        );
    }
}

/// Score ceiling for a frame that violated an operator-set absolute limit
/// (HFR ceiling or star-count floor). Low enough to read as rejected in
/// every view (below the 0.35 screening default), above the zero-star cap
/// so a merely soft frame still outranks a ruined one.
const ABSOLUTE_LIMIT_SCORE_CAP: f64 = 0.25;

/// Median of the sensor temperatures a sequence recorded, or None when no
/// frame carries one. The median, not the mean: a cooler that drops out
/// mid-session must not drag the reference up towards itself.
fn median_camera_temp(images: &[ImageMetrics]) -> Option<f64> {
    let mut temps: Vec<f64> = images
        .iter()
        .filter_map(|image| image.camera_temp)
        .filter(|temp| temp.is_finite())
        .collect();
    if temps.is_empty() {
        return None;
    }
    temps.sort_by(f64::total_cmp);
    let middle = temps.len() / 2;
    Some(if temps.len().is_multiple_of(2) {
        (temps[middle - 1] + temps[middle]) / 2.0
    } else {
        temps[middle]
    })
}

#[cfg(test)]
mod tests;
