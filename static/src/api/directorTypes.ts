import type { SkyPreview } from './types';

export interface DirectorStatus {
  protocol_version: number;
  enabled: boolean;
  instance_id: string | null;
  /** Whether this server may write into rig databases; without it Planning is read-only over the catalogs. */
  database_management: boolean;
}

export type DirectorCollection = 'projects' | 'sites' | 'rigs';

export interface DirectorIdentity {
  id: string;
  name: string;
  revision: number;
}

export interface DirectorIdentityPage {
  items: DirectorIdentity[];
  next_after: string | null;
}

export interface DirectorCatalogIdentity { id: string; origin_instance_id: string }
export interface DirectorMapping {
  catalog_id: string;
  source_project_guid: string;
  source_profile_id: string;
  project_id: string;
  rig_id: string;
}
export interface DirectorDiscovery {
  catalog_slug: string;
  catalog_name: string;
  catalog_identity: DirectorCatalogIdentity | null;
  snapshot_digest: string;
  evidence: {
    projects: Array<{ source_row_id: number; source_project_guid: string | null; source_profile_id: string | null; name: string | null; issues: string[] }>;
    profiles: Array<{ source_profile_id: string; project_count: number }>;
  };
}
export interface DirectorMappingPage {
  catalog_identity: DirectorCatalogIdentity | null;
  rig: DirectorIdentity | null;
  items: DirectorMapping[];
  next_after: string | null;
}
export interface DirectorRigPlan { catalog_id: string }
/** What removing a rig's database deletes. A blocker refuses the removal; a
 *  rig with collaboration records keeps them, and only the database goes. */
export interface DirectorRigRemoval {
  rig: DirectorIdentity;
  plans: string[];
  plugins: string[];
  blocker: 'open_work' | null;
  collaboration: boolean;
}
export interface DirectorRigReport {
  binding: { catalog: DirectorCatalogIdentity; rig: DirectorIdentity };
  preview_digest: string;
  applied: boolean;
}
export interface DirectorAdoptionPlan { catalog_id: string; mappings: DirectorMapping[] }
export interface DirectorAdoptionReport {
  catalog_identity: DirectorCatalogIdentity;
  preview_digest: string;
  applied: boolean;
  mappings: Array<{ mapping: DirectorMapping; source_name: string; project: DirectorIdentity; rig: DirectorIdentity }>;
}

export type DirectorSource = { kind: 'manual' } | { kind: 'frame_headers'; file_name: string } | { kind: 'plugin' };
export interface DirectorReported<T> { value: T; source: DirectorSource; reported_at_ms: number }
export type DirectorRotation = { mode: 'fixed'; angle_degrees: number } | { mode: 'manual'; angle_degrees: number } | { mode: 'rotator' };
export interface DirectorOptics {
  sensor_width_px: number;
  sensor_height_px: number;
  pixel_size_um: number;
  focal_length_mm: number;
  aperture_mm: number | null;
  rotation: DirectorRotation;
}
export interface DirectorFieldOfView { width_degrees: number; height_degrees: number; pixel_scale_arcsec: number; focal_ratio: number | null }
export interface DirectorSite { latitude_degrees: number; longitude_degrees: number; elevation_meters: number }
export type DirectorHorizon = { mode: 'fixed_minimum' } | { mode: 'custom'; points: Array<{ azimuth_degrees: number; altitude_degrees: number }> };
export interface DirectorSkyQuality { bortle_class: number; sqm_mag_per_arcsec2: number | null }
export interface DirectorLimits {
  minimum_altitude_degrees: number;
  maximum_altitude_degrees: number;
  meridian_exclusion: { before_ms: number; after_ms: number };
}
export interface DirectorRigProfile {
  rig_id: string;
  revision: number;
  optics: DirectorReported<DirectorOptics> | null;
  site: DirectorReported<DirectorSite> | null;
  horizon: DirectorReported<DirectorHorizon> | null;
  sky_quality: DirectorReported<DirectorSkyQuality> | null;
  limits: DirectorReported<DirectorLimits>;
  /** Only the N.I.N.A. plugin reports this; the form never edits it. */
  configuration: DirectorReported<unknown> | null;
  /** The Sync peer holding this rig's real database; null when it is on this server. */
  peer_id: string | null;
  /** Who picks the rig's work, once set in Rig setup or by pairing a plugin. */
  mode?: DirectorRigMode | null;
  /** Filter names typed in Rig setup; a Director plugin's wheel wins over them. */
  filters?: DirectorReported<string[]> | null;
  updated_at_ms: number;
}
export type DirectorRigMode = 'target_scheduler' | 'director';
export interface DirectorRigProfileView {
  rig: DirectorIdentity;
  profile: DirectorRigProfile;
  field_of_view: DirectorFieldOfView | null;
  defaults: {
    optics: DirectorReported<DirectorOptics> | null;
    site: DirectorReported<DirectorSite> | null;
    field_of_view: DirectorFieldOfView | null;
    /** Filter names the database uses, most used first. Absent from older servers. */
    filters?: string[];
  };
  /** Who picks the rig's work, and what Director needs to run it. */
  mode: {
    /** The mode set; null while PSF Guard guesses. */
    set: DirectorRigMode | null;
    /** The mode night plans use: the set one, or the guess. */
    runtime: DirectorRigMode;
    paired: boolean;
    equipment: boolean;
  };
  /** The rig's filters: its Director plugin's wheel, else the typed list. Absent or null when unknown. */
  filter_list?: DirectorRigFilters | null;
}
export interface DirectorEdited<T> { value: T; source: DirectorSource }
/** A rig's filters, as planning checks templates against them. */
export interface DirectorRigFilters {
  /** A Director plugin reported the wheel; otherwise the names were typed in Rig setup. */
  reported: boolean;
  filters: { name: string; bandpass: string }[];
}
/** What an operator can do with a plugin's equipment report. */
export type DirectorEquipmentReview = 'none' | 'not_applied' | 'accepted';
/** Whether the plugin can get work, and if not, why. */
export type DirectorPluginWork = 'not_allowed' | 'off' | 'ready' | 'plugin_removed' | 'equipment_changed' | 'setup_changed' | 'plans_changed' | 'nothing_to_run';
/** What the camera uses for a template that leaves gain or offset to it. */
export interface DirectorCameraDefaults { gain: number | null; offset: number | null }
export interface DirectorPluginEquipment {
  id: string;
  camera_id: string;
  filter_wheel_id: string | null;
  filters: { id: string; position: number | null }[];
}
export interface DirectorEquipmentReport {
  report_id: string;
  observed_at_ms: number;
  received_at_ms: number;
  configuration: DirectorPluginEquipment;
  filter_names: Record<string, string>;
  /** Absent from a plugin too old to report them. */
  camera_defaults?: DirectorCameraDefaults;
  accepted_revision: number | null;
}
export interface DirectorPluginClient {
  client_id: string;
  profile_id: string;
  client_name: string;
  created_at_ms: number;
  report: DirectorEquipmentReport | null;
  review: DirectorEquipmentReview;
}
export interface DirectorWorkPolicy {
  rig_id: string;
  catalog_id: string;
  client_id: string;
  profile_id: string;
  profile_revision: number;
  configuration_id: string;
  /** Empty allows every plan activated on the rig, now or later. */
  project_ids: string[];
  enabled: boolean;
  revision: number;
}
export interface DirectorPluginGrant {
  allocation_id: string;
  client_id: string;
  admitted_at_ms: number;
  expires_at_ms: number | null;
  started: boolean;
  /** The rig takes no new work while this is true. */
  open: boolean;
  /** False once the plugin holding the work is removed: only then can it be closed. */
  plugin_paired: boolean;
  closed_at_ms: number | null;
}
/** A rig's Director plugin, from pairing to the work it holds. */
export interface DirectorPluginView {
  coordinator_instance_id: string;
  catalog_id: string;
  rig_id: string;
  profile_revision: number;
  configuration: DirectorPluginEquipment | null;
  filter_names: Record<string, string>;
  camera_defaults: DirectorCameraDefaults | null;
  clients: DirectorPluginClient[];
  plans: { id: string; name: string }[];
  policy: DirectorWorkPolicy | null;
  work: DirectorPluginWork;
  /** What the rig's program leaves out, and why. */
  left_out: string[];
  grant: DirectorPluginGrant | null;
  last_contact_at_ms: number | null;
}
export interface DirectorRigProfileEdit {
  expected_revision: number;
  optics: DirectorEdited<DirectorOptics> | null;
  site: DirectorEdited<DirectorSite> | null;
  horizon: DirectorEdited<DirectorHorizon> | null;
  sky_quality: DirectorEdited<DirectorSkyQuality> | null;
  limits: DirectorEdited<DirectorLimits>;
  peer_id: string | null;
  /** Left out keeps the mode, null returns the rig to the guess. */
  mode?: DirectorRigMode | null;
  /** Left out keeps the typed filter list, null clears it. */
  filters?: DirectorEdited<string[]> | null;
}

