// Types that more than one part of the API uses.

import type { ExportPlacement, WbppOptions } from '../../generated/api/transfer';
import type { AutoImportSettings } from '../../generated/api/import';
import type { ProcessingCategory } from '../../generated/api/tools';

export interface ApiResponse<T> {
  success: boolean;
  data?: T;
  error?: string;
  status?: 'ready' | 'loading' | 'refreshing';
}

/** What the server is doing for a PSF Studio picture that is not rendered
 *  yet. */
export interface GenerationProgress {
  stage?: 'queued' | 'waiting_for_channels' | 'preparing' | 'running_tools' | 'rendering';
  detail?: string;
  percent?: number;
}

/** Where a master comes from: one stack's record, or the library's. */
export type CalibrationMasterSource =
  | { kind: 'mono'; jobId: string; groupIndex: number; artifactRevision: string }
  | { kind: 'color'; jobId: string; artifactRevision: string }
  | { kind: 'library' };

/** A master recorded by one stack. */
export type StackMasterSource = Exclude<CalibrationMasterSource, { kind: 'library' }>;

/** What a raw calibration frame's picture shows: the frame, or a flat
 *  divided by its session's median flat. */
export type CalibrationFrameView = 'frame' | 'session';

export type CalibrationFrameSize = 'thumb' | 'screen' | 'original';

/** How wide a window of values the grey scale spans. */
export type CalibrationFrameStretch = 'wide' | 'normal' | 'tight';

/** How large the server renders a PSF Studio picture: at most 1,024 or
 *  2,048 pixels on the long side, or every pixel. */
export type StudioRenderSize = 'screen' | 'large' | 'full';

export interface StackCalibrationMaster {
  id: string;
  kind: 'bias' | 'dark' | 'dark_flat' | 'flat';
  label: string;
  available: boolean;
  unavailable_reason: string | null;
  usages: Array<{
    channel: string;
    session: number;
    lights: number;
    estimated_pedestal_adu: number | null;
  }>;
  preview_url: string | null;
  original_preview_url: string | null;
  fits_url: string | null;
  source_count: number | null;
  rejection_method: string | null;
  masked_samples: number | null;
  rejected_samples: number | null;
  minimum_clean_samples: number | null;
  maximum_clean_samples: number | null;
  /** The source frames still in the library; absent when none are recorded. */
  sources?: CalibrationFrameSpan;
  /** How a library master is told apart in a list, where it has no usages. */
  caption?: string;
  /** A stack's master: the library's record of it, which the Calibration
   *  page's Masters list opens. Absent once the library forgets it. */
  library_id?: string;
}

/** What a set of calibration frames spans. */
export interface CalibrationFrameSpan {
  frames: number;
  temp_min_c?: number;
  temp_max_c?: number;
  first_night?: string;
  last_night?: string;
  nights: number;
}

/**
 * How the published stack pixels are laid out. `source_frame` keeps the
 * reference frame's own rotation and is the default; `north_up_east_left`
 * means the build was reprojected onto the shared celestial grid. A
 * `source_frame` stack keeps its reference frame's rotation, turned half a
 * turn where the reference sits on the far side of a meridian flip.
 */
/**
 * How an export arranges its files.
 *
 * `standard` groups by target, PSF Guard's own tree. `wbpp` gives each frame
 * type its own root for WeightedBatchPreprocessing, and folds dark flats in
 * with the darks because WBPP has no dark-flat type of its own.
 */
export type ExportLayout = 'standard' | 'wbpp';

/** The choices the export dialog collects for one export. */
export interface ExportChoice {
  layout: ExportLayout;
  /** Also export ungraded (Pending) lights; rejects are never exported. */
  include_pending: boolean;
  /** Export the lights without calibration frames, for calibrating with your own masters. */
  exclude_calibration?: boolean;
  /** How the frames land; for a zip download, `reference` means the scripts alone. */
  placement?: ExportPlacement;
  /** For a referenced export: the folder the runner names frames below, as the server sees it. */
  local_root?: string;
  /** For a referenced export: that same folder as PixInsight's machine sees it. */
  remote_root?: string;
  /** The WBPP settings the runner passes; meaningful for the WBPP layout. */
  wbpp?: WbppOptions;
}

