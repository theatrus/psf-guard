// Generated from the server's Rust types by src/server/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

import type { ExposureGroup, AstrometryCatalogFileSignature } from './common';

import type { StackMethod, StackScoringSettings } from './stacking';

export type StackJobState = "queued" | "running" | "completed" | "failed" | "cancelled" | "preparing" | "replaced";

export type StackGroupState = "queued" | "running" | "ready" | "skipped" | "error" | "cancelled";

export type StackActivityKind = "mono" | "color" | "processing";

export type ArtifactSearchState = "queued" | "running" | "completed" | "failed";

export type ArtifactMorphology = "ring" | "broad_dark" | "linear" | "compact" | "diffuse" | "unclassified";

/**
 * How a stack asks for calibration. `Auto` applies every master that can be
 * built and refuses combinations that would damage the result (a flat with
 * no bias or dark master). `On` applies whatever can be built, including the
 * combinations `Auto` refuses. `Off` stacks the raw lights.
 */
export type CalibrationMode = "auto" | "on" | "off";

/**
 * One calibration session of a stack group, as recorded on the artifact.
 */
export type CalibrationSessionDetail = {
  /**
   * The session's selection fingerprint.
   */
  fingerprint: string;
  /**
   * The masters the session actually applied.
   */
  masters_signature: string;
  /**
   * The fitted pedestal the session's flat divided under, when one was.
   */
  estimated_pedestal_adu: number | null;
  /**
   * How many of the group's lights calibrate in this session.
   */
  lights: number;
};

/**
 * Which part of a master build is running, as Seiza reports it.
 */
export type MasterBuildStage = "read" | "reread" | "integrate" | "combine";

/**
 * How a stack made on a comet placed one frame, in the reference frame's
 * pixels.
 */
export type StackFrameComet = {
  /**
   * How far the frame was moved after its stars were registered: the
   * comet's motion between the reference's time and this frame's.
   */
  shift: [number, number];
  /**
   * Where the frame's nucleus was measured once moved, less where the
   * reference's was: how far the comet's track missed. Absent when
   * either nucleus could not be measured.
   */
  nucleus_offset?: [number, number] | null;
};

/**
 * Spatial depth of a mosaic, from the accumulator's valid observation counts.
 */
export type SnrCoverage = {
  covered_fraction: number;
  /**
   * Mean accepted observations per covered sample, averaged over channels.
   */
  mean_depth: number;
};

/**
 * Where the curve stands, in one word.
 */
export type SnrVerdict = "uncertain" | "improving" | "diminishing" | "plateau" | "degrading";

/**
 * The order a build pushes its frames in, which decides what its curve
 * answers.
 */
export type StackFrameOrder = "capture" | "quality";

/**
 * What the three planes of a one-shot-color stack are split into. It is
 * chosen per filter: a frame set's FILTER value.
 */
export type OscMode = "rgb" | "ha_oiii" | "sii_oiii";

/**
 * What a channel stack is in a color picture: its filter.
 */
export type StackColorRole = "luminance" | "red" | "green" | "blue" | "ha" | "oiii" | "sii";

/**
 * Where a comet stack holds its comet, and the line its nucleus drew among
 * the stars while the frames were taken, in the stack's pixels.
 */
export type StackedComet = {
  /**
   * The nucleus in the comet stack, where the reference frame has it.
   */
  nucleus: [number, number];
  /**
   * The ends of the line the nucleus drew across a stack of the same
   * frames made on the stars.
   */
  path: [[number, number], [number, number]];
  /**
   * How far the comet moves in an hour, in the stack's pixels, and the
   * moment the stack holds it (the reference frame's mid-exposure, as a
   * Julian date in UTC). Absent from a stack Seiza made on its own.
   */
  motion?: CometMotion | null;
};

/**
 * A comet's motion across a stack, and the moment the stack holds it.
 */
export type CometMotion = {
  pixels_per_hour: [number, number];
  julian_date: number;
};

/**
 * The sensor a calibration predicts star colors through.
 */
export type CalibrationSensor = "auto" | "sony_imx571" | "sony_imx455" | "sony_imx585" | "sony_imx533" | "sony_imx571_color" | "sony_imx455_color" | "sony_imx585_color" | "sony_imx533_color" | "sony_imx294_color";

/**
 * A channel's stack made on the comet, and where the comet lies in it.
 */
export type StackColorCometStack = {
  /**
   * The comet's name, as the stack's card gives it.
   */
  name: string;
  stacked: StackedComet;
  role: StackColorRole;
  filter_name: string;
  label: string;
  exposure_group: ExposureGroup | null;
  job_id: string;
  group_index: number;
  artifact_revision: string;
  accepted_frames: number;
  /**
   * The external stacking program made this channel's stack; it records
   * no frame count.
   */
  wbpp?: boolean;
  /**
   * Integrated exposure of the channel stack, in seconds. `None` on a
   * color artifact composed before the total was recorded.
   */
  total_exposure_seconds: number | null;
  reference_image_id: number | null;
  sky_orientation: StackSkyOrientation | null;
  registration_transform: import('../../api/types/stackPreviews').SimilarityTransform | null;
};

export type StackColorStars = "automatic" | "rgb" | "narrowband" | "none";

export type StackNarrowbandResolution = {
  stars: StackColorStars;
  detail: string;
  available_sources: string;
  rc_astro_ids: Array<string>;
  color_calibration?: import('../../api/types/stackPreviews').StackColorCalibrationOutcome;
  rgb_star_processing?: StackColorRcAstroResult | null;
  nebula_star_separation?: import('../../api/types/stackPreviews').StackLinearStarSeparation;
  rgb_star_separation?: import('../../api/types/stackPreviews').StackLinearStarSeparation;
};

