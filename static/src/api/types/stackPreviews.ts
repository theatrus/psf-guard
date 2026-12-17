// Types for stack previews, color previews and the stacking queue.

import type { StackCalibrationMaster, StackStretchRequest, RcAstroProcessing, StackDeconvolutionConfig, StackColorRole, StackColorProcessing, StackColorCalibration } from './common';
import type { ExposureGroup } from '../../generated/api/common';
import type { StackMethod, StackScoringSettings } from '../../generated/api/stacking';

export interface StackCalibrationMasters {
  masters: StackCalibrationMaster[];
  notes: string[];
}

/** `preparing`: asked for and in the line while its frames and calibration
 *  are read; `replaced`: prepared into the builds `replaced_by` names. */
export type StackJobState =
  | 'preparing'
  | 'queued'
  | 'running'
  | 'completed'
  | 'failed'
  | 'cancelled'
  | 'replaced';

export type StackGroupState =
  | 'queued'
  | 'running'
  | 'ready'
  | 'skipped'
  | 'error'
  | 'cancelled';

export interface StackFrameDecision {
  image_id: number;
  disposition: 'excluded' | 'reference' | 'accepted' | 'rejected';
  reason: string | null;
  quality_score: number | null;
  matched_stars: number | null;
  registration_rms_pixels: number | null;
  registration_drift_pixels: number | null;
  /** Always null in replies: the server keeps each frame's mapping for itself. */
  registered_mapping: unknown | null;
  normalization_mean_gain: number | null;
  normalization_mean_offset: number | null;
  source_fingerprint: string | null;
  overlap_fraction: number | null;
  integrated_fraction: number | null;
  /** Per-channel noise measured after normalization; noise-weighted stacks only. */
  noise_sigma?: number[] | null;
  /** Per-channel weight in the stack mean; noise-weighted stacks only. The reference weighs 1. */
  integration_weight?: number[] | null;
}

export interface SimilarityTransform {
  scale: number;
  rotation_radians: number;
  translation_x: number;
  translation_y: number;
}

export interface ReferenceRegion {
  x: number;
  y: number;
  width: number;
  height: number;
}

export type ArtifactSearchState = 'queued' | 'running' | 'completed' | 'failed';

export interface ArtifactSearchResult {
  image_id: number;
  filter_name: string;
  acquired_unix_seconds: number | null;
  grading_status: number;
  score: number;
  peak_sigma: number;
  bright_fraction: number;
  dark_fraction: number;
  coverage_fraction: number;
  evidence: 'strong' | 'possible' | 'low';
  direction: 'bright' | 'dark' | 'mixed';
  morphology: 'ring' | 'broad_dark' | 'linear' | 'compact' | 'diffuse' | 'unclassified';
  crop_url: string;
}

export interface ArtifactSearchJob {
  schema_version: number;
  search_id: string;
  database_id: string;
  source_job_id: string;
  source_kind: 'mono' | 'color';
  group_index: number | null;
  artifact_revision: string;
  region: ReferenceRegion;
  state: ArtifactSearchState;
  phase: string;
  total_work_units: number;
  completed_work_units: number;
  created_unix_seconds: number;
  notes: string[];
  results: ArtifactSearchResult[];
  error: string | null;
}

export interface StackInputImage {
  image_id: number;
  grading_status: number;
}

export interface StackSkyOrientation {
  convention: 'north_up_east_left' | 'source_frame';
  version: number;
  /**
   * What decided the layout. A `north_up_east_left` stack names the solve it
   * was reprojected from. A `source_frame` stack names the anchor that chose
   * which way up it was published: the reference frame's own solved sky
   * rotation, its side of the pier, or — with neither available — which way
   * most of that stack's own exposure faced.
   */
  source:
    | 'cached_pixel_solve'
    | 'embedded_wcs'
    | 'stack_reference_solve'
    | 'sky_anchor'
    | 'pier_side'
    | 'exposure_majority';
  output_width: number;
  output_height: number;
  source_to_output: unknown;
}

/**
 * The order a build integrated its frames in, which decides what its
 * progressive signal-to-noise curve answers. `capture` starts with the best
 * registration reference, then follows the remaining frames chronologically;
 * `quality` puts the best-graded frames first and asks which are worth keeping.
 */
export type StackFrameOrder = 'capture' | 'quality';