export interface DirectorSurvey {
  id: string;
  name: string;
  hips: string;
  kind: 'broadband' | 'narrowband' | 'panorama';
  bandpass: string;
  attribution: string;
  /** Rendered from N.I.N.A. offline sky map tiles on the server; no network. */
  offline?: boolean;
  /** For an offline map, the online survey it is a local copy of; the framing view prefers it. */
  stands_in_for?: string | null;
  /** For an offline map, the version of its files. */
  version?: string;
}
export interface DirectorSkyPosition { ra_degrees: number; dec_degrees: number }
export interface DirectorPanelSize { width_degrees: number; height_degrees: number }
/** A rows-by-columns grid: one way to make panels, no longer what is stored. */
export interface DirectorMosaic { rows: number; columns: number; overlap_percent: number }
/** Where a shot panel's frames say it was: from fresh plate solves, the
 *  frames' headers, or the target as planned when nothing better is read. */
export type DirectorMeasuredSource = 'solved' | 'header' | 'plan';
export interface DirectorMeasuredGeometry {
  center: DirectorSkyPosition;
  /** Camera up as shot, east of north at `center`. */
  position_angle_degrees: number;
  size: DirectorPanelSize;
  source: DirectorMeasuredSource;
  size_source: DirectorMeasuredSource;
  /** Frames the center and angle were read from. */
  frames: number;
}
/** One panel: a stable id (`r{row}c{column}` from a grid, `p{n}` added since), its
 *  offset from the framing's center along the camera's axes in panel sizes (`x`
 *  toward the camera's right, west at angle zero; `y` toward its up), and a lock.
 *  A locked panel may carry the geometry its frames were shot with, and is then
 *  drawn as shot; a panel may be turned from the framing's angle on its own. */
