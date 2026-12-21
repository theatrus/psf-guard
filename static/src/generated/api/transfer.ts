// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

import type { ImportScope, AutoImportSettings, ImportJobProgress } from './import';

/**
 * How planned files land at the destination.
 */
export type ExportPlacement = "copy" | "hardlink" | "reflink" | "symlink" | "reference";

/**
 * How hard WBPP works at local normalization, as its own Presets dialog
 * puts it. A headless run starts from WBPP's defaults, which are the
 * maximum, so this mostly buys time back on a run that can afford less.
 */
export type WbppQuality = "maximum" | "good" | "fast";

/**
 * Whether light groups integrate the fast, in-memory way. WBPP switches
 * any group of 150 frames or more to it on its own, which a person running
 * headless would never see happen.
 */
export type WbppFastIntegration = "off" | "auto" | "on";

/**
 * Drizzle integration of the light groups, with WBPP's default drop shrink
 * and kernel and its fast overlap tables.
 */
export type WbppDrizzle = "off" | "2x" | "3x";

/**
 * The pixel rejection algorithm for the light integration.
 */
export type WbppRejection = "percentile_clip" | "winsorized_sigma" | "linear_fit" | "esd" | "rcr" | "auto";

/**
 * What a run asks of WBPP beyond the frames.
 */
export type WbppOptions = {
  quality: WbppQuality;
  fast_integration: WbppFastIntegration;
  drizzle: WbppDrizzle;
  /**
   * Crop the integrated masters to the area every frame covers. Absent
   * leaves WBPP's default (on).
   */
  autocrop?: boolean;
  /**
   * The light integration's rejection algorithm. Absent leaves WBPP's
   * default (automatic).
   */
  rejection?: WbppRejection;
};

/**
 * One file WBPP wrote.
 */
export type WbppOutputFile = {
  /**
   * Below the output folder, with forward slashes.
   */
  path: string;
  size_bytes: number;
  /**
   * `master`, `calibrated`, `registered`, `log`, or `other`, from the
   * folder WBPP put it in.
   */
  kind: 'master' | 'calibrated' | 'registered' | 'log' | 'other';
};

/**
 * What became of a run's masters as stacks.
 */
export type WbppStacksTakenIn = {
  /**
   * `importing`, `done`, or `error`.
   */
  state: 'importing' | 'done' | 'error';
  imported: number;
  skipped: number;
  /**
   * Why nothing was taken in, such as a run across several targets.
   */
  error: string | null;
};

/**
 * Progress of the (singleton per-database) WBPP run.
 */
export type WbppRunProgress = {
  running: boolean;
  /**
   * `planning`, `launching`, `running`, `complete`, `error`, or
   * `cancelled`; empty before the first run.
   */
  stage: string;
  /**
   * What was asked for, for display ("project Bubble").
   */
  scope: string;
  /**
   * The run's folder: the script, the launchers, and WBPP's output.
   */
  work_dir: string;
  /**
   * WBPP's output folder below it.
   */
  output_dir: string;
  /**
   * Bytes free where the run folder is, when the run began.
   */
  free_bytes_at_start: number | null;
  options: WbppOptions | null;
  /**
   * Frames the plan named, and how many were lights.
   */
  frames: number;
  lights: number;
  /**
   * Catalog rows whose file was not found, so they are not in the run.
   */
  missing_files: number;
  /**
   * Calibration frames the library keeps out: graded poor, kept out by
   * hand, or marked for stray light. Runs recorded before grading called
   * this `stray_light_darks`.
   */
  kept_out_frames: number;
  /**
   * Lights left out because they can't be calibrated properly, as stacks
   * leave them out when the calibration setting asks.
   */
  uncalibrated_lights: number;
  /**
   * Lights in the run with no flats, which WBPP calibrates without
   * flats ([`psf_guard_import::commands::export::ExportPlan::without_flats`]).
   */
  lights_without_flats: number;
  /**
   * The calibration settings that chose the frames and differ from the
   * defaults, in words with who set them; empty when the defaults did.
   */
  calibration_settings: Array<string>;
  /**
   * The measured flat changes the lights' flats were chosen around, in
   * words with their windows.
   */
  flat_changes: Array<string>;
  /**
   * Lights whose flats are from across such a change, which WBPP may not
   * calibrate as a PSF Guard stack would.
   */
  flat_warnings: number;
  /**
   * The command line, as a person would type it.
   */
  command: string | null;
  pid: number | null;
  started_at: number | null;
  finished_at: number | null;
  exit_code: number | null;
  /**
   * What WBPP's log says: its current step, how many it announced, and
   * its own timing once it closed.
   */
  wbpp_stage: string | null;
  wbpp_steps: number;
  wbpp_elapsed: string | null;
  log_path: string | null;
  log_tail: Array<string>;
  log_errors: Array<string>;
  /**
   * What WBPP wrote, masters first, once it exited.
   */
  outputs: Array<WbppOutputFile>;
  error: string | null;
  /**
   * The project the run stacked, when it was a project, so a save can
   * remember its folder.
   */
  project_id: number | null;
  /**
   * The target the run was for, when it was for one.
   */
  target_id: number | null;
  /**
   * The masters' save below the database's process directory: what was
   * asked for at the start, and how it went.
   */
  publish: WbppPublishOutcome | null;
  /**
   * Taking the masters in as stacks for the Stacks view, once a project's
   * run completes. The next run waits until this finishes, so a page that
   * showed `importing` can refresh its stacks on `done`.
   */
  stacks?: WbppStacksTakenIn;
};

