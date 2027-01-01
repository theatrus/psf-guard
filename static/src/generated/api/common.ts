// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

import type { ContinuumTarget, ColorStrategy, ContinuumSources, StretchModel, StackColorRole, CalibrationSensor } from './stackPreviews';

import type { ProcessingCategory } from './tools';

/**
 * A refusal's kind, so a page need not read the message to tell two
 * refusals with one HTTP status apart.
 */
export type ApiErrorCode = "changed" | "rig_mode";

export type ApiRefreshStatus = "ready" | "loading" | "refreshing";

export type ApiResponse<T> = {
  success: boolean;
  data: T | null;
  error: string | null;
  status: ApiRefreshStatus | null;
  /**
   * Which kind of refusal `error` is, for a page that acts differently
   * on two refusals with one HTTP status.
   */
  code?: ApiErrorCode;
};

/**
 * Broaden all continuum planes to a common Gaussian-equivalent FWHM.
 * No deconvolution is performed. Real profile wings still require validation.
 */
export type ContinuumPsfOptions = {
  /**
   * None chooses 1.05 times the largest measured FWHM, in common-grid pixels.
   */
  targetFwhm?: number | null;
};

/**
 * A requested parameter value, matched against the schema by name.
 */
export type ExternalParameterValue = boolean | number | number;

/**
 * Surface families available to the background estimator.
 */
export type ModelConfig =
  | { "kind": "automatic",
    /**
     * Highest polynomial degree considered by automatic selection.
     */
    max_degree: number,
    /**
     * Regularization applied to polynomial candidates.
     */
    ridge: number,
    /**
     * Thin-plate spline smoothing. Larger values produce a stiffer model.
     */
    rbf_smoothing: number,
    /**
     * Largest number of radial-basis control points retained for a fit.
     */
    max_control_points: number,
    /**
     * Include the flexible radial-basis candidate. This is off by default
     * because held-out samples can still share real extended emission.
     */
    allow_radial_basis: boolean,
    /**
     * Fractional validation-error improvement required before selecting a
     * more flexible model.
     */
    minimum_improvement: number, }
  | { "kind": "polynomial",
    /**
     * Total polynomial degree. Zero is a constant pedestal; four is the
     * highest supported degree.
     */
    degree: number,
    /**
     * Scale-independent Tikhonov regularization applied to non-constant
     * coefficients after coordinate normalization.
     */
    ridge: number, }
  | { "kind": "radial_basis",
    /**
     * Thin-plate spline smoothing. Zero interpolates the control points;
     * larger values produce a stiffer surface.
     */
    smoothing: number,
    /**
     * Largest number of accepted samples retained as control points.
     */
    max_control_points: number, }
  | { "kind": "multiscale",
    /**
     * Size of the smallest structure the model follows, as a fraction
     * of the image's longest side, in `[1/64, 1/2]`. Smaller follows
     * more local gradients and holds more of an extended object.
     */
    scale: number,
    /**
     * How much each scale is smoothed across its neighbours, in
     * `[0, 1]`.
     */
    smoothness: number,
    /**
     * How far, in `[0, 1]`, a region the size of one cell of a scale
     * is held to what its surroundings give, so the model passes under
     * an object that size. Zero follows every cell.
     */
    protection: number, };

/**
 * Image-relative bounds that protect known targets or extended structures.
 * Coordinates and radii are fractions of image width and height.
 */
export type ProtectedRegion =
  | { "kind": "ellipse", center: [number, number], radii: [number, number], rotation_degrees: number, }
  | { "kind": "polygon", points: Array<[number, number]>, };

/**
 * Parameters for estimating a smooth background from linear image samples.
 */
