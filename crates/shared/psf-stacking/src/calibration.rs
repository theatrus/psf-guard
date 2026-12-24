//! PSF Guard-owned calibration library stored beside Target Scheduler data.
//!
//! The scheduler tables remain untouched. We keep paths and provenance here;
//! raw calibration frames and generated masters stay on disk.
//!
//! This file holds the types the module's parts share. `schema` creates and
//! upgrades the tables, `catalog` imports and lists frames, and `matching`
//! chooses the frames a light takes. `masters` resolves and plans the
//! masters for lights, `master_build` builds one, and `master_records`
//! keeps the catalog's record of each file. `report` and `explain` describe
//! what calibrated a project and a light, and `export` delivers frames with
//! an export.

use crate::frame_headers::FrameMeta;
use serde::Serialize;

pub mod browse;
mod catalog;
mod configure;
mod explain;
mod export;
mod fingerprint;
pub mod flat_groups;
pub mod health;
mod master_build;
mod master_records;
mod masters;
mod matching;
pub mod night;
pub mod overscan;
pub mod project_scope;
mod quality;
mod report;
pub mod rig_filters;
mod rigs;
pub mod rules;
mod schema;
pub mod settings;
mod twins;
pub use health::{
    current_keys as health_keys, project_file_digests as health_file_digests, project_health,
    project_lights, summarize as summarize_health, HealthCode, HealthFinding, HealthLevel,
    HealthLibrary, JudgedLight, KeptHeader, LightFinding, LightResult, NightFilterLights,
    ProjectHealth, ProjectLight, FLAT_CHECK_AGE_DAYS, HEALTH_ALGORITHM_VERSION,
};
pub use night::{
    backfill_frame_sites, backfill_rig_sites, LightNights, NightSource, Nights, RigNight,
    SiteBackfill, SiteBackfillOutcome,
};
pub use rules::{
    rule_book, rules_for_light, rules_for_rig, Check, CheckMode, DarkChoice, ExternalMasterPolicy,
    LightNightSplit, RuleBook, RuleNote, RuleSource, RuleValues, Rules, SetBy, SettingKey,
};
pub use twins::{
    apply_repair as apply_duplicate_repair, apply_repair_with as apply_duplicate_repair_with,
    duplicate_snapshot, plan_repair as plan_duplicate_repair,
    plan_repair_checked as plan_duplicate_repair_checked, repair_lock, repair_lock_path,
    CheckStage, Checking, DuplicateReport, DuplicateSnapshot, FileAccess, InvalidatedMaster,
    RepairError, RepairLock, RepairLockError, RepairOutcome, Stopped, TwinGroup, TwinMember,
};
/// Synthetic frames for tests elsewhere in the crate.
#[cfg(test)]
pub mod test_frames {
    pub use crate::test_support::{noise, write_frame, write_frame_with};
}
pub use catalog::{
    clear_generated_masters, forget_frame, forget_frames, frame_summaries,
    import_calibration_frames, library_details, library_summary, set_frames_validity, sync_library,
};
pub use configure::{
    complete_dark_frames, configure, configure_complete_dark_frames, configure_dark_choice,
    configure_dark_reach, configure_exclude_uncalibrated, configure_external_master_policy,
    configure_flat_max_age, configure_flat_star_masking, configure_rotation_tolerance, dark_choice,
    dark_reach_days, exclude_uncalibrated_enabled, external_master_policy, flat_max_age_days,
    flat_star_masking_enabled,
};
pub use explain::{
    explain_calibration, offered_flat_changes, CalibrationExplanation, ExplainedLight,
    ExplainedRules, FrameSpan, KeptOutFrame, KindExplanation, MeasuredAlike, NightFrames,
    RefusedFrames, SuspectFrame,
};
pub use export::{
    delivery_selection, export_destinations, export_destinations_with, flat_session_label,
    remap_missing_sources, DarkSet, ExportCalibration, FlatChoice, FlatSet, FLAT_FILES_NOT_FOUND,
};
pub use fingerprint::{known_calibration_fingerprints, selection_hash, source_fingerprint};
pub use master_records::{
    master_catalog_rebuilds, note_master_used, recorded_master_files, rewrite_master_paths,
    RecordedMasterFile,
};
pub use masters::{
    light_match_tolerances, light_match_tolerances_at, resolve_or_build_master_plan,
    resolve_or_build_master_plan_with_options, resolve_or_build_masters,
    resolve_or_build_masters_for_group, CalibrationPlan, CalibrationPlanOptions,
    CalibrationSession, MasterBuildProgress, MasterBuildStage, MasterBuildWatch, MasterRecipe,
};
pub use matching::{
    calibration_gap, calibration_gaps, library_light, master_input_counts, nearest_master_flat_at,
    select_for_light, selection_fingerprint, selection_fingerprint_with_masking, CalibrationGap,
    GapJudge, LibrarySnapshot, LightMatcher,
};
pub use quality::{
    describe_finding, grade_library, measure_and_grade, measure_frame, measure_frames,
    pending_measurements, quality_counts, set_overrides, FlatSetVerdict, FrameGrade,
    FrameMeasurement, GradeOutcome, MeasureOutcome, PendingFrame, QualityCounts, QualityOverride,
    StoredMeasurement, THIN_MASTER_FRAMES,
};
pub use report::{
    catalog_night_boundary, project_calibration_gaps, project_calibration_report,
    CalibrationKindSummary, CalibrationNightFilter, CalibrationNightReport, ExternalMasterNote,
    FlatNearMiss, FlatsNotUsed, ProjectCalibrationGaps, ProjectCalibrationReport,
    UncalibratedLight,
};
pub use rigs::{known_rigs, note_light_rig, rig_label, rig_listing, KnownRig, RigListing};
pub use schema::{
    backfill_readout_mode_names, backfill_readout_mode_names_in_steps, ensure_schema,
    migrate_existing, pending_readout_modes, record_readout_modes, schema_exists,
    schema_supports_current_reads, HeaderBackfillOutcome,
};

