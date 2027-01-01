// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

import type { CollaborationVisit, DirectorPlanCollaboration, DirectorCoordinatorOutcome } from './collaboration';

import type { NightRuntime, DirectorIdentity, DirectorSite, DirectorSkyPosition, NightDate, MeridianExclusion, NightAvailabilityView } from './nightPlans';

import type { SkyPreview } from './mosaic';

import type { ForecastProvider, ForecastHour, RigWeather } from './weather';

export type DirectorStatus = {
  protocol_version: number;
  enabled: boolean;
  instance_id: string | null;
  /**
   * Whether this server may write into rig databases: activate plans,
   * adopt catalogs in place, and edit Target Scheduler rows. Without it,
   * Planning is read-only over the catalogs.
   */
  database_management: boolean;
};

export type DirectorIdentityQuery = {
  after?: string | null;
  limit?: number;
};

export type DirectorCreateIdentity = {
  id: string;
  name: string;
};

export type DirectorRenameIdentity = {
  expected_revision: number;
  name: string;
};

export type DirectorAttachRequest = {
  /**
   * The plan to absorb: every database link it has moves to this plan.
   */
  from_project_id: string;
};

export type DirectorDetachRequest = {
  catalog_slug: string;
  source_project_guid: string;
  /**
   * The name for the plan the project gets back; its own name, as a rule.
   */
  name: string;
  /**
   * The plan's work for this database's rig goes with the project. Sent
   * once the person has seen what that is; without it a plan that has
   * such work answers 409 saying what would go.
   */
  drop_rig_work?: boolean;
};

export type ActivatedPlan = {
  contribution_id: string;
  objective_id: string;
  target_guid: string;
  exposureplan_guid: string;
  required_frames: number;
  /**
   * What the objective asked for when this was activated, so the rig's
   * program keeps serving the reviewed activation while the plan is
   * edited. Absent in records written before it was kept.
   */
  intent?: PlanIntent;
  /**
   * The contribution's moonlight limit as activated.
   */
  moonlight_limit?: number;
};

export type ActivatedRig = {
  rig_id: string;
  catalog_id: string;
  project_guid: string;
  profile_id: string;
  targets: Array<ActivatedTarget>;
  plans: Array<ActivatedPlan>;
  /**
   * A fingerprint of the project's planning rows in the rig database
   * once this activation wrote them, so a later listing can tell they
   * changed there. Absent in records written before it was kept.
   */
  rows_digest?: string;
};

export type ActivatedTarget = {
  panel_id: string;
  /**
   * Reviewed comet identity and panel placement, independent of later edits.
   */
  comet?: CometFraming;
  target_guid: string;
};

export type DirectorActivation = {
  project_id: string;
  /**
   * Increments on every apply; not compare-and-set, since an apply is the
   * reviewed result of a preview digest.
   */
  revision: number;
  framing_revision: number;
  plan_revision: number;
  coordinator_instance_id: string;
  applied_at_ms: number;
  rigs: Array<ActivatedRig>;
  inactive_rigs?: Array<InactiveRig>;
  /**
   * One per remote rig, rigs and inactive rigs alike; none for a rig on
   * this server, or in records written before pushes were kept.
   */
  pushes?: Array<DirectorActivationRemotePush>;
};

export type AuditAction = "capabilities" | "export" | "preview" | "preview_refresh" | "apply" | "pair" | "flat_history_snapshot" | "flat_history_pending" | "flat_history_acknowledge" | "star_detection_profile" | "image_upload" | "director_image_upload" | "sequence_status";

export type AuditOutcome = "ok" | "refused" | "failed";

export type DirectorBandpass = {
  /**
   * Stable lower-case identity such as `luminance`, `red`, `h_alpha`, `oiii`.
   */
  id: string;
  name: string;
  kind: BandpassKind;
};

export type BandpassKind = "broadband" | "narrowband";

export type Binning = {
  x: number;
  y: number;
};

export type BodyKind = "sun" | "moon" | "planet";

/**
 * The gain and offset N.I.N.A. uses for a frame whose template sets neither.
 * A recipe must carry explicit values, so these fill in the template's -1.
 * `None` where the camera has no such control.
 */
export type DirectorCameraDefaults = {
  gain: number | null;
  offset: number | null;
};

/**
 * The originating catalog identity is not a URL slug, file name or telescope.
 */
export type DirectorCatalogIdentity = {
  id: string;
  origin_instance_id: string;
};

export type CatalogRig = {
  catalog: DirectorCatalogIdentity;
  rig: DirectorIdentity;
};

export type CometFraming = {
  name: string;
  /**
   * East and north on the tangent plane at the nucleus, in milliarcseconds.
   */
  offset_mas: [number, number];
};

export type Command = {
  preparation_id: string;
  ordinal: number;
  goal_id: string;
  target_id: string;
  recipe_id: string;
  operation: Operation;
};

export type DirectorPluginEquipment = {
  rig_id: string;
  id: string;
  camera_id: string;
  filter_wheel_id: string | null;
  filters: Array<Filter>;
  binning_modes: Array<Binning>;
  readout_modes: Array<number>;
  gain: ProgramControl;
  offset: ProgramControl;
  exposure_min_ms: number;
  exposure_max_ms: number;
  enable_slew_center: boolean;
  dither_every: number;
};

/**
 * Resolved recipe and local equipment context, immutable for one preparation.
 */
export type Context = {
  goal_id: string;
  target_id: string;
  recipe_id: string;
  previous_target_id: string | null;
  filter_id: string;
  readout_mode: number;
  mount_parked: boolean;
  rotator_connected: boolean;
  enable_slew_center: boolean;
  dither_every: number;
  /**
   * None inherits the target cadence; zero explicitly disables dithering.
   */
  dither_override: number | null;
  /**
   * Confirmed exposures in this filter since the last successful dither.
   * Different recipes using the same filter share this counter.
   */
  filter_exposures_since_dither: number;
};

export type DirectorContribution = {
  id: string;
  objective_id: string;
  rig_id: string;
  template: DirectorTemplateChoice;
  exposure_seconds: number;
  /**
   * Panel IDs from the framing draft; empty means every panel.
   */
  panel_ids: Array<string>;
  enabled: boolean;
  /**
   * This rig's own goal for the objective, in place of the objective's,
   * for a slower or faster rig. Absent means the objective's goal.
   */
  goal?: DirectorGoal | null;
};

export type Decision =
  | { "action": "acquire", goal_id: string, reason: string, }
  | { "action": "continue", reason: string, }
  | { "action": "stop", reason: string, }
  | { "action": "check_in", reason: string, }
  | { "action": "wait", reason: string, }
  | { "action": "complete", reason: string, };

export type DirectorReported<T> = {
  value: T;
  source: DirectorSource;
  reported_at_ms: number;
};

/**
 * How the camera angle can change between the plan and the sky.
 */
export type DirectorRotation =
  | { "mode": "fixed", angle_degrees: number, }
  | { "mode": "manual", angle_degrees: number, }
  | { "mode": "rotator", };

/**
 * Blocking estimates, not deadlines. Hook estimates include their nested work.
 */
export type Estimates = {
  unpark_ms: number;
  center_ms: number;
  before_target_ms: number;
  dither_ms: number;
  filter_ms: number;
  readout_ms: number;
  capture_overhead_ms: number;
};

export type Event = {
  schema_version: number;
  ledger_id: string;
  sequence: number;
  contract_version: number;
  engine_version: string;
  assignment_id: string;
  assignment_revision: number;
  rig_id: string;
  configuration_id: string;
  preparation_id: string;
  event: EventKind;
};

export type EventKind =
  | { "kind": "started", context: Context, estimates: Estimates, }
  | { "kind": "issued", command: Command, issued_at_ms: number, }
  | { "kind": "completed", observation: Observation, }
  | { "kind": "halted", decision: Decision, }
  | { "kind": "closed" }
  | { "kind": "captured", capture_id: string, };

export type PreferenceFactor = "importance" | "window_urgency" | "altitude" | "moon_opportunity" | "completion" | "efficiency" | "continuity";

export type FeedCursor = {
  rig_id: string;
  ledger_id: string;
  /**
   * Every sequence up to and including this one is stored.
   */
  highest_contiguous: number;
  /**
   * The largest sequence stored, which may sit past a gap.
   */
  highest_seen: number;
  last_checkin_ms: number;
};

/**
 * Values every framing view needs, computed one way for server and browser.
 */
export type DirectorFieldOfView = {
  width_degrees: number;
  height_degrees: number;
  pixel_scale_arcsec: number;
  focal_ratio: number | null;
};

export type Filter = {
  id: string;
  /**
   * No wheel means one fixed optical filter with a null position.
   */
  position: number | null;
};

/**
 * A site's forecast provider and clear-sky thresholds. Without settings,
 * forecasts are off for the site and PSF Guard sends nothing about it.
 */
export type ForecastSettings = {
  provider: ForecastProvider;
  /**
   * An hour at or under this much total cloud cover, in percent, counts
   * as clear.
   */
  cloud_threshold_percent: number;
  /**
   * An hour whose air is this close to its dew point or closer, in °C,
   * does not count as clear. `None` leaves dew out.
   */
  dew_limit_celsius?: number;
};

/**
 * How a site's refresh went: the last attempt and, after a failure, why.
 */
export type ForecastStatus = {
  site_id: string;
  last_attempt_ms: number;
  /**
   * `None` when the last attempt succeeded.
   */
  last_error: string | null;
  /**
   * The timer's failures in a row, for its backoff. A failed Fetch now
   * is not counted.
   */
  failures: number;
  /**
   * No new request before this: the provider's `Retry-After` on the last
   * failure.
   */
  retry_after_ms?: number | null;
};

export type DirectorFramingDraft = {
  project_id: string;
  /**
   * Compare-and-set revision; every accepted change increments it.
   */
  revision: number;
  target_name: string;
  center: DirectorSkyPosition;
  position_angle_degrees: number;
  /**
   * The shared framing's panels, placed around `center`.
   */
  layout: DirectorLayout;
  /**
   * The rig whose field defines one panel, when one is chosen.
   */
  panel_rig_id: string | null;
  /**
   * The panel size in use; copied from the rig when one is chosen so the
   * draft still reads the same after that rig's profile changes.
   */
  panel: DirectorPanelSize | null;
  /**
   * Rigs whose fields the view overlays for comparison.
   */
  shown_rig_ids: Array<string>;
  survey_id: string;
  /**
   * Width of the view in degrees.
   */
  view_fov_degrees: number;
  updated_at_ms: number;
  /**
   * Rigs framed on their own over the same target: their own panels,
   * panel size and camera angle. A rig not listed shoots the shared
   * framing.
   */
  rig_framings?: Array<DirectorRigFraming>;
  /**
   * The revision that last changed what activation writes: the target,
   * angle, panels' places and size. The view's survey, width and compared
   * rigs, the minimum overlap and the locks move only `revision`, so
   * choosing a sky map asks for no activation. Set by the store; a draft
   * saved before it existed reads its revision.
   */
  layout_revision?: number;
};

export type DirectorGoal =
  | { "kind": "hours", value: number, }
  | { "kind": "frames", value: number, };

/**
 * Canonical NINA export: degrees, north=0/east=90, ordered endpoints 0 and
 * 360, linear segments and modulo-360 queries. Keep unequal endpoint values.
 */
export type DirectorHorizon =
  | { "mode": "fixed_minimum", }
  | { "mode": "custom", points: Array<HorizonPoint>, };