/**
 * How a stack weighs its admitted frames. `noise` (default) weighs each by
 * the inverse of its noise variance; `equal` counts every frame the same.
 */
export type StackWeighting = 'noise' | 'equal';

/**
 * How a stack integrates its frames. One server-wide choice, edited on the
 * Stacking settings page; every job and artifact records the one it used.
 */
export interface StackMethod {
  normalization: 'local_background' | 'global' | 'local';
  weighting: StackWeighting;
  registration: 'quadratic' | 'affine' | 'similarity';
  interpolation: 'lanczos3' | 'bilinear';
  /** Integrate a Bayer frame's photosites rather than demosaiced pixels. */
  bayer_drizzle: boolean;
  /** `auto` is Seiza's choice from each frame's stars and sky. */
  reference: 'auto' | 'best_graded';
  /** `draft` publishes the live stack without the final rejection pass. */
  final_pass: 'reintegrate' | 'draft';
  /**
   * With an automatic reference, degrees a frame's plate-solved rotation
   * must sit inside Seiza's 10° limit to count toward an orientation group.
   */
  reference_rotation_margin_degrees: number;
  /**
   * A drizzle in the final pass: `scale` output pixels per reference pixel,
   * 1 to 4, and each drop's side in source pixels. Absent: no drizzle.
   */
  drizzle?: StackDrizzle | null;
}

export interface StackDrizzle {
  scale: number;
  /** Absent: Seiza's size for the frame type. */
  drop_shrink?: number | null;
}

export interface StackScoringSettings {
  penalty_satellite: number;
  penalty_pointing: number;
  penalty_temporal: number;
  /** Absent on an artifact recorded before these scales existed: 1. */
  penalty_hfr_rise?: number;
  penalty_star_loss?: number;
  hfr_reject_above: number | null;
  star_count_reject_below: number | null;
  /** Absent at the default, PSF Guard's scan. */
  star_source?: StarSource;
}

export type StackStretchColorStrategy = 'linked' | 'unlinked' | 'luminance-preserving';

export type StackStretchModel =
  | { type: 'identity' }
  | { type: 'linear'; black: number; white: number }
  | { type: 'asinh'; black: number; white: number; strength: number }
  | {
      type: 'percentile-asinh';
      black_percentile: number;
      white_percentile: number;
      strength: number;
    }
  | { type: 'mtf'; shadows: number; midtone: number; highlights: number }
  | {
      type: 'ghs';
      stretch_factor: number;
      local_intensity: number;
      symmetry_point: number;
      protect_shadows: number;
      protect_highlights: number;
      black: number;
      white: number;
    }
  | { type: 'auto-mtf'; target_median: number; shadows_clip: number }
  | {
      type: 'median-anchor';
      target_median: number;
      /** Robust sigmas below the median; null puts the black point at the minimum. */
      black_point_sigma: number | null;
      curves_boost: number;
      hdr_amount: number;
      hdr_knee: number;
      normalize: boolean;
    }
  | {
      type: 'layered';
      target_background: number;
      aggressiveness: number;
      dynamic_range_compression: number;
      /** Pixels that split large structure from detail, 8 through 1024. */
      scale_separation: number;
      contrast_recovery: number;
      saturation_amount: number;
      saturation_boost: number;
      lightness_mask: boolean;
      /** The stretched level, 0 through 0.5, that is drawn as black. 0 keeps
       *  every level. The web UI has no control for it. */
      sky_floor?: number;
      /** How far the background is read from the darkest areas instead of
       *  the median, 0 through 1. A stretch saved without it runs at 0. */
      faint_light?: number;
    }
  | {
      /** The layered stretch with a compression of bright cores. PSF Studio
       *  draws it into an HDR picture's headroom. PSF Guard's previews and
       *  color builds are SDR, so the server runs it with no headroom and
       *  its curve rolls off to white. */
      type: 'layered-hdr';
      target_background: number;
      aggressiveness: number;
      /** Seiza writes this out but the stretch does not use it: the core
       *  compression takes its place. */
      dynamic_range_compression: number;
      /** Pixels that split large structure from detail, 8 through 1024. */
      scale_separation: number;
      contrast_recovery: number;
      saturation_amount: number;
      saturation_boost: number;
      lightness_mask: boolean;
      /** The stretched level, 0 through 0.5, that is drawn as black. 0 keeps
       *  every level. */
      sky_floor: number;
      /** How far the background is read from the darkest areas instead of
       *  the median, 0 through 1. A stretch saved without it runs at 0. */
      faint_light?: number;
      /** Stops above SDR white that PSF Studio's HDR picture reaches, 0
       *  through 4. The server does not read it. */
      headroom: number;
      /** The curve's output, 0.3 through 0.95, above which it rolls off. */
      knee: number;
      /** How much of a bright core's large-scale range is taken out, 0
       *  through 1. */
      core_compression: number;
      /** Where the compression starts, in robust sigmas above the sky. */
      core_threshold: number;
      /** The size of the structure that is compressed, as a blur in pixels,
       *  1 through 256. */
      core_scale: number;
    };