export type BackgroundConfig = {
  /**
   * Smooth surface family fitted to accepted background samples.
   */
  model: ModelConfig;
  /**
   * Number of deterministic seed positions along the image's longest axis.
   */
  samples_per_axis: number;
  /**
   * Radius of each square sample window. `None` chooses from image size.
   */
  sample_radius: number | null;
  /**
   * Maximum number of local low-background moves made by each seed.
   */
  search_steps: number;
  /**
   * Robust sigma threshold for rejecting locally noisy sample windows.
   */
  sample_rejection_sigma: number;
  /**
   * Robust sigma threshold for rejecting samples inconsistent with the fit.
   */
  fit_rejection_sigma: number;
  /**
   * Maximum robust refit/rejection passes.
   */
  fit_rejection_iterations: number;
  /**
   * Fractional border excluded from automatic sampling, in `[0, 0.45)`.
   */
  border_fraction: number;
  /**
   * Normalized target or structure bounds excluded from sampling. Solved
   * image/catalog projections can populate these without a full-size mask.
   */
  protected_regions: Array<ProtectedRegion>;
};

/**
 * The filters a calibration predicts star colors through.
 */
export type CalibrationFilters = "none" | "chroma" | "antlia" | "astronomik" | "baader" | "chroma_sloan";

/**
 * Conservative automatic-fit controls. There is no image-pedestal fit.
 */
export type ContinuumFitOptions = {
  minimumStars?: number;
  maxStars?: number;
  rejectionSigma?: number;
  maxIterations?: number;
  maxFractionalError?: number;
  /**
   * Both the fitted and the held-out stars must retain this fraction after
   * clipping.
   */
  minimumInlierFraction?: number;
  maxConditionNumber?: number;
  maxPsfRatio?: number;
  maxCentroidOffset?: number;
  minimumSnr?: number;
  saturationFraction?: number;
  fallbackToSingle?: boolean;
};

/**
 * How continuum subtraction runs.
 */
export type ContinuumMode = "automatic" | "manual" | "off";

/**
 * Whose colors continuum subtraction by color follows.
 */
export type ContinuumColors = "stars" | "galaxy";

/**
 * Continuum subtraction whose scale follows the color at each place
 * ([`crate::color_continuum`]), in PSF Studio.
 */
export type ColorContinuum = {
  colors: ContinuumColors;
  /**
   * How much of the continuum found is subtracted, in the whole picture.
   */
  strength: number;
  /**
   * A further scale for the reddest third of a galaxy, its core.
   */
  core_strength: number;
  /**
   * How many times the sky's noise a galaxy's light must reach in R, G and
   * B for its color to be used.
   */
  edge: number;
};

/**
 * Aperture and sky-annulus radii in pixels on the common grid.
 */
export type ContinuumPhotometryOptions = {
  apertureRadius?: number;
  annulusInner?: number;
  annulusOuter?: number;
  /**
   * Maximum noise-adjusted absolute pixel residual / stellar flux at the
   * 90th percentile of held-out stars. None disables this independent gate.
   */
  maxPixelResidual?: number | null;
  /**
   * Explicit Gaussian broadening on copies, before measurement/subtraction.
   */
  psfMatching?: ContinuumPsfOptions | null;
  /**
   * What the fitted plan will be subtracted from. With
   * [`ContinuumTarget::Starless`] the pixel check still runs and is
   * reported, but does not refuse the fit.
   */
  target?: ContinuumTarget;
};

/**
 * How a fitted background is removed from the input.
 */
export type CorrectionMode = "subtract" | "divide";

/**
 * Responses in each exact prepared input's sample units per common flux unit.
 * The producer includes exposure, gain, throughput, extinction and line/doublet
 * assumptions in the calibration revision. Source identities must match plans.
 */
export type EmissionFluxCalibration = {
  revision: string;
  unit: string;
  lines: Array<string>;
  sources: Array<ContinuumSources>;
  /**
   * Exact model snapshots used to calibrate residual zero levels. Source
   * revisions alone do not bind a pedestal to the subtraction weights.
   */
  continuumCoefficients: Array<Array<number>>;
  /**
   * Row = narrowband image; column = physical line.
   */
  narrowbandResponse: Array<Array<number>>;
  /**
   * Outer index = subtraction plan; then reference index; then physical line.
   */
  referenceResponse: Array<Array<Array<number>>>;
  /**
   * Independently calibrated additive zero levels, in each signed residual's
   * sample units. Zero is an explicit declaration, never an inferred sky median.
   */
  residualZeroLevels: Array<number>;
  /**
   * Optional covariance of the input residual vector, in residual sample units.
   * Unknown noise is None, never a zero uncertainty claim.
   */
  residualCovariance: Array<Array<number>> | null;
};

