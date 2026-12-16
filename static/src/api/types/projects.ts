// Types for projects, targets, exposure plans and templates, and statistics.

import type { SkyPreview } from '../../generated/api/mosaic';

export interface Project {
  id: number;
  profile_id: string;
  profile_name: string;
  name: string;
  display_name: string;
  description: string | null;
  has_files: boolean;
  state: number;
  latest_image_date: number | null;
  /** Target Scheduler's project GUID; the same value in two databases is one project shot by two rigs. */
  guid?: string | null;
}

export interface TargetNavigation {
  id: number;
  project_id: number;
  name: string;
  active: boolean;
  has_files: boolean;
}

export interface ProjectProcessingSettings {
  split_exposure_groups: boolean;
  /** The folder below the process directory this project's masters were last saved to. */
  process_folder?: string;
}

// Overview types
export interface DateRange {
  earliest?: number;
  latest?: number;
  span_days?: number;
}

export interface ProjectOverview {
  id: number;
  /** Target Scheduler's project GUID; the same value in two databases is one plan shot by two rigs. */
  guid?: string | null;
  profile_id: string;
  profile_name: string;
  name: string;
  display_name: string;
  description?: string;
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
  filters_used: string[];
  recent_images: ProjectRecentImage[];
}

export interface ProjectRecentImage {
  id: number;
  project_id: number;
  target_id: number;
  target_name: string;
  acquired_date: number | null;
  filter_name: string;
  grading_status: number;
}

export interface TargetOverview {
  id: number;
  name: string;
  ra?: number;
  dec?: number;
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
  filters_used: string[];
  coordinates_display?: string;
}

export interface ExposurePlanDetails {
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
}

export interface ExposureTemplateDetails {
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
  /** Whether syncs can match the template elsewhere (it has a UUID GUID),
   *  and so carry its deletion. Absent on older servers. */
  syncable?: boolean;
}

/** A template the server deleted. `synced` is false for a template without
 *  a GUID: syncs cannot carry its deletion to other catalogs or the rig. */
export interface DeletedExposureTemplate {
  id: number;
  name: string;
  synced: boolean;
}

/** The settings of an exposure template a person may change; the filter stays. */
export interface UpdateExposureTemplateRequest {
  name: string;
  /** null uses the camera's default. */
  gain: number | null;
  offset: number | null;
  bin: number;
  readout_mode: number | null;
  default_exposure: number;
  twilight_level: number;
  minutes_offset: number;
  maximum_humidity: number;
  dither_every: number;
  moon_avoidance_enabled: boolean;
  moon_avoidance_separation: number;
  moon_avoidance_width: number;
  moon_relax_scale: number;
  moon_relax_min_altitude: number;
  moon_relax_max_altitude: number;
  moon_down_enabled: boolean;
}

export interface SchedulerTargetDetails {
  id: number;
  name: string;
  active: boolean;
  ra_hours: number;
  dec_degrees: number;
  epoch_code: number;
  rotation: number;
  roi: number;
  exposure_plans: ExposurePlanDetails[];
}

export interface ProjectSchedulerDetails {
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
  /** Target Scheduler flats automation: 0 off, 1-7 every N sessions,
   * 100 target completion, 200 immediate. */
  flats_handling: number;
  exposure_templates: ExposureTemplateDetails[];
  targets: SchedulerTargetDetails[];
}

/** What deleting a project would take from its catalog, from
 *  `GET /api/db/{db}/projects/{id}/removal`. */
/** A position on the sky in ICRS degrees. */
export interface SkyPosition {
  ra_deg: number;
  dec_deg: number;
}

/** Where a target's solved frames place it, and what moving the target there
 *  would change. Only fresh pixel solves count. */
export interface TargetPositionPreview {
  target_id: number;
  target_name: string;
  /** `ready`: the frames agree on a center away from the stored target.
   *  `no_solves`: no frame has a current pixel solve.
   *  `frames_disagree`: the solves point at places too far apart for one center.
   *  `already_there`: the target is within a tenth of a field of that center. */
  status: 'ready' | 'no_solves' | 'frames_disagree' | 'already_there';
  stored: SkyPosition | null;
  frames: number;
  solved: number;
  agreeing: number;
  measured: SkyPosition | null;
  spread_arcsec: number | null;
  short_side_arcsec: number | null;
  move_arcsec: number | null;
  /** Frames rejected as off target that return to Pending on a move. */
  off_target_rejects: number;
  /** Frames rejected as off target that point elsewhere or have no current
   *  pixel solve. They keep their grade. */
  off_target_kept: number;
}

export type TargetPositionOutcome =
  | { result: 'moved'; preview: TargetPositionPreview; returned_to_pending: number }
  | { result: 'changed'; preview: TargetPositionPreview };

