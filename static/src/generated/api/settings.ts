// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

import type { RuleValue } from './calibrations';

import type { StackColorProcessing } from './common';

import type { ExportLayout, StackMethod, StackScoringSettings } from './stacking';

import type { WbppOptions } from './transfer';

/**
 * What a light check does when it finds something.
 */
export type CheckMode = "flag" | "advisory" | "off";

export type RuleChoiceOption = {
  value: string;
  label: string;
};

/**
 * What changing a setting changes.
 */
export type Effect = "matching" | "flags" | "grades";

/**
 * What kind of value a setting holds, with its range.
 */
export type FieldKind =
  | { "type": "number", min: number, max: number, step: number, unit: string,
    /**
     * What zero means, when it means something other than zero.
     */
    zero?: string, }
  | { "type": "count", min: number, max: number, unit: string, }
  | { "type": "toggle" }
  | { "type": "choice", options: Array<RuleChoiceOption>, }
  | { "type": "check", levels: Array<string>, }
  | { "type": "limits", min: number, max: number, step: number, unit: string, percent: boolean, lower_is_worse: boolean, };

/**
 * Where the panel shows a setting.
 */
export type Group = "matching" | "darks" | "flat_groups" | "checks" | "grades";

/**
 * One setting.
 */
export type FieldSpec = {
  /**
   * The setting's name, such as `dark_choice` or `check_old_flats`.
   */
  key: string;
  group: Group;
  label: string;
  help: string;
  effect: Effect;
  kind: FieldKind;
  default: RuleValue;
};

/**
 * Which darks a light takes when several sets would serve.
 */
export type DarkChoice = "complete" | "nearest";

/**
 * How masters another program integrated stand in for raw frames.
 */
export type ExternalMasterPolicy = "prefer" | "fallback" | "ignore";

/**
 * How the overscan level is measured and subtracted.
 */
export type OverscanLevel = "frame" | "row" | "column";

/**
 * When a control, or a choice, is shown. Every condition of a list must
 * hold.
 */
export type ControlShown =
  | { "when": "control_is", id: string, any_of: Array<string>, }
  | { "when": "control_is_not", id: string, any_of: Array<string>, }
  | { "when": "control_above", id: string, value: number, }
  | { "when": "control_on", id: string, }
  | { "when": "picture_hdr" }
  | { "when": "first_stretch" }
  | { "when": "line_input" }
  | { "when": "broadband_input" }
  | { "when": "stack_group", group: string, }
  | { "when": "sum_of", any_of: Array<string>, };

/**
 * One choice of a [`ControlKind::Choice`].
 */
export type ControlChoice = {
  /**
   * The value the settings hold.
   */
  value: string;
  label: string;
  /**
   * When the choice is offered. Always, when empty.
   */
  shown_when?: Array<ControlShown>;
};

/**
 * Where a recorded profile snapshot came from.
 */
export type ProfileRecordSource = "plugin:sync" | "plugin:director" | "import";

/**
 * When a group applies: while `path` holds `equals`, or, with `equals`
 * absent, while `path` is set.
 */
export type ChoiceCondition = {
  path: string;
  equals?: unknown;
};

/**
 * One recorded snapshot, with what Hocus Focus makes of it.
 */
export type ProfileRecordView = {
  /**
   * `simple`, `optimized` or `advanced`: how Hocus Focus derives its
   * values.
   */
  hocus_focus_mode: string;
  /**
   * The Hocus Focus values the record gives.
   */
  hocus_focus: HocusFocusKnobs;
  /**
   * Stored options PSF Guard cannot reproduce.
   */
  notes: Array<string>;
  id: string;
  /**
   * From when it applies; `None` for every frame.
   */
  effective_from?: string;
  source: ProfileRecordSource;
  received_at: string;
  /**
   * The catalog whose plugin sent it.
   */
  catalog_id?: string;
  /**
   * N.I.N.A.'s version, as the plugin reports it.
   */
  nina_version?: string;
  hocus_focus_version: HocusFocusVersion;
  settings: ProfileSettingsSnapshot;
};