export type EmissionLineSettings = {
  amount: number;
  coefficients: Array<number>;
  reference_flux_ratios: Array<number>;
};

/**
 * A parameter's type with its default and range.
 */
export type ExternalParameterKind =
  | { "type": "float",
    /**
     * Value used when the parameter is not requested.
     */
    default: number,
    /**
     * Smallest accepted value.
     */
    min: number,
    /**
     * Largest accepted value.
     */
    max: number, }
  | { "type": "bool",
    /**
     * Value used when the parameter is not requested.
     */
    default: boolean, }
  | { "type": "int",
    /**
     * Value used when the parameter is not requested.
     */
    default: number,
    /**
     * Smallest accepted value.
     */
    min: number,
    /**
     * Largest accepted value.
     */
    max: number, };

/**
 * Aesthetic midtone balance, with H-alpha as the reference.
 */
export type NarrowbandBalanceOptions = {
  /**
   * Whether the third plane is physical SII. For HOO, pass OIII in the
   * third plane and set this false; only H-alpha/OIII are measured.
   */
  has_sii: boolean;
  /**
   * 0 protects the minimum; 1 protects the median background.
   */
  shadow_protection: number;
  /**
   * Additional OIII boost after matching to H-alpha; 1 adds no boost.
   */
  oiii_boost: number;
  /**
   * Additional SII boost after matching to H-alpha; 1 adds no boost.
   */
  sii_boost: number;
  /**
   * Maximum common pixels sampled for statistics.
   */
  max_samples: number;
  /**
   * Optional circular exclusion radius around detected stars, for statistics
   * only. None includes stars; this does not mask the output image.
   */
  star_mask_radius: number | null;
};

/**
 * The narrowband filters a calibration predicts the lines through.
 */
export type NarrowbandFilters = "none" | "chroma_3nm" | "chroma_5nm" | "chroma_8nm" | "antlia_3nm_pro" | "antlia_4_5nm_edge" | "astronomik_maxfr_6nm" | "astronomik_maxfr_12nm" | "baader_ultra_3_5nm" | "baader_cmos_6_5nm";

/**
 * A [`ProcessingStep`] as the browser reads and writes it. The server
 * writes the provider's key as both `provider` and `tool`, with the
 * provider's category when it knows it, and reads a step with either key.
 */
export type ProcessingStep = {
  /**
   * The provider's key.
   */
  tool: string;
  provider?: string;
  category?: ProcessingCategory;
  parameters: { [key in string]: ExternalParameterValue };
};

/**
 * The star color rendered white.
 */
export type StackColorWhiteReference = "solar" | {
  "bp_rp": number;
};

/**
 * Where a color build's inputs take their deconvolution and RC-Astro steps
 * from.
 */
export type ColorInputProcessing = "own" | "channels";

export type EmissionProcessing = {
  mode: ContinuumMode;
  lines: { [key in StackColorRole]?: EmissionLineSettings };
  /**
   * Only explicit physical working-unit limits; otherwise use producer clipping maps.
   */
  saturation?: { [key in StackColorRole]?: number };
  fit?: ContinuumFitOptions;
  photometry?: ContinuumPhotometryOptions;
  positive_contribution: boolean;
  broadband_amount: number;
  /**
   * Optional scientific export in calibrated physical units, independent of display amounts.
   */
  flux_calibration?: EmissionFluxCalibration | null;
  /**
   * Follow the color at each place, in PSF Studio. Without it, one scale
   * fitted from field stars is used in the whole picture.
   */
  color?: ColorContinuum | null;
};

/**
 * One schema parameter.
 */