export interface DirectorPanelPlacement {
  id: string; x: number; y: number; locked: boolean;
  /** Unlocked by hand although its target has frames, so it is not locked again. */
  unlocked_by_hand?: boolean;
  measured?: DirectorMeasuredGeometry | null;
  /** For a locked panel measured from its frames: activation sets its target's
   *  angle to the angle the frames were shot at. */
  plan_at_shot_angle?: boolean;
  /** Degrees counter-clockwise from the framing's angle on the plane; absent for 0. */
  angle_offset_degrees?: number;
  /** The name a person or the layout's name pattern gave the panel. It is shown in
   *  place of the id, and activation writes it after the target's name. Absent: the
   *  id is the name, and activation leaves an existing target's name as it is. */
  name?: string;
}
export interface DirectorLayout {
  min_overlap_percent: number;
  panels: DirectorPanelPlacement[];
  /** How a panel added from now on is named: `{n}` becomes its number and `{a}` its
   *  letter. Absent: a new panel has no name and is called by its id. */
  name_pattern?: string;
}
export type DirectorLayoutIssueKind = 'thin_overlap' | 'gap' | 'isolated' | 'disconnected';
export interface DirectorLayoutIssue { kind: DirectorLayoutIssueKind; panels: string[]; percent: number | null }
export interface DirectorFramingRequest {
  center: DirectorSkyPosition;
  position_angle_degrees: number;
  panel: DirectorPanelSize;
  layout: DirectorLayout;
  overlays: Array<{ id: string; size: DirectorPanelSize; position_angle_degrees: number }>;
  view: { center: DirectorSkyPosition; rotation_degrees: number } | null;
}
/** Tangent-plane degrees from the view center: east positive, view up positive. */
export type DirectorOffset = [number, number];
export interface DirectorFootprint {
  id: string;
  center: DirectorSkyPosition;
  corners: [DirectorSkyPosition, DirectorSkyPosition, DirectorSkyPosition, DirectorSkyPosition];
  view_corners: [DirectorOffset, DirectorOffset, DirectorOffset, DirectorOffset] | null;
}
export interface DirectorFramingPreview {
  schema_version: number;
  panels: Array<DirectorFootprint & {
    row: number; column: number; locked: boolean;
    /** The camera angle to shoot it at, east of north at its own center. */
    position_angle_degrees: number;
    angle_offset_degrees: number;
    measured?: DirectorMeasuredGeometry | null;
    plan_at_shot_angle?: boolean;
    /** The name a person gave the panel; absent, its id is its name. */
    name?: string;
  }>;
  overlays: DirectorFootprint[];
  extent: DirectorPanelSize;
  view_center_offset: DirectorOffset | null;
  issues: DirectorLayoutIssue[];
}
/** One rig framed on its own over the shared target: its panels, an angle of its own or the shared one, and a size set by hand or its own field. */
export interface DirectorRigFraming { rig_id: string; center: DirectorSkyPosition | null; position_angle_degrees: number | null; layout: DirectorLayout; panel: DirectorPanelSize | null }
export interface DirectorFramingDraft {
  project_id: string;
  revision: number;
  target_name: string;
  center: DirectorSkyPosition;
  position_angle_degrees: number;
  /** The shared framing's panels, placed around `center`. */
  layout: DirectorLayout;
  panel_rig_id: string | null;
  panel: DirectorPanelSize | null;
  shown_rig_ids: string[];
  survey_id: string;
  view_fov_degrees: number;
  updated_at_ms: number;
  /** Absent in drafts saved before rigs could be framed on their own. */
  rig_framings?: DirectorRigFraming[];
  /** The revision that last changed what activation writes; the view's survey, width and compared rigs leave it alone. */
  layout_revision?: number;
}
export interface DirectorFramingDraftView { project: DirectorIdentity; draft: DirectorFramingDraft | null }
export interface DirectorRigProfileSummary {
  rig: DirectorIdentity;
  catalog_slug: string;
  catalog_name: string;
  profile: DirectorRigProfile | null;
  field_of_view: DirectorFieldOfView | null;
  /** Starting exposure lengths for this rig's optics and sky. */
  default_exposure_seconds: { broadband: number; narrowband: number };
  /** The location and horizon planning uses. Absent from older servers. */
  site?: DirectorRigSite;
  /** The rig's filters: its Director plugin's wheel, else the typed list. Absent or null when unknown. */
  filter_list?: DirectorRigFilters | null;
}
/** Which record a rig's location or horizon came from. */
export type DirectorSiteOrigin = 'rig' | 'site' | 'none';
export interface DirectorRigSite {
  /** The planning site the rig names, if any. */
  site: DirectorIdentity | null;
  location: DirectorSite | null;
  location_from: DirectorSiteOrigin;
  horizon: DirectorHorizon;
  horizon_from: DirectorSiteOrigin;
}
export interface DirectorSiteProfile {
  site_id: string;
  revision: number;
  location: DirectorReported<DirectorSite> | null;
  horizon: DirectorReported<DirectorHorizon> | null;
  /** Where the site takes a cloud forecast from; null takes none. */
  forecast: ForecastSettings | null;
  /** The IANA time zone marks and overrides are entered and shown in; absent uses the browser's. */
  time_zone?: string | null;
  updated_at_ms: number;
}
export interface DirectorSiteProfileView { site: DirectorIdentity; profile: DirectorSiteProfile }
export interface DirectorSiteProfileEdit {
  expected_revision: number;
  location: DirectorEdited<DirectorSite> | null;
  horizon: DirectorEdited<DirectorHorizon> | null;
  /** Left out or null, the site takes no forecast. */
  forecast?: ForecastSettings | null;
  /** Left out or null, times use the browser's zone. */
  time_zone?: string | null;
}

export type ForecastProvider = 'open_meteo' | 'met_norway';
export interface ForecastSettings {
  provider: ForecastProvider;
  /** An hour at or under this much total cloud cover counts as clear. */
  cloud_threshold_percent: number;
  /** An hour this close to the dew point or closer, in °C, is not clear;
   *  absent leaves dew out. */
  dew_limit_celsius?: number;
}
/** Cloud cover in percent, and the air at 2 m, from start to end: an hour,
 *  or six further out. */
export interface ForecastHour {
  start_ms: number;
  end_ms: number;
  cloud_total: number;
  cloud_low: number | null;
  cloud_mid: number | null;
  cloud_high: number | null;
  /** Absent in a forecast fetched before PSF Guard asked for the air. */
  temperature_celsius?: number | null;
  dew_point_celsius?: number | null;
  humidity_percent?: number | null;
}
export interface SiteForecast {
  site_id: string;
  provider: ForecastProvider;
  /** When these hours arrived. */
  fetched_at_ms: number;
  /** When the provider last confirmed them unchanged. */
  checked_at_ms: number | null;
  /** After this the forecast counts as no information. */
  expires_at_ms: number;
  /** No new request before this: the provider's Expires. */
  refresh_after_ms: number | null;
  last_modified: string | null;
  hours: ForecastHour[];
}
export interface ForecastStatus {
  site_id: string;
  last_attempt_ms: number;
  /** Null when the last request succeeded. */
  last_error: string | null;
  /** The timer's failures in a row. */
  failures: number;
  /** No new request before this: the provider's Retry-After. */
  retry_after_ms: number | null;
}
export interface SiteForecastView {
  site: DirectorIdentity;
  settings: ForecastSettings | null;
  /** The credit the provider's licence asks for. */
  attribution: string | null;
  forecast: SiteForecast | null;
  /** Whether planning uses the kept forecast now. */
  fresh: boolean;
  status: ForecastStatus | null;
  next_refresh_ms: number | null;
}
export interface DirectorCutoutRequest {
  survey: string;
  ra: number;
  dec: number;
  fov: number;
  width: number;
  height: number;
  rotation: number;
  /** An offline map's version, so the browser never reuses a replaced map's pictures. */
  v?: string;
}
export type DirectorCutoutResult =
  | { state: 'ready'; blob: Blob }
  | { state: 'generating' }
  | { state: 'failed'; error: string };