/// Shape of PSF Guard's own tables inside a scheduler catalog.
///
/// Bump this whenever those tables change, and add the step that gets an
/// older catalog here to [`MIGRATIONS`]. A catalog is upgraded in place when
/// it is opened; see [`migrate_existing`].
///
/// 1: the original calibration library.
/// 2: `psf_guard_calibration_frame.rotation`, so a flat only matches a light
///    shot at the same rotator angle.
/// 4: `psf_guard_calibration_frame.valid_direction`, so a frame can be
///    marked usable only for lights captured after it (a set shot after an
///    optics change or cleaning) or only before it. NULL keeps the old
///    behavior: usable in both directions.
/// 5: `psf_guard_calibration_frame.readout_mode_name`, the readout mode as
///    N.I.N.A. spells it. The integer column stays empty on such rigs, so
///    without the name two modes of one camera matched each other's frames.
/// 6: formerly read that name off the files at open; now a no-op, the
///    names are filled after startup by [`backfill_readout_mode_names`].
/// 7: `psf_guard_calibration_frame.is_master`, so a master built by other
///    software (PixInsight's WBPP, Siril) is used as a master rather than
///    integrated as if it were one raw frame.
/// 8: that flag set from `image_type_raw` for rows that predate the column.
/// 9: `dark_level`, `dark_level_sigma` and `stray_light` on
///    `psf_guard_calibration_frame`: each dark's measured level and the
///    library-health verdict that keeps a dark which caught stray light out
///    of masters and exports. NULL means not measured, or healthy.
///    Later, still at 9: `psf_guard_calibration_frame_quality`, one row per
///    frame with its measurement, its grade and a person's choice (see
///    [`quality`]).
///
/// A new table, or a new column on a table older builds do not read, needs
/// no bump: an older build ignores what it does not know. A bump costs
/// more than it looks. 0.11.0 refuses to import into, sync into or record
/// masters in a catalog whose version is above its own, and one catalog is
/// often opened by more than one build at once. So the grade table is
/// created idempotently by rung 9, and any column it gains later goes in
/// with [`add_column_if_missing`] in the same rung.
pub const CALIBRATION_SCHEMA_VERSION: i64 = 9;
// 2: flat masters suppress defective pixels spatially after integration.
/// Version 3: masters preserve sensor, optics, exposure and capture-time
/// metadata (seiza-stacking 0.11.1). Masters written before that carry no
/// TELESCOP or FOCALLEN, which weakens validation and later matching to
/// "nothing recorded, nothing to check" — so they rebuild once.
/// A flat master built before the flat-set check (see [`build_master`]) is
/// invalidated by its record lacking a judgement rather than by this number,
/// so bias and dark masters stay put when the check arrives.
pub const MASTER_CACHE_VERSION: u32 = 3;
pub use seiza_calibration::library::{
    CalibrationFrame, CalibrationKind, CalibrationSelection, LibraryKinds, ValidDirection,
    DEFAULT_COMPLETE_DARK_FRAMES, DEFAULT_DARK_REACH_DAYS, DEFAULT_FLAT_MAX_AGE_DAYS,
    MAX_MASTER_FRAMES, MIN_MASTER_FRAMES,
};

