// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

/**
 * Library-wide counts for the job's route.
 */
export type QualityCounts = {
  /**
   * Raw frames in the library.
   */
  frames: number;
  /**
   * Raw frames with a current measurement.
   */
  measured: number;
  /**
   * Frames graded ok, with suspect frames a person chose to use anyway.
   */
  ok: number;
  /**
   * Frames graded suspect that no one chose to use anyway.
   */
  suspect: number;
  poor: number;
  /**
   * Frames a person chose to keep out.
   */
  kept_out_by_hand: number;
  /**
   * Poor or suspect frames a person chose to use anyway.
   */
  used_anyway: number;
};

export type CalibrationFrameSort = "newest" | "oldest" | "file" | "grade" | "night";

/**
 * What a preview shows.
 */
export type CalibrationFrameView = "frame" | "session";

/**
 * How large a preview is drawn.
 */
export type CalibrationFrameSize = "thumb" | "screen" | "original";

/**
 * How wide a window of values the grey scale spans.
 */
export type CalibrationFrameStretch = "wide" | "normal" | "tight";

/**
 * The filters, sort and page of a frame or session list.
 */
export type CalibrationListFilters = {
  rig?: string;
  kind?: CalibrationKind;
  filter?: string;
  exposure?: number;
  temp_min?: number;
  temp_max?: number;
  night_from?: string;
  night_to?: string;
  grade?: CalibrationGradeFilter;
  /**
   * Keep only frames graded for this reason: the code of the grade's
   * main finding, such as `dim`.
   */
  reason?: string;
  kept_out?: boolean;
  /**
   * Keep only frames shot at this rotator angle, in degrees.
   */
  rotation?: number;
  /**
   * Keep only frames whose file is not on disk. Each file is checked, so
   * this is slow on a large library over a network share.
   */
  missing?: boolean;
  session?: string;
  /**
   * Keep only what this project's lights use: the sessions holding the
   * frames they match ([`psf_stacking::calibration::project_scope`]).
   */
  project?: number;
  sort?: CalibrationFrameSort;
  page?: number;
  per_page?: number;
  /**
   * Sessions only: list the page holding this session instead of
   * `page`, and say whether the filters keep it.
   */
  locate?: string;
  /**
   * Frames only: keep a flat group's flats, the group named by its key
   * or one of its sessions, as the Calibration page names it. Unless
   * asked otherwise they come night by night, up to
   * [`MAX_GROUP_FRAMES`] a page.
   */
  group?: string;
};

export type CalibrationGradeFilter = "ok" | "suspect" | "poor" | "ungraded";

export type CalibrationQualityStatus = {
  progress: CalibrationQualityProgress;
  counts: QualityCounts;
};

/**
 * A family's [`model::AlikeRange`] as a light's account names it.
 */
export type AlikeRangeNote = {
  /**
   * The angle of the flats the light's master is built from.
   */
  flats_angle: number;
  low: number;
  high: number;
  /**
   * "101.9–102.2° and 104.2°": the angles at its two ends.
   */
  label: string;
  pairs: number;
  nights: number;
  /**
   * Its pairs were all measured in other groups of the family than the
   * flats', across camera-side dust changes only.
   */
  carried: boolean;
};

/**
 * How a light's rotator angle takes part in matching it to flats.
 *
 * A recorded angle is the rotator's own reading. It is usually right, and
 * it is what [`MatchTolerances::rotation_deg`] compares by default. It can
 * also be wrong for the question a flat asks: a rotator re-homed or a
 * camera re-seated reads the same angle for a different position, and two
 * angles far apart can describe one light path when nothing ahead of the
 * rotator casts a shadow that turns. A host that measured which flats a
 * light's pixels follow — by plate solving it, or by fitting its sky
 * background against each candidate flat set — passes what it measured
 * here, so the stacker's gate follows that measurement rather than
 * refusing the flats it chose on the light's recorded angle.
 *
 * Serialized as `{"basis": "recorded"}`, `{"basis": "measured",
 * "degrees": 82.2}` or `{"basis": "unknown"}`.
 */
export type LightRotation =
  | { "basis": "recorded" }
  | { "basis": "measured", degrees: number, }
  | { "basis": "unknown" };

/**
 * The response family a light's flats come from, when grouping measured
 * it: which family, how it was chosen, and the gate a stack holds the
 * light to for it.
 */
export type FlatFamilyNote = {
  /**
   * The family's key (`model::Family::key`).
   */
  key: string;
  /**
   * Its filter, as the flats name it, and measured angle range: "Ha at
   * 72.6° & 82.2°".
   */
  label: string;
  /**
   * The family its lights pointed to, when that move was not confirmed
   * (`disputed`).
   */
  pointed?: string;
  /**
   * Whether the family has flats at the light's recorded angle.
   */
  at_recorded: boolean;
  /**
   * The light's recorded angle, and how far the rotator's epochs turn
   * it into the family's nearest session.
   */
  light_angle: number;
  shift: number;
  /**
   * The candidates within the angle prior, nearest first, as labels.
   */
  candidates: Array<string>;
  /**
   * How the stacker's gate reads the light's angle: as recorded, or as
   * the angle of the flats its master is built from when measurement
   * gave it flats at another angle (seiza-calibration's
   * `LightRotation`).
   */
  light_rotation: LightRotation;
  /**
   * When those flats lie at another angle inside a span the family's
   * flats measure alike across: the span and its evidence.
   */
  alike_range?: AlikeRangeNote;
} & (
  | { "by": "angle" }
  | { "by": "pixels", lights: number, targets: Array<string>, moved: boolean, corroborated?: string, }
  | { "by": "nearest", undecided: boolean, }
  | { "by": "disputed", lights: number, targets: Array<string>, }
  | { "by": "person" }
);

/**
 * How a light was put on one side of an event.
 */
export type Placement =
  | { "by": "time", side: Side, }
  | { "by": "session", side: Side, start: number, end: number, }
  | { "by": "pixels", side: Side, targets: Array<string>, filters: Array<string>, lights: number, }
  | { "by": "undetermined", session: [number, number] | null, pixels: string | null, }
  | { "by": "person", side: Side, };

/**
 * One measurement that crossed a limit, with the numbers behind it.
 */
export type Finding = {
  /**
   * What was measured.
   */
  code: FindingCode;
  /**
   * [`Grade::Suspect`] or [`Grade::Poor`].
   */
  grade: Grade;
  /**
   * The measured value, in the unit [`Self::code`] names.
   */
  value: number;
  /**
   * The limit it reached.
   */
  limit: number;
  /**
   * What the frame was compared with, in the frame's own sample units,
   * for a check that compares it with other frames: the median level or
   * noise of its peers, the quietest dark's level, or the hot pixel count
   * of its peers. `None` for a check that judges the frame alone, and in
   * findings stored before this field existed.
   */
  reference?: number;
};

/**
 * A coarse map of how light falls across a flat: vignetting, gradients, and
 * broad shadows.
 */
export type IlluminationProfile = {
  /**
   * Cells across.
   */
  columns: number;
  /**
   * Cells down.
   */
  rows: number;
  /**
   * Row-major median of each cell, divided by the median cell so a typical
   * cell reads 1. A cell with no finite samples reads 0.
   */
  response: Array<number>;
};

/**
 * The light cone at the sensor, to size dust shadows and say where the dust
 * sits.
 */
export type Optics = {
  /**
   * Focal ratio at the sensor, with any reducer or extender.
   */
  focal_ratio: number;
  /**
   * Sensor pixel size in micrometres (before binning).
   */
  pixel_size_um: number;
  /**
   * Central obstruction as a fraction of the aperture's diameter; 0 for
   * a refractor.
   */
  obstruction: number;
};

/**
 * Which side of a change something stands on.
 */
export type Side = "before" | "after";

/**
 * How much a rig's flats depend on the rotator angle: same-filter sessions
 * at different angles shot within one flat session window.
 */
export type AngleTerm = {
  pairs: number;
  dust: number;
  broad: number;
};

/**
 * What [`measure_dark`] found in one bias or dark frame. Values are in the
 * frame's own sample units.
 */