export interface DirectorBandpass { id: string; name: string; kind: 'broadband' | 'narrowband' }
export interface DirectorMoonPolicy {
  enabled: boolean;
  separation_degrees: number;
  width_days: number;
  relax_degrees_per_degree: number;
  relax_min_altitude_degrees: number;
  relax_max_altitude_degrees: number;
  moon_down: boolean;
}
export interface DirectorTemplate {
  id: number;
  guid: string | null;
  profile_id: string;
  name: string;
  filter_name: string;
  gain: number | null;
  offset: number | null;
  bin: number | null;
  readout_mode: number | null;
  default_exposure: number;
  moon?: DirectorMoonPolicy;
  /** Exposures of this filter between dithers; 0 never dithers. Absent uses the project's interval, or the Director Session's. */
  dither_every?: number;
  bandpass: DirectorBandpass;
}
export interface DirectorTemplateList { catalog_slug: string; catalog_name: string; rig: DirectorIdentity | null; templates: DirectorTemplate[]; /** Templates left out by name, with why. */ warnings?: string[]; /** Templates of the database's other N.I.N.A. profiles, left out: the rig uses its own profile's. */ other_profile_templates?: number }
/** A template in Director's own library: settings any rig can shoot with; activation writes it into a rig database that lacks it. */
export interface DirectorLibraryTemplate {
  id: string;
  /** 0 until first saved. */
  revision: number;
  name: string;
  filter_name: string;
  gain: number | null;
  offset: number | null;
  bin: number | null;
  readout_mode: number | null;
  default_exposure_seconds: number;
  moon?: DirectorMoonPolicy;
  /** Exposures of this filter between dithers; 0 never dithers. Absent uses the project's interval, or the Director Session's. */
  dither_every?: number | null;
  updated_at_ms: number;
  bandpass: DirectorBandpass;
}
export type DirectorGoal = { kind: 'hours'; value: number } | { kind: 'frames'; value: number };
export interface DirectorObjective { id: string; bandpass_id: string; purpose: string; goal: DirectorGoal; priority: number }
export interface DirectorTemplateChoice {
  template_guid: string | null;
  template_id: number | null;
  name: string;
  filter_name: string;
  gain: number | null;
  offset: number | null;
  bin: number | null;
  readout_mode: number | null;
  moon?: DirectorMoonPolicy;
  /** Absent leaves the interval to the rig's template. */
  dither_every?: number | null;
}
export interface DirectorContribution {
  id: string;
  objective_id: string;
  rig_id: string;
  template: DirectorTemplateChoice;
  exposure_seconds: number;
  panel_ids: string[];
  enabled: boolean;
  /** This rig's own goal for the objective; absent means the objective's. */
  goal?: DirectorGoal | null;
}
export interface DirectorPlanDraft {
  project_id: string;
  revision: number;
  objectives: DirectorObjective[];
  contributions: DirectorContribution[];
  updated_at_ms: number;
}
export interface DirectorPlanView { project: DirectorIdentity; plan: DirectorPlanDraft | null }

/** `adopt` takes over a row already in the rig's database instead of
 *  adding a twin; `keep` is a plan on these targets activation leaves as
 *  it is. */
export type DirectorActivationAction = 'create' | 'update' | 'unchanged' | 'adopt' | 'disable' | 'keep' | 'merge';
export interface DirectorActivationChange { kind: 'project' | 'target' | 'template' | 'plan'; action: DirectorActivationAction; name: string; detail: string }
/** A rig on another PSF Guard: its rows go there by Sync once Apply has committed them here. */
export interface DirectorActivationPush {
  peer_id: string;
  peer_name: string;
  applied: boolean;
  summary: Record<string, number>;
  error: string | null;
  ts_file?: { path: string; revision?: string | null };
}
/** An exposure plan Target Scheduler shoots after an activation. */
export interface DirectorActivationShot {
  /** Its row in Target Scheduler. */
  plan: number;
  target: string;
  template: string;
  filter: string;
  gain: number | null;
  offset: number | null;
  exposure_seconds: number;
  desired: number;
  acquired: number;
  /** The objectives it serves; more than one when their frames are summed. */
  objectives: string[];
  /** It was off in Target Scheduler and comes back on. */
  turned_on: boolean;
}
export interface DirectorActivationRig {
  rig: DirectorIdentity;
  catalog_slug: string | null;
  catalog_name: string;
  profile_id: string | null;
  changes: DirectorActivationChange[];
  /** What Target Scheduler shoots in this rig's project afterwards. */
  shoots?: DirectorActivationShot[];
  warnings: string[];
  applied: boolean;
  push: DirectorActivationPush | null;
}
export interface DirectorActivationPushReport {
  project: DirectorIdentity;
  activation_revision: number;
  rigs: Array<{ rig: DirectorIdentity; catalog_name: string; push: DirectorActivationPush }>;
  warnings: string[];
}
/** What taking a rig's Target Scheduler values into the plan did. */
export interface DirectorTakenValues {
  plan_revision: number;
  framing_revision: number;
  /** What came in, one line each. */
  taken: string[];
  /** What stayed as planned, and why. */
  left: string[];
}
/** One Target Scheduler project whose scheduling limits differ from what
 *  its rig resolves to, and what Apply changes. */
export interface DirectorRigSchedulingProject {
  name: string;
  /** Target Scheduler's state: 0 draft, 1 active, 2 inactive, 3 closed. */
  state: number;
  /** The plan that sets some of this project's limits itself. */
  plan: DirectorIdentity | null;
  changes: Array<{ label: string; was: string; now: string }>;
}
/** A rig's scheduling limits against every project in its database. */
export interface DirectorRigScheduling {
  rig: DirectorIdentity;
  catalog_slug: string;
  catalog_name: string;
  projects: DirectorRigSchedulingProject[];
  /** Projects that already have every limit. */
  matching: number;
  /** Limits no scope sets, which no project is given. */
  unset: string[];
  digest: string;
  applied: boolean;
  /** When rig scheduling last changed this rig's projects. */
  last_applied_ms: number | null;
  /** When the Sync plugin last pulled planning from the rig's database here. */
  planning_pulled_ms: number | null;
  push: { peer_id: string; peer_name: string; applied: boolean; error: string | null } | null;
  warnings: string[];
}
/** Frames Target Scheduler's exposure plans ask for, took, accepted and rejected. */
export interface DirectorFrameCounts { desired: number; acquired: number; accepted: number; rejected: number }
export interface DirectorObjectiveProgress {
  objective_id: string;
  frames: DirectorFrameCounts;
  /** Exposure plans counting toward it; 0 until one is written. */
  exposure_plans: number;
  /** Objectives sharing an exposure plan with it, which sums their frames. */
  shared_with?: string[];
}
/** One rig's progress on a plan, read from its database. */
export interface DirectorRigProgress {
  rig_id: string;
  /** Its Target Scheduler project; state 0 draft, 1 active, 2 inactive, 3 closed. */
  project: { name: string; state: number } | null;
  objectives: DirectorObjectiveProgress[];
  /** Exposure plans no objective of this rig claims. */
  other: DirectorFrameCounts;
  total: DirectorFrameCounts;
  note: string | null;
}
export interface DirectorPlanProgress { rigs: DirectorRigProgress[] }
export interface DirectorActivationReport {
  project: DirectorIdentity;
  framing_revision: number;
  plan_revision: number;
  panels: number;
  rigs: DirectorActivationRig[];
  warnings: string[];
  preview_digest: string;
  applied: boolean;
  activation_revision: number | null;
}
/** How a remote rig's rows reached the PSF Guard at its site: waiting
 *  (never tried), failed with `error`, or `applied`. */
