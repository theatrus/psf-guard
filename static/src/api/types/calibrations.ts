// Types for calibration frames, masters, flat groups and calibration health.

import type {
  StackCalibrationMaster,
  CalibrationFrameSummary,
  CalibrationGrade,
  CalibrationKind,
  CalibrationHealthLevel,
  CalibrationHealthCode,
} from './common';

/** A master the library recorded, with what the library knows of it. */
export interface LibraryCalibrationMaster extends StackCalibrationMaster {
  rig_uuid: string;
  rig_name: string | null;
  created_at: number;
  exposure_s: number | null;
  filter: string | null;
  camera_temp: number | null;
  /** A bias or dark master from too few frames. */
  thin: boolean;
  /** A master from other software, used as it is. */
  external: boolean;
  defect_pixels_replaced: number | null;
  /** Seiza's verdict on a flat master's set of flats. */
  flat_set: {
    measured_frames?: number;
    frames?: number;
    master?: { grade: CalibrationGrade; findings: unknown[] };
    steady_features?: number;
    changing_features?: number;
    carried_features?: number;
  } | null;
  flat_note: string | null;
  /** Set aside by the flat-set check for another set of flats. */
  set_aside: boolean;
  /** Projects whose latest stacks use it. */
  used_by: { project_id: number; name: string | null }[];
}

export interface LibraryCalibrationMasters {
  masters: LibraryCalibrationMaster[];
  notes: string[];
}

export interface CalibrationRigSummary {
  rig_uuid: string;
  name: string;
  profile_id?: string | null;
  /** Every N.I.N.A. profile whose frames went into this rig. */
  profile_ids?: string[];
  telescope?: string | null;
  camera?: string | null;
  frame_count: number;
  bias: number;
  dark: number;
  dark_flat: number;
  flat: number;
  oldest_at?: number | null;
  newest_at?: number | null;
  /** The rig's clock over time: its frames' and masters' times read on it. */
  clock?: FlatClockRun[];
}

export interface CalibrationLibrarySummary {
  schema_version: number;
  frame_count: number;
  master_count: number;
  rigs: CalibrationRigSummary[];
}

/** A frame in the browser's lists: its night and the session it was shot in. */
export interface BrowsedCalibrationFrame extends CalibrationFrameSummary {
  /** `YYYY-MM-DD`; absent without a capture time. */
  night?: string | null;
  session: string;
  /** Whether it can be shown against its session, as its detail says. */
  compare?: boolean;
}

export interface CalibrationFramePage {
  frames: BrowsedCalibrationFrame[];
  total: number;
  page: number;
  per_page: number;
}

/** Frames of one kind from one night with one set of capture settings. */
export interface CalibrationSession {
  id: string;
  kind: CalibrationKind;
  night: string | null;
  rig_uuid: string;
  rig_name: string | null;
  is_master: boolean;
  filter: string | null;
  exposure_min_s: number | null;
  exposure_max_s: number | null;
  temp_min_c: number | null;
  temp_max_c: number | null;
  gain: number | null;
  offset: number | null;
  readout: string | null;
  binning: string | null;
  width: number | null;
  height: number | null;
  rotation: number | null;
  first_at: number | null;
  last_at: number | null;
  /** Frames the filters keep; the counts are of these. */
  frames: number;
  ok: number;
  suspect: number;
  poor: number;
  ungraded: number;
  kept_out: number;
}

/** Values the filters can take, across the library. */
export interface CalibrationFacets {
  filters: string[];
  exposures: number[];
  first_night?: string | null;
  last_night?: string | null;
  temp_min_c?: number | null;
  temp_max_c?: number | null;
  /** The flats' rotator angles, whole degrees, one per angle. */
  rotations?: number[];
}

export interface CalibrationSessionPage {
  sessions: CalibrationSession[];
  total: number;
  page: number;
  per_page: number;
  frames: number;
  facets: CalibrationFacets;
  night_boundary_seconds: number;
  /** Asked for the page holding one session (`locate`): whether the
   *  filters keep it. When they do not, this is the first page. */
  located?: boolean;
}

export type CalibrationGradeFilter = CalibrationGrade | 'ungraded';

export type CalibrationFrameSort = 'newest' | 'oldest' | 'file' | 'grade' | 'night';