/// How many frames of each kind a master built for one light would take.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct CalibrationInputCounts {
    pub bias: usize,
    pub dark: usize,
    pub dark_flat: usize,
    pub flat: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CalibrationImportOutcome {
    pub imported: usize,
    pub updated: usize,
    pub skipped_existing: usize,
    /// Of those skipped, files that are a second copy of a frame the catalog
    /// records at another path.
    pub twins: usize,
    pub bias: usize,
    pub dark: usize,
    pub dark_flat: usize,
    pub flat: usize,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CalibrationRigSummary {
    pub rig_uuid: String,
    pub name: String,
    pub profile_id: Option<String>,
    /// Every N.I.N.A. profile whose frames went into this rig, so a view
    /// can find the rigs of a project from the project's profile.
    pub profile_ids: Vec<String>,
    pub telescope: Option<String>,
    pub camera: Option<String>,
    pub frame_count: usize,
    pub bias: usize,
    pub dark: usize,
    pub dark_flat: usize,
    pub flat: usize,
    pub oldest_at: Option<i64>,
    pub newest_at: Option<i64>,
    /// The rig's clock over time ([`night::clock_runs`]): the clock its
    /// frames' and masters' times read on.
    pub clock: Vec<night::ClockRun>,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CalibrationLibrarySummary {
    pub schema_version: i64,
    pub frame_count: usize,
    pub master_count: usize,
    pub rigs: Vec<CalibrationRigSummary>,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CalibrationFrameSummary {
    pub frame_uuid: String,
    pub rig_uuid: String,
    pub kind: CalibrationKind,
    pub source_path: String,
    pub source_exists: bool,
    pub captured_at: Option<i64>,
    pub camera: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub binning_x: Option<i64>,
    pub binning_y: Option<i64>,
    pub gain: Option<i64>,
    pub offset: Option<i64>,
    pub readout_mode: Option<i64>,
    pub readout_mode_name: Option<String>,
    pub is_master: bool,
    pub bayer_pattern: Option<String>,
    pub exposure_s: Option<f64>,
    pub camera_temp: Option<f64>,
    pub filter: Option<String>,
    pub focal_length_mm: Option<f64>,
    /// Rotator angle in degrees at capture, when the rig recorded one.
    pub rotation: Option<f64>,
    /// User-set validity boundary; absent means both directions.
    pub valid_direction: Option<ValidDirection>,
    /// Median level of a raw dark or dark-flat, once measured.
    pub dark_level: Option<f64>,
    /// Spread of that dark's pixels around the median, measured with it.
    pub dark_level_sigma: Option<f64>,
    /// The stray-light mark on a dark whose level sits well above its peers.
    pub stray_light: Option<String>,
    /// The frame's grade, its main finding and a person's choice.
    #[serde(flatten)]
    pub quality: FrameGrade,
    /// Why the frame stays out of masters and exports, when it does.
    pub kept_out: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CalibrationLibraryDetails {
    pub summary: CalibrationLibrarySummary,
    pub frames: Vec<CalibrationFrameSummary>,
    /// Where this catalog's nights split, in seconds after 00:00 UTC, so the
    /// library groups frames by night as the server does.
    pub night_boundary_seconds: i64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CalibrationMutationOutcome {
    pub frames_removed: usize,
    pub masters_removed: usize,
}

#[derive(Debug, Clone, Default)]
pub struct CalibrationSyncCounts {
    pub inserted: usize,
    pub updated: usize,
    pub unchanged: usize,
    /// Source rows left out: frames a repair here merged into another row.
    pub skipped: usize,
}

#[derive(Debug, Clone, Default)]
pub struct CalibrationSyncOutcome {
    pub rigs: CalibrationSyncCounts,
    pub rig_bindings: CalibrationSyncCounts,
    pub frames: CalibrationSyncCounts,
    /// Grade rows: measurements, grades and a person's choices.
    pub quality: CalibrationSyncCounts,
    /// The choices among those rows that a sync changes. Each one changes
    /// which frames the destination's masters are built from.
    pub choices: CalibrationChoiceCounts,
    /// Rows the destination held that the source's repair had merged, now
    /// merged here too, and the masters built from them that go.
    pub merged_rows: usize,
    pub merged_masters: usize,
}

/// Frames whose keep-out or use-anyway choice a sync sets or clears.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CalibrationChoiceCounts {
    /// Now kept out by hand.
    pub kept_out: usize,
    /// Now used whatever their grade.
    pub used_anyway: usize,
    /// Choices taken away, leaving the grade to decide.
    pub cleared: usize,
    /// Splits and joins of flat groups set or reset.
    pub flat_groups: usize,
    /// Lights whose side of a flat change, or group, was set or reset.
    pub flat_lights: usize,
}

impl CalibrationChoiceCounts {
    pub fn total(&self) -> usize {
        self.kept_out + self.used_anyway + self.cleared + self.flat_groups + self.flat_lights
    }
}

/// How a stack asks for calibration. `Auto` applies every master that can be
/// built and refuses combinations that would damage the result (a flat with
/// no bias or dark master). `On` applies whatever can be built, including the
/// combinations `Auto` refuses. `Off` stacks the raw lights.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CalibrationMode {
    #[default]
    Auto,
    On,
    Off,
}

impl CalibrationMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::On => "on",
            Self::Off => "off",
        }
    }
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AppliedCalibration {
    /// The mode the resolution ran under. Recorded so consumers that must
    /// reproduce a build — the source-frame search — resolve the same way,
    /// and so the UI can mark a stack stale when the preference changes.
    /// Artifacts recorded before this field existed were built in `Auto`.
    #[serde(default)]
    pub mode: CalibrationMode,
    #[cfg_attr(
        feature = "ts",
        ts(type = "'none' | 'matching' | 'incomplete' | 'applied' | 'off'")
    )]
    pub state: String,
    pub bias_frames: usize,
    pub dark_frames: usize,
    pub dark_flat_frames: usize,
    pub flat_frames: usize,
    pub bias_master: Option<String>,
    pub dark_master: Option<String>,
    pub dark_flat_master: Option<String>,
    pub flat_master: Option<String>,
    pub warning: Option<String>,
    pub fingerprint: String,
    /// The masters that actually applied (labels or "none" per kind). The
    /// selection `fingerprint` is computed before any build; this records
    /// the build outcome, so calibration-sensitive consumers can detect a
    /// degraded or recovered build behind an identical selection.
    #[serde(default)]
    pub masters_signature: String,
    /// The pedestal subtracted before flat division when the library holds
    /// no bias or dark master, fitted from the lights themselves. `None`
    /// when calibration used measured masters (or none at all).
    #[serde(default)]
    pub estimated_pedestal_adu: Option<f32>,
    /// How many calibration sessions the group's lights partitioned into.
    /// Multi-night stacks calibrate each session with its own masters. Zero
    /// on records written before sessions existed (single-session builds).
    #[serde(default)]
    pub sessions: usize,
    /// Per-session identity, in a stable order. The source-frame search
    /// pins each session's fitted pedestal from here instead of re-fitting
    /// it from a different sample of lights.
    #[serde(default)]
    pub session_details: Vec<CalibrationSessionDetail>,
}