export interface DirectorActivationRemotePush {
  rig_id: string;
  peer_id: string;
  peer_name: string;
  applied: boolean;
  attempted_at_ms?: number;
  error?: string;
}
export interface DirectorActivation {
  project_id: string;
  revision: number;
  framing_revision: number;
  plan_revision: number;
  coordinator_instance_id: string;
  applied_at_ms: number;
  rigs: Array<{ rig_id: string; catalog_id: string; project_guid: string; profile_id: string; targets: Array<{ panel_id: string; target_guid: string }>; plans: Array<{ contribution_id: string; objective_id: string; target_guid: string; exposureplan_guid: string; required_frames: number }> }>;
  /** One per remote rig whose site still counts; absent when none. */
  pushes?: DirectorActivationRemotePush[];
}

/** One activated panel's latest stack, placed by its plate solve when it has one. */
export interface DirectorMosaicPanel {
  panel_id: string;
  rig: DirectorIdentity;
  catalog_slug: string | null;
  catalog_name: string;
  target_guid: string | null;
  target_id: number | null;
  target_name: string | null;
  progress: { desired: number; acquired: number; accepted: number } | null;
  status: 'ready' | 'unsolved' | 'no_stack' | 'missing_target' | 'missing_catalog';
  /** The stack drawn by default: the first of `stacks`. */
  preview: SkyPreview | null;
  /** Every finished stack of the panel's target, best first. */
  stacks: SkyPreview[];
}
/** Where a framing panel's frames were shot: `framing_rig_id` names the rig
 *  framed on its own the panel belongs to, null for the shared framing. */
export interface DirectorMeasuredPanel {
  framing_rig_id: string | null; panel_id: string; geometry: DirectorMeasuredGeometry;
  /** The angle the panel's target is planned at in the rig database: the angle
   *  Sequence grades its frames against. Null when the database records none. */
  target_angle_degrees?: number | null;
}
export interface DirectorMosaicPreview {
  project: DirectorIdentity;
  activation_revision: number | null;
  framing_revision: number | null;
  framing_stale: boolean;
  panels: DirectorMosaicPanel[];
  /** Absent from servers before panels followed their shots. */
  measured?: DirectorMeasuredPanel[];
  warnings: string[];
}

/** One target of a linked project, with the frames its exposure plans ask for, have and have accepted. */
/** Frames graded rejected are counted apart; acquired minus accepted minus rejected is still pending. */
export interface DirectorTargetProgress { name: string; desired: number; acquired: number; accepted: number; rejected: number; center: DirectorSkyPosition | null; rotation_degrees: number | null }
export interface DirectorPlanLink {
  catalog_slug: string;
  catalog_name: string;
  rig: DirectorIdentity;
  source_project_guid: string;
  source_row_id: number | null;
  source_name: string | null;
  /** The listing could not read this rig's database; the project may well
   *  be there. */
  source_unread?: boolean;
  /** Target Scheduler's project state there: 0 draft, 1 active, 2 inactive, 3 closed. */
  source_state?: number | null;
  /** First and last capture of the project's frames there, Unix seconds. */
  earliest_capture_s?: number | null;
  latest_capture_s?: number | null;
  targets: DirectorTargetProgress[];
}
/** Enough of a saved framing for the plan list to draw its survey thumbnail. */
export interface DirectorFramingSummary {
  /** `draft`: saved in Director. `catalog`: the linked database's target stands in until a draft is saved. */
  source: 'draft' | 'catalog';
  revision: number;
  target_name: string;
  panels: number;
  panel_rig_id: string | null;
  center: DirectorSkyPosition;
  position_angle_degrees: number;
  panel: DirectorPanelSize | null;
  layout: DirectorLayout;
  survey_id: string;
  extent: DirectorPanelSize | null;
}
export interface DirectorPlanRow {
  project: DirectorIdentity;
  links: DirectorPlanLink[];
  /** Frames across every linked database; null until some database holds a target. */
  progress: { desired: number; acquired: number; accepted: number; rejected: number; targets: number } | null;
  framing: DirectorFramingSummary | null;
  plan: { revision: number; objectives: number; rigs: number } | null;
  activation: { revision: number; applied_at_ms: number; rigs: number } | null;
  /** Why the rigs lack the plan: never activated, the saved plan or
   *  framing newer than the last activation, rigs it left out, rigs whose
   *  Target Scheduler rows changed since it wrote them, or sites that have
   *  not received it.
   *  Null when there is nothing to activate, including a plan that still
   *  follows its Target Scheduler import. Older servers leave it out. */
  activation_due?: DirectorActivationDue | null;
}
export interface DirectorActivationDue {
  never: boolean;
  /** The saved parts newer than the last activation. */
  parts: Array<'plan' | 'framing'>;
  /** Rigs the saved plan shoots that the last activation left out. */
  left_out: DirectorIdentity[];
  /** Rigs whose Target Scheduler rows changed since the last activation wrote them. */
  differs: DirectorIdentity[];
  /** Sites, by name, that have not applied the last activation. */
  unsent: string[];
}
export interface DirectorPlanList { rows: DirectorPlanRow[]; warnings: string[] }
/** What attaching a plan did: whose links moved, and which drafts came along because this plan had none. */
export interface DirectorAttached { into: DirectorIdentity; absorbed: DirectorIdentity; moved_links: number; framing_taken: boolean; plan_taken: boolean }
export interface DirectorRigStatus { rig_id: string; session_id: string; reported_at_ms: number; payload: Record<string, unknown>; received_at_ms: number }
export interface DirectorContact { at_ms: number; detail: string | null }
export type DirectorConnectivityState = 'online' | 'stale' | 'offline' | 'never';
export interface DirectorOperationReceipt {
  received_at_ms: number;
  event: { ledger_id: string; sequence: number; preparation_id: string; event: {
    kind: 'completed'; observation: {
      command: { target_id: string; operation: { operation: string } };
      completion: { ended_at_ms: number; elapsed_ms: number; outcome: { outcome: string; reason?: string } };
    };
  } };
}
/** One rig as the operator sees it: connectivity from server receipt times, the newest report, and what it is assigned. */
export interface DirectorRigStatusView {
  weather?: import('./weatherTypes').RigWeather;
  rig: DirectorIdentity;
  catalog_slug: string | null;
  catalog_name: string | null;
  status: DirectorRigStatus | null;
  status_age_ms: number | null;
  /** The report exceeded its freshness window; history, not now. */
  status_stale: boolean;
  checkins: Array<{ rig_id: string; ledger_id: string; highest_contiguous: number; highest_seen: number; last_checkin_ms: number }>;
  contacts: { program_pull: DirectorContact | null; check_in: DirectorContact | null; status: DirectorContact | null };
  connectivity: { state: DirectorConnectivityState; last_contact_ms: number | null; age_ms: number | null };
  assignments: Array<{ project: DirectorIdentity; activation_revision: number; applied_at_ms: number }>;
  pending_receipts: number;
  recent_operations?: DirectorOperationReceipt[];
  /** Projects Target Scheduler has Active in the rig's database, including
   *  Director activations; null when the database could not be read. */
  active_projects?: number | null;
  /** The Sync plugin on this rig's database; absent without Sync. */
  sync?: SyncLive | null;
  /** When the rig's plugins last pulled planning, grades or the program,
   *  and the problems that keep the server's changes from the rig. */
  reach?: DirectorRigReach;
}