export type ExternalToolParameter = {
  /**
   * Stable-ish name used to request a value, e.g. "stars".
   */
  name: string;
  /**
   * The CLI flag, absent for GUI-only parameters.
   */
  flag: string | null;
  /**
   * Display label, e.g. "Generate Star Image".
   */
  label: string;
  /**
   * Display description.
   */
  description: string;
  /**
   * Type, default, and range.
   */
  kind: ExternalParameterKind;
};

export type NarrowbandProcessing = {
  shared_stretch: boolean;
  balance?: NarrowbandBalanceOptions | null;
  /**
   * Optional sharpening/denoising on linear RGB before calibration and SXT.
   */
  rgb_star_processing?: ProcessingChain | null;
  /**
   * SXT-only settings for each linear branch. Absent keeps the original
   * managed separation defaults; the star policy controls whether it runs.
   */
  nebula_star_separation?: ProcessingChain | null;
  rgb_star_separation?: ProcessingChain | null;
  /**
   * Independent SetiAstro-style linear star residual stretch [0,8].
   * None preserves the legacy paired RGB Auto MTF transfer.
   */
  rgb_star_stretch?: number | null;
  /**
   * Aesthetic green excess reduction on mapped display nebula, before RGB stars.
   */
  green_reduction?: number;
  /**
   * Linked display-star erosion after RGB extraction; zero preserves stars.
   */
  star_reduction?: number;
};

/**
 * The requested chain: at most one step in each category.
 */
export type ProcessingChain = {
  steps: Array<ProcessingStep>;
};

/**
 * A background extraction's settings, as a color preview or a Studio
 * document's step saves them.
 */
export type StackBackgroundExtraction = {
  config: BackgroundConfig;
  correction_mode: CorrectionMode;
  /**
   * Fraction of the fitted correction applied to each channel.
   */
  strength: number;
  /**
   * Keep solved catalog emission out of the background samples. Older
   * requests retain the protected behavior.
   */
  protect_catalog_emission: boolean;
};

/**
 * What a color request asks of calibration. RGB and LRGB requests without
 * this get the defaults: calibrated, sky neutral, white like the Sun.
 */
export type StackColorCalibration = {
  enabled: boolean;
  /**
   * Offset each channel so the sky is the same gray in all three.
   */
  neutralize_background: boolean;
  white_reference: StackColorWhiteReference;
  /**
   * The LRGB filters the channels were taken through. With a set chosen,
   * the calibration predicts each star's colors through the filters and
   * the sensor; with none, it fits the stars' colors with no curves.
   */
  filters?: CalibrationFilters;
  /**
   * The narrowband filters H-alpha, OIII and SII were taken through,
   * which may be another maker's than the LRGB filters. Chosen, the
   * lines are calibrated through them ([`Self::calibrates_lines`]);
   * `none`, they are not. Unset, [`Self::narrowband`] decides, through
   * the narrowband filters of the LRGB filters' maker, as before the two
   * were chosen apart ([`Self::line_filters`]).
   */
  narrowband_filters?: NarrowbandFilters;
  /**
   * The camera's sensor, for the filters' calibration.
   */
  sensor?: CalibrationSensor;
  /**
   * Calibrate H-alpha, OIII and SII too, so that lines of equal flux
   * come out equal: the setting from before narrowband filters were
   * chosen apart, read when [`Self::narrowband_filters`] is unset. Off by
   * default: narrowband palettes are false color, and a field needs many
   * bright stars to measure them through 3 nm filters.
   */
  narrowband?: boolean;
};

/**
 * One stretch in a chain: Seiza's model and how it treats color.
 */
export type StackStretchRequest = {
  model: StretchModel;
  color_strategy: ColorStrategy;
};