export type DarkMeasurement = {
  /**
   * [`super::FRAME_QUALITY_ALGORITHM_VERSION`] when this was measured; 1
   * in a measurement stored before measurements carried a version.
   */
  algorithm_version: number;
  /**
   * Image width in pixels.
   */
  width: number;
  /**
   * Image height in pixels.
   */
  height: number;
  /**
   * Median of every sixteenth sample: the estimator
   * `seiza_stacking::DarkLevel` uses. On whole-number samples it moves in
   * whole steps; [`Self::mean_level`] does not.
   */
  level: number;
  /**
   * Mean of every sample within five pixel spreads of [`Self::level`], so
   * hot pixels and cosmic rays are left out. It follows a drift smaller
   * than one sample step, which the median cannot. Screening compares
   * levels by it. `None` in a measurement made before version 2.
   */
  mean_level?: number;
  /**
   * The spacing of the sample values the camera writes, from the values
   * near the level: 1 for 16-bit data, 16 for 12-bit data written as
   * 16-bit, 4 for 14-bit. `None` when those values are not whole numbers,
   * as in a frame that was scaled or calibrated, and in a measurement made
   * before version 2.
   */
  sample_step?: number;
  /**
   * Normal-equivalent median absolute deviation of those samples around
   * the level. It includes glow and pattern as well as noise.
   */
  sigma: number;
  /**
   * Pixel-scale noise from second differences, along whichever axis is
   * quieter so banding does not inflate it. Outliers are clipped, and the
   * rest give a root mean square, which moves smoothly even on integer
   * samples.
   */
  noise: number;
  /**
   * Robust spread of row means once a slow trend is removed.
   */
  row_banding: number;
  /**
   * Robust spread of column means once a slow trend is removed.
   */
  column_banding: number;
  /**
   * Samples above [`Self::hot_threshold`].
   */
  hot_pixels: number;
  /**
   * The level plus [`DarkMeasureOptions::hot_sigma`] times the noise.
   */
  hot_threshold: number;
};

/**
 * A change as a light's account names it.
 */
export type EventNote = {
  key: string;
  /**
   * The window it happened in, Unix seconds.
   */
  start: number;
  end: number;
  /**
   * Fractions of the background.
   */
  dust: number;
  broad: number;
  camera_side: boolean;
  filters: Array<string>;
  /**
   * "new dust: 2 shadows near (1,460, 3,570)".
   */
  what: string;
  /**
   * A split a person made where the flats measure alike, not a
   * measured change.
   */
  by_hand?: boolean;
};

/**
 * What a finding measured. The name is stable and machine-readable; each
 * variant says what [`Finding::value`] holds.
 */
export type FindingCode = "clipped" | "bright" | "dim" | "illumination" | "features" | "changing_features" | "carried_features" | "level" | "level_excess" | "noise" | "row_banding" | "column_banding" | "hot_pixels";

/**
 * The correction a light's flat master takes: the flats at its angle,
 * from the other side of a change, carried across it by the change's map.
 */
export type FlatCorrection = {
  event: string;
  /**
   * The before and after sessions the map is measured from.
   */
  before_response: string;
  after_response: string;
  /**
   * The side the light is on: `before` divides the flats by the map,
   * `after` multiplies.
   */
  light_side: Side;
  /**
   * Key of the correction, for master and stack identities.
   */
  key: string;
};

/**
 * A flat's measurement, with the light cone its header recorded so its
 * session's dust, found later on the stack, can be placed too. Stored as
 * the measurement's own fields plus `optics`.
 */
export type FlatRecord = {
  optics?: Optics;
  /**
   * [`FLAT_QUALITY_ALGORITHM_VERSION`] when this was measured; 1 when
   * stored without one.
   */
  algorithm_version: number;
  /**
   * Image width in pixels.
   */
  width: number;
  /**
   * Image height in pixels.
   */
  height: number;
  /**
   * The full-scale value the frame was measured against.
   */
  full_scale: number;
  /**
   * Median sample.
   */
  level: number;
  /**
   * Median of each channel: one entry for mono, three for RGB, and four
   * for a CFA frame, one per site of the 2x2 pattern in the order top
   * left, top right, bottom left, bottom right.
   */
  channel_levels: Array<number>;
  /**
   * Share of finite samples within 0.1% of full scale.
   */
  clipped_fraction: number;
  /**
   * Pixel-scale noise of the response, as a fraction of it. A CFA frame
   * is measured on its 2x2 sums.
   */
  noise: number;
  /**
   * How deep a dip had to be to count as a feature in this frame: the
   * larger of the configured depth and the configured multiple of the
   * smoothed noise.
   */
  detection_depth: number;
  /**
   * Coarse illumination map.
   */
  illumination: IlluminationProfile;
  /**
   * Features found, including any beyond the kept list.
   */
  feature_count: number;
  /**
   * Large features (disks, donuts, patches) first, deepest first, then
   * compact and irregular dips, deepest first; at most 100,000.
   */
  features: Array<DustFeature>;
  /**
   * Shadows hanging from the border that are not the image circle's own
   * fall-off: an off-axis guider's prism, a filter holder.
   */
  vignetting: Array<Vignetting>;
};

/**
 * One frame's result: its worst grade and every limit it crossed.
 */
export type FrameVerdict = {
  /**
   * The worst grade among the findings; [`Grade::Ok`] when there are none.
   */
  grade: Grade;
  /**
   * Every limit crossed, in the order the checks ran.
   */
  findings: Array<Finding>;
};

/**
 * How a frame came out of screening, from best to worst.
 */
export type Grade = "ok" | "suspect" | "poor";

/**
 * A frame grade's two limits as a setting stores them, `null` for never.
 */
export type GradeLimits = {
  suspect: number | null;
  poor: number | null;
};

/**
 * A group of one family, as a light's account names it.
 */
export type GroupNote = {
  /**
   * The family's label: "R at 104.0°".
   */
  family: string;
  first_night: string;
  last_night: string;
  sessions: number;
};

/**
 * Which side of a change, or which group, a person put a light on.
 */
export type LightChoice = "before" | "after" | "group";

/**
 * Which layer a value came from.
 */
export type RuleSource = "default" | "global" | "rig";

/**
 * In how many flats of a session a feature shows.
 */
export type SeenIn = {
  /**
   * Flats it shows in.
   */
  frames: number;
  /**
   * Flats looked at.
   */
  of: number;
};

/**
 * What a set of flats would carry into a master built from them, as the
 * master's record stores it under `frame_quality`. The verdict and the
 * feature counts are there only when at least three of the flats are
 * measured, since the set check needs peers.
 */
export type CalibrationFlatSetVerdict = {
  measured_frames: number;
  frames: number;
  /**
   * Seiza's verdict on a master built from every measured flat.
   */
  master?: FrameVerdict;
  steady_features?: number;
  changing_features?: number;
  carried_features?: number;
};

/**
 * A limit the frame crossed, with the numbers behind it.
 */
export type CalibrationFinding = {
  /**
   * In plain words, with its number.
   */
  text: string;
  /**
   * What was measured.
   */
  code: FindingCode;
  /**
   * [`Grade::Suspect`] or [`Grade::Poor`].
   */
  grade: Grade;
  /**
   * The measured value, in the unit [`Self::code`] names.
   */
  value: number;
  /**
   * The limit it reached.
   */
  limit: number;
  /**
   * What the frame was compared with, in the frame's own sample units,
   * for a check that compares it with other frames: the median level or
   * noise of its peers, the quietest dark's level, or the hot pixel count
   * of its peers. `None` for a check that judges the frame alone, and in
   * findings stored before this field existed.
   */
  reference?: number;
};

export type CalibrationKind = "bias" | "dark" | "dark_flat" | "flat";

export type QualityOverride = "use" | "exclude";

/**
 * Which lights a calibration frame may serve, relative to its own capture
 * time: marked around an optical change, so a frame never serves imaging
 * on the other side of it.
 */
export type ValidDirection = "forward" | "backward";

/**
 * What was measured on one frame, as stored.
 */
export type StoredMeasurement =
  | { "type": "dark" } & DarkMeasurement
  | { "type": "flat" } & FlatRecord;

/**
 * One dust shadow. Positions and sizes are in sensor pixels.
 *
 * Construct with [`Default::default`] and set what is known; more fields may
 * be added without a major version.
 */
