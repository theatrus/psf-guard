// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

import type { ResolvedTiming, TimingValues } from './planner';

import type { ForecastProvider, ForecastHour } from './weather';

/**
 * Which runtime picks the rig's work on the night.
 */
export type NightRuntime = "target_scheduler" | "director";

export type ScheduleRuntimeChoice = "auto" | "target_scheduler" | "director";

/**
 * How faithfully a Target Scheduler schedule follows Target Scheduler.
 */
export type ScheduleFidelity = "estimate" | "target_scheduler_preview";

export type NightPlanAssumptions = {
  /**
   * Sun altitude below which a summary counts the sky dark.
   */
  dark_below_degrees: number;
  /**
   * Seconds of download each exposure adds when no scope sets a rig's;
   * each rig's own timings are in its `timing`.
   */
  overhead_seconds_per_exposure: number;
  sample_minutes: number;
};

/**
 * The limits a plan's hours were counted with: the rig's and the
 * project's, the tighter of each, as Target Scheduler applies them.
 */
export type NightPlanLimits = {
  minimum_altitude_degrees: number;
  maximum_altitude_degrees: number;
  horizon_offset_degrees: number;
  custom_horizon: boolean;
  meridian_window_minutes: number;
  meridian_exclusion: MeridianExclusion;
};

export type NightPlanTarget = {
  target_id: number;
  name: string;
  position: DirectorSkyPosition;
  /**
   * Frames still owed over the target's enabled exposure plans.
   */
  frames_owed: number;
  /**
   * Those frames' exposure and overhead time.
   */
  hours_owed: number;
  filters: Array<string>;
};

export type NightPlanProject = {
  /**
   * The Target Scheduler project.
   */
  project_id: number;
  guid: string | null;
  name: string;
  priority: NightPlanPriority;
  limits: NightPlanLimits;
  targets: Array<NightPlanTarget>;
};

/**
 * The Moon's altitude at even steps from `start_ms`.
 */
export type MoonAltitudes = {
  start_ms: number;
  step_ms: number;
  /**
   * Degrees, to a tenth.
   */
  degrees: Array<number>;
};

export type NightTargetHours = {
  project_id: number;
  target_id: number;
  /**
   * Dark hours inside the limits.
   */
  hours_up: number;
  /**
   * The same, inside the night's availability.
   */
  hours_up_available: number;
  /**
   * Of those, the hours no owed filter's Moon rules allow.
   */
  hours_moon_blocked: number;
  max_altitude_degrees: number;
  transit_ms: number | null;
};

/**
 * What the rig owes against what the night offers. A rough measure: the
 * targets' usable hours overlap, which only a schedule sorts out.
 */
export type NightLoad = {
  /**
   * Owed hours that fit the night: each target's owed time, up to the
   * hours it is up, available and allowed by the Moon.
   */
  demand_hours: number;
  available_hours: number;
  idle_hours: number;
  overbooked_hours: number;
};

export type RigNight = {
  date: NightDate;
  noon_ms: number;
  dusk_ms: number | null;
  dawn_ms: number | null;
  dark_hours: number;
  available_dark_hours: number;
  availability: NightAvailabilityView;
  moon_illumination: number;
  moon_hours_up_in_dark: number;
  /**
   * The Moon's altitude from noon to noon, for its rise and set.
   */
  moon_altitudes: MoonAltitudes;
  targets: Array<NightTargetHours>;
  load: NightLoad;
  /**
   * The forecast's cloud cover through the night; empty without one.
   */
  clouds: Array<ForecastHour>;
  /**
   * How many overrides a Director rig has for the night; 0 on any other
   * rig.
   */
  override_count: number;
};

/**
 * A night's overrides as a schedule applied them.
 */
export type AppliedNightOverrides = {
  /**
   * The stored list's revision; `None` for an unsaved draft.
   */
  revision: number | null;
  entries: Array<NightOverride>;
  /**
   * Whether this is the request's unsaved draft rather than the stored
   * list.
   */
  draft: boolean;
};

export type ScheduledNight = {
  date: NightDate;
  /**
   * The Director rig's overrides the night was planned with.
   */
  overrides?: AppliedNightOverrides;
  start_ms: number;
  end_ms: number;
  blocks: Array<ScheduleBlock>;
  gaps: Array<ScheduleGap>;
  frames: number;
  exposure_hours: number;
  /**
   * Set when the planner could not plan the night: no sunset or sunrise.
   */
  note: string | null;
};