/**
 * Unknown fields are ignored, so a file a newer version wrote still loads.
 */
export type ProcessingSetup = {
  name: string;
  kind: ProcessingSetupKind;
  /**
   * Canonical settings JSON for the editor named by `kind`.
   */
  settings: unknown;
  created_unix_seconds: number;
  updated_unix_seconds: number;
};

/**
 * Which of the three folders.
 */
export type StorageFolderKind = "cache" | "stacks" | "calibration";

/**
 * Where the executable came from.
 */
export type StackingProgramInstallSource = "configured" | "detected";

/**
 * Where a folder in use came from.
 */
export type StorageFolderSource = "server_config" | "settings" | "default";

export type StackingProgramVolume = {
  path: string;
  used_percent: number;
  max_percent: number;
  over_limit: boolean;
};

/**
 * How a frame's HFR summarizes its stars.
 */
export type HocusFocusAverage = "median" | "mean_outliers";

/**
 * One path set to one value.
 */
export type ChoiceSetting = {
  /**
   * A dotted path into the value's JSON, such as `drizzle.scale`.
   */
  path: string;
  /**
   * What the path takes. `null` clears an optional setting.
   */
  value: unknown;
};

/**
 * One choice of a group.
 */
export type ChoiceOption = {
  label: string;
  help: string;
  /**
   * What choosing it sets, in order.
   */
  sets: Array<ChoiceSetting>;
  /**
   * Whether the default value has this choice.
   */
  recommended: boolean;
};

/**
 * How a group is chosen.
 */
export type ChoiceControl =
  | { "kind": "options", options: Array<ChoiceOption>, }
  | { "kind": "number", path: string, minimum: number, maximum: number, step: number, default: number, unit: string, steps: Array<number>, };

/**
 * A setting as a person sees it: a legend, help, and its control.
 */
export type ChoiceGroup = {
  /**
   * A stable name for the group, for ids and tests.
   */
  key: string;
  legend: string;
  help?: string;
  /**
   * The group matters only while this holds. A page shows it disabled or
   * hides it otherwise.
   */
  applies_when?: ChoiceCondition;
  /**
   * The group needs PSF Guard's quality grades, which a program
   * without a catalog, such as PSF Studio, does not have.
   */
  needs_grades: boolean;
  /**
   * The key of the [`ChoiceSection`] the group is collapsed under, if
   * any. Absent: the group always shows.
   */
  section?: string;
  /**
   * The legend as a closed section's summary names the group, when
   * shorter than `legend`.
   */
  short?: string;
  control: ChoiceControl;
};

/**
 * Groups shown together and collapsed until opened. A closed section shows
 * a one-line summary of its groups' current choices.
 */
export type ChoiceSection = {
  key: string;
  legend: string;
  /**
   * The group whose options stand for the section's choices, such as
   * frame selection's levels for its limits. Absent: the presets. While
   * none of them holds, the section opens by itself, so a custom choice
   * is never out of sight.
   */
  follows?: string;
};

/**
 * A preset: a whole value, apart from the paths it keeps.
 */
export type ChoicePreset = {
  label: string;
  help: string;
  value: unknown;
  /**
   * Paths whose current value the preset keeps.
   */
  keeps: Array<string>;
};

/**
 * Every choice of a settings value: its presets, sections and groups.
 */
export type ChoiceList = {
  presets: Array<ChoicePreset>;
  /**
   * The path of the value the presets set, when they set part of a
   * larger one. Absent: the whole value.
   */
  presets_at?: string;
  sections: Array<ChoiceSection>;
  groups: Array<ChoiceGroup>;
};

export type StackMethodSettings = {
  /**
   * What new stacks use now.
   */
  method: StackMethod;
  /**
   * Seiza's recommended method, the default.
   */
  recommended: StackMethod;
  /**
   * What PSF Guard did before the method could be chosen.
   */
  classic: StackMethod;
  /**
   * The largest reference rotation margin a method may have, in degrees.
   */
  max_reference_rotation_margin_degrees: number;
  /**
   * The presets, sections and every choice, with their labels and help, as PSF
   * Studio shows them too.
   */
  choices: ChoiceList;
};