export type HorizonPoint = {
  azimuth_degrees: number;
  altitude_degrees: number;
};

/**
 * A rig turned off in the plan whose Target Scheduler project activation
 * set Inactive. Turning the rig on again sets the project Active; one the
 * operator made Inactive is not listed and stays as they left it.
 */
export type InactiveRig = {
  rig_id: string;
  catalog_id: string;
  project_guid: string;
};

/**
 * What a Sync client last did to one catalog: the newest notable entry.
 */
export type SyncLatestAction = {
  /**
   * Unix milliseconds.
   */
  at_ms: number;
  action: AuditAction;
  outcome: AuditOutcome;
  operation?: string;
  detail?: string;
  summary?: { [key in string]: number };
};

export type DirectorLayout = {
  /**
   * The least overlap two panels that sit side by side should share, as
   * a percentage of the panel side across their seam, 0 to 90.
   */
  min_overlap_percent: number;
  panels: Array<DirectorPanelPlacement>;
  /**
   * How the planner names a panel added from now on ([`pattern_name`]).
   * Without one a new panel has no name and is called by its id.
   */
  name_pattern?: string;
};

export type DirectorLimits = {
  minimum_altitude_degrees: number;
  maximum_altitude_degrees: number;
  meridian_exclusion: MeridianExclusion;
};

export type DirectorMeasuredGeometry = {
  /**
   * Where the frames were shot, the median over them.
   */
  center: DirectorSkyPosition;
  /**
   * The camera's up as shot, east of north at `center`.
   */
  position_angle_degrees: number;
  /**
   * The field the frames cover, width along the camera's right.
   */
  size: DirectorPanelSize;
  /**
   * Where the center and angle come from.
   */
  source: DirectorMeasuredSource;
  /**
   * Where the size comes from.
   */
  size_source: DirectorMeasuredSource;
  /**
   * How many frames the center and angle were read from.
   */
  frames: number;
};

export type DirectorMeasuredSource = "solved" | "header" | "plan";

export type DirectorMoonPolicy = {
  enabled: boolean;
  separation_degrees: number;
  /**
   * Days either side of full Moon at which the required separation halves.
   */
  width_days: number;
  relax_degrees_per_degree: number;
  relax_min_altitude_degrees: number;
  relax_max_altitude_degrees: number;
  /**
   * TS semantics: block at/above relax_max, not an implicit zero horizon.
   */
  moon_down: boolean;
};

/**
 * How a rig's frames through one filter respond to moonlight. Both numbers
 * are shares of the background noise of a frame taken overhead in a dark
 * sky, as a variance: what sets how long an exposure has to be.
 */
export type MoonlightResponse = {
  /**
   * What moonlight as bright as a dark sky overhead adds.
   */
  moonlight: number;
  /**
   * The part that is sky, and so grows toward the horizon. The rest is
   * the camera's.
   */
  sky: number;
};

export type DirectorNight = {
  /**
   * Local calendar date of the evening, `YYYY-MM-DD`.
   */
  date: string;
  noon_ms: number;
  dusk_ms: number | null;
  dawn_ms: number | null;
  dark_hours: number;
  /**
   * `dark_hours` inside the request's available windows.
   */
  available_dark_hours?: number;
  moon_illumination: number;
  moon_hours_up_in_dark: number;
  targets: Array<DirectorNightTarget>;
};

/**
 * A night's summary with the curves behind it, noon to noon.
 */
export type NightCurve = {
  night: DirectorNight;
  samples: Array<DirectorNightSample>;
};

export type DirectorObjective = {
  id: string;
  /**
   * Core bandpass identity, such as `h_alpha` or `red`.
   */
  bandpass_id: string;
  /**
   * `faint_detail`, `unsaturated_stars` or another short slug.
   */
  purpose: string;
  goal: DirectorGoal;
  priority: number;
};

export type Observation = {
  command: Command;
  issued_at_ms: number;
  completion: PreparationCompletion;
};

export type Operation =
  | { "operation": "unpark" }
  | { "operation": "center", rotate: boolean, }
  | { "operation": "before_target" }
  | { "operation": "dither" }
  | { "operation": "switch_filter", filter_id: string, }
  | { "operation": "set_readout_mode", mode: number, };

export type DirectorOperationReceipt = {
  event: Event;
  received_at_ms: number;
};

/**
 * Which record a rig's location or horizon came from.
 */
export type DirectorSiteOrigin = "rig" | "site" | "none";

export type Outcome =
  | { "outcome": "succeeded" }
  | { "outcome": "failed", reason: string, }
  | { "outcome": "uncertain", reason: string, };

export type ObservingOverrides = {
  weights?: { [key in PreferenceFactor]?: number };
  importance: number | null;
  minimum_dwell_ms: number | null;
  switch_margin: number | null;
};

export type DirectorPanelPlacement = {
  /**
   * Stable for the panel's life. A grid names its panels `r{row}c{column}`
   * and a panel added since gets `p{n}`; neither changes when it moves.
   */
  id: string;
  /**
   * Panel widths toward the camera's right from the framing's center.
   */
  x: number;
  /**
   * Panel heights toward the camera's up from the framing's center.
   */
  y: number;
  /**
   * Fixed in place: a save may not move it, or the framing's center,
   * angle or panel size under it, while it stays locked.
   */
  locked?: boolean;
  /**
   * Unlocked by hand although its target has frames, so the framing view
   * does not lock it again. Locking it clears this.
   */
  unlocked_by_hand?: boolean;
  /**
   * Where a locked panel's frames were really shot. When present the
   * panel is drawn, checked and activated as shot, not as planned.
   */
  measured?: DirectorMeasuredGeometry;
  /**
   * For a locked panel measured from its frames: activation sets its
   * target's angle to the angle the frames were shot at, so they are
   * graded against that angle. The target keeps its frames.
   */
  plan_at_shot_angle?: boolean;
  /**
   * The panel's own turn from the framing's angle on the plane, degrees,
   * counter-clockwise as the camera sees the sky (the way a larger
   * position angle turns), -180 to 180. Most panels keep 0.
   */
  angle_offset_degrees?: number;
  /**
   * The name a person gave the panel, or the layout's name pattern gave
   * it when it was added. It is shown in place of the id, and activation
   * writes it after the target's name. Without one the id is the name,
   * and activation leaves the name of a target that already exists.
   */
  name?: string;
};

export type DirectorPanelSize = {
  width_degrees: number;
  height_degrees: number;
};

/**
 * A body's geocentric J2000 place at one instant.
 */
export type DirectorSolarSystemMark = {
  name: string;
  kind: BodyKind;
  ra_degrees: number;
  dec_degrees: number;
  /**
   * Distance from Earth in astronomical units.
   */
  distance_au: number;
  /**
   * Elongation from the Sun in degrees; the Moon's phase follows from it.
   */
  elongation_degrees: number;
};

export type DirectorPlanDraft = {
  project_id: string;
  revision: number;
  objectives: Array<DirectorObjective>;
  contributions: Array<DirectorContribution>;
  updated_at_ms: number;
};

/**
 * The objective's band, purpose and priority as activated.
 */
export type PlanIntent = {
  bandpass_id: string;
  purpose: string;
  priority: number;
};

export type ObservingPolicy = {
  /**
   * Relative weights, not percentages. Zero disables a factor.
   */
  weights: { [key in PreferenceFactor]?: number };
  /**
   * User intent, independent of the legacy TS ordinal. Zero is not a veto.
   */
  importance: number;
  minimum_dwell_ms: number;
  /**
   * Challenger must improve the normalized score by more than this margin.
   */
  switch_margin: number;
};

export type PreparationCompletion = {
  preparation_id: string;
  ordinal: number;
  ended_at_ms: number;
  /**
   * Observed monotonic elapsed time, not a wall-clock subtraction.
   */
  elapsed_ms: number;
  outcome: Outcome;
};

export type PriorityLayer = {
  source: PreferenceSource;
  overrides: ObservingOverrides;
};

export type ProgramControl =
  | { "support": "unsupported", }
  | { "support": "range", minimum: number, maximum: number, }
  | { "support": "values", values: Array<number>, };

export type DirectorMapping = {
  catalog_id: string;
  source_project_guid: string;
  source_profile_id: string;
  project_id: string;
  rig_id: string;
};

export type Provenance = {
  weights: { [key in PreferenceFactor]?: PreferenceSource };
  importance: PreferenceSource;
  minimum_dwell_ms: PreferenceSource;
  switch_margin: PreferenceSource;
};

/**
 * When the plugin last saw each N.I.N.A. event this session.
 */
export type RecentEvents = {
  image_saved_ms?: number;
  dither_ms?: number;
  autofocus_ms?: number;
  meridian_flip_ms?: number;
};

/**
 * How a remote rig's planning rows reached the peer that holds its real
 * database. Apply writes one for each remote rig it commits, before it
 * pushes, so a push cut short still reads as not sent.
 */
export type DirectorActivationRemotePush = {
  rig_id: string;
  peer_id: string;
  /**
   * The peer's name when it was last pushed to.
   */
  peer_name: string;
  /**
   * True once the peer applied this activation's rows.
   */
  applied: boolean;
  /**
   * When the last push was tried; absent until one is.
   */
  attempted_at_ms?: number;
  /**
   * Why the last push failed.
   */
  error?: string;
  /**
   * A reviewed planning transfer to the catalog's saved TS connection.
   */
  ts_sync?: TsSyncDelivery;
};

/**
 * Why a rig cannot be removed yet.
 */
export type RemovalBlocker = "open_work";

/**
 * Construct only with resolve: retain both editable intent and effective sources.
 */
export type ResolvedPolicy = {
  schema_version: number;
  policy: ObservingPolicy;
  provenance: Provenance;
  global: ObservingPolicy;
  global_source: PreferenceSource;
  layers: Array<PriorityLayer>;
};

/**
 * The resolved limits and, for each, the scope that set it: `None` is
 * Target Scheduler's default, which activation writes only into a project
 * it creates, never over a value set by hand.
 */
export type ResolvedScheduling = {
  values: SchedulingValues;
  sources: { [key in string]: PreferenceSource };
};

/**
 * The resolved timings and, for each, the scope that set it: absent is
 * the default.
 */
export type ResolvedTiming = {
  values: TimingValues;
  sources: { [key in string]: PreferenceSource };
};

export type RigFilter = {
  name: string;
  /**
   * The bandpass the name resolves to.
   */
  bandpass: string;
};

/**
 * A rig's filters, as planning checks templates against them.
 */
export type DirectorRigFilters = {
  /**
   * A Director plugin reported the wheel. Otherwise the names were typed
   * in Rig setup for Target Scheduler.
   */
  reported: boolean;
  filters: Array<RigFilter>;
};

/**
 * One rig's own layout over the shared target.
 */
export type DirectorRigFraming = {
  rig_id: string;
  /**
   * This rig's own target center; None follows the shared center, which
   * is where every rig starts.
   */
  center?: DirectorSkyPosition | null;
  /**
   * This rig's camera angle; None follows the shared angle.
   */
  position_angle_degrees: number | null;
  /**
   * This rig's own panels, placed around its center.
   */
  layout: DirectorLayout;
  /**
   * A panel size set by hand; None means the rig's own field of view.
   */
  panel: DirectorPanelSize | null;
};

/**
 * Who picks a rig's work: Target Scheduler from the rig's database, or
 * Director through its N.I.N.A. plugin. Night plans schedule the rig with
 * it, and it decides whether the rig takes night overrides or Target
 * Scheduler settings. It grants the plugin nothing.
 */