/**
 * A goal of a Director schedule, by the ids its blocks use and the GUIDs
 * an override names it by.
 */
export type DirectorScheduleGoal = {
  goal_id: string;
  /**
   * The plan, as overrides and plan orders name it.
   */
  plan_id: string;
  plan_name: string;
  target_guid: string;
  exposureplan_guid: string;
  /**
   * The rig database's rows, as the schedule's blocks name them.
   */
  project_id: number;
  target_id: number;
  exposure_plan_id: number;
  target_name: string;
  filter: string | null;
};

export type ScheduleAssumptions = {
  /**
   * The Target Scheduler release the emulation follows.
   */
  target_scheduler_version: string | null;
  fidelity: ScheduleFidelity;
  overheads: ScheduleOverheads | null;
  /**
   * How planned frames count against a goal: `plan_rate`, each plan's
   * acceptance so far, or `grader`, every frame when the project grades.
   */
  acceptance: string;
  /**
   * Minutes east of UTC the planner's days follow.
   */
  utc_offset_minutes: number;
};

export type NightSchedule = {
  /**
   * The runtime the schedule follows.
   */
  runtime: NightRuntime;
  /**
   * One per scheduled night, in order, starting with the first.
   */
  nights: Array<ScheduledNight>;
  /**
   * Each exposure plan's frames over the scheduled nights, and the night
   * it completes.
   */
  progress: Array<SchedulePlanProgress>;
  assumptions: ScheduleAssumptions;
  /**
   * A Director schedule's goals, so an override can name what a block
   * runs. Empty for Target Scheduler.
   */
  goals?: Array<DirectorScheduleGoal>;
};

export type MarkRevisions = {
  rig: number;
  site: number | null;
};

export type RigNights = {
  rig: DirectorIdentity;
  catalog_slug: string;
  catalog_name: string;
  /**
   * The planning site the rig names, whose marks it shares.
   */
  planning_site: DirectorIdentity | null;
  location: DirectorSite;
  runtime: NightRuntime;
  /**
   * The N.I.N.A. profile planned in the rig's database.
   */
  profile_id: string | null;
  plans: Array<NightPlanProject>;
  nights: Array<RigNight>;
  /**
   * What the rig would shoot, night by night, when schedules were asked
   * for.
   */
  schedule: NightSchedule | null;
  /**
   * Revisions to send back with a mark: the rig's own, and its site's.
   */
  mark_revisions: MarkRevisions;
  /**
   * The cloud forecast the rig's planning site takes, if it takes one.
   */
  forecast: RigForecast | null;
  /**
   * The planning site's IANA time zone, in which marks and overrides are
   * entered and shown; `None` uses the browser's.
   */
  time_zone: string | null;
  /**
   * Every project of the planned profile, in any state, as the rig's
   * database holds it, for the night's Target Scheduler controls.
   */
  ts_projects?: Array<TsProject>;
  /**
   * Where saving those controls writes, or why it cannot.
   */
  ts_save: TsSave;
  warnings: Array<string>;
  /**
   * How long the rig's steps take in its totals and schedule, and which
   * scope set each; a timing no scope sets is the default.
   */
  timing: ResolvedTiming;
};

export type NightPlansView = {
  start_ms: number;
  /**
   * Schedules plan nothing before this instant.
   */
  plan_from_ms: number;
  nights: number;
  rigs: Array<RigNights>;
  /**
   * Rigs left out, and why.
   */
  warnings: Array<string>;
  assumptions: NightPlanAssumptions;
};

/**
 * The night plans, when they were computed, and whether they are being
 * computed again.
 */
export type NightPlans = {
  computed_at_ms: number;
  refreshing: boolean;
  start_ms: number;
  /**
   * Schedules plan nothing before this instant.
   */
  plan_from_ms: number;
  nights: number;
  rigs: Array<RigNights>;
  /**
   * Rigs left out, and why.
   */
  warnings: Array<string>;
  assumptions: NightPlanAssumptions;
};

export type NightPlanTsDraft = {
  rig: string;
  changes: TsChanges;
};

export type NightOverrideDraft = {
  rig: string;
  date: NightDate;
  entries: Array<NightOverride>;
};

export type DirectorIdentity = {
  id: string;
  name: string;
  revision: number;
};

export type DirectorSite = {
  latitude_degrees: number;
  /**
   * East-positive longitude.
   */
  longitude_degrees: number;
  elevation_meters: number;
};