/** One depth on a progressive signal-to-noise curve. */
export interface SnrPoint {
  frames: number;
  exposure_seconds: number;
  /** Pixel-to-pixel noise of the integration, in the stack's own units. */
  noise: number;
  background: number;
  signal: number;
  snr: number;
  channel_noise?: number[];
  coverage?: { covered_fraction: number; mean_depth: number } | null;
}

/** Where the curve stands, in one word. */
export type SnrVerdict = 'uncertain' | 'improving' | 'diminishing' | 'plateau' | 'degrading';

/** What the fitted trend says more frames would buy. A prediction. */
export interface SnrProjection {
  /** The gain being priced, as a multiplier: 1.05 is five percent. */
  gain: number;
  extra_frames: number;
  extra_seconds: number;
}

/** A span of the curve where the noise rose instead of falling. */
export interface SnrRegression {
  from_frames: number;
  to_frames: number;
  noise_increase: number;
}

export interface SnrAnalysis {
  measured_frames: number;
  measured_seconds: number;
  best_snr: number;
  final_noise: number;
  /** The exponent in `noise ∝ frames^b`, fitted over the deeper points. */
  noise_exponent: number;
  overall_noise_exponent: number;
  fit_r_squared: number;
  /** What perfect averaging gives: −0.5. */
  ideal_exponent: number;
  /** `noise_exponent` against the ideal, so 1 is textbook square-root gain. */
  efficiency: number;
  frames_for_90_percent: number | null;
  seconds_for_90_percent: number | null;
  frames_for_95_percent: number | null;
  seconds_for_95_percent: number | null;
  projections: SnrProjection[];
  regressions: SnrRegression[];
  verdict: SnrVerdict;
  summary: string;
}

export interface ProgressiveSnr {
  mosaic?: boolean;
  order: StackFrameOrder;
  points: SnrPoint[];
  /** Absent until three depths have been measured. */
  analysis: SnrAnalysis | null;
  /** Why the measured curve cannot support a fitted trend, when applicable. */
  analysis_reason?: string | null;
}

/** Where a channel's final rejection pass has read to. */
export interface FinalPassProgress {
  pass: number;
  passes: number;
  frame: number;
  frames: number;
}

/** The calibration master a channel is building, as Seiza reports it. */
export interface MasterBuildProgress {
  kind: 'bias' | 'dark' | 'dark_flat' | 'flat';
  filter?: string | null;
  stage: 'read' | 'reread' | 'integrate' | 'combine';
  /** Steps of the stage finished: frames, or tiles while a flat combines. */
  done: number;
  total: number;
  /** How far through this build, 0 to 1. It only grows. */
  fraction: number;
  /** Which build this is for the channel, from 1; a flat retry counts. */
  build?: number;
}

export interface StackGroupStatus {
  /** Present while, and after, the final rejection pass runs. */
  final_pass?: FinalPassProgress | null;
  /** Present while the channel builds a calibration master. */
  calibration_progress?: MasterBuildProgress | null;
  exposure_group?: ExposureGroup | null;
  index: number;
  target_id: number;
  target_name: string;
  filter_name: string;
  state: StackGroupState;
  phase: string;
  total_candidates: number;
  eligible_frames: number;
  quality_excluded: number;
  missing_files: number;
  /** Frames left out because the library cannot calibrate them properly;
   *  each frame's decision says why. */
  calibration_excluded?: number;
  processed_frames: number;
  /** Frames restored from a saved accumulator; zero for a fresh build. */
  reused_frames?: number;
  /** Why an existing checkpoint could not be extended, when that happened. */
  resume_note?: string | null;
  accepted_frames: number;
  rejected_frames: number;
  output_channels: number;
  /** What color calibration did for a one-shot-color stack's preview. */
  color_calibration?: StackColorCalibrationOutcome | null;
  /** Why the calibrated preview is out of date: a new solve or Gaia catalog. */
  color_calibration_outdated?: string | null;
  /** The Seiza stretch release that rendered the card preview. */
  preview_stretch_version?: string | null;
  /** Set each time the card preview is rendered again from the FITS. */
  preview_revision?: string | null;
  /** Temporary preview while stacking; never a source for processing or FITS downloads. */
  live_preview?: { url: string; accepted_frames: number } | null;
  sky_orientation: StackSkyOrientation | null;
  reference_image_id: number | null;
  total_exposure_seconds: number;
  preview_url: string | null;
  fits_url: string | null;
  /** The curve this build measured, and what it reads as. */
  snr?: ProgressiveSnr | null;
  /** Where the curve is published as JSON, beside the stack's own FITS. */
  snr_url?: string | null;
  error: string | null;
  calibration: AppliedCalibration;
  input_images: StackInputImage[];
  frames: StackFrameDecision[];
  /** Present on a stack made on a comet: the stars trail and the comet
   *  holds still. */
  comet?: StackGroupComet | null;
}

