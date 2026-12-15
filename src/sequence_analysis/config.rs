//! The analyzer's settings: penalty scales, the weights of each quality and
//! temporal term, and the thresholds of each check.

use super::scoring::RelativeMetricTolerance;
use psf_stacking::stacking::StarSource;
use serde::{Deserialize, Serialize};

/// How hard each kind of event evidence hits the quality score, as a
/// multiplier on that evidence's built-in penalty. 1.0 keeps the calibrated
/// behavior, 0.0 ignores the evidence entirely, and values up to 2.0 deepen
/// the hit. Separate from [`QualityWeights`], which balances the *measured
/// metrics* inside the composite: these scale the score *caps and penalties*
/// applied after it — a satellite trail, a pointing failure, a temporal
/// anomaly. `hfr_rise` and `star_loss` scale how hard a frame is marked down
/// for an HFR above, or a star count below, the sequence's good frames:
/// they narrow or widen the tolerance band around that reference rather
/// than change the metric's weight. The zero-star cap is deliberately not scalable: a frame measured
/// to have no stars is ruined whatever the operator's preferences.
/// One `#[serde(default)]` at the struct level: missing fields come from
/// the `Default` impl below, the single place the 1.0 calibration lives.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PenaltyScales {
    /// Pixel-confirmed satellite trail score caps.
    pub satellite: f64,
    /// Off-target / pointing-jump / pointing-drift score caps.
    pub pointing: f64,
    /// The temporal-anomaly multiplicative penalty.
    pub temporal: f64,
    /// HFR above the sequence's good frames (see [`HFR_TOLERANCE`]).
    pub hfr_rise: f64,
    /// Stars fewer than the sequence's good frames (see
    /// [`STAR_COUNT_TOLERANCE`]).
    pub star_loss: f64,
}

impl Default for PenaltyScales {
    fn default() -> Self {
        Self {
            satellite: 1.0,
            pointing: 1.0,
            temporal: 1.0,
            hfr_rise: 1.0,
            star_loss: 1.0,
        }
    }
}

impl PenaltyScales {
    /// Every scale clamped to 0–2, a non-finite one replaced by the
    /// calibrated 1 — the same rule the score arithmetic applies per use.
    pub fn normalized(self) -> Self {
        Self {
            satellite: Self::sanitize(self.satellite),
            pointing: Self::sanitize(self.pointing),
            temporal: Self::sanitize(self.temporal),
            hfr_rise: Self::sanitize(self.hfr_rise),
            star_loss: Self::sanitize(self.star_loss),
        }
    }

    fn sanitize(scale: f64) -> f64 {
        if !scale.is_finite() {
            1.0
        } else if scale <= 0.0 {
            // Not `clamp`: -0.0 would pass through, and its bytes differ
            // from +0.0 in every cache key built from the scale.
            0.0
        } else {
            scale.min(2.0)
        }
    }

    /// Blend `base` toward `penalized` by this scale: 0 → no effect,
    /// 1 → the built-in penalty, clamped to a valid score. Only sound for
    /// scales up to 1 — extrapolating past `penalized` flips the ordering
    /// of frames sharing a flag (see [`Self::scale_cap`]).
    fn blend(scale: f64, base: f64, penalized: f64) -> f64 {
        if scale == 1.0 {
            // The default must reproduce the built-in penalty bit for bit:
            // recomputing it through the blend arithmetic drifts by an ulp
            // (0.95 − 0.65 ≠ 0.30 exactly), which is enough to leak past
            // `<=` comparisons calibrated on the exact cap values.
            return penalized.clamp(0.0, 1.0);
        }
        (base - (base - penalized) * scale).clamp(0.0, 1.0)
    }

    /// Scale a cap-style penalty (`score.min(cap)`) while keeping the score
    /// monotone in the underlying composite. Below 1 the score blends
    /// toward the cap; above 1 the CAP itself deepens toward zero. A linear
    /// blend above 1 would subtract more from better frames — an OffTarget
    /// frame with composite 0.95 would land at 0.0 while a 0.25 frame kept
    /// 0.15, inverting the ranking the threshold slider selects on.
    pub(super) fn scale_cap(scale: f64, score: f64, cap: f64) -> f64 {
        let scale = Self::sanitize(scale);
        if scale <= 1.0 {
            return Self::blend(scale, score, score.min(cap));
        }
        score.min((cap * (2.0 - scale)).max(0.0))
    }