export type DirectorSkyPosition = {
  ra_degrees: number;
  dec_degrees: number;
};

/**
 * A night's key: the local date of its evening, `YYYY-MM-DD`, as
 * [`Night::date`] gives it. Availability marks and overrides use it.
 */
export type NightDate = string;

/**
 * Half-open interval in Unix milliseconds. An operation may finish at `end_ms`.
 */
export type NightInterval = {
  start_ms: number;
  end_ms: number;
};

/**
 * Effective local rig restriction after profile/legacy inheritance is resolved.
 * This is not the project's near-transit imaging preference or a flip command.
 */
export type MeridianExclusion = {
  before_ms: number;
  after_ms: number;
};

/**
 * A night's availability.
 */
export type NightAvailabilityState = "available" | "unavailable" | "limited";

/**
 * What a mark covers: a site's sky, or one rig.
 */
export type NightMarkScope = "site" | "rig";

/**
 * What an override applies to.
 */
export type OverrideSubject =
  | { "kind": "plan", plan_id: string, }
  | { "kind": "target", target_guid: string, }
  | { "kind": "exposure_plan", exposureplan_guid: string, };

/**
 * One override of a night.
 */
export type NightOverride =
  | { "kind": "exclude", subject: OverrideSubject, window?: NightInterval, }
  | { "kind": "pin", subject: OverrideSubject, window: NightInterval, }
  | { "kind": "order", plans: Array<string>, }
  | { "kind": "hold", from_ms?: number, };

/**
 * `project.priority`.
 */
export type NightPlanPriority = "low" | "normal" | "high";

/**
 * `project.state`.
 */
export type TsProjectState = "draft" | "active" | "inactive" | "closed";

/**
 * A scoring rule, with Target Scheduler's name and default weight.
 */
export type ScheduleRule = "meridian_flip_penalty" | "meridian_window_priority" | "mosaic_completion" | "percent_complete" | "project_priority" | "setting_soonest" | "smart_exposure_order" | "target_switch_penalty";

/**
 * One rule's part in a target's score.
 */
export type ScheduleRuleScore = {
  rule: ScheduleRule;
  /**
   * 0 to 1.
   */
  raw: number;
  /**
   * 0 to 100.
   */
  weight: number;
};

export type ScheduleScore = {
  /**
   * Σ weight ÷ 100 × raw.
   */
  total: number;
  rules: Array<ScheduleRuleScore>;
};

/**
 * Why Target Scheduler set a target aside, in its own words.
 */
export type ScheduleTargetReason = "complete" | "never_rises" | "not_visible" | "not_yet_visible" | "max_altitude" | "meridian_window_clipped" | "before_meridian_window" | "meridian_flip_clipped" | "twilight" | "moon_avoidance" | "lower_score" | "all_exposure_plans" | "project" | "not_ready";

/**
 * Why nothing is shot over a stretch of a night.
 */
export type ScheduleGapReason = "twilight" | "unavailable" | "moon" | "meridian" | "below_limits" | "complete" | "nothing_eligible" | "held" | "excluded";

export type ScheduleGap = {
  start_ms: number;
  end_ms: number;
  reason: ScheduleGapReason;
  /**
   * The target waited for, when there is one.
   */
  waiting_for: ScheduleTargetRef | null;
};

export type ScheduleTargetRef = {
  project_id: number;
  project_name: string;
  target_id: number;
  target_name: string;
};

/**
 * Consecutive exposures of one filter.
 */
export type ScheduleRun = {
  exposure_plan_id: number;
  filter: string;
  exposure_seconds: number;
  frames: number;
  dithers: number;
  /**
   * Autofocus runs before the run's exposures.
   */
  autofocus_runs: number;
  start_ms: number;
  end_ms: number;
  /**
   * The Moon over the run, as the site sees it. `None` when the target
   * has no position.
   */
  moon?: RunMoon;
};

/**
 * The Moon over one filter run, from samples at the run's ends and every
 * quarter hour between, so a run that crosses moonrise or passes close to
 * the Moon shows it.
 */
export type RunMoon = {
  /**
   * The Moon's highest altitude; negative while it stays down.
   */
  max_altitude_degrees: number;
  /**
   * The closest the Moon comes to the run's target.
   */
  min_separation_degrees: number;
};

export type ScheduleDecisionKind = "only" | "scored" | "continued" | "ranked";