export interface ProjectRemovalPreview {
  project_id: number;
  name: string;
  guid: string | null;
  /** Target Scheduler's state: 0 draft, 1 active, 2 inactive, 3 closed. */
  state: number | null;
  targets: number;
  exposure_plans: number;
  frames: { total: number; accepted: number; rejected: number; pending: number };
  /** Frames reported to a collaboration; any keeps the project. */
  protected_frames: number;
  /** Send back with the delete; it changes when a target, plan or frame does. */
  digest: string;
  linked_plan: { name: string; databases: number; from_collaboration: boolean } | null;
  /** The Target Scheduler database this catalog copies from. */
  synced_from: string | null;
  /** Database management is on, so the server deletes projects. */
  allowed: boolean;
}

/** A deleted project that syncs and imports leave out. */
export interface DeletedProject {
  id: number;
  project_id: number;
  name: string;
  /** Unix seconds. */
  removed_at: number;
  frames: number;
}

export type ProjectRemovalOutcome =
  | { state: 'removed'; name: string; targets: number; exposure_plans: number; frames: number; plan: string | null; plan_error: string | null }
  | { state: 'changed'; preview: ProjectRemovalPreview };

export interface ProjectSchedulerUpdate {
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
  flats_handling?: number;
}

export interface TargetSchedulerUpdate {
  name?: string;
  project_id?: number;
  active?: boolean;
  ra_hours?: number;
  dec_degrees?: number;
  epoch_code?: number;
  rotation?: number;
  roi?: number;
}

export interface CreateExposurePlanRequest {
  exposure_template_id?: number;
  filter_name?: string;
  template_name?: string;
  gain?: number;
  offset?: number;
  bin?: number;
  readout_mode?: number;
  exposure: number;
  desired: number;
  enabled: boolean;
}

/** Sky coverage of one database: where its lights pointed and when. */
export interface SkyFilterTotal {
  filter: string;
  frames: number;
  accepted_frames: number;
  seconds: number;
  accepted_seconds: number;
}

export interface SkyFootprint {
  width_deg: number;
  height_deg: number;
  rotation_deg?: number | null;
  /** Sky per pixel, arcseconds, when the geometry is known. */
  pixel_scale_arcsec?: number | null;
  /** `solved` from a plate solution, `header` from a frame's FITS geometry. */
  source: 'solved' | 'header';
  /** ICRS vertices in boundary order, for a solved footprint. */
  vertices?: [number, number][];
}

export interface SkyTarget {
  id: number;
  name: string;
  project_id: number;
  project_name: string;
  ra_deg: number | null;
  dec_deg: number | null;
  rotation_deg: number | null;
  footprint: SkyFootprint | null;
  preview?: SkyPreview | null;
  frames: number;
  accepted_frames: number;
  seconds: number;
  accepted_seconds: number;
  nights: number;
  first_capture: number | null;
  last_capture: number | null;
  filters: SkyFilterTotal[];
}

export interface SkyNight {
  /** The civil date the night began on, `YYYY-MM-DD`. */
  night: string;
  target_id: number;
  filter: string;
  frames: number;
  accepted_frames: number;
  seconds: number;
  accepted_seconds: number;
}

export interface SkyTotals {
  frames: number;
  accepted_frames: number;
  seconds: number;
  accepted_seconds: number;
  nights: number;
  first_capture: number | null;
  last_capture: number | null;
  /** Seconds after 00:00 UTC at which this catalog's nights are split. */
  night_starts_utc_seconds: number;
}

export interface SkyCoverage {
  targets: SkyTarget[];
  nights: SkyNight[];
  filters: string[];
  totals: SkyTotals;
}

export interface OverallStats {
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
  unique_filters: string[];
  date_range: DateRange;
  recent_activity: RecentActivity[];
  /**
   * Where this catalog's nights split, in seconds after 00:00 UTC: the
   * middle of the longest stretch of the day it never captured in. Images
   * groups by night, calibration and the AstroBin export all split here.
   * Absent from a sum over several catalogs.
   */
  night_boundary_seconds?: number;
}

export interface RecentActivity {
  date: number;
  images_added: number;
  images_graded: number;
}

/** Whether a target is a comet, and why. */
export interface TargetComet {
  /** The comet's name as the minor-body catalog has it. */
  comet?: string;
  /** `chosen`: someone marked it; `name`: the target's name is the
   *  comet's; `not_a_comet`: someone marked it as not one. */
  source?: 'chosen' | 'name' | 'not_a_comet';
  /** The comet the target's name gives, even when a mark overrides it. */
  named_comet?: string;
  /** Why the minor-body catalog could not be read. */
  catalog_error?: string;
}