/** What reached one rig, and what stops the rest. */
export interface DirectorRigReach {
  /** When the Sync plugin last pulled planning: an export of planning, or
   *  of the whole catalog, that worked. */
  planning_pulled_ms: number | null;
  /** When the Sync plugin last pulled grades. */
  grades_pulled_ms: number | null;
  /** When the Sync plugin last sent its captures: a merge applied here. */
  merged_ms: number | null;
  /** When rig scheduling last changed the rig's projects. */
  scheduling_applied_ms: number | null;
  /** An activation or rig scheduling changed the rig's planning after the
   *  Sync plugin's newest planning pull, so N.I.N.A. does not have it yet. */
  changes_waiting: boolean;
  problems: DirectorRigProblem[];
}

/** Something that keeps the server's changes from a rig, or its captures
 *  from the server. */
export type DirectorRigProblem =
  | { kind: 'planning_not_pulled'; merged_ms: number; planning_pulled_ms: number | null; changes_waiting: boolean }
  | { kind: 'program_not_pulled'; active_ms: number; active_from: 'director' | 'target_scheduler'; program_pulled_ms: number | null }
  | { kind: 'duplicate_pairing'; plugin: 'sync' | 'director'; name: string; clients: DirectorPairedClient[] }
  | { kind: 'no_plugin_paired' };

/** One pairing, for telling a stale one from the one in use. */
export interface DirectorPairedClient {
  /** The ID a removal takes. */
  client_id: string;
  paired_at_ms: number;
  /** Sync pairings only: when this pairing last called. */
  last_contact_ms: number | null;
  /** Sync pairings only: the plugin version it last reported. */
  version: string | null;
}

/** The fields that say what a rig is doing now. */
export type DirectorRigNowFields = Pick<DirectorRigStatusView, 'rig' | 'catalog_slug' | 'catalog_name' | 'status' | 'status_age_ms' | 'status_stale' | 'connectivity' | 'sync'>;

/** What each rig is doing now, from `/rigs/summary`: the server keeps it in
 *  memory and decides which plugin's report speaks and whether the rig is
 *  exposing. The header's Rigs tab, the Sky and Night details read this;
 *  Live reads the full `/rigs/status`. */
export interface DirectorRigSummary extends DirectorRigNowFields {
  /** The plugin whose report says what the rig is doing now. */
  report: 'director' | 'sync' | null;
  /** A fresh report from either plugin says the rig is exposing. */
  exposing: boolean;
}

/** What a Sync client last did, from the server's Sync audit log. */
export interface SyncLatestAction {
  at_ms: number;
  action: 'export' | 'preview' | 'preview_refresh' | 'apply' | 'pair' | 'flat_history_snapshot' | 'flat_history_acknowledge' | 'star_detection_profile' | 'image_upload' | string;
  outcome: 'ok' | 'refused' | 'failed';
  operation?: string;
  detail?: string;
  summary?: Record<string, number>;
}

/** The running N.I.N.A. instruction the Sync plugin judged most specific. */
export interface SyncSequenceActivity {
  kind: string;
  name?: string;
  started_ms?: number;
  until_ms?: number;
  target_name?: string;
  filter?: string;
  exposure_seconds?: number;
  completed?: number;
  total?: number;
  target_temperature_c?: number;
}

export interface SyncSequenceStatus {
  session_id: string;
  reported_at_ms: number;
  received_at_ms: number;
  fresh_for_ms: number;
  running: boolean;
  operation?: string;
  activity?: SyncSequenceActivity;
  recent: { image_saved_ms?: number; dither_ms?: number; autofocus_ms?: number; meridian_flip_ms?: number };
}

export interface SyncLive {
  last_contact_ms: number | null;
  plugin_version: string | null;
  latest_action: SyncLatestAction | null;
  /** Kinds of action whose newest attempt was refused or failed, newest first. */
  problems?: SyncLatestAction[];
  sequence: SyncSequenceStatus | null;
  sequence_stale: boolean;
}

export interface DirectorResolvedName { query: string; name: string; ra_degrees: number; dec_degrees: number; source: string }
/** One local catalog name for the search dropdown, with what matched the typing. */
export interface DirectorNameSearchHit { tail_pa_degrees?: number; name: string; common_name: string; kind: string; ra_degrees: number; dec_degrees: number; matched: string; source: string }
export interface DirectorNameSearch {
  query: string;
  local: { available: boolean; note?: string; items: DirectorNameSearchHit[] };
  online: DirectorResolvedName | null;
  online_state: 'skipped' | 'hit' | 'miss' | 'failed';
  online_note?: string;
  online_cached: boolean;
}

