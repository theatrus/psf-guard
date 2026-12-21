//! The calibration settings a person saves: the tunable checks for every rig
//! and for each rig, each camera's overscan geometry and each rig's filters. PSF
//! Guard keeps them in its database registry.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How far apart two readings may sit and still calibrate each other.
///
/// Lives beside the registry's astrometry settings rather than in the server TOML for
/// the same reason: it is a property of the person's rig, not of one
/// deployment, and the settings panel — served identically in browser and
/// desktop modes — is where they will reach for it when a flat is refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CalibrationSettings {
    /// The tunable checks, key to value, for every rig without a value of
    /// its own: `rotation_tolerance_deg`, `dark_reach_days`,
    /// `check_no_flat`, `grade_flat_dim` and the rest of
    /// [`crate::calibration::rules::fields`]. Kept flat beside the other
    /// keys, so the keys older builds know (`rotation_tolerance_deg`,
    /// `external_masters`, `dark_reach_days`, `complete_dark_frames`,
    /// `dark_choice`, `flat_max_age_days`) stay where they read them. An
    /// absent key uses the default; a value this build cannot read is kept
    /// and reads as absent.
    #[serde(flatten)]
    pub rules: crate::calibration::RuleValues,
    /// Mask stars in raw flats before integration. Absent means disabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flat_star_masking: Option<bool>,
    /// Stacks leave out lights that cannot be calibrated. Absent means off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude_uncalibrated: Option<bool>,
    /// Each rig's own values, by the calibration library's rig UUID (see
    /// [`crate::calibration::rules::light_rig_uuid`]). A rig's value beats
    /// the global one, which beats the default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rigs: BTreeMap<String, RigCalibrationSettings>,
    /// Each rig's overscan geometry, by rig UUID. Kept apart from
    /// [`Self::rigs`] because it is not a tunable check that inherits: it
    /// describes the camera's readout, and applies to every frame from that
    /// camera at that size and binning (see [`crate::calibration::overscan`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overscan: BTreeMap<String, crate::calibration::overscan::RigOverscan>,
    /// The filters each rig's images are taken through, by rig UUID (see
    /// [`crate::calibration::rig_filters`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub filters: BTreeMap<String, crate::calibration::rig_filters::RigFilters>,
}

/// One rig's own calibration values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RigCalibrationSettings {
    /// What the rig was called when its values were saved, to name it when
    /// no open catalog holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Key to value, as [`CalibrationSettings::rules`]; absent inherits.
    #[serde(flatten)]
    pub rules: crate::calibration::RuleValues,
}
