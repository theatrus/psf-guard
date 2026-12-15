//! Scores relative to a sequence's best frames: tolerances, the relative
//! score of each metric, and the statistics they use.

use super::config::PenaltyScales;
use super::{ImageMetrics, ImageQualityResult, SatelliteFrameMetrics};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ScoreScope {
    CaptureSequence,
    TargetFilter,
}

pub(super) fn apply_satellite_score(
    score: f64,
    satellite: Option<&SatelliteFrameMetrics>,
    scale: f64,
) -> f64 {
    let Some(satellite) = satellite else {
        return score;
    };
    if satellite.pixel_aligned_count == 0 {
        return score;
    }
    let cap = if satellite.reject_recommended && satellite.pixel_aligned_high_risk_count > 0 {
        0.35
    } else {
        0.75
    };
    PenaltyScales::scale_cap(scale, score, cap)
}

pub(super) fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        (sorted[middle - 1] + sorted[middle]) * 0.5
    } else {
        sorted[middle]
    }
}

pub(super) fn theil_sen_slope(times: &[f64], values: &[f64]) -> f64 {
    let mut slopes = Vec::new();
    for i in 0..times.len() {
        for j in (i + 1)..times.len() {
            let dt = times[j] - times[i];
            if dt.abs() > f64::EPSILON {
                slopes.push((values[j] - values[i]) / dt);
            }
        }
    }
    median(&slopes)
}

#[derive(Clone, Copy)]
pub(super) struct RelativeMetricTolerance {
    pub(super) no_penalty_fraction: f64,
    pub(super) zero_score_fraction: f64,
}

impl RelativeMetricTolerance {
    pub(super) const fn new(no_penalty_fraction: f64, zero_score_fraction: f64) -> Self {
        Self {
            no_penalty_fraction,
            zero_score_fraction,
        }
    }
}

pub(super) const STAR_COUNT_TOLERANCE: RelativeMetricTolerance =
    RelativeMetricTolerance::new(0.10, 0.40);
pub(super) const HFR_TOLERANCE: RelativeMetricTolerance = RelativeMetricTolerance::new(0.05, 0.30);
pub(super) const ECCENTRICITY_TOLERANCE: RelativeMetricTolerance =
    RelativeMetricTolerance::new(0.10, 0.50);
pub(super) const SNR_TOLERANCE: RelativeMetricTolerance = RelativeMetricTolerance::new(0.10, 0.40);
pub(super) const BACKGROUND_TOLERANCE: RelativeMetricTolerance =
    RelativeMetricTolerance::new(0.10, 0.40);

pub(super) fn percentile(values: &[f64], quantile: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let position = quantile.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let lower = position.floor() as usize;
    let upper = position.ceil() as usize;
    let fraction = position - lower as f64;
    Some(sorted[lower] * (1.0 - fraction) + sorted[upper] * fraction)
}

fn relative_metric_score(degradation: f64, tolerance: RelativeMetricTolerance) -> f64 {
    if degradation <= tolerance.no_penalty_fraction {
        return 1.0;
    }
    let span = tolerance.zero_score_fraction - tolerance.no_penalty_fraction;
    if span <= f64::EPSILON {
        return 0.0;
    }
    (1.0 - (degradation - tolerance.no_penalty_fraction) / span).clamp(0.0, 1.0)
}

/// A metric whose penalty is turned off: every reading scores 1, and a
/// frame without one stays without.
pub(super) fn score_unpenalized(values: &[Option<f64>]) -> Vec<Option<f64>> {
    values.iter().map(|value| value.map(|_| 1.0)).collect()
}