export type DustFeature = {
  /**
   * Centre column: the centroid of a compact dip, the rim's centre of a
   * disk or donut.
   */
  x: number;
  /**
   * Centre row.
   */
  y: number;
  /**
   * First column the shadow covers.
   */
  left: number;
  /**
   * First row the shadow covers.
   */
  top: number;
  /**
   * Last column the shadow covers.
   */
  right: number;
  /**
   * Last row the shadow covers.
   */
  bottom: number;
  /**
   * Sensor pixels the shadow covers.
   */
  pixels: number;
  /**
   * How much light it takes, as a fraction of the response around it:
   * 0.1 means a tenth less light. A compact dip's deepest point; a disk's
   * or donut's ring, never its bright centre.
   */
  depth: number;
  /**
   * What it looks like.
   */
  shape: DustShape;
  /**
   * Radius: a disk's or donut's rim; for a compact dip, that of a disc of
   * the same area. 0 in measurements made before shapes were reported.
   */
  radius: number;
  /**
   * A donut's hole: the radius of its bright centre as a fraction of
   * [`Self::radius`].
   */
  hole?: number;
  /**
   * How far in front of the sensor the dust sits, in millimetres, from
   * the shadow's diameter and the [`Optics`]; only for disks and donuts
   * measured with optics.
   */
  distance_mm?: number;
  /**
   * In how many of a session's flats it shows, where it was found on the
   * session's stack ([`find_session_dust`]). Dust holds still across
   * flats shot a minute apart; noise does not.
   */
  seen_in?: SeenIn;
};

/**
 * What a dust feature looks like.
 */
export type DustShape = "compact" | "irregular" | "disk" | "donut" | "patch";

/**
 * Which part of the border a vignetting shadow hangs from.
 */
export type Edge = "top" | "bottom" | "left" | "right" | "top_left" | "top_right" | "bottom_left" | "bottom_right";

/**
 * A large, smooth shadow anchored to the border: an off-axis guider's
 * prism, a filter holder, a dew shield. Not dust.
 */
export type Vignetting = {
  /**
   * The edge or corner it hangs from.
   */
  edge: Edge;
  /**
   * Centroid column, sensor pixels.
   */
  x: number;
  /**
   * Centroid row.
   */
  y: number;
  /**
   * Sensor pixels it covers below the vignetting depth.
   */
  area: number;
  /**
   * Its deepest point after smoothing, as a fraction of the response.
   */
  depth: number;
};

/**
 * A person's choice for a light, as its account shows it.
 */
export type ChoiceNote = {
  choice: LightChoice;
  /**
   * The change it is about, as recorded; none for a group.
   */
  change_key?: string;
  /**
   * What it was about, in words.
   */
  label: string;
  chosen_at: number;
  /**
   * Why it does not apply, when it finds nothing to apply to. It stays
   * recorded until a person resets it.
   */
  orphaned?: string;
};

/**
 * Why a light's flats are the ones they are.
 */
export type FlatBasis =
  | { "basis": "nearest" }
  | { "basis": "same_side", event: EventNote, placement: Placement,
    /**
     * Matching flats left out for being on the other side.
     */
    left_out: number, }
  | { "basis": "other_angle", event: EventNote, placement: Placement, rotation: number | null, angle_term: AngleTerm,
    /**
     * The rotation tolerance the stacker must hold this light to so
     * those flats pass: the angle between them and the light, plus the
     * rig's own tolerance. Absent when either angle is unknown.
     */
    rotation_tolerance_deg: number | null, }
  | { "basis": "corrected", event: EventNote, placement: Placement, correction: FlatCorrection, }
  | { "basis": "no_same_side", event: EventNote, placement: Placement, }
  | { "basis": "undetermined", event: EventNote, placement: Placement,
    /**
     * What another change it does stand clear of chose, such as
     * another angle's flats or a correction: its flats and gate are
     * that one's, and the light keeps its Check for this one.
     */
    then?: FlatBasis, }
  | { "basis": "group", group: GroupNote, };

/**
 * One setting that differs from its default for a light, and who set it.
 */
export type RuleNote = {
  /**
   * The setting's name, such as `dark_choice` or `check_old_flats`.
   */
  key: string;
  label: string;
  value: RuleValue;
  /**
   * The value in words.
   */
  text: string;
  source: RuleSource;
};

/**
 * A setting's value as TypeScript describes it: a number, an on or off
 * toggle, a choice's or a check's text, or a grade's two limits. The
 * values themselves stay JSON; this type only declares their shape.
 */
export type RuleValue = number | boolean | string | GradeLimits;

/**
 * One change some of the lights were shot during.
 */
export type FlatBulkChangeOption = {
  key: string;
  /**
   * Its rig, whose clock its window reads on.
   */
  rig_uuid: string;
  start: number;
  end: number;
  what: string;
  camera_side: boolean;
  filters: Array<string>;
  /**
   * Of the named lights, those shot inside its window.
   */
  lights: number;
  /**
   * Of those, the ones a person put before it, and after it.
   */
  chosen_before: number;
  chosen_after: number;
  /**
   * Those lights, by id: what a side for the change is sent for.
   */
  image_ids: Array<number>;
};

/**
 * A camera-side change a person's split or join stands against.
 */
export type FlatGroupConflict = {
  key: string;
  start: number;
  end: number;
  what: string;
  filters: Array<string>;
};

/**
 * What a set of calibration frames spans: how many, the sensor
 * temperatures they were shot at, and the nights. Two frames from one warm
 * night read very differently here from eighty at the set point.
 */
export type CalibrationFrameSpan = {
  frames: number;
  temp_min_c?: number;
  temp_max_c?: number;
  first_night?: string;
  last_night?: string;
  nights: number;
};

/**
 * What one grading pass found.
 */
export type CalibrationGradeOutcome = {
  graded: number;
  ok: number;
  suspect: number;
  poor: number;
  /**
   * Rows whose grade changed this pass.
   */
  changed: number;
};

/**
 * What one measuring pass did.
 */
export type CalibrationMeasureOutcome = {
  /**
   * Frames that needed measuring when the pass began.
   */
  pending: number;
  measured: number;
  refused: number;
  unreadable: number;
};

/**
 * A recorded flat master with sources in a group.
 */
export type FlatGroupMaster = {
  id: string;
  label: string;
  created_at: number;
  sources: number;
  /**
   * Of its sources, how many are this group's.
   */
  in_group: number;
};

export type FlatHistoryState = "recorded" | "pending" | "removed" | "absent" | "conflict" | "superseded";

export type SchedulerFlatHistoryRecord = {
  record_id: string;
  origin_id: string;
  source_name: string;
  state: FlatHistoryState;
  reason: string | null;
  invalidated_at: number | null;
  last_seen: number;
  acknowledged_at: number | null;
  detail: string | null;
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
};

export type CalibrationMasterUsage = {
  channel: string;
  session: number;
  lights: number;
  estimated_pedestal_adu: number | null;
};

/**
 * How many lights of one night and filter a finding holds.
 */
export type CalibrationNightFilterLights = {
  night: string;
  filter: string;
  lights: number;
};

/**
 * What one pass did.
 */
export type FlatGroupPassOutcome = {
  sessions: number;
  measured: number;
  /**
   * Sessions left with flats whose files are away: the caller tries
   * them again later, and a pass reads them once the files are back.
   */
  unreadable: number;
  compared: number;
  evidence: number;
  /**
   * Frames read from disk, flats and lights: none when the catalog's
   * measurements are current.
   */
  frames_read: number;
  /**
   * Imaging sessions in a change's window whose lights the image folders
   * do not hold yet, as before a refresh has seen them.
   */
  lights_missing: number;
  /**
   * Rigs left with work this pass could not do (flats away, lights not
   * found): the caller tries them again later.
   */
  retry: Array<string>;
  /**
   * Whether the pass stopped before its end (`keep_going` said so).
   */
  stopped: boolean;
  /**
   * Imaging sessions and filters whose lights chose their family.
   */
  families: number;
};

/**
 * One project's lights that take a group's flats.
 */
export type FlatGroupProjectLights = {
  project_id: number;
  name: string | null;
  lights: FlatGroupLightCounts;
  /**
   * The lights, by id: sent only when one group is asked for, for the
   * Images filter.
   */
  image_ids?: Array<number>;
  /**
   * Of them, those flagged for their flats (undetermined, or every flat
   * from the other side of a change). Sent as `image_ids` is.
   */
  flagged_ids?: Array<number>;
};

/**
 * A project whose latest stacks use a master.
 */
export type CalibrationMasterProjectUse = {
  project_id: number;
  name: string | null;
};

export type CalibrationRepaired = {
  run: number;
  finished_at: number;
  outcome: CalibrationRepairOutcome;
};