/** What the frame and session lists keep. */
export interface CalibrationListFilters {
  rig?: string;
  kind?: CalibrationKind;
  filter?: string;
  exposure?: number;
  temp_min?: number;
  temp_max?: number;
  night_from?: string;
  night_to?: string;
  grade?: CalibrationGradeFilter;
  kept_out?: boolean;
  missing?: boolean;
  /** A rotator angle in degrees, matched within 2°. */
  rotation?: number;
  session?: string;
  /** Keep only the sessions this project's lights use. */
  project?: number;
  sort?: CalibrationFrameSort;
  page?: number;
  per_page?: number;
  /** Sessions only: the page holding this session, in place of `page`. */
  locate?: string;
  /** Frames only: a flat group's flats, by the group's key or one of its
   *  sessions; night by night, in one page of up to 5,000. */
  group?: string;
}

/** A calibration rig in a project's scope. */
export interface CalibrationScopeRig {
  rig_uuid: string;
  name: string | null;
}

/** What one project's lights use from the calibration library. */
export interface CalibrationProjectScope {
  project_id: number;
  /** Lights matched against the library. */
  lights: number;
  /** Lights whose file was not found or whose header could not be read. */
  unread: number;
  /** The Calibration page's sessions holding frames the lights use. */
  sessions: string[];
  frames: number;
  /** Recorded masters the lights calibrate with. */
  masters: string[];
  rigs: CalibrationScopeRig[];
  /** Lights whose headers are still being read; the scope grows as they arrive. */
  pending: number;
  /** What the scope was worked out from; the lists ask again when it changes. */
  revision: string;
  /** Worked out before the latest change; a newer one is on its way. */
  refreshing: boolean;
}

export interface CalibrationFrameMetric {
  key: string;
  value: number;
  /** The median among the other measured frames of its session. */
  session: number | null;
}

/** A limit the frame crossed, with the numbers behind it. */
export interface CalibrationFinding {
  code: string;
  grade: 'suspect' | 'poor';
  value: number;
  limit: number;
  text: string;
}

/** What a dust shadow looks like. */
export type DustShape = 'compact' | 'irregular' | 'disk' | 'donut' | 'patch';

/** One dust feature of a flat, in sensor pixels: a compact or irregular dip,
 *  an out-of-focus disk or donut, or a patch of overlapping ones. */
export interface CalibrationFlatFeature {
  x: number;
  y: number;
  left: number;
  top: number;
  right: number;
  bottom: number;
  pixels: number;
  /** As a fraction of the light around it. */
  depth: number;
  /** Measurements made before shapes were reported have none: compact. */
  shape?: DustShape;
  /** A disk's or donut's rim; a dip's or patch's, of a disc of its area. */
  radius?: number;
  /** A donut's hole, as a fraction of `radius`. */
  hole?: number;
  /** How far in front of the sensor the dust sits, in millimetres. */
  distance_mm?: number;
  /** In how many of its session's flats it shows. */
  seen_in?: { frames: number; of: number };
}

/** Which part of the border a vignetting shadow hangs from. */
export type VignettingEdge =
  | 'top' | 'bottom' | 'left' | 'right'
  | 'top_left' | 'top_right' | 'bottom_left' | 'bottom_right';

/** A large, smooth shadow hanging from the border: not dust. */
export interface CalibrationVignetting {
  edge: VignettingEdge;
  x: number;
  y: number;
  area: number;
  depth: number;
}

/** A flat's session dust, found on the stack of the session's flats. */
export interface CalibrationSessionDust {
  /** Sensor pixels per pixel of the stack. */
  bin: number;
  frames: number;
  features: CalibrationFlatFeature[];
  vignetting: CalibrationVignetting[];
  /** Indices into `features` this flat shows. */
  seen: number[];
  /** What this flat holds that the stack does not: not dust. */
  transients: CalibrationFlatFeature[];
}

export interface CalibrationFrameDetail extends BrowsedCalibrationFrame {
  measurement: {
    type: 'flat' | 'dark';
    width: number;
    height: number;
    features?: CalibrationFlatFeature[];
    feature_count?: number;
    vignetting?: CalibrationVignetting[];
  } | null;
  measure_error: string | null;
  findings: CalibrationFinding[];
  metrics: CalibrationFrameMetric[];
  session_frames: number;
  session_measured: number;
  /** A flat with enough flats in its session to be compared with them. */
  compare: boolean;
  /** Recorded masters built from this frame. */
  masters: number;
  /** A flat's session dust, once the flat grouping pass measured it. */
  session_dust?: CalibrationSessionDust;
}