export type DirectorRigMode = "target_scheduler" | "director";

export type DirectorRigProfile = {
  rig_id: string;
  /**
   * Compare-and-set revision; every accepted change increments it.
   */
  revision: number;
  optics: DirectorReported<DirectorOptics> | null;
  site: DirectorReported<DirectorSite> | null;
  /**
   * `None` means the flat minimum altitude from `limits`.
   */
  horizon: DirectorReported<DirectorHorizon> | null;
  sky_quality: DirectorReported<DirectorSkyQuality> | null;
  limits: DirectorReported<DirectorLimits>;
  /**
   * Only the plugin reports this; operators cannot type a camera's modes.
   */
  configuration: DirectorReported<DirectorPluginEquipment> | null;
  /**
   * Native filter labels keyed by the exact configuration filter IDs.
   * Labels help compile templates; they never replace dispatch identities.
   */
  filter_names?: { [key in string]: string };
  /**
   * What the camera uses for a template that leaves gain or offset to it.
   * `None` until a plugin that reports them is accepted.
   */
  camera_defaults?: DirectorCameraDefaults;
  /**
   * Filter names typed in Rig setup, for a rig whose filters no Director
   * plugin has reported. A reported configuration wins: see
   * [`RigProfile::known_filters`].
   */
  filters?: DirectorReported<Array<string>>;
  /**
   * The registered Sync peer that holds this rig's database when the rig
   * runs on another PSF Guard. Activation pushes the plan there. `None`
   * means the database on this server is the one the rig executes from.
   */
  peer_id?: string | null;
  /**
   * Who picks the rig's work, as set in Rig setup or by pairing a
   * Director plugin. `None` until set: PSF Guard then guesses from what
   * the rig has reported.
   */
  mode?: DirectorRigMode;
  updated_at_ms: number;
};

/**
 * What removing a rig deletes, for the person to review first.
 */
export type DirectorRigRemoval = {
  rig: DirectorIdentity;
  /**
   * The plans that lose this rig, by name.
   */
  plans: Array<string>;
  /**
   * The Director plugins that must pair again, by name.
   */
  plugins: Array<string>;
  blocker: RemovalBlocker | null;
  /**
   * The rig has collaboration records, which can hold reports not sent
   * yet. Its records stay, so only the database leaves PSF Guard.
   */
  collaboration: boolean;
};

/**
 * The location and horizon planning uses for one rig.
 */
export type DirectorRigSite = {
  /**
   * The planning site the rig names, if any.
   */
  site: DirectorIdentity | null;
  location: DirectorSite | null;
  location_from: DirectorSiteOrigin;
  horizon: DirectorHorizon;
  horizon_from: DirectorSiteOrigin;
};

export type DirectorRigStatus = {
  rig_id: string;
  session_id: string;
  reported_at_ms: number;
  payload: Record<string, unknown>;
  received_at_ms: number;
};

export type DirectorNightSample = {
  t_ms: number;
  sun_altitude_degrees: number;
  moon_altitude_degrees: number;
  targets: Array<TargetSample>;
};

/**
 * Target Scheduler's per-project scheduling limits, as Director plans them.
 * Each is a default set once at a scope (global, site, rig) or an override
 * for one project; `None` inherits. Activation writes the resolved values
 * into each rig's Target Scheduler project, so they also hold when Target
 * Scheduler runs a rig without Director.
 */
export type SchedulingOverrides = {
  /**
   * Shortest time worth starting the project for, in minutes.
   */
  minimum_time_minutes?: number | null;
  /**
   * Lowest altitude to image at, in degrees.
   */
  minimum_altitude_degrees?: number | null;
  /**
   * Highest altitude to image at, in degrees; 0 means no upper limit.
   */
  maximum_altitude_degrees?: number | null;
  /**
   * Use the profile's custom horizon as well; the higher of it and the
   * minimum altitude applies.
   */
  use_custom_horizon?: boolean | null;
  /**
   * Degrees added to the custom horizon.
   */
  horizon_offset_degrees?: number | null;
  /**
   * Image only within this many minutes either side of the meridian, as
   * Target Scheduler's meridian window does; 0 turns it off.
   */
  meridian_window_minutes?: number | null;
  /**
   * Director only: independently override either side of transit. None
   * inherits; zero disables that side without changing N.I.N.A. flip settings.
   */
  meridian_avoidance_before_minutes?: number | null;
  meridian_avoidance_after_minutes?: number | null;
  /**
   * Exposures before switching filter; 0 lets Target Scheduler decide.
   */
  filter_switch_frequency?: number | null;
  /**
   * Exposures between dithers; 0 dithers per the exposure template.
   */
  dither_every?: number | null;
  /**
   * Let Target Scheduler order exposures for the best conditions.
   */
  smart_exposure_order?: boolean | null;
  /**
   * When Target Scheduler's flats instructions take flats for the
   * project's lights, as its `flatsHandling` stores it: 0 off; 1, 2, 3, 5,
   * 7, 10 or 14, at most that many days after a night's lights; 100 once
   * the target is complete; 200 only through the Immediate Flats
   * instruction.
   */
  flats_handling?: number | null;
};

/**
 * Every scheduling limit with a value: an override, else a default from a
 * scope, else Target Scheduler's own default.
 */
export type SchedulingValues = {
  minimum_time_minutes: number;
  minimum_altitude_degrees: number;
  maximum_altitude_degrees: number;
  use_custom_horizon: boolean;
  horizon_offset_degrees: number;
  meridian_window_minutes: number;
  meridian_avoidance_before_minutes?: number;
  meridian_avoidance_after_minutes?: number;
  filter_switch_frequency: number;
  dither_every: number;
  smart_exposure_order: boolean;
  flats_handling: number;
};

export type PreferenceScope = "global" | "site" | "rig" | "project";

/**
 * The running instruction the plugin judged most specific.
 */
export type SyncSequenceActivity = {
  /**
   * `exposing`, `autofocus`, `time_wait`, … Kinds this server does not
   * know are kept; the page shows them as another instruction.
   */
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
};

/**
 * The newest report for one database.
 */
export type SyncSequenceStatus = {
  session_id: string;
  reported_at_ms: number;
  received_at_ms: number;
  fresh_for_ms: number;
  running: boolean;
  operation?: string;
  activity?: SyncSequenceActivity;
  recent: RecentEvents;
};

/**
 * A site's latest forecast.
 */
export type SiteForecast = {
  site_id: string;
  provider: ForecastProvider;
  /**
   * When these hours arrived.
   */
  fetched_at_ms: number;
  /**
   * When the provider last confirmed them, by answering "not modified";
   * `None` until it has.
   */
  checked_at_ms?: number | null;
  /**
   * After this the forecast counts as no information.
   */
  expires_at_ms: number;
  /**
   * No new request before this: the provider's `Expires`.
   */
  refresh_after_ms?: number | null;
  /**
   * The provider's `Last-Modified`, sent back as `If-Modified-Since`.
   */
  last_modified?: string | null;
  /**
   * In time order, apart.
   */
  hours: Array<ForecastHour>;
};

export type DirectorSiteProfile = {
  site_id: string;
  /**
   * Compare-and-set revision; every accepted change increments it.
   */
  revision: number;
  location: DirectorReported<DirectorSite> | null;
  /**
   * `None` means each rig's flat minimum altitude.
   */
  horizon: DirectorReported<DirectorHorizon> | null;
  /**
   * Where the site takes a cloud forecast from; `None` takes none, and
   * sends nothing about the site anywhere.
   */
  forecast?: ForecastSettings | null;
  /**
   * The site's IANA time zone, such as `America/Los_Angeles`, in which
   * marks and overrides are entered and shown. `None` uses the browser's.
   * Nights stay keyed by local mean time at the site's longitude.
   */
  time_zone?: string;
  updated_at_ms: number;
};

/**
 * Sky darkness at the rig, used only to pick default exposure lengths.
 */
export type DirectorSkyQuality = {
  bortle_class: number;
  sqm_mag_per_arcsec2: number | null;
};

/**
 * Where a value came from, so the UI can say "from FITS headers" or
 * "reported by N.I.N.A." instead of presenting a guess as a fact.
 */
export type DirectorSource =
  | { "kind": "manual", }
  | { "kind": "frame_headers", file_name: string, }
  | { "kind": "plugin", };

/**
 * What the Live page shows about the Sync plugin on one rig.
 */
export type SyncLive = {
  /**
   * The newest authenticated Sync call from any paired client.
   */
  last_contact_ms: number | null;
  /**
   * The version that client reported.
   */
  plugin_version: string | null;
  /**
   * The newest action that was more than contact.
   */
  latest_action: SyncLatestAction | null;
  /**
   * Kinds of action whose newest attempt was refused or failed, newest
   * first, so a later upload never hides a refused merge.
   */
  problems: Array<SyncLatestAction>;
  /**
   * The newest sequence report; stale ones are history.
   */
  sequence: SyncSequenceStatus | null;
  sequence_stale: boolean;
};

export type DirectorNightTarget = {
  id: string;
  /**
   * Dark hours with the target above the horizon curve, inside limits and
   * the meridian window, and outside the rig's meridian pause.
   */
  hours_up: number;
  /**
   * The same, while the Moon is below the horizon.
   */
  hours_up_moon_down: number;
  /**
   * `hours_up` inside the request's available windows.
   */
  hours_up_available?: number;
  /**
   * `hours_up_available` while at least one of the target's Moon rules
   * allows imaging; the same as `hours_up_available` without rules.
   */
  hours_up_moon_allowed?: number;
  /**
   * Dark hours the target was up but the meridian pause forbade.
   */
  hours_lost_to_meridian: number;
  /**
   * The upper transit within this noon-to-noon night, when it happens.
   */
  transit_ms: number | null;
  max_altitude_degrees: number;
  min_moon_separation_degrees: number;
};

/**
 * One instant of one night, for drawing.
 */
export type TargetSample = {
  altitude_degrees: number;
  azimuth_degrees: number;
  /**
   * The custom horizon at this azimuth plus the project's horizon
   * offset, when the rig has one.
   */
  horizon_altitude_degrees: number | null;
  /**
   * Inside the limits, above the horizon and inside the meridian window
   * at this instant.
   */
  allowed: boolean;
  /**
   * Inside the rig's meridian pause at this instant.
   */
  meridian_blocked: boolean;
};

/**
 * The Target Scheduler template a contribution binds to, copied so the plan
 * still reads the same if the rig database edits or drops the template.
 */
export type DirectorTemplateChoice = {
  template_guid: string | null;
  template_id: number | null;
  name: string;
  filter_name: string;
  gain: number | null;
  offset: number | null;
  bin: number | null;
  readout_mode: number | null;
  moon?: DirectorMoonPolicy;
  /**
   * The template's dither interval: exposures of its filter between
   * dithers, 0 for never. Absent leaves it to the rig's template, or for a
   * template activation writes, to the project or Director Session.
   */
  dither_every?: number | null;
  /**
   * Skip the template's exposures while moonlight makes them cost more
   * than this many times the moonless exposure. Director applies it;
   * Target Scheduler has no such setting. Absent sets no limit.
   */
  moonlight_limit?: number | null;
};

/**
 * How long a rig's steps take, for night forecasts: set once at a scope
 * (global, site or rig); `None` inherits. Forecasts add each at its own
 * frequency. They never reach the rig: the plugin measures its own.
 */
