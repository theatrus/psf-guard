// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

import type { SkyPreview } from './mosaic';

export type Project = {
  id: number;
  profile_id: string;
  profile_name: string;
  name: string;
  display_name: string;
  description: string | null;
  has_files: boolean;
  state: number;
  latest_image_date: number | null;
  /**
   * Target Scheduler's project GUID. Sync copies share it, so the same
   * value in two databases is one project shot by two rigs.
   */
  guid: string | null;
};

export type TargetNavigation = {
  id: number;
  project_id: number;
  name: string;
  active: boolean;
  has_files: boolean;
};

export type ProjectProcessingSettings = {
  split_exposure_groups: boolean;
  /**
   * The folder below the database's process directory this project's
   * masters are saved to, as last used. Absent until a save.
   */
  process_folder?: string;
};

export type DateRange = {
  earliest: number | null;
  latest: number | null;
  span_days: number | null;
};

export type ProjectOverview = {
  id: number;
  profile_id: string;
  profile_name: string;
  name: string;
  display_name: string;
  description: string | null;
  has_files: boolean;
  state: number;
  target_count: number;
  total_images: number;
  accepted_images: number;
  rejected_images: number;
  pending_images: number;
  total_desired: number;
  files_found: number;
  files_missing: number;
  date_range: DateRange;
  filters_used: Array<string>;
  recent_images: Array<ProjectRecentImage>;
  /**
   * Target Scheduler's project GUID; the same value in two databases is
   * one plan shot by two rigs, and the Library shows them as one.
   */
  guid: string | null;
  /**
   * Target Scheduler flats automation: 0 = off, 1..=7 = after every N
   * target sessions, 100 = on target completion, 200 = immediate.
   */
  flats_handling: number;
  /**
   * Whether Target Scheduler orders the project's exposures for the best
   * conditions.
   */
  smart_exposure_order: boolean;
};

/**
 * Small image record for project overview thumbnails.
 */
export type ProjectRecentImage = {
  id: number;
  project_id: number;
  target_id: number;
  target_name: string;
  acquired_date: number | null;
  filter_name: string;
  grading_status: number;
};

export type TargetOverview = {
  id: number;
  name: string;
  ra: number | null;
  dec: number | null;
  active: boolean;
  project_id: number;
  project_name: string;
  image_count: number;
  accepted_count: number;
  rejected_count: number;
  pending_count: number;
  total_desired: number;
  files_found: number;
  files_missing: number;
  has_files: boolean;
  date_range: DateRange;
  filters_used: Array<string>;
  coordinates_display: string | null;
};

export type ExposurePlanDetails = {
  id: number;
  exposure_template_id: number;
  template_name: string;
  filter_name: string;
  gain: number | null;
  offset: number | null;
  bin: number | null;
  readout_mode: number | null;
  exposure: number;
  desired: number;
  acquired: number;
  accepted: number;
  enabled: boolean;
};

export type ExposureTemplateDetails = {
  id: number;
  profile_id: string;
  name: string;
  filter_name: string;
  gain: number | null;
  offset: number | null;
  bin: number | null;
  readout_mode: number | null;
  twilight_level: number;
  moon_avoidance_enabled: boolean;
  moon_avoidance_separation: number;
  moon_avoidance_width: number;
  maximum_humidity: number;
  default_exposure: number;
  moon_relax_scale: number;
  moon_relax_max_altitude: number;
  moon_relax_min_altitude: number;
  moon_down_enabled: boolean;
  dither_every: number;
  minutes_offset: number;
  plan_count: number;
  /**
   * Whether the template has a UUID GUID, so syncs can match it in
   * other catalogs and on the rig, and carry its deletion there.
   */
  syncable: boolean;
};

export type DeletedExposureTemplate = {
  id: number;
  name: string;
  /**
   * Whether syncs carry the deletion to other catalogs and the rig. A
   * template without a GUID cannot be matched there.
   */
  synced: boolean;
};

/**
 * Every setting of an exposure template a person may change. The filter
 * stays: exposure plans and frames already captured depend on it.
 */