export interface ProjectCalibrationHealthSummary {
  project_id: number;
  /** Absent when nothing was found. */
  level: CalibrationHealthLevel | null;
  poor_lights: number;
  check_lights: number;
  checked: number;
  computed_at: number;
}

export interface CalibrationHealthList {
  /** Projects with a current result; one missing has none yet. */
  projects: ProjectCalibrationHealthSummary[];
  running: boolean;
}

export interface CalibrationHealthFinding {
  code: CalibrationHealthCode;
  level: CalibrationHealthLevel;
  /** In plain words, with its numbers. */
  reason: string;
  lights: number;
  /** Newest night first. */
  nights: { night: string; filter: string; lights: number }[];
  /** The lights themselves. */
  image_ids?: number[];
}

/** A light the calibration library serves poorly, or one worth a look. */
export interface CalibrationLightMark {
  image_id: number;
  /** Its worst finding's level. */
  level: CalibrationHealthLevel;
  codes: CalibrationHealthCode[];
}

export interface CalibrationLightMarks {
  /** Lights with a finding. One not listed has none, or no result yet. */
  lights: CalibrationLightMark[];
  /** Projects whose result came before a change; the next pass replaces it. */
  stale_projects: number[];
  running: boolean;
}

export interface ProjectCalibrationHealth {
  project_id: number;
  level: CalibrationHealthLevel | null;
  checked: number;
  missing_files: number;
  poor_lights: number;
  check_lights: number;
  findings: CalibrationHealthFinding[];
}

export interface ProjectCalibrationHealthResponse {
  /** Absent until the background pass has judged the project as it is. */
  health: ProjectCalibrationHealth | null;
  computed_at: number | null;
  running: boolean;
}

export interface CalibrationMutationOutcome {
  frames_removed: number;
  masters_removed: number;
}

/** One catalog row of an exposure the library records more than once. */
export interface CalibrationTwinMember {
  frame_uuid: string;
  source_path: string;
  /** Whether its file is on disk. */
  exists: boolean;
  /** Whether it is the row a repair keeps. */
  keep: boolean;
}

/** Rows that record one exposure, and what a repair makes of them. */
export interface CalibrationTwinGroup {
  kind: CalibrationKind;
  captured_at: number | null;
  file_name: string;
  rig_uuid: string;
  rig_name: string | null;
  /** The uuid of the row kept: the oldest. */
  keep: string;
  /** Its file after the repair. */
  path: string;
  /** Whether the kept row moves to a twin's file, its own being gone. */
  repointed: boolean;
  /** Whether more than one of the files is on disk. */
  physical: boolean;
  members: CalibrationTwinMember[];
}

export interface CalibrationInvalidatedMaster {
  master_uuid: string;
  kind: CalibrationKind;
  source_count: number;
  created_at: number;
  /** Cites a merged row itself, rather than a master that does. */
  direct: boolean;
  /** Took more than one copy of an exposure. */
  doubled: boolean;
}

/** The Duplicates filter's groups and the repair they preview. */
export interface CalibrationDuplicateReport {
  groups: CalibrationTwinGroup[];
  rows_removed: number;
  missing_rows: number;
  physical_rows: number;
  repointed: number;
  masters: CalibrationInvalidatedMaster[];
  /** Names this plan; Apply is refused once the library plans otherwise. */
  token: string;
}

export interface CalibrationRepairOutcome {
  groups: number;
  rows_removed: number;
  repointed: number;
  masters_removed: number;
}

/** How the plan a repair found differs from the plan previewed. */
export interface CalibrationPlanChange {
  groups_before: number;
  groups_after: number;
  rows_before: number;
  rows_after: number;
  /** Exposures the new plan repairs that the preview did not, by file name
   *  (the first 20); the count says how many in all. */
  added: string[];
  added_count: number;
  /** Exposures the preview repaired that the new plan leaves. */
  dropped: string[];
  dropped_count: number;
  /** Exposures in both whose rows or files differ. */
  altered: string[];
  altered_count: number;
}