export interface StackStretchRequest {
  model: StackStretchModel;
  color_strategy: StackStretchColorStrategy;
}

export type RcAstroParameterValue = number | boolean;

export interface RcAstroStep {
  /** The provider's key. The server also writes it as `provider`, with the
   *  step's `category`. */
  tool: string;
  category?: ProcessingCategory;
  provider?: string;
  parameters: Record<string, RcAstroParameterValue>;
}

export interface RcAstroProcessing {
  steps: RcAstroStep[];
}

export interface StackDeconvolutionConfig {
  psf_fwhm_pixels: number;
  iterations: number;
  amount: number;
  noise_fraction: number;
  max_correction: number;
}

export type StackColorRole = 'luminance' | 'red' | 'green' | 'blue' | 'ha' | 'oiii' | 'sii';

/** Where a color build's inputs take their deconvolution and RC-Astro steps
 *  from: what each channel card applied, or the build's own settings.
 *  Absent means `own`, as processing saved before the choice existed. */
export type StackColorInputProcessing = 'own' | 'channels';

export interface StackEmissionProcessing {
  mode: 'automatic' | 'manual' | 'off';
  flux_calibration?: Record<string, unknown> | null;
  lines: Partial<Record<StackColorRole, { amount: number; coefficients: number[]; reference_flux_ratios: number[] }>>;
  saturation?: Partial<Record<StackColorRole, number>>;
  fit?: { maxStars?: number; minimumStars?: number; maxFractionalError?: number };
  photometry?: { apertureRadius?: number; annulusInner?: number; annulusOuter?: number; maxPixelResidual?: number; psfMatching?: { targetFwhm?: number | null } | null };
  positive_contribution: boolean;
  broadband_amount: number;
}

export interface StackColorProcessing {
  emission?: StackEmissionProcessing | null;
  narrowband?: {
    shared_stretch: boolean;
    /** Optional BXT/NXT on the RGB star branch before calibration and SXT. */
    rgb_star_processing?: RcAstroProcessing | null;
    nebula_star_separation?: RcAstroProcessing | null;
    rgb_star_separation?: RcAstroProcessing | null;
    green_reduction?: number;
    star_reduction?: number;
    /** Independent linear RGB star stretch [0,8]; absent keeps legacy Auto MTF. */
    rgb_star_stretch?: number | null;
    balance?: { has_sii: boolean; shadow_protection: number; oiii_boost: number; sii_boost: number; max_samples: number; star_mask_radius?: number | null } | null;
  } | null;
  input_processing?: StackColorInputProcessing;
  background_extraction: StackBackgroundExtraction | null;
  input_deconvolutions: Partial<Record<StackColorRole, StackDeconvolutionConfig>>;
  input_rc_astro?: Partial<Record<StackColorRole, RcAstroProcessing>>;
  /** BlurXTerminator and NoiseXTerminator on the aligned linear color
   *  channels together, before calibration and any stretch. */
  color_rc_astro?: RcAstroProcessing | null;
  input_stretches: Partial<Record<StackColorRole, StackStretchRequest[]>>;
  output_stretches: StackStretchRequest[];
  /** RGB and LRGB only; the server calibrates when this is absent. */
  color_calibration?: StackColorCalibration | null;
}