export type UpdateExposureTemplateRequest = {
  name: string;
  /**
   * None, or -1, uses the camera's default.
   */
  gain: number | null;
  offset: number | null;
  bin: number;
  readout_mode: number | null;
  default_exposure: number;
  /**
   * 0 = nighttime, 1 = astronomical, 2 = nautical, 3 = civil.
   */
  twilight_level: number;
  /**
   * Minutes the twilight limit moves: later at dusk, earlier at dawn.
   */
  minutes_offset: number;
  /**
   * 0 turns the humidity limit off.
   */
  maximum_humidity: number;
  /**
   * -1 uses the project's dither setting.
   */
  dither_every: number;
  moon_avoidance_enabled: boolean;
  moon_avoidance_separation: number;
  moon_avoidance_width: number;
  moon_relax_scale: number;
  moon_relax_min_altitude: number;
  moon_relax_max_altitude: number;
  moon_down_enabled: boolean;
};

export type SchedulerTargetDetails = {
  id: number;
  name: string;
  active: boolean;
  ra_hours: number;
  dec_degrees: number;
  epoch_code: number;
  rotation: number;
  roi: number;
  exposure_plans: Array<ExposurePlanDetails>;
};

export type ProjectSchedulerDetails = {
  id: number;
  profile_id: string;
  name: string;
  description: string | null;
  state: number;
  priority: number;
  created_at: number | null;
  active_at: number | null;
  inactive_at: number | null;
  minimum_time: number;
  minimum_altitude: number;
  maximum_altitude: number;
  use_custom_horizon: boolean;
  horizon_offset: number;
  meridian_window: number;
  filter_switch_frequency: number;
  dither_every: number;
  enable_grader: boolean;
  is_mosaic: boolean;
  /**
   * Target Scheduler flats automation for this project: 0 = off,
   * 1..N = after every N target sessions, 100 = on target completion,
   * 200 = immediately after the session.
   */
  flats_handling: number;
  /**
   * Whether Target Scheduler orders this project's exposures for the
   * best conditions; false when its schema has no such column.
   */
  smart_exposure_order: boolean;
  /**
   * All shared exposure templates for this project's Target Scheduler
   * profile, plus any legacy template already linked to this project.
   */
  exposure_templates: Array<ExposureTemplateDetails>;
  targets: Array<SchedulerTargetDetails>;
};

export type SkyPosition = {
  ra_deg: number;
  dec_deg: number;
};

export type TargetPositionStatus = "ready" | "no_solves" | "frames_disagree" | "already_there";

export type TargetPositionPreview = {
  target_id: number;
  target_name: string;
  status: TargetPositionStatus;
  /**
   * The target's stored position in ICRS degrees. None when the row has
   * no usable coordinates.
   */
  stored: SkyPosition | null;
  /**
   * Lights of the target.
   */
  frames: number;
  /**
   * Lights with a current pixel solve.
   */
  solved: number;
  /**
   * Solved lights that agree on the measured center.
   */
  agreeing: number;
  /**
   * The center the agreeing solves point at.
   */
  measured: SkyPosition | null;
  spread_arcsec: number | null;
  short_side_arcsec: number | null;
  /**
   * How far the target would move.
   */
  move_arcsec: number | null;
  /**
   * Agreeing frames rejected as off target, which return to Pending on a
   * move.
   */
  off_target_rejects: number;
  /**
   * Frames rejected as off target that point elsewhere or have no current
   * solve. They keep their grade.
   */
  off_target_kept: number;
};

/**
 * Where a catalog's target position check or move stands.
 */
export type TargetPositionsStatus = {
  /**
   * `idle` before the first run, `running`, then `done`, `stopped` or
   * `failed`.
   */
  state: 'idle' | 'running' | 'done' | 'stopped' | 'failed';
  /**
   * What the run is, as pages and the header show it: `Checking target
   * positions` or `Moving targets`.
   */
  title: string;
  /**
   * The run's count, such as `Checking targets 37 of 203`.
   */
  label: string;
  /**
   * 0–100, or `None` before the run's size is known.
   */
  percent: number | null;
  /**
   * `check` or `move`: what runs, or ran last.
   */
  action: 'check' | 'move' | null;
  done: number;
  total: number;
  /**
   * Counts up with each run, so a page knows which result is its own.
   */
  run: number;
  started_at: number | null;
  finished_at: number | null;
  /**
   * The latest check. A move takes the targets it moved off the list.
   */
  report: TargetPositionsReport | null;
  /**
   * When that check ran, Unix seconds.
   */
  checked_at: number | null;
  /**
   * What the last move did.
   */
  moved: TargetPositionsMoved | null;
  error: string | null;
};

/**
 * What a check found.
 */
