// Types for server settings and processing setups.

import type { StackColorProcessing, CalibrationRuleValue } from './common';
import type { WbppOptions } from '../../generated/api/transfer';
import type { ExportLayout, StackMethod, StackScoringSettings } from '../../generated/api/stacking';

/** One path of a settings value set to one JSON value; see utils/choices. */
export interface ChoiceSetting {
  path: string;
  value: unknown;
}

export interface ChoiceOption {
  label: string;
  help: string;
  /** What choosing it sets, in order. */
  sets: ChoiceSetting[];
  /** Whether the default has this choice. */
  recommended: boolean;
}

export type ChoiceControl =
  | { kind: 'options'; options: ChoiceOption[] }
  | {
      kind: 'number';
      path: string;
      minimum: number;
      maximum: number;
      step: number;
      default: number;
      unit: string;
      steps: number[];
    };

/** A setting with its legend and help, written once in Rust for PSF Guard and PSF Studio. */
export interface ChoiceGroup {
  key: string;
  legend: string;
  help?: string;
  /** The group matters only while `path` holds `equals`, or is set when `equals` is absent. */
  applies_when?: { path: string; equals?: unknown };
  needs_grades: boolean;
  /** The key of the section the group is collapsed under; absent: always shown. */
  section?: string;
  /** The legend as a closed section's summary names the group. */
  short?: string;
  control: ChoiceControl;
}

/** Groups shown together, collapsed until opened. */
export interface ChoiceSection {
  key: string;
  legend: string;
  /**
   * The group whose options stand for the section's choices; absent: the
   * presets. While none of them holds, the section opens by itself.
   */
  follows?: string;
}

/** Every choice of a settings value, written once in Rust for PSF Guard and PSF Studio. */
export interface ChoiceList {
  presets: ChoicePreset[];
  /** The path the presets set, when they set part of a larger value. */
  presets_at?: string;
  sections: ChoiceSection[];
  groups: ChoiceGroup[];
}

export interface ChoicePreset {
  label: string;
  help: string;
  value: StackMethod;
  /** Paths whose current value the preset keeps. */
  keeps: string[];
}

export interface StackMethodSettings {
  method: StackMethod;
  /** Seiza's recommended method, the default. */
  recommended: StackMethod;
  /** What PSF Guard did before the method could be chosen. */
  classic: StackMethod;
  max_reference_rotation_margin_degrees: number;
  /** The presets, sections and every choice, with labels and help. */
  choices: ChoiceList;
}

/**
 * Which of a stack's passes run on the GPU. One server-wide choice, read
 * when each build starts; it changes where the arithmetic runs, not what is
 * stacked, so built stacks stay current.
 */
export interface StackGpu {
  /** `false` keeps every pass on the CPU. */
  enabled: boolean;
  debayer: boolean;
  detection: boolean;
  resampling: boolean;
  /** The live stack's running mean. */
  accumulator: boolean;
  /** The final pass's rejection and integration. */
  integration: boolean;
  /** How many frame calls may run on the GPU at once. */
  concurrency: number;
  /** Log each GPU call's stages and times to the server's standard error. */
  trace: boolean;
}

export interface StackGpuSettings {
  gpu: StackGpu;
  /** Seiza's default: every pass on the GPU. */
  recommended: StackGpu;
  max_concurrency: number;
}

/** The server's scoring defaults: what every view's Scoring control starts
 *  from and automatic stack builds use. */
export interface ScoringDefaultsSettings {
  scoring: StackScoringSettings;
  /** PSF Guard's own values. */
  builtin: StackScoringSettings;
  /** False until the server holds a copy; the page then saves the person's
   *  earlier defaults once (useScoringDefaultsMigration). */
  stored: boolean;
}

/** Which detector measures a rig's frames in the quality scan. */
export type StarDetector = 'auto' | 'nina' | 'hocus_focus';

/** N.I.N.A.'s star sensitivity. */
export type StarSensitivity = 'normal' | 'high' | 'highest';

/** N.I.N.A.'s noise reduction before star detection. */
export type StarNoiseReduction = 'none' | 'normal' | 'high' | 'highest' | 'median';

export type HocusFocusVersion = 'v3' | 'v4';

/** One rig's star detection, or the default row's. */
export interface RigStarDetection {
  detector: StarDetector;
  sensitivity: StarSensitivity;
  noise_reduction: StarNoiseReduction;
  hocus_focus_version: HocusFocusVersion;
}

/** A rig, labelled as Settings › Calibration › Rigs labels it. */
export interface StarDetectionRig {
  rig_uuid: string;
  name: string;
  /** Frame size and binning. */
  detail?: string;
  /** The databases that record it, by name. */
  databases: string[];
  /** Its own row; absent when it uses the default row. */
  settings?: RigStarDetection;
}