/**
 * A stack's coverage and rejection maps, on a grid of cells that covers the
 * stack. Each value is the mean over the pixels of its cell.
 */
export interface StackMaps {
  version: number;
  /** The stack's size in pixels, which the cells cover. */
  stack_width: number;
  stack_height: number;
  /** Cells across and down. */
  width: number;
  height: number;
  /** One for a mono stack, three for a color camera's stack. */
  channels: number;
  /** The frames the stack integrated: the most that can reach a pixel. */
  accepted_frames: number;
  /** The frames that reached a pixel: row by row from the top, a cell's channels together. */
  coverage: number[];
  /** The samples the stack left out at a pixel, in the order of `coverage`. */
  rejected?: number[];
}

/** How a stack made on a comet followed it. Pixels count from 0. */
export interface StackGroupComet {
  name: string;
  /** Where the track puts the nucleus in the reference frame. */
  reference_nucleus?: [number, number] | null;
  /** How far the comet moves in an hour, in reference pixels. */
  pixels_per_hour?: [number, number] | null;
  /** Whether the track is as seen from the site in the frames' headers. */
  from_site: boolean;
  /** The median distance between each frame's nucleus and the reference's
   *  after the frame was moved along the track, in pixels. */
  median_nucleus_offset?: number | null;
  /** How many frames showed a nucleus to measure. */
  measured_frames: number;
}

/**
 * How a stack build calibrates its lights. `auto` applies the safe masters
 * and refuses combinations that damage the result; `on` forces every
 * buildable master, including the refused combinations; `off` stacks raw
 * frames.
 */
export type CalibrationMode = 'auto' | 'on' | 'off';

export interface AppliedCalibration {
  /** Absent on artifacts recorded before the mode existed; those ran `auto`. */
  mode?: CalibrationMode;
  state: 'none' | 'matching' | 'incomplete' | 'applied' | 'off';
  bias_frames: number;
  dark_frames: number;
  dark_flat_frames: number;
  flat_frames: number;
  bias_master: string | null;
  dark_master: string | null;
  dark_flat_master: string | null;
  flat_master: string | null;
  warning: string | null;
  fingerprint: string;
  /**
   * The pedestal subtracted before flat division when the library holds no
   * bias or dark master, fitted from the lights. Absent for stacks that
   * calibrated with measured masters.
   */
  estimated_pedestal_adu?: number | null;
  /**
   * How many calibration sessions the group's lights partitioned into. A
   * multi-night stack calibrates each session with its own masters. Absent
   * or zero on artifacts recorded before sessions existed.
   */
  sessions?: number;
}

export interface StackPreviewJob {
  schema_version: number;
  job_id: string;
  /** Built by the automatic refresh rather than asked for. */
  automatic?: boolean;
  database_id: string;
  project_id: number;
  state: StackJobState;
  accepted_only: boolean;
  created_unix_seconds: number;
  artifact_revision: string;
  cache_version: number;
  stacking_version: string;
  /** The order every group integrated its frames in. */
  order?: StackFrameOrder;
  /** Normalized scoring policy used for frame admission. */
  scoring?: StackScoringSettings;
  /** How every group integrated its frames. */
  method?: StackMethod;
  groups: StackGroupStatus[];
  error: string | null;
  /** While preparing: what was asked for, in a few words. */
  preparing?: string;
  /** Once prepared: the builds this request became. */
  replaced_by?: string[];
}

/** Where a stack WBPP made came from. */
export interface WbppStackSource {
  master_file: string;
  output_dir: string;
  exposure_seconds: number | null;
  drizzle: boolean;
  autocrop: boolean;
  imported_unix_seconds: number;
  /** How many lights the run's log says the master integrated. */
  frames?: number | null;
  /** The run's log file name, when PSF Guard stored a copy with the stack. */
  log_name?: string | null;
}