    /// Scale a relative metric's tolerance band: at 2 the penalty starts at
    /// half the degradation and reaches zero at half, at 0.5 both double,
    /// and at 0 the metric never marks a frame down. Dividing the band keeps
    /// the score monotone in the degradation at every scale, and 1 leaves
    /// the calibrated band exactly as it is.
    pub(super) fn scale_tolerance(
        scale: f64,
        tolerance: RelativeMetricTolerance,
    ) -> Option<RelativeMetricTolerance> {
        let scale = Self::sanitize(scale);
        if scale == 1.0 {
            return Some(tolerance);
        }
        (scale > 0.0).then(|| {
            RelativeMetricTolerance::new(
                tolerance.no_penalty_fraction / scale,
                tolerance.zero_score_fraction / scale,
            )
        })
    }

    /// Scale a multiplicative penalty factor (`1 − hit`), where the factor
    /// multiplies the score and monotonicity is inherent.
    pub(super) fn scale_factor(scale: f64, hit: f64) -> f64 {
        let scale = Self::sanitize(scale);
        Self::blend(scale, 1.0, 1.0 - hit)
    }
}

/// Configurable weights for composite quality scoring.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QualityWeights {
    pub star_count: f64,
    pub hfr: f64,
    pub eccentricity: f64,
    pub snr: f64,
    pub background: f64,
    /// Weight for spatial star coverage (occlusion). Only contributes when
    /// spatial metrics are available (FITS-computed); DB-metadata-only
    /// analysis is unaffected because missing metrics are renormalized away.
    #[serde(default = "default_spatial_quality_weight")]
    pub spatial: f64,
    /// Weight for photometric transparency (thin-cloud veiling). Additive
    /// and missing-metric-safe like `spatial`.
    #[serde(default = "default_transparency_quality_weight")]
    pub transparency: f64,
    /// Weight for absolute pointing quality. Missing astrometry is
    /// renormalized away, so databases that have not run a quality scan keep
    /// their historical scores.
    #[serde(default = "default_pointing_quality_weight")]
    pub pointing: f64,
}

fn default_pointing_quality_weight() -> f64 {
    0.25
}

fn default_transparency_quality_weight() -> f64 {
    0.15
}

fn default_spatial_quality_weight() -> f64 {
    0.20
}

impl Default for QualityWeights {
    fn default() -> Self {
        Self {
            star_count: 0.30,
            hfr: 0.25,
            eccentricity: 0.10,
            snr: 0.25,
            background: 0.10,
            spatial: default_spatial_quality_weight(),
            transparency: default_transparency_quality_weight(),
            pointing: default_pointing_quality_weight(),
        }
    }
}

impl QualityWeights {
    /// Normalize weights so they sum to 1.0. If all weights are zero, returns defaults.
    pub fn normalized(self) -> Self {
        let sum = self.star_count
            + self.hfr
            + self.eccentricity
            + self.snr
            + self.background
            + self.spatial
            + self.transparency
            + self.pointing;
        if sum < 1e-10 {
            return Self::default();
        }
        if (sum - 1.0).abs() < 1e-10 {
            return self;
        }
        Self {
            star_count: self.star_count / sum,
            hfr: self.hfr / sum,
            eccentricity: self.eccentricity / sum,
            snr: self.snr / sum,
            background: self.background / sum,
            spatial: self.spatial / sum,
            transparency: self.transparency / sum,
            pointing: self.pointing / sum,
        }
    }
}

/// Configurable weights for temporal anomaly detection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemporalWeights {
    pub star_count: f64,
    pub background: f64,
    pub hfr: f64,
    pub snr: f64,
    /// Weight for a rise in the dead-cell fraction relative to the EWMA
    /// baseline. The deviation is the absolute rise (already a fraction of
    /// the frame), not a relative change, since the baseline is often 0.
    #[serde(default = "default_spatial_temporal_weight")]
    pub spatial: f64,
}

fn default_spatial_temporal_weight() -> f64 {
    0.40
}

impl Default for TemporalWeights {
    fn default() -> Self {
        Self {
            star_count: 0.40,
            background: 0.25,
            hfr: 0.20,
            snr: 0.15,
            spatial: default_spatial_temporal_weight(),
        }
    }
}

