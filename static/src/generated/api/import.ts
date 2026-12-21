// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

/**
 * Which frames an import run touches.
 */
export type ImportScope = "all" | "lights" | "calibration";

/**
 * What a run does with lights that match no target the catalog has.
 */
export type NewTargets = "create" | "skip" | "ask";

/**
 * When and what an automatic import brings in. A run scans the database's
 * configured image folders, drops every file the catalog already has
 * without reading its header, and imports the rest the way the Import
 * button does, with the same matching rules.
 */
export type AutoImportSettings = {
  enabled: boolean;
  /**
   * Run once when the server or desktop app opens the database.
   */
  on_open: boolean;
  /**
   * Run again this many minutes after the last run. `0` means only on
   * open.
   */
  interval_minutes: number;
  /**
   * Lights, calibration frames, or both.
   */
  scope: ImportScope;
  /**
   * Queue the background quality scan for the frames a run brings in.
   */
  backfill: boolean;
  /**
   * Take lights from a rig the catalog has not recorded. Off by default,
   * as for a manual import.
   */
  accept_other_rigs: boolean;
  /**
   * What a run does with lights that match no target in the catalog.
   * Ask first by default: a run attaches frames to the targets the
   * catalog has and holds the rest for a person to review, because the
   * scheduler database is often shared with N.I.N.A. and synced to the
   * rig. An entry saved before this setting existed reads the same way.
   */
  new_targets: NewTargets;
};

/**
 * What the scan rules left out of a walk, unread.
 */
export type ScanRuleReport = {
  /**
   * Image files an exclude or include pattern left out.
   */
  files_skipped: number;
  /**
   * Folders an exclude pattern left out, with everything below them.
   */
  folders_skipped: number;
  /**
   * Folders a `.psfguardignore` file left out, with everything below.
   */
  ignored_folders: number;
};

/**
 * Why a frame that looked like a light was left out.
 */
export type ImportLeftOutReason = "no_image_type" | "no_target_name" | "short_exposure";

/**
 * Lights left out by one of the database's light filters.
 */
export type ImportLeftOutSummary = {
  reason: ImportLeftOutReason;
  frames: number;
  /**
   * One of the files, so the operator can find the batch.
   */
  example: string;
};

/**
 * Frames from one rig the catalog does not know, left out of a run.
 */
export type ImportOtherRigSummary = {
  /**
   * "SpaceCat61 · ZWO ASI2600MM Pro", as the frames named it.
   */
  rig: string;
  frames: number;
  /**
   * One of the files, so the operator can find the batch.
   */
  example: string;
};

/**
 * Lights of one target name that match no target in the catalog, left out
 * because the run does not create new ones.
 */
export type ImportUnmatchedSummary = {
  /**
   * The frames' OBJECT; absent when they have none.
   */
  target: string | null;
  frames: number;
  /**
   * The folders holding them, so a person can review and import them.
   */
  folders: Array<string>;
};

/**
 * Lights for an existing target in a project PSF Guard did not create,
 * left out because the target has no exposure plan for their template and
 * exposure, and the run does not add one there.
 */
export type ImportUnplannedSummary = {
  project: string;
  target: string;
  filter: string | null;
  exposure_s: number | null;
  frames: number;
  /**
   * The folders holding them, so a person can review and import them.
   */
  folders: Array<string>;
};

/**
 * Per-project report line.
 */
export type ImportProjectSummary = {
  name: string;
  targets: number;
  frames: number;
};

/**
 * One existing target that received attached frames.
 */
export type ImportAttachSummary = {
  project: string;
  target: string;
  frames: number;
  /**
   * `name` or `coordinates` — how the match was made.
   */
  matched_by: string;
  /**
   * Exposure plans this run adds to the target.
   */
  plans_created: number;
  /**
   * Existing plans of the target whose acquired count this run raises.
   */
  plans_raised: number;
};

/**
 * One WBPP master light a folder import found, and where it goes.
 */
export type WbppMasterPlan = {
  /**
   * The master's path.
   */
  path: string;
  /**
   * The master's file name.
   */
  file: string;
  filter: string;
  exposure_seconds: number | null;
  /**
   * The WBPP output folder it came from.
   */
  output_dir: string;
  /**
   * The run's log, when the output folder has one.
   */
  log: string | null;
  /**
   * How many lights the log says the master integrated.
   */
  frames: number | null;
  project_id: number | null;
  target_id: number | null;
  project: string | null;
  target: string | null;
  /**
   * `log`, `name` or `coordinates`: how the target was found.
   */
  matched_by: string | null;
  /**
   * Why the master has no target, when it has none.
   */
  reason: string | null;
  /**
   * The server added it as a WBPP stack after the import.
   */
  added: boolean;
  /**
   * It was a WBPP stack of this target already.
   */
  unchanged: boolean;
  /**
   * Why adding it as a stack failed.
   */
  error: string | null;
};

/**
 * What a pairing run did, for the import report and the logs.
 */
export type DerivativePairingReport = {
  /**
   * Copies recorded against their light this run.
   */
  paired: number;
  /**
   * Copies already recorded, unchanged.
   */
  already_recorded: number;
  /**
   * Copies that lost to a preferred copy of the same kind.
   */
  superseded: number;
  /**
   * Copies that matched several lights with nothing to choose between.
   */
  ambiguous: number;
  /**
   * Copies no light matched.
   */
  unmatched: number;
  /**
   * A few ambiguous files, so the report can name them.
   */
  ambiguous_examples: Array<string>;
};