/** What taking in a WBPP run's masters did. */
export interface WbppStackImport {
  imported: string[];
  skipped: string[];
  /** Masters already taken in, left as they were. */
  unchanged?: string[];
}

/** What a one-shot-color stack is split into. */
export type OscMode = 'rgb' | 'ha_oiii' | 'sii_oiii';

/** The one-shot-color stack a channel stack was split from. */
export interface OscBandSource {
  parent_job_id: string;
  parent_group_index: number;
  parent_artifact_revision: string;
  /** The filter of that stack's frames, such as L-eXtreme. */
  parent_filter_name: string;
  role: string;
  mode: OscMode;
  split_key: string;
}

/** The split of one filter's one-shot-color stacks: the job a chosen mode
 *  started, or the last step of a stack build. */
export interface OscSplitStatus {
  /** The job's id, which Stop takes. Absent for the split a build runs as its last step. */
  job_id?: string;
  database_id: string;
  project_id: number;
  filter_name: string;
  /** `queued` behind another split, `running`, or `failed` with `error`. */
  state: 'queued' | 'running' | 'failed';
  /** Stacks split or failed so far, of `stacks_total`. */
  stacks_done: number;
  stacks_total: number;
  error?: string;
}

/** One filter of a project's one-shot-color stacks, and what its stacks are split into. */
export interface OscFilterMode {
  filter_name: string;
  /** The saved mode, which the server splits in. */
  mode: OscMode;
  /** The mode the filter's name suggests. */
  suggested_mode: OscMode;
  own_responses: boolean;
  /** The split that waits, runs or failed; absent when none is pending and the last did not fail. */
  split?: OscSplitStatus;
}

/** A project's one-shot-color filters and the channel stacks split from their stacks. */
export interface OscChannels {
  filters: OscFilterMode[];
  channels: LatestStackPreviewGroup[];
}

export interface LatestStackPreviewGroup {
  /** Set when WBPP made this stack and PSF Guard only took it in. */
  wbpp?: WbppStackSource | null;
  /** Set when this stack is one channel split from a one-shot-color stack. */
  osc?: OscBandSource | null;
  job_id: string;
  artifact_revision: string;
  accepted_only: boolean;
  created_unix_seconds: number;
  cache_version: number;
  /** The order this artifact integrated its frames in; old artifacts used capture order. */
  order?: StackFrameOrder;
  /** Scoring policy used by this artifact; old artifacts used calibrated defaults. */
  scoring?: StackScoringSettings;
  /** How this artifact integrated its frames. */
  method?: StackMethod;
  group: StackGroupStatus;
}

export interface LatestStackPreviews {
  schema_version: number;
  database_id: string;
  project_id: number;
  updated_unix_seconds: number;
  groups: LatestStackPreviewGroup[];
}

export type StackActivityKind = 'mono' | 'color' | 'processing';

/** What a stretch, deconvolution or RC-Astro run does and where it stands. */
export interface StackProcessingActivity {
  /** "BlurXTerminator", "Deconvolution", "Stretch", or a chain's steps joined. */
  operation: string;
  /** The channel it works on, such as "R". */
  channel: string;
  /** The stack build and channel group it processes. The channel name
   *  alone can match several groups of one build. */
  stack_job_id?: string;
  group_index?: number;
  /** The step under way while it runs. */
  stage?: string | null;
  /** How far it has got, 0..1, when its step can say. */
  fraction?: number | null;
  /** What holds the stack worker while it waits. */
  waiting_for?: string | null;
  started_unix_seconds?: number | null;
  /** Whether Stop can end it while it runs; an RC-Astro tool can be killed. */
  stoppable: boolean;
}

/** One queued or running stack build or processing run, reported across databases. */
export interface StackActivityEntry {
  kind: StackActivityKind;
  job_id: string;
  database_id: string;
  project_id: number;
  /** The target of the work in flight, when it has one target. */
  target_id?: number | null;
  state: StackJobState;
  label: string;
  detail: string;
  processed_units: number;
  total_units: number;
  created_unix_seconds: number;
  /** Started by the automatic refresh, not by a person. */
  automatic?: boolean;
  /** Place in the line of waiting builds, 0 next; null once running. */
  queue_position?: number | null;
  /** The progress in words, such as the final rejection pass's place. */
  progress_label?: string | null;
  /** Only on `processing` entries. */
  processing?: StackProcessingActivity | null;
}