export type StackColorProcessing = {
  emission?: EmissionProcessing | null;
  narrowband?: NarrowbandProcessing | null;
  /**
   * Whether the inputs' deconvolution and RC-Astro steps are the build's
   * own or follow each channel's card.
   */
  input_processing?: ColorInputProcessing;
  /**
   * Optional smooth background correction applied to each linear channel
   * independently before cross-channel registration.
   */
  background_extraction: StackBackgroundExtraction | null;
  /**
   * Optional deconvolution of selected registered linear input channels,
   * before display normalization. Empty by default: color previews never
   * restore pixels unless the user explicitly enables a role.
   */
  input_deconvolutions?: { [key in StackColorRole]?: DeconvolutionConfig };
  input_rc_astro?: { [key in StackColorRole]?: ProcessingChain };
  /**
   * BlurXTerminator and NoiseXTerminator on the color channels together:
   * the aligned, normalized linear channels as one three-channel image,
   * before calibration and any stretch. See `color_channel_roles`.
   */
  color_rc_astro?: ProcessingChain | null;
  /**
   * Ordered display stretches applied independently after registration and
   * robust normalization of each physical input channel.
   */
  input_stretches: { [key in StackColorRole]?: Array<StackStretchRequest> };
  /**
   * Ordered display stretches applied to the composed RGB result.
   */
  output_stretches: Array<StackStretchRequest>;
  /**
   * Photometric color calibration against Gaia, on the registered linear
   * channels before any stretch. RGB and LRGB requests without it get the
   * defaults; narrowband palettes never calibrate.
   */
  color_calibration?: StackColorCalibration | null;
};

/**
 * Settings for [`deconvolve`] with a fixed, circular Gaussian PSF.
 */
export type DeconvolutionConfig = {
  /**
   * Measured stellar full width at half maximum, in pixels.
   */
  psf_fwhm_pixels: number;
  /**
   * Richardson-Lucy update count. Small values are intentionally preferred.
   */
  iterations: number;
  /**
   * Blend of the restored estimate into the original, in `[0, 1]`.
   */
  amount: number;
  /**
   * Residual damping floor as a fraction of each channel's sample range.
   */
  noise_fraction: number;
  /**
   * Per-iteration multiplicative correction limit, greater than `1`.
   */
  max_correction: number;
};

/**
 * One tool's live contract, read from `rc-astro <tool> --json`.
 */
export type ExternalToolSchema = {
  /**
   * Contract version of the document (v3 through v6 are known).
   */
  schema_version: number;
  /**
   * The CLI's own version, e.g. "2.6.6". Part of any cache key: a CLI
   * upgrade can change the output for identical inputs.
   */
  cli_version: string;
  /**
   * The subcommand, e.g. "sxt".
   */
  key: string;
  /**
   * Human name, e.g. "RC-Astro StarXTerminator".
   */
  name: string;
  /**
   * The neural-network model generation the run will use. Cache-key
   * material for the same reason as `cli_version`.
   */
  ml_version: number | null;
  /**
   * Whether the product reported a valid license. An unlicensed run
   * would fail with exit code 77; refusing early gives a better message.
   */
  licensed: boolean;
  /**
   * The license line as the CLI printed it, for display.
   */
  license_message: string | null;
  /**
   * Every parameter the document describes, GUI-only ones included.
   */
  parameters: Array<ExternalToolParameter>;
};

export type Target = {
  id: number;
  name: string;
  ra: number | null;
  dec: number | null;
  active: boolean;
  image_count: number;
  accepted_count: number;
  rejected_count: number;
  has_files: boolean;
};

export type ExposureGroup = {
  key: string;
  label: string;
  min_seconds: number | null;
  max_seconds: number | null;
};

export type AstrometryAnalysisStatus = "unavailable" | "catalog_only" | "solved" | "failed";

export type AstrometrySolveMode = "embedded_wcs" | "hinted" | "blind";

/**
 * How the object-catalog search region was established. This keeps a
 * conservative coordinate-only lookup distinct from a known image field.
 */
export type AstrometryCatalogScope = "embedded_footprint" | "solved_footprint" | "estimated_field" | "nearby_target";

/**
 * A celestial coordinate plus the source that gave it its semantic role.
 * Keeping hint and expected coordinates separate prevents a derived center
 * from silently replacing the Target Scheduler target.
 */