export type ScheduleCandidate = {
  target: ScheduleTargetRef;
  /**
   * `None` for the chosen target.
   */
  rejected: ScheduleTargetReason | null;
  score: ScheduleScore | null;
  /**
   * When a target set aside for now could start.
   */
  could_start_ms: number | null;
};

/**
 * How the planner chose a block's target.
 */
export type ScheduleDecision = {
  /**
   * `only`: the one target ready; `scored`: the best score of those
   * ready; `continued`: the previous target, within its minimum time;
   * `ranked`: a Director rig's highest-priority feasible goal.
   */
  kind: ScheduleDecisionKind;
  /**
   * Every target the planner looked at, and where it stood.
   */
  candidates: Array<ScheduleCandidate>;
  /**
   * A Director rig's reason and the goal's priority.
   */
  note?: string;
};

/**
 * A stretch on one target.
 */
export type ScheduleBlock = {
  target: ScheduleTargetRef;
  start_ms: number;
  end_ms: number;
  /**
   * Whether the block starts with a slew and centre.
   */
  slew: boolean;
  runs: Array<ScheduleRun>;
  /**
   * Why the planner chose the target.
   */
  decision: ScheduleDecision;
};

export type ScheduleOverheads = {
  /**
   * Download and save after each exposure.
   */
  per_exposure_seconds: number;
  /**
   * Slew, centre and rotate on a target change.
   */
  target_change_seconds: number;
  filter_change_seconds: number;
  dither_seconds: number;
  /**
   * One autofocus run.
   */
  autofocus_seconds: number;
  /**
   * Minutes between autofocus runs; 0 leaves autofocus out. A run comes
   * before a night's first exposure and before the first exposure that
   * starts this long after the last run.
   */
  autofocus_every_minutes: number;
};

/**
 * One exposure plan's frames over the range.
 */
export type SchedulePlanProgress = {
  project_id: number;
  target_id: number;
  exposure_plan_id: number;
  filter: string;
  desired: number;
  accepted_before: number;
  acquired_before: number;
  /**
   * Frames planned on each night of the range.
   */
  planned: Array<number>;
  /**
   * The night, by index, after which the plan owes nothing.
   */
  completes_on: number | null;
  complete_before: boolean;
};

/**
 * Where a mark came from.
 */
export type NightMarkSource =
  | { "kind": "manual" }
  | { "kind": "forecast", provider: ForecastProvider, fetched_at_ms: number, };

export type NightAppliedMark = {
  scope: NightMarkScope;
  state: NightAvailabilityState;
  windows: Array<NightInterval>;
  note: string;
  source: NightMarkSource;
};

/**
 * A night's effective availability and the marks that set it.
 */
export type NightAvailabilityView = {
  state: NightAvailabilityState;
  /**
   * The clear hours of a limited night: the site's and the rig's windows
   * met. Empty otherwise.
   */
  windows: Array<NightInterval>;
  marks: Array<NightAppliedMark>;
};

/**
 * The cloud forecast of a rig's planning site.
 */
export type RigForecast = {
  provider: ForecastProvider;
  /**
   * The credit the provider's licence requires.
   */
  attribution: string;
  cloud_threshold_percent: number;
  /**
   * Hours this close to the dew point, in °C, are not clear.
   */
  dew_limit_celsius: number | null;
  /**
   * The forecast planning uses, when one is kept and has not expired.
   */
  fetched_at_ms: number | null;
  expires_at_ms: number | null;
};

export type TsProjectWas = {
  priority: NightPlanPriority;
  state: TsProjectState;
};

/**
 * A project's new priority, state or both.
 */
export type TsProjectChange = {
  project_id: number;
  priority?: NightPlanPriority | null;
  state?: TsProjectState | null;
  /**
   * What the row held when the person read it. Saving refuses a row that
   * changed since; a preview does without it.
   */
  was?: TsProjectWas | null;
};

/**
 * Whether a target is active.
 */
export type TsTargetChange = {
  target_id: number;
  active: boolean;
  /**
   * What the row held when the person read it; see [`ProjectChange::was`].
   */
  was_active?: boolean | null;
};

/**
 * Changes to a rig's Target Scheduler rows.
 */
export type TsChanges = {
  projects: Array<TsProjectChange>;
  targets: Array<TsTargetChange>;
};

export type TsTarget = {
  target_id: number;
  name: string;
  active: boolean;
};

/**
 * A project of the rig's database as Target Scheduler reads it, for the
 * night's controls.
 */