/**
 * The largest differences within one group.
 */
export type FlatWidestDifference = {
  dust_pct: number;
  broad_pct: number;
  /**
   * Pairs of its sessions measured against each other.
   */
  compared: number;
};

/**
 * How a frame came out, for the library listing.
 */
export type CalibrationFrameGrade = {
  /**
   * `ok`, `suspect` or `poor`; absent until graded.
   */
  grade: string | null;
  /**
   * The main finding's code, such as `level_excess` or `noise`.
   */
  grade_code: string | null;
  /**
   * The main finding in plain words, with its number.
   */
  grade_reason: string | null;
  /**
   * A person's choice: `use` or `exclude`.
   */
  quality_override: QualityOverride | null;
};

export type CalibrationFrameSummary = {
  frame_uuid: string;
  rig_uuid: string;
  kind: CalibrationKind;
  source_path: string;
  source_exists: boolean;
  captured_at: number | null;
  camera: string | null;
  width: number | null;
  height: number | null;
  binning_x: number | null;
  binning_y: number | null;
  gain: number | null;
  offset: number | null;
  readout_mode: number | null;
  readout_mode_name: string | null;
  is_master: boolean;
  bayer_pattern: string | null;
  exposure_s: number | null;
  camera_temp: number | null;
  filter: string | null;
  focal_length_mm: number | null;
  /**
   * Rotator angle in degrees at capture, when the rig recorded one.
   */
  rotation: number | null;
  /**
   * User-set validity boundary; absent means both directions.
   */
  valid_direction: ValidDirection | null;
  /**
   * Median level of a raw dark or dark-flat, once measured.
   */
  dark_level: number | null;
  /**
   * Spread of that dark's pixels around the median, measured with it.
   */
  dark_level_sigma: number | null;
  /**
   * The stray-light mark on a dark whose level sits well above its peers.
   */
  stray_light: string | null;
  /**
   * Why the frame stays out of masters and exports, when it does.
   */
  kept_out: string | null;
  /**
   * `ok`, `suspect` or `poor`; absent until graded.
   */
  grade: string | null;
  /**
   * The main finding's code, such as `level_excess` or `noise`.
   */
  grade_code: string | null;
  /**
   * The main finding in plain words, with its number.
   */
  grade_reason: string | null;
  /**
   * A person's choice: `use` or `exclude`.
   */
  quality_override: QualityOverride | null;
};

/**
 * How serious a finding is.
 */
export type CalibrationHealthLevel = "check" | "poor";

/**
 * Which rule a finding comes from.
 */
export type CalibrationHealthCode = "no_library" | "cannot_calibrate" | "thin_dark" | "thin_bias" | "flat_spots" | "old_flats" | "mixed_flats" | "flats_differ" | "suspect_frames" | "short_after_keep_out";

export type CalibrationRigSummary = {
  rig_uuid: string;
  name: string;
  profile_id: string | null;
  /**
   * Every N.I.N.A. profile whose frames went into this rig, so a view
   * can find the rigs of a project from the project's profile.
   */
  profile_ids: Array<string>;
  telescope: string | null;
  camera: string | null;
  frame_count: number;
  bias: number;
  dark: number;
  dark_flat: number;
  flat: number;
  oldest_at: number | null;
  newest_at: number | null;
  /**
   * The rig's clock over time ([`night::clock_runs`]): the clock its
   * frames' and masters' times read on.
   */
  clock: Array<FlatClockRun>;
};

export type CalibrationLibrarySummary = {
  schema_version: number;
  frame_count: number;
  master_count: number;
  rigs: Array<CalibrationRigSummary>;
};

export type CalibrationMutationOutcome = {
  frames_removed: number;
  masters_removed: number;
};

/**
 * A master the library recorded, in the shape the master inspector reads,
 * with what the library knows of it.
 */
export type LibraryCalibrationMaster = {
  id: string;
  kind: CalibrationKind;
  /**
   * Its file name.
   */
  label: string;
  available: boolean;
  unavailable_reason: string | null;
  /**
   * Always empty: a library master belongs to no one stack.
   */
  usages: Array<CalibrationMasterUsage>;
  preview_url: string | null;
  original_preview_url: string | null;
  fits_url: string | null;
  source_count: number | null;
  rejection_method: string | null;
  masked_samples: number | null;
  rejected_samples: number | null;
  minimum_clean_samples: number | null;
  maximum_clean_samples: number | null;
  sources?: CalibrationFrameSpan;
  rig_uuid: string;
  rig_name: string | null;
  created_at: number;
  exposure_s: number | null;
  filter: string | null;
  camera_temp: number | null;
  /**
   * A bias or dark master from fewer frames than the thin limit.
   */
  thin: boolean;
  /**
   * A master from other software, used as it is.
   */
  external: boolean;
  defect_pixels_replaced: number | null;
  /**
   * Seiza's verdict on a flat master's set, as recorded.
   */
  flat_set: CalibrationFlatSetVerdict | null;
  /**
   * What the flat-set check said, when it said something.
   */
  flat_note: string | null;
  /**
   * A flat master the flat-set check set aside for another set.
   */
  set_aside: boolean;
  /**
   * Projects whose latest stacks use it.
   */
  used_by: Array<CalibrationMasterProjectUse>;
};

export type LibraryCalibrationMasters = {
  masters: Array<LibraryCalibrationMaster>;
  notes: Array<string>;
};

/**
 * One frame of a list, with the night and session it belongs to.
 */
export type BrowsedCalibrationFrame = {
  /**
   * `YYYY-MM-DD`; absent when the frame has no capture time.
   */
  night: string | null;
  session: string;
  /**
   * Whether the frame can be shown against its session: a flat in a
   * session of at least [`MIN_COMPARE_FLATS`]. A page of frames sets it
   * too, so a browser stepping into another session knows before it
   * asks for the frame's detail.
   */
  compare: boolean;
  frame_uuid: string;
  rig_uuid: string;
  kind: CalibrationKind;
  source_path: string;
  source_exists: boolean;
  captured_at: number | null;
  camera: string | null;
  width: number | null;
  height: number | null;
  binning_x: number | null;
  binning_y: number | null;
  gain: number | null;
  offset: number | null;
  readout_mode: number | null;
  readout_mode_name: string | null;
  is_master: boolean;
  bayer_pattern: string | null;
  exposure_s: number | null;
  camera_temp: number | null;
  filter: string | null;
  focal_length_mm: number | null;
  /**
   * Rotator angle in degrees at capture, when the rig recorded one.
   */
  rotation: number | null;
  /**
   * User-set validity boundary; absent means both directions.
   */
  valid_direction: ValidDirection | null;
  /**
   * Median level of a raw dark or dark-flat, once measured.
   */
  dark_level: number | null;
  /**
   * Spread of that dark's pixels around the median, measured with it.
   */
  dark_level_sigma: number | null;
  /**
   * The stray-light mark on a dark whose level sits well above its peers.
   */
  stray_light: string | null;
  /**
   * Why the frame stays out of masters and exports, when it does.
   */
  kept_out: string | null;
  /**
   * `ok`, `suspect` or `poor`; absent until graded.
   */
  grade: string | null;
  /**
   * The main finding's code, such as `level_excess` or `noise`.
   */
  grade_code: string | null;
  /**
   * The main finding in plain words, with its number.
   */
  grade_reason: string | null;
  /**
   * A person's choice: `use` or `exclude`.
   */
  quality_override: QualityOverride | null;
};

/**
 * One page of frames.
 */
export type CalibrationFramePage = {
  frames: Array<BrowsedCalibrationFrame>;
  /**
   * Frames the filters keep, across every page.
   */
  total: number;
  page: number;
  per_page: number;
};

/**
 * Frames of one kind from one night and one set of capture settings.
 */
export type CalibrationSession = {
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
  /**
   * Frames the filters keep; the counts below are of these.
   */
  frames: number;
  ok: number;
  suspect: number;
  poor: number;
  ungraded: number;
  kept_out: number;
};

/**
 * Values the filters can take, from the whole library.
 */
export type CalibrationFacets = {
  filters: Array<string>;
  exposures: Array<number>;
  first_night: string | null;
  last_night: string | null;
  temp_min_c: number | null;
  temp_max_c: number | null;
  /**
   * The flats' rotator angles, whole degrees, one per angle.
   */
  rotations: Array<number>;
  /**
   * The codes of the main findings that graded frames suspect or poor,
   * such as `dim`, each once.
   */
  reasons: Array<string>;
};