/** An automatic refresh still waiting for its frames or grades to settle. */
export interface ScheduledRefresh {
  database_id: string;
  database_name: string;
  /** null refreshes every followed project of the database. */
  project_id: number | null;
  project_name: string | null;
  reason: 'arrival' | 'sync' | 'grade' | 'scoring';
  due_in_seconds: number;
  /**
   * The channels it expects to restack, then the ones it will stack for the
   * first time (marked "(new)"). The server lists no refresh that expects
   * to do nothing.
   */
  channels?: string[];
  /** Due, and waiting for a quality analysis to finish rather than settling. */
  waiting?: boolean;
  /** What it waits for, in words that fit "Waiting for …". */
  waiting_for?: string | null;
}

/** Processing re-applied to a refreshed stack, waiting for its turn. */
export interface WaitingReapply {
  database_id: string;
  project_id: number;
  target_id?: number | null;
  /** The channel, such as `M44 · R`. */
  label: string;
  /** Following a build a person started: their work, not automatic. */
  personal?: boolean;
  /** What it waits for, in words that fit "Waiting for …". */
  waiting_for?: string | null;
}

export interface StackActivity {
  schema_version: number;
  active: StackActivityEntry[];
  /** Automatic refreshes, soonest first: settling, or due and `waiting`. */
  scheduled?: ScheduledRefresh[];
  /** Re-applies of processing waiting for their turn, out of the line. */
  waiting_reapplies?: WaitingReapply[];
}

export interface StackViewProcessingRequest extends StackStretchRequest {
  deconvolution?: StackDeconvolutionConfig | null;
  rc_astro?: RcAstroProcessing | null;
  /** One-shot-color stacks only; the server calibrates when this is absent. */
  color_calibration?: StackColorCalibration | null;
}

export interface RcAstroStepResult {
  tool: string;
  name: string;
  ml_version: number | null;
  /** What ran the step when it is not an RC-Astro tool: the noise model's
   *  name, backend and Seiza version. */
  version?: string;
  device?: string;
  warnings: string[];
}

export interface StackRcAstroResult {
  /** The rc-astro CLI's version; empty when no RC-Astro tool ran. */
  cli_version: string;
  steps: RcAstroStepResult[];
  has_stars: boolean;
}

/** A 202 poll answer while a detached processing run waits or computes. */
export interface StackStretchPendingProgress {
  pending: true;
  /**
   * The step under way, e.g. "RC-Astro StarXTerminator". While the run waits
   * for the stack worker, what it waits for: "Waiting for the stack build of
   * M44 · Ha to finish".
   */
  stage?: string;
  /** The chain's overall fraction complete in 0..1; absent while waiting. */
  fraction?: number;
  /** Waiting in the line for the stack worker. */
  queued?: boolean;
  /** What holds the worker while the run waits: "the stack build of M44 · Ha". */
  waiting_for?: string;
  /** Place in the line, 0 next. */
  queue_position?: number;
}

export interface StackDeconvolutionChannelDiagnostics {
  input_flux: number;
  output_flux: number;
  input_peak: number;
  output_peak: number;
}

export interface StackDeconvolutionResult {
  config: StackDeconvolutionConfig;
  channels: StackDeconvolutionChannelDiagnostics[];
}

export interface StackStretchStatistics {
  min: number;
  max: number;
  median: number;
  mad: number;
  count: number;
}