export type TargetPositionsReport = {
  /**
   * Targets with lights that the check measured.
   */
  targets: number;
  /**
   * Targets whose solved frames agree on a position away from the stored
   * one, farthest move first.
   */
  misplaced: Array<TargetPositionPreview>;
  /**
   * Targets already within a tenth of a field of where their frames
   * agree.
   */
  in_place: number;
  /**
   * Targets with no light solved from its pixels.
   */
  no_solves: number;
  /**
   * Targets whose solved frames point at places too far apart to name
   * one position, such as mosaic panels recorded under one target.
   */
  frames_disagree: number;
};

/**
 * What a move did.
 */
export type TargetPositionsMoved = {
  run: number;
  finished_at: number;
  /**
   * Targets moved to where their frames agree.
   */
  moved: number;
  /**
   * Frames rejected as off target that returned to Pending.
   */
  returned_to_pending: number;
  /**
   * Targets left where they are because their position or frames
   * changed since the check, by name. Check again to review them.
   */
  changed: Array<string>;
};

/**
 * One target the check listed, with the positions it showed.
 */
export type TargetPositionsMoveTarget = {
  target_id: number;
  /**
   * The stored position the check showed.
   */
  from: SkyPosition | null;
  /**
   * The position the check measured.
   */
  to: SkyPosition;
};

/**
 * The targets to move, as the check listed them.
 */
export type TargetPositionsMoveRequest = {
  targets: Array<TargetPositionsMoveTarget>;
};

export type TargetPositionOutcome =
  | { "result": "moved", preview: TargetPositionPreview,
    /**
     * Frames whose off-target reject returned to Pending.
     */
    returned_to_pending: number, }
  | { "result": "changed", preview: TargetPositionPreview, };

/**
 * Frames by grade.
 */
export type ProjectFrameCounts = {
  total: number;
  accepted: number;
  rejected: number;
  pending: number;
};

/**
 * The plan that links the project, as the preview shows it.
 */
export type ProjectLinkedPlan = {
  name: string;
  /**
   * Databases the plan links, this one included.
   */
  databases: number;
  /**
   * The plan came from a collaboration. Its projects cannot be deleted
   * until the plan leaves it.
   */
  from_collaboration: boolean;
};

export type ProjectRemovalPreview = {
  linked_plan: ProjectLinkedPlan | null;
  /**
   * The Target Scheduler database this catalog copies from, which keeps
   * the project.
   */
  synced_from: string | null;
  /**
   * Database management is on, so this server can delete the project.
   */
  allowed: boolean;
  project_id: number;
  name: string;
  guid: string | null;
  /**
   * Target Scheduler's state: 0 draft, 1 active, 2 inactive, 3 closed.
   */
  state: number | null;
  targets: number;
  exposure_plans: number;
  frames: ProjectFrameCounts;
  /**
   * Frames reported to a collaboration's coordinator. A project with any
   * cannot be deleted: the coordinator counts them.
   */
  protected_frames: number;
  /**
   * Changes when any target, exposure plan or frame does.
   */
  digest: string;
};

/**
 * A deleted project, as the Library lists it.
 */
export type DeletedProject = {
  id: number;
  project_id: number;
  name: string;
  removed_at: number;
  frames: number;
};

export type ProjectRemovalOutcome =
  | { "state": "removed", name: string, targets: number, exposure_plans: number, frames: number,
    /**
     * The plan that no longer links this database.
     */
    plan: string | null,
    /**
     * Planning could not forget the project; the plan still lists it.
     */
    plan_error: string | null, }
  | { "state": "changed", preview: ProjectRemovalPreview, };

/**
 * Body of `PUT /api/db/{db_id}/projects/{project_id}`. An unknown field is
 * refused by name, so a misspelt setting is not answered as updated.
 */
export type ProjectSchedulerUpdate = {
  name?: string;
  description?: string;
  state?: number;
  priority?: number;
  minimum_time?: number;
  minimum_altitude?: number;
  maximum_altitude?: number;
  use_custom_horizon?: boolean;
  horizon_offset?: number;
  meridian_window?: number;
  filter_switch_frequency?: number;
  dither_every?: number;
  enable_grader?: boolean;
  is_mosaic?: boolean;
  /**
   * Target Scheduler flats automation: 0 = off, 1..=7 = after every N
   * target sessions, 100 = on target completion, 200 = immediate.
   */
  flats_handling?: number;
  /**
   * Let Target Scheduler order the project's exposures for the best
   * conditions.
   */
  smart_exposure_order?: boolean;
};

/**
 * Body of `PUT /api/db/{db_id}/targets/{target_id}` — rename and/or move a
 * target to another project (same profile).
 */