export type StackCombinedColorRecipe = "emission" | "broadband_structure";

export type LiveStackPreview = {
  url: string;
  accepted_frames: number;
};

/**
 * Where a split of one filter's stacks stands.
 */
export type OscSplitState = "queued" | "running" | "failed";

/**
 * Why a project is due for a refresh. The reason sets the settling delay.
 */
export type StackRefreshReason = "arrival" | "sync" | "grade" | "scoring";

/**
 * How a carried result's re-apply stands, for the card.
 */
export type StackReprocessingState = "waiting" | "queued" | "running" | "failed";

export type StackStretchInputRange = {
  black: number;
  white: number;
};

export type StackStretchSourceTransfer = "linear" | "display_referred";

/**
 * What a calibration rests on, fixed when the job is prepared. It is part
 * of the job's cache identity, so a new solve or a newly installed catalog
 * makes a new preview.
 */
export type StackColorCalibrationBasis = {
  /**
   * A generated mosaic has its own pixel solve, without an acquired-image ID.
   */
  mosaic_canvas?: boolean;
  /**
   * Available solver resources while an unsolved mosaic is awaiting a retry.
   */
  mosaic_retry_fingerprint?: string | null;
  /**
   * The acquired reference frame; absent for a generated mosaic canvas.
   */
  reference_image_id: number | null;
  /**
   * SHA-256 of the reference-frame or mosaic-canvas pixel solve.
   */
  solution_fingerprint: string | null;
  /**
   * The Gaia photometry file, when one is installed.
   */
  catalog: AstrometryCatalogFileSignature | null;
  /**
   * The release of Seiza's color composition that calibrates,
   * `seiza_compose::OUTPUT_VERSION`. Empty in a record from before PSF
   * Guard recorded it, which is then out of date.
   */
  compose_version: string;
  /**
   * The sensor whose curve predicts the stars' colors, once an automatic
   * sensor is found from the camera; absent without a filter set.
   */
  sensor?: CalibrationSensor | null;
  /**
   * The installed Gaia XP spectra catalog, by file name, size and
   * modification time, when the calibration predicts through curves:
   * installing or replacing it makes the calibration out of date.
   */
  gaia_spectra?: string | null;
  /**
   * The space a calibration through curves carried red, green and blue
   * into, [`PREVIEW_SPACE`]. Absent in a record from before PSF Guard
   * converted them, which is then out of date.
   */
  space?: 'srgb' | 'display_p3' | 'rec2020';
  /**
   * The Julian year the reference frame was taken, which Gaia DR4
   * positions are moved to ([`basis_epoch`]). Absent while no Gaia DR4
   * file is installed, so a record or a key made before DR4 catalogs
   * stays the same, and absent when the plate solve records no date.
   */
  observation_epoch?: number | null;
};

/**
 * How a color preview is trimmed to the sky every channel covers.
 *
 * Registering one filter stack onto another leaves blank edges where a source
 * frame did not reach. Previews default to keeping them, which is the shape
 * every earlier release produced.
 */
export type StackColorCrop = "none" | "bounds" | "inscribed";

export type StackColorKind = "rgb" | "lrgb" | "narrowband";

export type StackColorProgressPhase = "loading_sources" | "background_preparation" | "registering_sources" | "joining_comet" | "deconvolving_inputs" | "rc_astro_inputs" | "aligning_sources" | "normalizing_inputs" | "measuring_continuum" | "subtracting_continuum" | "rc_astro_color" | "separating_stars" | "calibrating_color" | "stretching_inputs" | "balancing_narrowband" | "composing_color" | "stretching_output" | "writing_fits" | "rendering_original" | "rendering_screen" | "publishing_artifacts";

export type StackColorProgressState = "pending" | "running" | "completed" | "skipped" | "reused" | "failed";

export type StackColorRcAstroResult = {
  fits_url: string;
  stars_fits_url: string | null;
  /**
   * The rc-astro CLI's version; empty when no RC-Astro tool ran.
   */
  cli_version: string;
  steps: Array<RcAstroStepResult>;
  /**
   * Whether a stars image was produced and stored beside the result.
   */
  has_stars: boolean;
};

export type StackNarrowbandPalette = "sho" | "soh" | "hso" | "hos" | "osh" | "ohs" | "hoo" | "foraxx-sho" | "foraxx-hoo";

export type StackFrameDecision = {
  image_id: number;
  disposition: 'excluded' | 'reference' | 'accepted' | 'rejected';
  reason: string | null;
  quality_score: number | null;
  matched_stars: number | null;
  registration_rms_pixels: number | null;
  registration_drift_pixels: number | null;
  registered_mapping: unknown;
  normalization_mean_gain: number | null;
  normalization_mean_offset: number | null;
  source_fingerprint: string | null;
  overlap_fraction: number | null;
  integrated_fraction: number | null;
  /**
   * Per-channel noise Seiza measured on this frame after normalization.
   * Present only for an admitted frame of a noise-weighted stack.
   */
  noise_sigma?: Array<number>;
  /**
   * Per-channel weight this frame carried in the stack mean. Present only
   * for an admitted frame of a noise-weighted stack; the reference weighs
   * 1. The final rejection pass replays with exactly these weights.
   */
  integration_weight?: Array<number>;
  /**
   * How a stack made on a comet placed this admitted frame. Absent for a
   * stack made on the stars.
   */
  comet?: StackFrameComet;
};

export type ArtifactSearchResult = {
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
  morphology: ArtifactMorphology;
  crop_url: string;
};