/**
 * One page of sessions, newest night first.
 */
export type CalibrationSessionPage = {
  sessions: Array<CalibrationSession>;
  total: number;
  page: number;
  per_page: number;
  /**
   * Frames the filters keep, across every session.
   */
  frames: number;
  facets: CalibrationFacets;
  night_boundary_seconds: number;
  /**
   * Asked for the page holding one session: whether the filters keep
   * it. When they do not, this is the first page.
   */
  located?: boolean;
};

/**
 * A calibration rig in a project's scope.
 */
export type CalibrationScopeRig = {
  rig_uuid: string;
  name: string | null;
};

/**
 * The library as one project's lights use it.
 */
export type CalibrationProjectScope = {
  project_id: number;
  /**
   * Lights matched against the library.
   */
  lights: number;
  /**
   * Lights left out: rejected lights never count; these are the ones
   * whose file was not found or whose header could not be read.
   */
  unread: number;
  /**
   * The browser's sessions holding frames the lights use.
   */
  sessions: Array<string>;
  /**
   * Frames in those sessions.
   */
  frames: number;
  /**
   * The recorded masters the lights calibrate with.
   */
  masters: Array<string>;
  /**
   * The calibration rigs of those sessions and masters, by name.
   */
  rigs: Array<CalibrationScopeRig>;
  /**
   * Lights whose headers are still being read; the scope grows as they
   * arrive.
   */
  pending: number;
  /**
   * What the scope was worked out from ([`scope_revision`]), so a view
   * can ask its lists again when it changes.
   */
  revision: string;
  /**
   * Worked out before the latest change; a newer one is on its way.
   */
  refreshing: boolean;
};

/**
 * One number a frame was measured by, beside its session's.
 */
export type CalibrationFrameMetric = {
  key: string;
  value: number;
  /**
   * The median among the other measured frames of its session.
   */
  session: number | null;
};

/**
 * A flat's session dust and the flat's own view of it, in sensor pixels.
 */
export type CalibrationSessionDust = {
  /**
   * Sensor pixels per pixel of the stack the dust was found on.
   */
  bin: number;
  /**
   * Flats the stack combines.
   */
  frames: number;
  /**
   * Each with `seen_in`: in how many of the flats it shows.
   */
  features: Array<DustFeature>;
  vignetting: Array<Vignetting>;
  /**
   * Indices into `features` this flat shows.
   */
  seen: Array<number>;
  /**
   * What this flat holds that the stack does not: not dust.
   */
  transients: Array<DustFeature>;
};

/**
 * Everything the browser shows about one frame.
 */
export type CalibrationFrameDetail = {
  /**
   * What was measured, as stored; a flat keeps its deepest features.
   */
  measurement: StoredMeasurement | null;
  /**
   * Why the frame could not be measured, when it could not.
   */
  measure_error: string | null;
  findings: Array<CalibrationFinding>;
  metrics: Array<CalibrationFrameMetric>;
  /**
   * Frames in its session, and how many of them were measured.
   */
  session_frames: number;
  session_measured: number;
  /**
   * Recorded masters built from this frame.
   */
  masters: number;
  /**
   * A flat's session dust, found on the stack of the session's flats,
   * when the flat grouping pass has measured the session.
   */
  session_dust?: CalibrationSessionDust;
  /**
   * `YYYY-MM-DD`; absent when the frame has no capture time.
   */
  night: string | null;
  session: string;
  /**
   * Whether the frame can be shown against its session: a flat in a
   * session of at least [`MIN_COMPARE_FLATS`]. A page of frames sets it
   * too, so a browser stepping into another session knows before it
   * asks for the frame's detail.
   */
  compare: boolean;
  frame_uuid: string;
  rig_uuid: string;
  kind: CalibrationKind;
  source_path: string;
  source_exists: boolean;
  captured_at: number | null;
  camera: string | null;
  width: number | null;
  height: number | null;
  binning_x: number | null;
  binning_y: number | null;
  gain: number | null;
  offset: number | null;
  readout_mode: number | null;
  readout_mode_name: string | null;
  is_master: boolean;
  bayer_pattern: string | null;
  exposure_s: number | null;
  camera_temp: number | null;
  filter: string | null;
  focal_length_mm: number | null;
  /**
   * Rotator angle in degrees at capture, when the rig recorded one.
   */
  rotation: number | null;
  /**
   * User-set validity boundary; absent means both directions.
   */
  valid_direction: ValidDirection | null;
  /**
   * Median level of a raw dark or dark-flat, once measured.
   */
  dark_level: number | null;
  /**
   * Spread of that dark's pixels around the median, measured with it.
   */
  dark_level_sigma: number | null;
  /**
   * The stray-light mark on a dark whose level sits well above its peers.
   */
  stray_light: string | null;
  /**
   * Why the frame stays out of masters and exports, when it does.
   */
  kept_out: string | null;
  /**
   * `ok`, `suspect` or `poor`; absent until graded.
   */
  grade: string | null;
  /**
   * The main finding's code, such as `level_excess` or `noise`.
   */
  grade_code: string | null;
  /**
   * The main finding in plain words, with its number.
   */
  grade_reason: string | null;
  /**
   * A person's choice: `use` or `exclude`.
   */
  quality_override: QualityOverride | null;
};

/**
 * One project in the Library's list.
 */
export type ProjectCalibrationHealthSummary = {
  project_id: number;
  level: CalibrationHealthLevel | null;
  poor_lights: number;
  check_lights: number;
  checked: number;
  computed_at: number;
};

export type CalibrationHealthList = {
  /**
   * Projects with a current result; one missing has none yet.
   */
  projects: Array<ProjectCalibrationHealthSummary>;
  /**
   * A pass is working out results now.
   */
  running: boolean;
};

/**
 * One finding across a project: its lights, by night and filter.
 */
export type CalibrationHealthFinding = {
  code: CalibrationHealthCode;
  level: CalibrationHealthLevel;
  reason: string;
  lights: number;
  /**
   * Newest night first.
   */
  nights: Array<CalibrationNightFilterLights>;
  /**
   * The lights themselves, so the image views can mark and filter them.
   */
  image_ids: Array<number>;
};

/**
 * One light with a finding, as the image views mark it.
 */
export type CalibrationLightMark = {
  image_id: number;
  /**
   * Its worst finding's level.
   */
  level: CalibrationHealthLevel;
  /**
   * Every rule that found something in it.
   */
  codes: Array<CalibrationHealthCode>;
};

export type CalibrationLightMarks = {
  /**
   * Lights with a finding, by id. A light not listed has none, or its
   * project has no result yet.
   */
  lights: Array<CalibrationLightMark>;
  /**
   * Projects whose result came before a change: a light rejected or
   * imported, or the library changed. The next pass replaces it.
   */
  stale_projects: Array<number>;
  /**
   * A pass is working out results now.
   */
  running: boolean;
};

/**
 * How well the library calibrates one project.
 */
export type ProjectCalibrationHealth = {
  project_id: number;
  /**
   * The worst finding's level; absent when nothing was found.
   */
  level: CalibrationHealthLevel | null;
  /**
   * Lights read and matched.
   */
  checked: number;
  /**
   * Lights whose file was not found or could not be read.
   */
  missing_files: number;
  /**
   * Lights with at least one poor finding.
   */
  poor_lights: number;
  /**
   * Lights whose worst finding is one to check.
   */
  check_lights: number;
  /**
   * Poor findings first.
   */
  findings: Array<CalibrationHealthFinding>;
};

export type ProjectCalibrationHealthResponse = {
  /**
   * Absent until a pass has judged the project as it is now.
   */
  health: ProjectCalibrationHealth | null;
  computed_at: number | null;
  running: boolean;
};

/**
 * One row of a twin group.
 */
export type CalibrationTwinMember = {
  frame_uuid: string;
  source_path: string;
  /**
   * Whether the row's file is on disk.
   */
  exists: boolean;
  /**
   * Whether this is the row the repair keeps.
   */
  keep: boolean;
};

/**
 * Rows that record one exposure, and what the repair makes of them.
 */