export type StackGpu = {
  /**
   * `false` keeps every pass on the CPU and never opens the device.
   */
  enabled: boolean;
  /**
   * Debayer a Bayer frame by VNG.
   */
  debayer: boolean;
  /**
   * Detect each frame's stars for registration, and the stars that align
   * a color preview's channels.
   */
  detection: boolean;
  /**
   * Resample each frame onto the reference grid, a finished stack onto
   * the north-up grid, and a color preview's channels onto its reference
   * channel.
   */
  resampling: boolean;
  /**
   * Keep the live stack's running mean on the GPU, and normalize and
   * admit each frame there.
   */
  accumulator: boolean;
  /**
   * Run the final pass's rejection and integration.
   */
  integration: boolean;
  /**
   * How many frame calls may run on the GPU at once; the others wait
   * without using GPU memory.
   */
  concurrency: number;
  /**
   * Log each GPU call's stages and times to the server's standard error.
   */
  trace: boolean;
};

/**
 * How PSF Guard stacks lights from more than one telescope: one
 * server-wide choice, edited on the Stacking settings page.
 */
export type TelescopeStacking = {
  telescopes: SeveralTelescopes;
  /**
   * The part of the sky a fused stack covers.
   */
  cover: SkyCover;
};

/**
 * What a build does with a filter's lights from more than one telescope or
 * camera.
 */
export type SeveralTelescopes = "fuse" | "together";

/**
 * Which part of the sky a picture from several telescopes covers.
 */
export type SkyCover = "one_frame" | "all_sky";

export type StackGpuSettings = {
  /**
   * What builds starting now use.
   */
  gpu: StackGpu;
  /**
   * Seiza's default: every pass on the GPU.
   */
  recommended: StackGpu;
  /**
   * The most frame calls the settings allow on the GPU at once.
   */
  max_concurrency: number;
};

export type StackTelescopeSettings = {
  /**
   * What builds prepared now do.
   */
  stacking: TelescopeStacking;
  /**
   * The choices, with their labels and help, as PSF Studio shows them
   * too.
   */
  groups: Array<ChoiceGroup>;
};

export type ScoringDefaultsSettings = {
  /**
   * What every view starts from and automatic builds use now.
   */
  scoring: StackScoringSettings;
  /**
   * PSF Guard's own values, which Reset goes back to.
   */
  builtin: StackScoringSettings;
  /**
   * Whether the server holds a copy. Until it does, `scoring` is the
   * built-in values and a page may save the person's earlier defaults.
   */
  stored: boolean;
};

/**
 * Which detector measures a rig's frames.
 */
export type StarDetector = "auto" | "nina" | "hocus_focus";

/**
 * N.I.N.A.'s star sensitivity (Options › Imaging › Star detection).
 */
export type StarSensitivity = "normal" | "high" | "highest";

/**
 * N.I.N.A.'s noise reduction before star detection.
 */
export type StarNoiseReduction = "none" | "normal" | "high" | "highest" | "median";

/**
 * The Hocus Focus release whose measurement to reproduce.
 */
export type HocusFocusVersion = "v3" | "v4";

/**
 * One rig's star detection choices, or the default row's. A field left out
 * of the registry takes its default, and one this build does not know is
 * ignored: the registry must load whatever a later release wrote.
 */
export type RigStarDetection = {
  detector: StarDetector;
  sensitivity: StarSensitivity;
  noise_reduction: StarNoiseReduction;
  hocus_focus_version: HocusFocusVersion;
};

/**
 * One rig, labelled as Settings › Processing › Calibration › Rigs labels it.
 */
export type StarDetectionRig = {
  rig_uuid: string;
  name: string;
  /**
   * Its frame size and binning, which tell two rigs of one name apart.
   */
  detail?: string;
  /**
   * The databases that record it, by name.
   */
  databases: Array<string>;
  /**
   * Its own row; absent when it uses the default row.
   */
  settings?: RigStarDetection;
};