export interface StackStretchPreview {
  schema_version: number;
  stretch_id: string;
  stretch_version: string;
  deconvolution_version: string | null;
  deconvolution_id: string | null;
  config: StackStretchRequest & { max_analysis_samples: number };
  request?: StackViewProcessingRequest;
  resolved_plan: unknown;
  source_transfer: 'linear' | 'display_referred';
  input_range: { black: number; white: number } | null;
  linked_statistics: StackStretchStatistics;
  channel_statistics: Array<StackStretchStatistics | null>;
  luminance_statistics: StackStretchStatistics | null;
  deconvolution: StackDeconvolutionResult | null;
  /** What color calibration did for a one-shot-color stack. */
  color_calibration?: StackColorCalibrationOutcome | null;
  /** Why this processing is out of date: a new solve or Gaia catalog. */
  color_calibration_outdated?: string | null;
  rc_astro?: StackRcAstroResult | null;
  rc_astro_id?: string | null;
  preview_url: string;
  original_preview_url: string;
  fits_url: string | null;
  /** Present when star removal kept a stars image. */
  stars_preview_url?: string | null;
  stars_original_preview_url?: string | null;
  stars_fits_url?: string | null;
  /**
   * Present when this is the stack's previous revision's result, shown while
   * the server runs the same processing on the refreshed stack.
   */
  reprocessing?: StackReprocessing | null;
}

/** How the processing carried from a stack's previous revision stands. */
export interface StackReprocessing {
  state: 'waiting' | 'queued' | 'running' | 'failed';
  /** The revision the shown result was made from. */
  from_revision: string;
  /** The re-apply's run, once queued: its row in the background jobs. */
  run_id?: string | null;
  error?: string | null;
}

export type StackColorKind = 'rgb' | 'lrgb' | 'narrowband';

export type StackColorCombination = 'emission' | 'broadband_structure';

export type StackColorStars = 'automatic' | 'rgb' | 'narrowband' | 'none';

export type StackNarrowbandPalette =
  | 'sho'
  | 'soh'
  | 'hso'
  | 'hos'
  | 'osh'
  | 'ohs'
  | 'hoo'
  | 'foraxx-sho'
  | 'foraxx-hoo';

export interface StackColorSource {
  label?: string;
  exposure_group?: ExposureGroup | null;
  role: StackColorRole;
  filter_name: string;
  job_id: string;
  group_index: number;
  artifact_revision: string;
  accepted_frames: number;
  /** WBPP made this channel's stack; it records no frame count. */
  wbpp?: boolean;
  /** Integrated exposure of the channel stack, in seconds. */
  total_exposure_seconds?: number | null;
  reference_image_id: number | null;
  sky_orientation: StackSkyOrientation | null;
  registration_transform: SimilarityTransform | null;
}

export interface StackColorSourceReference {
  job_id: string;
  group_index: number;
  artifact_revision: string;
}

export type StackColorInputSources = Partial<Record<StackColorRole, StackColorSourceReference>>;

export interface StackContinuumResult {
  role: StackColorRole;
  references: StackColorRole[];
  status: 'applied' | 'manual' | 'skipped' | 'disabled';
  detail: string;
  plan?: { coefficients: number[]; referenceFluxRatios: number[]; origin: string; psfMatching?: { targetFwhm: number; measuredFwhm: number[]; kernelSigma: number[] } | null } | null;
  diagnostics?: { candidateStars: number; eligibleStars: number; sampledStars: number; usedStars: number; validationStars: number; validationFractionalRms: number | null; samplingStabilityRms: number | null; rejected: Record<string, number>; psfMatching?: { targetFwhm: number; measuredFwhm: number[]; kernelSigma: number[] } | null; pixelValidation?: { clippedStars?: number; clippedProfiles?: number; clippedMaxAbsoluteFraction?: number | null; stars: number; p90AbsoluteFraction: number; medianCoreFraction: number; medianHaloFraction: number; limit: number; accepted: boolean } | null } | null;
  flux_cache_id?: string | null;
  flux_unit?: string | null;
  flux_fits_url?: string | null;
  flux_report_url?: string | null;
  residual_fits_url?: string | null;
  residual_preview_url?: string | null;
  report_url?: string | null;
  clipping_maps: boolean;
  background_offset?: number | null;
}

export type StackColorCalibrationSkipReason =
  | 'no_plate_solve'
  | 'no_mosaic_solve'
  | 'no_gaia_catalog'
  | 'too_few_stars'
  | 'failed';

export interface StackColorFit {
  intercept: number;
  slope: number;
  scatter: number;
  stars: number;
}