/** The N.I.N.A. profile settings that decide a frame's star count and HFR. */
export interface ProfileSettingsSnapshot {
  /** `nina`, `hocus_focus`, or another detector's type name. */
  star_detector: string;
  star_sensitivity: StarSensitivity;
  noise_reduction: StarNoiseReduction;
  auto_stretch_factor: number;
  black_clipping: number;
  autofocus_inner_crop_ratio: number;
  autofocus_outer_crop_ratio: number;
  autofocus_brightest_stars: number;
  focal_length_mm?: number;
  pixel_size_um?: number;
  /** Hocus Focus's stored options, by its own names. */
  hocus_focus?: Record<string, boolean | number | string>;
}

/** The Hocus Focus values a recorded profile gives. */
export interface HocusFocusKnobs {
  hotpixel_filtering: boolean;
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
  saturation_threshold: number;
  exclude_saturated_from_hfr: boolean;
  measurement_average: 'median' | 'mean_outliers';
  adaptive_binarization: boolean;
  adaptive_block_size: number;
  contamination_sensitivity: number;
  detection_binning: number;
  autofocus_inner_crop_ratio: number;
  autofocus_outer_crop_ratio: number;
  autofocus_brightest_stars: number;
}

/** One recorded snapshot of a profile's settings. */
export interface ProfileRecordView {
  id: string;
  /** From when it applies; absent for every frame. */
  effective_from?: string;
  /** The Sync plugin, the Director plugin, or a profile import. */
  source: 'plugin:sync' | 'plugin:director' | 'import';
  received_at: string;
  catalog_id?: string;
  nina_version?: string;
  hocus_focus_version: HocusFocusVersion;
  settings: ProfileSettingsSnapshot;
  hocus_focus_mode: 'simple' | 'optimized' | 'advanced';
  hocus_focus: HocusFocusKnobs;
  /** Stored options PSF Guard cannot reproduce. */
  notes: string[];
}

/** A N.I.N.A. profile: its manual row and recorded settings. */
export interface StarDetectionProfile {
  profile_id: string;
  name?: string;
  databases: string[];
  frames: number;
  manual?: RigStarDetection;
  /** Newest start first. */
  records: ProfileRecordView[];
}

/** Settings › Review › Star detection. */
export interface StarDetectionSettings {
  default: RigStarDetection;
  /** N.I.N.A.'s own defaults. */
  builtin: RigStarDetection;
  rigs: StarDetectionRig[];
  profiles: StarDetectionProfile[];
}

/** What importing a N.I.N.A. profile read, and whether it was stored. */
export interface ImportProfileResult {
  profile_id: string;
  name?: string;
  record: ProfileRecordView;
  warnings: string[];
  stored: boolean;
  settings: StarDetectionSettings;
}

/**
 * A named, database-independent capture of one processing editor's
 * parameters. `view` setups hold a StackViewProcessingRequest; `color` setups
 * hold a StackColorProcessing. The server stores the canonical form and
 * validates the shape on save and import.
 */
export type ProcessingSetupKind = 'view' | 'color';

export interface ProcessingSetup {
  name: string;
  kind: ProcessingSetupKind;
  settings: unknown;
  created_unix_seconds: number;
  updated_unix_seconds: number;
}

/** Also the export document: save it verbatim and the import accepts it. */
export interface ProcessingSetupsDocument {
  schema_version: number;
  setups: ProcessingSetup[];
  /** The Color setup new color previews start from; null when none is
   *  marked and the built-in pipeline applies. The list response sets it;
   *  an export file does not need it. */
  default_color?: string | null;
  /** The pipeline new color previews start from, with a stretch for every
   *  channel: the marked setup's, or the built-in one. */
  default_color_processing?: StackColorProcessing;
}

export interface ProcessingSetupsImportResult {
  imported: number;
  replaced: number;
  /** Seeded default setups nobody edited, left out because this install
   *  already has a setup of that name. */
  skipped?: number;
  setups: ProcessingSetup[];
}

export type ExternalMasterPolicy = 'prefer' | 'fallback' | 'ignore';

/** Which darks a master starts from when several sets match a light. */
export type DarkChoice = 'complete' | 'nearest';