/**
 * The profile settings that decide a frame's recorded star count and HFR:
 * one snapshot, as N.I.N.A. held them while it took the frame. Stored in
 * the registry, so a field this build does not know is ignored there; a
 * plugin's request is held to the known fields by [`strict_settings`].
 */
export type ProfileSettingsSnapshot = {
  star_detector: string;
  star_sensitivity: StarSensitivity;
  noise_reduction: StarNoiseReduction;
  /**
   * The autostretch's target median, which the built-in detector finds
   * edges on.
   */
  auto_stretch_factor: number;
  /**
   * The autostretch's shadow clipping, in MADs.
   */
  black_clipping: number;
  /**
   * Below 1, stars are found only in the centred region this fraction of
   * the frame covers.
   */
  autofocus_inner_crop_ratio: number;
  /**
   * With the inner ratio below 1 as well, the region outside the inner
   * one and inside this one.
   */
  autofocus_outer_crop_ratio: number;
  /**
   * Above 0, the frame's HFR comes from this many of the brightest stars.
   */
  autofocus_brightest_stars: number;
  focal_length_mm?: number;
  pixel_size_um?: number;
  /**
   * Hocus Focus's stored options among [`HOCUS_FOCUS_KEYS`], by its own
   * names. A key absent here takes Hocus Focus's default.
   */
  hocus_focus?: Record<string, boolean | number | string>;
};

/**
 * Every Hocus Focus setting that changes a measurement, resolved from a
 * profile. Two frames measured with equal knobs are measured alike, so the
 * knobs are part of the scan's cache key.
 */
export type HocusFocusKnobs = {
  hotpixel_filtering: boolean;
  /**
   * Off, hot-pixel filtering replaces every pixel by its 3 × 3 median.
   */
  hotpixel_thresholding: boolean;
  hotpixel_threshold: number;
  noise_reduction_radius: number;
  measurement_noise_reduction: boolean;
  noise_clipping_multiplier: number;
  star_clipping_multiplier: number;
  structure_layers: number;
  brightness_sensitivity: number;
  star_peak_response: number;
  max_distortion: number;
  star_center_tolerance: number;
  background_box_expansion: number;
  min_star_bounding_box: number;
  min_hfr: number;
  pixel_sample_size: number;
  /**
   * A fraction of full scale.
   */
  saturation_threshold: number;
  exclude_saturated_from_hfr: boolean;
  measurement_average: HocusFocusAverage;
  adaptive_binarization: boolean;
  adaptive_block_size: number;
  /**
   * 0 when Hocus Focus keeps contaminated stars.
   */
  contamination_sensitivity: number;
  detection_binning: number;
  /**
   * N.I.N.A.'s autofocus crop, 1 when Hocus Focus's "Use AutoFocus Crop"
   * is off or the profile sets none.
   */
  autofocus_inner_crop_ratio: number;
  autofocus_outer_crop_ratio: number;
  /**
   * N.I.N.A.'s brightest-star count for the frame's HFR; 0 uses all.
   */
  autofocus_brightest_stars: number;
};

/**
 * One N.I.N.A. profile: its manual row and recorded settings.
 */
export type StarDetectionProfile = {
  profile_id: string;
  /**
   * The name its newest record or import gave; absent until one does.
   */
  name?: string;
  /**
   * The databases whose frames record it, by name.
   */
  databases: Array<string>;
  /**
   * Frames those databases hold from it.
   */
  frames: number;
  manual?: RigStarDetection;
  /**
   * Its records, newest start first.
   */
  records: Array<ProfileRecordView>;
};

export type StarDetectionSettings = {
  /**
   * What a rig without a row of its own uses.
   */
  default: RigStarDetection;
  /**
   * N.I.N.A.'s own defaults, which Reset goes back to.
   */
  builtin: RigStarDetection;
  /**
   * Every rig an open catalog records, and every rig with a row of its
   * own, by name.
   */
  rigs: Array<StarDetectionRig>;
  /**
   * Every N.I.N.A. profile an open catalog's frames record, and every
   * profile with settings of its own; profiles with settings first.
   */
  profiles: Array<StarDetectionProfile>;
};