/**
 * What happened to a run's masters when saved to the process directory.
 */
export type WbppPublishOutcome = {
  /**
   * `running`, `complete`, or `error`.
   */
  state: 'running' | 'complete' | 'error';
  /**
   * The folder the masters went to.
   */
  directory: string;
  copied: number;
  total: number;
  current_file: string | null;
  /**
   * Already there with the same size, so left alone.
   */
  skipped_existing: number;
  /**
   * Already there with a different size; left alone and named here.
   */
  conflicts: Array<string>;
  errors: Array<string>;
  finished_at: number | null;
};

/**
 * What a client sees of a queued run: its place in the whole line, since
 * runs from every database share it.
 */
export type WbppQueuedRun = {
  id: string;
  scope: string;
  project_id: number | null;
  target_id: number | null;
  /**
   * 1 is next.
   */
  position: number;
  queued_at: number;
};

/**
 * A WBPP run under way, for the header's queue.
 */
export type WbppActiveRun = {
  db_id: string;
  db_name: string;
  scope: string;
  /**
   * What the run stacks, so the header can link to it.
   */
  project_id: number | null;
  target_id: number | null;
  /**
   * PSF Guard's stage: `planning`, `running`, `publishing`.
   */
  stage: string;
  /**
   * WBPP's own step, from its log.
   */
  wbpp_stage: string | null;
  wbpp_steps: number;
  started_at: number | null;
};

export type WbppQueuedActivity = {
  db_id: string;
  db_name: string;
  id: string;
  scope: string;
  project_id: number | null;
  target_id: number | null;
  /**
   * 1 is next.
   */
  position: number;
  queued_at: number;
};

export type WbppActivity = {
  running: Array<WbppActiveRun>;
  /**
   * The whole line, next first.
   */
  queued: Array<WbppQueuedActivity>;
};

export type WbppRunStatus = {
  /**
   * POST: whether this request started the run now. GET: whether a run is
   * under way.
   */
  started: boolean;
  /**
   * The id this request's run took in the line, when it was queued
   * rather than started.
   */
  queue_id?: string;
  /**
   * This database's runs waiting their turn, with their place in the
   * server-wide line.
   */
  queued: Array<WbppQueuedRun>;
  progress: WbppRunProgress;
};

/**
 * A request to start an outside stacking run for a project, a target or
 * one filter.
 */
export type StartWbppRunRequest = {
  project_id?: number;
  target_id?: number;
  /**
   * Count ungraded lights too. Rejects never go in.
   */
  include_pending?: boolean;
  /**
   * Restrict to one filter name (exact, case-insensitive).
   */
  filter_name?: string;
  options?: WbppOptions;
  /**
   * Further `name=value` automation parameters for the stacking run,
   * passed as given.
   */
  extra_params?: Array<string>;
  /**
   * Display label for the progress line ("project Bubble").
   */
  scope_label?: string;
  /**
   * Where this run's folder goes, overriding the settings for one run.
   */
  work_root?: string;
  /**
   * Save the masters below the database's process directory when the run
   * finishes, in this folder (`<process_dir>/<folder>/master/`).
   */
  publish_folder?: string;
};

/**
 * How much of AstroBin's CSV to fill in.
 */
export type AstroBinDetail = "essentials" | "full";