export type CalibrationTwinGroup = {
  kind: CalibrationKind;
  captured_at: number | null;
  file_name: string;
  rig_uuid: string;
  rig_name: string | null;
  /**
   * The row kept: the oldest.
   */
  keep: string;
  /**
   * Its file after the repair: its own, or a live twin's when its own is
   * gone.
   */
  path: string;
  /**
   * Whether the kept row moves to a twin's file.
   */
  repointed: boolean;
  /**
   * Whether more than one of the files is on disk.
   */
  physical: boolean;
  /**
   * The oldest first.
   */
  members: Array<CalibrationTwinMember>;
};

/**
 * A generated master the repair removes, so it is built again.
 */
export type CalibrationInvalidatedMaster = {
  master_uuid: string;
  kind: string;
  source_count: number;
  created_at: number;
  /**
   * Whether it cites a row the repair removes or moves to another file
   * itself, rather than being built on a master that does.
   */
  direct: boolean;
  /**
   * Whether it took more than one copy of an exposure: it averaged that
   * exposure twice.
   */
  doubled: boolean;
};

/**
 * What [`plan_repair`] found, and what applying it would do.
 */
export type CalibrationDuplicateReport = {
  groups: Array<CalibrationTwinGroup>;
  /**
   * Rows deleted, merged into the row kept.
   */
  rows_removed: number;
  /**
   * Rows whose file is gone that the repair settles: merged into a live
   * twin, or kept and moved to its file.
   */
  missing_rows: number;
  /**
   * Extra rows whose file is a second copy on disk.
   */
  physical_rows: number;
  /**
   * Kept rows that move to a twin's file.
   */
  repointed: number;
  masters: Array<CalibrationInvalidatedMaster>;
  /**
   * Hands the plan to [`apply_repair`]. A change to the rows that could
   * be duplicates, or to which of their files are there, gives another;
   * a change elsewhere in the catalog does not.
   */
  token: string;
};

/**
 * What a repair did.
 */
export type CalibrationRepairOutcome = {
  groups: number;
  rows_removed: number;
  repointed: number;
  masters_removed: number;
};

/**
 * How the plan a repair found differs from the one previewed.
 */
export type CalibrationPlanChange = {
  groups_before: number;
  groups_after: number;
  rows_before: number;
  rows_after: number;
  /**
   * Exposures the new plan repairs that the preview did not, by file
   * name, at most [`CHANGE_NAMES`].
   */
  added: Array<string>;
  added_count: number;
  /**
   * Exposures the preview repaired that the new plan leaves.
   */
  dropped: Array<string>;
  dropped_count: number;
  /**
   * Exposures in both whose rows or files differ.
   */
  altered: Array<string>;
  altered_count: number;
};

/**
 * Where a catalog's duplicate check or repair stands.
 */
export type CalibrationDuplicateStatus = {
  /**
   * `idle` before the first run, `running`, then `done`, `stopped` or
   * `failed`.
   */
  state: 'idle' | 'running' | 'done' | 'stopped' | 'failed';
  /**
   * What the run is, as pages and the header name it: `Checking for
   * duplicates` or `Repairing duplicates`.
   */
  title: string;
  /**
   * The run's stage and count, such as `Merging 37 of 203`.
   */
  label: string;
  /**
   * 0–100 for the run's stage, or `None` before its size is known.
   */
  percent: number | null;
  /**
   * `check` or `repair`: what runs, or ran last.
   */
  action: 'check' | 'repair' | null;
  /**
   * [`STAGE_FILES`], [`STAGE_COPIES`] or [`STAGE_MERGING`], while it runs.
   */
  stage: string | null;
  done: number;
  total: number;
  /**
   * Counts up with each run, so a page knows which result is its own.
   */
  run: number;
  started_at: number | null;
  finished_at: number | null;
  /**
   * The latest plan, with the token a repair takes. A repair that
   * applied leaves none, until the next check.
   */
  report: CalibrationDuplicateReport | null;
  /**
   * When that plan was made, Unix seconds.
   */
  checked_at: number | null;
  /**
   * What the last repair that applied did, and its run.
   */
  repaired: CalibrationRepaired | null;
  /**
   * A repair that found the plan changed since its preview: what
   * changed. `report` is the new plan.
   */
  changed: CalibrationPlanChange | null;
  error: string | null;
  /**
   * `interactive` or `background`, while it runs.
   */
  priority: 'interactive' | 'background' | null;
  /**
   * What a person started that a background check waits for, while it
   * does.
   */
  waiting_for: string | null;
  /**
   * Whether the catalog's calibration rows changed since the plan was
   * made. Worked out by the status route.
   */
  stale: boolean;
};

/**
 * How one project's lights are covered by the calibration library: what
 * matches, how old it is, and whether each night has its own flats.
 */
export type ProjectCalibrationReport = {
  /**
   * One entry per night of lights, newest first.
   */
  nights: Array<CalibrationNightReport>;
  /**
   * Library-wide matching summary per kind, across every light
   * configuration the project uses.
   */
  kinds: Array<CalibrationKindSummary>;
  warnings: Array<string>;
  /**
   * Lights whose file was not found in the image directories; the
   * report is built from the lights that resolve.
   */
  lights_missing_files: number;
  /**
   * The project's rejected lights. The report leaves them out unless it
   * was asked to include them.
   */
  rejected_lights: number;
  /**
   * Whether the report counts the rejected lights.
   */
  rejected_included: boolean;
  /**
   * Where this catalog's nights split, in seconds after 00:00 UTC, so a
   * link can open one night's lights.
   */
  night_boundary_seconds: number;
};

export type CalibrationKindSummary = {
  /**
   * `bias`, `dark`, `dark_flat`, or `flat`.
   */
  kind: string;
  /**
   * Distinct matching frames across the whole project.
   */
  matching_frames: number;
  /**
   * Distinct capture days those frames span (night-of, newest first).
   */
  sessions: Array<string>;
  newest_at: number | null;
  oldest_at: number | null;
};

export type CalibrationNightReport = {
  /**
   * The imaging night (the date twelve hours before the exposures, so a
   * session spanning midnight stays one night).
   */
  night: string;
  lights: number;
  filters: Array<CalibrationNightFilter>;
};

export type CalibrationNightFilter = {
  filter: string;
  lights: number;
  bias_frames: number;
  dark_frames: number;
  /**
   * Nearest matching dark's distance from this night, in days.
   */
  dark_age_days: number | null;
  /**
   * What a dark master would build from: its frames, and the nights they
   * span. `dark_frames` counts every matching dark within reach.
   */
  dark_master_frames: number;
  dark_master_nights: number;
  dark_flat_frames: number;
  flat_frames: number;
  /**
   * The imaging night of the nearest flat that would feed the master.
   */
  flat_session: string | null;
  /**
   * That flat's elapsed distance from the representative light, in days.
   */
  flat_age_days: number | null;
  /**
   * Whether a contributing flat is within 24 hours of the representative light.
   */
  nightly_flats: boolean;
  /**
   * Kinds with no matching frames at all for this configuration.
   */
  missing: Array<string>;
  /**
   * With no flat matching, the flat that would have but for the rotator
   * angle: the nearest such angle, and how far it is off.
   */
  flat_near_miss: CalibrationFlatNearMiss | null;
  /**
   * Raw flats nearer this night than the ones it would use, nearest first,
   * and why a stack leaves them out. Empty with nightly flats.
   */
  flats_not_used: Array<CalibrationFlatsNotUsed>;
  /**
   * Masters from other software for this camera and sensor (and, for a
   * flat, this filter): which this night would use, and why the others
   * do not match.
   */
  external_masters: Array<CalibrationExternalMaster>;
  /**
   * Why this night's lights cannot be calibrated properly, when they
   * cannot (see [`calibration_gap`]).
   */
  cannot_calibrate: string | null;
};

/**
 * One light a stack would leave out because it cannot be calibrated.
 */
export type UncalibratedLight = {
  image_id: number;
  filter: string;
  night: string;
  reason: string;
};

/**
 * Every light of a project that cannot be calibrated, ready to reject.
 */
export type ProjectCalibrationGaps = {
  lights: Array<UncalibratedLight>;
  /**
   * Lights read, rejected ones aside.
   */
  checked: number;
  /**
   * Lights whose file was not found, so could not be read.
   */
  missing_files: number;
  /**
   * Identifies this exact list, so rejecting it can refuse a list that
   * changed after it was shown.
   */
  digest: string;
  /**
   * Where this catalog's nights split, in seconds after 00:00 UTC, so a
   * link can open one night's lights.
   */
  night_boundary_seconds: number;
};