export type ImportProfileResult = {
  profile_id: string;
  name?: string;
  /**
   * The record the import makes, or made.
   */
  record: ProfileRecordView;
  /**
   * Profile settings PSF Guard read but cannot reproduce.
   */
  warnings: Array<string>;
  /**
   * False for a preview, and when the profile already had the same
   * settings in effect from that date.
   */
  stored: boolean;
  /**
   * The settings after the import, for the panel.
   */
  settings: StarDetectionSettings;
};

/**
 * Which processing editor a setup belongs to.
 */
export type ProcessingSetupKind = "view" | "color";

export type ProcessingSetupsDocument = {
  schema_version: number;
  setups: Array<ProcessingSetup>;
  /**
   * The Color setup new color previews start from. `None` when no setup
   * is marked, and the built-in pipeline applies.
   */
  default_color: string | null;
  /**
   * The pipeline new color previews start from, with a stretch for every
   * channel: the marked setup's, or the built-in one.
   */
  default_color_processing: StackColorProcessing;
  /**
   * The View setup a channel's first stack gets its processing from.
   * Null when no View setup is marked, and new stacks show the automatic
   * stretch.
   */
  default_view: string | null;
};

export type ProcessingSetupsImportResult = {
  imported: number;
  replaced: number;
  /**
   * Seeded default setups nobody edited, left out because this install
   * already has a setup of that name.
   */
  skipped: number;
  setups: Array<ProcessingSetup>;
};

/**
 * The LRGB filters and the narrowband filters, each when it is known.
 */
export type FilterSets = {
  lrgb?: string;
  narrowband?: string;
};

/**
 * The sets a person can choose from, without "none".
 */
export type FilterChoices = {
  lrgb: Array<ControlChoice>;
  narrowband: Array<ControlChoice>;
};

/**
 * A rig's raw frame size and binning.
 */
export type RigSensor = {
  width: number;
  height: number;
  binning_x: number;
  binning_y: number;
};

/**
 * A rig's overscan setting as the panel edits it: regions as one-based FITS
 * sections, `[x1:x2,y1:y2]`, the form `TRIMSEC` and `BIASSEC` take.
 */
export type RigOverscan = {
  /**
   * The optical area kept for calibration and stacking.
   */
  image: string;
  /**
   * Regions whose level is subtracted; empty trims only.
   */
  bias: Array<string>;
  level: OverscanLevel;
  hide_in_viewer: boolean;
};

/**
 * One rig, and the values it sets for itself.
 */
export type CalibrationRigSettings = {
  rig_uuid: string;
  name: string;
  /**
   * Its frame size and binning, which tell two rigs of one name apart.
   */
  detail?: string;
  /**
   * The databases that record it, by name.
   */
  databases: Array<string>;
  /**
   * The same databases by id, in the same order, so Settings › Rigs can
   * link each catalog to the calibration rigs it records.
   */
  database_ids: Array<string>;
  /**
   * Calibration frames those databases hold from it.
   */
  frames: number;
  /**
   * Its own values; a key not listed inherits.
   */
  rules: { [key in string]: RuleValue };
  /**
   * The camera its frames name.
   */
  camera?: string;
  /**
   * Its raw frame size and binning, which an overscan setting must fit.
   */
  sensor?: RigSensor;
  /**
   * Its overscan setting, when it has one.
   */
  overscan?: RigOverscan;
  /**
   * The filters its images are taken through, when a person set them.
   */
  filters?: FilterSets;
};

