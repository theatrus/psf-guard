//! Scoring overrides a request may send: penalty scales and absolute
//! reject limits on top of the calibrated defaults.

use serde::{Deserialize, Serialize};

/// Scoring overrides (penalty scales and absolute reject limits) for
/// endpoints that score without the full sequence query, such as the
/// per-image quality context. The fields mean what the matching fields of
/// the server's `SequenceAnalysisQuery` mean; its `scoring_overrides`
/// converts to this type, so both endpoints apply overrides the same way.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(rename = "PenaltyScaleParams", optional_fields)]
pub struct ScoringOverrideQuery {
    pub penalty_satellite: Option<f64>,
    pub penalty_pointing: Option<f64>,
    pub penalty_temporal: Option<f64>,
    pub penalty_hfr_rise: Option<f64>,
    pub penalty_star_loss: Option<f64>,
    pub hfr_reject_above: Option<f64>,
    pub star_count_reject_below: Option<f64>,
    pub star_source: Option<super::StarSource>,
}

impl ScoringOverrideQuery {
    /// Apply the supplied overrides onto a config; absent fields keep the
    /// calibrated defaults.
    pub fn apply_to(&self, config: &mut super::SequenceAnalyzerConfig) {
        if let Some(scale) = self.penalty_satellite {
            config.penalty_scales.satellite = scale;
        }
        if let Some(scale) = self.penalty_pointing {
            config.penalty_scales.pointing = scale;
        }
        if let Some(scale) = self.penalty_temporal {
            config.penalty_scales.temporal = scale;
        }
        if let Some(scale) = self.penalty_hfr_rise {
            config.penalty_scales.hfr_rise = scale;
        }
        if let Some(scale) = self.penalty_star_loss {
            config.penalty_scales.star_loss = scale;
        }
        if self.hfr_reject_above.is_some() {
            config.hfr_reject_above = self.hfr_reject_above;
        }
        if self.star_count_reject_below.is_some() {
            config.star_count_reject_below = self.star_count_reject_below;
        }
        if let Some(source) = self.star_source {
            config.star_source = source;
        }
    }
}