/// Configuration for the sequence analyzer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequenceAnalyzerConfig {
    pub session_gap_minutes: u64,
    pub min_sequence_length: usize,
    pub ewma_alpha: f64,
    pub quality_weights: QualityWeights,
    #[serde(default)]
    pub penalty_scales: PenaltyScales,
    pub temporal_weights: TemporalWeights,
    pub star_drop_threshold: f64,
    pub bg_rise_threshold: f64,
    pub hfr_rise_threshold: f64,
    pub sudden_change_rate: f64,
    /// Rise in dead-cell fraction over the local baseline that flags a
    /// localized occlusion (absolute fraction of the frame). Clean-frame
    /// jitter stays <= 0.04 across validated nights/filters, so 0.08 leaves
    /// a 2x margin while catching occlusion onset (0.08-0.2).
    #[serde(default = "default_dead_cell_rise_threshold")]
    pub dead_cell_rise_threshold: f64,
    /// Absolute dead-cell fraction above which a frame is considered
    /// occluded regardless of the baseline (half the frame without stars).
    #[serde(default = "default_dead_cell_abs_threshold")]
    pub dead_cell_abs_threshold: f64,
    /// Rise of the per-cell background spread over the local baseline that
    /// flags a stray-light gradient (clean frames stay <= ~0.1; gradients
    /// reach 0.3+ before stars are lost).
    #[serde(default = "default_bg_spread_rise_threshold")]
    pub bg_spread_rise_threshold: f64,
    /// Temporal-anomaly score above which a frame is excluded from the EWMA
    /// baseline update. Without this, a slowly growing occlusion (tree drift
    /// across 20+ frames) gets absorbed into the baseline and stops being
    /// anomalous ("boiling frog"). Set >= 1.0 to disable freezing.
    #[serde(default = "default_baseline_freeze_threshold")]
    pub baseline_freeze_threshold: f64,
    /// Localized-extinction cell fraction above which a frame is classified
    /// as a small passing cloud (photometric evidence: a coherent flux dip
    /// in a patch of matched stars).
    #[serde(default = "default_extinction_cells_threshold")]
    pub extinction_cells_threshold: f64,
    /// Global transparency below which a frame is classified as veiled by
    /// thin cloud (median matched-star flux ratio vs sequence reference).
    #[serde(default = "default_transparency_threshold")]
    pub transparency_threshold: f64,
    /// Star-share drop cell fraction above which a frame is classified as a
    /// small opaque cloud (per-cell temporal baseline).
    #[serde(default = "default_star_drop_cells_threshold")]
    pub star_drop_cells_threshold: f64,
    /// Background-rise cell fraction above which a frame is flagged for
    /// errant light (per-cell temporal baseline, gradient-detrended).
    #[serde(default = "default_bg_rise_cells_threshold")]
    pub bg_rise_cells_threshold: f64,
    /// Static within-frame glow (max positive robust-plane residual as a
    /// fraction of sky) above which a frame is flagged for stray light.
    /// Clean-frame envelope: 0.014-0.021; static haze: 0.030-0.065.
    #[serde(default = "default_bg_glow_threshold")]
    pub bg_glow_threshold: f64,
    /// Maximum consecutive frames the EWMA baselines stay frozen. A run of
    /// anomalous frames longer than this is accepted as a new steady state
    /// (moonrise, light dome) and the baselines re-seed from the current
    /// frame, so a permanent condition change cannot mark the entire rest of
    /// a session anomalous. Occluded frames remain penalized regardless via
    /// the absolute spatial-coverage term.
    #[serde(default = "default_baseline_freeze_max_frames")]
    pub baseline_freeze_max_frames: usize,
    /// Absolute HFR ceiling, in the same units the frames report (pixels).
    /// A frame whose measured HFR exceeds this is recommended for rejection
    /// regardless of sequence context, like N.I.N.A. subframe selection.
    /// `None` (the default) disables the check. A frame without an HFR
    /// measurement is exempt: grading must not punish an image because an
    /// optional scan has not run.
    #[serde(default)]
    pub hfr_reject_above: Option<f64>,
    /// Absolute star-count floor. A frame with fewer measured stars than
    /// this is recommended for rejection regardless of sequence context.
    /// `None` (the default) disables the check; unmeasured frames are exempt.
    #[serde(default)]
    pub star_count_reject_below: Option<f64>,
    /// Which measurement of stars and HFR scoring prefers, for the limits
    /// above and for comparing frames. See [`choose_star_source`].
    #[serde(default)]
    pub star_source: StarSource,
    /// How much warmer than its session a frame's sensor may run before the
    /// frame is condemned, in Celsius. A frame also fails at twice this
    /// above its recorded set point: a healthy cooler in summer holds a few
    /// degrees above target, a cooler that dropped out sits thirty above.
    /// Colder never flags, and a frame without a reading is exempt.
    #[serde(default = "default_sensor_temp_tolerance_c")]
    pub sensor_temp_tolerance_c: f64,
    /// Degrees a frame's solved field rotation may sit from the rest of its
    /// framing segment before it is flagged as rotation skew. Rotators
    /// repeat to a fraction of a degree; two degrees already costs the stack
    /// tens of pixels of overlap at the corners of a large sensor.
    #[serde(default = "default_rotation_skew_tolerance_deg")]
    pub rotation_skew_tolerance_deg: f64,
}