export type ArtifactSearchJob = {
  schema_version: number;
  search_id: string;
  database_id: string;
  source_job_id: string;
  source_kind: 'mono' | 'color';
  group_index: number | null;
  artifact_revision: string;
  region: import('../../api/types/stackPreviews').ReferenceRegion;
  state: ArtifactSearchState;
  phase: string;
  total_work_units: number;
  completed_work_units: number;
  created_unix_seconds: number;
  notes: Array<string>;
  results: Array<ArtifactSearchResult>;
  error: string | null;
};

export type StackInputImage = {
  image_id: number;
  grading_status: number;
};

export type StackSkyOrientation = {
  convention: 'north_up_east_left' | 'source_frame';
  version: number;
  source: string;
  output_width: number;
  output_height: number;
  source_to_output: unknown;
};

/**
 * One depth on the curve.
 */
export type SnrPoint = {
  /**
   * Frames the accumulator had taken when this was measured.
   */
  frames: number;
  /**
   * Their exposure, summed.
   */
  exposure_seconds: number;
  /**
   * Pixel-to-pixel noise of the integration, in the stack's own units.
   */
  noise: number;
  /**
   * Median sample.
   */
  background: number;
  /**
   * How far the brightest one percent sits above the background.
   */
  signal: number;
  /**
   * `signal / noise`.
   */
  snr: number;
  /**
   * Per-channel noise. One entry for mono, three for a debayered stack.
   */
  channel_noise: Array<number>;
  /**
   * The mosaic canvas sampled at this depth. Older curves did not record it.
   */
  coverage?: SnrCoverage;
};

/**
 * What the fitted trend says more frames would buy. A prediction, not a
 * measurement.
 */
export type SnrProjection = {
  /**
   * The gain being priced, as a multiplier: 1.05 is five percent.
   */
  gain: number;
  /**
   * Frames the trend says it takes, on top of the ones already stacked.
   */
  extra_frames: number;
  /**
   * Those frames at this stack's average exposure.
   */
  extra_seconds: number;
};

/**
 * A span of the curve where the noise rose instead of falling.
 */
export type SnrRegression = {
  from_frames: number;
  to_frames: number;
  /**
   * How far the noise rose across the span, as a fraction of where it
   * started.
   */
  noise_increase: number;
};

/**
 * The reading of a finished curve.
 */
export type SnrAnalysis = {
  measured_frames: number;
  measured_seconds: number;
  best_snr: number;
  final_noise: number;
  /**
   * The exponent in `noise ∝ frames^b`, fitted over the deeper part of the
   * curve — the part that describes where the stack is now.
   */
  noise_exponent: number;
  /**
   * The same fit over every point.
   */
  overall_noise_exponent: number;
  /**
   * How well the deeper part fits a power law, from 0 to 1.
   */
  fit_r_squared: number;
  /**
   * What perfect averaging gives: −0.5.
   */
  ideal_exponent: number;
  /**
   * `noise_exponent` against the ideal, so 1.0 is textbook square-root
   * improvement and 0 is a flat curve.
   */
  efficiency: number;
  /**
   * The first depth that reached nine tenths of the best measured ratio.
   */
  frames_for_90_percent: number | null;
  seconds_for_90_percent: number | null;
  /**
   * The same for nineteen twentieths.
   */
  frames_for_95_percent: number | null;
  seconds_for_95_percent: number | null;
  projections: Array<SnrProjection>;
  regressions: Array<SnrRegression>;
  verdict: SnrVerdict;
  /**
   * One sentence a reader can act on.
   */
  summary: string;
};

/**
 * A group's curve and what it means.
 */
export type ProgressiveSnr = {
  mosaic?: boolean;
  order: StackFrameOrder;
  points: Array<SnrPoint>;
  /**
   * Absent until three depths have been measured, or when their exposure
   * durations cannot support the frame-count model.
   */
  analysis: SnrAnalysis | null;
  /**
   * Why a complete measured curve cannot be modeled. An ordinary partial
   * curve has neither an analysis nor a reason.
   */
  analysis_reason?: string;
};

/**
 * How far the final rejection pass has got: reading each admitted frame
 * once, then integrating, two stages. A pass with no room for its scratch
 * files reads each frame once per pass instead, three passes.
 */
export type FinalPassProgress = {
  /**
   * 1-based.
   */
  pass: number;
  passes: number;
  /**
   * Frames read in this pass, 1-based.
   */
  frame: number;
  frames: number;
};

/**
 * Where a master build has got to, for a stack card: Seiza's stage and
 * step count, and how far through the whole build that puts it.
 */
export type MasterBuildProgress = {
  kind: import('../../api/types/common').CalibrationKind;
  filter?: string;
  stage: MasterBuildStage;
  /**
   * Steps of the stage finished: frames, or tiles while a flat combines.
   */
  done: number;
  total: number;
  /**
   * How far through this build, 0 to 1. It only grows.
   */
  fraction: number;
  /**
   * Which build this is for the channel, from 1; a flat retry counts.
   */
  build: number;
};