/**
 * One line of a catalog's filter map: what a filter name meant on this
 * rig, and when. AstroBin knows a filter by its equipment-database id, and
 * a catalog's "G" says nothing about which G; a rig also swaps filters
 * over the years, so an entry can be bounded by nights.
 */
export type AstroBinFilterEntry = {
  /**
   * The entry's row; absent on a new entry the browser sends.
   */
  id?: number;
  /**
   * The filter name as the catalog spells it.
   */
  filter_name: string;
  /**
   * The AstroBin equipment-database id.
   */
  astrobin_id: number;
  /**
   * What the filter is, for the person ("Antlia V-Pro G 36mm").
   */
  label?: string;
  /**
   * First night the entry applies to, `YYYY-MM-DD`; absent means from
   * the start.
   */
  from_night?: string;
  /**
   * Last night the entry applies to, `YYYY-MM-DD`; absent means onward.
   */
  to_night?: string;
};

/**
 * A filter name the catalog's lights carry and the nights it spans, so the
 * filter map can offer the name instead of asking the person to type it.
 */
export type AstroBinSeenFilter = {
  filter_name: string;
  /**
   * Lights under the name, rejects aside.
   */
  frames: number;
  first_night: string;
  last_night: string;
};

export type AstroBinFilterMap = {
  /**
   * The catalog's own filter map, oldest entry first.
   */
  entries: Array<AstroBinFilterEntry>;
  /**
   * The filter names the catalog's lights carry, for the dialog to offer.
   */
  seen: Array<AstroBinSeenFilter>;
};

/**
 * One row of the CSV: the frames of one night, filter and exposure length
 * (and, in full detail, one binning and gain).
 */
export type AstroBinRow = {
  /**
   * The night the frames belong to, as `YYYY-MM-DD`.
   */
  date: string;
  /**
   * The catalog's filter name; the CSV carries `filter_id` instead.
   */
  filter: string;
  /**
   * The AstroBin equipment id the filter name maps to, when it does.
   */
  filter_id: number | null;
  /**
   * What the catalog's filter map calls that filter, when it says.
   */
  filter_label?: string;
  number: number;
  /**
   * Seconds, to four decimals.
   */
  duration: number;
  binning: number | null;
  gain: number | null;
  /**
   * The mean sensor temperature, to the degree.
   */
  sensor_cooling: number | null;
  f_number: number | null;
  darks: number | null;
  flats: number | null;
  flat_darks: number | null;
  bias: number | null;
  /**
   * The mean ambient temperature, to two decimals.
   */
  temperature: number | null;
};

/**
 * The export: the rows, the CSV they render to, and what to tell the
 * person about it.
 */
export type AstroBinExport = {
  /**
   * A file name for the download, from the scope's name.
   */
  filename: string;
  detail: AstroBinDetail;
  /**
   * The target or project the rows describe.
   */
  scope: string;
  rows: Array<AstroBinRow>;
  csv: string;
  frames: number;
  nights: number;
  total_exposure_seconds: number;
  /**
   * Filter names with no AstroBin id yet; their rows have a blank
   * `filter` cell until the person maps them.
   */
  unmapped_filters: Array<string>;
  /**
   * Lights whose file was not found, so their night and filter took its
   * f-number and calibration counts from another light, or left them
   * blank.
   */
  lights_missing_files: number;
  /**
   * Lights left out because they cannot be calibrated properly, as
   * stacks leave them out.
   */
  uncalibrated_lights: number;
  notes: Array<string>;
};

/**
 * What `GET /api/db/{db_id}/autoimport` reports.
 */
export type AutoImportStatus = {
  settings: AutoImportSettings | null;
  /**
   * Unix seconds of the last automatic run's start, if any this process.
   */
  last_started_at: number | null;
  /**
   * Unix seconds when the next scheduled run is due, when a schedule is
   * set and the database is enabled.
   */
  next_run_at: number | null;
  /**
   * The import job's state when its last run was automatic; the UI
   * describes it the way it describes a manual import.
   */
  progress: ImportJobProgress | null;
};