export type TimingOverrides = {
  /**
   * Download and save after each exposure, in seconds.
   */
  download_seconds?: number | null;
  /**
   * One dither, settling included, in seconds.
   */
  dither_seconds?: number | null;
  /**
   * Slew, centering and rotation on a target change, in seconds.
   */
  target_change_seconds?: number | null;
  /**
   * One filter change, focus offset included, in seconds.
   */
  filter_change_seconds?: number | null;
  /**
   * One autofocus run, in seconds.
   */
  autofocus_seconds?: number | null;
  /**
   * Minutes between autofocus runs; 0 leaves autofocus out.
   */
  autofocus_every_minutes?: number | null;
};

/**
 * Every timing with a value: from a scope, else the default.
 */
export type TimingValues = {
  download_seconds: number;
  dither_seconds: number;
  target_change_seconds: number;
  filter_change_seconds: number;
  autofocus_seconds: number;
  autofocus_every_minutes: number;
};

export type TsSyncDelivery = {
  source_path: string;
  /**
   * Absent when TS could not be previewed. A new activation must review it.
   */
  preview_id: string | null;
};

export type DirectorOptics = {
  /**
   * Unbinned sensor size in pixels.
   */
  sensor_width_px: number;
  sensor_height_px: number;
  /**
   * Unbinned pixel pitch in micrometres.
   */
  pixel_size_um: number;
  /**
   * Effective focal length, after any reducer or extender.
   */
  focal_length_mm: number;
  /**
   * Clear aperture. Optional because some header sets never state it.
   */
  aperture_mm: number | null;
  rotation: DirectorRotation;
};

export type PreferenceSource = {
  scope: PreferenceScope;
  id: string;
  revision: number;
};

export type DirectorFramingRequest = {
  center: DirectorSkyPosition;
  /**
   * Camera up direction, east of north, shared by every panel.
   */
  position_angle_degrees: number;
  panel: DirectorPanelSize;
  /**
   * Every panel, each placed on its own.
   */
  layout: DirectorLayout;
  /**
   * Extra footprints to place at the center, such as other rigs' fields.
   */
  overlays: Array<DirectorFramingOverlay>;
  view?: DirectorFramingView | null;
};

export type DirectorFramingPreview = {
  schema_version: number;
  panels: Array<DirectorFramingPanel>;
  overlays: Array<DirectorFootprint>;
  /**
   * Extent of the whole mosaic along the camera axes.
   */
  extent: DirectorPanelSize;
  /**
   * Where the view center sits, for the browser's crosshair.
   */
  view_center_offset?: [number, number] | null;
  /**
   * Where the panels fall short of the minimum overlap rule.
   */
  issues?: Array<DirectorLayoutIssue>;
};

export type DirectorIdentityPage = {
  items: Array<DirectorIdentity>;
  next_after: string | null;
};

/**
 * What an attach did.
 */
export type DirectorAttached = {
  into: DirectorIdentity;
  /**
   * The plan that was absorbed, as it was.
   */
  absorbed: DirectorIdentity;
  moved_links: number;
  /**
   * Whether the absorbed plan's framing draft became this plan's, because
   * this plan had none.
   */
  framing_taken: boolean;
  /**
   * The same for the plan draft.
   */
  plan_taken: boolean;
};

export type DirectorEquipmentReport = {
  report_id: string;
  client_id: string;
  catalog_id: string;
  rig_id: string;
  profile_id: string;
  observed_at_ms: number;
  received_at_ms: number;
  configuration: DirectorPluginEquipment;
  filter_names: { [key in string]: string };
  /**
   * Absent from a plugin too old to report them.
   */
  camera_defaults?: DirectorCameraDefaults;
  accepted_revision: number | null;
  accepted_from_revision: number | null;
};

export type DirectorFootprint = {
  id: string;
  center: DirectorSkyPosition;
  /**
   * Corners in sky coordinates, counter-clockwise from the top left.
   */
  corners: [DirectorSkyPosition, DirectorSkyPosition, DirectorSkyPosition, DirectorSkyPosition];
  /**
   * The same corners as offsets from the view center, already turned so
   * the view's up is `+eta`. Absent without a view.
   */
  view_corners: [[number, number], [number, number], [number, number], [number, number]] | null;
};

export type DirectorFramingOverlay = {
  id: string;
  size: DirectorPanelSize;
  position_angle_degrees: number;
};

export type DirectorFramingPanel = {
  /**
   * The row and column the panel falls in, counted from the top and the
   * camera's left: a grid's own cell, or for a free layout the sparse
   * grid its panels fall on. For ordering and labels only.
   */
  row: number;
  column: number;
  locked?: boolean;
  /**
   * Unlocked by hand although its target has frames.
   */
  unlocked_by_hand?: boolean;
  /**
   * The camera angle to shoot it at, east of north at its own center:
   * the framing's angle plus the panel's own turn, turned by north's
   * lean there ([`camera_angle_at`]), or as shot for a measured panel.
   */
  position_angle_degrees: number;
  /**
   * The panel's own turn from the framing's angle on the plane.
   */
  angle_offset_degrees?: number;
  /**
   * Where its frames were shot, for a locked panel measured from them.
   */
  measured?: DirectorMeasuredGeometry;
  /**
   * Activation sets the target's angle to the angle its frames were shot
   * at ([`PanelPlacement::plan_at_shot_angle`]).
   */
  plan_at_shot_angle?: boolean;
  /**
   * The name a person gave the panel; without one its id is its name.
   */
  name?: string;
  id: string;
  center: DirectorSkyPosition;
  /**
   * Corners in sky coordinates, counter-clockwise from the top left.
   */
  corners: [DirectorSkyPosition, DirectorSkyPosition, DirectorSkyPosition, DirectorSkyPosition];
  /**
   * The same corners as offsets from the view center, already turned so
   * the view's up is `+eta`. Absent without a view.
   */
  view_corners: [[number, number], [number, number], [number, number], [number, number]] | null;
};

/**
 * The image the browser draws over: a tangent plane at `center`, turned so
 * that `rotation_degrees` east of north points up.
 */
export type DirectorFramingView = {
  center: DirectorSkyPosition;
  rotation_degrees: number;
};

export type DirectorMosaic = {
  rows: number;
  columns: number;
  /**
   * Overlap between neighbouring panels as a share of the panel, 0 to 90.
   */
  overlap_percent: number;
};

/**
 * Something about a layout a person should look at. None of these refuse a
 * save: a gap may be filled later, and a lone panel may be meant.
 */
export type DirectorLayoutIssue = {
  kind: DirectorLayoutIssueKind;
  /**
   * The panels involved, by id.
   */
  panels: Array<string>;
  /**
   * The overlap (`thin_overlap`) or the gap (`gap`) as a percentage of
   * the panel side across the seam.
   */
  percent?: number | null;
};

export type DirectorLayoutIssueKind = "thin_overlap" | "gap" | "isolated" | "disconnected";

export type DirectorWorkPolicy = {
  rig_id: string;
  catalog_id: string;
  client_id: string;
  profile_id: string;
  profile_revision: number;
  configuration_id: string;
  /**
   * Empty allows every plan activated on the rig, now or later: activation
   * is the reviewed step that puts a plan on a rig. A list limits work to
   * those plans, and a grant carries every activated plan, so a plan
   * activated outside the list stops work until the list changes.
   */
  project_ids: Array<string>;
  enabled: boolean;
  revision: number;
};

export type DirectorActivationApply = {
  preview_digest: string;
  collaboration?: Array<CollaborationVisit>;
};

export type DirectorLastActivation = {
  activation: DirectorActivation | null;
};

export type DirectorActivationPushReport = {
  project: DirectorIdentity;
  activation_revision: number;
  rigs: Array<PushedRig>;
  warnings: Array<string>;
};

export type DirectorActivationReport = {
  project: DirectorIdentity;
  framing_revision: number;
  plan_revision: number;
  panels: number;
  rigs: Array<DirectorActivationRig>;
  warnings: Array<string>;
  preview_digest: string;
  applied: boolean;
  activation_revision: number | null;
};

export type DirectorActivationChange = {
  kind: 'project' | 'target' | 'template' | 'plan';
  action: 'create' | 'update' | 'unchanged' | 'adopt' | 'disable' | 'keep' | 'merge';
  name: string;
  detail: string;
};

/**
 * A rig whose real database lives on another PSF Guard: the local copy is
 * written like any other, then its planning rows travel by Sync.
 */
export type DirectorActivationPush = {
  peer_id: string;
  peer_name: string;
  /**
   * True once the peer applied the planning rows.
   */
  applied: boolean;
  summary: { [key in string]: number };
  error: string | null;
  ts_file?: Preview;
};

export type PushedRig = {
  rig: DirectorIdentity;
  catalog_name: string;
  push: DirectorActivationPush;
};

export type DirectorActivationRig = {
  rig: DirectorIdentity;
  catalog_slug: string | null;
  catalog_name: string;
  profile_id: string | null;
  changes: Array<DirectorActivationChange>;
  /**
   * What Target Scheduler shoots in this rig's project afterwards.
   */
  shoots: Array<DirectorActivationShot>;
  warnings: Array<string>;
  applied: boolean;
  /**
   * Set when the rig's profile names a Sync peer; filled in after Apply.
   */
  push: DirectorActivationPush | null;
};

/**
 * An exposure plan Target Scheduler shoots after the activation, as the
 * preview and the result list it.
 */
export type DirectorActivationShot = {
  /**
   * Its row in Target Scheduler.
   */
  plan: number;
  target: string;
  template: string;
  filter: string;
  gain: number | null;
  offset: number | null;
  exposure_seconds: number;
  desired: number;
  acquired: number;
  /**
   * The objectives it serves; more than one when their frames are summed.
   */
  objectives: Array<string>;
  /**
   * It was off in Target Scheduler and comes back on.
   */
  turned_on: boolean;
};

export type DirectorAdoptionPlan = {
  catalog_id: string;
  mappings: Array<DirectorMapping>;
};

export type DirectorAdoptionApply = {
  plan: DirectorAdoptionPlan;
  preview_digest: string;
};

export type DirectorMappingPage = {
  catalog_identity: DirectorCatalogIdentity | null;
  rig: DirectorIdentity | null;
  items: Array<DirectorMapping>;
  next_after: string | null;
};

export type DirectorAdoptionReport = {
  catalog_identity: DirectorCatalogIdentity;
  preview_digest: string;
  mappings: Array<ReviewedMapping>;
  applied: boolean;
};

export type ReviewedMapping = {
  mapping: DirectorMapping;
  source_name: string;
  project: DirectorIdentity;
  rig: DirectorIdentity;
};

export type DirectorDiscovery = {
  catalog_slug: string;
  catalog_name: string;
  catalog_identity: DirectorCatalogIdentity | null;
  snapshot_digest: string;
  evidence: Evidence;
};

export type Evidence = {
  has_project_guid: boolean;
  has_profile_id: boolean;
  projects: Array<DirectorDiscoveredProject>;
  profiles: Array<Profile>;
};

export type Issue = "missing_project_guid" | "invalid_project_guid" | "duplicate_project_guid" | "missing_profile_id" | "invalid_profile_id" | "invalid_project_name";

export type Profile = {
  source_profile_id: string;
  project_count: number;
};

export type DirectorDiscoveredProject = {
  source_row_id: number;
  source_project_guid: string | null;
  source_profile_id: string | null;
  name: string | null;
  issues: Array<Issue>;
};

export type DirectorRigPlan = {
  catalog_id: string;
};