export type AstrometryCoordinateSource = {
  ra_deg: number;
  dec_deg: number;
  source: string;
  header_keywords?: Array<string>;
};

/**
 * Object association from known coordinates without a plate solve.
 */
export type CatalogHit = {
  name: string;
  common_name: string;
  kind: string;
  mag: number | null;
  major_arcmin: number | null;
  minor_arcmin: number | null;
  position_angle_deg: number | null;
  ra_deg: number;
  dec_deg: number;
  center_inside: boolean;
  extent_only: boolean;
  distance_from_center_deg: number;
  /**
   * Catalog-based heuristic only; not evidence of pixel visibility.
   */
  predicted_prominence: number;
  stable_id: string;
  source: string;
  aliases: Array<string>;
  parent_ids: Array<string>;
  alternate_ids: Array<string>;
  alternate_sources: Array<string>;
};

export type PointingResult = {
  expected_ra_deg: number;
  expected_dec_deg: number;
  /**
   * Tangent-plane offsets are undefined when the solved center is 90° or
   * more from the intended target. Keep that abstention JSON-safe instead
   * of encoding it as a non-finite float.
   */
  east_offset_arcsec?: number;
  north_offset_arcsec?: number;
  separation_arcsec: number;
  target_in_frame: boolean;
  target_edge_margin_px?: number;
};

/**
 * A TAN solution as PSF Guard's API and a kept solve write it.
 */
export type WcsResponse = {
  crval: [number, number];
  crpix: [number, number];
  cd: [[number, number], [number, number]];
  ctype: [string, string];
  cunit: [string, string];
  radesys: string;
  equinox: number;
};

/**
 * Seiza object identity, hierarchy, and provenance carried through PSF Guard APIs.
 */
export type CatalogObjectIdentity = {
  stable_id: string;
  source: string;
  aliases: Array<string>;
  parent_ids: Array<string>;
  alternate_ids: Array<string>;
  alternate_sources: Array<string>;
};

export type OverlayOutlineResponse = {
  geometry_id: string;
  source_record_id: string;
  role: string;
  quality: string;
  level: string | null;
  contours: Array<OverlayContourResponse>;
};

/**
 * Object projected into a solved image. Core names match
 * `@seiza/astro-overlay` so the frontend can render the shared component
 * without translating the geometry contract.
 */
export type OverlayContourResponse = {
  closed: boolean;
  points: Array<[number, number]>;
};

export type OverlayObjectResponse = {
  name: string;
  common_name: string;
  kind: string;
  mag: number | null;
  x: number;
  y: number;
  semi_major_px: number;
  semi_minor_px: number;
  angle_deg: number | null;
  ra_deg: number;
  dec_deg: number;
  /**
   * Ranking value consumed by the shared overlay's density selection.
   */
  prominence?: number;
  discovered?: string;
  near_capture?: boolean;
  distance_au?: number;
  direction_pa_deg?: number;
  direction_angle_deg?: number;
  /**
   * Pixel-projected Seiza v4 catalog contours. The source-qualified
   * geometry metadata stays attached so consumers can distinguish curated
   * outlines from estimates and fallback extents.
   */
  outlines?: Array<OverlayOutlineResponse>;
  stable_id: string;
  source: string;
  aliases: Array<string>;
  parent_ids: Array<string>;
  alternate_ids: Array<string>;
  alternate_sources: Array<string>;
};

export type AstrometryCatalogFileSignature = {
  name: string;
  path: string;
  format: string;
  size_bytes: number;
  modified_unix_seconds: number;
  modified_subsec_nanos?: number;
  sha256?: string;
  /**
   * The other files read with this one, each by name, size and
   * modification time. The Gaia catalog has them once Gaia DR4 data is
   * installed: the DR4 sky cells, the XP packs, and the DR3 photometry
   * catalog used where a DR4 catalog does not cover an image. Installing
   * or replacing one makes work that read the catalog out of date.
   */
  companions?: string;
};