export interface CalibrationSettings {
  /** Configured override in degrees; null when the library default applies. */
  rotation_tolerance_deg: number | null;
  /** What applies with no override, for labeling the placeholder. */
  default_rotation_tolerance_deg: number;
  /** How masters built by other software are used; `prefer` by default. */
  external_masters: ExternalMasterPolicy;
  /** Mask detected stars when building flat masters; off by default. */
  flat_star_masking: boolean;
  /** Days a dark may be from a light; null when the default applies. */
  dark_reach_days?: number | null;
  default_dark_reach_days?: number;
  /** Darks from one night that make a master alone; null for the default. */
  complete_dark_frames?: number | null;
  default_complete_dark_frames?: number;
  /** `complete` by default: the nearest complete set beats a nearer short one. */
  dark_choice?: DarkChoice;
  /** Days; zero lifts the limit. */
  flat_max_age_days?: number | null;
  default_flat_max_age_days?: number;
  /** Stacks leave out lights that cannot be calibrated. */
  exclude_uncalibrated?: boolean;
  /** Every tunable check, with its range and default. */
  fields?: CalibrationRuleField[];
  /** The server's values by key; a key not listed uses the default. */
  rules?: CalibrationRuleValues;
  /** Every rig an open catalog records, and every rig with values of its own. */
  rigs?: CalibrationRigSettings[];
  /** The filter sets a rig can have. Absent from older servers. */
  filter_choices?: FilterChoices;
}

/** The sets of filters a person can choose from. */
export interface FilterChoices {
  lrgb: FilterChoice[];
  narrowband: FilterChoice[];
}

export interface FilterChoice {
  value: string;
  label: string;
}

/** The filters a rig's images are taken through; a set not listed is not set. */
export interface FilterSets {
  lrgb?: string;
  narrowband?: string;
}

/** What a light check does when it finds something. */
export type CalibrationCheckMode = 'flag' | 'advisory' | 'off';

/** Settings by key. A key not listed inherits. */
export type CalibrationRuleValues = Record<string, CalibrationRuleValue>;

export type CalibrationRuleFieldKind =
  | { type: 'number'; min: number; max: number; step: number; unit: string; zero?: string }
  | { type: 'count'; min: number; max: number; unit: string }
  | { type: 'toggle' }
  | { type: 'choice'; options: { value: string; label: string }[] }
  /** `levels`: the levels the check raises on its own. */
  | { type: 'check'; levels: ('poor' | 'check')[] }
  | {
      type: 'limits';
      min: number;
      max: number;
      step: number;
      unit: string;
      /** Show the limits times a hundred. */
      percent: boolean;
      lower_is_worse: boolean;
    };

/** One tunable calibration check. */
export interface CalibrationRuleField {
  key: string;
  group: 'matching' | 'darks' | 'flat_groups' | 'checks' | 'grades';
  label: string;
  help: string;
  /** What changing it changes: which frames match, what is flagged, or how frames grade. */
  effect: 'matching' | 'flags' | 'grades';
  kind: CalibrationRuleFieldKind;
  default: CalibrationRuleValue;
}

/** One rig and the values it sets for itself. */
export interface CalibrationRigSettings {
  rig_uuid: string;
  name: string;
  /** Frame size and binning. */
  detail?: string;
  /** The databases that record it, by name. */
  databases: string[];
  /** The same databases by id, in the same order. Absent from older servers. */
  database_ids?: string[];
  frames: number;
  /** Its own values; a key not listed inherits. */
  rules: CalibrationRuleValues;
  /** The camera its frames name. */
  camera?: string;
  /** Its raw frame size and binning; absent when its frames record no size. */
  sensor?: RigSensor;
  /** Its overscan setting, when it has one. */
  overscan?: RigOverscan;
  /** The filters its images are taken through, when they are set. */
  filters?: FilterSets;
}

/** A rig's raw frame size, overscan included, and binning. */
export interface RigSensor {
  width: number;
  height: number;
  binning_x: number;
  binning_y: number;
}

/** How the overscan level is measured: one median per frame, row or column. */
export type OverscanLevel = 'frame' | 'row' | 'column';

/** A rig's overscan setting. Regions are one-based FITS sections, `[x1:x2,y1:y2]`. */
export interface RigOverscan {
  /** The optical area kept for calibration and stacking. */
  image: string;
  /** Regions whose level is subtracted; empty trims only. */
  bias: string[];
  level: OverscanLevel;
  /** The viewer draws only the optical area. */
  hide_in_viewer: boolean;
}

/** How much of the processor work may take, as fractions of logical cores. */
export interface WorkerSettings {
  /** Work a person waits on: builds they start, quality scans, previews. */
  interactive_ratio: number;
  /** Work nobody waits on: automatic refreshes, pre-generation, backfill. */
  background_ratio: number;
  default_interactive_ratio: number;
  default_background_ratio: number;
  logical_cores: number;
  memory_budget_fraction: number;
  default_memory_budget_fraction: number;
  available_memory_bytes: number | null;
  memory_basis: 'installed' | 'available';
}