export type DirectorRigApply = {
  plan: DirectorRigPlan;
  preview_digest: string;
};

export type DirectorRigReport = {
  binding: CatalogRig;
  preview_digest: string;
  applied: boolean;
};

export type DirectorRigStatusView = {
  weather: RigWeather;
  rig: DirectorIdentity;
  catalog_slug: string | null;
  catalog_name: string | null;
  /**
   * The newest coalesced report, or `None` before the first.
   */
  status: DirectorRigStatus | null;
  status_age_ms: number | null;
  /**
   * The report exceeded its freshness lease; show it as history, not now.
   */
  status_stale: boolean;
  /**
   * The last acknowledged cursor per ledger this rig has checked in with.
   */
  checkins: Array<FeedCursor>;
  contacts: Contacts;
  connectivity: DirectorConnectivity;
  /**
   * Activated plans this rig is part of.
   */
  assignments: Array<AssignmentView>;
  /**
   * Saved captures the rig has reported that grading has not yet turned
   * into accepted frames.
   */
  pending_receipts: number;
  /**
   * Historical receipts, never a substitute for the coalesced live report.
   */
  recent_operations: Array<DirectorOperationReceipt>;
  /**
   * The Sync plugin on this rig's database: its last contact and action,
   * and what N.I.N.A.'s sequence is doing. `None` without Sync.
   */
  sync: SyncLive | null;
  /**
   * Projects in the rig's database that Target Scheduler has Active,
   * including those a Director activation wrote. `None` when the
   * database could not be read.
   */
  active_projects: number | null;
  /**
   * When the rig's plugins last pulled planning, grades or the program,
   * and the problems that keep the server's changes from the rig.
   */
  reach: DirectorRigReach;
  /**
   * `director` or `sync`: the plugin whose report says what the rig is
   * doing now; `None` before either reports.
   */
  report: string | null;
  /**
   * A fresh report from either plugin says the rig is exposing.
   */
  exposing: boolean;
  /**
   * A fresh report from either plugin says a session or sequence is
   * running, including one that waits.
   */
  running: boolean;
};

/**
 * What each rig is doing now, for the header's Rigs tab, the Sky and Night
 * details. Answered from memory: the planning store is read again only
 * after it changes, and a rig database is opened only to read catalog
 * identities again (see [`super::live_rigs`]).
 */
export type DirectorRigSummary = {
  rig: DirectorIdentity;
  catalog_slug: string | null;
  catalog_name: string | null;
  status: DirectorRigStatus | null;
  status_age_ms: number | null;
  status_stale: boolean;
  connectivity: DirectorConnectivity;
  sync: SyncLive | null;
  /**
   * `director` or `sync`: the plugin whose report says what the rig is
   * doing now; `None` before either reports.
   */
  report: string | null;
  /**
   * A fresh report from either plugin says the rig is exposing.
   */
  exposing: boolean;
  /**
   * A fresh report from either plugin says a session or sequence is
   * running, including one that waits.
   */
  running: boolean;
};

export type AssignmentView = {
  project: DirectorIdentity;
  activation_revision: number;
  applied_at_ms: number;
};

/**
 * Derived from server receipt times only. `never` means no call yet;
 * `offline` means nothing for half an hour. A rig is never shown as doing
 * anything on the strength of an old report.
 */
export type DirectorConnectivity = {
  state: 'online' | 'stale' | 'offline' | 'never';
  last_contact_ms: number | null;
  age_ms: number | null;
};

export type DirectorContact = {
  at_ms: number;
  detail: string | null;
};

export type Contacts = {
  program_pull: DirectorContact | null;
  check_in: DirectorContact | null;
  status: DirectorContact | null;
};

export type DirectorDarkHours = {
  rigs: Array<DirectorRigDarkHours>;
};

/**
 * A rig without a location, or with no measured filter, has no objectives
 * here.
 */
export type DirectorRigDarkHours = {
  rig_id: string;
  objectives: Array<DirectorObjectiveDarkHours>;
};

export type DirectorObjectiveDarkHours = {
  objective_id: string;
  /**
   * The accepted frames' exposure, without the frames left out.
   */
  accepted_hours: number;
  /**
   * The moonless hours that would match them.
   */
  dark_equivalent_hours: number;
  /**
   * Accepted frames left out: their sky is outside the model, or their
   * filter has no measurement.
   */
  frames_left_out: number;
};

export type DirectorFeasibilityRequest = {
  nights?: number | null;
  /**
   * The center to evaluate; defaults to the saved framing's center. A
   * rig framed on a center of its own is timed there instead.
   */
  center?: DirectorSkyPosition | null;
  /**
   * Centers of rigs framed on a center of their own, as the framing view
   * has them now, saved or not; a rig not named here uses its saved one.
   */
  rig_centers?: { [key in string]: DirectorSkyPosition };
  target_name?: string | null;
  panel_center?: DirectorSkyPosition | null;
  rig_panel_centers?: { [key in string]: DirectorSkyPosition };
  start_ms?: number | null;
};

export type DirectorFeasibility = {
  center: DirectorSkyPosition;
  target_name: string;
  nights: number;
  rigs: Array<DirectorRigFeasibility>;
  warnings: Array<string>;
};

/**
 * The limits a rig's nights were timed with: the rig profile's and the
 * plan's resolved scheduling limits, the tighter of each.
 */
export type AppliedLimits = {
  minimum_altitude_degrees: number;
  maximum_altitude_degrees: number;
  /**
   * The rig's pause around the meridian.
   */
  meridian_exclusion: MeridianExclusion;
  /**
   * Degrees the plan adds to the custom horizon.
   */
  horizon_offset_degrees: number;
  /**
   * Minutes either side of the meridian the plan images in; 0 is off.
   */
  meridian_window_minutes: number;
};

export type DirectorRigFeasibility = {
  rig: DirectorIdentity;
  catalog_name: string;
  site: DirectorSite;
  /**
   * Where this rig was timed: its own framing's center, else the shared one.
   */
  center: DirectorSkyPosition;
  /**
   * Whether the nights follow a custom horizon: the plan turns it on and
   * the rig or its site has one.
   */
  custom_horizon: boolean;
  limits: AppliedLimits;
  nights: Array<DirectorNight>;
  /**
   * Each night's availability: the marks for the rig and its site, and
   * the site's forecast. Alongside `nights`, one for one.
   */
  availability: Array<NightAvailabilityView>;
  /**
   * The first night in full, for the altitude chart.
   */
  curve: NightCurve;
  /**
   * Hours this rig still owes the plan: its enabled contributions' goals
   * less the frames already accepted.
   */
  hours_needed: number | null;
  /**
   * How many nights until it is done, counting each night's available
   * hours with the target up, and nights past these as clear. The rig's
   * other plans are not counted; `/projection` counts them.
   */
  nights_to_complete: number | null;
  /**
   * Whether the plan has this rig ticked; unticked rigs still show.
   */
  in_plan: boolean;
};

export type DirectorFramingDraftView = {
  project: DirectorIdentity;
  draft: DirectorFramingDraft | null;
};

export type DirectorRigProfileSummary = {
  rig: DirectorIdentity;
  catalog_slug: string;
  catalog_name: string;
  profile: DirectorRigProfile | null;
  field_of_view: DirectorFieldOfView | null;
  /**
   * Starting exposure lengths for this rig's optics and sky, per band kind.
   */
  default_exposure_seconds: DefaultExposures;
  /**
   * The location and horizon planning uses: the rig's own, else its site's.
   */
  site: DirectorRigSite;
  /**
   * The rig's filters: its Director plugin's wheel, else the list typed
   * in Rig setup. `None` when neither is known.
   */
  filter_list: DirectorRigFilters | null;
};

export type DefaultExposures = {
  broadband: number;
  narrowband: number;
};

export type DirectorMoonlightRequest = {
  /**
   * The sky the rig points at.
   */
  position: DirectorSkyPosition;
  /**
   * The night under way at this instant; now when absent.
   */
  start_ms?: number | null;
};

/**
 * Predicted from the Moon's place and the rig's own frames. It never says
 * anything about a frame, and never rejects one.
 */
export type DirectorMoonlight = {
  rig: DirectorIdentity;
  start_ms: number;
  step_ms: number;
  /**
   * The rig's narrowband filters, by name.
   */
  filters: Array<DirectorMoonlightTonight>;
};

/**
 * Where a filter's response comes from.
 */
export type DirectorMoonlightBasis =
  | { "kind": "measured" }
  | { "kind": "estimated", from: string, };

/**
 * What moonlight costs one filter of a rig.
 */
export type DirectorFilterMoonlight = {
  filter_name: string;
  exposure_seconds: number;
  /**
   * Scanned frames the measurement used, and how many were moonlit.
   */
  frames: number;
  moonlit_frames: number;
  /**
   * `None` until there are enough frames to tell.
   */
  response: MoonlightResponse | null;
  basis: DirectorMoonlightBasis | null;
};

export type DirectorMoonlightTonight = {
  /**
   * At each step from `start_ms`, how many times longer to expose than
   * with the Moon down. `None` while it is light, and where the model
   * does not reach: low targets, and close to the Moon.
   */
  penalties: Array<number | null>;
  filter_name: string;
  exposure_seconds: number;
  /**
   * Scanned frames the measurement used, and how many were moonlit.
   */
  frames: number;
  moonlit_frames: number;
  /**
   * `None` until there are enough frames to tell.
   */
  response: MoonlightResponse | null;
  basis: DirectorMoonlightBasis | null;
};

export type DirectorMosaicPreview = {
  project: DirectorIdentity;
  /**
   * `None` until the project has been activated; panels then come from
   * the linked Target Scheduler projects alone.
   */
  activation_revision: number | null;
  framing_revision: number | null;
  /**
   * The saved framing moved on since the activation. Solved stacks still
   * sit where their solves put them; the plan's panels may have moved.
   */
  framing_stale: boolean;
  panels: Array<DirectorMosaicPanel>;
  /**
   * The stacks fused from those of the plan's rigs.
   */
  fused: Array<DirectorFusedStacks>;
  /**
   * Each framing panel with frames, where they were shot. A panel more
   * than one rig shot is measured from the rig with the best evidence.
   */
  measured: Array<DirectorMeasuredPanel>;
  warnings: Array<string>;
};

/**
 * Where a framing panel's frames were shot, for the framing to draw it
 * as shot ([`super::measured`]).
 */
export type DirectorMeasuredPanel = {
  /**
   * The rig framed on its own the panel belongs to; `None` for the
   * shared framing.
   */
  framing_rig_id: string | null;
  panel_id: string;
  geometry: DirectorMeasuredGeometry;
  /**
   * The angle the panel's target is planned at in the rig database:
   * the angle Sequence grades its frames against. `None` when the
   * database records none.
   */
  target_angle_degrees: number | null;
};

export type PanelProgress = {
  desired: number;
  acquired: number;
  accepted: number;
};

export type DirectorMosaicPanel = {
  panel_id: string;
  rig: DirectorIdentity;
  catalog_slug: string | null;
  catalog_name: string;
  /**
   * The target's GUID; a row made by hand in an old schema may have none.
   */
  target_guid: string | null;
  /**
   * The target's row and name in the rig database, when it still exists.
   */
  target_id: number | null;
  target_name: string | null;
  /**
   * Frames the panel's exposure plans ask for, have, and have accepted.
   */
  progress: PanelProgress | null;
  /**
   * `ready`: a stack preview placed by its plate solve. `unsolved`: a stack
   * exists but no solve reaches its grid, so it cannot be placed.
   * `no_stack`, `missing_target`, `missing_catalog`: nothing to draw yet.
   */
  status: 'ready' | 'unsolved' | 'no_stack' | 'missing_target' | 'missing_catalog';
  /**
   * The stack drawn by default: the first of `stacks`.
   */
  preview: SkyPreview | null;
  /**
   * Every finished stack of the panel's target, best first.
   */
  stacks: Array<SkyPreview>;
};