export type TsProject = {
  project_id: number;
  name: string;
  state: TsProjectState;
  priority: NightPlanPriority;
  targets: Array<TsTarget>;
};

/**
 * Where saving the night's Target Scheduler changes writes, or why it
 * cannot.
 */
export type TsSave = {
  /**
   * The files written, the rig's database first.
   */
  files: Array<string>;
  refused: string | null;
};

/**
 * One night's mark at one scope.
 */
export type NightMark = {
  date: NightDate;
  state: NightAvailabilityState;
  /**
   * For a `Limited` night, the clear hours as UTC instants inside the
   * night's noon-to-noon span, sorted and apart. Empty otherwise.
   */
  windows: Array<NightInterval>;
  /**
   * A short reason, such as "dome motor" or "high cirrus".
   */
  note: string;
  /**
   * The scope revision that wrote this mark.
   */
  revision: number;
  updated_at_ms: number;
};

/**
 * A night to mark: what a person enters, before the store stamps it.
 */
export type NightMarkEdit = {
  date: NightDate;
  state: NightAvailabilityState;
  windows?: Array<NightInterval>;
  note?: string;
};

/**
 * A scope's marks over a range of nights.
 */
export type NightMarks = {
  scope: NightMarkScope;
  scope_id: string;
  /**
   * Send this back with a change: 0 before the first write.
   */
  revision: number;
  /**
   * By date.
   */
  marks: Array<NightMark>;
};

/**
 * One night's overrides, as an editor starts from them.
 */
export type NightOverridesNight = {
  date: NightDate;
  /**
   * Send this back with a change: 0 while the night has none.
   */
  revision: number;
  entries: Array<NightOverride>;
  runtime: NightRuntime;
};

/**
 * What one target was planned to take in one filter.
 */
export type PlannedFilterRow = {
  /**
   * The project and target, as the rig's database numbers them.
   */
  project_id: number;
  project_name: string;
  target_id: number;
  target_name: string;
  filter: string;
  /**
   * Exposures planned.
   */
  frames: number;
  /**
   * Their exposure time, in seconds.
   */
  exposure_seconds: number;
};

/**
 * A night's saved forecast.
 */
export type SavedNightForecast = {
  date: NightDate;
  /**
   * When the forecast was computed.
   */
  saved_at_ms: number;
  /**
   * The runtime the schedule followed: `director` or `target_scheduler`.
   */
  runtime: string;
  /**
   * The step times the schedule used.
   */
  timing: TimingValues;
  rows: Array<PlannedFilterRow>;
};

/**
 * One target in one filter: planned and captured.
 */
export type NightReviewRow = {
  project_id: number;
  project_name: string;
  target_id: number;
  target_name: string;
  filter: string;
  planned_frames: number;
  planned_seconds: number;
  /**
   * Frames captured, and of them those accepted, rejected and not yet
   * graded.
   */
  captured: number;
  accepted: number;
  rejected: number;
  pending: number;
  /**
   * Exposure time captured, in seconds.
   */
  captured_seconds: number;
};

export type NightReviewTotals = {
  planned_frames: number;
  planned_seconds: number;
  captured: number;
  accepted: number;
  rejected: number;
  pending: number;
  captured_seconds: number;
};

/**
 * The time from the end of one exposure to the start of the next, for
 * gaps shorter than a pause.
 */
export type NightReviewBetween = {
  count: number;
  total_seconds: number;
  median_seconds: number | null;
  longest_seconds: number | null;
  /**
   * The part of the total that no reported step accounts for; `None`
   * without reports.
   */
  unexplained_seconds: number | null;
  /**
   * Frames without a recorded exposure start or length, left out of
   * these times.
   */
  frames_without_start: number;
};

export type NightReviewStepKind = "unpark" | "centering" | "before_target" | "filter_change" | "dither" | "readout_mode";

/**
 * One kind of preparation step: how often it ran and how long it took.
 */
export type NightReviewStep = {
  step: NightReviewStepKind;
  count: number;
  total_seconds: number;
  median_seconds: number;
};

/**
 * A rig's night: what was planned beside what was captured.
 */
export type NightReview = {
  date: NightDate;
  /**
   * The night's noon-to-noon span at the rig's site.
   */
  span: NightInterval;
  runtime: NightRuntime;
  /**
   * The forecast last computed before the night began; `None` when none
   * was saved.
   */
  forecast: SavedNightForecast | null;
  /**
   * One row for each target and filter planned or captured.
   */
  rows: Array<NightReviewRow>;
  totals: NightReviewTotals;
  between: NightReviewBetween;
  /**
   * Time the rig's preparation steps took, from its reports during the
   * night; `None` for a rig Director does not run, which reports none.
   */
  steps: Array<NightReviewStep> | null;
  /**
   * Gaps of 15 minutes or more between exposures.
   */
  pauses: Array<NightInterval>;
  warnings: Array<string>;
};

