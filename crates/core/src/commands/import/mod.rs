//! Import folders of FITS light frames into a Target Scheduler database.
//!
//! Works with `psf_stacking::ts_schema` (create a brand-new DB) or against any
//! existing v22+ scheduler database. Frames are grouped into projects /
//! targets / exposure plans by `grouping::build_plan`; every inserted row
//! carries a fresh GUID exactly as the plugin writes them (TS 5, schema v22+).
//!
//! Import is header-only and fast: `gradingStatus` starts Pending and star /
//! quality metrics are intentionally absent from the metadata JSON (readers
//! treat missing keys as None). Database-wide quality analysis is a separate,
//! on-demand background job; imports may queue it but never wait for it. Once
//! that scan has measured a frame, it fills `DetectedStars` and `HFR` into
//! the metadata (missing keys only — see `fill_missing_star_metadata` in the
//! server handlers), so imported rows end up with the same star metadata a
//! N.I.N.A. catalog carries.
//!
//! Idempotency: a frame whose basename already appears in any
//! `acquiredimage.metadata` FileName is skipped, so re-running an import on a
//! folder that gained new subs only adds the new ones.

pub mod grouping;
pub use psf_stacking::frame_headers as headers;
pub mod scan_rules;
pub mod wbpp_masters;

use anyhow::{bail, Context, Result};
use chrono::TimeZone;
use grouping::{build_plan, ImportPlan, TemplateKey, DEFAULT_TIME_GAP_DAYS};
use headers::FrameMeta;
use psf_stacking::ts_schema::new_guid;
use rayon::prelude::*;
use rusqlite::{params, Connection, TransactionBehavior};
use scan_rules::{LeftOutReason, LightFilter, PathFilter, ScanRuleReport, WalkRootSkip};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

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

#[derive(Debug, Clone)]
pub struct ImportOptions {
    /// Gap between consecutive frames (same rig) that starts a new project.
    pub time_gap_days: f64,
    /// Profile to attach imported rows to. Defaults to the database's single
    /// existing profile, or a freshly created one.
    pub profile_id: Option<String>,
    /// Build the plan and run every insert, then roll the transaction back.
    pub dry_run: bool,
    /// Attach frames to EXISTING targets (matched by name, then by
    /// coordinates) instead of synthesizing new structure for them. New
    /// projects/targets are only created for frames nothing matches. This is
    /// what keeps an import into a real scheduler database from duplicating
    /// its projects — disable only for deliberate ground-zero imports.
    pub attach_existing: bool,
    /// Coordinate-match radius for attaching to an existing target, in
    /// degrees of angular separation.
    pub match_radius_deg: f64,
    /// Attach a frame whose OBJECT matches no target name to the nearest
    /// target within `match_radius_deg`, including a frame with no OBJECT.
    /// On by default; a database's scan rules can turn it off, leaving an
    /// exact name match as the only way to attach.
    pub match_by_position: bool,
    /// Which frame kinds this run imports.
    pub scope: ImportScope,
    /// Leave processing output out of the catalog: calibration masters, and
    /// calibrated or registered copies that pairing does not take. Off by
    /// default, so external masters reach the calibration library, but a
    /// sweep over a processing tree can opt in. Stacks are left out either
    /// way; see [`ImportOutcome::skipped_stacks`]. WBPP master lights are
    /// found either way; see [`ImportOutcome::wbpp_masters`].
    pub skip_processed: bool,
    /// Pair calibrated and registered copies with the light they were made
    /// from instead of cataloguing them as lights of their own (see
    /// `docs/design/calibrated-subs.md`). A calibrated copy with no raw
    /// light becomes the light, and a raw that arrives later takes that row
    /// over. On by default; a database can turn it off.
    pub pair_derivatives: bool,
    /// Take lights whose telescope (or camera, when no telescope is named)
    /// matches none of the rigs the catalog has recorded. Off by default: a
    /// frame from another rig in
    /// this catalog's folders is a filing mistake far more often than a
    /// new camera, and once it is in it looks like a night this rig never
    /// had. A catalog that has recorded no rig yet accepts everything and
    /// learns its rig from what it accepts.
    pub accept_other_rigs: bool,
    /// Drop files the catalog already has before reading any header: lights
    /// by basename, calibration frames by path and fingerprint. An
    /// automatic run sets this so a folder of thousands of known frames
    /// costs a directory walk and one query, not a header read per file.
    pub only_new: bool,
    /// The database's light filters: frames that would become lights but
    /// fail one are left out and counted by reason.
    pub light_filter: LightFilter,
    /// Create structure for lights that match no existing target, or leave
    /// them out. Only an automatic run asks for anything but `Create`.
    pub new_targets: NewTargets,
    /// Import a light whose file name a removed frame had: a project
    /// deletion's or a removed reject's. Off by default. An upload turns it
    /// on once the capture time shows a different frame with that name.
    pub admit_removed_names: bool,
    /// Tells whether a catalogued light's file can be found. With it, a new
    /// light that is a renamed copy of a light whose file is gone takes
    /// that light's row instead of becoming a second one (see
    /// [`crate::renamed_lights::relink_renamed`]). Only a run that walked
    /// every image folder of the database sets it: a folder it did not walk
    /// would make files there look gone.
    pub find_files: Option<crate::renamed_lights::FileFinder>,
}

pub const DEFAULT_MATCH_RADIUS_DEG: f64 = 0.5;

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            time_gap_days: DEFAULT_TIME_GAP_DAYS,
            profile_id: None,
            dry_run: false,
            attach_existing: true,
            match_radius_deg: DEFAULT_MATCH_RADIUS_DEG,
            match_by_position: true,
            scope: ImportScope::default(),
            skip_processed: false,
            pair_derivatives: true,
            accept_other_rigs: false,
            only_new: false,
            light_filter: LightFilter::default(),
            new_targets: NewTargets::default(),
            admit_removed_names: false,
            find_files: None,
        }
    }
}

/// Files the catalog already holds, so a caller can drop them before the
/// header scan. A light is known by its basename; a calibration frame by its
/// canonical path with an unchanged fingerprint. Both are the same tests
/// `import_frames` applies afterwards, so dropping a file here changes the
/// count of headers read, not what the run imports.
pub fn known_files(conn: &Connection, files: &[PathBuf]) -> Result<HashSet<PathBuf>> {
    let candidate_basenames: HashSet<String> = files
        .iter()
        .filter_map(|path| path.file_name())
        .map(|name| name.to_string_lossy().to_lowercase())
        .collect();
    let mut existing = existing_basenames(conn, &candidate_basenames, true)?;
    existing.extend(crate::frame_derivatives::recorded_file_names(conn)?);
    let calibration = psf_stacking::calibration::known_calibration_fingerprints(conn)?;
    let mut known = HashSet::new();
    for path in files {
        let basename = path
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if existing.contains(&basename) {
            known.insert(path.clone());
            continue;
        }
        if !calibration.is_empty() {
            let (source_path, fingerprint) = psf_stacking::calibration::source_fingerprint(path);
            if calibration.get(&source_path) == Some(&fingerprint) {
                known.insert(path.clone());
            }
        }
    }
    Ok(known)
}

/// Frames from one rig the catalog does not know, left out of a run.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(rename = "ImportOtherRigSummary")]
pub struct OtherRigSummary {
    /// "SpaceCat61 · ZWO ASI2600MM Pro", as the frames named it.
    pub rig: String,
    pub frames: usize,
    /// One of the files, so the operator can find the batch.
    pub example: String,
}

/// Lights left out by one of the database's light filters.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(rename = "ImportLeftOutSummary")]
pub struct LeftOutSummary {
    pub reason: LeftOutReason,
    pub frames: usize,
    /// One of the files, so the operator can find the batch.
    pub example: String,
}

/// Lights of one target name that match no target in the catalog, left out
/// because the run does not create new ones.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(rename = "ImportUnmatchedSummary")]
pub struct UnmatchedSummary {
    /// The frames' OBJECT; absent when they have none.
    pub target: Option<String>,
    pub frames: usize,
    /// The folders holding them, so a person can review and import them.
    pub folders: Vec<String>,
}

/// The start of the description `insert_project` gives every project an
/// import creates. `remove_imported` finds them by it, and a run that does
/// not create targets changes scheduling only in projects that carry it.
pub const IMPORTED_PROJECT_MARKER: &str = "Imported by PSF Guard";

/// Lights for an existing target in a project PSF Guard did not create,
/// left out because the target has no exposure plan for their template and
/// exposure, and the run does not add one there.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(rename = "ImportUnplannedSummary")]
pub struct UnplannedSummary {
    pub project: String,
    pub target: String,
    pub filter: Option<String>,
    pub exposure_s: Option<f64>,
    pub frames: usize,
    /// The folders holding them, so a person can review and import them.
    pub folders: Vec<String>,
}

/// Per-project report line.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(rename = "ImportProjectSummary")]
pub struct ProjectSummary {
    pub name: String,
    pub targets: usize,
    pub frames: usize,
}

/// One existing target that received attached frames.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(rename = "ImportAttachSummary")]
pub struct AttachSummary {
    pub project: String,
    pub target: String,
    pub frames: usize,
    /// `name` or `coordinates` — how the match was made.
    pub matched_by: String,
    /// Exposure plans this run adds to the target.
    pub plans_created: usize,
    /// Existing plans of the target whose acquired count this run raises.
    pub plans_raised: usize,
}

#[derive(Debug, Default, Clone, serde::Serialize, ts_rs::TS)]
pub struct ImportOutcome {
    pub scanned: usize,
    pub unreadable: usize,
    pub non_light: usize,
    /// Processing artifacts (masters, calibrated/registered intermediates)
    /// left out of the catalog.
    #[serde(default)]
    pub skipped_processed: usize,
    /// Stacks left out: an integration that is not a calibration master is
    /// never a light.
    #[serde(default)]
    pub skipped_stacks: usize,
    /// Master lights WBPP wrote, with the target each belongs to. They are
    /// stacks, not lights: the server takes each one with a target in as a
    /// WBPP stack after the import.
    #[serde(default)]
    pub wbpp_masters: Vec<wbpp_masters::WbppMasterPlan>,
    /// Other versions of those masters (drizzled or uncropped) left out:
    /// one master per filter and exposure is taken from each run.
    #[serde(default)]
    pub wbpp_other_versions: usize,
    /// Calibrated and registered copies paired with their lights.
    #[serde(default)]
    pub derivatives: crate::frame_derivatives::PairingReport,
    /// Calibrated copies with no raw light, catalogued as the light itself.
    /// They are counted in `imported` or `attached` too.
    #[serde(default)]
    pub calibrated_lights: usize,
    /// Raw frames that took over a light first catalogued from its
    /// calibrated copy, instead of becoming a second row.
    #[serde(default)]
    pub raw_adopted: usize,
    /// Renamed files that took over the light catalogued under their old
    /// name, whose file was gone, instead of becoming a second light.
    #[serde(default)]
    pub renamed: usize,
    /// Frames outside the run's scope (lights during a calibration-only
    /// run, and the reverse).
    #[serde(default)]
    pub skipped_out_of_scope: usize,
    /// Calibration frames stored in PSF Guard's sibling tables.
    pub calibration: psf_stacking::calibration::CalibrationImportOutcome,
    pub skipped_existing: usize,
    /// Lights from a rig the catalog has not recorded, left out unless the
    /// run accepts other rigs. See [`ImportOptions::accept_other_rigs`].
    #[serde(default)]
    pub skipped_other_rig: usize,
    /// Those frames by rig, for the preview.
    #[serde(default)]
    pub other_rigs: Vec<OtherRigSummary>,
    /// Files and folders the scan rules left out before any header was
    /// read.
    #[serde(default)]
    pub scan_rules: ScanRuleReport,
    /// Lights the light filters left out.
    #[serde(default)]
    pub skipped_by_filter: usize,
    /// Those frames by reason.
    #[serde(default)]
    pub left_out: Vec<LeftOutSummary>,
    /// Each of those files, so a run that imports only new files can skip
    /// it next time while it stays unchanged.
    #[serde(skip)]
    pub left_out_files: Vec<(PathBuf, LeftOutReason)>,
    /// What the run did with lights that match no existing target.
    #[serde(default)]
    pub new_targets: NewTargets,
    /// Lights left out because they match no existing target and the run
    /// does not create new ones.
    #[serde(default)]
    pub skipped_unmatched: usize,
    /// Those frames by target name, with their folders.
    #[serde(default)]
    pub unmatched: Vec<UnmatchedSummary>,
    /// Lights left out because they belong to an existing target in a
    /// project PSF Guard did not create, which has no exposure plan for
    /// them, and the run does not create targets or plans there.
    #[serde(default)]
    pub skipped_unplanned: usize,
    /// Those frames by target, filter and exposure, with their folders.
    #[serde(default)]
    pub unplanned: Vec<UnplannedSummary>,
    /// Existing exposure plans whose acquired count the run raises.
    #[serde(default)]
    pub plans_raised: usize,
    pub imported: usize,
    /// Frames attached to targets that already existed in the database.
    pub attached: usize,
    pub projects_created: usize,
    pub targets_created: usize,
    pub templates_created: usize,
    pub templates_reused: usize,
    pub plans_created: usize,
    pub profile_id: String,
    pub dry_run: bool,
    pub project_summaries: Vec<ProjectSummary>,
    /// Existing targets that gained frames, for the preview/confirm UI.
    pub attach_summaries: Vec<AttachSummary>,
    /// Target row ids created by this import (live runs only). An opt-in
    /// database quality job can scan these after the import completes.
    pub created_target_ids: Vec<i32>,
    /// Existing target ids that gained frames (live runs only).
    pub attached_target_ids: Vec<i32>,
}

/// The key a rig is told apart by when the catalog learns it.
fn rig_key(frame: &FrameMeta) -> String {
    psf_stacking::calibration::rig_label(frame).to_ascii_lowercase()
}

/// Count lights an earlier run's filters left out, which this run skipped
/// unread, as if it had read them again.
pub fn count_left_out(outcome: &mut ImportOutcome, files: &[(PathBuf, LeftOutReason)]) {
    if files.is_empty() {
        return;
    }
    let mut left_out: std::collections::BTreeMap<LeftOutReason, (usize, String)> = outcome
        .left_out
        .drain(..)
        .map(|summary| (summary.reason, (summary.frames, summary.example)))
        .collect();
    for (path, reason) in files {
        let entry = left_out
            .entry(*reason)
            .or_insert_with(|| (0, path.display().to_string()));
        entry.0 += 1;
    }
    outcome.scanned += files.len();
    outcome.skipped_by_filter += files.len();
    outcome.left_out = left_out
        .into_iter()
        .map(|(reason, (frames, example))| LeftOutSummary {
            reason,
            frames,
            example,
        })
        .collect();
}

/// Count a light the filters left out, keeping its first file as the
/// example.
fn note_left_out(
    left_out: &mut std::collections::BTreeMap<LeftOutReason, (usize, String)>,
    reason: LeftOutReason,
    frame: &FrameMeta,
) {
    let entry = left_out
        .entry(reason)
        .or_insert_with(|| (0, frame.path.display().to_string()));
    entry.0 += 1;
}