/**
 * Catalog identity used to distinguish WCS validity from refreshable
 * annotation validity. Managed installs populate bundle/hash fields; custom
 * directories can rely on the individual file metadata until explicitly
 * hashed.
 */
export type AstrometryCatalogSignature = {
  bundle_version?: string;
  files: Array<AstrometryCatalogFileSignature>;
};

/**
 * File identity used to invalidate derived image analysis when a path is
 * replaced in place.
 */
export type AstrometrySourceFingerprint = {
  canonical_path: string;
  size_bytes: number;
  modified_unix_seconds: number;
  modified_subsec_nanos?: number;
};

/**
 * Reproducibility details for a pixel-derived plate solution. Object-catalog
 * provenance remains in `catalog_signature`; this records the solver inputs
 * that established the WCS itself.
 */
export type AstrometrySolverProvenance = {
  seiza_version: string;
  seiza_fits_version: string;
  detection_backend: string;
  star_catalog: AstrometryCatalogFileSignature;
  blind_index?: AstrometryCatalogFileSignature;
};

export type AstrometryAttemptOutcome = "solved" | "no_match" | "insufficient_stars" | "decode_error" | "unsupported_image" | "resource_unavailable" | "cancelled" | "internal_error";

export type AstrometrySolveAttempt = {
  outcome: AstrometryAttemptOutcome;
  modes_attempted: Array<AstrometrySolveMode>;
  detected_stars?: number;
  duration_ms: number;
  /**
   * True only when the pixels decoded and the configured solver had the
   * resources needed to make a quality-relevant determination.
   */
  image_quality_evidence: boolean;
  /**
   * Deterministic outcomes may be reused until a source/resource
   * fingerprint changes. Operational failures are always retried.
   */
  cacheable: boolean;
};

export type AstrometrySolutionResponse = {
  center_ra_deg: number;
  center_dec_deg: number;
  pixel_scale_arcsec_per_pixel: number;
  matched_stars: number;
  rms_arcsec: number;
  image_width: number;
  image_height: number;
  wcs: WcsResponse;
  /**
   * ICRS vertices in image-boundary order.
   */
  footprint: Array<[number, number]>;
  objects: Array<OverlayObjectResponse>;
  catalog_version?: string;
  capture_time?: string;
};

/**
 * Stable top-level per-image response. Header-only analysis fills catalog,
 * embedded-WCS, and pointing fields; later solving phases keep the envelope.
 */
export type AstrometryAnalysis = {
  image_id: number;
  /**
   * The camera the frame's FITS file names (`INSTRUME`), when the
   * request read it: what PSF Studio finds the sensor from for color
   * calibration. Empty when the file names none.
   */
  camera?: string;
  status: AstrometryAnalysisStatus;
  mode?: AstrometrySolveMode;
  hint_source?: AstrometryCoordinateSource;
  expected_source?: AstrometryCoordinateSource;
  solution?: AstrometrySolutionResponse;
  catalog_hits: Array<CatalogHit>;
  catalog_scope?: AstrometryCatalogScope;
  catalog_radius_deg?: number;
  pointing?: PointingResult;
  source_fingerprint: AstrometrySourceFingerprint;
  catalog_signature?: AstrometryCatalogSignature;
  solver_provenance?: AstrometrySolverProvenance;
  solve_attempt?: AstrometrySolveAttempt;
  computed_at: number;
  error?: string;
};

/**
 * One grade assignment inside a batch. Entries may carry different
 * statuses so an undo can restore a mixed selection in one request.
 */
export type BatchGradeEntry = {
  image_id: number;
  status: 'pending' | 'accepted' | 'rejected';
  /**
   * Absent in a request: no reason.
   */
  reason?: string | null;
};

/**
 * The grades the batch replaced, so a client can record undo state
 * without fetching every image first.
 */
export type BatchGradeResponse = {
  updated: number;
  previous: Array<BatchGradeEntry>;
};

/**
 * Readiness of a cache artifact, as reported to the polling frontend.
 */
export type GenerationState = "ready" | "generating" | "error";