export type StackGroupStatus = {
  index: number;
  /**
   * Catalog target ID, or the negative project ID for an integrated mosaic.
   */
  target_id: number;
  target_name: string;
  filter_name: string;
  exposure_group: ExposureGroup | null;
  state: StackGroupState;
  phase: string;
  total_candidates: number;
  eligible_frames: number;
  quality_excluded: number;
  missing_files: number;
  /**
   * Frames left out because they cannot be calibrated properly: no
   * matching flat, no bias or dark, or flats past the age limit, where
   * the library holds such frames for their sensor. Each frame's reason
   * is on its decision.
   */
  calibration_excluded: number;
  processed_frames: number;
  accepted_frames: number;
  rejected_frames: number;
  /**
   * Frames restored from a saved accumulator instead of being registered
   * and integrated again. Zero for a from-scratch build.
   */
  reused_frames: number;
  /**
   * Why a checkpoint that existed could not be extended, when that
   * happened. Absent for a resumed build and for a first build.
   */
  resume_note: string | null;
  output_channels: number;
  sky_orientation: StackSkyOrientation | null;
  reference_image_id: number | null;
  /**
   * What color calibration did for a one-shot-color stack's preview.
   * The stack's FITS stays as integrated.
   */
  color_calibration?: import('../../api/types/stackPreviews').StackColorCalibrationOutcome;
  /**
   * The solve and Gaia catalog that calibration rested on.
   */
  color_calibration_basis?: StackColorCalibrationBasis;
  /**
   * Why the calibrated preview is out of date, worked out when the stack
   * is served: a new solve or Gaia catalog since. Never stored.
   */
  color_calibration_outdated?: string;
  /**
   * The Seiza stretch release that rendered the card preview. Absent on
   * a manifest written before it was recorded, whose preview
   * [`JOB_ID_STRETCH_VERSION`] rendered.
   */
  preview_stretch_version?: string;
  /**
   * Set each time the card preview is rendered again from the stack's
   * FITS. The page adds it to the preview's address, so a browser fetches
   * the new image while the stack keeps its artifact revision.
   */
  preview_revision?: string;
  /**
   * A temporary display of the running accumulator, separate from the finished stack.
   */
  live_preview?: LiveStackPreview;
  /**
   * The stretch release at which rendering the card preview again from
   * the FITS failed. No Build tries again until the release changes or
   * the stack is rebuilt; the card's note says why it failed.
   */
  preview_render_failed?: string;
  total_exposure_seconds: number;
  preview_url: string | null;
  fits_url: string | null;
  /**
   * The progressive signal-to-noise curve this build measured, and what it
   * reads as. Absent until the build has passed its first checkpoint.
   */
  snr: ProgressiveSnr | null;
  /**
   * Where the curve is published as JSON, beside the stack's own FITS.
   */
  snr_url: string | null;
  /**
   * Where the final rejection pass is, while it runs. The frame counts
   * above are complete by then, so this is what still moves.
   */
  final_pass?: FinalPassProgress;
  /**
   * The calibration master being built for this channel, while one is.
   * A value this build cannot read, such as the older shape a stopped
   * build saved, reads as none rather than failing the whole manifest.
   */
  calibration_progress?: MasterBuildProgress;
  error: string | null;
  calibration: AppliedCalibration;
  input_images: Array<StackInputImage>;
  frames: Array<StackFrameDecision>;
  /**
   * The comet a stack made on one followed. Absent for a stack made on
   * the stars.
   */
  comet?: StackGroupComet;
};

/**
 * The coverage and rejection maps of one stack, on a grid of cells that
 * covers the published stack. Each value is the mean over the pixels of
 * its cell.
 */
export type StackMaps = {
  version: number;
  /**
   * The published stack's width in pixels, which the cells cover.
   */
  stack_width: number;
  /**
   * The published stack's height in pixels.
   */
  stack_height: number;
  /**
   * Cells across.
   */
  width: number;
  /**
   * Cells down.
   */
  height: number;
  /**
   * One for a mono stack, three for a color camera's stack.
   */
  channels: number;
  /**
   * The frames the stack integrated: the most frames that can reach a
   * pixel.
   */
  accepted_frames: number;
  /**
   * The frames that reached a pixel. Row by row from the top, the
   * channels of a cell together.
   */
  coverage: Array<number>;
  /**
   * The samples the stack left out at a pixel, in the order of
   * `coverage`. Absent when the stack kept no count.
   */
  rejected?: Array<number>;
};

/**
 * What a channel's stack made on a comet followed, and how well.
 */
export type StackGroupComet = {
  /**
   * The comet's name in the minor-body catalog.
   */
  name: string;
  /**
   * Where the track put the nucleus in the reference frame, and how far
   * the comet moved there each hour, in the reference's pixels. Absent
   * until the track is placed.
   */
  reference_nucleus?: [number, number];
  pixels_per_hour?: [number, number];
  /**
   * Whether the track is as seen from the site in the reference's
   * headers; from Earth's centre otherwise.
   */
  from_site: boolean;
  /**
   * The median distance between each frame's nucleus and the
   * reference's once moved, in pixels: how closely the frames followed
   * the comet. Absent until frames are measured.
   */
  median_nucleus_offset?: number;
  /**
   * How many admitted frames had their nucleus measured.
   */
  measured_frames: number;
  /**
   * Where the comet lies in the published stack, as its FITS headers
   * record it (`CMTNUCX` and the rest).
   */
  stacked?: StackedComet;
};

export type AppliedCalibration = {
  /**
   * The mode the resolution ran under. Recorded so consumers that must
   * reproduce a build — the source-frame search — resolve the same way,
   * and so the UI can mark a stack stale when the preference changes.
   * Artifacts recorded before this field existed were built in `Auto`.
   */
  mode: CalibrationMode;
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
   * The masters that actually applied (labels or "none" per kind). The
   * selection `fingerprint` is computed before any build; this records
   * the build outcome, so calibration-sensitive consumers can detect a
   * degraded or recovered build behind an identical selection.
   */
  masters_signature: string;
  /**
   * The pedestal subtracted before flat division when the library holds
   * no bias or dark master, fitted from the lights themselves. `None`
   * when calibration used measured masters (or none at all).
   */
  estimated_pedestal_adu: number | null;
  /**
   * How many calibration sessions the group's lights partitioned into.
   * Multi-night stacks calibrate each session with its own masters. Zero
   * on records written before sessions existed (single-session builds).
   */
  sessions: number;
  /**
   * Per-session identity, in a stable order. The source-frame search
   * pins each session's fitted pedestal from here instead of re-fitting
   * it from a different sample of lights.
   */
  session_details: Array<CalibrationSessionDetail>;
};