/// The folders holding `frames`, sorted, each once.
fn folders_of(frames: &[FrameMeta]) -> Vec<String> {
    frames
        .iter()
        .filter_map(|frame| frame.path.parent())
        .map(|folder| folder.display().to_string())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Lights that match no existing target, by target name, with the folders
/// that hold them.
fn summarize_unmatched(frames: &[FrameMeta]) -> Vec<UnmatchedSummary> {
    let mut by_target: std::collections::BTreeMap<
        Option<String>,
        (usize, std::collections::BTreeSet<String>),
    > = std::collections::BTreeMap::new();
    for frame in frames {
        let entry = by_target.entry(frame.object.clone()).or_default();
        entry.0 += 1;
        if let Some(folder) = frame.path.parent() {
            entry.1.insert(folder.display().to_string());
        }
    }
    by_target
        .into_iter()
        .map(|(target, (frames, folders))| UnmatchedSummary {
            target,
            frames,
            folders: folders.into_iter().collect(),
        })
        .collect()
}

/// Whether a light names a rig that none of the catalog's known rigs admits:
/// another telescope, or another camera when no telescope is named. A
/// catalog that knows no rig, or a frame that names none, cannot disagree.
fn from_other_rig(frame: &FrameMeta, known_rigs: &[psf_stacking::calibration::KnownRig]) -> bool {
    if known_rigs.is_empty() || (frame.telescope.is_none() && frame.camera.is_none()) {
        return false;
    }
    !known_rigs.iter().any(|rig| rig.admits(frame))
}

/// Recursively collect image files — FITS or XISF (a bare file argument is
/// accepted too). Sorted for deterministic plans. A folder holding a
/// `.psfguardignore` file is skipped with everything below it.
pub fn collect_fits_files(dirs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    Ok(collect_image_files(dirs, &PathFilter::default())?.files)
}

/// The image files a walk found, and what the scan rules left out.
#[derive(Debug, Default)]
pub struct CollectedFiles {
    pub files: Vec<PathBuf>,
    pub skipped: ScanRuleReport,
}

/// [`collect_fits_files`] under a database's scan rules: excluded folders
/// are not entered, and excluded files are not read. A file passed on its
/// own is read as asked.
pub fn collect_image_files(dirs: &[PathBuf], filter: &PathFilter) -> Result<CollectedFiles> {
    let mut collected = CollectedFiles::default();
    for dir in dirs {
        if dir.is_file() {
            collected.files.push(dir.clone());
            continue;
        }
        if !dir.is_dir() {
            bail!(
                "Path does not exist or is not accessible: {}",
                dir.display()
            );
        }
        // A walk that starts inside a skipped folder reads none of it.
        match filter.skips_walk_root(dir) {
            Some(WalkRootSkip::Excluded) => {
                collected.skipped.folders_skipped += 1;
                continue;
            }
            Some(WalkRootSkip::Ignored) => {
                collected.skipped.ignored_folders += 1;
                continue;
            }
            None => {}
        }
        let mut stack = vec![dir.clone()];
        while let Some(d) = stack.pop() {
            let entries = std::fs::read_dir(&d)
                .with_context(|| format!("reading directory {}", d.display()))?
                .map(|entry| entry.map(|entry| entry.path()))
                .collect::<std::io::Result<Vec<_>>>()
                .with_context(|| format!("reading directory {}", d.display()))?;
            if entries.iter().any(|path| {
                path.file_name()
                    .is_some_and(|name| name == scan_rules::IGNORE_FILE)
            }) {
                collected.skipped.ignored_folders += 1;
                continue;
            }
            for p in entries {
                if p.is_dir() {
                    // Removed rejects wait in the trash; they are not frames to import.
                    if p.file_name()
                        .is_some_and(|name| name == crate::commands::reject_removal::TRASH_DIR)
                    {
                        continue;
                    }
                    if filter.skips_folder(&p, dir) {
                        collected.skipped.folders_skipped += 1;
                        continue;
                    }
                    stack.push(p);
                } else if psf_studio_core::image_io::is_image_path(&p) {
                    if filter.keeps_file(&p, dir) {
                        collected.files.push(p);
                    } else {
                        collected.skipped.files_skipped += 1;
                    }
                }
            }
        }
    }
    collected.files.sort();
    collected.files.dedup();
    Ok(collected)
}

/// Read headers for every file, in parallel (header-only, I/O bound).
pub fn scan_frames(files: &[PathBuf]) -> Vec<FrameMeta> {
    scan_frames_counted(files, &std::sync::atomic::AtomicUsize::new(0))
}

/// [`scan_frames`], bumping `progress` after each file so a caller on another
/// thread (the server import job) can report scan progress.
pub fn scan_frames_counted(
    files: &[PathBuf],
    progress: &std::sync::atomic::AtomicUsize,
) -> Vec<FrameMeta> {
    files
        .par_iter()
        .map(|path| {
            let meta = headers::read_frame_meta(path);
            progress.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            meta
        })
        .collect()
}

/// Import scanned frames into an open scheduler database. The whole import is
/// one transaction; on `dry_run` it is rolled back after counting.
pub fn import_frames(
    conn: &mut Connection,
    frames: Vec<FrameMeta>,
    options: &ImportOptions,
) -> Result<ImportOutcome> {
    // Bring the catalog's PSF Guard tables up to date — and back the file up
    // first — before the import transaction begins. Inside it there is no
    // consistent moment to copy from, so the upgrade would run unbacked.
    psf_stacking::calibration::migrate_existing(conn)?;
    let mut outcome = ImportOutcome {
        scanned: frames.len(),
        dry_run: options.dry_run,
        ..Default::default()
    };

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .context("starting import transaction")?;
    // Templates the catalog repeats are merged first, so new plans find the
    // one kept.
    let merged = crate::template_repeats::merge_repeated(&tx, &HashSet::new())?;
    if !merged.is_empty() {
        tracing::info!(
            templates = merged.len(),
            "merged repeated exposure templates before importing"
        );
    }
    // Pairing records point at a light's guid; a catalog without the column
    // imports copies as it always has.
    let options = &ImportOptions {
        pair_derivatives: options.pair_derivatives
            && crate::frame_derivatives::catalog_has_guids(&tx),
        ..options.clone()
    };

    let candidate_basenames: HashSet<String> = frames
        .iter()
        .map(FrameMeta::basename)
        .map(|basename| basename.to_lowercase())
        .filter(|basename| !basename.is_empty())
        .collect();
    let existing = existing_basenames(&tx, &candidate_basenames, !options.admit_removed_names)?;
    // The rigs this catalog has seen. A light that names a rig none of them
    // admits is set aside, unless the run says otherwise.
    let known_rigs = if options.accept_other_rigs {
        Vec::new()
    } else {
        psf_stacking::calibration::known_rigs(&tx)?
    };
    let mut strangers: std::collections::BTreeMap<String, (usize, String)> =
        std::collections::BTreeMap::new();
    let mut left_out: std::collections::BTreeMap<LeftOutReason, (usize, String)> =
        std::collections::BTreeMap::new();
    let mut lights: Vec<FrameMeta> = Vec::new();
    let mut calibrations: Vec<FrameMeta> = Vec::new();
    let mut derivatives: Vec<FrameMeta> = Vec::new();
    let mut wbpp_masters: Vec<FrameMeta> = Vec::new();
    for frame in frames {
        if !frame.readable {
            outcome.unreadable += 1;
        } else if options.scope != ImportScope::Calibration
            && crate::wbpp_output::is_master_light(&frame)
        {
            wbpp_masters.push(frame);
        } else if options.pair_derivatives
            && frame.class.kind.is_derivative()
            && frame.is_light()
            && options.scope != ImportScope::Calibration
            && !existing.contains(&frame.basename().to_lowercase())
        {
            derivatives.push(frame);
        } else if frame.processed && options.skip_processed {
            outcome.skipped_processed += 1;
        } else if frame.class.kind == psf_studio_core::image_io::FrameKind::Integration
            && psf_stacking::calibration::kind_from_meta(&frame).is_none()
        {
            outcome.skipped_stacks += 1;
        } else if !frame.is_light() {
            if options.scope == ImportScope::Lights {
                outcome.skipped_out_of_scope += 1;
            } else {
                outcome.non_light += 1;
                if psf_stacking::calibration::kind_from_meta(&frame).is_some() {
                    calibrations.push(frame);
                }
            }
        } else if options.scope == ImportScope::Calibration {
            outcome.skipped_out_of_scope += 1;
        } else if existing.contains(&frame.basename().to_lowercase()) {
            outcome.skipped_existing += 1;
        } else if let Some(reason) = options.light_filter.refuses(&frame) {
            note_left_out(&mut left_out, reason, &frame);
            outcome.left_out_files.push((frame.path.clone(), reason));
        } else if from_other_rig(&frame, &known_rigs) {
            outcome.skipped_other_rig += 1;
            let entry = strangers
                .entry(psf_stacking::calibration::rig_label(&frame))
                .or_insert_with(|| (0, frame.path.display().to_string()));
            entry.0 += 1;
        } else {
            lights.push(frame);
        }
    }
    // A raw frame whose light the catalog first took from a calibrated copy
    // takes that row over instead of becoming a second one.
    if options.pair_derivatives {
        let adopted: HashSet<usize> = crate::frame_derivatives::adopt_raw_frames(&tx, &lights)?
            .into_iter()
            .collect();
        outcome.raw_adopted = adopted.len();
        if !adopted.is_empty() {
            lights = lights
                .into_iter()
                .enumerate()
                .filter(|(index, _)| !adopted.contains(index))
                .map(|(_, frame)| frame)
                .collect();
        }
    }
    // A renamed file takes over the light its old name made, when that
    // light's file is gone.
    if let Some(finder) = &options.find_files {
        let relinked: HashSet<usize> = crate::renamed_lights::relink_renamed(&tx, &lights, finder)?
            .into_iter()
            .collect();
        outcome.renamed = relinked.len();
        if !relinked.is_empty() {
            lights = lights
                .into_iter()
                .enumerate()
                .filter(|(index, _)| !relinked.contains(index))
                .map(|(_, frame)| frame)
                .collect();
        }
    }
    // Copies that no light in the catalog or in this run matches: one
    // calibrated copy per acquisition becomes the light.
    let mut primaries: Vec<FrameMeta> = Vec::new();
    if !derivatives.is_empty() {
        let mut candidates = crate::frame_derivatives::catalog_lights(&tx)?;
        candidates.extend(
            lights
                .iter()
                .map(|frame| crate::frame_derivatives::LightCandidate {
                    key: crate::frame_derivatives::CatalogLight {
                        id: -1,
                        guid: String::new(),
                    },
                    identity: crate::frame_derivatives::identity_of(frame),
                }),
        );
        let unmatched = crate::frame_derivatives::derivative_candidates(&derivatives)
            .into_iter()
            .filter(|candidate| {
                !candidates.iter().any(|light| {
                    crate::frame_derivatives::identities_match(&light.identity, &candidate.identity)
                })
            })
            .map(|candidate| candidate.key)
            .collect::<Vec<_>>();
        for index in crate::frame_derivatives::choose_primaries(&derivatives, &unmatched) {
            let frame = derivatives[index].clone();
            if let Some(reason) = options.light_filter.refuses(&frame) {
                note_left_out(&mut left_out, reason, &frame);
                outcome.left_out_files.push((frame.path.clone(), reason));
                continue;
            }
            if from_other_rig(&frame, &known_rigs) {
                outcome.skipped_other_rig += 1;
                let entry = strangers
                    .entry(psf_stacking::calibration::rig_label(&frame))
                    .or_insert_with(|| (0, frame.path.display().to_string()));
                entry.0 += 1;
                continue;
            }
            primaries.push(frame.clone());
            lights.push(frame);
        }
        outcome.calibrated_lights = primaries.len();
    }
    outcome.other_rigs = strangers
        .into_iter()
        .map(|(rig, (frames, example))| OtherRigSummary {
            rig,
            frames,
            example,
        })
        .collect();
    outcome.skipped_by_filter = left_out.values().map(|(frames, _)| frames).sum();
    outcome.left_out = left_out
        .into_iter()
        .map(|(reason, (frames, example))| LeftOutSummary {
            reason,
            frames,
            example,
        })
        .collect();
    // What this run accepts teaches the catalog its rig, so the next run
    // can tell a stranger's frame apart.
    let mut rigs_seen: HashSet<String> = HashSet::new();
    let mut accepted_rigs: Vec<FrameMeta> = lights
        .iter()
        .filter(|frame| frame.telescope.is_some() || frame.camera.is_some())
        .filter(|frame| rigs_seen.insert(rig_key(frame)))
        .cloned()
        .collect();
    // A run that creates nothing new learns rigs only from the frames it
    // attaches, so these are gathered as they attach.
    let creates_targets = options.new_targets == NewTargets::Create;
    let mut attached_rigs: Vec<FrameMeta> = Vec::new();
    let mut attached_rigs_seen: HashSet<String> = HashSet::new();
    // Frames for existing targets that would need a new template or plan
    // in a project PSF Guard did not create; such a run holds them.
    let mut unplanned_frames: Vec<FrameMeta> = Vec::new();

    // Merge phase: attach frames to targets that already exist (matched by
    // name, then coordinates). Only what's left falls through to the
    // ground-zero grouping below. This is what keeps a re-import against a
    // real scheduler database from duplicating its structure.
    let mut fresh: Vec<FrameMeta> = Vec::new();
    let mut templates = TemplateChooser::default();
    if options.attach_existing {
        let existing_targets = load_existing_targets(&tx)?;
        let mut attach: HashMap<usize, Vec<FrameMeta>> = HashMap::new();
        let mut matched_by: HashMap<usize, &'static str> = HashMap::new();
        for frame in lights {
            let radius = options
                .match_by_position
                .then_some(options.match_radius_deg);
            match match_existing_target(&frame, &existing_targets, radius) {
                Some((idx, how)) => {
                    attach.entry(idx).or_default().push(frame);
                    matched_by.entry(idx).or_insert(how);
                }
                None => fresh.push(frame),
            }
        }

        // Deterministic order for summaries and tests.
        let mut attach: Vec<(usize, Vec<FrameMeta>)> = attach.into_iter().collect();
        attach.sort_by_key(|(idx, _)| *idx);
        for (idx, frames) in attach {
            let target = &existing_targets[idx];
            // A run that does not create targets changes scheduling only in
            // projects an import made. Elsewhere it adds image rows to plans
            // that exist, leaves their counts alone, and holds frames that
            // would need a new template or plan.
            let images_only = !creates_targets && !target.project_imported;
            let attached = attach_frames_to_target(
                &tx,
                target,
                &frames,
                images_only,
                &mut templates,
                &mut outcome,
            )?;
            if !creates_targets {
                let held: HashSet<&PathBuf> = attached
                    .unplanned
                    .iter()
                    .flat_map(|(_, _, group)| group.iter().map(|frame| &frame.path))
                    .collect();
                attached_rigs.extend(
                    frames
                        .iter()
                        .filter(|frame| !held.contains(&frame.path))
                        .filter(|frame| frame.telescope.is_some() || frame.camera.is_some())
                        .filter(|frame| attached_rigs_seen.insert(rig_key(frame)))
                        .cloned(),
                );
            }
            for (key, exp_ms, group) in attached.unplanned {
                outcome.unplanned.push(UnplannedSummary {
                    project: target.project_name.clone(),
                    target: target.name.clone(),
                    filter: (key.filter != "NONE").then_some(key.filter),
                    exposure_s: (exp_ms > 0).then(|| exp_ms as f64 / 1000.0),
                    frames: group.len(),
                    folders: folders_of(&group),
                });
                unplanned_frames.extend(group);
            }
            if attached.frames == 0 {
                continue;
            }
            outcome.attached += attached.frames;
            outcome.attached_target_ids.push(target.id as i32);
            outcome.attach_summaries.push(AttachSummary {
                project: target.project_name.clone(),
                target: target.name.clone(),
                frames: attached.frames,
                matched_by: matched_by.get(&idx).copied().unwrap_or("name").to_string(),
                plans_created: attached.plans_created,
                plans_raised: attached.plans_raised,
            });
        }
    } else {
        fresh = lights;
    }
    // A run that does not create structure leaves what matched nothing out,
    // listed by target with its folders, and writes nothing for it.
    outcome.new_targets = options.new_targets;
    let mut held_paths: HashSet<PathBuf> = HashSet::new();
    let mut held_identities: Vec<crate::frame_derivatives::FrameIdentity> = Vec::new();
    let lights = if creates_targets {
        fresh
    } else {
        outcome.skipped_unmatched = fresh.len();
        outcome.unmatched = summarize_unmatched(&fresh);
        outcome.skipped_unplanned = unplanned_frames.len();
        let held = fresh.into_iter().chain(unplanned_frames);
        let held: Vec<FrameMeta> = held.collect();
        if !derivatives.is_empty() {
            held_identities.extend(held.iter().map(crate::frame_derivatives::identity_of));
        }
        held_paths.extend(held.into_iter().map(|frame| frame.path));
        primaries.retain(|frame| !held_paths.contains(&frame.path));
        outcome.calibrated_lights = primaries.len();
        accepted_rigs = attached_rigs;
        Vec::new()
    };

    let plan = build_plan(&lights, options.time_gap_days);
    // Only resolve (or create) an import profile when new structure is
    // actually being created — a fully-attached import into a multi-profile
    // database must not fail on profile ambiguity or add a profile row.
    let profile_id = if plan.projects.is_empty() {
        String::new()
    } else {
        resolve_profile(&tx, options)?
    };
    let calibration_profile = options
        .profile_id
        .as_deref()
        .or((!profile_id.is_empty()).then_some(profile_id.as_str()));
    outcome.calibration = psf_stacking::calibration::import_calibration_frames(
        &tx,
        &calibrations,
        calibration_profile,
    )?;
    for frame in &accepted_rigs {
        psf_stacking::calibration::note_light_rig(&tx, calibration_profile, frame)?;
    }
    let default_exposures = default_exposures(&plan);

    for project in &plan.projects {
        let project_id = insert_project(&tx, project, &profile_id)?;
        outcome.projects_created += 1;
        outcome.project_summaries.push(ProjectSummary {
            name: project.name.clone(),
            targets: project.targets.len(),
            frames: project.frame_count(),
        });

        for target in &project.targets {
            let target_id = insert_target(&tx, target, project_id)?;
            outcome.targets_created += 1;
            outcome.created_target_ids.push(target_id as i32);

            // One plan per template and length: two groups of lights that
            // land on one template, as two gains on a template left at the
            // camera's default, share the first one's plan.
            let mut plans: HashMap<(i64, i64), i64> = HashMap::new();
            for exposure in &target.exposures {
                let template_id = templates.for_new_plan(
                    &tx,
                    &exposure.template,
                    exposure.exposure_s,
                    &profile_id,
                    default_exposures
                        .get(&exposure.template)
                        .copied()
                        .unwrap_or(60.0),
                    &mut outcome,
                )?;
                let length = (exposure.exposure_s * 1000.0).round() as i64;
                let plan_id = match plans.get(&(template_id, length)) {
                    Some(&plan_id) => {
                        tx.execute(
                            "UPDATE exposureplan SET desired = desired + ?1,
                                                     acquired = acquired + ?1
                             WHERE Id = ?2",
                            params![exposure.frames.len() as i64, plan_id],
                        )?;
                        plan_id
                    }
                    None => {
                        let plan_id = insert_exposure_plan(
                            &tx,
                            &profile_id,
                            exposure.exposure_s,
                            exposure.frames.len(),
                            target_id,
                            template_id,
                        )?;
                        outcome.plans_created += 1;
                        plans.insert((template_id, length), plan_id);
                        plan_id
                    }
                };

                for &frame_idx in &exposure.frames {
                    insert_acquired_image(
                        &tx,
                        &lights[frame_idx],
                        project_id,
                        target_id,
                        plan_id,
                        &profile_id,
                    )?;
                    outcome.imported += 1;
                }
            }
        }
    }

    // Every light is in now. Record the calibrated lights, then pair the
    // remaining copies against the whole catalog.
    if !derivatives.is_empty() {
        crate::frame_derivatives::record_primaries(&tx, &primaries)?;
        let primary_paths: HashSet<&PathBuf> = primaries.iter().map(|frame| &frame.path).collect();
        // A held light's copies wait with it; they are not processing output.
        let rest: Vec<FrameMeta> = derivatives
            .iter()
            .filter(|frame| {
                !primary_paths.contains(&frame.path) && !held_paths.contains(&frame.path)
            })
            .filter(|frame| {
                let identity = crate::frame_derivatives::identity_of(frame);
                !held_identities
                    .iter()
                    .any(|held| crate::frame_derivatives::identities_match(held, &identity))
            })
            .cloned()
            .collect();
        let lights = crate::frame_derivatives::catalog_lights(&tx)?;
        let (report, unmatched) = crate::frame_derivatives::pair_into_catalog(&tx, &rest, &lights)?;
        outcome.derivatives = report;
        // A copy pairing could not place is processing output, not a light.
        outcome.skipped_processed += unmatched.len();
    }

    // Every light of this run is in, so a master finds the target its lights
    // went to.
    let (plans, other_versions) = wbpp_masters::plan(&tx, wbpp_masters, options)?;
    outcome.wbpp_masters = plans;
    outcome.wbpp_other_versions = other_versions;

    outcome.profile_id = profile_id;
    if options.dry_run {
        tx.rollback().context("rolling back dry-run transaction")?;
        // Rolled-back row ids mean nothing to callers (backfill would scan
        // rows that don't exist). Attached ids reference REAL targets, but
        // the frames weren't kept, so clear those too.
        outcome.created_target_ids.clear();
        outcome.attached_target_ids.clear();
        for plan in &mut outcome.wbpp_masters {
            plan.project_id = None;
            plan.target_id = None;
        }
    } else {
        tx.commit().context("committing import transaction")?;
    }
    Ok(outcome)
}

/// Remove every project this importer created (recognized by the
/// `Imported by PSF Guard` description marker) together with its rule
/// weights, targets, exposure plans, acquired images, and their thumbnail
/// blobs. Recovery hatch for an import that should not have happened —
/// imported rows only ever land in marker projects (attached frames go to
/// pre-existing projects and are deliberately NOT touched).
///
/// Returns (projects, targets, plans, images) removed.
pub fn remove_imported(
    conn: &mut Connection,
    dry_run: bool,
) -> Result<(usize, usize, usize, usize)> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let project_ids: Vec<i64> = {
        let mut stmt = tx.prepare("SELECT Id FROM project WHERE description LIKE ?1")?;
        stmt.query_map([format!("{IMPORTED_PROJECT_MARKER}%")], |row| row.get(0))?
            .collect::<Result<_, _>>()?
    };
    if project_ids.is_empty() {
        tx.rollback()?;
        return Ok((0, 0, 0, 0));
    }
    let placeholders = vec!["?"; project_ids.len()].join(",");
    let params: Vec<&dyn rusqlite::ToSql> = project_ids
        .iter()
        .map(|id| id as &dyn rusqlite::ToSql)
        .collect();

    let images = tx.execute(
        &format!(
            "DELETE FROM imagedata WHERE acquiredimageid IN
             (SELECT Id FROM acquiredimage WHERE projectId IN ({placeholders}))"
        ),
        params.as_slice(),
    )?;
    let _ = images; // thumbnail rows; the acquiredimage count below is reported
    let images = tx.execute(
        &format!("DELETE FROM acquiredimage WHERE projectId IN ({placeholders})"),
        params.as_slice(),
    )?;
    let plans = tx.execute(
        &format!(
            "DELETE FROM exposureplan WHERE targetid IN
             (SELECT Id FROM target WHERE projectid IN ({placeholders}))"
        ),
        params.as_slice(),
    )?;
    let targets = tx.execute(
        &format!("DELETE FROM target WHERE projectid IN ({placeholders})"),
        params.as_slice(),
    )?;
    tx.execute(
        &format!("DELETE FROM ruleweight WHERE projectid IN ({placeholders})"),
        params.as_slice(),
    )?;
    let projects = tx.execute(
        &format!("DELETE FROM project WHERE Id IN ({placeholders})"),
        params.as_slice(),
    )?;

    if dry_run {
        tx.rollback()?;
    } else {
        tx.commit()?;
    }
    Ok((projects, targets, plans, images))
}