/** The catalog's duplicate check or repair: a job, polled while it runs. */
export interface CalibrationDuplicateStatus {
  /** `idle` before the first run. */
  state: 'idle' | 'running' | 'done' | 'stopped' | 'failed';
  /** What the run is: `Checking for duplicates` or `Repairing duplicates`. */
  title: string;
  /** The stage and count, such as `Merging 37 of 203`. */
  label: string;
  /** 0–100 for the stage, or null before its size is known. */
  percent: number | null;
  action: 'check' | 'repair' | null;
  /** `checking_files`, `comparing_copies` or `merging`, while it runs. */
  stage: string | null;
  done: number;
  total: number;
  /** Counts up with each run, so a page knows which result is its own. */
  run: number;
  started_at: number | null;
  finished_at: number | null;
  /** The latest plan. None after a repair applied, until the next check. */
  report: CalibrationDuplicateReport | null;
  checked_at: number | null;
  /** The last repair that applied, and its run. */
  repaired: { run: number; finished_at: number; outcome: CalibrationRepairOutcome } | null;
  /** A repair that found the plan changed: what changed; `report` is the
   *  new plan. */
  changed: CalibrationPlanChange | null;
  error: string | null;
  /** `interactive` for a run a person asked for, `background` for the
   *  check a page starts on its own; while it runs. */
  priority?: 'interactive' | 'background' | null;
  /** What a person started that a background check waits for. */
  waiting_for?: string | null;
  /** The catalog's calibration rows changed since the plan was made. */
  stale?: boolean;
}

/** How the calibration library covers one project (mirrors Rust
 *  `ProjectCalibrationReport`). */
export interface ProjectCalibrationReport {
  nights: CalibrationNightReport[];
  kinds: CalibrationKindSummary[];
  warnings: string[];
  lights_missing_files: number;
  /** The project's rejected lights, counted whether or not the report includes them. */
  rejected_lights: number;
  rejected_included: boolean;
  /** Where this catalog's nights split, in seconds after 00:00 UTC. */
  night_boundary_seconds: number;
}

export interface CalibrationKindSummary {
  kind: string;
  matching_frames: number;
  sessions: string[];
  newest_at?: number | null;
  oldest_at?: number | null;
}

export interface CalibrationNightReport {
  night: string;
  lights: number;
  filters: CalibrationNightFilter[];
}

export interface CalibrationNightFilter {
  filter: string;
  lights: number;
  bias_frames: number;
  dark_frames: number;
  dark_age_days?: number | null;
  dark_flat_frames: number;
  flat_frames: number;
  flat_session?: string | null;
  flat_age_days?: number | null;
  nightly_flats: boolean;
  missing: string[];
  /** What one dark master would build from, and the nights it spans. */
  dark_master_frames?: number;
  dark_master_nights?: number;
  /** With no flat, the nearest one refused only for its rotator angle. */
  flat_near_miss?: CalibrationFlatNearMiss | null;
  /** Masters from other software for this camera, sensor and filter. */
  flats_not_used?: CalibrationFlatsNotUsed[];
  external_masters?: CalibrationExternalMaster[];
  /** Why this night's lights cannot be calibrated properly. */
  cannot_calibrate?: string | null;
}

/** One light a stack leaves out because it cannot be calibrated. */
export interface UncalibratedLight {
  image_id: number;
  filter: string;
  night: string;
  reason: string;
}

/** Every light of a project that cannot be calibrated, ready to reject. */
export interface ProjectCalibrationGaps {
  lights: UncalibratedLight[];
  checked: number;
  missing_files: number;
  digest: string;
  /** Where this catalog's nights split, in seconds after 00:00 UTC. */
  night_boundary_seconds: number;
}

export interface CalibrationFlatNearMiss {
  filter: string | null;
  flat_rotation_deg: number;
  light_rotation_deg: number;
  off_by_deg: number;
  tolerance_deg: number;
  session: string | null;
  frames: number;
}

export interface CalibrationFlatsNotUsed {
  night: string;
  frames: number;
  reason: string;
}

export interface CalibrationExternalMaster {
  kind: 'bias' | 'dark' | 'flat';
  file: string;
  matches: boolean;
  used: boolean;
  reason: string | null;
}

export type FlatHistoryState =
  | 'recorded' | 'pending' | 'removed' | 'absent' | 'conflict' | 'superseded';