export type CalibrationSettings = {
  /**
   * The configured override, absent when the library default applies.
   */
  rotation_tolerance_deg: number | null;
  /**
   * What applies when no override is set, so the panel can label the
   * placeholder honestly instead of hard-coding a number that drifts.
   */
  default_rotation_tolerance_deg: number;
  /**
   * How masters built by other software are used. Always populated: the
   * default is `prefer`.
   */
  external_masters: ExternalMasterPolicy;
  flat_star_masking: boolean;
  /**
   * Days; absent when the default applies.
   */
  dark_reach_days: number | null;
  default_dark_reach_days: number;
  /**
   * Frames; absent when the default applies.
   */
  complete_dark_frames: number | null;
  default_complete_dark_frames: number;
  /**
   * Which darks a master starts from. Always populated: the default is
   * `complete`.
   */
  dark_choice: DarkChoice;
  /**
   * Days; absent when the default applies, zero when the limit is lifted.
   */
  flat_max_age_days: number | null;
  default_flat_max_age_days: number;
  /**
   * Stacks leave out lights that cannot be calibrated.
   */
  exclude_uncalibrated: boolean;
  /**
   * Every tunable setting, with its range, default and what changing it
   * changes.
   */
  fields: Array<FieldSpec>;
  /**
   * The server's values, by key; a key not listed uses the default.
   */
  rules: { [key in string]: RuleValue };
  /**
   * Every rig an open catalog records, and every rig with values of its
   * own, by name.
   */
  rigs: Array<CalibrationRigSettings>;
  /**
   * The filter sets a rig can have.
   */
  filter_choices: FilterChoices;
};

/**
 * How much of the processor background work may take.
 */
export type WorkerSettings = {
  /**
   * In effect now, 0.05–1.
   */
  interactive_ratio: number;
  background_ratio: number;
  /**
   * The server config file's values, which "default" goes back to.
   */
  default_interactive_ratio: number;
  default_background_ratio: number;
  logical_cores: number;
  memory_budget_fraction: number;
  default_memory_budget_fraction: number;
  available_memory_bytes: number | null;
  memory_basis: string;
};

export type StackAutomationSettings = {
  /**
   * Remembered stack previews rebuild on their own when frames arrive, a
   * sync lands, or grades change.
   */
  automatic_previews: boolean;
  /**
   * Minutes an arrival or sync settles before the refresh runs.
   */
  arrival_delay_minutes: number;
  /**
   * Minutes a grade change settles before the refresh runs.
   */
  grade_delay_minutes: number;
  default_arrival_delay_minutes: number;
  default_grade_delay_minutes: number;
  max_delay_minutes: number;
  /**
   * Automatic refreshes also stack channels with no stack yet, once one
   * of their frames is recent.
   */
  build_new_channels: boolean;
  /**
   * Days back a new channel's frames may reach; 0 takes any age.
   */
  new_channel_window_days: number;
  default_new_channel_window_days: number;
  /**
   * A refreshed stack gets the processing its previous revision showed.
   */
  reapply_processing: boolean;
};

export type ExportSettings = {
  /**
   * The layout the export dialog starts from. Never absent: an
   * unconfigured registry resolves to the standard layout.
   */
  default_layout: ExportLayout;
  /**
   * The stacking program settings an export or an in-app run starts
   * from. Never
   * absent: an unconfigured registry resolves to the defaults.
   */
  wbpp: WbppOptions;
};

/**
 * An install of the external stacking program with its stacking script.
 */
export type PixInsightInstall = {
  /**
   * The executable to launch.
   */
  binary: string;
  /**
   * The install root the executable sits in.
   */
  root: string;
  /**
   * The stacking script's entry file below the root, which the runner
   * script includes.
   */
  bpp_main: string;
  /**
   * The script version that file's sources declare, when readable.
   */
  wbpp_version: string | null;
};

/**
 * What looking for the external stacking program found.
 */
export type PixInsightDetection = {
  install: PixInsightInstall | null;
  source: StackingProgramInstallSource | null;
  /**
   * The places tried, in order, for the person to see.
   */
  checked: Array<string>;
  /**
   * Why a configured path was not taken, if it was not.
   */
  problem: string | null;
};

/**
 * How the external stacking program gets the display it needs.
 */
export type DisplayPlan =
  | { "kind": "own" }
  | { "kind": "xvfb", "path": string }
  | { "kind": "missing" };

/**
 * Cleanup of the external stacking program's work folders. Zero master
 * days keeps masters forever.
 */