export type StackColorCalibrationOutcome =
  | {
      status: 'calibrated';
      /** R, G, B multipliers on the normalized channels; green's is 1. */
      gains: [number, number, number];
      offsets: [number, number, number];
      background: [number, number, number];
      white_bp_rp: number;
      red_fit: StackColorFit;
      blue_fit: StackColorFit;
      aperture_radius: number;
      stars_offered: number;
      stars_measured: number;
      /** Stars behind the weaker of the two fits. */
      stars_used: number;
      /** The channels had stretches of their own, applied one by one after
       *  calibration, which undoes most of the balance. */
      stretched_separately?: boolean;
      /** `spectral` when the filters' and sensor's curves predicted the
       *  stars' colors; absent when the stars' colors were fitted. */
      model?: 'photometric' | 'spectral';
      /** The gains were measured on the stacks as loaded, because a star
       *  removal ran on the channels first. */
      measured_before_star_removal?: boolean;
      /** Why the chosen filters' curves were not used. */
      without_curves?: string;
      /** Measured stars whose fetched Gaia XP spectra predicted their
       *  colors, rather than black bodies. */
      stars_with_spectra?: number;
      /** The Gaia release whose catalog the stars were measured against;
       *  absent for DR3. */
      gaia_release?: 'dr3' | 'dr4';
      /** The Gaia DR4 sky cells the picture touches, when it was not
       *  measured against DR4. A picture inside one cell can be measured
       *  against that cell's catalog once it is installed. */
      gaia_dr4_cells?: number[];
    }
  | {
      status: 'skipped';
      reason: StackColorCalibrationSkipReason;
      detail: string;
      /** The Gaia DR4 sky cells the picture touches. */
      gaia_dr4_cells?: number[];
    };

export interface StackBackgroundFit {
  width: number;
  height: number;
  channels: number;
  model:
    | { kind: 'polynomial'; degree: number; coefficients: number[][] }
    | {
        kind: 'radial_basis';
        smoothing: number;
        centers: number[][];
        coefficients: number[][];
      }
    | { kind: 'grid'; columns: number; rows: number; values: number[][] };
  reference: number[];
  samples: Array<{
    x: number;
    y: number;
    values: number[];
    dispersion: number;
    weight: number;
    status: 'accepted' | 'rejected_noise' | 'rejected_residual';
  }>;
  diagnostics: {
    candidate_samples: number;
    accepted_samples: number;
    rejected_noise: number;
    rejected_residual: number;
    rejection_iterations: number;
    sample_radius: number;
    protected_regions: number;
    model_selection?: {
      selected: string;
      candidates: Array<{ model: string; validation_error: number }>;
    };
  };
}

export interface StackBackgroundProtection {
  reference_image_id: number;
  catalog_version: string | null;
  object_names: string[];
  region_count: number;
  region_fingerprint: string;
}

export type StackColorProgressState =
  | 'pending'
  | 'running'
  | 'completed'
  | 'skipped'
  | 'reused'
  | 'failed';

export type StackColorProgressPhase =
  | 'loading_sources'
  | 'joining_comet'
  | 'background_preparation'
  | 'registering_sources'
  | 'deconvolving_inputs'
  | 'aligning_sources'
  | 'normalizing_inputs'
  | 'rc_astro_color'
  | 'separating_stars'
  | 'calibrating_color'
  | 'stretching_inputs'
  | 'balancing_narrowband'
  | 'rc_astro_inputs'
  | 'composing_color'
  | 'stretching_output'
  | 'writing_fits'
  | 'rendering_original'
  | 'rendering_screen'
  | 'publishing_artifacts';

export interface StackColorPhaseProgress {
  phase: StackColorProgressPhase;
  label: string;
  state: StackColorProgressState;
  completed_units: number;
  total_units: number;
}

export interface StackColorProgress {
  completed_units: number;
  total_units: number;
  active_phase: StackColorProgressPhase | null;
  current_role: StackColorRole | null;
  current_stage: number | null;
  stage_count: number | null;
  phases: StackColorPhaseProgress[];
}

export type StackColorCrop = 'none' | 'bounds' | 'inscribed';

export interface StackColorChannelCoverage {
  role: StackColorRole | null;
  name: string;
  covered_pixels: number;
  center_offset_pixels: number;
  off_center: boolean;
}

export interface StackColorCropReport {
  grid_width: number;
  grid_height: number;
  x: number;
  y: number;
  width: number;
  height: number;
  retained_fraction: number;
  channels: StackColorChannelCoverage[];
}