/** Whether, and how soon, remembered stack previews rebuild on their own. */
export interface StackAutomationSettings {
  /** Rebuild when frames arrive, a sync lands, or grades change. */
  automatic_previews: boolean;
  /** Minutes an arrival or sync settles before the refresh runs. */
  arrival_delay_minutes: number;
  /** Minutes a grade change settles before the refresh runs. */
  grade_delay_minutes: number;
  default_arrival_delay_minutes: number;
  default_grade_delay_minutes: number;
  max_delay_minutes: number;
  /** Refreshes also stack channels with no stack yet, once a frame is recent. */
  build_new_channels: boolean;
  /** How recent, in days; 0 takes channels of any age. */
  new_channel_window_days: number;
  default_new_channel_window_days: number;
  /**
   * A stack that refreshes, by an automatic refresh or a rebuild, gets the
   * processing its previous revision showed. On by default; absent from an
   * older server.
   */
  reapply_processing?: boolean;
}

export interface ExportSettings {
  /** The layout the export dialog starts from. */
  default_layout: ExportLayout;
  /** The WBPP settings an export or an in-app run starts from. */
  wbpp: WbppOptions;
}

export interface PixInsightInstall {
  binary: string;
  root: string;
  bpp_main: string;
  wbpp_version: string | null;
}

export interface PixInsightDetection {
  install: PixInsightInstall | null;
  source: 'configured' | 'detected' | null;
  /** The places tried, in order. */
  checked: string[];
  /** Why a configured path was not taken. */
  problem: string | null;
}

/** How PixInsight gets the display it needs on the server. */
export type DisplayPlan = { kind: 'own' } | { kind: 'xvfb'; path: string } | { kind: 'missing' };

export interface WbppStoragePolicy {
  max_volume_percent: number;
  intermediate_days: number;
  /** Zero keeps masters forever. */
  master_days: number;
}

export interface WbppStorageReport {
  checked_at: number | null;
  runs: number;
  intermediate_bytes: number;
  master_bytes: number;
  deleted_files: number;
  freed_bytes: number;
  volumes: { path: string; used_percent: number; max_percent: number; over_limit: boolean }[];
  errors: string[];
}

export interface PixInsightSettings {
  /** The executable the settings name, if any. */
  binary: string | null;
  detection: PixInsightDetection;
  display: DisplayPlan;
  /** Whether a run could start now. */
  ready: boolean;
  /** The runs folder the settings name; absent means the database's export directory, else the cache. */
  runs_dir: string | null;
  /** Bytes free where that folder is, when known. */
  runs_dir_free_bytes: number | null;
  storage?: WbppStoragePolicy;
  storage_report?: WbppStorageReport;
}

/**
 * Server-wide defaults: filter name, as the catalog spells it, to AstroBin
 * equipment id, used when a catalog's own map has no entry.
 */
export interface AstroBinSettings {
  filter_ids: Record<string, number>;
}

/** One volume holding database caches, as the last disk check found it. */
export interface CacheVolumeReport {
  path: string;
  databases: string[];
  total_bytes: number;
  used_bytes: number;
  /** As `df` reports it. */
  used_percent: number;
  max_percent: number;
  /** Image previews, annotated previews and star lists: culled first. */
  preview_bytes: number;
  /** Stacks, color previews, WBPP stacks and their checkpoints. */
  stack_bytes: number;
  calibration_bytes: number;
  other_bytes: number;
  culled_files: number;
  freed_bytes: number;
  /** Still over the limit with nothing left that may be culled. */
  over_limit: boolean;
  /** Which of the cache, stacks and calibration masters live here. */
  kinds: StorageFolderKind[];
  checked_unix: number;
}

export type StorageFolderKind = 'cache' | 'stacks' | 'calibration';

export interface StorageFolder {
  kind: StorageFolderKind;
  /** In use now. */
  path: string;
  /** What the next start uses; differs from `path` until a restart. */
  next_path: string;
  /** `server_config` means the config file or command line fixes it. */
  source: 'server_config' | 'settings' | 'default';
  /** The folder chosen in Settings, if one is. */
  chosen: string | null;
}

export interface StorageSettings {
  /** The cache's limit; 100 turns culling off. */
  max_volume_percent: number;
  /** Own limits; null shares the cache's. */
  stack_max_volume_percent: number | null;
  calibration_max_volume_percent: number | null;
  default_max_volume_percent: number;
  min_max_volume_percent: number;
  volumes: CacheVolumeReport[];
  /** Cache, stacks and calibration masters, in that order. */
  folders: StorageFolder[];
  /** What this start's folder move did. */
  folder_notes: string[];
  can_choose_folders: boolean;
}

/** Absent keeps a limit; null shares the cache's. */
export interface StorageLimitsUpdate {
  max_volume_percent?: number;
  stack_max_volume_percent?: number | null;
  calibration_max_volume_percent?: number | null;
}

/** Empty or absent goes back to the default. */
export interface StorageFoldersUpdate {
  cache_dir?: string;
  stack_dir?: string;
  calibration_dir?: string;
}