export type StackPreviewJob = {
  schema_version: number;
  job_id: string;
  database_id: string;
  project_id: number;
  state: StackJobState;
  accepted_only: boolean;
  created_unix_seconds: number;
  artifact_revision: string;
  cache_version: number;
  stacking_version: string;
  /**
   * The order every group integrated its frames in.
   */
  order: StackFrameOrder;
  /**
   * Fully populated scoring settings used for frame admission. Manifests
   * written before this field existed used the calibrated defaults.
   */
  scoring: StackScoringSettings;
  /**
   * How every group integrated its frames. `None` only on a manifest
   * written before the method could be chosen, with Seiza 0.18: such a
   * stack is out of date whatever the method now is.
   */
  method?: StackMethod;
  groups: Array<StackGroupStatus>;
  error: string | null;
  /**
   * See [`StackPreviewRequest::color_defaults`].
   */
  color_defaults?: import('../../api/types/common').StackColorProcessing;
  /**
   * Built by the automatic refresh rather than asked for. Such a build
   * steps aside for one the user starts.
   */
  automatic: boolean;
  /**
   * While preparing: what was asked for, in a few words.
   */
  preparing?: string;
  /**
   * Once prepared: the builds this request became, already queued,
   * running or finished.
   */
  replaced_by?: Array<string>;
};

/**
 * Where a stack made by the external stacking program came from.
 */
export type WbppStackSource = {
  /**
   * The master's file name, as the external program wrote it.
   */
  master_file: string;
  /**
   * The external program's output folder it was taken from.
   */
  output_dir: string;
  /**
   * Sub-exposure length the external program put in the name, in seconds.
   */
  exposure_seconds: number | null;
  drizzle: boolean;
  autocrop: boolean;
  imported_unix_seconds: number;
  /**
   * How many lights the run's log says the master integrated.
   */
  frames: number | null;
  /**
   * The run's log, copied into the stack's folder (see
   * [`stored_log_path`]): its own file name, such as
   * `20260711052333.log`. None when the run folder had no log.
   */
  log_name: string | null;
};

/**
 * What one import did.
 */
export type WbppStackImport = {
  imported: Array<string>;
  skipped: Array<string>;
  /**
   * Masters already taken in, with their files in place, left as they
   * were.
   */
  unchanged: Array<string>;
};

/**
 * The one-shot-color stack a channel stack was split from.
 */
export type OscBandSource = {
  /**
   * The stack it was split from: its job, group and build.
   */
  parent_job_id: string;
  parent_group_index: number;
  parent_artifact_revision: string;
  /**
   * The filter of that stack's frames, such as `L-eXtreme`.
   */
  parent_filter_name: string;
  role: StackColorRole;
  mode: OscMode;
  /**
   * [`OscSplit::key`] of the split that made it: the mode, the
   * responses and the versions of the code.
   */
  split_key: string;
};

/**
 * The split of one filter's stacks in a project: the job a chosen mode
 * started, or the last step of a build.
 */
export type OscSplitStatus = {
  /**
   * The job's id, which Stop takes (`POST /api/stack-activity/{id}/cancel`).
   * `None` for the split a build runs as its last step.
   */
  job_id?: string;
  database_id: string;
  project_id: number;
  filter_name: string;
  state: OscSplitState;
  /**
   * Stacks split or failed so far, of `stacks_total`, the stacks this
   * split found without channel files.
   */
  stacks_done: number;
  stacks_total: number;
  error?: string;
};

/**
 * One filter of a project's one-shot-color stacks, with what its stacks
 * are split into.
 */
export type OscFilterMode = {
  filter_name: string;
  /**
   * The saved mode. The server splits in this mode whether or not the
   * last split ended well.
   */
  mode: OscMode;
  /**
   * The mode the filter's name suggests.
   */
  suggested_mode: OscMode;
  /**
   * Whether the split uses responses of its own, in place of the
   * built-in ones.
   */
  own_responses: boolean;
  /**
   * The split of this filter's stacks that waits, runs or failed. `None`
   * when no split is pending and the last one did not fail.
   */
  split?: OscSplitStatus;
};

/**
 * A project's one-shot-color filters and the channel stacks split from
 * their stacks.
 */
export type OscChannels = {
  filters: Array<OscFilterMode>;
  /**
   * The channel stacks that are channel sources now.
   */
  channels: Array<LatestStackPreviewGroup>;
};

export type LatestStackPreviewGroup = {
  job_id: string;
  artifact_revision: string;
  accepted_only: boolean;
  created_unix_seconds: number;
  cache_version: number;
  /**
   * The order used to build this persisted artifact. Old indices default
   * to capture order, which was the only order available before this field.
   */
  order: StackFrameOrder;
  /**
   * Scoring settings used for this artifact. Old indices used calibrated
   * defaults, represented by the type's default value.
   */
  scoring: StackScoringSettings;
  /**
   * How this artifact integrated its frames. `None` only on an index
   * written before the method could be chosen, with Seiza 0.18.
   */
  method?: StackMethod;
  /**
   * Set when the external stacking program made this stack and PSF Guard
   * only took it in.
   */
  wbpp?: WbppStackSource;
  /**
   * Set when this stack is one channel split from a one-shot-color
   * stack.
   */
  osc?: OscBandSource;
  group: StackGroupStatus;
};

export type LatestStackPreviews = {
  schema_version: number;
  database_id: string;
  project_id: number;
  updated_unix_seconds: number;
  groups: Array<LatestStackPreviewGroup>;
};