export type NightPlansRequest = {
  /**
   * Rigs to plan; none or empty is every rig with a site.
   */
  rigs?: Array<string> | null;
  /**
   * The first night, the same for every rig: the evening's date at each
   * rig's site. Without it, each rig starts with the night under way
   * there at `start_ms`.
   */
  first_night?: NightDate | null;
  /**
   * Without `first_night`, the first night is the one under way at this
   * instant at each rig; now by default.
   */
  start_ms?: number | null;
  nights?: number | null;
  /**
   * Whether each night carries the Moon's altitude curve for drawing;
   * on by default. The response leaves it out when false, so it does
   * not change what is kept.
   */
  moon_altitudes?: boolean | null;
  /**
   * Schedule this many of the nights, from the first, with the frames
   * planned each night counted on the next. 0, the default, schedules
   * none.
   */
  schedule_nights?: number | null;
  /**
   * The scheduled night whose blocks carry the planner's reasons: every
   * candidate it looked at, and their scores.
   */
  explain?: NightDate | null;
  /**
   * The runtime to schedule with; `auto`, the default, is the rig's own.
   */
  runtime?: ScheduleRuntimeChoice | null;
  /**
   * How closely a Target Scheduler schedule follows Target Scheduler's
   * own preview.
   */
  fidelity?: ScheduleFidelity | null;
  /**
   * The site's clock, minutes east of UTC, which Target Scheduler plans
   * its days by. By default, local mean time at the site's longitude.
   */
  utc_offset_minutes?: number | null;
  /**
   * Schedules plan nothing before this instant: now by default, so the
   * night under way is planned from now with the rig's current counts.
   * `start_ms` only chooses the first night.
   */
  plan_from_ms?: number | null;
  /**
   * An unsaved edit of one Director rig's overrides for one night,
   * planned in place of the night's stored list. Nothing is stored.
   */
  override_draft?: NightOverrideDraft | null;
  /**
   * Unsaved changes to one Target Scheduler rig's projects and targets,
   * planned in place of what its database holds. Nothing is written.
   */
  ts_draft?: NightPlanTsDraft | null;
  /**
   * Compute the plans again, whatever is kept.
   */
  refresh?: boolean;
};

export type DirectorProjectionRequest = {
  /**
   * Nights to schedule from the night under way; 14 by default.
   */
  nights?: number | null;
  /**
   * Plan from this instant instead of now.
   */
  start_ms?: number | null;
  /**
   * The runtime to schedule with; `auto`, the default, is each rig's own.
   */
  runtime?: ScheduleRuntimeChoice | null;
};

/**
 * When each rig the plan is activated on finishes it, by the rig's own
 * schedule: its runtime ranks the plan against the rig's other work, on
 * nights its marks and forecast allow.
 */
export type DirectorProjection = {
  nights: number;
  /**
   * One per rig the plan is activated on.
   */
  rigs: Array<DirectorRigProjection>;
  warnings: Array<string>;
};

/**
 * What the rig's schedule says of the plan.
 */
export type DirectorProjectionOutcome =
  | { "kind": "scheduled", completes_on: NightDate | null, unscheduled: number, }
  | { "kind": "done" }
  | { "kind": "skipped", reason: string, };

export type DirectorRigProjection = {
  rig_id: string;
  catalog_name: string | null;
  /**
   * The runtime whose schedule this is; `None` when none was run.
   */
  runtime: NightRuntime | null;
  outcome: DirectorProjectionOutcome;
  /**
   * The scheduled nights, in order.
   */
  dates: Array<NightDate>;
  /**
   * Frames the schedule plans each night for the plan's exposure plans
   * on this rig.
   */
  planned: Array<number>;
  /**
   * The rig's other plans scheduled while the plan still owes frames,
   * up to its last block: the most hours first.
   */
  others: Array<DirectorProjectionOtherPlan>;
  /**
   * What the rig's night plans noted, such as goals its program leaves
   * out, and a push not yet applied.
   */
  notes: Array<string>;
};

export type DirectorProjectionOtherPlan = {
  name: string;
  hours: number;
};