export type ExportSummary = {
  planned: number;
  /**
   * Stopped before every planned file was placed.
   */
  stopped: boolean;
  copied: number;
  linked: number;
  /**
   * Placed as copy-on-write clones (reflink). A clone is an independent
   * copy that shares extents until either side is written, so it costs
   * no time or space on a supporting filesystem yet stays safe to edit.
   */
  reflinked: number;
  /**
   * Placed as symbolic links to the originals.
   */
  symlinked: number;
  /**
   * Left where they are and listed by path in the WBPP runner.
   */
  referenced: number;
  skipped_existing: number;
  missing: number;
  errors: number;
  bytes: number;
  /**
   * Lights left out because they cannot be calibrated properly, as
   * stacks leave them out ([`ExportPlan::uncalibrated`]).
   */
  uncalibrated: number;
  /**
   * One of them and why: "acc_0001.fits: No matching flat".
   */
  uncalibrated_example: string | null;
  /**
   * Lights exported with no flats ([`ExportPlan::without_flats`]).
   */
  without_flats: number;
  /**
   * One of them and why: "acc_0001.fits: Flat files not found".
   */
  without_flats_example: string | null;
  /**
   * Lights whose flats are from across a measured change, so WBPP may
   * not calibrate them as a PSF Guard stack would
   * ([`ExportPlan::flat_warnings`]).
   */
  flat_warnings: number;
  /**
   * One of them and why.
   */
  flat_warning_example: string | null;
};

/**
 * Progress of the (singleton per-DB) export job.
 */
export type ExportJobProgress = {
  running: boolean;
  /**
   * `planning`, `placing`, `scripts`, `complete`, or `error`.
   */
  stage: string;
  /**
   * Where this export lands, for display. Set at begin.
   */
  destination: string;
  /**
   * What was asked for, for display ("project Bubble", "target M 74 Ha").
   */
  scope: string;
  /**
   * Placement progress once the plan is known.
   */
  total_files: number;
  placed_files: number;
  /**
   * Set once placement finishes.
   */
  outcome: ExportSummary | null;
  started_at: number | null;
  finished_at: number | null;
  error: string | null;
};

/**
 * Response of both methods on `/api/db/{db_id}/export/server`. On POST,
 * `started` says whether THIS request began the job; on GET it mirrors
 * `progress.running`.
 */
export type ExportStatus = {
  started: boolean;
  progress: ExportJobProgress;
};

/**
 * Status returned by both the import-start and import-progress endpoints.
 */
export type ImportStatus = {
  /**
   * POST: whether this request started a new job. GET: whether a job is
   * currently running.
   */
  started: boolean;
  progress: ImportJobProgress;
};

/**
 * Body of `POST /api/db/{db_id}/import` — import FITS folders into an
 * existing database as a background job.
 */
export type ImportRequest = {
  /**
   * Directories to scan; defaults to the database's configured image_dirs.
   */
  image_dirs?: Array<string>;
  time_gap_days?: number;
  profile_id?: string;
  /**
   * Plan + count without writing (the transaction is rolled back). No
   * quality job is queued afterwards.
   */
  dry_run?: boolean;
  /**
   * Queue the separate database quality job after import (default false).
   */
  backfill?: boolean;
  /**
   * Let the queued quality job write measured star count and HFR into
   * imported images' metadata (missing keys only; default true).
   */
  fill_metadata?: boolean;
  /**
   * Attach frames to existing targets (name/coordinate match) instead of
   * synthesizing new structure for them (default true).
   */
  attach_existing?: boolean;
  /**
   * Which frame kinds to import: `all` (default), `lights`, or
   * `calibration`.
   */
  scope?: ImportScope;
  /**
   * Leave processing artifacts (integration masters and intermediate
   * files) out of the catalog (default false).
   */
  skip_processed?: boolean;
  /**
   * Take lights from a rig the catalog has not recorded (default false:
   * they are listed and left out).
   */
  accept_other_rigs?: boolean;
  /**
   * Coordinate-match radius in degrees (default 0.5).
   */
  match_radius_deg?: number;
};

/**
 * One directory in the import folder listing.
 */
export type ImportFolder = {
  path: string;
  name: string;
  children: Array<ImportFolder>;
};

/**
 * How many copies a catalog has paired, for Settings.
 */
export type CalibratedCopyCounts = {
  calibrated: number;
  registered: number;
  /**
   * Lights whose own file is a calibrated copy (no raw frame yet).
   */
  calibrated_lights: number;
};

export type CalibratedCopies = {
  /**
   * Pair calibrated and registered copies with their lights.
   */
  pair: boolean;
  /**
   * Measure quality on calibrated copies instead of raw files.
   */
  scan_calibrated: boolean;
  counts: CalibratedCopyCounts;
};
