// Types for imports, exports, AstroBin exports and stacking runs in another program.

import type { WbppOptions } from './common';
import type { AutoImportSettings, ImportJobProgress, ImportScope } from '../../generated/api/import';

/**
 * How an export's frames land. `symlink` points the tree at the originals,
 * which may sit on a network mount; `reference` places nothing and writes a
 * WBPP runner that names them where they are.
 */
export type ExportPlacement = 'copy' | 'hardlink' | 'reflink' | 'symlink' | 'reference';

export interface WbppOutputFile {
  /** Below the run's output folder, with forward slashes. */
  path: string;
  size_bytes: number;
  kind: 'master' | 'calibrated' | 'registered' | 'log' | 'other';
}

/** What became of a WBPP run's masters as stacks for the Stacks view. */
export interface WbppStacksTakenIn {
  state: 'importing' | 'done' | 'error';
  imported: number;
  skipped: number;
  error: string | null;
}

export interface WbppRunProgress {
  running: boolean;
  /** `planning`, `launching`, `running`, `complete`, `error`, `cancelled`, or empty. */
  stage: string;
  scope: string;
  work_dir: string;
  output_dir: string;
  /** Bytes free where the run folder is, when the run began. */
  free_bytes_at_start: number | null;
  options: WbppOptions | null;
  frames: number;
  lights: number;
  missing_files: number;
  /** Calibration frames the library keeps out: graded poor or kept out by hand. */
  kept_out_frames?: number;
  /** Lights left out because they can't be calibrated, as stacks leave them out. */
  uncalibrated_lights?: number;
  /** Lights in the run with no flats, which WBPP calibrates without flats. */
  lights_without_flats?: number;
  /** Calibration settings that differ from the defaults, with who set them. */
  calibration_settings?: string[];
  /** Measured flat changes the lights' flats were chosen around, with their windows. */
  flat_changes?: string[];
  /** Lights whose flats are from across such a change, which WBPP may not calibrate as a stack would. */
  flat_warnings?: number;
  command: string | null;
  pid: number | null;
  started_at: number | null;
  finished_at: number | null;
  exit_code: number | null;
  wbpp_stage: string | null;
  wbpp_steps: number;
  wbpp_elapsed: string | null;
  log_path: string | null;
  log_tail: string[];
  log_errors: string[];
  outputs: WbppOutputFile[];
  error: string | null;
  project_id: number | null;
  /** The masters' save below the process directory, when asked for. */
  publish: WbppPublishOutcome | null;
  /** The target the run was for, when it was for one. */
  target_id?: number | null;
  /** Taking the masters in as stacks, once a project's run completes. */
  stacks?: WbppStacksTakenIn;
}

export interface WbppPublishOutcome {
  total?: number;
  current_file?: string | null;
  state: 'running' | 'complete' | 'error';
  directory: string;
  copied: number;
  skipped_existing: number;
  conflicts: string[];
  errors: string[];
  finished_at: number | null;
}

/** A run waiting its turn; positions count across every database. */
export interface WbppQueuedRun {
  id: string;
  scope: string;
  project_id: number | null;
  target_id: number | null;
  /** 1 is next. */
  position: number;
  queued_at: number;
}

/** A WBPP run under way, for the header's queue. */
export interface WbppActiveRun {
  db_id: string;
  db_name: string;
  scope: string;
  project_id?: number | null;
  target_id?: number | null;
  stage: string;
  wbpp_stage: string | null;
  wbpp_steps: number;
  started_at: number | null;
}

export interface WbppQueuedActivity extends WbppQueuedRun {
  db_id: string;
  db_name: string;
}

/** WBPP runs under way and waiting, on every database. */
export interface WbppActivity {
  running: WbppActiveRun[];
  /** The whole line, next first. */
  queued: WbppQueuedActivity[];
}

export interface WbppRunStatus {
  /** POST: whether PixInsight started now. GET: whether a run is under way. */
  started: boolean;
  /** Set when a start was queued rather than started. */
  queue_id?: string | null;
  /** This database's runs waiting their turn. */
  queued: WbppQueuedRun[];
  progress: WbppRunProgress;
}

export interface StartWbppRunRequest {
  project_id?: number;
  target_id?: number;
  include_pending: boolean;
  filter_name?: string;
  options: WbppOptions;
  /** Further name=value WBPP parameters, passed as given. */
  extra_params?: string[];
  scope_label?: string;
  /** Where this run's folder goes, overriding the settings for one run. */
  work_root?: string;
  /** Save the masters to `<process_dir>/<folder>/master/` when the run finishes. */
  publish_folder?: string;
}

/** How much of AstroBin's acquisition CSV to fill in. */
export type AstroBinDetail = 'essentials' | 'full';

/**
 * One line of a catalog's filter map: what a filter name meant on this rig,
 * and when. Nights are `YYYY-MM-DD`; an absent bound is open.
 */
export interface AstroBinFilterEntry {
  id?: number;
  filter_name: string;
  astrobin_id: number;
  label?: string;
  from_night?: string;
  to_night?: string;
}