export interface SchedulerFlatHistoryRecord {
  record_id: string;
  origin_id: string;
  source_name: string;
  source_row_id: number;
  fingerprint: string;
  target_guid: string | null;
  target_name: string | null;
  profile_id: string;
  light_session_date: number | null;
  light_session_id: number;
  flats_taken_date: number | null;
  flats_type: string | null;
  filter_name: string | null;
  gain: number | null;
  offset: number | null;
  bin: number | null;
  readout_mode: number | null;
  rotation: number | null;
  roi: number | null;
  state: FlatHistoryState;
  reason: string | null;
  invalidated_at: number | null;
  last_seen: number;
  acknowledged_at: number | null;
  detail: string | null;
}

export interface SchedulerFlatHistoryPage {
  records: SchedulerFlatHistoryRecord[];
  total: number;
}

/** Flat groups: nights whose flats measure alike share a group. Numbers
 *  named `_pct` are percent. */
export interface FlatGroupsView {
  /** False when the catalog has no flat-group tables (read-only or old). */
  available: boolean;
  rigs: FlatGroupsRig[];
}

export interface FlatGroupsRig {
  rig_uuid: string;
  name: string;
  /** False: this rig's setting groups its flats by time only. */
  measured: boolean;
  dust_limit_pct: number;
  pattern_limit_pct: number;
  /** The flat-group settings the rig sets for itself; the rest it inherits. */
  own_limits?: string[];
  angle_term: FlatPairDifference | null;
  angle_pairs: number;
  /**
   * The rig's clock over time, oldest first, one run per change: its
   * `night_zone` setting, else what its frames' clocks record. Its times
   * read on it; empty, on the viewer's clock.
   */
  clock?: FlatClockRun[];
  /** Newest first. */
  events: FlatChangeEvent[];
  families: FlatFamily[];
  unmeasured: FlatUnmeasuredSession[];
  /** A person's splits and joins that find nothing to apply to now. */
  orphaned?: FlatGroupOverride[];
}

/** A person's split or join of one family's groups. */
export interface FlatGroupOverride {
  choice: 'split' | 'join' | null;
  /** The edge in words when it was made. */
  label: string;
  chosen_at: number;
  /** The recorded edge: what a reset names. */
  anchor_frame: string;
  /** In force: whether the measurements alone group the same. */
  agrees: boolean | null;
  /** Why it no longer applies; it stays until reset. */
  orphaned: string | null;
  /** A camera-side change it stands against; both stay in force. */
  conflict: {
    key: string;
    start: number;
    end: number;
    what: string;
    filters: string[];
  } | null;
}

export interface FlatClockRun {
  /** Unix seconds of the first frame on this offset. */
  from: number;
  offset_seconds: number;
}

export interface FlatPairDifference {
  dust_pct: number;
  broad_pct: number;
}

export interface FlatUnmeasuredSession {
  night: string;
  filter: string | null;
  rotation: number | null;
  frames: number;
  reason: string;
  /** The Calibration page's sessions that hold its flats. */
  sessions?: string[];
}

/** Every spot of a comparison, counted before its list is cut to the
 *  deepest 12. */
export interface FlatSpotTotals {
  /** Spots that count: not moved within focus travel. */
  counted: number;
  within_tolerance: number;
  by_kind: Record<string, number>;
  by_shape: Record<string, number>;
  /** How many `spots` lists. */
  listed: number;
}

/** A change seen across one rig's flats at once. */
export interface FlatChangeEvent {
  key: string;
  /** Unix seconds: the window the change happened in. */
  start: number;
  end: number;
  what: string;
  dust_pct: number;
  broad_pct: number;
  camera_side: boolean;
  filters: string[];
  rotations: (number | null)[];
  vignetting_pct?: number;
  vignetting?: FlatVignettingChange[];
  /** The deepest 12 spots; `spot_totals` counts every one. */
  spots: FlatSpot[];
  spot_totals?: FlatSpotTotals;
  /** The pair whose ratio picture shows it. */
  before_response: string;
  after_response: string;
  /** The window is shorter than one flat run: it landed between one twilight's flats, or two changes met there. */
  within_flat_run?: boolean;
}

/** A shadow that came, went or moved; position and radius in sensor pixels. */
export interface FlatSpot {
  kind: 'new' | 'gone' | 'moved';
  darker: boolean;
  x: number;
  y: number;
  radius: number;
  peak_pct: number;
  shape?: DustShape;
  /** A donut's hole, as a fraction of `radius`. */
  hole?: number | null;
  /** Left, top, right, bottom. */
  bounds?: [number, number, number, number];
  /** Dust that moved no further than focus travel: drawn, not counted. */
  within_tolerance?: boolean;
  offset_px?: number | null;
}

