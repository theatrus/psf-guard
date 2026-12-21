//! The scoring automatic stack builds use: the registry's defaults when
//! they hold values the Scoring control could have saved, otherwise the
//! built-in ones. The server sets them at startup and on each save.

use crate::user_preferences::{
    MAX_HFR_REJECT_LIMIT, MAX_SCORING_PENALTY, MAX_STAR_COUNT_REJECT_LIMIT, SCORING_PENALTY_STEP,
};
use psf_stacking::stacking::StackScoringSettings;
use std::sync::{PoisonError, RwLock};

static CURRENT: RwLock<Option<StackScoringSettings>> = RwLock::new(None);

/// Use the registry's scoring defaults, or the built-in ones when it stores
/// none or values the Scoring control could not have saved.
pub fn configure(stored: Option<&StackScoringSettings>) {
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) =
        stored.and_then(|scoring| usable(*scoring));
}

/// Stored values as they are used: checked, or none with a warning when a
/// hand-edited registry holds values the Scoring control cannot set.
pub fn usable(scoring: StackScoringSettings) -> Option<StackScoringSettings> {
    checked(scoring)
        .inspect_err(|error| {
            tracing::warn!("Registry scoring defaults ignored ({error}); using the built-in values")
        })
        .ok()
}

/// The scoring automatic builds use now.
pub fn current() -> StackScoringSettings {
    CURRENT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .unwrap_or_default()
}

/// Refuse values the Scoring control cannot set: a penalty outside 0–200%
/// or off its 10% steps, a Max HFR outside (0, 100] pixels, or a Min stars
/// that is not a whole number from 1 to 1,000,000. A penalty within float
/// noise of a step is put on it, so 0.30000000000000004 stores as 0.3.
pub fn checked(scoring: StackScoringSettings) -> Result<StackScoringSettings, String> {
    let penalty = |label: &str, value: f64| {
        let steps = value / SCORING_PENALTY_STEP;
        if !value.is_finite()
            || !(0.0..=MAX_SCORING_PENALTY).contains(&value)
            || (steps - steps.round()).abs() > 1e-6
        {
            return Err(format!(
                "the {label} penalty must be from 0% to {}% in steps of {}%",
                MAX_SCORING_PENALTY * 100.0,
                SCORING_PENALTY_STEP * 100.0
            ));
        }
        // Dividing by the steps per whole keeps a tenth exact; adding 0
        // turns -0 into 0, whose bytes every cache key built from it shares.
        Ok(steps.round() / (1.0 / SCORING_PENALTY_STEP).round() + 0.0)
    };
    let hfr_reject_above = match scoring.hfr_reject_above {
        Some(limit) if !(limit.is_finite() && limit > 0.0 && limit <= MAX_HFR_REJECT_LIMIT) => {
            return Err(format!(
                "Max HFR must be above 0 and at most {MAX_HFR_REJECT_LIMIT} pixels, or off"
            ));
        }
        limit => limit,
    };
    let star_count_reject_below = match scoring.star_count_reject_below {
        Some(limit)
            if !(limit.fract() == 0.0
                && limit >= 1.0
                && limit <= MAX_STAR_COUNT_REJECT_LIMIT as f64) =>
        {
            return Err(format!(
                "Min stars must be a whole number from 1 to {MAX_STAR_COUNT_REJECT_LIMIT}, or off"
            ));
        }
        limit => limit,
    };
    Ok(StackScoringSettings {
        penalty_satellite: penalty("satellite trail", scoring.penalty_satellite)?,
        penalty_pointing: penalty("pointing", scoring.penalty_pointing)?,
        penalty_temporal: penalty("temporal", scoring.penalty_temporal)?,
        penalty_hfr_rise: penalty("HFR rise", scoring.penalty_hfr_rise)?,
        penalty_star_loss: penalty("star loss", scoring.penalty_star_loss)?,
        hfr_reject_above,
        star_count_reject_below,
        star_source: scoring.star_source,
    })
}