fn default_rotation_skew_tolerance_deg() -> f64 {
    2.0
}

fn default_sensor_temp_tolerance_c() -> f64 {
    10.0
}

fn default_dead_cell_rise_threshold() -> f64 {
    0.08
}

fn default_dead_cell_abs_threshold() -> f64 {
    0.5
}

fn default_bg_spread_rise_threshold() -> f64 {
    0.15
}

fn default_baseline_freeze_threshold() -> f64 {
    0.15
}

fn default_baseline_freeze_max_frames() -> usize {
    15
}

fn default_extinction_cells_threshold() -> f64 {
    0.06
}

fn default_transparency_threshold() -> f64 {
    0.80
}

fn default_star_drop_cells_threshold() -> f64 {
    0.06
}

fn default_bg_rise_cells_threshold() -> f64 {
    0.06
}

fn default_bg_glow_threshold() -> f64 {
    0.025
}

impl Default for SequenceAnalyzerConfig {
    fn default() -> Self {
        Self {
            session_gap_minutes: 60,
            min_sequence_length: 3,
            ewma_alpha: 0.3,
            quality_weights: QualityWeights::default(),
            penalty_scales: PenaltyScales::default(),
            temporal_weights: TemporalWeights::default(),
            star_drop_threshold: 0.25,
            bg_rise_threshold: 0.10,
            hfr_rise_threshold: 0.15,
            sudden_change_rate: 0.15,
            dead_cell_rise_threshold: default_dead_cell_rise_threshold(),
            dead_cell_abs_threshold: default_dead_cell_abs_threshold(),
            bg_spread_rise_threshold: default_bg_spread_rise_threshold(),
            baseline_freeze_threshold: default_baseline_freeze_threshold(),
            baseline_freeze_max_frames: default_baseline_freeze_max_frames(),
            extinction_cells_threshold: default_extinction_cells_threshold(),
            transparency_threshold: default_transparency_threshold(),
            star_drop_cells_threshold: default_star_drop_cells_threshold(),
            bg_rise_cells_threshold: default_bg_rise_cells_threshold(),
            bg_glow_threshold: default_bg_glow_threshold(),
            hfr_reject_above: None,
            star_count_reject_below: None,
            star_source: StarSource::default(),
            sensor_temp_tolerance_c: default_sensor_temp_tolerance_c(),
            rotation_skew_tolerance_deg: default_rotation_skew_tolerance_deg(),
        }
    }
}

impl SequenceAnalyzerConfig {
    /// The configuration as the analyzer will actually use it.
    ///
    /// Every caller-supplied knob is brought into range here, once, so the
    /// score arithmetic and the "is this evidence ignored?" gates read the
    /// same value: a penalty scale is clamped to 0–2 (a non-finite one is the
    /// calibrated 1), and a non-positive or non-finite reject limit means
    /// "off", matching the UI's 0-clears-it convention. Without the clamp a
    /// negative satellite scale gave no score hit yet still produced reject
    /// reasons, because the gate compared the raw field against 0.
    pub fn normalized(mut self) -> Self {
        self.quality_weights = self.quality_weights.normalized();
        self.penalty_scales = self.penalty_scales.normalized();
        self.hfr_reject_above = self
            .hfr_reject_above
            .filter(|limit| limit.is_finite() && *limit > 0.0);
        self.star_count_reject_below = self
            .star_count_reject_below
            .filter(|limit| limit.is_finite() && *limit > 0.0);
        if !(self.sensor_temp_tolerance_c.is_finite() && self.sensor_temp_tolerance_c > 0.0) {
            self.sensor_temp_tolerance_c = default_sensor_temp_tolerance_c();
        }
        if !(self.rotation_skew_tolerance_deg.is_finite() && self.rotation_skew_tolerance_deg > 0.0)
        {
            self.rotation_skew_tolerance_deg = default_rotation_skew_tolerance_deg();
        }
        self
    }
}

#[cfg(test)]
mod tests;