/**
 * A processing run as the activity list reports it.
 */
export type StackProcessingActivity = {
  /**
   * What the run does: `BlurXTerminator`, `Deconvolution`, `Stretch`, or
   * a chain's steps joined, `BlurXTerminator + StarXTerminator`.
   */
  operation: string;
  /**
   * The channel it works on, such as `R`.
   */
  channel: string;
  /**
   * The stack build and channel group it processes. The channel name
   * alone can match several groups of one build.
   */
  stack_job_id?: string;
  group_index?: number;
  /**
   * The step under way while it runs, such as `BlurXTerminator`.
   */
  stage?: string;
  /**
   * How far the run has got, 0 to 1, when its step can say.
   */
  fraction?: number;
  /**
   * What holds the worker while the run waits, such as
   * `the stack build of M44 · Ha`.
   */
  waiting_for?: string;
  started_unix_seconds?: number;
  /**
   * Whether Stop can end it while it runs. An RC-Astro tool can be
   * killed; a stretch or deconvolution finishes in moments.
   */
  stoppable: boolean;
};

/**
 * One queued or running stack build, described well enough for a header
 * indicator and for a panel to re-attach to a job it did not start.
 */
export type StackActivityEntry = {
  kind: StackActivityKind;
  job_id: string;
  database_id: string;
  project_id: number;
  /**
   * The target of the work in flight, when it has one target: the header
   * links the row to its stacks.
   */
  target_id?: number;
  state: StackJobState;
  /**
   * Target and channel of the work in flight.
   */
  label: string;
  /**
   * Short phase text, for example `Registering frames`.
   */
  detail: string;
  processed_units: number;
  total_units: number;
  created_unix_seconds: number;
  /**
   * Started by the automatic refresh, not by a person.
   */
  automatic: boolean;
  /**
   * Place in the line of waiting builds, 0 next; `None` once running.
   */
  queue_position: number | null;
  /**
   * The progress in words, when the units alone would mislead: the
   * final rejection pass reads frames the live pass already counted.
   */
  progress_label?: string;
  /**
   * What a processing run does and where it stands; only on
   * `processing` entries.
   */
  processing?: StackProcessingActivity;
};

/**
 * A waiting automatic refresh, with the names a person reads.
 */
export type ScheduledRefresh = {
  database_id: string;
  database_name: string;
  project_id: number | null;
  /**
   * `None` for a whole-database refresh, or a project that is gone.
   */
  project_name: string | null;
  /**
   * `arrival`, `sync` or `grade`.
   */
  reason: StackRefreshReason;
  due_in_seconds: number;
  /**
   * The channels it expects to restack, then the ones it will stack for
   * the first time, as people read them. A refresh that expects to do
   * nothing is not listed.
   */
  channels: Array<string>;
  /**
   * Due, and waiting for the worker rather than settling.
   */
  waiting: boolean;
  /**
   * What it waits for, in words that fit "Waiting for …": a person's
   * work, such as `a stack build`, or the build holding the worker.
   */
  waiting_for?: string;
};

/**
 * Processing re-applied to a refreshed stack, waiting for its turn.
 */
export type WaitingReapply = {
  database_id: string;
  project_id: number;
  target_id?: number;
  /**
   * The channel, such as `M44 · R`.
   */
  label: string;
  /**
   * Following a build a person started: their work, not automatic.
   */
  personal?: boolean;
  /**
   * What it waits for, in words that fit "Waiting for …".
   */
  waiting_for?: string;
};

export type StackActivity = {
  schema_version: number;
  active: Array<StackActivityEntry>;
  /**
   * Automatic refreshes, soonest first: those still settling, and those
   * due and `waiting` for the worker. They become builds in `active` when
   * they start.
   */
  scheduled: Array<ScheduledRefresh>;
  /**
   * Processing being re-applied to refreshed stacks that waits for its
   * turn, out of the line until the worker is free.
   */
  waiting_reapplies: Array<WaitingReapply>;
};

/**
 * One executed step, reported back to the client.
 */
export type RcAstroStepResult = {
  tool: string;
  name: string;
  ml_version: number | null;
  /**
   * What ran the step, when it is not an RC-Astro tool: the noise
   * model's name, backend and Seiza version.
   */
  version?: string;
  device: string | null;
  warnings: Array<string>;
};

/**
 * The whole chain's outcome, reported back to the client.
 */
export type StackRcAstroResult = {
  /**
   * The rc-astro CLI's version; empty when no RC-Astro tool ran.
   */
  cli_version: string;
  steps: Array<RcAstroStepResult>;
  /**
   * Whether a stars image was produced and stored beside the result.
   */
  has_stars: boolean;
};

/**
 * What a deconvolution did: its settings, and Seiza's diagnostics for
 * each channel.
 */
export type StackDeconvolutionResult = {
  config: import('../../api/types/common').StackDeconvolutionConfig;
  channels: Array<import('../../api/types/stackPreviews').StackDeconvolutionChannelDiagnostics>;
};