export type WbppStoragePolicy = {
  max_volume_percent: number;
  intermediate_days: number;
  master_days: number;
};

export type WbppStorageReport = {
  checked_at: number | null;
  runs: number;
  intermediate_bytes: number;
  master_bytes: number;
  deleted_files: number;
  freed_bytes: number;
  volumes: Array<StackingProgramVolume>;
  errors: Array<string>;
};

export type PixInsightSettings = {
  /**
   * The executable the settings name, if any.
   */
  binary: string | null;
  detection: PixInsightDetection;
  display: DisplayPlan;
  /**
   * Whether a run could start now: the program found and a display
   * available.
   */
  ready: boolean;
  /**
   * The runs folder the settings name, if any. Absent means each
   * database's export directory when it has one, else its stack root.
   */
  runs_dir: string | null;
  /**
   * Bytes free where that folder is (or would be), when known.
   */
  runs_dir_free_bytes: number | null;
  storage: WbppStoragePolicy;
  storage_report: WbppStorageReport;
};

export type AstroBinSettings = {
  /**
   * Filter name to AstroBin equipment id. Never absent: an unconfigured
   * registry has an empty map.
   */
  filter_ids: { [key in string]: number };
};

/**
 * One volume holding storage folders, as the last pass found it.
 */
export type CacheVolumeReport = {
  /**
   * The folder holding every storage folder on the volume, for people to
   * find it by: the cache folder, not one database's folder inside it.
   */
  path: string;
  databases: Array<string>;
  /**
   * Which of the cache, stacks and calibration masters live here.
   */
  kinds: Array<StorageFolderKind>;
  total_bytes: number;
  used_bytes: number;
  /**
   * As `df` reports it: used over what the cache could use.
   */
  used_percent: number;
  /**
   * The lowest limit of the folders here.
   */
  max_percent: number;
  /**
   * Image previews, annotated previews and star lists.
   */
  preview_bytes: number;
  /**
   * Stacks, color previews, stacks from the external program and their
   * checkpoints.
   */
  stack_bytes: number;
  calibration_bytes: number;
  other_bytes: number;
  /**
   * What this pass culled.
   */
  culled_files: number;
  freed_bytes: number;
  /**
   * Still over the limit with nothing left that may be culled.
   */
  over_limit: boolean;
  checked_unix: number;
};

export type StorageFolder = {
  kind: StorageFolderKind;
  /**
   * In use now.
   */
  path: string;
  /**
   * What the next start will use; differs from `path` until a restart.
   */
  next_path: string;
  source: StorageFolderSource;
  /**
   * The folder chosen in Settings, if one is.
   */
  chosen: string | null;
};

export type StorageSettings = {
  /**
   * The cache's limit, which stacks and masters share unless they have
   * their own.
   */
  max_volume_percent: number;
  /**
   * Own limits; null shares the cache's.
   */
  stack_max_volume_percent: number | null;
  calibration_max_volume_percent: number | null;
  default_max_volume_percent: number;
  min_max_volume_percent: number;
  /**
   * Empty until the first pass, a minute after the server starts, and on
   * a system that cannot read its volumes.
   */
  volumes: Array<CacheVolumeReport>;
  /**
   * Cache, stacks and calibration masters, in that order.
   */
  folders: Array<StorageFolder>;
  /**
   * What this start's folder move did, one line per folder.
   */
  folder_notes: Array<string>;
  /**
   * Whether this server keeps a registry Settings can save folders to.
   */
  can_choose_folders: boolean;
};

export type StorageLimitsUpdate = {
  /**
   * The cache's limit; 100 turns culling off. Absent or null keeps it.
   * Wider than a percent so a wrong number gets the range message.
   */
  max_volume_percent?: number;
  /**
   * Absent keeps the stack limit; null shares the cache's.
   */
  stack_max_volume_percent?: number | null;
  calibration_max_volume_percent?: number | null;
};

export type StorageFoldersUpdate = {
  /**
   * Absent or empty goes back to the default for each.
   */
  cache_dir?: string;
  stack_dir?: string;
  calibration_dir?: string;
};