/**
 * A flat refused only for its rotator angle.
 */
export type CalibrationFlatNearMiss = {
  filter: string | null;
  flat_rotation_deg: number;
  light_rotation_deg: number;
  /**
   * The smaller way round between the two angles.
   */
  off_by_deg: number;
  /**
   * The largest difference matching accepts.
   */
  tolerance_deg: number;
  /**
   * The night those flats were shot, and how many share that angle.
   */
  session: string | null;
  frames: number;
};

/**
 * Raw flats from one night that a light does not use, and the reason.
 */
export type CalibrationFlatsNotUsed = {
  night: string;
  frames: number;
  reason: string;
};

/**
 * One master built by other software, against one night's lights.
 */
export type CalibrationExternalMaster = {
  /**
   * `bias`, `dark` or `flat`.
   */
  kind: 'bias' | 'dark' | 'flat';
  file: string;
  /**
   * It matches these lights.
   */
  matches: boolean;
  /**
   * A stack would calibrate with it, under the external-master setting.
   */
  used: boolean;
  /**
   * Why it does not match, in the readings that disagree.
   */
  reason: string | null;
};

export type SchedulerFlatHistoryPage = {
  records: Array<SchedulerFlatHistoryRecord>;
  total: number;
};

export type FlatGroupsView = {
  /**
   * Whether this catalog keeps flat grouping's tables at all.
   */
  available: boolean;
  rigs: Array<FlatGroupsRig>;
};

export type FlatGroupsRig = {
  rig_uuid: string;
  name: string;
  /**
   * Whether this rig's flats are grouped by measurement.
   */
  measured: boolean;
  dust_limit_pct: number;
  pattern_limit_pct: number;
  /**
   * The flat-group settings this rig sets for itself; the rest it
   * inherits from the global ones.
   */
  own_limits: Array<string>;
  angle_term: FlatPairDifference | null;
  angle_pairs: number;
  /**
   * The rig's clock over time ([`psf_stacking::calibration::night::clock_runs`]):
   * its times are shown on it, and on the viewer's clock when it is
   * empty.
   */
  clock: Array<FlatClockRun>;
  /**
   * Newest first.
   */
  events: Array<FlatChangeEvent>;
  families: Array<FlatFamily>;
  unmeasured: Array<FlatUnmeasuredSession>;
  /**
   * A person's splits and joins that find nothing to apply to now.
   */
  orphaned: Array<FlatGroupOverride>;
};

/**
 * A person's split or join, as the view shows it.
 */
export type FlatGroupOverride = {
  /**
   * `split` or `join`.
   */
  choice: 'split' | 'join' | null;
  /**
   * The edge in words when it was made.
   */
  label: string;
  chosen_at: number;
  /**
   * The recorded edge: what a reset names.
   */
  anchor_frame: string;
  /**
   * In force: whether the measurements alone group the same.
   */
  agrees: boolean | null;
  /**
   * Why it no longer applies, when its flats are gone or no longer one
   * family. It stays until a person resets it.
   */
  orphaned: string | null;
  /**
   * A camera-side change it stands against; both stay in force.
   */
  conflict: FlatGroupConflict | null;
};

/**
 * From when a rig's clock kept an offset: the time of the first frame
 * that recorded it, and the offset in seconds ahead of UTC.
 */
export type FlatClockRun = {
  from: number;
  offset_seconds: number;
};

export type FlatPairDifference = {
  dust_pct: number;
  broad_pct: number;
};

export type FlatUnmeasuredSession = {
  night: string;
  filter: string | null;
  rotation: number | null;
  frames: number;
  reason: string;
  /**
   * The Calibration page's sessions that hold its flats.
   */
  sessions: Array<string>;
};

/**
 * Every spot of a split or change, counted before the list is cut to
 * [`LISTED_SPOTS`]: so a count reads the whole comparison, not the list.
 */
export type FlatSpotTotals = {
  /**
   * Spots that count: not moved within focus travel.
   */
  counted: number;
  /**
   * Dust both sessions hold that moved no further than focus travel
   * explains: drawn, not counted.
   */
  within_tolerance: number;
  /**
   * Of those that count, by `new`, `gone` or `moved`, and by shape.
   */
  by_kind: { [key in string]: number };
  by_shape: { [key in string]: number };
  /**
   * How many `spots` lists, of every spot.
   */
  listed: number;
};

export type FlatChangeEvent = {
  key: string;
  start: number;
  end: number;
  what: string;
  dust_pct: number;
  broad_pct: number;
  vignetting_pct: number;
  vignetting: Array<FlatVignettingChange>;
  camera_side: boolean;
  filters: Array<string>;
  rotations: Array<number | null>;
  /**
   * The deepest [`LISTED_SPOTS`] spots, and every spot counted.
   */
  spots: Array<FlatSpot>;
  spot_totals: FlatSpotTotals;
  /**
   * A before and an after session to compare.
   */
  before_response: string;
  after_response: string;
  /**
   * The window is shorter than one flat run: the change landed between
   * one twilight's flats, or two changes met there.
   */
  within_flat_run: boolean;
};

/**
 * One change of dust between two sessions, in sensor pixels: enough to
 * draw it at its shape and size.
 */
export type FlatSpot = {
  kind: 'new' | 'gone' | 'moved';
  darker: boolean;
  x: number;
  y: number;
  /**
   * A disk's or donut's rim; a spot's or patch's, of a disc of its area.
   */
  radius: number;
  peak_pct: number;
  /**
   * `compact`, `irregular`, `disk`, `donut` or `patch`.
   */
  shape: DustShape;
  /**
   * A donut's hole, as a fraction of `radius`.
   */
  hole: number | null;
  /**
   * Left, top, right, bottom.
   */
  bounds: [number, number, number, number];
  /**
   * Dust both sessions hold that moved no further than focus travel
   * explains: drawn, not counted.
   */
  within_tolerance: boolean;
  offset_px: number | null;
};

/**
 * A change of vignetting between two sessions: where, and how deep.
 */
export type FlatVignettingChange = {
  edge: Edge;
  darker: boolean;
  x: number;
  y: number;
  area: number;
  depth_pct: number;
};

export type FlatFamily = {
  key: string;
  filter: string | null;
  /**
   * The middle angle of its largest rotation cluster.
   */
  rotation: number | null;
  /**
   * Its measured angle range: the recorded angles of each rotation
   * cluster that measured alike and joined it.
   */
  angles: Array<{ low: number; high: number }>;
  /**
   * That range in words: "100.1–104.4°", "72.6° & 82.2°", "no angle".
   */
  angle_label: string;
  /**
   * Newest first; `splits[i]` lies between `groups[i + 1]` and
   * `groups[i]`.
   */
  groups: Array<FlatGroup>;
  splits: Array<FlatSplit>;
  /**
   * Measured splits a person joined, newest first: each lies inside a
   * group now, between `before_response` and `after_response`.
   */
  joins: Array<FlatSplit>;
};

export type FlatGroup = {
  /**
   * A name for the group that outlives a regroup where it can
   * ([`group_key`]). Any member session finds the group again.
   */
  key: string;
  first_night: string;
  last_night: string;
  frames: number;
  /**
   * Newest first.
   */
  sessions: Array<FlatSession>;
  /**
   * Why they share a group: each session against the next in time, and
   * the pairs that differ most in dust and in light pattern, oldest
   * first. One per neighbour, so a long group stays small.
   */
  pairs: Array<FlatMemberPair>;
  /**
   * The most any two of its sessions measured apart, over every pair
   * measured, with how many were.
   */
  widest: FlatWidestDifference | null;
};

/**
 * Two sessions of one group measured against each other.
 */
export type FlatMemberPair = {
  earlier_response: string;
  later_response: string;
  earlier_night: string;
  later_night: string;
  dust_pct: number;
  broad_pct: number;
};

/**
 * Lights by how their flats were chosen.
 */
export type FlatGroupLightCounts = {
  total: number;
  /**
   * The nearest flats, or its own side of each change.
   */
  own: number;
  /**
   * None at its angle on its side: this group's flats at another angle.
   */
  other_angle: number;
  /**
   * Carried across a change by the change's map.
   */
  corrected: number;
  /**
   * Shot during a change, side unknown: the nearest flats, flagged.
   */
  undetermined: number;
  /**
   * Every flat from the other side of a change, flagged.
   */
  no_same_side: number;
  /**
   * A person chose this group's flats for it.
   */
  chosen: number;
};