pub(super) fn score_relative_higher_better(
    values: &[Option<f64>],
    tolerance: RelativeMetricTolerance,
) -> Vec<Option<f64>> {
    let valid: Vec<f64> = values.iter().filter_map(|value| *value).collect();
    let Some(reference) = percentile(&valid, 0.90) else {
        return values.iter().map(|_| None).collect();
    };
    if reference.abs() < f64::EPSILON {
        return values.iter().map(|value| value.map(|_| 1.0)).collect();
    }
    values
        .iter()
        .map(|value| {
            value.map(|value| {
                let degradation = ((reference - value) / reference).max(0.0);
                relative_metric_score(degradation, tolerance)
            })
        })
        .collect()
}

pub(super) fn score_relative_lower_better(
    values: &[Option<f64>],
    tolerance: RelativeMetricTolerance,
) -> Vec<Option<f64>> {
    let valid: Vec<f64> = values.iter().filter_map(|value| *value).collect();
    let Some(reference) = percentile(&valid, 0.10) else {
        return values.iter().map(|_| None).collect();
    };
    if reference.abs() < f64::EPSILON {
        return values.iter().map(|value| value.map(|_| 1.0)).collect();
    }
    values
        .iter()
        .map(|value| {
            value.map(|value| {
                let degradation = ((value - reference) / reference).max(0.0);
                relative_metric_score(degradation, tolerance)
            })
        })
        .collect()
}

pub(super) fn relative_score_explanation(result: &ImageQualityResult, scope: ScoreScope) -> String {
    let metrics = &result.normalized_metrics;
    let mut components = [
        ("star count", metrics.star_count),
        ("HFR", metrics.hfr),
        ("eccentricity", metrics.eccentricity),
        ("SNR", metrics.snr),
        ("background", metrics.background),
        ("spatial coverage", metrics.spatial_coverage),
        ("transparency", metrics.transparency),
        ("pointing", metrics.pointing),
    ]
    .into_iter()
    .filter_map(|(name, score)| score.map(|score| (name, score)))
    .collect::<Vec<_>>();
    components.sort_by(|left, right| {
        left.1
            .partial_cmp(&right.1)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let weakest = components
        .iter()
        .take(3)
        .map(|(name, score)| format!("{name} {:.0}%", score * 100.0))
        .collect::<Vec<_>>()
        .join(", ");
    let has_pixel_evidence = metrics.spatial_coverage.is_some()
        || metrics.transparency.is_some()
        || metrics.pointing.is_some();
    let basis = if has_pixel_evidence {
        "Pixel-assisted relative score."
    } else {
        "Catalog-relative score only; no fresh pixel-quality evidence."
    };
    let temporal = result.temporal_anomaly_score.min(0.5) * 100.0;
    let comparison = if scope == ScoreScope::CaptureSequence {
        "its capture sequence"
    } else {
        "all target/filter stack candidates with matching capture settings"
    };
    let temporal_note = if scope == ScoreScope::CaptureSequence {
        format!(" Temporal change reduced the metric score by {temporal:.0}%.")
    } else {
        String::new()
    };
    format!(
        "{basis} Lowest components: {weakest}.{temporal_note} This ranks the frame against {comparison}; it does not prove image damage."
    )
}

/// Weighted sum of available (non-None) metric values.
pub(super) fn weighted_sum_available(items: &[(Option<f64>, f64)]) -> (f64, f64) {
    let mut sum = 0.0;
    let mut total_weight = 0.0;
    for (value, weight) in items {
        if let Some(v) = value {
            sum += v * weight;
            total_weight += weight;
        }
    }
    (sum, total_weight)
}

/// Find the best value for a metric across images (max if higher_better, min otherwise).
pub(super) fn best_value(
    images: &[ImageMetrics],
    f: impl Fn(&ImageMetrics) -> Option<f64>,
    higher_better: bool,
) -> Option<f64> {
    let vals: Vec<f64> = images.iter().filter_map(&f).collect();
    if vals.is_empty() {
        return None;
    }
    if higher_better {
        vals.into_iter()
            .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
    } else {
        vals.into_iter()
            .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
    }
}

#[cfg(test)]
mod tests;