/**
 * Stacks fused from those of several rigs, as the sky views draw them.
 */
export type DirectorFusedStacks = {
  /**
   * The fused project they belong to.
   */
  fused_project: string;
  /**
   * The fused project's name, with its target's when that has another.
   */
  name: string;
  /**
   * One for each color composition and each filter, best first.
   */
  stacks: Array<SkyPreview>;
};

export type DirectorPlanView = {
  project: DirectorIdentity;
  plan: DirectorPlanDraft | null;
};

export type DirectorTemplateList = {
  catalog_slug: string;
  catalog_name: string;
  rig: DirectorIdentity | null;
  templates: Array<DirectorTemplate>;
  /**
   * Templates left out because Director cannot plan with them, named.
   */
  warnings: Array<string>;
  /**
   * Templates of the database's other N.I.N.A. profiles, left out: the
   * rig shoots with its own profile's.
   */
  other_profile_templates: number;
};

export type DirectorTemplate = {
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
  moon: DirectorMoonPolicy;
  /**
   * Exposures of this filter between dithers; 0 never dithers. Absent
   * uses the project's interval, or the Director Session's.
   */
  dither_every?: number;
  bandpass: DirectorBandpass;
};

export type DirectorPlanProgress = {
  rigs: Array<DirectorRigProgress>;
};

export type DirectorFrameCounts = {
  desired: number;
  acquired: number;
  accepted: number;
  /**
   * Graded rejected; acquired minus accepted minus rejected is pending.
   */
  rejected: number;
};

export type DirectorObjectiveProgress = {
  objective_id: string;
  frames: DirectorFrameCounts;
  /**
   * How many exposure plans count toward it; 0 until one is written.
   */
  exposure_plans: number;
  /**
   * Objectives that share an exposure plan with it: the plan sums their
   * frames, and its counts show under each.
   */
  shared_with: Array<string>;
};

export type ProjectState = {
  name: string;
  /**
   * Target Scheduler's state: 0 draft, 1 active, 2 inactive, 3 closed.
   */
  state: number;
};

export type DirectorRigProgress = {
  rig_id: string;
  /**
   * The rig's Target Scheduler project for this plan, once it has one.
   */
  project: ProjectState | null;
  objectives: Array<DirectorObjectiveProgress>;
  /**
   * Exposure plans in the project that no objective of this rig claims.
   */
  other: DirectorFrameCounts;
  total: DirectorFrameCounts;
  /**
   * Why the rig's progress could not be read.
   */
  note: string | null;
};

export type DirectorPlanDeletionRequest = {
  /**
   * Each project's digest from the preview, by its GUID.
   */
  digests?: { [key in string]: string };
};

export type DirectorPlanDeletionOutcome =
  | { "state": "deleted", name: string,
    /**
     * Databases whose project was deleted.
     */
    databases: Array<string>,
    /**
     * What telling the coordinator did, for a plan from a
     * collaboration.
     */
    coordinator: DirectorCoordinatorOutcome | null, }
  | { "state": "changed", preview: DirectorPlanDeletion, deleted: Array<string>, }
  | { "state": "stopped", error: string, deleted: Array<string>, };

export type DirectorPlanDeletion = {
  name: string;
  databases: Array<LinkedDatabase>;
  /**
   * The collaboration the plan came from, which deleting leaves.
   */
  collaboration: DirectorPlanCollaboration | null;
  /**
   * Why the plan cannot be deleted, or `None` when it can.
   */
  refusal: string | null;
};

/**
 * One database the plan links, and its project there.
 */
export type LinkedDatabase = {
  /**
   * The project's GUID, which the delete keys its digest by.
   */
  source_project_guid: string;
  catalog_slug: string | null;
  catalog_name: string | null;
  /**
   * The Target Scheduler database this catalog copies from, which keeps
   * the project.
   */
  synced_from: string | null;
  /**
   * The project in that database; `None` when its row is gone.
   */
  project: LinkedProject | null;
  /**
   * Why the database could not be read, when it could not.
   */
  problem: string | null;
};

export type LinkedProject = {
  id: number;
  name: string;
  /**
   * Target Scheduler's state: 0 draft, 1 active, 2 inactive, 3 closed.
   */
  state: number | null;
  targets: number;
  exposure_plans: number;
  frames: number;
  digest: string;
};

export type DirectorPlanList = {
  rows: Array<DirectorPlanRow>;
  /**
   * Databases and records the list could not read or take in, and why.
   */
  warnings: Array<string>;
};

/**
 * Why the rig databases lack a plan: it was never activated, its saved
 * plan or framing is newer than the last activation, it shoots rigs that
 * activation left out, a rig's Target Scheduler rows changed since
 * activation wrote them, or a remote site has not received the last
 * activation. Read from the records and one fingerprint query per
 * database; the activation check, run in the workspace, also finds what a
 * newer build would write differently.
 */
export type DirectorActivationDue = {
  never: boolean;
  /**
   * `plan` and `framing`: the saved parts newer than the last activation.
   */
  parts: Array<'plan' | 'framing'>;
  /**
   * Rigs the saved plan shoots that the last activation left out.
   */
  left_out: Array<DirectorIdentity>;
  /**
   * Rigs whose planning rows differ from what the last activation wrote.
   */
  differs: Array<DirectorIdentity>;
  /**
   * Sites, by name, that have not applied the last activation's push.
   */
  unsent: Array<string>;
};

export type ActivationSummary = {
  revision: number;
  applied_at_ms: number;
  rigs: number;
};

/**
 * Enough of the framing for the plan list to draw a thumbnail: the
 * survey view at the center, with the panel rectangles over it.
 */
export type DirectorFramingSummary = {
  /**
   * `draft`: a framing saved in Director. `catalog`: no draft yet, so the
   * first linked database's target stands in, with the rig's field as
   * the panel when its optics are known.
   */
  source: 'draft' | 'catalog';
  revision: number;
  target_name: string;
  panels: number;
  panel_rig_id: string | null;
  center: DirectorSkyPosition;
  position_angle_degrees: number;
  panel: DirectorPanelSize | null;
  /**
   * Every panel, placed around `center`.
   */
  layout: DirectorLayout;
  survey_id: string;
  /**
   * The whole mosaic along the camera axes, once a panel size is known.
   */
  extent: DirectorPanelSize | null;
};

export type DirectorPlanLink = {
  catalog_slug: string;
  catalog_name: string;
  rig: DirectorIdentity;
  source_project_guid: string;
  /**
   * The row and name in that database, when the project still exists there.
   */
  source_row_id: number | null;
  source_name: string | null;
  /**
   * Target Scheduler's project state there: 0 draft, 1 active, 2
   * inactive, 3 closed; None when the row is gone.
   */
  source_state: number | null;
  /**
   * First and last capture of the project's frames there, Unix seconds.
   */
  earliest_capture_s: number | null;
  latest_capture_s: number | null;
  /**
   * The project's targets in that database, in row order.
   */
  targets: Array<DirectorTargetProgress>;
  /**
   * The database could not be read for this listing and none was read
   * before, so its row, state and targets are unknown, not gone. The
   * listing's warnings say why.
   */
  source_unread: boolean;
};

export type DirectorPlanRow = {
  project: DirectorIdentity;
  links: Array<DirectorPlanLink>;
  /**
   * `None` until some linked database holds a target for the project.
   */
  progress: Progress | null;
  framing: DirectorFramingSummary | null;
  plan: PlanSummary | null;
  activation: ActivationSummary | null;
  /**
   * `None` when there is nothing to activate: no saved plan that shoots a
   * rig, no saved framing, the rigs have everything saved here, or the
   * plan still follows the Target Scheduler project it was imported from.
   */
  activation_due: DirectorActivationDue | null;
};

export type PlanSummary = {
  revision: number;
  objectives: number;
  rigs: number;
};

/**
 * Frames across every linked database, so the list can say how far a plan
 * has come without opening it.
 */
export type Progress = {
  desired: number;
  acquired: number;
  accepted: number;
  rejected: number;
  targets: number;
};

/**
 * One target of a linked project and its frames: what the exposure plans
 * ask for, have, and have accepted. A mosaic has one per panel.
 */
export type DirectorTargetProgress = {
  name: string;
  desired: number;
  acquired: number;
  accepted: number;
  /**
   * Frames graded rejected in `acquiredimage`; the rest of `acquired`
   * minus `accepted` is still pending.
   */
  rejected: number;
  /**
   * Where Target Scheduler points this target, in ICRS degrees, when the
   * row has coordinates.
   */
  center: DirectorSkyPosition | null;
  rotation_degrees: number | null;
};

export type ObservingDefaults = {
  global_id: string;
  presets: { [key in string]: ObservingPolicy };
  sites: Array<DirectorIdentity>;
};

export type ObservingQuery = {
  project_id?: string | null;
};

export type ObservingSettings = {
  scope: PreferenceScope;
  scope_id: string;
  revision: number;
  overrides: ObservingOverrides;
  /**
   * Global/site/rig mode. Projects override preferences, not executor capability.
   */
  enabled: boolean | null;
  /**
   * Explicit site association for a rig; never guessed from coordinates/names.
   */
  site_id: string | null;
  /**
   * Ordered project identities; None inherits, an empty list ranks none first.
   */
  project_order?: Array<string> | null;
  /**
   * Target Scheduler scheduling limits set at this scope.
   */
  scheduling?: SchedulingOverrides;
  /**
   * Forecast timings set at this scope; never at a project's.
   */
  timing?: TimingOverrides;
};

export type EffectiveObserving = {
  enabled: boolean;
  resolved: ResolvedPolicy;
  settings: Array<ObservingSettings>;
  project_order: Array<string> | null;
  order_source: PreferenceSource | null;
  /**
   * Target Scheduler limits for this rig, and this project when given.
   */
  scheduling: ResolvedScheduling;
  /**
   * How long the rig's steps take, for night forecasts.
   */
  timing: ResolvedTiming;
};

export type DirectorRigProfileView = {
  rig: DirectorIdentity;
  profile: DirectorRigProfile;
  /**
   * Computed by the shared core from the saved optics.
   */
  field_of_view: DirectorFieldOfView | null;
  /**
   * Header-derived suggestions for the form. Shown, never applied silently.
   */
  defaults: Defaults;
  /**
   * Who picks the rig's work, and what Director needs to run it.
   */
  mode: ModeView;
  /**
   * The rig's filters: its Director plugin's wheel, else the list typed
   * in Rig setup. `None` when neither is known.
   */
  filter_list: DirectorRigFilters | null;
};

/**
 * An operator's edit. Timestamps are stamped by the server.
 */