/// An existing target row, loaded once per import for merge matching.
#[derive(Debug)]
struct ExistingTarget {
    id: i64,
    project_id: i64,
    name: String,
    /// Converted from the DB's decimal hours to degrees at load.
    ra_deg: Option<f64>,
    dec_deg: Option<f64>,
    profile_id: String,
    project_name: String,
    /// The project carries [`IMPORTED_PROJECT_MARKER`]: an import made it.
    project_imported: bool,
}

fn load_existing_targets(conn: &Connection) -> Result<Vec<ExistingTarget>> {
    let mut stmt = conn.prepare(
        "SELECT t.Id, t.projectid, t.name, t.ra, t.dec, p.profileId, p.name,
                IFNULL(p.description, '') LIKE ?1
         FROM target t JOIN project p ON p.Id = t.projectid
         ORDER BY t.Id",
    )?;
    let targets = stmt
        .query_map([format!("{IMPORTED_PROJECT_MARKER}%")], |row| {
            Ok(ExistingTarget {
                id: row.get(0)?,
                project_id: row.get(1)?,
                name: row.get::<_, String>(2)?,
                ra_deg: row.get::<_, Option<f64>>(3)?.map(|hours| hours * 15.0),
                dec_deg: row.get(4)?,
                profile_id: row.get(5)?,
                project_name: row.get(6)?,
                project_imported: row.get(7)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(targets)
}

/// Angular separation in degrees (small-angle approximation — fine at the
/// sub-degree radii used for target matching).
fn angular_separation_deg(ra1: f64, dec1: f64, ra2: f64, dec2: f64) -> f64 {
    let dra = ((ra1 - ra2 + 180.0).rem_euclid(360.0) - 180.0)
        * dec1
            .to_radians()
            .cos()
            .max(dec2.to_radians().cos().min(1.0));
    let ddec = dec1 - dec2;
    (dra * dra + ddec * ddec).sqrt()
}

/// Find the existing target a frame belongs to: exact (case-insensitive)
/// OBJECT-name match wins; otherwise the nearest target whose coordinates
/// are within `radius_deg`. Returns the index and how the match was made.
/// The existing target a frame belongs to: by OBJECT name first, then, when
/// `radius_deg` is set, the nearest target within it.
fn match_existing_target(
    frame: &FrameMeta,
    targets: &[ExistingTarget],
    radius_deg: Option<f64>,
) -> Option<(usize, &'static str)> {
    if let Some(object) = frame
        .object
        .as_deref()
        .map(str::trim)
        .filter(|o| !o.is_empty())
    {
        // Multiple targets can share a name (mosaic panels); pick the one
        // nearest the frame, falling back to the first.
        let mut named: Vec<usize> = targets
            .iter()
            .enumerate()
            .filter(|(_, t)| t.name.trim().eq_ignore_ascii_case(object))
            .map(|(i, _)| i)
            .collect();
        if !named.is_empty() {
            if let (Some(ra), Some(dec)) = (frame.ra_deg, frame.dec_deg) {
                named.sort_by(|&a, &b| {
                    let sep = |i: usize| match (targets[i].ra_deg, targets[i].dec_deg) {
                        (Some(tra), Some(tdec)) => angular_separation_deg(ra, dec, tra, tdec),
                        _ => f64::MAX,
                    };
                    sep(a).total_cmp(&sep(b))
                });
            }
            return Some((named[0], "name"));
        }
    }

    let radius_deg = radius_deg?;
    let (ra, dec) = (frame.ra_deg?, frame.dec_deg?);
    targets
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let (tra, tdec) = (t.ra_deg?, t.dec_deg?);
            let sep = angular_separation_deg(ra, dec, tra, tdec);
            (sep <= radius_deg).then_some((i, sep))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| (i, "coordinates"))
}

/// Resolve the target name the ordinary importer would attach one light to.
/// Remote upload placement uses this before publishing the file so its
/// server-owned directory layout agrees with the later catalog import.
pub fn resolve_existing_target_name(
    conn: &Connection,
    frame: &FrameMeta,
    radius_deg: f64,
) -> Result<Option<String>> {
    Ok(resolve_existing_target_identity(conn, frame, radius_deg)?.map(|identity| identity.0))
}

/// Resolve the target and its owning project together. Directory templates
/// need both values from the same coordinate-aware match when mosaic panels or
/// separate projects reuse a target name.
pub fn resolve_existing_target_identity(
    conn: &Connection,
    frame: &FrameMeta,
    radius_deg: f64,
) -> Result<Option<(String, String)>> {
    let targets = load_existing_targets(conn)?;
    Ok(
        match_existing_target(frame, &targets, Some(radius_deg)).map(|(index, _)| {
            (
                targets[index].name.clone(),
                targets[index].project_name.clone(),
            )
        }),
    )
}

/// Insert frames into an EXISTING target: reuse (or create) the profile's
/// exposure template, reuse a matching exposure plan on the target (bumping
/// its acquired count) or add one, and land the images under the target's
/// own project and profile.
/// What attaching frames to one existing target did.
#[derive(Debug, Default)]
struct Attached {
    frames: usize,
    plans_created: usize,
    plans_raised: usize,
    /// Frames left out because the target has no plan for them and the
    /// attach may not add one, by template key and exposure.
    unplanned: Vec<(TemplateKey, i64, Vec<FrameMeta>)>,
}

fn attach_frames_to_target(
    conn: &Connection,
    target: &ExistingTarget,
    frames: &[FrameMeta],
    images_only: bool,
    templates: &mut TemplateChooser,
    outcome: &mut ImportOutcome,
) -> Result<Attached> {
    use rusqlite::OptionalExtension;
    let mut attached = Attached::default();

    // Group by template + exposure, exactly like the ground-zero path.
    let mut groups: std::collections::BTreeMap<(TemplateKey, i64), Vec<&FrameMeta>> =
        std::collections::BTreeMap::new();
    for frame in frames {
        let key = TemplateKey::of(frame);
        let exp_ms = frame
            .exposure_s
            .map(|e| (e * 1000.0).round() as i64)
            .unwrap_or(0);
        groups.entry((key, exp_ms)).or_default().push(frame);
    }

    for ((key, exp_ms), group) in groups {
        let exposure_s = exp_ms as f64 / 1000.0;
        // Only an existing template can have a plan; an attach that may
        // not change scheduling never creates one.
        let fitting = find_templates(conn, &key, &target.profile_id)?;

        // Reuse the target's own plan for this template + exposure length.
        // A plan whose exposure is NULL or below 0 runs at its template's
        // default, as Target Scheduler reads it; one with its own length
        // wins when both fit. A frame of unknown length takes a plan left
        // at the default. A plan on the best-fitting template wins; one on
        // a template left at the camera's defaults still takes the frame.
        let mut existing_plan: Option<i64> = None;
        for &template_id in &fitting {
            existing_plan = conn
                .query_row(
                    "SELECT e.Id FROM exposureplan e
                     LEFT JOIN exposuretemplate t ON t.Id = e.exposureTemplateId
                     WHERE e.targetid = ?1 AND e.exposureTemplateId = ?2
                       AND CASE WHEN ?3 > 0
                         THEN ABS(CASE WHEN e.exposure IS NULL OR e.exposure < 0
                                       THEN t.defaultexposure ELSE e.exposure END - ?3) < 0.001
                         ELSE e.exposure IS NULL OR e.exposure < 0 END
                     ORDER BY CASE WHEN e.exposure IS NULL OR e.exposure < 0 THEN 1 ELSE 0 END,
                              e.Id
                     LIMIT 1",
                    params![
                        target.id,
                        template_id,
                        if exposure_s > 0.0 { exposure_s } else { -1.0 }
                    ],
                    |row| row.get(0),
                )
                .optional()?;
            if existing_plan.is_some() {
                break;
            }
        }
        let plan_id = match existing_plan {
            // The image rows go in; the plan's counts stay as the
            // scheduler left them.
            Some(id) if images_only => id,
            Some(id) => {
                conn.execute(
                    "UPDATE exposureplan SET acquired = IFNULL(acquired, 0) + ?1 WHERE Id = ?2",
                    params![group.len() as i64, id],
                )?;
                outcome.templates_reused += 1;
                attached.plans_raised += 1;
                outcome.plans_raised += 1;
                id
            }
            None if images_only => {
                attached
                    .unplanned
                    .push((key, exp_ms, group.into_iter().cloned().collect()));
                continue;
            }
            None => {
                let template_id = templates.for_new_plan(
                    conn,
                    &key,
                    exposure_s,
                    &target.profile_id,
                    exposure_s,
                    outcome,
                )?;
                let id = insert_exposure_plan(
                    conn,
                    &target.profile_id,
                    exposure_s,
                    group.len(),
                    target.id,
                    template_id,
                )?;
                attached.plans_created += 1;
                outcome.plans_created += 1;
                id
            }
        };

        for frame in group {
            insert_acquired_image(
                conn,
                frame,
                target.project_id,
                target.id,
                plan_id,
                &target.profile_id,
            )?;
            outcome.imported += 1;
            attached.frames += 1;
        }
    }
    Ok(attached)
}

/// Basenames (lowercased) of every FileName already present in the DB.
fn existing_basenames(
    conn: &Connection,
    candidate_basenames: &HashSet<String>,
    with_removed: bool,
) -> Result<HashSet<String>> {
    let mut set = HashSet::new();
    if candidate_basenames.len() <= 16 {
        let mut stmt =
            conn.prepare("SELECT metadata FROM acquiredimage WHERE metadata LIKE ?1 ESCAPE '!'")?;
        for candidate in candidate_basenames {
            let pattern = format!("%{}%", escape_like(candidate));
            let rows = stmt.query_map([pattern], |row| row.get::<_, String>(0))?;
            for metadata in rows.flatten() {
                add_metadata_basename(&mut set, &metadata);
            }
        }
    } else {
        let mut stmt = conn.prepare("SELECT metadata FROM acquiredimage")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        for metadata in rows.flatten() {
            add_metadata_basename(&mut set, &metadata);
        }
    }
    // A removed reject's file is known too, so importing or uploading it
    // again does not bring the frame back as a new one.
    if !with_removed {
        return Ok(set);
    }
    set.extend(
        crate::commands::reject_removal::removed_file_names(conn)?
            .into_iter()
            .filter(|name| candidate_basenames.contains(name)),
    );
    Ok(set)
}

fn add_metadata_basename(set: &mut HashSet<String>, metadata: &str) {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(metadata)
        && let Some(file_name) = value.get("FileName").and_then(|value| value.as_str())
    {
        // TS stores Windows paths; take the basename across either separator.
        let basename = file_name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(file_name)
            .to_lowercase();
        if !basename.is_empty() {
            set.insert(basename);
        }
    }
}

fn escape_like(value: &str) -> String {
    value
        .replace('!', "!!")
        .replace('%', "!%")
        .replace('_', "!_")
}

/// Pick (or create) the profile the imported rows belong to.
fn resolve_profile(conn: &Connection, options: &ImportOptions) -> Result<String> {
    if let Some(profile_id) = &options.profile_id {
        ensure_profile_preference(conn, profile_id)?;
        return Ok(profile_id.clone());
    }

    // The profile that owns the existing projects wins: new work lands in
    // the catalog the user is looking at. A telescope snapshot often
    // carries a `profilepreference` row for the CURRENT N.I.N.A. profile
    // while every project belongs to an older one — defaulting to the
    // preference row filed new projects under a second profile, which
    // split the catalog and made the UI disambiguate every project with a
    // raw profile GUID.
    let mut stmt = conn.prepare(
        "SELECT profileid FROM project GROUP BY profileid          ORDER BY COUNT(*) DESC, profileid LIMIT 1",
    )?;
    let dominant: Option<String> = stmt.query_map([], |row| row.get(0))?.next().transpose()?;
    if let Some(profile_id) = dominant {
        ensure_profile_preference(conn, &profile_id)?;
        return Ok(profile_id);
    }

    let mut stmt = conn.prepare("SELECT DISTINCT profileId FROM profilepreference")?;
    let profiles: Vec<String> = stmt
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    match profiles.len() {
        0 => {
            let profile_id = new_guid();
            ensure_profile_preference(conn, &profile_id)?;
            Ok(profile_id)
        }
        1 => Ok(profiles.into_iter().next().unwrap()),
        n => bail!(
            "database has {} profiles; pass --profile-id to pick one of: {}",
            n,
            profiles.join(", ")
        ),
    }
}

/// Insert a `profilepreference` row with the plugin's constructor defaults
/// (TS 5 `ProfilePreference(string profileId)`), if none exists yet.
pub fn ensure_profile_preference(conn: &Connection, profile_id: &str) -> Result<()> {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM profilepreference WHERE profileId = ?1",
        params![profile_id],
        |row| row.get(0),
    )?;
    if exists > 0 {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO profilepreference (
            profileId,
            enableGradeRMS, enableGradeStars, enableGradeHFR,
            enableGradeFWHM, enableGradeEccentricity, enableMoveRejected,
            maxGradingSampleSize, rmsPixelThreshold,
            detectedStarsSigmaFactor, hfrSigmaFactor,
            fwhmSigmaFactor, eccentricitySigmaFactor,
            acceptimprovement, exposurethrottle, parkonwait,
            enableSmartPlanWindow,
            enableSynchronization, syncWaitTimeout, syncActionTimeout,
            syncSolveRotateTimeout, syncEventContainerTimeout,
            enableDeleteAcquiredImagesWithTarget,
            delayGrading, autoAcceptLevelHFR, autoAcceptLevelFWHM,
            autoAcceptLevelEccentricity,
            enableSimulatedRun, skipSimulatedWaits, skipSimulatedUpdates,
            enableSlewCenter, logLevel, enableStopOnHumidity,
            enableProfileTargetCompletionReset,
            enableAPI, apiPort, apiPrettyPrint,
            guid
        ) VALUES (
            ?1,
            1, 1, 1,
            0, 0, 0,
            10, 8,
            4, 4,
            4, 4,
            1, 125, 0,
            1,
            0, 300, 300,
            300, 300,
            1,
            80, 0, 0,
            0,
            0, 1, 0,
            1, 3, 1,
            0,
            0, 8188, 0,
            ?2
        )",
        params![profile_id, new_guid()],
    )?;
    Ok(())
}

/// Default rule-weight rows every TS project carries
/// (`ScoringRule.GetDefaultRuleWeights()`, weights are `factor * 100`).
pub const DEFAULT_RULE_WEIGHTS: &[(&str, f64)] = &[
    ("Meridian Flip Penalty", 0.0),
    ("Meridian Window Priority", 75.0),
    ("Mosaic Completion", 0.0),
    ("Percent Complete", 50.0),
    ("Project Priority", 50.0),
    ("Setting Soonest", 50.0),
    ("Smart Exposure Order", 0.0),
    ("Target Switch Penalty", 67.0),
];

/// The default exposure a template made for lights of unknown length gets:
/// the most frequent exposure of lights with the same settings by frame
/// count, else Target Scheduler's constructor default of 60. Exposures of a second or more come first: a few short
/// frames (flats or test frames taken as lights) must not set a light
/// template's default.
fn default_exposures(plan: &ImportPlan) -> HashMap<TemplateKey, f64> {
    let mut frames_per_exposure: HashMap<(TemplateKey, i64), usize> = HashMap::new();
    for project in &plan.projects {
        for target in &project.targets {
            for exposure in &target.exposures {
                *frames_per_exposure
                    .entry((
                        exposure.template.clone(),
                        (exposure.exposure_s * 1000.0).round() as i64,
                    ))
                    .or_default() += exposure.frames.len();
            }
        }
    }
    plan.template_keys()
        .into_iter()
        .map(|key| {
            let default_exposure = frames_per_exposure
                .iter()
                .filter(|((k, _), _)| *k == key)
                .max_by_key(|((_, exp_ms), count)| (*exp_ms >= 1000, **count, *exp_ms))
                .map(|((_, exp_ms), _)| *exp_ms as f64 / 1000.0)
                .filter(|e| *e > 0.0)
                .unwrap_or(60.0);
            (key, default_exposure)
        })
        .collect()
}

/// Chooses the template each new plan of one import goes on, once per
/// profile, settings and exposure length:
///
/// 1. a template of the same filter, binning and default exposure as the
///    lights, with gain, offset and readout mode each equal to the lights'
///    or left at the camera's default (-1), exact first;
/// 2. else a new template pinned to the lights' gain, offset and readout
///    mode, with their length as its default.
///
/// A template whose default exposure is another length never takes a new
/// plan, even one made for the same settings. Lights of unknown length go
/// on the template for exactly their settings, made with `default_exposure`
/// when there is none.
///
/// Templates are per profile in Target Scheduler, so a re-import reuses
/// rows from earlier runs. A person can move a plan to another template
/// later, and a sync carries that.
#[derive(Default)]
struct TemplateChooser {
    chosen: HashMap<(String, TemplateKey, i64), i64>,
    /// The templates this import made.
    made: HashSet<i64>,
}

impl TemplateChooser {
    fn for_new_plan(
        &mut self,
        conn: &Connection,
        key: &TemplateKey,
        exposure_s: f64,
        profile_id: &str,
        default_exposure: f64,
        outcome: &mut ImportOutcome,
    ) -> Result<i64> {
        let length = (exposure_s * 1000.0).round() as i64;
        let chosen = (profile_id.to_string(), key.clone(), length);
        if let Some(&id) = self.chosen.get(&chosen) {
            return Ok(id);
        }
        let found = if exposure_s > 0.0 {
            same_length_template(conn, key, exposure_s, profile_id)?
        } else {
            exact_template(conn, key, profile_id)?
        };
        let id = match found {
            Some(id) => {
                // A template this import made is not one it reused.
                if !self.made.contains(&id) {
                    outcome.templates_reused += 1;
                }
                id
            }
            None => {
                let id = if exposure_s > 0.0 {
                    let name = format!("{} {}s", key.name(), exposure_s);
                    create_template(conn, key, &name, profile_id, exposure_s, outcome)?
                } else {
                    create_template(
                        conn,
                        key,
                        &key.name(),
                        profile_id,
                        default_exposure,
                        outcome,
                    )?
                };
                self.made.insert(id);
                id
            }
        };
        self.chosen.insert(chosen, id);
        Ok(id)
    }
}

/// The profile's template of the same filter and binning whose default
/// exposure is `exposure_s`, with gain, offset and readout mode each equal
/// to the key's or left at the camera's default (-1 or NULL), exact first.
fn same_length_template(
    conn: &Connection,
    key: &TemplateKey,
    exposure_s: f64,
    profile_id: &str,
) -> Result<Option<i64>> {
    use rusqlite::OptionalExtension;
    if exposure_s <= 0.0 {
        return Ok(None);
    }
    Ok(conn
        .query_row(
            "SELECT Id FROM exposuretemplate
             WHERE profileId = ?1 AND filtername = ?2
               AND IFNULL(gain, -1) IN (?3, -1) AND IFNULL(offset, -1) IN (?4, -1)
               AND IFNULL(bin, 1) = ?5 AND IFNULL(readoutmode, -1) IN (?6, -1)
               AND ABS(defaultexposure - ?7) < 0.001
             ORDER BY IFNULL(gain, -1) = ?3 DESC, IFNULL(offset, -1) = ?4 DESC,
                      IFNULL(readoutmode, -1) = ?6 DESC, Id
             LIMIT 1",
            params![
                profile_id,
                key.filter,
                key.gain,
                key.offset,
                key.binning,
                key.readout,
                exposure_s
            ],
            |row| row.get(0),
        )
        .optional()?)
}

/// The profile's exposure templates whose plans can take frames of `key`,
/// best first, without creating one. A template left at -1 (or NULL) for
/// gain, offset or readout mode runs at the camera's default, as Target
/// Scheduler reads it, so its plans take a frame with any value there; one
/// that agrees exactly comes first. Only finding a plan uses this; a new
/// plan's template comes from [`TemplateChooser`].
fn find_templates(conn: &Connection, key: &TemplateKey, profile_id: &str) -> Result<Vec<i64>> {
    let mut statement = conn.prepare(
        "SELECT Id FROM exposuretemplate
         WHERE profileId = ?1 AND filtername = ?2
           AND IFNULL(gain, -1) IN (?3, -1) AND IFNULL(offset, -1) IN (?4, -1)
           AND IFNULL(bin, 1) = ?5 AND IFNULL(readoutmode, -1) IN (?6, -1)
         ORDER BY IFNULL(gain, -1) = ?3 DESC, IFNULL(offset, -1) = ?4 DESC,
                  IFNULL(readoutmode, -1) = ?6 DESC, Id",
    )?;
    let ids = statement
        .query_map(
            params![
                profile_id,
                key.filter,
                key.gain,
                key.offset,
                key.binning,
                key.readout
            ],
            |row| row.get(0),
        )?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    Ok(ids)
}

/// The profile's template for exactly this key, whatever its default
/// exposure.
fn exact_template(conn: &Connection, key: &TemplateKey, profile_id: &str) -> Result<Option<i64>> {
    use rusqlite::OptionalExtension;
    Ok(conn
        .query_row(
            "SELECT Id FROM exposuretemplate
             WHERE profileId = ?1 AND filtername = ?2
               AND IFNULL(gain, -1) = ?3 AND IFNULL(offset, -1) = ?4
               AND IFNULL(bin, 1) = ?5 AND IFNULL(readoutmode, -1) = ?6
             ORDER BY Id",
            params![
                profile_id,
                key.filter,
                key.gain,
                key.offset,
                key.binning,
                key.readout
            ],
            |row| row.get(0),
        )
        .optional()?)
}

/// Insert a template with the plugin's constructor defaults, pinned to the
/// frames' own gain, offset and readout mode.
fn create_template(
    conn: &Connection,
    key: &TemplateKey,
    name: &str,
    profile_id: &str,
    default_exposure: f64,
    outcome: &mut ImportOutcome,
) -> Result<i64> {
    conn.execute(
        "INSERT INTO exposuretemplate (
            profileId, name, filtername, gain, offset, bin, readoutmode,
            twilightlevel, moonavoidanceenabled, moonavoidanceseparation,
            moonavoidancewidth, maximumhumidity, defaultexposure,
            moonrelaxscale, moonrelaxmaxaltitude, moonrelaxminaltitude,
            moondownenabled, ditherevery, minutesOffset, guid
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 0, 60, 7, 0, ?8, 0, 5, -15, 0, -1, 0, ?9)",
        params![
            profile_id,
            name,
            key.filter,
            key.gain,
            key.offset,
            key.binning,
            key.readout,
            if default_exposure > 0.0 {
                default_exposure
            } else {
                60.0
            },
            new_guid(),
        ],
    )?;
    outcome.templates_created += 1;
    Ok(conn.last_insert_rowid())
}

/// Insert a project row with the plugin's constructor defaults
/// (`Project(string profileId)`: Draft state, Normal priority) plus its
/// default rule weights.
fn insert_project(
    conn: &Connection,
    project: &grouping::PlannedProject,
    profile_id: &str,
) -> Result<i64> {
    let description = format!(
        "{IMPORTED_PROJECT_MARKER} ({} frames{})",
        project.frame_count(),
        match (project.start_ts, project.end_ts) {
            (Some(start), Some(end)) => format!(", {} – {}", format_date(start), format_date(end)),
            _ => String::new(),
        }
    );
    conn.execute(
        "INSERT INTO project (
            profileId, name, description, state, priority, createdate,
            activedate, inactivedate, minimumtime, minimumaltitude,
            maximumAltitude, usecustomhorizon, horizonoffset, meridianwindow,
            filterswitchfrequency, ditherevery, enablegrader, isMosaic,
            flatsHandling, smartexposureorder, guid
        ) VALUES (?1, ?2, ?3, 0, 1, ?4, NULL, NULL, 30, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, ?5)",
        params![
            profile_id,
            project.name,
            description,
            chrono::Utc::now().timestamp(),
            new_guid(),
        ],
    )?;
    let project_id = conn.last_insert_rowid();

    for (name, weight) in DEFAULT_RULE_WEIGHTS {
        conn.execute(
            "INSERT INTO ruleweight (name, weight, projectid) VALUES (?1, ?2, ?3)",
            params![name, weight, project_id],
        )?;
    }
    Ok(project_id)
}

