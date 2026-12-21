//! The import choices the registry stores for each catalog: which frames
//! a run touches and what it does with lights that match no target.

/// Which frames an import run touches.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, ts_rs::TS,
)]
#[serde(rename_all = "snake_case")]
pub enum ImportScope {
    /// Lights and calibration frames alike.
    #[default]
    All,
    /// Only light frames; calibration files are counted and left alone.
    Lights,
    /// Only calibration frames; lights are counted and left alone.
    Calibration,
}

/// What a run does with lights that match no target the catalog has.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, ts_rs::TS,
)]
#[serde(rename_all = "snake_case")]
pub enum NewTargets {
    /// Create projects and targets for them, as an import always has.
    #[default]
    Create,
    /// Leave them out and list them.
    Skip,
    /// Leave them out and list them with their folders, for a person to
    /// review and import with the Import button.
    Ask,
}

/// The start of the description `insert_project` gives every project an
/// import creates. `remove_imported` finds them by it, and a run that does
/// not create targets changes scheduling only in projects that carry it.
pub const IMPORTED_PROJECT_MARKER: &str = "Imported by PSF Guard";