export type DirectorRigProfileEdit = {
  expected_revision: number;
  optics?: DirectorEdited<DirectorOptics> | null;
  site?: DirectorEdited<DirectorSite> | null;
  horizon?: DirectorEdited<DirectorHorizon> | null;
  sky_quality?: DirectorEdited<DirectorSkyQuality> | null;
  limits: DirectorEdited<DirectorLimits>;
  /**
   * A registered Sync peer that holds this rig's database, or `null` when
   * the rig executes from the database on this server.
   */
  peer_id?: string | null;
  /**
   * Who picks the rig's work. Left out keeps the stored mode, `null`
   * returns the rig to PSF Guard's guess, and a mode sets it.
   */
  mode?: DirectorRigMode | null | null;
  /**
   * The rig's filter names, typed for a rig whose filters no Director
   * plugin reports. Left out keeps the stored list, and `null` clears it.
   */
  filters?: DirectorEdited<Array<string>> | null | null;
};

/**
 * What the plugin knows about its profile. The tuple is checked before any
 * field is read; a mismatched rig cannot overwrite another rig's profile.
 */
export type DirectorEquipmentReportRequest = {
  coordinator_instance_id: string;
  catalog_id: string;
  configuration: DirectorPluginEquipment;
  filter_names?: { [key in string]: string };
  camera_defaults?: DirectorCameraDefaults | null;
  optics: DirectorOptics;
  site?: DirectorSite | null;
  horizon?: DirectorHorizon | null;
  limits?: DirectorLimits | null;
  reported_at_ms: number;
};

export type Defaults = {
  optics: DirectorReported<DirectorOptics> | null;
  site: DirectorReported<DirectorSite> | null;
  field_of_view: DirectorFieldOfView | null;
  /**
   * Filter names the database uses, in its exposure templates and frames,
   * most used first.
   */
  filters: Array<string>;
};

export type DirectorEdited<T> = {
  value: T;
  source: DirectorSource;
};

/**
 * Who picks the rig's work, and what Director needs to run it.
 */
export type ModeView = {
  /**
   * The mode set in Rig setup or by pairing; `None` while PSF Guard
   * guesses.
   */
  set: DirectorRigMode | null;
  /**
   * The mode night plans use: the set one, or the guess.
   */
  runtime: NightRuntime;
  /**
   * A Director plugin has paired with the rig.
   */
  paired: boolean;
  /**
   * The plugin has reported the rig's equipment.
   */
  equipment: boolean;
};

/**
 * What reached one rig, and what stops the rest.
 */
export type DirectorRigReach = {
  /**
   * When the Sync plugin last pulled planning: an export of planning, or
   * of the whole catalog, that worked.
   */
  planning_pulled_ms: number | null;
  /**
   * When the Sync plugin last pulled grades.
   */
  grades_pulled_ms: number | null;
  /**
   * When the Sync plugin last sent its captures: a merge applied here.
   */
  merged_ms: number | null;
  /**
   * When rig scheduling last changed the rig's projects.
   */
  scheduling_applied_ms: number | null;
  /**
   * An activation or rig scheduling changed the rig's planning after the
   * Sync plugin's newest planning pull, so N.I.N.A. does not have it yet.
   * Only for a Target Scheduler rig whose plugin pulls its planning.
   */
  changes_waiting: boolean;
  problems: Array<DirectorRigProblem>;
};

/**
 * Something that keeps the server's changes from a rig, or its captures
 * from the server.
 */
export type DirectorRigProblem =
  | { "kind": "planning_not_pulled", merged_ms: number, planning_pulled_ms: number | null, changes_waiting: boolean, }
  | { "kind": "program_not_pulled", active_ms: number, active_from: 'director' | 'target_scheduler', program_pulled_ms: number | null, }
  | { "kind": "duplicate_pairing", plugin: 'sync' | 'director', name: string, clients: Array<DirectorPairedClient>, }
  | { "kind": "no_plugin_paired" };

/**
 * One pairing, for telling a stale one from the one in use.
 */
export type DirectorPairedClient = {
  /**
   * The ID a removal takes.
   */
  client_id: string;
  paired_at_ms: number;
  /**
   * Sync pairings only: when this pairing last called.
   */
  last_contact_ms: number | null;
  /**
   * Sync pairings only: the plugin version it last reported.
   */
  version: string | null;
};

export type DirectorRigRemovalReview = {
  /**
   * `None` when the database has no rig.
   */
  removal: DirectorRigRemoval | null;
};

export type DirectorRigSchedulingApply = {
  digest: string;
};

export type DirectorRigScheduling = {
  rig: DirectorIdentity;
  catalog_slug: string;
  catalog_name: string;
  /**
   * Projects whose limits differ, each with what changes.
   */
  projects: Array<DirectorRigSchedulingProject>;
  /**
   * Projects that already have every limit.
   */
  matching: number;
  /**
   * Limits no scope sets for the rig, which no project is given.
   */
  unset: Array<string>;
  digest: string;
  applied: boolean;
  /**
   * When rig scheduling last changed this rig's projects, this apply
   * included.
   */
  last_applied_ms: number | null;
  /**
   * When the Sync plugin last pulled planning from the rig's database
   * here. N.I.N.A. has a change made after that only once it pulls
   * again. `None` when no Sync plugin has pulled planning.
   */
  planning_pulled_ms: number | null;
  /**
   * Set when the rig's real database is on a Sync peer.
   */
  push: DirectorActivationPush | null;
  warnings: Array<string>;
};

export type LimitChange = {
  label: string;
  was: string;
  now: string;
};

export type DirectorRigSchedulingProject = {
  name: string;
  /**
   * Target Scheduler's state: 0 draft, 1 active, 2 inactive, 3 closed.
   */
  state: number;
  /**
   * The plan that sets some of this project's limits itself.
   */
  plan: DirectorIdentity | null;
  changes: Array<LimitChange>;
};

/**
 * A site's forecast as its setup shows it.
 */
export type SiteForecastView = {
  site: DirectorIdentity;
  settings: ForecastSettings | null;
  /**
   * The credit the provider's licence requires.
   */
  attribution: string | null;
  /**
   * The stored forecast, fresh or not.
   */
  forecast: SiteForecast | null;
  /**
   * Whether night plans use the stored forecast now.
   */
  fresh: boolean;
  status: ForecastStatus | null;
  /**
   * When the timer next refreshes the forecast.
   */
  next_refresh_ms: number | null;
};

export type DirectorSiteProfileView = {
  site: DirectorIdentity;
  profile: DirectorSiteProfile;
};

/**
 * An operator's edit. Timestamps are stamped by the server.
 */
export type DirectorSiteProfileEdit = {
  expected_revision: number;
  location?: DirectorEdited<DirectorSite> | null;
  horizon?: DirectorEdited<DirectorHorizon> | null;
  /**
   * The site's cloud forecast provider and threshold. Left out, forecasts
   * are off for the site, and PSF Guard sends nothing about it.
   */
  forecast?: ForecastSettings | null;
  /**
   * The site's IANA time zone, for entering and showing marks and
   * overrides. Left out, the browser's zone is used.
   */
  time_zone?: string | null;
};

export type DirectorHorizonText = {
  text: string;
};

/**
 * A layer the framing view can ask for: one of the HiPS surveys above or an
 * offline sky map found on disk.
 */
export type DirectorSurvey = {
  id: string;
  name: string;
  /**
   * Empty for an offline map.
   */
  hips: string;
  kind: SurveyKind;
  bandpass: string;
  attribution: string;
  /**
   * Rendered from tiles on this server; no network is used.
   */
  offline: boolean;
  /**
   * For an offline map, the online survey it is a local copy of, so the
   * framing view can prefer it; `None` otherwise.
   */
  stands_in_for?: string;
  /**
   * For an offline map, the version of its files, which cached views are
   * keyed by; empty for an online survey. The browser sends it back with
   * each view it asks for, so it never shows a replaced map's pictures
   * from its own cache.
   */
  version?: string;
};

export type DirectorCutoutRequest = {
  survey: string;
  ra: number;
  dec: number;
  fov: number;
  width: number;
  height: number;
  rotation?: number;
  /**
   * The map's version as the survey listing gave it. Only the browser's
   * cache reads it: the server keys a view by the version it has.
   */
  v?: string | null;
};

export type DirectorResolveQuery = {
  name: string;
};

/**
 * A resolved name: where the catalog puts it, never a pointing solution.
 */
export type DirectorResolvedName = {
  query: string;
  name: string;
  ra_degrees: number;
  dec_degrees: number;
  source: string;
};

export type SurveyKind = "broadband" | "narrowband" | "panorama";

export type DirectorSkyMarks = {
  /**
   * The catalog prefixes left out of `objects`, as applied.
   */
  hidden: Array<string>;
  /**
   * The catalog prefixes `objects` was kept to, when the request named them.
   */
  catalogs?: Array<string>;
  at_ms: number;
  /**
   * The angular radius searched around the center.
   */
  radius_degrees: number;
  objects: DirectorMarkLayer<DirectorObjectMark>;
  minor_bodies: DirectorMarkLayer<DirectorMinorBodyMark>;
  solar_system: Array<DirectorSolarSystemMark>;
};

export type DirectorSkyMarksQuery = {
  ra: number;
  dec: number;
  /**
   * Width of the view in stage degrees, as the stage draws it.
   */
  fov: number;
  /**
   * Width over height of the view; 4:3 when unsaid.
   */
  aspect?: number;
  /**
   * Unix milliseconds; now when unsaid. Comets and planets move.
   */
  at?: number | null;
  limit?: number;
  limit_mag?: number;
  /**
   * Comma-separated catalog prefixes to leave out, matched against the
   * letters a designation starts with ("PGC,HD" when unsaid; empty to
   * hide nothing).
   */
  hide?: string | null;
  /**
   * Comma-separated catalog prefixes to keep, the same way; every catalog
   * when unsaid. With this given, nothing is hidden unless `hide` says so.
   */
  catalogs?: string | null;
};

export type DirectorMarkLayer<T> = {
  /**
   * Whether the catalog behind this layer is on the server.
   */
  available: boolean;
  /**
   * Why it is not, when it is not.
   */
  note?: string;
  items: Array<T>;
};

export type DirectorMinorBodyMark = {
  name: string;
  kind: 'comet' | 'asteroid';
  ra_degrees: number;
  dec_degrees: number;
  mag: number;
  distance_au: number;
  motion_arcsec_per_hour: number | null;
  /**
   * A comet's tail direction, or an asteroid's direction of motion, east of north.
   */
  direction_pa_degrees: number | null;
};

export type DirectorObjectMark = {
  id: string;
  name: string;
  common_name: string;
  kind: string;
  ra_degrees: number;
  dec_degrees: number;
  mag: number | null;
  major_arcmin: number | null;
  minor_arcmin: number | null;
  position_angle_degrees: number | null;
  /**
   * The catalog's 0..1 guess at how much of the field this object is.
   */
  prominence: number;
};

export type DirectorNameSearch = {
  query: string;
  local: LocalHits;
  online: DirectorResolvedName | null;
  online_state: OnlineState;
  online_note?: string;
  /**
   * Whether the online answer came from the cache rather than Sesame.
   */
  online_cached: boolean;
};

export type DirectorNameSearchQuery = {
  q: string;
  limit?: number;
  /**
   * Also ask Sesame (through the cache). Off while a name is being
   * typed; on when the user asks for the name as typed.
   */
  online?: boolean;
};

export type LocalHits = {
  /**
   * Whether the object catalog is on this server.
   */
  available: boolean;
  note?: string;
  items: Array<DirectorNameSearchHit>;
};

export type OnlineState = "skipped" | "hit" | "miss" | "failed";

/**
 * One name the local catalog knows, with the designation or alias that
 * matched what was typed.
 */