export type StackStretchPreview = {
  schema_version: number;
  stretch_id: string;
  stretch_version: string;
  deconvolution_version: string | null;
  deconvolution_id: string | null;
  config: import('../../api/types/common').StackStretchRequest & { max_analysis_samples: number };
  request: import('../../api/types/stackPreviews').StackViewProcessingRequest | null;
  resolved_plan: unknown;
  source_transfer: StackStretchSourceTransfer;
  input_range: StackStretchInputRange | null;
  linked_statistics: import('../../api/types/stackPreviews').StackStretchStatistics;
  channel_statistics: Array<import('../../api/types/stackPreviews').StackStretchStatistics | null>;
  luminance_statistics: import('../../api/types/stackPreviews').StackStretchStatistics | null;
  deconvolution: StackDeconvolutionResult | null;
  rc_astro: StackRcAstroResult | null;
  rc_astro_id: string | null;
  /**
   * What color calibration did for a one-shot-color stack.
   */
  color_calibration?: import('../../api/types/stackPreviews').StackColorCalibrationOutcome;
  /**
   * The solve and Gaia catalog that calibration rested on.
   */
  color_calibration_basis?: StackColorCalibrationBasis;
  /**
   * Why this processing is out of date, worked out when it is served: a
   * new solve or Gaia catalog since. Never stored.
   */
  color_calibration_outdated?: string;
  preview_url: string;
  original_preview_url: string;
  fits_url: string | null;
  /**
   * The stretched stars image, present when star removal kept one.
   */
  stars_preview_url: string | null;
  stars_original_preview_url: string | null;
  stars_fits_url: string | null;
  /**
   * Present when this result belongs to the stack's previous revision and
   * is shown while the server runs the same processing on the new one.
   * Never stored in a manifest.
   */
  reprocessing?: StackReprocessing;
};

/**
 * Set on a processing result that belongs to the previous revision of the
 * stack, shown while the server runs the same processing on the new one.
 */
export type StackReprocessing = {
  state: StackReprocessingState;
  /**
   * The revision the shown result was made from.
   */
  from_revision: string;
  run_id?: string;
  error?: string;
};

export type StackColorSource = {
  role: StackColorRole;
  filter_name: string;
  label: string;
  exposure_group: ExposureGroup | null;
  job_id: string;
  group_index: number;
  artifact_revision: string;
  accepted_frames: number;
  /**
   * The external stacking program made this channel's stack; it records
   * no frame count.
   */
  wbpp?: boolean;
  /**
   * Integrated exposure of the channel stack, in seconds. `None` on a
   * color artifact composed before the total was recorded.
   */
  total_exposure_seconds: number | null;
  reference_image_id: number | null;
  sky_orientation: StackSkyOrientation | null;
  registration_transform: import('../../api/types/stackPreviews').SimilarityTransform | null;
};

export type StackColorSourceReference = {
  job_id: string;
  group_index: number;
  artifact_revision: string;
};

export type StackContinuumResult = {
  role: StackColorRole;
  flux_cache_id?: string;
  flux_unit?: string;
  flux_fits_url?: string;
  flux_report_url?: string;
  references: Array<StackColorRole>;
  status: 'applied' | 'manual' | 'skipped' | 'disabled';
  detail: string;
  plan: import('../../api/types/stackPreviews').StackContinuumPlan | null;
  diagnostics: import('../../api/types/stackPreviews').StackContinuumDiagnostics | null;
  residual_fits_url: string | null;
  residual_preview_url: string | null;
  clipping_maps: boolean;
  background_offset: number | null;
  cache_id: string | null;
  report_url: string | null;
};

/**
 * A straight-line fit of an instrumental color against Gaia BP-RP.
 */
export type StackColorFit = {
  /**
   * Instrumental color, in magnitudes, at BP-RP = 0.
   */
  intercept: number;
  /**
   * Magnitudes of instrumental color per magnitude of BP-RP.
   */
  slope: number;
  /**
   * Robust scatter of the stars about the line, in magnitudes.
   */
  scatter: number;
  stars: number;
};

export type StackBackgroundProtection = {
  reference_image_id: number;
  catalog_version: string | null;
  object_names: Array<string>;
  region_count: number;
  region_fingerprint: string;
};

export type StackColorPhaseProgress = {
  phase: StackColorProgressPhase;
  label: string;
  state: StackColorProgressState;
  completed_units: number;
  total_units: number;
};

export type StackColorProgress = {
  completed_units: number;
  total_units: number;
  /**
   * How far the units in hand have got, in units, when the work can say:
   * an RC-Astro tool's own progress. Zero between units.
   */
  partial_units: number;
  active_phase: StackColorProgressPhase | null;
  current_role: StackColorRole | null;
  current_stage: number | null;
  stage_count: number | null;
  phases: Array<StackColorPhaseProgress>;
};

/**
 * What one channel covered of the shared grid.
 */
export type StackColorChannelCoverage = {
  role: StackColorRole | null;
  /**
   * Channel name as `seiza-stacking` reported it, for example `OIII`.
   */
  name: string;
  covered_pixels: number;
  /**
   * Offset of this channel's coverage center from the median center of
   * every channel, in pixels.
   */
  center_offset_pixels: number;
  /**
   * Whether that offset looks like a pointing error rather than dither.
   * A flagged channel is the one that bounded the crop.
   */
  off_center: boolean;
};

/**
 * What a crop kept, and which channel is most likely to have bounded it.
 */
export type StackColorCropReport = {
  /**
   * Width of the shared input grid.
   */
  grid_width: number;
  /**
   * Height of the shared input grid.
   */
  grid_height: number;
  /**
   * Horizontal origin of the kept region on that grid.
   */
  x: number;
  /**
   * Vertical origin of the kept region on that grid.
   */
  y: number;
  /**
   * Width of the kept region.
   */
  width: number;
  /**
   * Height of the kept region.
   */
  height: number;
  /**
   * Share of the input grid the kept region covers, from zero to one.
   */
  retained_fraction: number;
  /**
   * One entry per input channel, in the order they were composed.
   */
  channels: Array<StackColorChannelCoverage>;
};

/**
 * What a color build joins for a comet picture.
 */