export type FlatGroupUse = {
  /**
   * The group's key, as the flat-groups view gives it.
   */
  key: string;
  masters: Array<FlatGroupMaster>;
  lights: FlatGroupLightCounts;
  projects: Array<FlatGroupProjectLights>;
};

export type FlatGroupUseView = {
  /**
   * False until the first answer is worked out: nothing below is known.
   */
  computed: boolean;
  /**
   * Groups something uses; a group not listed feeds nothing.
   */
  groups: Array<FlatGroupUse>;
  /**
   * Lights matched.
   */
  lights: number;
  /**
   * Lights the calibration check has not read yet.
   */
  pending: number;
  /**
   * Lights whose file was not found or whose header could not be read.
   */
  unread: number;
  /**
   * A newer answer is being worked out; this one is the last kept.
   */
  refreshing: boolean;
  /**
   * Why the last attempt at the current answer failed. Another is made
   * after a growing wait, not on every request.
   */
  error?: string;
  /**
   * Asked for one group: whether the key names a group the flat groups
   * hold now, by its own key or one of its sessions. Absent when no
   * group was asked for, or nothing is known yet.
   */
  group_found?: boolean;
  /**
   * The key of the group `group` names, when it is found.
   */
  group_key?: string;
};

/**
 * Where one of the Calibration page's flat sessions would sit among the
 * flat groups, measured or not (its flats all kept out, say): the family
 * it would join, by the settings part of the family's key, and its night
 * and angle.
 */
export type FlatSessionPlace = {
  rig_uuid: string | null;
  /**
   * The family's settings: a [`FamilyView::key`] begins with it and `:`.
   */
  family_key: string | null;
  night: string | null;
  rotation: number | null;
};

export type FlatSession = {
  response_key: string;
  night: string;
  first: number;
  last: number;
  /**
   * Flats in use in the session, and how many the response combines.
   */
  frames: number;
  combined: number;
  noise_pct: number | null;
  /**
   * The response grid: sensor pixels binned by `bin` into
   * `width` × `height`. Spots are in sensor pixels.
   */
  bin: number | null;
  width: number | null;
  height: number | null;
  /**
   * Against the session before it in its family.
   */
  previous: FlatPairDifference | null;
  /**
   * The Calibration page's sessions that hold its flats, so the Frames
   * view can mark them with their group.
   */
  sessions: Array<string>;
};

export type FlatSplit = {
  before_response: string;
  after_response: string;
  before_night: string;
  after_night: string;
  start: number;
  end: number;
  dust_pct: number | null;
  broad_pct: number | null;
  /**
   * The deepest change of vignetting, when the pair was compared, and
   * the changes.
   */
  vignetting_pct: number | null;
  vignetting: Array<FlatVignettingChange>;
  /**
   * Why, in words, with the values and the limits.
   */
  reason: string;
  /**
   * The change event this split belongs to.
   */
  event_key: string | null;
  /**
   * The deepest [`LISTED_SPOTS`] spots, and every spot counted.
   */
  spots: Array<FlatSpot>;
  spot_totals: FlatSpotTotals;
  /**
   * Set when a person's choice made it (`split`, where the nights
   * measure alike) or undid it (`joined`, a measured split inside a
   * group now). The numbers above are the measurements either way.
   */
  by_hand: 'split' | 'joined' | null;
  /**
   * The person's split or join at this edge, when there is one.
   */
  choice: FlatGroupOverride | null;
};

export type FlatLightChoiceOptions = {
  changes: Array<FlatBulkChangeOption>;
  /**
   * Named lights with any choice in force.
   */
  with_choices: number;
  /**
   * Named lights without a GUID.
   */
  without_guid: number;
};

/**
 * Where a catalog's grading stands, for the progress route.
 */
export type CalibrationQualityProgress = {
  running: boolean;
  /**
   * `measuring`, `waiting` while interactive work runs, or `grading`.
   */
  stage: string | null;
  /**
   * Frames the running or last pass set out to measure.
   */
  to_measure: number;
  /**
   * Of those, how many it has read so far.
   */
  done: number;
  /**
   * Workers leased from the background budget.
   */
  workers: number;
  started_at: number | null;
  finished_at: number | null;
  /**
   * What the last finished pass measured and graded.
   */
  last_measured: CalibrationMeasureOutcome | null;
  last_graded: CalibrationGradeOutcome | null;
  /**
   * Why the last pass stopped early, if it did.
   */
  last_error: string | null;
};

/**
 * What one pass of [`backfill_frame_sites`] did.
 */
export type FrameSitesOutcome = {
  /**
   * Frames whose site had not been read when the pass began, or whose
   * file was away a week or more ago.
   */
  pending: number;
  /**
   * Of those, how many the pass handled.
   */
  done: number;
  /**
   * Frames that named a longitude.
   */
  located: number;
  /**
   * Frames that named only the computer's clock.
   */
  clocked: number;
  /**
   * Frames read that name neither.
   */
  unplaced: number;
  /**
   * Frames whose file was away while others were read; read again a
   * week later, or when an import brings them.
   */
  unreadable: number;
  /**
   * No file the pass tried could be read, as when the volume is not
   * mounted: nothing was marked, to be tried again.
   */
  volume_away: boolean;
  /**
   * The pass ended early on an error it could not get past, such as a
   * catalog too busy to commit; what it committed before stays.
   */
  error: string | null;
  /**
   * The rigs some frame of which found a site, whose nights may now
   * split elsewhere.
   */
  placed: Array<string>;
};

/**
 * Where a catalog's frame-sites job stands, for the job line.
 */
export type FrameSitesStatus = {
  /**
   * `idle`; `queued` while requests settle or a retry waits; `running`;
   * or `paused` while a person paused the job.
   */
  state: 'idle' | 'queued' | 'running' | 'paused';
  /**
   * The pass's progress in words, such as `Reading frame sites · 812 of
   * 1,867 frames`, as pages and the header show it.
   */
  label: string;
  /**
   * Whether a pass found frames to read and reads them: what the job
   * line shows.
   */
  active: boolean;
  done: number;
  total: number;
  /**
   * While a pass runs, frames came since it began: another pass reads
   * them after this one.
   */
  next_pass: boolean;
  /**
   * What a person started that the pass waits for, while it does.
   */
  waiting_for: string | null;
  /**
   * When the next retry is due, Unix seconds.
   */
  retry_at: number | null;
  started_at: number | null;
  finished_at: number | null;
  /**
   * What the last finished pass did.
   */
  last: FrameSitesOutcome | null;
  last_error: string | null;
};

/**
 * Where a catalog's flat measuring stands, for the job line and the page.
 */
export type FlatMeasureStatus = {
  /**
   * `idle`; `queued` while requests settle, grading runs or a retry
   * waits; `running`; or `paused` while a person paused the job.
   */
  state: 'idle' | 'queued' | 'running' | 'paused';
  /**
   * The pass's step in words, such as `Measuring flats · 12 of 40
   * sessions`, as pages and the header show it.
   */
  label: string;
  /**
   * Whether a pass found work and is doing it: what the job line shows.
   * A pass with nothing to read never turns active.
   */
  active: boolean;
  /**
   * The rig being measured.
   */
  rig_uuid: string | null;
  rig_name: string | null;
  /**
   * [`flat_groups::job::STAGE_MEASURING`] and the stages after it.
   */
  stage: string | null;
  done: number;
  total: number;
  /**
   * Rigs whose work waits or runs; `*` for every rig.
   */
  rigs: Array<string>;
  /**
   * Rigs the running pass checks after this one; some may turn out to
   * have nothing to measure.
   */
  rigs_after: number;
  /**
   * While a pass runs, the rigs asked for since it began, or whose retry
   * is due by now, which the next pass takes; `*` for every rig.
   */
  next_pass: Array<string>;
  /**
   * When the next retry is due, Unix seconds.
   */
  retry_at: number | null;
  /**
   * `background` or `viewed`, while running.
   */
  priority: 'background' | 'viewed' | null;
  /**
   * What a person started that the pass waits for, while it does: the
   * job line lists it as waiting.
   */
  waiting_for: string | null;
  workers: number;
  started_at: number | null;
  finished_at: number | null;
  /**
   * What the last finished pass did.
   */
  last: FlatGroupPassOutcome | null;
  last_error: string | null;
};
