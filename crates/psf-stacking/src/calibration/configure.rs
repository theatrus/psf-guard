//! The server's calibration settings, as matching and master builds read
//! them.

use super::{
    overscan, rig_filters, rule_book, rules, DarkChoice, ExternalMasterPolicy, RuleBook,
    MIN_MASTER_FRAMES,
};
use std::sync::atomic::{AtomicBool, Ordering};

static FLAT_STAR_MASKING: AtomicBool = AtomicBool::new(false);
/// Whether stacks leave out lights that cannot be calibrated; off unless a
/// person turns it on.
static EXCLUDE_UNCALIBRATED: AtomicBool = AtomicBool::new(false);

/// Apply the calibration settings a person chose; `None` restores every
/// default.
pub fn configure(settings: Option<&crate::calibration::settings::CalibrationSettings>) {
    let book = match settings {
        Some(settings) => RuleBook::new(
            settings.rules.clone(),
            settings
                .rigs
                .iter()
                .map(|(uuid, rig)| {
                    (
                        uuid.clone(),
                        rules::RigLayer {
                            name: rig.name.clone(),
                            values: rig.rules.clone(),
                        },
                    )
                })
                .collect(),
        ),
        None => RuleBook::default(),
    };
    rules::set_rule_book(book);
    overscan::configure(
        settings
            .map(|settings| settings.overscan.clone())
            .unwrap_or_default(),
    );
    rig_filters::configure(
        settings
            .map(|settings| settings.filters.clone())
            .unwrap_or_default(),
    );
    configure_flat_star_masking(
        settings
            .and_then(|settings| settings.flat_star_masking)
            .unwrap_or(false),
    );
    configure_exclude_uncalibrated(
        settings
            .and_then(|settings| settings.exclude_uncalibrated)
            .unwrap_or(false),
    );
}

/// Set the default for new calibration plans; already-running plans keep
/// their captured value and content-addressed master identity.
pub fn configure_flat_star_masking(enabled: bool) {
    FLAT_STAR_MASKING.store(enabled, Ordering::Relaxed);
}

pub fn flat_star_masking_enabled() -> bool {
    FLAT_STAR_MASKING.load(Ordering::Relaxed)
}

/// Choose whether stacks leave out lights [`calibration_gap`] names.
pub fn configure_exclude_uncalibrated(enabled: bool) {
    EXCLUDE_UNCALIBRATED.store(enabled, Ordering::Relaxed);
}

pub fn exclude_uncalibrated_enabled() -> bool {
    EXCLUDE_UNCALIBRATED.load(Ordering::Relaxed)
}

/// Set or clear one setting of the server's layer, keeping every rig's.
fn configure_global(key: &str, value: Option<serde_json::Value>) {
    rules::edit_global(|values| match value {
        Some(value) => {
            values.insert(key.to_string(), value);
        }
        None => {
            values.remove(key);
        }
    });
}

/// Choose which darks every dark master starts from, for rigs without a
/// choice of their own. `None` keeps the default, [`DarkChoice::Complete`].
pub fn configure_dark_choice(choice: Option<DarkChoice>) {
    configure_global(
        "dark_choice",
        choice.map(|choice| serde_json::json!(choice)),
    );
}

/// The server's dark choice; a rig may have its own ([`Rules::dark_choice`]).
pub fn dark_choice() -> DarkChoice {
    rule_book().global().dark_choice
}

/// Choose how external masters are used, for rigs without a choice of
/// their own. `None` keeps the default, [`ExternalMasterPolicy::Prefer`].
pub fn configure_external_master_policy(policy: Option<ExternalMasterPolicy>) {
    configure_global(
        "external_masters",
        policy.map(|policy| serde_json::json!(policy.as_str())),
    );
}

/// The server's policy; a rig may have its own ([`Rules::external_masters`]).
pub fn external_master_policy() -> ExternalMasterPolicy {
    rule_book().global().external_masters
}

/// Override the rotator-angle tolerance for every rig without one of its
/// own. `None` keeps the library default.
pub fn configure_rotation_tolerance(degrees: Option<f64>) {
    match degrees {
        Some(value) if value.is_finite() && value >= 0.0 => {
            configure_global("rotation_tolerance_deg", Some(serde_json::json!(value)))
        }
        Some(other) => {
            tracing::warn!("ignoring rotation tolerance {other}: not a non-negative number");
        }
        None => configure_global("rotation_tolerance_deg", None),
    }
}

/// Override how far from a light a dark may have been shot. `None` keeps
/// [`DEFAULT_DARK_REACH_DAYS`].
pub fn configure_dark_reach(days: Option<f64>) {
    match days {
        Some(value) if value.is_finite() && value > 0.0 => {
            configure_global("dark_reach_days", Some(serde_json::json!(value)))
        }
        Some(other) => {
            tracing::warn!("ignoring dark reach {other}: not a positive number of days");
        }
        None => configure_global("dark_reach_days", None),
    }
}

/// Override how far from a light its flats may have been shot before the
/// light cannot be calibrated. `None` keeps [`DEFAULT_FLAT_MAX_AGE_DAYS`];
/// zero lifts the limit.
pub fn configure_flat_max_age(days: Option<f64>) {
    match days {
        Some(value) if value.is_finite() && value >= 0.0 => {
            configure_global("flat_max_age_days", Some(serde_json::json!(value)))
        }
        Some(other) => {
            tracing::warn!("ignoring flat age limit {other}: not a non-negative number of days");
        }
        None => configure_global("flat_max_age_days", None),
    }
}

/// The server's flat age limit in days, infinite when lifted; a rig may
/// have its own ([`Rules::flat_max_age_days`]).
pub fn flat_max_age_days() -> f64 {
    rule_book().global().flat_max_age_days
}

/// How many darks from one night make a master on their own. `None` keeps
/// [`DEFAULT_COMPLETE_DARK_FRAMES`]; values below the smallest master are
/// raised to it.
pub fn configure_complete_dark_frames(frames: Option<usize>) {
    configure_global(
        "complete_dark_frames",
        frames.map(|frames| serde_json::json!(frames.max(MIN_MASTER_FRAMES))),
    );
}

/// The server's complete night; a rig may have its own
/// ([`Rules::complete_dark_frames`]).
pub fn complete_dark_frames() -> usize {
    rule_book().global().complete_dark_frames
}

/// The server's dark reach in days; a rig may have its own
/// ([`Rules::dark_reach_days`]).
pub fn dark_reach_days() -> f64 {
    rule_book().global().dark_reach_days
}