/** A filter name the catalog's lights carry, rejects aside, and the nights it spans. */
export interface AstroBinSeenFilter {
  filter_name: string;
  frames: number;
  first_night: string;
  last_night: string;
}

export interface AstroBinFilterMap {
  entries: AstroBinFilterEntry[];
  /** The catalog's filter names, for the map to offer. */
  seen: AstroBinSeenFilter[];
}

/** One row of the AstroBin CSV: one night, filter and exposure length. */
export interface AstroBinRow {
  date: string;
  /** The catalog's filter name; the CSV carries `filter_id` instead. */
  filter: string;
  filter_id: number | null;
  /** What the catalog's filter map calls that filter, when it says. */
  filter_label?: string;
  number: number;
  duration: number;
  binning: number | null;
  gain: number | null;
  sensor_cooling: number | null;
  f_number: number | null;
  darks: number | null;
  flats: number | null;
  flat_darks: number | null;
  bias: number | null;
  temperature: number | null;
}

export interface AstroBinExport {
  filename: string;
  detail: AstroBinDetail;
  /** The target or project the rows describe. */
  scope: string;
  rows: AstroBinRow[];
  csv: string;
  frames: number;
  nights: number;
  total_exposure_seconds: number;
  /** Filter names with no AstroBin id yet; their `filter` cell is blank. */
  unmapped_filters: string[];
  lights_missing_files: number;
  /** Lights left out because they can't be calibrated; `notes` says why. */
  uncalibrated_lights?: number;
  notes: string[];
}

/** `GET /api/db/{db_id}/autoimport`. */
export interface AutoImportStatus {
  settings?: AutoImportSettings | null;
  /** Unix seconds of the last automatic run's start this process. */
  last_started_at?: number | null;
  /** Unix seconds when the next scheduled run is due. */
  next_run_at?: number | null;
  /** The import job when its last run was automatic. */
  progress?: ImportJobProgress | null;
}

/** What one export placed, and how. */
export interface ExportSummary {
  /** Stopped before every planned file was placed. */
  stopped?: boolean;
  planned: number;
  copied: number;
  linked: number;
  /** Copy-on-write clones: free like a hardlink, independent like a copy. */
  reflinked?: number;
  /** Symbolic links to the originals. */
  symlinked?: number;
  /** Left where they are and named in the WBPP runner. */
  referenced?: number;
  skipped_existing: number;
  missing: number;
  errors: number;
  bytes: number;
  /** Lights left out because they can't be calibrated, as stacks leave them out. */
  uncalibrated?: number;
  /** One of them and why: "acc_0001.fits: No matching flat". */
  uncalibrated_example?: string | null;
  /** Lights exported with no flats, when Leave out lights that can't be calibrated is off or the flat check is advisory. */
  without_flats?: number;
  /** One of them and why: "acc_0001.fits: Flat files not found". */
  without_flats_example?: string | null;
  /** Lights whose flats are from across a measured change, which WBPP may not calibrate as a stack would. */
  flat_warnings?: number;
  /** One of them and why. */
  flat_warning_example?: string | null;
}

/** Progress of the singleton per-DB server export job. */
export interface ExportJobProgress {
  running: boolean;
  stage: string;
  destination: string;
  scope: string;
  total_files: number;
  placed_files: number;
  outcome?: ExportSummary | null;
  started_at?: number | null;
  finished_at?: number | null;
  error?: string | null;
}

export interface ExportStatus {
  started: boolean;
  progress: ExportJobProgress;
}

export interface ImportStatus {
  /** POST: whether this request started a job. GET: whether one is running. */
  started: boolean;
  progress: ImportJobProgress;
}

/** Body of `POST /api/db/{db_id}/import`. */
export interface ImportRequest {
  image_dirs?: string[];
  time_gap_days?: number;
  profile_id?: string;
  dry_run?: boolean;
  backfill?: boolean;
  /** Let the queued quality job write star count/HFR into imported images'
   *  metadata (missing keys only; default true). */
  fill_metadata?: boolean;
  /** Attach to existing targets by name/coordinates (default true). */
  attach_existing?: boolean;
  match_radius_deg?: number;
  /** Which frame kinds to import (default all). */
  scope?: ImportScope;
  /** Leave processing artifacts out of the catalog (default false). */
  skip_processed?: boolean;
  /** Take lights from a rig the catalog has not recorded (default false). */
  accept_other_rigs?: boolean;
}

/** One directory in the import folder listing (two levels deep). */
export interface ImportFolder {
  path: string;
  name: string;
  children: ImportFolder[];
}

/** Calibrated and registered copies paired with their lights. */
export interface CalibratedCopies {
  /** Pair copies other software wrote with the light they came from. */
  pair: boolean;
  /** Measure quality on a light's calibrated copy instead of its raw file. */
  scan_calibrated: boolean;
  counts: {
    calibrated: number;
    registered: number;
    /** Lights whose own file is a calibrated copy (no raw frame yet). */
    calibrated_lights: number;
  };
}