/** Cached linear SXT outputs referenced by the final composition. */
export type StackLinearStarSeparation = StackRcAstroResult & {
  cache_id: string;
  processing: RcAstroProcessing;
  fits_url: string;
  stars_fits_url?: string | null;
};

/** What a comet picture joined: each channel's stack made on the comet. */
export interface StackColorComet {
  name: string;
  /** The moment every channel's comet was moved to, as a Julian date (UTC). */
  julian_date: number;
}

export interface StackColorJob {
  automatic_palette?: boolean;
  comet?: StackColorComet | null;
  stars?: StackColorStars | null;
  narrowband_resolution?: {
    stars: StackColorStars;
    detail: string;
    available_sources: string;
    rc_astro_ids: string[];
    color_calibration?: StackColorCalibrationOutcome | null;
    rgb_star_processing?: (StackRcAstroResult & { fits_url: string; stars_fits_url?: string | null }) | null;
    nebula_star_separation?: StackLinearStarSeparation | null;
    rgb_star_separation?: StackLinearStarSeparation | null;
  } | null;
  narrowband_balance?: { channels: {
    channel: string; status: string; reason: string | null; samples: number;
    median: number | null; background: number | null; positiveDeviation: number | null; midtone: number | null;
  }[] } | null;
  source_family_key?: string;
  schema_version: number;
  job_id: string;
  database_id: string;
  project_id: number;
  target_id: number;
  target_name: string;
  kind: StackColorKind;
  combination?: StackColorCombination | null;
  continuum?: StackContinuumResult[];
  palette: StackNarrowbandPalette | null;
  label: string;
  state: StackJobState;
  phase: string;
  processed_channels: number;
  total_channels: number;
  progress: StackColorProgress;
  created_unix_seconds: number;
  artifact_revision: string;
  cache_version: number;
  stacking_version: string;
  compose_version: string;
  background_version: string;
  deconvolution_version: string;
  linear_input_id: string | null;
  sources: StackColorSource[];
  crop: StackColorCrop;
  crop_report: StackColorCropReport | null;
  processing: StackColorProcessing | null;
  resolved_input_stretches: Partial<Record<StackColorRole, unknown[]>>;
  resolved_input_deconvolutions: Partial<Record<StackColorRole, StackDeconvolutionResult>>;
  resolved_input_rc_astro?: Partial<Record<StackColorRole, StackRcAstroResult & {
    fits_url: string;
    stars_fits_url?: string | null;
  }>>;
  /** The RC-Astro result on the color channels together. */
  resolved_color_rc_astro?: StackRcAstroResult & {
    fits_url: string;
    stars_fits_url?: string | null;
  } | null;
  resolved_output_stretches: unknown[];
  /** For a build that follows the channel cards: what each card had applied
   *  when the build was prepared. A card that changed since makes the build
   *  out of date. */
  followed_channel_processing?: Partial<Record<StackColorRole, {
    deconvolution?: StackDeconvolutionConfig;
    rc_astro?: RcAstroProcessing;
  }>>;
  resolved_backgrounds: Partial<Record<StackColorRole, StackBackgroundFit>>;
  resolved_background_protection: Partial<Record<StackColorRole, StackBackgroundProtection>>;
  background_protection_fallbacks: Partial<Record<StackColorRole, string>>;
  /** What color calibration did; absent when it was off or never ran. */
  color_calibration?: StackColorCalibrationOutcome | null;
  preview_url: string;
  fits_url: string;
  error: string | null;
  outdated: boolean;
  outdated_reason: string | null;
  /** While its request is prepared: what was asked for, in a few words. */
  preparing?: string;
  /** The composition a request being prepared became. */
  replaced_by?: string[];
}

export interface StackColorAvailableRole {
  role: StackColorRole;
  filter_name: string;
}

export interface StackColorTargetAvailability {
  source_candidates?: StackColorSource[];
  target_id: number;
  target_name: string;
  available_roles: StackColorAvailableRole[];
  ambiguous_roles: StackColorRole[];
  unmapped_filters: string[];
  rgb_available: boolean;
  lrgb_available: boolean;
  narrowband_palettes: StackNarrowbandPalette[];
  /** The comet the target's channels were also stacked on. */
  comet?: string;
}

export interface StackColorCatalog {
  schema_version: number;
  database_id: string;
  project_id: number;
  targets: StackColorTargetAvailability[];
  jobs: StackColorJob[];
}