fn insert_target(
    conn: &Connection,
    target: &grouping::PlannedTarget,
    project_id: i64,
) -> Result<i64> {
    // Constructor defaults: active, epoch J2000 (N.I.N.A. enum value 2),
    // rotation 0, ROI 100%. RA is stored in decimal HOURS (TS convention).
    conn.execute(
        "INSERT INTO target (name, active, ra, dec, epochcode, rotation, roi, projectid, guid)
         VALUES (?1, 1, ?2, ?3, 2, 0, 100, ?4, ?5)",
        params![
            target.name,
            target.ra_hours.unwrap_or(0.0),
            target.dec_deg.unwrap_or(0.0),
            project_id,
            new_guid(),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

fn insert_exposure_plan(
    conn: &Connection,
    profile_id: &str,
    exposure_s: f64,
    frame_count: usize,
    target_id: i64,
    template_id: i64,
) -> Result<i64> {
    // Frames start Pending, so acquired = count and accepted = 0; grading /
    // backfill later flips accepted (TS's own convention after regrade).
    conn.execute(
        "INSERT INTO exposureplan (
            profileId, exposure, desired, acquired, accepted,
            targetid, exposureTemplateId, enabled, guid
        ) VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, 1, ?7)",
        params![
            profile_id,
            if exposure_s > 0.0 { exposure_s } else { -1.0 },
            frame_count as i64,
            frame_count as i64,
            target_id,
            template_id,
            new_guid(),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

fn insert_acquired_image(
    conn: &Connection,
    frame: &FrameMeta,
    project_id: i64,
    target_id: i64,
    exposure_plan_id: i64,
    profile_id: &str,
) -> Result<()> {
    let metadata = frame_metadata_json(frame);
    conn.execute(
        "INSERT INTO acquiredimage (
            projectId, targetId, acquireddate, filtername, gradingStatus,
            metadata, rejectreason, profileId, exposureId, guid
        ) VALUES (?1, ?2, ?3, ?4, 0, ?5, NULL, ?6, ?7, ?8)",
        params![
            project_id,
            target_id,
            frame.timestamp,
            frame.filter.as_deref().unwrap_or("NONE"),
            metadata,
            profile_id,
            exposure_plan_id,
            new_guid(),
        ],
    )?;
    Ok(())
}

/// Build the `acquiredimage.metadata` JSON. Shape follows the plugin's
/// `ImageMetadata` DTO; keys whose values we cannot know from headers
/// (star metrics, ADU stats, guiding RMS) are omitted entirely — readers
/// treat missing keys as None, while zeros would read as measurements.
fn frame_metadata_json(frame: &FrameMeta) -> String {
    let mut map = serde_json::Map::new();
    let mut put = |key: &str, value: serde_json::Value| {
        map.insert(key.to_string(), value);
    };

    put(
        "FileName",
        serde_json::Value::String(frame.path.to_string_lossy().into_owned()),
    );
    put("SessionId", 0.into());
    if let Some(filter) = &frame.filter {
        put("FilterName", filter.clone().into());
    }
    if let Some(ts) = frame.timestamp
        && let Some(dt) = chrono::Utc.timestamp_opt(ts, 0).single()
    {
        put(
            "ExposureStartTime",
            dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true).into(),
        );
    }
    if let Some(exposure) = frame.exposure_s {
        put("ExposureDuration", exposure.into());
    }
    if let Some(gain) = frame.gain {
        put("Gain", gain.into());
    }
    if let Some(offset) = frame.offset {
        put("Offset", offset.into());
    }
    if let Some(bx) = frame.binning_x {
        put(
            "Binning",
            format!("{}x{}", bx, frame.binning_y.unwrap_or(bx)).into(),
        );
    }
    if let Some(mode) = frame.readout_mode {
        put("ReadoutMode", mode.into());
    }
    // Target Scheduler's DTO types `ReadoutMode` as a number, so a name goes
    // under its own key, which the plugin ignores and sequence analysis reads
    // to keep two modes of one camera in separate capture profiles.
    if let Some(name) = &frame.readout_mode_name {
        put("ReadoutModeName", name.clone().into());
    }
    put("ROI", 100.0.into());
    if let Some(position) = frame.focuser_position {
        put("FocuserPosition", position.into());
    }
    if let Some(temp) = frame.focuser_temp {
        put("FocuserTemp", temp.into());
    }
    if let Some(position) = frame.rotator_position {
        put("RotatorPosition", position.into());
    }
    if let Some(side) = &frame.pier_side {
        put("PierSide", side.clone().into());
    }
    if let Some(temp) = frame.camera_temp {
        put("CameraTemp", temp.into());
    }
    if let Some(temp) = frame.camera_target_temp {
        put("CameraTargetTemp", temp.into());
    }
    if let Some(airmass) = frame.airmass {
        put("Airmass", airmass.into());
    }

    serde_json::Value::Object(map).to_string()
}

fn format_date(ts: i64) -> String {
    chrono::Utc
        .timestamp_opt(ts, 0)
        .single()
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// CLI-facing report printer shared by `create-db` and `import`.
pub fn print_outcome(outcome: &ImportOutcome) {
    let mode = if outcome.dry_run {
        "(dry-run — rolled back)"
    } else {
        "(live)"
    };
    println!("\nImport {}:", mode);
    println!("  Scanned:          {}", outcome.scanned);
    if outcome.unreadable > 0 {
        println!("  Unreadable:       {}", outcome.unreadable);
    }
    if outcome.non_light > 0 {
        println!("  Non-light frames: {}", outcome.non_light);
    }
    if outcome.skipped_processed > 0 {
        println!(
            "  Processing artifacts skipped: {} (masters and calibrated/registered \
             intermediates)",
            outcome.skipped_processed
        );
    }
    if outcome.skipped_stacks > 0 {
        println!(
            "  Stacks left out:  {} (PSF Guard imports single exposures)",
            outcome.skipped_stacks
        );
    }
    if !outcome.wbpp_masters.is_empty() {
        println!("  WBPP masters:     {}", outcome.wbpp_masters.len());
        for plan in &outcome.wbpp_masters {
            let result = if plan.added {
                " — added as a WBPP stack".to_string()
            } else if plan.unchanged {
                " — already a WBPP stack".to_string()
            } else if let Some(error) = &plan.error {
                format!(" — not added: {error}")
            } else {
                String::new()
            };
            match (&plan.project, &plan.target, &plan.reason) {
                (Some(project), Some(target), _) => println!(
                    "    {} → {project} / {target} ({} match){result}",
                    plan.file,
                    plan.matched_by.as_deref().unwrap_or("name")
                ),
                (_, _, reason) => println!(
                    "    {} → no target: {}",
                    plan.file,
                    reason.as_deref().unwrap_or("not matched")
                ),
            }
        }
        if outcome.wbpp_other_versions > 0 {
            println!(
                "    {} other version(s) left out (one master per filter and exposure)",
                outcome.wbpp_other_versions
            );
        }
    }
    if outcome.skipped_out_of_scope > 0 {
        println!("  Out of scope:     {}", outcome.skipped_out_of_scope);
    }
    let pairing = &outcome.derivatives;
    if pairing.paired + pairing.already_recorded + pairing.superseded + pairing.ambiguous > 0 {
        println!(
            "  Calibrated/registered copies: {} paired, {} already paired, {} superseded, \
             {} ambiguous",
            pairing.paired, pairing.already_recorded, pairing.superseded, pairing.ambiguous
        );
        for example in &pairing.ambiguous_examples {
            println!("    ambiguous: {example}");
        }
    }
    if outcome.calibrated_lights > 0 {
        println!(
            "  Calibrated copies cataloged as lights (no raw frame): {}",
            outcome.calibrated_lights
        );
    }
    if outcome.raw_adopted > 0 {
        println!(
            "  Raw frames that took over a calibrated light: {}",
            outcome.raw_adopted
        );
    }
    if outcome.renamed > 0 {
        println!(
            "  Renamed files that took over their light: {}",
            outcome.renamed
        );
    }
    if outcome.calibration.imported > 0
        || outcome.calibration.updated > 0
        || outcome.calibration.skipped_existing > 0
    {
        println!(
            "  Calibration:      {} new, {} updated, {} unchanged \
             ({} bias / {} dark / {} dark-flat / {} flat)",
            outcome.calibration.imported,
            outcome.calibration.updated,
            outcome.calibration.skipped_existing,
            outcome.calibration.bias,
            outcome.calibration.dark,
            outcome.calibration.dark_flat,
            outcome.calibration.flat,
        );
    }
    if outcome.skipped_existing > 0 {
        println!("  Already in DB:    {}", outcome.skipped_existing);
    }
    println!("  Imported:         {}", outcome.imported);
    if outcome.attached > 0 {
        println!("    → to existing:  {}", outcome.attached);
    }
    println!(
        "  Projects: {}  Targets: {}  Exposure plans: {}  Templates: {} new / {} reused",
        outcome.projects_created,
        outcome.targets_created,
        outcome.plans_created,
        outcome.templates_created,
        outcome.templates_reused,
    );
    if !outcome.profile_id.is_empty() {
        println!("  Profile: {}", outcome.profile_id);
    }
    if outcome.plans_raised > 0 {
        println!("  Plans with acquired raised: {}", outcome.plans_raised);
    }
    for attach in &outcome.attach_summaries {
        let mut changes = Vec::new();
        if attach.plans_created > 0 {
            changes.push(format!("adds {} exposure plan(s)", attach.plans_created));
        }
        if attach.plans_raised > 0 {
            changes.push(format!(
                "raises acquired on {} plan(s)",
                attach.plans_raised
            ));
        }
        println!(
            "    ↳ existing {} / {} — +{} frame(s) (matched by {}){}",
            attach.project,
            attach.target,
            attach.frames,
            attach.matched_by,
            if changes.is_empty() {
                String::new()
            } else {
                format!("; {}", changes.join(", "))
            }
        );
    }
    for other in &outcome.other_rigs {
        println!(
            "    left out {} frame(s) from another rig, {} — e.g. {}; pass --accept-other-rigs if that rig belongs here",
            other.frames, other.rig, other.example
        );
    }
    for summary in &outcome.project_summaries {
        println!(
            "    NEW {} — {} target(s), {} frame(s)",
            summary.name, summary.targets, summary.frames
        );
    }
    let rules = &outcome.scan_rules;
    if rules.files_skipped > 0 {
        println!("  Skipped by scan rules: {} file(s)", rules.files_skipped);
    }
    if rules.folders_skipped > 0 {
        println!(
            "  Skipped by scan rules: {} folder(s)",
            rules.folders_skipped
        );
    }
    if rules.ignored_folders > 0 {
        println!(
            "  Skipped for {}: {} folder(s)",
            scan_rules::IGNORE_FILE,
            rules.ignored_folders
        );
    }
    for left in &outcome.left_out {
        println!(
            "  Left out, {}: {} frame(s) — e.g. {}",
            left_out_words(left.reason),
            left.frames,
            left.example
        );
    }
    for unmatched in &outcome.unmatched {
        println!(
            "  {} {} — {} frame(s), no matching target, in {}",
            if outcome.new_targets == NewTargets::Ask {
                "Held"
            } else {
                "Left out"
            },
            unmatched.target.as_deref().unwrap_or("(no target name)"),
            unmatched.frames,
            unmatched.folders.join(", ")
        );
    }
    print_unplanned(outcome);
}

/// One held or left-out group with no exposure plan, for the CLI report.
fn print_unplanned(outcome: &ImportOutcome) {
    for group in &outcome.unplanned {
        println!(
            "  {} {} / {} — {} frame(s) {} {}, no exposure plan, in {}",
            if outcome.new_targets == NewTargets::Ask {
                "Held"
            } else {
                "Left out"
            },
            group.project,
            group.target,
            group.frames,
            group.filter.as_deref().unwrap_or("no filter"),
            group
                .exposure_s
                .map(|seconds| format!("{seconds} s"))
                .unwrap_or_else(|| "unknown exposure".into()),
            group.folders.join(", ")
        );
    }
}

/// A light filter's reason in a few words, for the CLI report.
fn left_out_words(reason: LeftOutReason) -> &'static str {
    match reason {
        LeftOutReason::NoImageType => "no image type",
        LeftOutReason::NoTargetName => "no target name",
        LeftOutReason::ShortExposure => "exposure too short",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_stacking::ts_schema;

    #[test]
    fn project_report_says_which_nights_have_their_own_flats() {
        // Two nights of lights; flats exist only for the first. The report
        // must mark the first night as covered by same-night flats, the
        // second as using flats from days away, and warn about the missing
        // kinds and the uncovered night.
        let temp = tempfile::tempdir().unwrap();
        let night_one = 1_750_000_000i64; // an evening
        let night_two = night_one + 5 * 86_400;

        let mut calibration_meta = Vec::new();
        for index in 0..2 {
            let path = temp.path().join(format!("flat-{index}.fits"));
            psf_stacking::test_support::write_test_fits(&path, "FLAT", 1_000 + index);
            let mut meta = headers::read_frame_meta(&path);
            meta.timestamp = Some(night_one + 3_600 + index as i64);
            calibration_meta.push(meta);
        }

        let mut lights = Vec::new();
        for (index, timestamp) in [(0, night_one), (1, night_two)] {
            let path = temp.path().join(format!("light-{index}.fits"));
            psf_stacking::test_support::write_test_fits(&path, "LIGHT", 1_100);
            let mut meta = headers::read_frame_meta(&path);
            meta.timestamp = Some(timestamp);
            meta.object = Some("M 31".into());
            meta.ra_deg = Some(10.68);
            meta.dec_deg = Some(41.27);
            lights.push(meta);
        }

        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        psf_stacking::ts_schema::apply_schema(&conn).unwrap();
        {
            let tx = conn.transaction().unwrap();
            psf_stacking::calibration::import_calibration_frames(
                &tx,
                &calibration_meta,
                Some("profile"),
            )
            .unwrap();
            tx.commit().unwrap();
        }
        let outcome = import_frames(&mut conn, lights, &ImportOptions::default()).unwrap();
        assert_eq!(outcome.imported, 2);

        let project_id: i32 = conn
            .query_row("SELECT id FROM project LIMIT 1", [], |row| row.get(0))
            .unwrap();
        let tree =
            psf_stacking::directory_tree::DirectoryTree::build_multiple(&[temp.path()]).unwrap();
        let report = psf_stacking::calibration::project_calibration_report(
            &conn, project_id, &tree, false, None,
        )
        .unwrap();

        assert_eq!(report.nights.len(), 2);
        // Newest night first; it has no same-night flats.
        let newest = &report.nights[0];
        let oldest = &report.nights[1];
        assert!(newest.night > oldest.night);
        let newest_filter = &newest.filters[0];
        assert!(!newest_filter.nightly_flats);
        assert_eq!(newest_filter.flat_frames, 2);
        assert!(newest_filter.flat_age_days.is_some_and(|age| age > 4.0));
        let oldest_filter = &oldest.filters[0];
        assert!(oldest_filter.nightly_flats);
        assert!(oldest_filter.flat_age_days.is_some_and(|age| age < 1.0));
        assert!(oldest_filter.missing.contains(&"bias".to_string()));

        let flat_summary = report
            .kinds
            .iter()
            .find(|summary| summary.kind == "flat")
            .unwrap();
        assert_eq!(flat_summary.matching_frames, 2);
        assert_eq!(flat_summary.sessions.len(), 1);
        assert!(report
            .warnings
            .iter()
            .any(|warning| warning.contains("No bias frames")));
        assert!(report
            .warnings
            .iter()
            .any(|warning| warning.contains("1 of 2 nights have no same-night flats")));
        assert_eq!(report.lights_missing_files, 0);
        assert_eq!(report.rejected_lights, 0);

        // Rejecting the second night's light drops that night, and its
        // warning, unless the report is asked to include rejects.
        conn.execute(
            "UPDATE acquiredimage SET gradingStatus = 2 WHERE acquireddate = ?1",
            [night_two],
        )
        .unwrap();
        let report = psf_stacking::calibration::project_calibration_report(
            &conn, project_id, &tree, false, None,
        )
        .unwrap();
        assert_eq!(report.nights.len(), 1);
        assert_eq!(report.nights[0].night, oldest.night);
        assert_eq!(report.rejected_lights, 1);
        assert!(!report.rejected_included);
        assert!(!report
            .warnings
            .iter()
            .any(|warning| warning.contains("same-night flats")));
        let report = psf_stacking::calibration::project_calibration_report(
            &conn, project_id, &tree, true, None,
        )
        .unwrap();
        assert_eq!(report.nights.len(), 2);
        assert_eq!(report.rejected_lights, 1);
        assert!(report.rejected_included);

        // With every light rejected there is nothing to match, so no kind
        // reads as missing.
        conn.execute("UPDATE acquiredimage SET gradingStatus = 2", [])
            .unwrap();
        let report = psf_stacking::calibration::project_calibration_report(
            &conn, project_id, &tree, false, None,
        )
        .unwrap();
        assert!(report.nights.is_empty());
        assert_eq!(report.rejected_lights, 2);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    fn light(object: &str, filter: &str, ts: i64) -> FrameMeta {
        FrameMeta {
            path: PathBuf::from(format!("/data/{object}_{filter}_{ts}.fits")),
            readable: true,
            image_type: Some("LIGHT".into()),
            object: Some(object.into()),
            filter: Some(filter.into()),
            timestamp: Some(ts),
            date_obs: Some("2026-01-01T00:00:00".into()),
            exposure_s: Some(300.0),
            gain: Some(100),
            offset: Some(30),
            binning_x: Some(1),
            binning_y: Some(1),
            ra_deg: Some(10.68),
            dec_deg: Some(41.27),
            telescope: Some("EdgeHD".into()),
            camera: Some("ASI2600".into()),
            focal_length_mm: Some(1960.0),
            ..Default::default()
        }
    }

    fn fresh_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        ts_schema::apply_schema(&conn).unwrap();
        conn
    }

    fn flat(filter: &str, ts: i64) -> FrameMeta {
        FrameMeta {
            image_type: Some("FLAT".into()),
            object: None,
            ..light("panel", filter, ts)
        }
    }

    #[test]
    fn each_exposure_length_gets_a_template_with_that_default() {
        // Three 0.4 s frames (flats or test frames saved as lights) and two
        // real subs of the same filter and camera settings: a template's
        // default exposure is always the length of the lights on it.
        let mut conn = fresh_conn();
        let mut frames: Vec<FrameMeta> = (0..3)
            .map(|i| FrameMeta {
                exposure_s: Some(0.4),
                ..light("M42", "B", 1_000 + i)
            })
            .collect();
        frames.extend((0..2).map(|i| FrameMeta {
            exposure_s: Some(180.0),
            ..light("M42", "B", 2_000 + i)
        }));
        import_frames(&mut conn, frames, &ImportOptions::default()).unwrap();
        let templates: Vec<(String, f64)> = conn
            .prepare(
                "SELECT name, defaultexposure FROM exposuretemplate
                 WHERE filtername = 'B' ORDER BY defaultexposure",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            templates,
            vec![
                ("B G100 O30 1x1 0.4s".to_string(), 0.4),
                ("B G100 O30 1x1 180s".to_string(), 180.0)
            ]
        );
    }

    #[test]
    fn new_projects_join_the_profile_that_owns_the_existing_ones() {
        // A telescope snapshot often carries a profilepreference row for
        // the CURRENT N.I.N.A. profile while every project belongs to an
        // older one. New projects must join the projects' profile, or the
        // catalog splits and the UI disambiguates everything with GUIDs.
        let mut conn = fresh_conn();
        let outcome = import_frames(
            &mut conn,
            vec![light("M31", "Ha", 1_000)],
            &ImportOptions::default(),
        )
        .unwrap();
        let project_profile = outcome.profile_id.clone();

        // The telescope's "current" profile appears with no projects.
        super::ensure_profile_preference(&conn, "telescope-current-profile").unwrap();

        let mut far_away = light("NGC 7000", "Ha", 9_000_000);
        far_away.ra_deg = Some(315.7);
        far_away.dec_deg = Some(44.5);
        let outcome = import_frames(&mut conn, vec![far_away], &ImportOptions::default()).unwrap();
        assert_eq!(
            outcome.profile_id, project_profile,
            "the new project must join the existing projects' profile"
        );
        let distinct: i64 = conn
            .query_row("SELECT COUNT(DISTINCT profileid) FROM project", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(distinct, 1);
    }

    #[test]
    fn lights_scope_leaves_calibration_frames_alone() {
        let mut conn = fresh_conn();
        let frames = vec![light("M31", "Ha", 1_000), flat("Ha", 1_100)];
        let options = ImportOptions {
            scope: ImportScope::Lights,
            ..Default::default()
        };
        let outcome = import_frames(&mut conn, frames, &options).unwrap();
        assert_eq!(outcome.imported, 1);
        assert_eq!(outcome.skipped_out_of_scope, 1);
        assert_eq!(outcome.calibration.flat, 0, "no calibration rows");
    }

    #[test]
    fn calibration_scope_leaves_lights_alone() {
        let mut conn = fresh_conn();
        let frames = vec![light("M31", "Ha", 1_000), flat("Ha", 1_100)];
        let options = ImportOptions {
            scope: ImportScope::Calibration,
            ..Default::default()
        };
        let outcome = import_frames(&mut conn, frames, &options).unwrap();
        assert_eq!(outcome.imported, 0);
        assert_eq!(outcome.skipped_out_of_scope, 1);
        assert_eq!(outcome.projects_created, 0);
        assert_eq!(outcome.non_light, 1);
    }

    #[test]
    fn skipping_processing_artifacts_is_opt_in() {
        // A WBPP-calibrated light keeps IMAGETYP=LIGHT and its original
        // DATE-OBS under a new basename. By default it imports like any
        // frame, and a sweep over a processing tree can opt in to skip
        // processing output.
        let mut conn = fresh_conn();
        let artifact = FrameMeta {
            processed: true,
            ..light("M31", "Ha", 1_000)
        };
        let options = ImportOptions {
            skip_processed: true,
            ..Default::default()
        };
        let outcome = import_frames(&mut conn, vec![artifact.clone()], &options).unwrap();
        assert_eq!(outcome.imported, 0);
        assert_eq!(outcome.skipped_processed, 1);

        let outcome = import_frames(&mut conn, vec![artifact], &ImportOptions::default()).unwrap();
        assert_eq!(outcome.imported, 1);
        assert_eq!(outcome.skipped_processed, 0);
    }

    /// A light with its DATE-OBS, as the header reader fills it.
    fn timed(object: &str, filter: &str, ts: i64) -> FrameMeta {
        let mut frame = light(object, filter, ts);
        frame.date_obs_utc = chrono::Utc
            .timestamp_opt(ts, 0)
            .single()
            .map(|time| time.format("%Y-%m-%dT%H:%M:%S%.3f").to_string());
        frame
    }

    /// A calibrated or registered copy of `raw`, named the way WBPP names it.
    fn copy_of(
        raw: &FrameMeta,
        suffix: &str,
        kind: psf_studio_core::image_io::FrameKind,
    ) -> FrameMeta {
        let stem = psf_studio_core::image_io::strip_image_extension(&raw.basename()).to_string();
        FrameMeta {
            path: raw.path.with_file_name(format!("{stem}{suffix}.xisf")),
            processed: true,
            class: psf_studio_core::image_io::FrameClass {
                kind,
                evidence: psf_studio_core::image_io::KindEvidence::Header,
                producer: psf_studio_core::image_io::Producer::Unknown,
                steps: suffix.split('_').fold(
                    psf_studio_core::image_io::ProcessingSteps::NONE,
                    |steps, token| {
                        use psf_studio_core::image_io::ProcessingSteps as S;
                        steps.with(match token {
                            "c" => S::CALIBRATED,
                            "cc" => S::COSMETIC,
                            "r" => S::REGISTERED,
                            _ => S::NONE,
                        })
                    },
                ),
            },
            ..raw.clone()
        }
    }

    fn file_name_of(conn: &Connection, id: i64) -> String {
        conn.query_row(
            "SELECT json_extract(metadata, '$.FileName') FROM acquiredimage WHERE Id = ?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
    }

    fn records(conn: &Connection) -> Vec<(String, String, bool)> {
        let mut statement = conn
            .prepare(
                "SELECT file_name, kind, primary_source FROM psf_guard_frame_derivative
                 ORDER BY file_name",
            )
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn calibrated_copies_pair_with_their_light_instead_of_becoming_lights() {
        use psf_studio_core::image_io::FrameKind;
        let mut conn = fresh_conn();
        let raw = timed("M31", "Ha", 1_000_000);
        import_frames(&mut conn, vec![raw.clone()], &ImportOptions::default()).unwrap();

        let outcome = import_frames(
            &mut conn,
            vec![
                copy_of(&raw, "_c", FrameKind::Calibrated),
                copy_of(&raw, "_c_r", FrameKind::Registered),
            ],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(outcome.imported, 0);
        assert_eq!(outcome.derivatives.paired, 2);
        let lights: i64 = conn
            .query_row("SELECT COUNT(*) FROM acquiredimage", [], |row| row.get(0))
            .unwrap();
        assert_eq!(lights, 1);
        assert_eq!(
            records(&conn),
            [
                ("M31_Ha_1000000_c.xisf".into(), "calibrated".into(), false),
                ("M31_Ha_1000000_c_r.xisf".into(), "registered".into(), false),
            ]
        );

        // Importing the same copies again changes nothing, and an automatic
        // run drops them before reading a header.
        let again = import_frames(
            &mut conn,
            vec![copy_of(&raw, "_c", FrameKind::Calibrated)],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(again.derivatives.already_recorded, 1);
        let known = known_files(&conn, &[copy_of(&raw, "_c", FrameKind::Calibrated).path]).unwrap();
        assert_eq!(known.len(), 1);
    }

    /// A deleted project stays deleted when its folder is imported again:
    /// neither its lights nor the calibrated copies paired with them come
    /// back, as lights or as copies.
    #[test]
    fn importing_a_deleted_projects_files_again_brings_nothing_back() {
        use psf_studio_core::image_io::FrameKind;
        let mut conn = fresh_conn();
        let raw = timed("M31", "Ha", 1_000_000);
        let files = || {
            vec![
                raw.clone(),
                copy_of(&raw, "_c", FrameKind::Calibrated),
                copy_of(&raw, "_c_r", FrameKind::Registered),
            ]
        };
        import_frames(&mut conn, files(), &ImportOptions::default()).unwrap();
        let project: i64 = conn
            .query_row("SELECT Id FROM project", [], |row| row.get(0))
            .unwrap();
        let none = std::collections::BTreeSet::new();
        let plan = crate::commands::project_removal::plan(&conn, project, &none)
            .unwrap()
            .unwrap();
        crate::commands::project_removal::remove(&conn, project, &plan.digest, &none, 1).unwrap();

        let again = import_frames(&mut conn, files(), &ImportOptions::default()).unwrap();
        assert_eq!(again.imported, 0, "{again:?}");
        assert_eq!(again.derivatives.paired, 0);
        let rows: i64 = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM project) + (SELECT COUNT(*) FROM acquiredimage)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(rows, 0);
        let paths: Vec<PathBuf> = files().into_iter().map(|frame| frame.path).collect();
        assert_eq!(known_files(&conn, &paths).unwrap().len(), 3);

        // Allowed back, the next import adds the light again with its copies.
        let deletion = crate::commands::project_removal::deletions(&conn).unwrap()[0].id;
        assert!(crate::commands::project_removal::allow_back(&conn, deletion, 2).unwrap());
        assert!(known_files(&conn, &paths).unwrap().is_empty());
        let back = import_frames(&mut conn, files(), &ImportOptions::default()).unwrap();
        assert_eq!((back.imported, back.derivatives.paired), (1, 2), "{back:?}");
    }

    #[test]
    fn a_raw_and_its_copies_in_one_run_make_one_light() {
        use psf_studio_core::image_io::FrameKind;
        let mut conn = fresh_conn();
        let raw = timed("M31", "Ha", 1_000_000);
        let outcome = import_frames(
            &mut conn,
            vec![
                copy_of(&raw, "_c", FrameKind::Calibrated),
                raw.clone(),
                copy_of(&raw, "_c_r", FrameKind::Registered),
            ],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(outcome.imported, 1);
        assert_eq!(outcome.calibrated_lights, 0);
        assert_eq!(outcome.derivatives.paired, 2);
        assert!(file_name_of(&conn, 1).ends_with("M31_Ha_1000000.fits"));
    }

    #[test]
    fn calibrated_only_frames_become_lights_and_a_later_raw_takes_them_over() {
        use psf_studio_core::image_io::FrameKind;
        let mut conn = fresh_conn();
        let raw = timed("M31", "Ha", 1_000_000);
        let outcome = import_frames(
            &mut conn,
            vec![
                copy_of(&raw, "_c", FrameKind::Calibrated),
                copy_of(&raw, "_c_cc", FrameKind::Calibrated),
                copy_of(&raw, "_c_r", FrameKind::Registered),
            ],
            &ImportOptions::default(),
        )
        .unwrap();
        // One light for the acquisition, not one per copy.
        assert_eq!(outcome.imported, 1);
        assert_eq!(outcome.calibrated_lights, 1);
        // The most processed calibrated copy is the light; the plain
        // calibrated and the registered copies are its other options.
        assert_eq!(outcome.derivatives.paired, 2);
        assert_eq!(outcome.derivatives.superseded, 0);
        let (id, guid): (i64, String) = conn
            .query_row("SELECT Id, guid FROM acquiredimage", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        let primary = file_name_of(&conn, id);
        assert!(primary.ends_with("_c_cc.xisf"), "{primary}");
        conn.execute("UPDATE acquiredimage SET gradingStatus = 1", [])
            .unwrap();

        // The raw arrives later: the light takes it over and keeps its row.
        let outcome =
            import_frames(&mut conn, vec![raw.clone()], &ImportOptions::default()).unwrap();
        assert_eq!((outcome.imported, outcome.raw_adopted), (0, 1));
        let (count, kept_id, kept_guid, grade): (i64, i64, String, i64) = conn
            .query_row(
                "SELECT COUNT(*), Id, guid, gradingStatus FROM acquiredimage",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!((count, kept_id, kept_guid, grade), (1, id, guid, 1));
        assert!(file_name_of(&conn, id).ends_with("M31_Ha_1000000.fits"));
        assert!(records(&conn).iter().all(|(_, _, primary)| !primary));
    }

    #[test]
    fn a_registered_copy_with_no_light_is_left_out() {
        use psf_studio_core::image_io::FrameKind;
        let mut conn = fresh_conn();
        let raw = timed("M31", "Ha", 1_000_000);
        let outcome = import_frames(
            &mut conn,
            vec![copy_of(&raw, "_c_r", FrameKind::Registered)],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(outcome.imported, 0);
        assert_eq!(outcome.derivatives.unmatched, 1);
        assert_eq!(outcome.skipped_processed, 1);
    }

    #[test]
    fn a_catalog_without_guids_imports_copies_as_before() {
        // Target Scheduler before schema 22 has no acquiredimage.guid, so a
        // record would have nothing to point at.
        use psf_studio_core::image_io::FrameKind;
        let mut conn = fresh_conn();
        let indexes: Vec<String> = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'index'
                 AND tbl_name = 'acquiredimage' AND sql LIKE '%guid%'",
            )
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        for index in indexes {
            conn.execute_batch(&format!("DROP INDEX \"{index}\""))
                .unwrap();
        }
        conn.execute_batch("ALTER TABLE acquiredimage DROP COLUMN guid")
            .unwrap();
        assert!(!crate::frame_derivatives::catalog_has_guids(&conn));
        let raw = timed("M31", "Ha", 1_000_000);
        let outcome = import_frames(
            &mut conn,
            vec![raw.clone(), copy_of(&raw, "_c", FrameKind::Calibrated)],
            &ImportOptions::default(),
        );
        // Import itself may refuse a guid-less catalog; it must not fail on
        // pairing.
        if let Ok(outcome) = outcome {
            assert_eq!(outcome.derivatives, Default::default());
        } else {
            let error = format!("{:#}", outcome.unwrap_err());
            assert!(!error.contains("guid in SELECT"), "{error}");
        }
    }

    #[test]
    fn without_pairing_a_calibrated_copy_imports_as_before() {
        use psf_studio_core::image_io::FrameKind;
        let mut conn = fresh_conn();
        let raw = timed("M31", "Ha", 1_000_000);
        let options = ImportOptions {
            pair_derivatives: false,
            ..Default::default()
        };
        let outcome = import_frames(
            &mut conn,
            vec![raw.clone(), copy_of(&raw, "_c", FrameKind::Calibrated)],
            &options,
        )
        .unwrap();
        assert_eq!(outcome.imported, 2);
        assert!(!crate::frame_derivatives::schema_exists(&conn));
    }

    #[test]
    fn a_light_from_another_rig_is_left_out_once_the_catalog_knows_its_own() {
        // A fresh catalog knows no rig: the first import takes what it is
        // given and learns the rig from it.
        let mut conn = fresh_conn();
        let outcome = import_frames(
            &mut conn,
            vec![light("M31", "Ha", 1_000)],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(outcome.imported, 1);
        let rigs = psf_stacking::calibration::known_rigs(&conn).unwrap();
        assert_eq!(rigs.len(), 1);
        assert_eq!(rigs[0].name, "EdgeHD · ASI2600");

        // A frame from another instrument that found its way into this
        // catalog's folders is set aside and named, not filed.
        let mut stranger = light("Sh2 230", "Ha", 2_000);
        stranger.telescope = Some("SpaceCat61".into());
        stranger.camera = Some("ZWO ASI2600MM Pro".into());
        stranger.focal_length_mm = Some(300.0);
        let outcome =
            import_frames(&mut conn, vec![stranger.clone()], &ImportOptions::default()).unwrap();
        assert_eq!(outcome.imported, 0);
        assert_eq!(outcome.skipped_other_rig, 1);
        assert_eq!(outcome.other_rigs.len(), 1);
        assert_eq!(outcome.other_rigs[0].rig, "SpaceCat61 · ZWO ASI2600MM Pro");
        assert_eq!(outcome.other_rigs[0].frames, 1);
        assert!(outcome.other_rigs[0]
            .example
            .ends_with("Sh2 230_Ha_2000.fits"));
        let targets: i64 = conn
            .query_row("SELECT COUNT(*) FROM target", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            targets, 1,
            "no project or target is made for a stranger's frame"
        );

        // The same frame with the other rig accepted is filed, and the
        // catalog now knows both rigs.
        let options = ImportOptions {
            accept_other_rigs: true,
            ..Default::default()
        };
        let outcome = import_frames(&mut conn, vec![stranger], &options).unwrap();
        assert_eq!(outcome.imported, 1);
        assert_eq!(outcome.skipped_other_rig, 0);
        assert_eq!(
            psf_stacking::calibration::known_rigs(&conn).unwrap().len(),
            2
        );
    }

    #[test]
    fn a_light_that_names_no_rig_is_never_a_stranger() {
        let mut conn = fresh_conn();
        import_frames(
            &mut conn,
            vec![light("M31", "Ha", 1_000)],
            &ImportOptions::default(),
        )
        .unwrap();
        let mut anonymous = light("M31", "OIII", 2_000);
        anonymous.telescope = None;
        anonymous.camera = None;
        let outcome = import_frames(&mut conn, vec![anonymous], &ImportOptions::default()).unwrap();
        assert_eq!((outcome.imported, outcome.skipped_other_rig), (1, 0));
        // The same scope under a name written differently is still this rig.
        let mut spelled = light("M31", "SII", 3_000);
        spelled.telescope = Some(" edgehd ".into());
        let outcome = import_frames(&mut conn, vec![spelled], &ImportOptions::default()).unwrap();
        assert_eq!((outcome.imported, outcome.skipped_other_rig), (1, 0));
        // So is the same scope with a camera the driver names differently,
        // or a new camera on it; the scope is the rig's identity.
        let mut renamed = light("M31", "L", 4_000);
        renamed.camera = Some("ASI Camera (1) (ASCOM)".into());
        let outcome = import_frames(&mut conn, vec![renamed], &ImportOptions::default()).unwrap();
        assert_eq!((outcome.imported, outcome.skipped_other_rig), (1, 0));
        // A frame naming only a camera is judged by the camera.
        let mut camera_only = light("M31", "R", 5_000);
        camera_only.telescope = None;
        camera_only.camera = Some("QHY600".into());
        let outcome =
            import_frames(&mut conn, vec![camera_only], &ImportOptions::default()).unwrap();
        assert_eq!((outcome.imported, outcome.skipped_other_rig), (0, 1));
    }

    #[test]
    fn imports_into_fresh_db() {
        let mut conn = fresh_conn();
        let frames = vec![
            light("M31", "Ha", 1_000),
            light("M31", "OIII", 2_000),
            light("M33", "Ha", 3_000),
        ];
        let outcome = import_frames(&mut conn, frames, &ImportOptions::default()).unwrap();
        assert_eq!(outcome.imported, 3);
        assert_eq!(outcome.projects_created, 2);
        assert_eq!(outcome.targets_created, 2);
        assert_eq!(outcome.templates_created, 2);
        assert_eq!(outcome.plans_created, 3);

        // Rows landed and carry guids + Pending status.
        let (count, with_guid): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COUNT(guid) FROM acquiredimage WHERE gradingStatus = 0",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(count, 3);
        assert_eq!(with_guid, 3);

        // RA stored in hours.
        let ra: f64 = conn
            .query_row("SELECT ra FROM target WHERE name = 'M31'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert!((ra - 10.68 / 15.0).abs() < 1e-9);
        let epoch: i64 = conn
            .query_row(
                "SELECT epochcode FROM target WHERE name = 'M31'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(epoch, 2);

        // Rule weights exist for both projects.
        let weights: i64 = conn
            .query_row("SELECT COUNT(*) FROM ruleweight", [], |row| row.get(0))
            .unwrap();
        assert_eq!(weights, 16);

        // Metadata parses and has no fabricated star metrics.
        let metadata: String = conn
            .query_row("SELECT metadata FROM acquiredimage LIMIT 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&metadata).unwrap();
        assert!(value.get("FileName").is_some());
        assert!(value.get("DetectedStars").is_none());
        assert!(value.get("HFR").is_none());
    }

    #[test]
    fn a_file_target_scheduler_recorded_elsewhere_is_not_imported_again() {
        // Target Scheduler recorded the frame on the capture computer, under
        // another profile and target; the import reads the copy on the
        // server (#1100).
        let mut conn = fresh_conn();
        let frame = light("M31", "Ha", 1_000);
        import_frames(&mut conn, vec![frame.clone()], &ImportOptions::default()).unwrap();
        conn.execute(
            "UPDATE acquiredimage SET profileId = 'ts-profile',
                 metadata = json_set(metadata, '$.FileName', ?1, '$.GuidingRMS', 0.5)",
            [format!(
                r"C:\Users\astro\Documents\N.I.N.A\{}",
                frame.basename()
            )],
        )
        .unwrap();
        let elsewhere = FrameMeta {
            path: PathBuf::from(format!("/capture/Session_2026-01-01/{}", frame.basename())),
            object: Some("Andromeda".into()),
            ..frame
        };
        let outcome = import_frames(&mut conn, vec![elsewhere], &ImportOptions::default()).unwrap();
        assert_eq!((outcome.skipped_existing, outcome.imported), (1, 0));
    }

    #[test]
    fn reimport_skips_existing_by_basename() {
        let mut conn = fresh_conn();
        let frames = vec![light("M31", "Ha", 1_000)];
        import_frames(&mut conn, frames.clone(), &ImportOptions::default()).unwrap();

        let outcome = import_frames(&mut conn, frames, &ImportOptions::default()).unwrap();
        assert_eq!(outcome.skipped_existing, 1);
        assert_eq!(outcome.imported, 0);
        assert_eq!(outcome.projects_created, 0);

        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM acquiredimage", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn incremental_import_reuses_templates() {
        let mut conn = fresh_conn();
        import_frames(
            &mut conn,
            vec![light("M31", "Ha", 1_000)],
            &ImportOptions::default(),
        )
        .unwrap();

        let outcome = import_frames(
            &mut conn,
            vec![light("M31", "Ha", 2_000)],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(outcome.imported, 1);
        assert_eq!(outcome.templates_created, 0);
        assert_eq!(outcome.templates_reused, 1);

        let templates: i64 = conn
            .query_row("SELECT COUNT(*) FROM exposuretemplate", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(templates, 1);
    }

    #[test]
    fn derives_exposure_template_capture_settings_and_default_from_frames() {
        let mut conn = fresh_conn();
        let mut frames = vec![
            light("M31", "Ha", 1_000),
            light("M31", "Ha", 2_000),
            light("M31", "Ha", 3_000),
        ];
        frames[0].exposure_s = Some(180.0);
        frames[1].exposure_s = Some(300.0);
        frames[2].exposure_s = Some(300.0);
        for frame in &mut frames {
            frame.gain = Some(120);
            frame.offset = Some(25);
            frame.binning_x = Some(2);
            frame.binning_y = Some(2);
            frame.readout_mode = Some(3);
        }

        import_frames(&mut conn, frames, &ImportOptions::default()).unwrap();
        let templates: Vec<(String, i64, i64, i64, i64, f64)> = conn
            .prepare(
                "SELECT filtername, gain, offset, bin, readoutmode, defaultexposure
                 FROM exposuretemplate ORDER BY defaultexposure",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        // One template per length, each with that length as its default.
        assert_eq!(
            templates,
            vec![
                ("Ha".into(), 120, 25, 2, 3, 180.0),
                ("Ha".into(), 120, 25, 2, 3, 300.0)
            ]
        );
    }

    #[test]
    fn a_named_readout_mode_rides_beside_the_numeric_one_in_metadata() {
        // Target Scheduler's DTO types `ReadoutMode` as a number, so the name
        // N.I.N.A. writes goes under its own key rather than into that one.
        let mut named = light("M31", "Ha", 1_000);
        named.readout_mode_name = Some("Extend Fullwell 2CMS".into());
        let json: serde_json::Value = serde_json::from_str(&frame_metadata_json(&named)).unwrap();
        assert!(json.get("ReadoutMode").is_none());
        assert_eq!(json["ReadoutModeName"], "Extend Fullwell 2CMS");

        let mut numeric = light("M31", "Ha", 2_000);
        numeric.readout_mode = Some(3);
        let json: serde_json::Value = serde_json::from_str(&frame_metadata_json(&numeric)).unwrap();
        assert_eq!(json["ReadoutMode"], 3);
        assert!(json.get("ReadoutModeName").is_none());
    }

    #[test]
    fn dry_run_rolls_back() {
        let mut conn = fresh_conn();
        let options = ImportOptions {
            dry_run: true,
            ..Default::default()
        };
        let outcome = import_frames(&mut conn, vec![light("M31", "Ha", 1_000)], &options).unwrap();
        assert_eq!(outcome.imported, 1);
        for table in ["acquiredimage", "project", "target", "profilepreference"] {
            let count: i64 = conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 0, "{table} not rolled back");
        }
    }

    /// theatrus/seiza#394: masters from `seiza master` recorded their kind
    /// only in SEIZAMST and were imported as lights with no target. A master
    /// is a calibration frame, and a stack is left out.
    #[test]
    fn masters_and_stacks_never_become_lights() {
        let temp = tempfile::tempdir().unwrap();
        let frame = |name: &str, cards: &[&str]| {
            let path = temp.path().join(name);
            psf_stacking::test_support::write_fits(&path, cards);
            headers::read_frame_meta(&path)
        };
        let frames = vec![
            frame(
                "master-flat.fits",
                &[
                    "SEIZAMST= 'FLAT'",
                    "NCOMBINE=                   20",
                    "FILTER  = 'Ha'",
                ],
            ),
            frame(
                "master-dark.fits",
                &[
                    "SEIZAMST= 'DARK'",
                    "NCOMBINE=                   20",
                    "EXPTIME =                300.0",
                ],
            ),
            frame(
                "M31_stacked.fits",
                &["OBJECT  = 'M31'", "NCOMBINE=                   40"],
            ),
        ];
        let mut conn = fresh_conn();
        let outcome = import_frames(&mut conn, frames.clone(), &ImportOptions::default()).unwrap();
        assert_eq!(outcome.imported, 0);
        assert_eq!(outcome.projects_created, 0);
        assert_eq!(outcome.non_light, 2);
        assert_eq!(outcome.skipped_stacks, 1, "the stack is reported");
        assert_eq!(outcome.calibration.flat, 1);
        assert_eq!(outcome.calibration.dark, 1);
        let count = |sql: &str| -> i64 { conn.query_row(sql, [], |row| row.get(0)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM acquiredimage"), 0);
        assert_eq!(
            count("SELECT COUNT(*) FROM psf_guard_calibration_frame WHERE is_master = 1"),
            2
        );

        // A lights-only run reports the stack as a stack, not as a frame of
        // another type.
        let outcome = import_frames(
            &mut fresh_conn(),
            frames,
            &ImportOptions {
                scope: ImportScope::Lights,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(outcome.imported, 0);
        assert_eq!(outcome.skipped_stacks, 1);
        assert_eq!(outcome.skipped_out_of_scope, 2);
    }

    /// A master light WBPP wrote into `<run>/master/`.
    fn wbpp_master(run: &std::path::Path, file: &str, object: &str) -> FrameMeta {
        FrameMeta {
            path: run.join("master").join(file),
            image_type: Some("MASTER LIGHT".into()),
            processed: true,
            class: psf_studio_core::image_io::FrameClass {
                kind: psf_studio_core::image_io::FrameKind::Integration,
                evidence: psf_studio_core::image_io::KindEvidence::Header,
                producer: psf_studio_core::image_io::Producer::Pixinsight,
                steps: Default::default(),
            },
            ..light(object, "L", 9_000)
        }
    }

    #[test]
    fn a_wbpp_master_goes_to_the_target_its_logged_lights_went_to() {
        let temp = tempfile::tempdir().unwrap();
        let run = temp.path().join("run");
        std::fs::create_dir_all(run.join("logs")).unwrap();
        // The log lists the calibrated, registered copies of two lights.
        let lights = [light("M31", "L", 1_000), light("M31", "L", 2_000)];
        let entries = lights
            .iter()
            .map(|frame| {
                let stem = frame.path.file_stem().unwrap().to_string_lossy();
                format!("[2026-01-01 00:00:00]    [true, \"/w/registered/{stem}_c_r.xisf\", \"\", \"\"],\n")
            })
            .collect::<String>();
        let master = "masterLight_BIN-1_EXPOSURE-300.00s_FILTER-L_mono.xisf";
        std::fs::write(
            run.join("logs").join("20260101000000.log"),
            format!(
                "[2026-01-01 00:00:00] * Begin integration of Light frames\n\
                 [2026-01-01 00:00:00] II.images = [\n{entries}\
                 [2026-01-01 00:00:00] ];\n\
                 [2026-01-01 00:00:00] * Writing master Light frame:\n\
                 [2026-01-01 00:00:00] /w/master/{master}\n\
                 [2026-01-01 00:00:00] * End integration of Light frames\n"
            ),
        )
        .unwrap();
        // WBPP copied OBJECT from somewhere else: the log decides.
        let mut frames = lights.to_vec();
        frames.push(wbpp_master(&run, master, "Something else"));
        frames.push(wbpp_master(
            &run,
            "masterLight_BIN-1_EXPOSURE-300.00s_FILTER-L_mono_drizzle_2x.xisf",
            "Something else",
        ));

        let mut conn = fresh_conn();
        let outcome = import_frames(&mut conn, frames.clone(), &ImportOptions::default()).unwrap();
        assert_eq!(outcome.imported, 2, "the master is not a light");
        assert_eq!(outcome.skipped_stacks, 0);
        assert_eq!(
            outcome.wbpp_other_versions, 1,
            "the drizzled copy is left out"
        );
        assert_eq!(outcome.wbpp_masters.len(), 1);
        let plan = &outcome.wbpp_masters[0];
        assert_eq!(plan.file, master);
        assert_eq!(plan.filter, "L");
        assert_eq!(plan.frames, Some(2));
        assert_eq!(plan.matched_by.as_deref(), Some("log"));
        assert_eq!(plan.target.as_deref(), Some("M31"));
        assert_eq!(plan.output_dir, run.display().to_string());
        let target_id: i32 = conn
            .query_row("SELECT targetId FROM acquiredimage LIMIT 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(plan.target_id, Some(target_id));
        let count = |sql: &str| -> i64 { conn.query_row(sql, [], |row| row.get(0)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM acquiredimage"), 2);

        // A preview names the target but no rolled-back row.
        let preview = import_frames(
            &mut fresh_conn(),
            frames,
            &ImportOptions {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(preview.wbpp_masters[0].target.as_deref(), Some("M31"));
        assert_eq!(preview.wbpp_masters[0].target_id, None);
    }

    #[test]
    fn a_wbpp_master_without_a_log_matches_by_name_and_otherwise_says_why() {
        let temp = tempfile::tempdir().unwrap();
        let mut conn = fresh_conn();
        seed_existing_target(&conn, "M31", 10.68, 41.27);
        let master = wbpp_master(
            temp.path(),
            "masterLight_BIN-1_EXPOSURE-300.00s_FILTER-Ha_mono.xisf",
            "M31",
        );
        let far = FrameMeta {
            object: Some("NGC 7000".into()),
            ra_deg: Some(314.0),
            dec_deg: Some(44.0),
            ..wbpp_master(
                &temp.path().join("other"),
                "masterLight_BIN-1_EXPOSURE-300.00s_FILTER-Ha_mono.xisf",
                "M31",
            )
        };
        let outcome =
            import_frames(&mut conn, vec![master, far], &ImportOptions::default()).unwrap();
        assert_eq!(outcome.imported, 0);
        assert_eq!(outcome.wbpp_masters.len(), 2);
        let near = &outcome.wbpp_masters[0];
        assert_eq!(near.matched_by.as_deref(), Some("name"));
        assert_eq!((near.project_id, near.target_id), (Some(10), Some(20)));
        assert_eq!(near.log, None);
        let far = &outcome.wbpp_masters[1];
        assert_eq!(far.target_id, None);
        assert!(far.reason.is_some());

        // A calibration-only run leaves masters out.
        let outcome = import_frames(
            &mut conn,
            vec![wbpp_master(
                temp.path(),
                "masterLight_BIN-1_EXPOSURE-300.00s_FILTER-Ha_mono.xisf",
                "M31",
            )],
            &ImportOptions {
                scope: ImportScope::Calibration,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(outcome.wbpp_masters.is_empty());
    }

    #[test]
    fn calibration_frames_are_cataloged_without_scheduler_rows() {
        let mut conn = fresh_conn();
        let mut dark = light("M31", "Ha", 1_000);
        dark.image_type = Some("DARK".into());
        let outcome = import_frames(&mut conn, vec![dark], &ImportOptions::default()).unwrap();
        assert_eq!(outcome.non_light, 1);
        assert_eq!(outcome.imported, 0);
        assert_eq!(outcome.calibration.imported, 1);
        assert_eq!(outcome.calibration.dark, 1);
        let scheduler_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM acquiredimage", [], |row| row.get(0))
            .unwrap();
        let calibration_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM psf_guard_calibration_frame",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(scheduler_rows, 0);
        assert_eq!(calibration_rows, 1);
    }

    #[test]
    fn twilight_flats_never_create_scheduler_rows() {
        for scope in [
            ImportScope::All,
            ImportScope::Lights,
            ImportScope::Calibration,
        ] {
            let mut conn = fresh_conn();
            seed_existing_target(&conn, "M31", 10.68, 41.27);
            conn.execute_batch(
                "INSERT INTO exposuretemplate
                    (profileId, name, filtername, gain, offset, bin, defaultexposure,
                     moonavoidanceenabled, ditherevery, guid)
                 VALUES ('p1', 'BLong', 'B', -1, -1, 1, 300, 1, 3, 'template-guid');",
            )
            .unwrap();
            let mut frame = flat("B", 1_000);
            frame.image_type = Some("TWILIGHT FLAT".into());
            frame.object = Some("M31".into());
            frame.exposure_s = Some(0.04);
            frame.gain = Some(100);
            frame.offset = Some(30);
            let outcome = import_frames(
                &mut conn,
                vec![frame],
                &ImportOptions {
                    scope,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(outcome.imported, 0, "{scope:?}");
            assert_eq!(outcome.templates_created, 0, "{scope:?}");
            assert_eq!(outcome.plans_created, 0, "{scope:?}");
            assert_eq!(outcome.projects_created, 0, "{scope:?}");
            assert_eq!(outcome.targets_created, 0, "{scope:?}");
            if scope == ImportScope::Lights {
                assert_eq!(outcome.skipped_out_of_scope, 1);
                assert_eq!(outcome.calibration.imported, 0);
            } else {
                assert_eq!(outcome.calibration.imported, 1);
                assert_eq!(outcome.calibration.flat, 1);
            }
            for table in ["exposureplan", "acquiredimage"] {
                let count: i64 = conn
                    .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                        row.get(0)
                    })
                    .unwrap();
                assert_eq!(count, 0, "{scope:?}: {table}");
            }
            let templates: Vec<(String, i64, i64, f64, bool, i64)> = conn
                .prepare(
                    "SELECT name, gain, offset, defaultexposure, moonavoidanceenabled,
                            ditherevery FROM exposuretemplate",
                )
                .unwrap()
                .query_map([], |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                })
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            assert_eq!(templates, [("BLong".into(), -1, -1, 300.0, true, 3)]);
        }
    }

    #[test]
    fn calibration_dry_run_leaves_no_sibling_tables() {
        let mut conn = fresh_conn();
        let mut bias = light("M31", "Ha", 1_000);
        bias.image_type = Some("BIAS".into());
        let outcome = import_frames(
            &mut conn,
            vec![bias],
            &ImportOptions {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(outcome.calibration.imported, 1);
        assert!(!psf_stacking::calibration::schema_exists(&conn));
    }

    #[test]
    fn multiple_profiles_require_explicit_choice() {
        let mut conn = fresh_conn();
        ensure_profile_preference(&conn, "profile-a").unwrap();
        ensure_profile_preference(&conn, "profile-b").unwrap();
        let err = import_frames(
            &mut conn,
            vec![light("M31", "Ha", 1_000)],
            &ImportOptions::default(),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("--profile-id"), "unexpected error: {err}");
    }

    #[test]
    fn explicit_profile_is_used_and_created() {
        let mut conn = fresh_conn();
        let options = ImportOptions {
            profile_id: Some("my-profile".into()),
            ..Default::default()
        };
        let outcome = import_frames(&mut conn, vec![light("M31", "Ha", 1_000)], &options).unwrap();
        assert_eq!(outcome.profile_id, "my-profile");
        let profile: String = conn
            .query_row("SELECT profileId FROM acquiredimage LIMIT 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(profile, "my-profile");
        // The profilepreference row was created with the constructor guid.
        let guid: Option<String> = conn
            .query_row(
                "SELECT guid FROM profilepreference WHERE profileId = 'my-profile'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(guid.is_some());
    }

    #[test]
    fn exposure_plan_counts_track_frames() {
        let mut conn = fresh_conn();
        import_frames(
            &mut conn,
            vec![
                light("M31", "Ha", 1_000),
                light("M31", "Ha", 2_000),
                light("M31", "Ha", 3_000),
            ],
            &ImportOptions::default(),
        )
        .unwrap();
        let (desired, acquired, accepted, enabled): (i64, i64, i64, i64) = conn
            .query_row(
                "SELECT desired, acquired, accepted, enabled FROM exposureplan",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!((desired, acquired, accepted, enabled), (3, 3, 0, 1));
    }

    /// Seed an existing project + target (profile `p1`) the way a real TS
    /// database would have them: RA stored in decimal hours.
    fn seed_existing_target(conn: &Connection, name: &str, ra_deg: f64, dec_deg: f64) {
        conn.execute_batch(&format!(
            "INSERT INTO profilepreference (profileId, guid) VALUES ('p1', 'pp-guid');
             INSERT INTO project (Id, profileId, name, description, guid)
             VALUES (10, 'p1', 'Existing Project', 'real project', 'proj-guid');
             INSERT INTO target (Id, name, active, ra, dec, epochcode, projectid, guid)
             VALUES (20, '{name}', 1, {ra_hours}, {dec_deg}, 2, 10, 'tgt-guid');",
            name = name,
            ra_hours = ra_deg / 15.0,
            dec_deg = dec_deg,
        ))
        .unwrap();
    }

    #[test]
    fn attaches_by_object_name_to_existing_target() {
        let mut conn = fresh_conn();
        seed_existing_target(&conn, "M31", 10.68, 41.27);

        let outcome = import_frames(
            &mut conn,
            vec![light("M31", "Ha", 1_000)],
            &ImportOptions::default(),
        )
        .unwrap();

        assert_eq!(outcome.attached, 1);
        assert_eq!(outcome.projects_created, 0, "must not synthesize a project");
        assert_eq!(outcome.targets_created, 0);
        assert_eq!(outcome.attach_summaries.len(), 1);
        assert_eq!(outcome.attach_summaries[0].matched_by, "name");
        assert_eq!(outcome.attach_summaries[0].target, "M31");
        assert_eq!(outcome.attached_target_ids, vec![20]);

        let (project_id, target_id, profile): (i64, i64, String) = conn
            .query_row(
                "SELECT projectId, targetId, profileId FROM acquiredimage",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((project_id, target_id, profile.as_str()), (10, 20, "p1"));
        // The plan landed on the existing target under its profile.
        let (plan_target, plan_profile): (i64, String) = conn
            .query_row("SELECT targetid, profileId FROM exposureplan", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((plan_target, plan_profile.as_str()), (20, "p1"));
    }

    #[test]
    fn attaches_by_coordinates_when_name_differs() {
        let mut conn = fresh_conn();
        // Existing target named differently but at the frame's coordinates.
        seed_existing_target(&conn, "Andromeda Panel 1", 10.68, 41.27);

        let outcome = import_frames(
            &mut conn,
            vec![light("M31", "Ha", 1_000)],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(outcome.attached, 1);
        assert_eq!(outcome.projects_created, 0);
        assert_eq!(outcome.attach_summaries[0].matched_by, "coordinates");
    }

    #[test]
    fn distant_unmatched_frames_still_create_new_structure() {
        let mut conn = fresh_conn();
        seed_existing_target(&conn, "M31", 10.68, 41.27);

        // Unknown object 90 degrees away: nothing to attach to.
        let mut frame = light("Unknown Nebula", "Ha", 1_000);
        frame.ra_deg = Some(180.0);
        frame.dec_deg = Some(-30.0);
        let outcome = import_frames(&mut conn, vec![frame], &ImportOptions::default()).unwrap();
        assert_eq!(outcome.attached, 0);
        assert_eq!(outcome.projects_created, 1);
        assert_eq!(outcome.targets_created, 1);
    }

    #[test]
    fn attach_reuses_matching_plan_and_bumps_acquired() {
        let mut conn = fresh_conn();
        seed_existing_target(&conn, "M31", 10.68, 41.27);
        conn.execute_batch(
            "INSERT INTO exposuretemplate (Id, profileId, name, filtername, gain, offset, bin, readoutmode, guid)
             VALUES (30, 'p1', 'Ha tmpl', 'Ha', 100, 30, 1, -1, 'tmpl-guid');
             INSERT INTO exposureplan (Id, profileId, exposure, desired, acquired, accepted, targetid, exposureTemplateId, enabled, guid)
             VALUES (40, 'p1', 300.0, 50, 7, 3, 20, 30, 1, 'plan-guid');",
        )
        .unwrap();

        let outcome = import_frames(
            &mut conn,
            vec![light("M31", "Ha", 1_000), light("M31", "Ha", 2_000)],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(outcome.attached, 2);
        assert_eq!(outcome.plans_created, 0, "existing plan reused");
        assert_eq!(outcome.templates_created, 0);
        assert_eq!(outcome.templates_reused, 1);

        let (acquired, desired, plan_count): (i64, i64, i64) = conn
            .query_row(
                "SELECT acquired, desired, (SELECT COUNT(*) FROM exposureplan) FROM exposureplan WHERE Id = 40",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((acquired, desired, plan_count), (9, 50, 1));
        let exposure_ids: Vec<i64> = conn
            .prepare("SELECT DISTINCT exposureId FROM acquiredimage")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(exposure_ids, vec![40]);
    }

    #[test]
    fn no_attach_forces_ground_zero() {
        let mut conn = fresh_conn();
        seed_existing_target(&conn, "M31", 10.68, 41.27);
        let outcome = import_frames(
            &mut conn,
            vec![light("M31", "Ha", 1_000)],
            &ImportOptions {
                attach_existing: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(outcome.attached, 0);
        assert_eq!(outcome.projects_created, 1);
    }

    #[test]
    fn fully_attached_import_ignores_profile_ambiguity() {
        // A real DB with several profiles used to make import bail with
        // "pass --profile-id" even when every frame attaches to existing
        // targets and no new structure is needed.
        let mut conn = fresh_conn();
        seed_existing_target(&conn, "M31", 10.68, 41.27);
        ensure_profile_preference(&conn, "p2").unwrap();

        let outcome = import_frames(
            &mut conn,
            vec![light("M31", "Ha", 1_000)],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(outcome.attached, 1);
        assert_eq!(outcome.profile_id, "", "no import profile resolved");
    }

    #[test]
    fn attached_dry_run_writes_nothing_and_clears_ids() {
        let mut conn = fresh_conn();
        seed_existing_target(&conn, "M31", 10.68, 41.27);
        let outcome = import_frames(
            &mut conn,
            vec![light("M31", "Ha", 1_000)],
            &ImportOptions {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(outcome.attached, 1, "preview still reports the attach");
        assert!(outcome.attached_target_ids.is_empty());
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM acquiredimage", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[test]
    fn remove_imported_deletes_only_marker_projects() {
        let mut conn = fresh_conn();
        seed_existing_target(&conn, "M31", 10.68, 41.27);

        // One attached frame (goes to the pre-existing project) and one
        // ground-zero frame (creates a marker project).
        let mut far = light("Far Nebula", "Ha", 2_000);
        far.ra_deg = Some(200.0);
        far.dec_deg = Some(10.0);
        import_frames(
            &mut conn,
            vec![light("M31", "Ha", 1_000), far],
            &ImportOptions::default(),
        )
        .unwrap();

        // Dry run counts, changes nothing.
        let (p, t, _pl, i) = remove_imported(&mut conn, true).unwrap();
        assert_eq!((p, t, i), (1, 1, 1));
        let projects: i64 = conn
            .query_row("SELECT COUNT(*) FROM project", [], |r| r.get(0))
            .unwrap();
        assert_eq!(projects, 2);

        // Live run removes only the marker project and its rows.
        let (p, t, _pl, i) = remove_imported(&mut conn, false).unwrap();
        assert_eq!((p, t, i), (1, 1, 1));
        let (projects, targets, images): (i64, i64, i64) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM project), (SELECT COUNT(*) FROM target),
                        (SELECT COUNT(*) FROM acquiredimage)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        // Pre-existing project/target survive, as does the ATTACHED frame.
        assert_eq!((projects, targets, images), (1, 1, 1));
        let name: String = conn
            .query_row("SELECT name FROM project", [], |r| r.get(0))
            .unwrap();
        assert_eq!(name, "Existing Project");
    }

    #[test]
    fn a_run_that_asks_first_writes_nothing_for_lights_that_match_no_target() {
        use psf_studio_core::image_io::FrameKind;
        let mut conn = fresh_conn();
        import_frames(
            &mut conn,
            vec![light("M31", "Ha", 1_000)],
            &ImportOptions::default(),
        )
        .unwrap();
        let count = |conn: &Connection, table: &str| -> i64 {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
        };
        let tables = [
            "project",
            "target",
            "exposureplan",
            "exposuretemplate",
            "ruleweight",
        ];
        let before: Vec<i64> = tables.iter().map(|table| count(&conn, table)).collect();
        // M42 has only calibrated copies: one would become its light.
        let m42 = FrameMeta {
            ra_deg: Some(83.82),
            dec_deg: Some(-5.39),
            ..timed("M42", "Ha", 2_000_000)
        };
        let outcome = import_frames(
            &mut conn,
            vec![
                light("M31", "Ha", 3_000),
                copy_of(&m42, "_c", FrameKind::Calibrated),
                copy_of(&m42, "_c_cc", FrameKind::Calibrated),
            ],
            &ImportOptions {
                new_targets: NewTargets::Ask,
                ..ImportOptions::default()
            },
        )
        .unwrap();
        assert_eq!(outcome.attached, 1);
        assert_eq!(outcome.new_targets, NewTargets::Ask);
        assert_eq!(outcome.skipped_unmatched, 1);
        assert_eq!(outcome.unmatched[0].target.as_deref(), Some("M42"));
        assert_eq!(
            outcome.calibrated_lights, 0,
            "the held copy is not a light yet"
        );
        assert_eq!(
            outcome.skipped_processed, 0,
            "the held light's other copy waits with it"
        );
        assert_eq!(outcome.projects_created, 0);
        let after: Vec<i64> = tables.iter().map(|table| count(&conn, table)).collect();
        assert_eq!(after, before);
    }

    #[test]
    fn the_light_filters_leave_frames_out_by_reason() {
        let mut conn = fresh_conn();
        let untyped = FrameMeta {
            image_type: None,
            ..light("M31", "Ha", 1_000)
        };
        let unnamed = FrameMeta {
            object: None,
            ra_deg: None,
            dec_deg: None,
            ..light("M31", "Ha", 2_000)
        };
        let short = FrameMeta {
            exposure_s: Some(1.0),
            ..light("M31", "Ha", 3_000)
        };
        let outcome = import_frames(
            &mut conn,
            vec![
                untyped,
                unnamed.clone(),
                unnamed,
                short,
                light("M31", "Ha", 4_000),
                flat("Ha", 5_000),
            ],
            &ImportOptions {
                light_filter: LightFilter {
                    must_say_light: true,
                    require_object: true,
                    min_exposure_seconds: Some(10.0),
                },
                ..ImportOptions::default()
            },
        )
        .unwrap();
        assert_eq!(outcome.imported, 1);
        assert_eq!(outcome.skipped_by_filter, 4);
        let reasons: Vec<(LeftOutReason, usize)> = outcome
            .left_out
            .iter()
            .map(|left| (left.reason, left.frames))
            .collect();
        assert_eq!(
            reasons,
            vec![
                (LeftOutReason::NoImageType, 1),
                (LeftOutReason::NoTargetName, 2),
                (LeftOutReason::ShortExposure, 1),
            ]
        );
        assert_eq!(
            outcome.calibration.flat, 1,
            "the filters leave calibration frames alone"
        );
    }

    #[test]
    fn the_walk_skips_excluded_and_ignored_folders_without_entering_them() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Images");
        let touch = |relative: &str| {
            let path = root.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        };
        touch("M31/LIGHT/m31_001.fits");
        touch("Hocus Focus/AutoFocus_1/attempt01/af_001.fits");
        touch("Hocus Focus/AutoFocus_1/attempt01/af_002.fits");
        touch("PierCam/2026-10-01/timelapse_001.fits");
        touch("PierCam/.psfguardignore");
        touch("M31/LIGHT/m31_002_snapshot.fits");
        let rules = scan_rules::ScanRules {
            exclude: vec!["Images\\Hocus Focus".into(), "*_snapshot*".into()],
            ..Default::default()
        };
        // A pattern with a folder in it, written with a backslash, reads
        // from the configured root above the folder walked.
        let filter = rules.path_filter(&[dir.path().to_path_buf()]).unwrap();
        let collected = collect_image_files(std::slice::from_ref(&root), &filter).unwrap();
        assert_eq!(collected.files, vec![root.join("M31/LIGHT/m31_001.fits")]);
        assert_eq!(
            collected.skipped,
            ScanRuleReport {
                files_skipped: 1,
                folders_skipped: 1,
                ignored_folders: 1,
            }
        );
        // With no rules the ignore file still holds.
        let plain = collect_fits_files(std::slice::from_ref(&root)).unwrap();
        assert_eq!(plain.len(), 4);
        assert!(!plain
            .iter()
            .any(|path| path.starts_with(root.join("PierCam"))));

        // A walk that starts inside either folder, as a Review of held
        // frames does, reads nothing from it.
        let inside = [
            root.join("Hocus Focus").join("AutoFocus_1"),
            root.join("PierCam").join("2026-10-01"),
        ];
        let collected = collect_image_files(&inside, &filter).unwrap();
        assert!(collected.files.is_empty(), "{:?}", collected.files);
        assert_eq!(
            collected.skipped,
            ScanRuleReport {
                files_skipped: 0,
                folders_skipped: 1,
                ignored_folders: 1,
            }
        );
    }

    #[test]
    fn position_matching_is_a_choice() {
        let created = |conn: &mut Connection| {
            import_frames(
                conn,
                vec![light("M31", "Ha", 1_000)],
                &ImportOptions::default(),
            )
            .unwrap();
        };
        // Named differently, at M31's position.
        let renamed = || FrameMeta {
            path: PathBuf::from("/data/andromeda_2000.fits"),
            ..light("Andromeda", "Ha", 2_000)
        };
        // No OBJECT at all, at M31's position, as an autofocus frame has.
        let unnamed = || FrameMeta {
            path: PathBuf::from("/data/af_3000.fits"),
            object: None,
            ..light("M31", "Ha", 3_000)
        };
        let off = ImportOptions {
            match_by_position: false,
            ..ImportOptions::default()
        };

        let mut conn = fresh_conn();
        created(&mut conn);
        let outcome = import_frames(&mut conn, vec![renamed(), unnamed()], &off).unwrap();
        assert_eq!(outcome.attached, 0, "off: only a name match attaches");
        assert_eq!(outcome.targets_created, 2);

        let mut conn = fresh_conn();
        created(&mut conn);
        let outcome = import_frames(
            &mut conn,
            vec![renamed(), unnamed()],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(outcome.attached, 2, "on: both attach to M31 by position");
        assert_eq!(outcome.attach_summaries[0].matched_by, "coordinates");
        assert_eq!(outcome.targets_created, 0);

        // A name match attaches either way.
        let mut conn = fresh_conn();
        created(&mut conn);
        let outcome = import_frames(&mut conn, vec![light("m31", "Ha", 4_000)], &off).unwrap();
        assert_eq!(outcome.attached, 1);
        assert_eq!(outcome.attach_summaries[0].matched_by, "name");
    }

    /// A catalog with M31's L 300 s plan, its project made by an import or,
    /// with `foreign`, by Target Scheduler, and the plan's acquired count.
    fn catalog_with_m31_plan(foreign: bool) -> Connection {
        let mut conn = fresh_conn();
        import_frames(
            &mut conn,
            vec![light("M31", "L", 1_000)],
            &ImportOptions::default(),
        )
        .unwrap();
        if foreign {
            conn.execute(
                "UPDATE project SET description = 'Made in Target Scheduler'",
                [],
            )
            .unwrap();
        }
        conn
    }

    fn scheduling_rows(conn: &Connection) -> (i64, i64, i64, i64) {
        let count = |sql: &str| -> i64 { conn.query_row(sql, [], |row| row.get(0)).unwrap() };
        (
            count("SELECT COUNT(*) FROM exposuretemplate"),
            count("SELECT COUNT(*) FROM exposureplan"),
            count("SELECT IFNULL(SUM(acquired), 0) FROM exposureplan"),
            count("SELECT COUNT(*) FROM acquiredimage"),
        )
    }

    /// A new L 300 s frame with a plan, a 3 s one and an Ha one without.
    fn night_for_m31() -> Vec<FrameMeta> {
        vec![
            light("M31", "L", 2_000),
            FrameMeta {
                exposure_s: Some(3.0),
                ..light("M31", "L", 3_000)
            },
            light("M31", "Ha", 4_000),
        ]
    }

    #[test]
    fn a_run_that_asks_first_adds_only_image_rows_to_a_scheduler_project() {
        let mut conn = catalog_with_m31_plan(true);
        let (templates, plans, acquired, images) = scheduling_rows(&conn);
        let outcome = import_frames(
            &mut conn,
            night_for_m31(),
            &ImportOptions {
                new_targets: NewTargets::Ask,
                ..ImportOptions::default()
            },
        )
        .unwrap();
        assert_eq!(outcome.attached, 1, "the L 300 s frame has a plan");
        assert_eq!(outcome.attach_summaries[0].plans_raised, 0);
        assert_eq!(outcome.skipped_unplanned, 2);
        let held: Vec<(Option<&str>, Option<f64>)> = outcome
            .unplanned
            .iter()
            .map(|group| (group.filter.as_deref(), group.exposure_s))
            .collect();
        assert_eq!(
            held,
            vec![(Some("Ha"), Some(300.0)), (Some("L"), Some(3.0))]
        );
        assert_eq!(outcome.unplanned[0].folders, vec!["/data".to_string()]);
        assert_eq!((outcome.templates_created, outcome.plans_created), (0, 0));
        assert_eq!(
            scheduling_rows(&conn),
            (templates, plans, acquired, images + 1),
            "one image row, and no template, plan or count changed"
        );

        // Leave out does the same, without the review.
        let mut conn = catalog_with_m31_plan(true);
        let outcome = import_frames(
            &mut conn,
            night_for_m31(),
            &ImportOptions {
                new_targets: NewTargets::Skip,
                ..ImportOptions::default()
            },
        )
        .unwrap();
        assert_eq!((outcome.attached, outcome.skipped_unplanned), (1, 2));
    }

    #[test]
    fn a_project_an_import_made_still_gets_plans_and_counts() {
        let mut conn = catalog_with_m31_plan(false);
        let (templates, plans, acquired, images) = scheduling_rows(&conn);
        let outcome = import_frames(
            &mut conn,
            night_for_m31(),
            &ImportOptions {
                new_targets: NewTargets::Ask,
                ..ImportOptions::default()
            },
        )
        .unwrap();
        assert_eq!(outcome.attached, 3);
        assert_eq!(outcome.skipped_unplanned, 0);
        let summary = &outcome.attach_summaries[0];
        assert_eq!((summary.plans_created, summary.plans_raised), (2, 1));
        // Ha needs a template, and so do the 3 s L lights: the L template's
        // default is 300 s.
        assert_eq!(outcome.templates_created, 2);
        assert_eq!(
            scheduling_rows(&conn),
            (templates + 2, plans + 2, acquired + 3, images + 3)
        );
    }

    #[test]
    fn a_preview_says_which_plans_it_would_add_or_raise() {
        // A person's import keeps changing scheduling anywhere, and the
        // preview says so before they confirm.
        let mut conn = catalog_with_m31_plan(true);
        let before = scheduling_rows(&conn);
        let outcome = import_frames(
            &mut conn,
            night_for_m31(),
            &ImportOptions {
                dry_run: true,
                ..ImportOptions::default()
            },
        )
        .unwrap();
        let summary = &outcome.attach_summaries[0];
        assert_eq!(
            (summary.frames, summary.plans_created, summary.plans_raised),
            (3, 2, 1)
        );
        assert_eq!((outcome.plans_created, outcome.plans_raised), (2, 1));
        assert_eq!(outcome.templates_created, 2);
        assert_eq!(scheduling_rows(&conn), before, "a preview writes nothing");
    }

    /// M31's project made by Target Scheduler, its L plan left at exposure
    /// -1 so it runs at the template's 300 s default.
    fn catalog_with_m31_default_plan() -> Connection {
        let conn = catalog_with_m31_plan(true);
        conn.execute("UPDATE exposureplan SET exposure = -1", [])
            .unwrap();
        conn.execute("UPDATE exposuretemplate SET defaultexposure = 300", [])
            .unwrap();
        conn
    }

    fn plan_rows(conn: &Connection) -> Vec<(i64, f64, i64)> {
        let mut stmt = conn
            .prepare("SELECT Id, exposure, acquired FROM exposureplan ORDER BY Id")
            .unwrap();
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn a_plan_left_at_the_template_default_takes_frames_of_that_length() {
        let night = || {
            vec![
                light("M31", "L", 2_000),
                FrameMeta {
                    exposure_s: Some(120.0),
                    ..light("M31", "L", 3_000)
                },
            ]
        };

        // Ask first: the 300 s frame is an image row on the -1 plan, whose
        // counts stay; the 120 s frame has no plan and waits.
        let mut conn = catalog_with_m31_default_plan();
        let plans = plan_rows(&conn);
        let outcome = import_frames(
            &mut conn,
            night(),
            &ImportOptions {
                new_targets: NewTargets::Ask,
                ..ImportOptions::default()
            },
        )
        .unwrap();
        assert_eq!(outcome.attached, 1);
        assert_eq!(outcome.skipped_unplanned, 1);
        assert_eq!(outcome.unplanned[0].exposure_s, Some(120.0));
        assert_eq!(plan_rows(&conn), plans);

        // Create, as a person's import runs: the same frame raises that
        // plan instead of adding a second one beside it.
        let mut conn = catalog_with_m31_default_plan();
        let plans = plan_rows(&conn);
        let outcome = import_frames(
            &mut conn,
            vec![light("M31", "L", 2_000)],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!((outcome.plans_created, outcome.plans_raised), (0, 1));
        let after = plan_rows(&conn);
        assert_eq!(after.len(), plans.len());
        assert_eq!(after[0].2, plans[0].2 + 1);
    }

    #[test]
    fn a_plan_with_its_own_length_wins_over_one_left_at_the_default() {
        let mut conn = catalog_with_m31_default_plan();
        // A second L plan with its own 300 s, added after the default one.
        conn.execute(
            "INSERT INTO exposureplan (profileId, exposure, desired, acquired, accepted,
                                       targetid, exposureTemplateId, enabled, guid)
             SELECT profileId, 300, 5, 0, 0, targetid, exposureTemplateId, 1, 'explicit-plan'
             FROM exposureplan LIMIT 1",
            [],
        )
        .unwrap();
        let before = plan_rows(&conn);
        import_frames(
            &mut conn,
            vec![light("M31", "L", 2_000)],
            &ImportOptions::default(),
        )
        .unwrap();
        let after = plan_rows(&conn);
        assert_eq!(after[0], before[0], "the default plan is left alone");
        assert_eq!(after[1].2, before[1].2 + 1, "the explicit plan takes it");
    }

    /// M31's L 300 s plan made by Target Scheduler on a template left at
    /// the camera's default gain and offset (-1).
    fn catalog_with_m31_camera_default_plan() -> Connection {
        let conn = catalog_with_m31_plan(true);
        conn.execute("UPDATE exposuretemplate SET gain = -1, offset = -1", [])
            .unwrap();
        conn
    }

    #[test]
    fn a_template_left_at_the_camera_default_takes_a_light_with_gain_and_offset() {
        // Ask first: the GAIN=100 OFFSET=30 light is an image row on the
        // plan, not a frame held for having no plan.
        let mut conn = catalog_with_m31_camera_default_plan();
        let before = scheduling_rows(&conn);
        let outcome = import_frames(
            &mut conn,
            vec![light("M31", "L", 2_000)],
            &ImportOptions {
                new_targets: NewTargets::Ask,
                ..ImportOptions::default()
            },
        )
        .unwrap();
        assert_eq!((outcome.attached, outcome.skipped_unplanned), (1, 0));
        assert_eq!(
            scheduling_rows(&conn),
            (before.0, before.1, before.2, before.3 + 1)
        );

        // Create: the same light raises that plan; no twin template or
        // plan appears in a project PSF Guard did not make.
        let mut conn = catalog_with_m31_camera_default_plan();
        let before = scheduling_rows(&conn);
        let outcome = import_frames(
            &mut conn,
            vec![light("M31", "L", 2_000)],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(
            (outcome.templates_created, outcome.templates_reused),
            (0, 1)
        );
        assert_eq!((outcome.plans_created, outcome.plans_raised), (0, 1));
        assert_eq!(
            scheduling_rows(&conn),
            (before.0, before.1, before.2 + 1, before.3 + 1)
        );
    }

    /// M42 L lights at `gain`, shot `ts` seconds in, far from M31.
    fn m42(ts: i64, gain: i64, exposure_s: f64) -> FrameMeta {
        FrameMeta {
            gain: Some(gain),
            exposure_s: Some(exposure_s),
            ra_deg: Some(83.82),
            dec_deg: Some(-5.39),
            ..light("M42", "L", ts)
        }
    }

    /// M42's plans: template gain, offset and default exposure, the plan's
    /// own exposure and acquired count, and the template's id.
    fn m42_plans(conn: &Connection) -> Vec<(i64, i64, f64, f64, i64, i64)> {
        conn.prepare(
            "SELECT IFNULL(t.gain, -1), IFNULL(t.offset, -1), t.defaultexposure, e.exposure,
                    e.acquired, t.Id
             FROM exposureplan e
             JOIN exposuretemplate t ON t.Id = e.exposureTemplateId
             JOIN target g ON g.Id = e.targetid
             WHERE g.name = 'M42'
             ORDER BY t.gain, e.Id",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }

    fn camera_default_template(conn: &Connection) -> i64 {
        conn.query_row(
            "SELECT Id FROM exposuretemplate WHERE gain = -1 AND offset = -1",
            [],
            |row| row.get(0),
        )
        .unwrap()
    }

    #[test]
    fn a_new_plan_takes_a_camera_default_template_of_the_same_length() {
        // A profile whose L template runs at the camera's default gain and
        // offset, 300 s by default. New 300 s lights at gain 100 get their
        // plan on it; no template is added.
        let mut conn = catalog_with_m31_camera_default_plan();
        let template = camera_default_template(&conn);
        let outcome = import_frames(
            &mut conn,
            vec![m42(5_000, 100, 300.0)],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!((outcome.templates_created, outcome.plans_created), (0, 1));
        let plans = m42_plans(&conn);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].5, template);
        assert_eq!(plans[0].4, 1);
    }

    #[test]
    fn a_new_plan_of_another_length_gets_a_template_pinned_to_the_lights() {
        // The same template, but 180 s lights: no template of that length,
        // so one is made with the lights' own gain and offset.
        let mut conn = catalog_with_m31_camera_default_plan();
        let outcome = import_frames(
            &mut conn,
            vec![m42(5_000, 100, 180.0)],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!((outcome.templates_created, outcome.plans_created), (1, 1));
        let plans = m42_plans(&conn);
        assert_eq!(plans.len(), 1);
        assert_eq!((plans[0].0, plans[0].1, plans[0].2), (100, 30, 180.0));
        let name: String = conn
            .query_row(
                "SELECT name FROM exposuretemplate WHERE Id = ?1",
                [plans[0].5],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(name, "L G100 O30 1x1 180s");
    }

    #[test]
    fn a_template_for_the_same_settings_at_another_length_is_not_reused() {
        // M31's L template has the lights' exact gain and offset but a
        // 300 s default; 120 s lights on a new target get their own.
        let mut conn = catalog_with_m31_plan(false);
        let old: i64 = conn
            .query_row("SELECT Id FROM exposuretemplate", [], |row| row.get(0))
            .unwrap();
        let outcome = import_frames(
            &mut conn,
            vec![m42(9_000, 100, 120.0)],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(
            (outcome.templates_created, outcome.templates_reused),
            (1, 0)
        );
        let (template, name, default): (i64, String, f64) = conn
            .query_row(
                "SELECT t.Id, t.name, t.defaultexposure FROM exposureplan e
                 JOIN exposuretemplate t ON t.Id = e.exposureTemplateId
                 JOIN target ON target.Id = e.targetid
                 WHERE target.name = 'M42'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_ne!(template, old);
        assert_eq!((name.as_str(), default), ("L G100 O30 1x1 120s", 120.0));
    }

    #[test]
    fn lights_attach_to_a_plan_of_their_length_on_a_camera_default_template() {
        // M31's plan runs 180 s on the camera-default template, whose own
        // default is 300 s: 180 s lights join that plan.
        let mut conn = catalog_with_m31_camera_default_plan();
        conn.execute("UPDATE exposureplan SET exposure = 180", [])
            .unwrap();
        let before = scheduling_rows(&conn);
        let outcome = import_frames(
            &mut conn,
            vec![FrameMeta {
                exposure_s: Some(180.0),
                ..light("M31", "L", 6_000)
            }],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!((outcome.templates_created, outcome.plans_created), (0, 0));
        assert_eq!(outcome.plans_raised, 1);
        assert_eq!(
            scheduling_rows(&conn),
            (before.0, before.1, before.2 + 1, before.3 + 1)
        );
    }

    #[test]
    fn two_gains_share_one_plan_on_a_camera_default_template_or_get_their_own() {
        // Gains 100 and 0 at 300 s, beside a camera-default 300 s template:
        // one plan on it holds both, with no twin.
        let night = || {
            vec![
                m42(5_000, 100, 300.0),
                m42(5_300, 0, 300.0),
                m42(5_600, 0, 300.0),
            ]
        };
        let mut conn = catalog_with_m31_camera_default_plan();
        let template = camera_default_template(&conn);
        let outcome = import_frames(&mut conn, night(), &ImportOptions::default()).unwrap();
        assert_eq!((outcome.templates_created, outcome.plans_created), (0, 1));
        let plans = m42_plans(&conn);
        assert_eq!(plans.len(), 1, "{plans:?}");
        assert_eq!((plans[0].5, plans[0].4), (template, 3));
        let twins: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM (
                     SELECT 1 FROM exposureplan
                     GROUP BY targetid, exposureTemplateId, exposure
                     HAVING COUNT(*) > 1)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(twins, 0);

        // With no template at all, each gain gets a template pinned to it
        // and a plan of its own.
        let mut conn = fresh_conn();
        let outcome = import_frames(&mut conn, night(), &ImportOptions::default()).unwrap();
        assert_eq!((outcome.templates_created, outcome.plans_created), (2, 2));
        let plans = m42_plans(&conn);
        assert_eq!(
            plans
                .iter()
                .map(|plan| (plan.0, plan.1, plan.4))
                .collect::<Vec<_>>(),
            [(0, 30, 2), (100, 30, 1)]
        );
    }

    #[test]
    fn an_exact_template_wins_over_one_left_at_the_camera_default() {
        let mut conn = catalog_with_m31_camera_default_plan();
        // An exact L G100 O30 template with its own 300 s plan, added after
        // the camera-default one.
        conn.execute_batch(
            "INSERT INTO exposuretemplate (profileId, name, filtername, gain, offset, bin,
                                           readoutmode, defaultexposure, guid)
             SELECT profileId, 'L G100 O30 1x1', 'L', 100, 30, 1, -1, 300, 'exact-template'
             FROM exposuretemplate LIMIT 1;
             INSERT INTO exposureplan (profileId, exposure, desired, acquired, accepted,
                                       targetid, exposureTemplateId, enabled, guid)
             SELECT profileId, 300, 5, 0, 0, targetid,
                    (SELECT Id FROM exposuretemplate WHERE guid = 'exact-template'), 1,
                    'exact-plan'
             FROM exposureplan LIMIT 1;",
        )
        .unwrap();
        let before = plan_rows(&conn);
        let outcome = import_frames(
            &mut conn,
            vec![light("M31", "L", 2_000)],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!((outcome.plans_created, outcome.plans_raised), (0, 1));
        let after = plan_rows(&conn);
        assert_eq!(after[0], before[0], "the camera-default plan is left alone");
        assert_eq!(
            after[1].2,
            before[1].2 + 1,
            "the exact template's plan takes it"
        );

        // A light at another gain still fits only the camera-default one.
        let outcome = import_frames(
            &mut conn,
            vec![FrameMeta {
                gain: Some(0),
                ..light("M31", "L", 3_000)
            }],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!((outcome.plans_created, outcome.plans_raised), (0, 1));
        assert_eq!(plan_rows(&conn)[0].2, before[0].2 + 1);
    }
}