/** One catalog layer of sky marks: whether its catalog is on the server, and what it found. */
export interface DirectorMarkLayer<T> { available: boolean; note?: string; items: T[] }
export interface DirectorObjectMark {
  id: string; name: string; common_name: string; kind: string; ra_degrees: number; dec_degrees: number;
  mag: number | null; major_arcmin: number | null; minor_arcmin: number | null; position_angle_degrees: number | null; prominence: number;
}
export interface DirectorMinorBodyMark {
  name: string; kind: 'comet' | 'asteroid'; ra_degrees: number; dec_degrees: number; mag: number; distance_au: number;
  motion_arcsec_per_hour: number | null; direction_pa_degrees: number | null;
}
export interface DirectorSolarSystemMark { name: string; kind: 'sun' | 'moon' | 'planet'; ra_degrees: number; dec_degrees: number; distance_au: number; elongation_degrees: number }
export interface DirectorSkyMarks {
  hidden: string[];
  catalogs?: string[];
  at_ms: number;
  radius_degrees: number;
  objects: DirectorMarkLayer<DirectorObjectMark>;
  minor_bodies: DirectorMarkLayer<DirectorMinorBodyMark>;
  solar_system: DirectorSolarSystemMark[];
}
/** `catalogs` names the catalog prefixes to keep, comma-separated, and `hide` those to leave out; with neither the server hides PGC and HD. */
export interface DirectorSkyMarksQuery { ra: number; dec: number; fov: number; aspect: number; at: number; limit?: number; hide?: string; catalogs?: string }

export interface DirectorNightTarget {
  id: string; hours_up: number; hours_up_moon_down: number; hours_lost_to_meridian: number; transit_ms: number | null; max_altitude_degrees: number; min_moon_separation_degrees: number;
  /** Hours up inside the night's availability: marks and forecast counted. */
  hours_up_available: number;
}
export interface DirectorNight {
  date: string;
  noon_ms: number;
  dusk_ms: number | null;
  dawn_ms: number | null;
  dark_hours: number;
  /** Dark hours inside the night's availability. */
  available_dark_hours: number;
  moon_illumination: number;
  moon_hours_up_in_dark: number;
  targets: DirectorNightTarget[];
}
export interface DirectorNightSample {
  t_ms: number;
  sun_altitude_degrees: number;
  moon_altitude_degrees: number;
  targets: Array<{ altitude_degrees: number; azimuth_degrees: number; horizon_altitude_degrees: number | null; allowed: boolean; meridian_blocked: boolean }>;
}
export interface DirectorRigFeasibility {
  rig: DirectorIdentity;
  catalog_name: string;
  site: DirectorSite;
  custom_horizon: boolean;
  /** The rig profile's limits and the plan's, the tighter of each. */
  limits: DirectorLimits & { horizon_offset_degrees?: number; meridian_window_minutes?: number };
  /** Where this rig was timed: its own framing's center, else the shared one. */
  center?: DirectorSkyPosition;
  nights: DirectorNight[];
  /** Each night's marks and forecast, one for one with `nights`. */
  availability: import('./nightPlanTypes').NightAvailabilityView[];
  curve: { night: DirectorNight; samples: DirectorNightSample[] };
  hours_needed: number | null;
  /** Nights until done at the target's clear hours, marks and forecast
   *  counted; the rig's other plans are not. */
  nights_to_complete: number | null;
  in_plan: boolean;
}

/** When each rig a plan is activated on finishes it, by the rig's own
 *  schedule. */
export interface DirectorProjection {
  nights: number;
  rigs: DirectorRigProjection[];
  warnings: string[];
}
/** What a rig's schedule says of the plan. */
export type DirectorProjectionOutcome =
  /** Planned: the night the last frame is planned, null when not within
   *  the nights; `unscheduled` exposure plans owe frames but are left out. */
  | { kind: 'scheduled'; completes_on: string | null; unscheduled: number }
  /** The rig has every frame the plan needs from it. */
  | { kind: 'done' }
  | { kind: 'skipped'; reason: string };
export interface DirectorRigProjection {
  rig_id: string;
  catalog_name: string | null;
  runtime: import('./nightPlanTypes').NightRuntime | null;
  outcome: DirectorProjectionOutcome;
  /** The scheduled nights, in order. */
  dates: string[];
  /** Frames planned for the plan each night. */
  planned: number[];
  /** Other plans scheduled while the plan still owes frames, the most hours first. */
  others: Array<{ name: string; hours: number }>;
  /** What the rig's night plans noted, such as goals left out of its program. */
  notes: string[];
}
/** What `/sky/visible-region` is asked: a rig, and optionally a minimum
 *  time and which nights. `span: 'now'` is tonight and the 30 nights after;
 *  `span: 'year'` is every night of a year, one a week measured. Without `span`: `nights`
 *  in a row (one when left out) from `first_night` (`YYYY-MM-DD`, the
 *  evening's date at the rig's site; tonight when left out). */
export interface DirectorVisibleSkyRequest {
  rig: string;
  minimum_minutes?: number;
  span?: 'now' | 'year';
  /** With `span: 'year'`: send each measured night's grid too. */
  measured?: boolean;
  /** Who began the request: `interactive` when a person asked for this
   *  picture by a click, left out for what a page draws on its own. */
  priority?: 'viewed' | 'interactive';
  first_night?: string;
  nights?: number;
}
/** Lines around the sky that meets the minimum time, and its share of the
 *  whole sky. Each line is closed, in ICRS degrees, and runs with that sky
 *  on its left, seen with north up and right ascension rising to the right. */
export interface DirectorVisibleSkyRegion {
  lines: Array<Array<[number, number]>>;
  sky_fraction: number;
  /** The southernmost and northernmost declination inside the lines; null
   *  when no sky is. */
  declinations: [number, number] | null;
}
/** The sky a rig has in view, in the dark, for at least a minimum time
 *  without a break, over the nights counted. */