/** A change of vignetting between two flat sessions. */
export interface FlatVignettingChange {
  edge: VignettingEdge;
  darker: boolean;
  x: number;
  y: number;
  area: number;
  depth_pct: number;
}

/** One filter's response family on one rig: the angles whose flats
 *  measure alike. */
export interface FlatFamily {
  key: string;
  filter: string | null;
  /** The middle angle of its largest rotation cluster. */
  rotation: number | null;
  /** Its measured angle range, one span per rotation cluster that joined. */
  angles?: { low: number; high: number }[];
  /** That range in words: "100.1–104.4°", "72.6° & 82.2°", "no angle". */
  angle_label?: string;
  /** Newest first. */
  groups: FlatGroup[];
  /** `splits[i]` lies between `groups[i + 1]` (older) and `groups[i]` (newer). */
  splits: FlatSplit[];
  /** Measured splits a person joined, newest first; each lies inside a group now. */
  joins?: FlatSplit[];
}

export interface FlatGroup {
  /** Stable across a regroup where it can be: the first, by id, of the
   *  Calibration page's sessions holding its oldest member. Any member's
   *  session finds the group again. */
  key: string;
  first_night: string;
  last_night: string;
  frames: number;
  /** Newest first. */
  sessions: FlatSession[];
  /** Why they share a group: each session against the next in time, and
   *  the pairs that differ most in dust and in light pattern, oldest first. */
  pairs?: FlatMemberPair[];
  /** The most any two of its sessions measured apart, over every pair
   *  measured, with how many were. */
  widest?: { dust_pct: number; broad_pct: number; compared: number } | null;
}

/** Two sessions of one group, measured against each other. */
export interface FlatMemberPair {
  earlier_response: string;
  later_response: string;
  earlier_night: string;
  later_night: string;
  dust_pct: number;
  broad_pct: number;
}

/** Lights by how their flats were chosen. */
export interface FlatGroupLightCounts {
  total: number;
  /** The nearest flats, or its own side of each change. */
  own: number;
  other_angle: number;
  corrected: number;
  undetermined: number;
  no_same_side: number;
  /** A person chose this group's flats for it. */
  chosen?: number;
}

/** What one flat group feeds: its masters and the lights that take it. */
export interface FlatGroupUse {
  key: string;
  masters: { id: string; label: string; created_at: number; sources: number; in_group: number }[];
  lights: FlatGroupLightCounts;
  projects: {
    project_id: number;
    name: string | null;
    lights: FlatGroupLightCounts;
    /** The lights by id, sent only for the group asked for. */
    image_ids?: number[];
    /** Of them, those flagged for their flats. */
    flagged_ids?: number[];
  }[];
}

export interface FlatGroupUseView {
  /** False until the first answer is worked out: nothing else is known. */
  computed: boolean;
  /** Groups something uses; one not listed feeds nothing. */
  groups: FlatGroupUse[];
  lights: number;
  /** Lights the calibration check has not read yet. */
  pending: number;
  unread: number;
  /** A newer answer is being worked out; this is the last one kept. */
  refreshing: boolean;
  /** Why the last attempt at the current answer failed; tried again later. */
  error?: string | null;
  /** Asked for one group: whether its key names a group now. */
  group_found?: boolean | null;
  /** The key of the group asked for, when found by one of its sessions. */
  group_key?: string | null;
}

/** Where a flat session would sit among the flat groups. */
export interface FlatSessionPlace {
  rig_uuid: string | null;
  /** A family's key begins with it and `:`. */
  family_key: string | null;
  night: string | null;
  rotation: number | null;
}

export interface FlatSession {
  response_key: string;
  night: string;
  first: number;
  last: number;
  frames: number;
  combined: number;
  noise_pct: number | null;
  /** The response grid is the sensor binned by `bin` into width × height. */
  bin: number | null;
  width: number | null;
  height: number | null;
  /** Against the session before it in its family. */
  previous: FlatPairDifference | null;
  /** The Calibration page's sessions that hold its flats. */
  sessions?: string[];
}