export type TargetSchedulerUpdate = {
  name?: string;
  project_id?: number;
  active?: boolean;
  ra_hours?: number;
  dec_degrees?: number;
  epoch_code?: number;
  rotation?: number;
  roi?: number;
};

export type CreateExposurePlanRequest = {
  /**
   * Reuse this exact profile-scoped template. When absent, the settings
   * below match an existing template or create a new one.
   */
  exposure_template_id?: number;
  filter_name?: string;
  template_name?: string;
  gain?: number;
  offset?: number;
  bin?: number;
  readout_mode?: number;
  exposure: number;
  desired: number;
  enabled?: boolean;
};

export type SkyFilterTotal = {
  filter: string;
  frames: number;
  accepted_frames: number;
  seconds: number;
  accepted_seconds: number;
};

export type SkyFootprint = {
  width_deg: number;
  height_deg: number;
  /**
   * Camera angle east of north, when known. A solved footprint carries
   * its vertices instead.
   */
  rotation_deg: number | null;
  /**
   * Sky per pixel, arcseconds, when the geometry is known.
   */
  pixel_scale_arcsec: number | null;
  /**
   * `solved` from a plate solution, `header` from a frame's FITS geometry.
   */
  source: 'solved' | 'header';
  /**
   * ICRS vertices in boundary order, for a solved footprint.
   */
  vertices?: Array<[number, number]>;
};

export type SkyTarget = {
  id: number;
  name: string;
  project_id: number;
  project_name: string;
  ra_deg: number | null;
  dec_deg: number | null;
  /**
   * The rotation the scheduler planned for the camera, in degrees.
   */
  rotation_deg: number | null;
  footprint: SkyFootprint | null;
  preview?: SkyPreview;
  frames: number;
  accepted_frames: number;
  seconds: number;
  accepted_seconds: number;
  nights: number;
  first_capture: number | null;
  last_capture: number | null;
  filters: Array<SkyFilterTotal>;
};

export type SkyNight = {
  /**
   * The civil date the night began on, `YYYY-MM-DD`.
   */
  night: string;
  target_id: number;
  filter: string;
  frames: number;
  accepted_frames: number;
  seconds: number;
  accepted_seconds: number;
};

export type SkyTotals = {
  frames: number;
  accepted_frames: number;
  seconds: number;
  accepted_seconds: number;
  nights: number;
  first_capture: number | null;
  last_capture: number | null;
  /**
   * Seconds after 00:00 UTC at which this catalog's nights are split:
   * the quietest hour of its day, found from its own capture times.
   */
  night_starts_utc_seconds: number;
};

export type SkyCoverage = {
  targets: Array<SkyTarget>;
  /**
   * One row per night, target, and filter, in capture order.
   */
  nights: Array<SkyNight>;
  /**
   * Every filter name seen, in first-seen order.
   */
  filters: Array<string>;
  totals: SkyTotals;
};

export type OverallStats = {
  total_projects: number;
  active_projects: number;
  total_targets: number;
  active_targets: number;
  total_images: number;
  accepted_images: number;
  rejected_images: number;
  pending_images: number;
  total_desired: number;
  files_found: number;
  files_missing: number;
  unique_filters: Array<string>;
  date_range: DateRange;
  recent_activity: Array<RecentActivity>;
  /**
   * Where this catalog's nights split, in seconds after 00:00 UTC
   * ([`psf_guard_catalog::sky_coverage::night_boundary`]). Images groups by
   * night here, as calibration and the AstroBin export do.
   */
  night_boundary_seconds: number;
};

export type RecentActivity = {
  date: number;
  images_added: number;
  images_graded: number;
};

/**
 * What makes a target a comet, or not.
 */
export type TargetCometSource = "chosen" | "name" | "not_a_comet";

/**
 * A target's comet, as the Stacks page and the build read it.
 */
export type TargetComet = {
  /**
   * The comet's name as the minor-body catalog has it; absent when the
   * target is not a comet.
   */
  comet?: string;
  /**
   * Why the target is, or is not, a comet. Absent for a target nothing
   * marks and whose name is no comet's.
   */
  source?: TargetCometSource;
  /**
   * The comet the target's name gives, even when a mark overrides it.
   */
  named_comet?: string;
  /**
   * Why the minor-body catalog could not be read, when it could not.
   * Without it no name matches, and a marked comet cannot be stacked on.
   */
  catalog_error?: string;
};