export interface DirectorVisibleSky {
  rig: DirectorIdentity;
  planning_site: DirectorIdentity | null;
  site: { latitude_degrees: number; longitude_degrees: number; elevation_meters: number };
  location_from: DirectorSiteOrigin;
  /** `custom`: a horizon curve with the altitude limits. `flat`: the
   *  minimum altitude all round. */
  horizon: 'custom' | 'flat';
  horizon_from: DirectorSiteOrigin;
  limits: { minimum_altitude_degrees: number; maximum_altitude_degrees: number; horizon_offset_degrees: number };
  /** The minimum time used, and the rig's own. */
  minimum_minutes: number;
  rig_minimum_minutes: number;
  step_minutes: number;
  dark_below_degrees: number;
  nights: Array<{ date: string; dusk_ms: number | null; dawn_ms: number | null }>;
  /** How the nights were chosen, and the nights from each to the next: 1
   *  for nights in a row, 7 for a year. */
  span: 'now' | 'year';
  every_nights: number;
  /** The grid the nights were counted on: nodes every `degrees`, columns
   *  of right ascension from 0h, rows from the south pole. */
  grid: { degrees: number; columns: number; rows: number };
  /** How many nights are counted. For nights in a row, the length of
   *  `nights`. For a year, every night from the first of `nights` to the
   *  last: `nights` are the ones measured, one a week, and the server
   *  works out the six between each two from them. */
  nights_counted: number;
  /** For each node, on how many of the nights counted it is in view: two
   *  bytes a node, low byte first, row by row, in base64. */
  counts: string;
  /** With a year asked for with `measured`: each measured night's grid, to add up the nights of one
   *  time of year from. `in_view` is base64 of a bit a node, the lowest
   *  bit of each byte first, `bytes_a_night` bytes for each of `nights`.
   *  A night between two measured nights has a node in view only where
   *  the night before has it `turn_degrees_a_night` back along its row
   *  for each night since and the night after has it as far on for each
   *  night to come; a turn between two columns asks both. */
  measured?: { in_view: string; bytes_a_night: number; turn_degrees_a_night: number };
  /** Left out for a year, whose picture leaves clear the sky in
   *  `at_least` instead. */
  every_night?: DirectorVisibleSkyRegion;
  /** With a year: the sky in view on at least `nights` of the nights
   *  counted, in total and not in a row. A year's picture leaves this sky
   *  clear and draws its solid line round it. */
  at_least?: DirectorVisibleSkyRegion & { nights: number };
  /** Null for one night, when it is the same sky as `every_night`. */
  any_night: DirectorVisibleSkyRegion | null;
}
/** What `/sky/visible-places` is asked: the rig, minimum and nights as for
 *  the picture, and up to 16 places in ICRS degrees. */
export interface DirectorVisiblePlacesRequest extends DirectorVisibleSkyRequest {
  places: DirectorSkyPosition[];
}
/** On how many of the nights counted each place is in view, measured for
 *  the place itself. */
export interface DirectorVisiblePlaces {
  first_night: string;
  nights_counted: number;
  /** With a year: how many nights a place needs to be inside the
   *  picture's solid line, and `at_least` on each place says whether it
   *  has them. */
  at_least_nights?: number;
  places: Array<{ ra_degrees: number; dec_degrees: number; nights_in_view: number; at_least?: boolean }>;
}
export interface DirectorFeasibility {
  center: DirectorSkyPosition;
  target_name: string;
  nights: number;
  rigs: DirectorRigFeasibility[];
  warnings: string[];
}

/** The collaboration a plan came from, and what leaving it removes. */
export interface DirectorPlanCollaboration {
  /** The collaboration server's host, such as collab.starfront.space. */
  host: string;
  base_url: string;
  remote_project_id: string;
  remote_project_name: string | null;
  /** Nightly assignments imported for the plan. */
  imports: number;
  /** Reports the coordinator has not acknowledged. */
  unsent_reports: number;
  /** Reports the coordinator acknowledged. */
  sent_reports: number;
  /** Frames queued for or sent in a report. */
  reported_frames: number;
  /** File transfers for the imports that have not finished. */
  transfers: number;
  /** Connections whose nightly intake lists the remote project. */
  nightly_intake: string[];
  /** Assignments still open in the rig databases. */
  open_assignments: number;
  /** Every task's rig is signed in here, so leaving can decline the tasks at the coordinator. */
  coordinator_reachable: boolean;
  /** Rigs signed in to the coordinator, whose tasks leaving declines. */
  signed_in: string[];
  /** Rigs that are not, whose tasks the person must decline there. */
  not_signed_in: string[];
}
/** What telling the coordinator did when a plan left its collaboration. */
export interface DirectorCoordinatorOutcome {
  host: string;
  /** Tasks there were to decline. */
  tasks: number;
  /** Tasks the coordinator declined. */
  declined: string[];
  /** Why a task could not be declined, one sentence each. */
  problems: string[];
}
export interface DirectorCollaborationLeave {
  name: string;
  /** Null for a plan of its own. */
  collaboration: DirectorPlanCollaboration | null;
  /** Linked databases leaving cannot reach: their assignments stay open. */
  warnings: string[];
  refusal: string | null;
}
export interface DirectorCollaborationLeft {
  state: 'left';
  name: string;
  collaboration: DirectorPlanCollaboration;
  /** Open assignments ended in the rig databases. */
  assignments_ended: number;
  /** Linked databases whose assignments could not be ended. */
  warnings: string[];
  coordinator: DirectorCoordinatorOutcome;
}
/** What deleting a plan would delete: each linked database's project, and
 *  why the plan cannot be deleted, if it cannot. */
export interface DirectorPlanDeletion {
  name: string;
  /** The collaboration the plan came from, which deleting leaves. */
  collaboration: DirectorPlanCollaboration | null;
  databases: {
    /** The project's GUID, which the delete keys its digest by. */
    source_project_guid: string;
    catalog_slug: string | null;
    catalog_name: string | null;
    /** The Target Scheduler database this catalog copies from. */
    synced_from: string | null;
    project: { id: number; name: string; state: number | null; targets: number; exposure_plans: number; frames: number; digest: string } | null;
    problem: string | null;
  }[];
  refusal: string | null;
}
export type DirectorPlanDeletionOutcome =
  | { state: 'deleted'; name: string; databases: string[]; coordinator?: DirectorCoordinatorOutcome }
  | { state: 'changed'; preview: DirectorPlanDeletion; deleted: string[] }
  | { state: 'stopped'; error: string; deleted: string[] };