export type StackColorComet = {
  /**
   * The comet, as the minor-body catalog names it.
   */
  name: string;
  /**
   * The moment every channel's comet is moved to: the reference
   * channel's reference frame's mid-exposure, as a Julian date in UTC.
   */
  julian_date: number;
  /**
   * Each channel's stack made on the comet, beside the channel's source,
   * which is the stack of the same frames made on the stars.
   */
  stacks: Array<StackColorCometStack>;
};

export type StackColorJob = {
  automatic_palette?: boolean;
  /**
   * What a comet picture joins: each channel's stack made on the comet.
   */
  comet?: StackColorComet;
  stars?: StackColorStars;
  narrowband_resolution?: StackNarrowbandResolution;
  narrowband_balance?: import('../../api/types/stackPreviews').StackNarrowbandBalance;
  continuum?: Array<StackContinuumResult>;
  schema_version: number;
  /**
   * Built by the automatic refresh rather than asked for.
   */
  automatic: boolean;
  job_id: string;
  database_id: string;
  project_id: number;
  target_id: number;
  target_name: string;
  kind: StackColorKind;
  combination?: StackCombinedColorRecipe;
  palette: StackNarrowbandPalette | null;
  label: string;
  /**
   * Stable channel-family identity, independent of artifact revisions.
   */
  source_family_key: string;
  state: StackJobState;
  phase: string;
  processed_channels: number;
  total_channels: number;
  progress: StackColorProgress;
  created_unix_seconds: number;
  artifact_revision: string;
  cache_version: number;
  stacking_version: string;
  /**
   * The color composition the preview was made with. A preview from
   * before PSF Guard recorded it has none, and is out of date.
   */
  compose_version: string;
  background_version: string;
  deconvolution_version: string;
  linear_input_id: string | null;
  sources: Array<StackColorSource>;
  crop: StackColorCrop;
  /**
   * What the crop kept, once the composition has run. Absent while the job
   * is queued, and for an uncropped preview, which measures no coverage.
   */
  crop_report: StackColorCropReport | null;
  processing: import('../../api/types/common').StackColorProcessing | null;
  resolved_input_stretches: Partial<Record<StackColorRole, unknown[]>>;
  resolved_input_deconvolutions: { [key in StackColorRole]?: StackDeconvolutionResult };
  resolved_input_rc_astro: { [key in StackColorRole]?: StackColorRcAstroResult };
  input_rc_astro_ids: { [key in StackColorRole]?: string };
  /**
   * Each input's deconvolution in the cache its channel card uses, so the
   * janitor keeps it while the build is kept.
   */
  input_deconvolution_ids?: { [key in StackColorRole]?: string };
  /**
   * Where the build ran its deconvolution and RC-Astro tools: see
   * `COLOR_CHANNEL_TOOLS_VERSION`. 0 for a build without tools, and for
   * one from before tools ran on the channel stacks.
   */
  channel_tools_version?: number;
  /**
   * For a build that follows the channel cards: what each card had
   * applied, one entry per input, including inputs whose card had
   * nothing. A card that has changed since makes the build out of date.
   */
  followed_channel_processing?: Partial<Record<StackColorRole, import('../../api/types/stackPreviews').StackFollowedChannelProcessing>>;
  /**
   * The RC-Astro result on the color channels together, in the RC-Astro
   * cache, so the janitor keeps it while the build is kept.
   */
  color_rc_astro_id?: string;
  resolved_color_rc_astro?: StackColorRcAstroResult;
  resolved_output_stretches: unknown[];
  resolved_backgrounds: Partial<Record<StackColorRole, import('../../api/types/stackPreviews').StackBackgroundFit>>;
  /**
   * Fresh pixel-solve catalog regions used to keep real extended emission
   * out of the background samples. These are part of the cache identity.
   */
  resolved_background_protection: { [key in StackColorRole]?: StackBackgroundProtection };
  /**
   * Protected fits that failed and were retried without catalog regions.
   */
  background_protection_fallbacks: { [key in StackColorRole]?: string };
  /**
   * The solve and Gaia catalog color calibration rests on. Part of the
   * cache identity, including RGB star calibration in a narrowband build;
   * absent when neither branch calibrates.
   */
  color_calibration_basis: StackColorCalibrationBasis | null;
  /**
   * What color calibration did, once the composition has run.
   */
  color_calibration: import('../../api/types/stackPreviews').StackColorCalibrationOutcome | null;
  preview_url: string;
  fits_url: string;
  error: string | null;
  outdated: boolean;
  outdated_reason: string | null;
  /**
   * While its request is prepared: what was asked for, in a few words.
   */
  preparing?: string;
  /**
   * The composition a request being prepared became.
   */
  replaced_by?: Array<string>;
};

export type StackColorAvailableRole = {
  role: StackColorRole;
  filter_name: string;
};

export type StackColorTargetAvailability = {
  target_id: number;
  target_name: string;
  available_roles: Array<StackColorAvailableRole>;
  source_candidates: Array<StackColorSource>;
  ambiguous_roles: Array<StackColorRole>;
  unmapped_filters: Array<string>;
  rgb_available: boolean;
  lrgb_available: boolean;
  narrowband_palettes: Array<StackNarrowbandPalette>;
  /**
   * The comet whose stacks the target has, when its channels were also
   * stacked on one: a color build can then join them with the stars.
   */
  comet?: string;
  /**
   * The channel stacks made on the comet, apart from `source_candidates`:
   * a stack of trailed stars cannot be registered on its stars, so a
   * reader that does not know them must not take them as stacks of their
   * own. PSF Studio places each by its channel's star stack.
   */
  comet_candidates?: Array<StackColorCometStack>;
};

export type StackColorCatalog = {
  schema_version: number;
  database_id: string;
  project_id: number;
  targets: Array<StackColorTargetAvailability>;
  jobs: Array<StackColorJob>;
};