export type DirectorNameSearchHit = {
  name: string;
  common_name: string;
  kind: string;
  /**
   * Estimated anti-solar tail direction, east of north at the nucleus.
   */
  tail_pa_degrees?: number;
  ra_degrees: number;
  dec_degrees: number;
  matched: string;
  source: string;
};

export type DirectorTakeValuesRequest = {
  rig_id: string;
  /**
   * The draft revisions the person last saw; a save since refuses.
   */
  plan_revision: number;
  framing_revision: number;
};

export type DirectorTakenValues = {
  plan_revision: number;
  framing_revision: number;
  /**
   * What came in from Target Scheduler, one line each.
   */
  taken: Array<string>;
  /**
   * What stayed as planned, and why.
   */
  left: Array<string>;
};

/**
 * A library template with the bandpass its filter name resolves to.
 */
export type DirectorLibraryTemplate = {
  bandpass: DirectorBandpass;
  id: string;
  /**
   * 0 for a template not saved yet; the store sets 1 on first save.
   */
  revision: number;
  name: string;
  /**
   * The filter as the rig names it; the bandpass is read from it.
   */
  filter_name: string;
  gain: number | null;
  offset: number | null;
  bin: number | null;
  readout_mode: number | null;
  /**
   * The exposure a plan starts from when this template is chosen.
   */
  default_exposure_seconds: number;
  moon?: DirectorMoonPolicy;
  /**
   * Exposures of this filter between dithers, as Target Scheduler's
   * template **Dither after every** stores it; 0 never dithers. Absent
   * uses the project's interval under Target Scheduler and the Director
   * Session's under Director.
   */
  dither_every?: number | null;
  /**
   * Skip the template's exposures while moonlight makes them cost more
   * than this many times the moonless exposure. Director applies it;
   * Target Scheduler has no such setting. Absent sets no limit.
   */
  moonlight_limit?: number | null;
  updated_at_ms: number;
};

export type DirectorTemplateRemoveQuery = {
  /**
   * The revision the caller read, so nobody deletes what they have not seen.
   */
  revision: number;
};

export type TsSaved = {
  files: Array<string>;
  projects: number;
  targets: number;
};

/**
 * What `/sky/visible-places` is asked: the rig, minimum and nights as
 * for the picture, and the places to count them for.
 */
export type DirectorVisiblePlacesRequest = {
  rig: string;
  minimum_minutes?: number | null;
  first_night?: string | null;
  nights?: number | null;
  span?: Span | null;
  /**
   * Who began the request. Without it, a page did.
   */
  priority?: AskedBy;
  /**
   * ICRS degrees.
   */
  places: Array<DirectorSkyPosition>;
};

export type DirectorVisibleSkyRequest = {
  rig: string;
  /**
   * The shortest unbroken time in view that counts; without it, the
   * rig's Target Scheduler minimum time.
   */
  minimum_minutes?: number | null;
  /**
   * The first night, the evening's date at the rig's site, as
   * `YYYY-MM-DD`; without it, the night under way there now. Read as
   * text so a date that is not a night is refused with a sentence.
   */
  first_night?: string | null;
  /**
   * How many nights in a row from the first. Without it: 1, or
   * [`MOST_NIGHTS`] when `span` is `now`. Not taken with `span: year`.
   */
  nights?: number | null;
  /**
   * `now` for the coming month, `year` for the coming year sampled
   * weekly. Without it, `nights` in a row.
   */
  span?: Span | null;
  /**
   * With `span: year`: send each measured night's grid too, for a
   * client that shows the year a month at a time.
   */
  measured?: boolean;
  /**
   * Who began the request. Without it, a page did.
   */
  priority?: AskedBy;
};

/**
 * On how many of the nights counted some places are in view.
 */
export type DirectorVisiblePlaces = {
  /**
   * The first night counted, and how many were.
   */
  first_night: NightDate;
  nights_counted: number;
  /**
   * For a year: how many nights a place needs to be inside the
   * picture's solid line.
   */
  at_least_nights?: number;
  places: Array<PlaceNights>;
};

export type DirectorVisibleSky = {
  rig: DirectorIdentity;
  /**
   * The planning site the rig is set to, if any.
   */
  planning_site: DirectorIdentity | null;
  site: DirectorSite;
  location_from: DirectorSiteOrigin;
  horizon: HorizonKind;
  horizon_from: DirectorSiteOrigin;
  limits: VisibleSkyLimits;
  /**
   * The minimum time used, and the rig's own.
   */
  minimum_minutes: number;
  rig_minimum_minutes: number;
  step_minutes: number;
  dark_below_degrees: number;
  nights: Array<NightSpan>;
  /**
   * How the nights were chosen, and how many nights lie from each to
   * the next: 1 for nights in a row, [`YEAR_EVERY_NIGHTS`] for a year.
   */
  span: Span;
  every_nights: number;
  grid: GridShape;
  /**
   * How many nights are counted. For nights in a row, `nights` itself.
   * For a year, every night from the first of `nights` to the last:
   * `nights` are the ones measured, one a week, and the six between
   * each two are worked out from them ([`fill`]).
   */
  nights_counted: number;
  /**
   * For each node of the grid, on how many of the nights counted it
   * meets the minimum time: two bytes a node, low byte first, row by
   * row from the south pole, in base64.
   */
  counts: string;
  /**
   * For a year asked for with `measured`: each measured night's grid,
   * for a client to add up the nights of one time of year itself.
   */
  measured?: Measured;
  /**
   * Sky that meets the minimum time on every night. Not for a year,
   * whose picture leaves clear the sky in [`View::at_least`] instead.
   */
  every_night?: DirectorVisibleSkyRegion;
  /**
   * For a year: sky that meets it on at least [`YEAR_CLEAR_NIGHTS`]
   * nights of the year. This is the sky a year's picture leaves clear.
   */
  at_least?: AtLeast;
  /**
   * Sky that meets it on at least one night; `None` for a single night,
   * when it is the same sky.
   */
  any_night: DirectorVisibleSkyRegion | null;
};

/**
 * Who began a request: a page drawing what it shows, or a person asking
 * for it. These are the two priorities a request may run at; a client
 * that claims a person asked gets what a person's click gets and no more.
 */
export type AskedBy = "viewed" | "interactive";

/**
 * The sky in view on at least some number of the nights counted, however
 * they fall in the year.
 */
export type AtLeast = {
  /**
   * How many nights: [`YEAR_CLEAR_NIGHTS`].
   */
  nights: number;
  /**
   * Closed lines of `[ra_degrees, dec_degrees]`, ICRS. The sky that
   * meets the minimum time is on the left of each as its points run,
   * seen with north up and right ascension rising to the right.
   */
  lines: Array<Array<[number, number]>>;
  /**
   * The share of the whole sky inside the lines, 0 to 1.
   */
  sky_fraction: number;
  /**
   * The southernmost and northernmost declination inside the lines, in
   * degrees; `None` when no sky is.
   */
  declinations: [number, number] | null;
};

/**
 * The grid the nights were counted on: nodes every `degrees`, `columns`
 * of right ascension from 0h and `rows` of declination from the south
 * pole to the north.
 */
export type GridShape = {
  degrees: number;
  columns: number;
  rows: number;
};

export type HorizonKind = "custom" | "flat";

/**
 * A year's measured nights, and what it takes to work out the nights
 * between them as [`fill`] does.
 */
export type Measured = {
  /**
   * For each of `nights` in turn, whether each node of the grid meets
   * the minimum time: a bit a node, row by row from the south pole, the
   * lowest bit of each byte first, each night padded to whole bytes;
   * in base64.
   */
  in_view: string;
  bytes_a_night: number;
  /**
   * How far the sky in view is taken to turn from one night to the
   * next, in degrees of right ascension. A night between two measured
   * nights counts a node only when the measured night before has it in
   * view this far back for each night since, and the one after this far
   * on for each night to come; a turn that falls between two columns
   * asks both.
   */
  turn_degrees_a_night: number;
};

/**
 * One night of the range, as Nights dates and times it.
 */
export type NightSpan = {
  date: NightDate;
  /**
   * The first dark sample and the end of the last; `None` when the Sun
   * never gets low enough.
   */
  dusk_ms: number | null;
  dawn_ms: number | null;
};

export type PlaceNights = {
  ra_degrees: number;
  dec_degrees: number;
  /**
   * Measured for this very place, as a night's grid measures a node.
   */
  nights_in_view: number;
  /**
   * For a year: whether that is at least the picture's
   * [`YEAR_CLEAR_NIGHTS`], so the place is inside the picture's solid
   * line.
   */
  at_least?: boolean;
};

/**
 * The sky that meets the minimum time, and the lines around it.
 */
export type DirectorVisibleSkyRegion = {
  /**
   * Closed lines of `[ra_degrees, dec_degrees]`, ICRS. The sky that
   * meets the minimum time is on the left of each as its points run,
   * seen with north up and right ascension rising to the right.
   */
  lines: Array<Array<[number, number]>>;
  /**
   * The share of the whole sky inside the lines, 0 to 1.
   */
  sky_fraction: number;
  /**
   * The southernmost and northernmost declination inside the lines, in
   * degrees; `None` when no sky is.
   */
  declinations: [number, number] | null;
};

/**
 * Which nights a request covers.
 */
export type Span = "now" | "year";

/**
 * The limits the sky was judged with.
 */
export type VisibleSkyLimits = {
  minimum_altitude_degrees: number;
  maximum_altitude_degrees: number;
  /**
   * Degrees added to the custom horizon.
   */
  horizon_offset_degrees: number;
};

export type Preview = {
  path: string;
  revision: string | null;
};

export type DirectorPluginView = {
  coordinator_instance_id: string;
  catalog_id: string;
  rig_id: string;
  /**
   * Zero before the rig has a saved profile.
   */
  profile_revision: number;
  /**
   * The equipment an operator accepted.
   */
  configuration: DirectorPluginEquipment | null;
  filter_names: { [key in string]: string };
  camera_defaults: DirectorCameraDefaults | null;
  clients: Array<DirectorPluginClient>;
  /**
   * Plans activated on this rig, which allowed work runs.
   */
  plans: Array<DirectorPluginPlan>;
  policy: DirectorWorkPolicy | null;
  work: DirectorPluginWork;
  /**
   * What the rig's program leaves out, and why. Empty until work is allowed.
   */
  left_out: Array<string>;
  grant: DirectorPluginGrant | null;
  /**
   * The plugin's last call of any kind.
   */
  last_contact_at_ms: number | null;
};

export type DirectorPluginClient = {
  report: DirectorEquipmentReport | null;
  review: DirectorEquipmentReview;
  client_id: string;
  catalog_id: string;
  rig_id: string;
  profile_id: string;
  client_name: string;
  created_at_ms: number;
};

/**
 * How a client's equipment report compares with the rig's equipment.
 */
export type DirectorEquipmentReview = "none" | "not_applied" | "accepted";

/**
 * Whether the plugin can get work, and if not, why.
 */
export type DirectorPluginWork = "not_allowed" | "off" | "ready" | "plugin_removed" | "equipment_changed" | "setup_changed" | "plans_changed" | "nothing_to_run";

export type DirectorPluginGrant = {
  allocation_id: string;
  client_id: string;
  admitted_at_ms: number;
  expires_at_ms: number | null;
  started: boolean;
  /**
   * The rig takes no new work while this is true.
   */
  open: boolean;
  /**
   * False once the client holding the work is removed: only then can an
   * operator close it.
   */
  plugin_paired: boolean;
  closed_at_ms: number | null;
};

export type DirectorPluginPlan = {
  id: string;
  name: string;
};