export interface FlatSplit {
  before_response: string;
  after_response: string;
  before_night: string;
  after_night: string;
  start: number;
  end: number;
  dust_pct: number | null;
  broad_pct: number | null;
  vignetting_pct?: number | null;
  vignetting?: FlatVignettingChange[];
  reason: string;
  event_key: string | null;
  /** The deepest 12 spots; `spot_totals` counts every one. */
  spots: FlatSpot[];
  spot_totals?: FlatSpotTotals;
  /** `split`: a person split where the nights measure alike; `joined`: a
   *  measured split a person joined. The numbers are the measurements. */
  by_hand?: 'split' | 'joined' | null;
  /** The person's split or join at this edge. */
  choice?: FlatGroupOverride | null;
}

/** The changes a set of lights were shot during, for the Images bulk action. */
export interface FlatLightChoiceOptions {
  changes: {
    key: string;
    /** The change's rig: its window reads on the rig's clock. */
    rig_uuid: string;
    start: number;
    end: number;
    what: string;
    camera_side: boolean;
    filters: string[];
    /** Of the lights, those shot inside its window. */
    lights: number;
    chosen_before: number;
    chosen_after: number;
    /** Those lights, by id: what a side for the change is sent for. */
    image_ids: number[];
  }[];
  /** Lights with any choice in force. */
  with_choices: number;
  without_guid: number;
}

/** What the calibration quality job is doing. */
export interface CalibrationQualityProgress {
  running: boolean;
  stage: string | null;
  to_measure: number;
  done: number;
  workers: number;
  started_at: number | null;
  finished_at: number | null;
  last_error?: string | null;
}

/** What one pass of the frame-sites job did. */
export interface FrameSitesOutcome {
  pending: number;
  done: number;
  located: number;
  clocked: number;
  unplaced: number;
  unreadable: number;
  /** No file could be read, as when the volume is not mounted. */
  volume_away: boolean;
  error: string | null;
  placed: string[];
}

/** The frame-sites job of one catalog: reads the site of each calibration
 *  frame imported before the catalog kept one. */
export interface FrameSitesStatus {
  /** `paused` while a person paused the job. */
  state: 'idle' | 'queued' | 'running' | 'paused';
  /** The progress in words, such as `Reading frame sites · 812 of 1,867 frames`. */
  label: string;
  /** A pass is reading frames: what the job line shows. */
  active: boolean;
  done: number;
  total: number;
  /** While a pass runs, frames came since it began: another pass reads
   *  them after this one. */
  next_pass?: boolean;
  waiting_for: string | null;
  retry_at: number | null;
  started_at: number | null;
  finished_at: number | null;
  last: FrameSitesOutcome | null;
  last_error: string | null;
}

/** The flat measuring job of one catalog: responses, comparisons and light
 *  evidence, one rig at a time. */
export interface FlatMeasureStatus {
  /** `queued` while requests settle, grading runs or a retry waits;
   *  `paused` while a person paused the job. */
  state: 'idle' | 'queued' | 'running' | 'paused';
  /** The step in words, such as `Measuring flats · 12 of 40 sessions`. */
  label: string;
  /** A pass found work and is doing it: what the job line shows. */
  active: boolean;
  rig_uuid: string | null;
  rig_name: string | null;
  /** `measuring flat sessions`, `comparing flat sessions`, or `reading
   *  lights shot during a change`. */
  stage: string | null;
  done: number;
  total: number;
  /** Rigs whose work waits or runs; `*` for every rig. */
  rigs: string[];
  /** Rigs the running pass measures after this one. */
  rigs_after?: number;
  /** While a pass runs, the rigs asked for since it began, or due a
   *  retry, which the next pass takes; `*` for every rig. */
  next_pass?: string[];
  /** When the next retry of unfinished work is due, Unix seconds. */
  retry_at: number | null;
  /** `viewed` while a page shows the rig. */
  priority: 'background' | 'viewed' | null;
  /** What a person started that the pass waits for, while it does. */
  waiting_for: string | null;
  workers: number;
  started_at: number | null;
  finished_at: number | null;
  last: {
    sessions: number;
    measured: number;
    unreadable: number;
    compared: number;
    evidence: number;
    frames_read: number;
    lights_missing: number;
    retry: string[];
    stopped: boolean;
  } | null;
  last_error: string | null;
}

export interface CalibrationQualityStatus {
  progress: CalibrationQualityProgress;
}