export type CalibrationImportOutcome = {
  imported: number;
  updated: number;
  skipped_existing: number;
  /**
   * Of those skipped, files that are a second copy of a frame the catalog
   * records at another path.
   */
  twins: number;
  bias: number;
  dark: number;
  dark_flat: number;
  flat: number;
};

export type ImportOutcome = {
  scanned: number;
  unreadable: number;
  non_light: number;
  /**
   * Processing artifacts (masters, calibrated/registered intermediates)
   * left out of the catalog.
   */
  skipped_processed: number;
  /**
   * Stacks left out: an integration that is not a calibration master is
   * never a light.
   */
  skipped_stacks: number;
  /**
   * Master lights WBPP wrote, with the target each belongs to. They are
   * stacks, not lights: the server takes each one with a target in as a
   * WBPP stack after the import.
   */
  wbpp_masters: Array<WbppMasterPlan>;
  /**
   * Other versions of those masters (drizzled or uncropped) left out:
   * one master per filter and exposure is taken from each run.
   */
  wbpp_other_versions: number;
  /**
   * Calibrated and registered copies paired with their lights.
   */
  derivatives: DerivativePairingReport;
  /**
   * Calibrated copies with no raw light, catalogued as the light itself.
   * They are counted in `imported` or `attached` too.
   */
  calibrated_lights: number;
  /**
   * Raw frames that took over a light first catalogued from its
   * calibrated copy, instead of becoming a second row.
   */
  raw_adopted: number;
  /**
   * Renamed files that took over the light catalogued under their old
   * name, whose file was gone, instead of becoming a second light.
   */
  renamed: number;
  /**
   * Frames outside the run's scope (lights during a calibration-only
   * run, and the reverse).
   */
  skipped_out_of_scope: number;
  /**
   * Calibration frames stored in PSF Guard's sibling tables.
   */
  calibration: CalibrationImportOutcome;
  skipped_existing: number;
  /**
   * Lights from a rig the catalog has not recorded, left out unless the
   * run accepts other rigs. See [`ImportOptions::accept_other_rigs`].
   */
  skipped_other_rig: number;
  /**
   * Those frames by rig, for the preview.
   */
  other_rigs: Array<ImportOtherRigSummary>;
  /**
   * Files and folders the scan rules left out before any header was
   * read.
   */
  scan_rules: ScanRuleReport;
  /**
   * Lights the light filters left out.
   */
  skipped_by_filter: number;
  /**
   * Those frames by reason.
   */
  left_out: Array<ImportLeftOutSummary>;
  /**
   * What the run did with lights that match no existing target.
   */
  new_targets: NewTargets;
  /**
   * Lights left out because they match no existing target and the run
   * does not create new ones.
   */
  skipped_unmatched: number;
  /**
   * Those frames by target name, with their folders.
   */
  unmatched: Array<ImportUnmatchedSummary>;
  /**
   * Lights left out because they belong to an existing target in a
   * project PSF Guard did not create, which has no exposure plan for
   * them, and the run does not create targets or plans there.
   */
  skipped_unplanned: number;
  /**
   * Those frames by target, filter and exposure, with their folders.
   */
  unplanned: Array<ImportUnplannedSummary>;
  /**
   * Existing exposure plans whose acquired count the run raises.
   */
  plans_raised: number;
  imported: number;
  /**
   * Frames attached to targets that already existed in the database.
   */
  attached: number;
  projects_created: number;
  targets_created: number;
  templates_created: number;
  templates_reused: number;
  plans_created: number;
  profile_id: string;
  dry_run: boolean;
  project_summaries: Array<ImportProjectSummary>;
  /**
   * Existing targets that gained frames, for the preview/confirm UI.
   */
  attach_summaries: Array<ImportAttachSummary>;
  /**
   * Target row ids created by this import (live runs only). An opt-in
   * database quality job can scan these after the import completes.
   */
  created_target_ids: Array<number>;
  /**
   * Existing target ids that gained frames (live runs only).
   */
  attached_target_ids: Array<number>;
};

/**
 * Progress of the database's newest import or import preview.
 */
export type ImportJobProgress = {
  running: boolean;
  /**
   * Whether the run is a preview, which writes nothing.
   */
  preview: boolean;
  /**
   * `scanning`, `importing`, `complete`, or `error`.
   */
  stage: string;
  /**
   * Directories being imported (for display).
   */
  image_dirs: Array<string>;
  /**
   * Header-scan progress.
   */
  total_files: number;
  scanned_files: number;
  /**
   * Set once the import transaction finishes.
   */
  outcome: ImportOutcome | null;
  started_at: number | null;
  finished_at: number | null;
  error: string | null;
  /**
   * `manual` for the Import button and API, `automatic` for a scheduled
   * or on-open run.
   */
  trigger: string;
  /**
   * Files the automatic prefilter dropped as already cataloged, without
   * reading their headers. Counted into the outcome's `skipped_existing`
   * too; kept apart so the UI can say how cheap the run was.
   */
  prefiltered: number;
};