/// One calibration session of a stack group, as recorded on the artifact.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CalibrationSessionDetail {
    /// The session's selection fingerprint.
    pub fingerprint: String,
    /// The masters the session actually applied.
    pub masters_signature: String,
    /// The fitted pedestal the session's flat divided under, when one was.
    #[serde(default)]
    pub estimated_pedestal_adu: Option<f32>,
    /// How many of the group's lights calibrate in this session.
    pub lights: usize,
}

impl AppliedCalibration {
    /// What was applied to the frames of a stack fused from several, each
    /// with the calibration it was built with and its number of frames. The
    /// sessions are those of all of them in turn; the master of each kind
    /// is the first stack's.
    pub fn of_fused(stacks: &[(&Self, usize)]) -> Self {
        let Some((first, _)) = stacks.first() else {
            return Self::default();
        };
        let sum = |count: fn(&Self) -> usize| stacks.iter().map(|(each, _)| count(each)).sum();
        let mut warnings: Vec<&str> = Vec::new();
        let mut sessions = Vec::new();
        for (each, frames) in stacks {
            if let Some(warning) = each.warning.as_deref()
                && !warnings.contains(&warning)
            {
                warnings.push(warning);
            }
            if each.session_details.is_empty() {
                sessions.push(CalibrationSessionDetail {
                    fingerprint: each.fingerprint.clone(),
                    masters_signature: each.masters_signature.clone(),
                    estimated_pedestal_adu: each.estimated_pedestal_adu,
                    lights: *frames,
                });
            } else {
                sessions.extend(each.session_details.iter().cloned());
            }
        }
        Self {
            state: if stacks.iter().all(|(each, _)| each.state == first.state) {
                first.state.clone()
            } else {
                "incomplete".into()
            },
            bias_frames: sum(|each| each.bias_frames),
            dark_frames: sum(|each| each.dark_frames),
            dark_flat_frames: sum(|each| each.dark_flat_frames),
            flat_frames: sum(|each| each.flat_frames),
            warning: (!warnings.is_empty()).then(|| warnings.join(". ")),
            sessions: sessions.len(),
            session_details: sessions,
            ..(*first).clone()
        }
    }
}