/** Photometric color calibration against Gaia star colors. */
export interface StackColorCalibration {
  enabled: boolean;
  /** Offset each channel so the sky is the same gray in all three. */
  neutralize_background: boolean;
  /** The star color rendered white: the Sun's, or a Gaia BP-RP color. */
  white_reference: 'solar' | { bp_rp: number };
  /** The LRGB filters the channels were taken through. With a set, each
   *  star's colors are predicted through the filters and the sensor. */
  filters?: 'none' | 'chroma' | 'antlia' | 'astronomik' | 'baader' | 'chroma_sloan';
  /** The camera's sensor, for the filters' calibration: `auto` finds it
   *  from the camera the reference frame names. */
  sensor?:
    | 'auto'
    | 'sony_imx571'
    | 'sony_imx455'
    | 'sony_imx585'
    | 'sony_imx533'
    | 'sony_imx571_color'
    | 'sony_imx455_color'
    | 'sony_imx585_color'
    | 'sony_imx533_color'
    | 'sony_imx294_color';
  /** The narrowband filters the lines were taken through; unset, the LRGB
   *  filters' maker's. */
  narrowband_filters?:
    | 'chroma_3nm'
    | 'chroma_5nm'
    | 'chroma_8nm'
    | 'antlia_3nm_pro'
    | 'antlia_4_5nm_edge'
    | 'astronomik_maxfr_6nm'
    | 'astronomik_maxfr_12nm'
    | 'baader_ultra_3_5nm'
    | 'baader_cmos_6_5nm';
  /** Calibrate H-alpha, OIII and SII too, in PSF Studio. Off by default. */
  narrowband?: boolean;
}

export interface StackBackgroundConfig {
  model:
    | {
        kind: 'automatic';
        max_degree: number;
        ridge: number;
        rbf_smoothing: number;
        max_control_points: number;
        allow_radial_basis: boolean;
        minimum_improvement: number;
      }
    | { kind: 'polynomial'; degree: number; ridge: number }
    | { kind: 'radial_basis'; smoothing: number; max_control_points: number }
    /** The background at several scales, down to `scale`: a fraction of the
     * stack's longest side. The sample-window settings are not used. */
    | { kind: 'multiscale'; scale: number; smoothness: number; protection: number };
  samples_per_axis: number;
  sample_radius: number | null;
  search_steps: number;
  sample_rejection_sigma: number;
  fit_rejection_sigma: number;
  fit_rejection_iterations: number;
  border_fraction: number;
  /** The server derives these from fresh pixel solves. */
  protected_regions?: never[];
}

export interface StackBackgroundExtraction {
  config: StackBackgroundConfig;
  correction_mode: 'subtract' | 'divide';
  strength: number;
  protect_catalog_emission: boolean;
}

/** A frame grade's two limits, `null` for never. Stored as Seiza measures them. */
export interface CalibrationGradeLimits {
  suspect: number | null;
  poor: number | null;
}

export type CalibrationRuleValue = number | boolean | string | CalibrationGradeLimits;

export const DEFAULT_WBPP_OPTIONS: WbppOptions = {
  quality: 'maximum',
  fast_integration: 'off',
  drizzle: 'off',
};

export const DEFAULT_AUTOIMPORT_SETTINGS: AutoImportSettings = {
  enabled: false,
  on_open: true,
  interval_minutes: 0,
  scope: 'all',
  backfill: true,
  accept_other_rigs: false,
  new_targets: 'ask',
};