impl Default for AppliedCalibration {
    fn default() -> Self {
        Self {
            mode: CalibrationMode::Auto,
            state: "none".into(),
            bias_frames: 0,
            dark_frames: 0,
            dark_flat_frames: 0,
            flat_frames: 0,
            bias_master: None,
            dark_master: None,
            dark_flat_master: None,
            flat_master: None,
            warning: None,
            fingerprint: "none".into(),
            masters_signature: "bias=none;dark=none;dark_flat=none;flat=none".into(),
            estimated_pedestal_adu: None,
            sessions: 0,
            session_details: Vec::new(),
        }
    }
}

pub fn kind_from_meta(meta: &FrameMeta) -> Option<CalibrationKind> {
    let value = meta.image_type.as_deref()?.trim().to_ascii_uppercase();
    if value.contains("DARKFLAT")
        || value.contains("DARK FLAT")
        || value.contains("FLATDARK")
        || value.contains("FLAT DARK")
    {
        Some(CalibrationKind::DarkFlat)
    } else if value.contains("BIAS") || value.contains("OFFSET") {
        Some(CalibrationKind::Bias)
    } else if value.contains("DARK") {
        Some(CalibrationKind::Dark)
    } else if value.contains("FLAT") {
        Some(CalibrationKind::Flat)
    } else {
        None
    }
}

/// The imaging night a timestamp belongs to, for nights that split
/// `boundary` seconds after 00:00 UTC: a rig's local noon for its
/// calibration frames ([`Nights`]), the catalog's quiet hours for lights
/// ([`crate::hosted::night_boundary`]). Seiza's, so the
/// desktop apps name nights as this server does.
pub use seiza_calibration::library::night_of;

#[cfg(test)]
pub mod tests;