export interface CalibrationFrameSummary {
  frame_uuid: string;
  rig_uuid: string;
  kind: 'bias' | 'dark' | 'dark_flat' | 'flat';
  source_path: string;
  source_exists: boolean;
  captured_at?: number | null;
  camera?: string | null;
  width?: number | null;
  height?: number | null;
  binning_x?: number | null;
  binning_y?: number | null;
  gain?: number | null;
  offset?: number | null;
  readout_mode?: number | null;
  /** The readout mode as N.I.N.A. names it, when the header spelled it that way. */
  readout_mode_name?: string | null;
  /** An integrated master from other software, used as a master as-is. */
  is_master?: boolean;
  bayer_pattern?: string | null;
  exposure_s?: number | null;
  camera_temp?: number | null;
  filter?: string | null;
  focal_length_mm?: number | null;
  /** Rotator angle in degrees at capture, when the rig recorded one. */
  rotation?: number | null;
  /**
   * User-set validity boundary: `forward` serves only lights captured at or
   * after this frame, `backward` only at or before. Absent means both.
   */
  valid_direction?: CalibrationValidDirection | null;
  /** Median level of a raw dark or dark-flat, once measured. */
  dark_level?: number | null;
  /** Spread of that dark's pixels around the median, measured with it. */
  dark_level_sigma?: number | null;
  /**
   * The stray-light mark on a dark whose level sits well above the matching
   * darks. Older builds read only this.
   */
  stray_light?: string | null;
  /** The frame's grade once measured against its peers. */
  grade?: CalibrationGrade | null;
  /** The main finding's code, such as `level_excess` or `noise`. */
  grade_code?: string | null;
  /** The main finding in plain words, with its number. */
  grade_reason?: string | null;
  /** A person's choice, which outranks the grade. */
  quality_override?: CalibrationQualityOverride | null;
  /** Why the frame stays out of masters and exports, when it does. */
  kept_out?: string | null;
}

export type CalibrationGrade = 'ok' | 'suspect' | 'poor';

export type CalibrationKind = CalibrationFrameSummary['kind'];

/** How well the library calibrates a project: lights that cannot be
 *  calibrated properly, or ones worth a look. */
export type CalibrationHealthLevel = 'poor' | 'check';

/** The rule a calibration health finding comes from. */
export type CalibrationHealthCode =
  | 'no_library'
  | 'cannot_calibrate'
  | 'thin_dark'
  | 'thin_bias'
  | 'flat_spots'
  | 'old_flats'
  | 'mixed_flats'
  | 'suspect_frames'
  | 'short_after_keep_out'
  | 'flats_differ';

export type CalibrationQualityOverride = 'use' | 'exclude';

export type CalibrationValidDirection = 'forward' | 'backward';

// Sequence analysis types

/** Scoring overrides. The penalty scales say how hard event evidence hits
 * the quality score: a multiplier on the built-in penalty, where 0 ignores
 * the evidence, 1 (default) keeps calibrated behavior, and 2 deepens it.
 * The reject limits are absolute operator thresholds: recommend rejection
 * when measured HFR exceeds the limit or star count falls below it. */
export interface PenaltyScaleParams {
  penalty_satellite?: number;
  penalty_pointing?: number;
  penalty_temporal?: number;
  /** How hard an HFR above, or a star count below, the sequence's good
   *  frames marks a frame down: 0 not at all, 1 the calibrated band. */
  penalty_hfr_rise?: number;
  penalty_star_loss?: number;
  hfr_reject_above?: number;
  star_count_reject_below?: number;
  /** Which measurement of stars and HFR scoring prefers. Absent: scan. */
  star_source?: StarSource;
}

/** Where a star count or HFR came from: PSF Guard's quality scan, or what
 *  the capture software (N.I.N.A.) recorded. */
export type StarSource = 'scan' | 'capture';
