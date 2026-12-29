// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

import type { FlatFamilyNote, CalibrationKind, ChoiceNote, FlatBasis, RuleNote, CalibrationFrameSpan, CalibrationHealthLevel, CalibrationHealthCode } from './calibrations';

import type { ExposureGroup, WcsResponse, AstrometrySourceFingerprint, GenerationState } from './common';

import type { StarSource } from './stacking';

/**
 * Scoring overrides (penalty scales and absolute reject limits) for
 * endpoints that score without the full sequence query, such as the
 * per-image quality context. The fields mean what the matching fields of
 * the server's `SequenceAnalysisQuery` mean; its `scoring_overrides`
 * converts to this type, so both endpoints apply overrides the same way.
 */
export type PenaltyScaleParams = {
  penalty_satellite?: number;
  penalty_pointing?: number;
  penalty_temporal?: number;
  penalty_hfr_rise?: number;
  penalty_star_loss?: number;
  hfr_reject_above?: number;
  star_count_reject_below?: number;
  star_source?: StarSource;
};

/**
 * A catalog's newest light and the frames captured in the same night,
 * oldest first. Both are empty for a catalog with no lights.
 */
export type NewestLights = {
  newest: NewestLight | null;
  night: Array<NightFrame>;
};

/**
 * The catalog's newest light frame.
 */
export type NewestLight = {
  id: number;
  /**
   * When the exposure started, from the catalog's capture date.
   */
  captured_at_ms: number;
  /**
   * When the server received the file, for a frame a plugin uploaded.
   * `None` for frames PSF Guard did not receive itself.
   */
  received_at_ms: number | null;
  project_id: number;
  target_id: number;
  target_name: string | null;
  project_name: string | null;
  filter_name: string;
  exposure_seconds: number | null;
  grading_status: 'pending' | 'accepted' | 'rejected';
  numbers: FrameNumbers;
};

/**
 * One frame of the night, for the trend chart.
 */
export type NightFrame = {
  id: number;
  captured_at_ms: number;
  filter_name: string;
  grading_status: 'pending' | 'accepted' | 'rejected';
  hfr: number | null;
  stars: number | null;
  guiding_rms_arcsec: number | null;
  guiding_rms_pixels: number | null;
};

/**
 * Values read from one frame's metadata. Each is `None` when the frame
 * does not record it.
 */
export type FrameNumbers = {
  hfr: number | null;
  stars: number | null;
  /**
   * Total guiding RMS in arcseconds, as N.I.N.A. records it.
   */
  guiding_rms_arcsec: number | null;
  /**
   * Total guiding RMS in guide-camera pixels, for frames that record no
   * value in arcseconds.
   */
  guiding_rms_pixels: number | null;
  camera_temp_c: number | null;
  camera_target_temp_c: number | null;
  /**
   * Airmass at the start of the exposure.
   */
  airmass: number | null;
  pier_side: string | null;
};

/**
 * Status payload for one artifact (batch-status response element).
 */
export type GenerationStatus = {
  state: GenerationState;
  error?: string;
};

export type SequenceAnalysisRequest = {
  /**
   * Analyze one target. Exactly one scope must be supplied.
   */
  target_id?: number;
  /**
   * Analyze every target with images in one project. This lets grid views
   * load quality results in one request instead of one request per card.
   */
  project_id?: number;
  /**
   * Analyze every target/filter group in this database. Scores remain
   * relative to their own target/filter sequence; this does not start a
   * FITS quality scan.
   */
  all_projects?: boolean;
  filter_name?: string;
  session_gap_minutes?: number;
  weight_star_count?: number;
  weight_hfr?: number;
  weight_eccentricity?: number;
  weight_snr?: number;
  weight_background?: number;
  weight_spatial?: number;
  weight_pointing?: number;
  /**
   * How hard event evidence hits the score, as a multiplier on the
   * built-in penalty: 0 ignores it, 1 (default) keeps the calibrated
   * behavior, up to 2 deepens it.
   */
  penalty_satellite?: number;
  penalty_pointing?: number;
  penalty_temporal?: number;
  /**
   * How hard an HFR above, or a star count below, the sequence's good
   * frames marks a frame down: 0 not at all, 1 (default) the calibrated
   * tolerance band, up to 2 a band half as wide.
   */
  penalty_hfr_rise?: number;
  penalty_star_loss?: number;
  /**
   * Absolute reject limits: recommend rejection when measured HFR
   * exceeds this value or the star count falls below it. Absent (the
   * default) or non-positive disables the check.
   */
  hfr_reject_above?: number;
  star_count_reject_below?: number;
  /**
   * Which measurement of stars and HFR to prefer: `scan` (PSF Guard's
   * quality scan, the default) or `capture` (N.I.N.A.'s recorded values).
   */
  star_source?: StarSource;
};

export type PixelPoint = {
  x: number;
  y: number;
};

export type PixelSegment = {
  start: PixelPoint;
  end: PixelPoint;
};

/**
 * Whether the predicted path was tested and supported by image pixels.
 */
export type PixelTrailAlignmentStatus = "detected" | "not_detected" | "not_evaluated";

/**
 * Why a prediction could not be evaluated for pixel evidence.
 */
export type PixelTrailNotEvaluatedReason = "empty_path" | "too_short" | "insufficient_coverage";

/**
 * Qualitative interpretation of the generic bright-trail heuristic.
 */
export type BrightTrailRiskLevel = "low" | "possible" | "high";

/**
 * Pixel evidence associated with one predicted satellite track.
 *
 * `aligned_segments` deliberately preserves the prediction's polyline
 * structure. It is populated only for a detection; the original prediction
 * remains unchanged.
 */
export type PixelTrailAlignment = {
  status: PixelTrailAlignmentStatus;
  not_evaluated_reason?: PixelTrailNotEvaluatedReason;
  aligned_segments?: Array<PixelSegment>;
  start_normal_offset_px: number;
  end_normal_offset_px: number;
  mean_normal_offset_px: number;
  angle_delta_deg: number;
  contrast_adu: number;
  contrast_sigma: number;
  continuity: number;
  /**
   * Fraction of the sampled predicted path used by the fitted score.
   */
  coverage: number;
  search_radius_px: number;
};

/**
 * The source a set's frames are compared on, chosen for star counts and
 * HFR apart: a source with only one of the two must not cost the set the
 * other.
 */
export type ComparedOn = {
  star_count: StarSource;
  hfr: StarSource;
};

/**
 * The readings matching compares, as the light's header gives them.
 */
export type CalibrationExplainedLight = {
  file: string;
  night: string | null;
  filter: string | null;
  exposure_s: number | null;
  gain: number | null;
  offset: number | null;
  binning: string | null;
  camera_temp: number | null;
  rotator_deg: number | null;
  camera: string | null;
  telescope: string | null;
  focal_length_mm: number | null;
};

/**
 * Nights of one master whose flats were measured against each other and
 * found alike.
 */
export type CalibrationMeasuredAlike = {
  nights: number;
  dust: number;
  broad: number;
};

export type CalibrationRefusedFrames = {
  night: string;
  frames: number;
  reason: string;
};

/**
 * A frame's size in pixels, as its header's `NAXIS1` and `NAXIS2`.
 */
export type ImageFrameSize = {
  width: number;
  height: number;
  /**
   * The part of the frame the viewer draws, in the frame's pixels, when
   * its rig hides the overscan; absent to draw the whole frame. Filled
   * for each response from the settings in force ([`Self::for_viewer`]).
   */
  visible?: { x: number; y: number; width: number; height: number };
};

/**
 * Issue categories for quality problems detected in image sequences.
 */
export type IssueCategory = "likely_clouds" | "possible_obstruction" | "focus_drift" | "tracking_error" | "wind_shake" | "sky_brightening" | "off_target" | "stable_offset" | "pointing_jump" | "pointing_drift" | "rotation_skew" | "plate_solve_failed" | "satellite_trail_risk" | "no_stars_detected" | "hfr_above_limit" | "soft_stars" | "star_count_below_limit" | "sensor_temperature" | "unknown_degradation";

/**
 * Per-image metric scores. One means the value is within the comparison's
 * normal band; zero means it reached that metric's severe-deviation bound.
 */
export type NormalizedMetrics = {
  star_count: number | null;
  hfr: number | null;
  eccentricity: number | null;
  snr: number | null;
  background: number | null;
  /**
   * Spatial star coverage: 1.0 = stars across the whole frame, 0.0 = half
   * or more of the frame's grid cells without stars. Unlike the other
   * metrics this is an absolute mapping, not sequence-relative: a dead
   * cell fraction is already dimensionless and comparable across setups.
   */
  spatial_coverage: number | null;
  /**
   * Photometric transparency mapped to 0..1 (1.0 at nominal flux, 0.0 at
   * <= 60% of reference flux). Absolute mapping like spatial_coverage.
   */
  transparency: number | null;
  /**
   * Absolute pointing quality from a pixel-derived plate solution.
   */
  pointing: number | null;
};

export type PointingQuality = {
  pixel_solved: boolean;
  solve_failed: boolean;
  image_quality_evidence: boolean;
  /**
   * True when offsets use an authoritative intended target. False means
   * they use the sequence's first solved center for relative motion only.
   */
  expected_target: boolean;
  flags: Array<IssueCategory>;
  east_offset_arcsec?: number;
  north_offset_arcsec?: number;
  separation_arcsec?: number;
  field_fraction_offset?: number;
  reference_offset_arcsec?: number;
  /**
   * Residual from the segment's own robust center as a fraction of the
   * short field axis. For stable-offset segments this, not the absolute
   * target offset, is what pointing scoring uses.
   */
  reference_field_fraction?: number;
  drift_rate_arcsec_per_hour?: number;
  /**
   * Direction of celestial north from image up, degrees, positive toward
   * image right, from the fresh solve's CD matrix.
   */
  field_rotation_deg?: number;
  /**
   * East and west swap sides compared with the sky.
   */
  field_mirrored?: boolean;
  /**
   * This frame's rotation against the robust rotation of its framing
   * segment, modulo a half turn, in (-90, 90] degrees.
   */
  rotation_skew_deg?: number;
  /**
   * The rotation the scheduler planned for the target, as recorded.
   */
  planned_rotation_deg?: number;
  /**
   * Solved minus planned rotation, modulo a half turn so a meridian flip
   * matches the plan, sign-corrected for a mirrored field.
   */
  planned_rotation_offset_deg?: number;
  /**
   * The solved rotation sits more than `PLANNED_ROTATION_MIN_DEG` from
   * the planned rotation, so the frame is flagged Rotation skew.
   */
  rotation_off_plan?: boolean;
  /**
   * Set when the field turned away from the target's usual framing while
   * the rotator reported no matching turn: how far the solved rotation
   * sits from the reported angle beyond this rig's usual offset, modulo a
   * half turn. A slip, a lost sync, or a camera turned by hand.
   */
  rotator_skew_deg?: number;
  matched_stars?: number;
  rms_arcsec?: number;
  error?: string;
};

export type SatelliteFrameMetrics = {
  predicted_tracks: number;
  potentially_bright_count: number;
  high_risk_count: number;
  maximum_bright_trail_risk: number;
  pixel_alignment_attempted: boolean;
  pixel_aligned_count: number;
  pixel_aligned_high_risk_count: number;
  reject_recommended: boolean;
  association: string;
};

export type SatelliteCatalogState = "configured" | "fresh" | "downloaded" | "stale_fallback" | "cached";

export type SatelliteCatalogProvenance = {
  source: string;
  provider?: 'celes_trak_active' | 'seiza_mirror' | 'iau_sat_checker';
  state: SatelliteCatalogState;
  cache_path?: string;
  size_bytes?: number;
  modified_unix_seconds?: number;
  retrieved_at?: string;
  /**
   * Epoch requested from a historical catalog service. This is distinct
   * from the time at which the response was downloaded.
   */
  query_epoch?: string;
  /**
   * Exact identity of the orbital-element payload, independent of its
   * filename or retrieval timestamp.
   */
  content_sha256?: string;
  warning?: string;
};

export type SatelliteExposureContext = {
  start_utc: string;
  end_utc: string;
  duration_seconds: number;
  latitude_deg: number;
  longitude_deg: number;
  altitude_m: number;
  provenance: string;
  header_keywords: Array<string>;
};

export type SatelliteRiskSummary = {
  track_count: number;
  potentially_bright_count: number;
  high_risk_count: number;
  maximum_bright_trail_risk: number;
  pixel_alignment_attempted: boolean;
  pixel_aligned_count: number;
  pixel_aligned_high_risk_count: number;
  reject_recommended: boolean;
};

export type Image = {
  id: number;
  exposure_group: ExposureGroup | null;
  project_id: number;
  project_name: string;
  project_display_name: string;
  target_id: number;
  target_name: string;
  acquired_date: number | null;
  /**
   * The observing night the light belongs to, `YYYY-MM-DD`, split at its
   * rig's local noon ([`psf_stacking::calibration::LightNights`]). Absent for a
   * light with no capture time, and from the single-image view.
   */
  night?: string;
  filter_name: string;
  grading_status: number;
  reject_reason: string | null;
  metadata: Record<string, unknown>;
  filesystem_path: string | null;
  /**
   * Calibrated and registered copies of this light, each a view the
   * detail can switch to.
   */
  copies?: Array<ImageCopy>;
  /**
   * The frame's size in pixels, from one header of its camera setup
   * (see `frame_shapes`), for shaping its thumbnail. Absent until known.
   */
  frame_size?: ImageFrameSize;
};

/**
 * One calibrated or registered copy of a light.
 */
export type ImageCopy = {
  /**
   * Pass as `copy=` to previews, stars and PSF to view this copy.
   */
  uuid: string;
  kind: 'calibrated' | 'registered';
  steps: string;
  /**
   * "Calibrated + registered".
   */
  label: string;
  file_name: string;
  /**
   * The light's own file is this copy (no raw frame yet).
   */
  primary: boolean;
  /**
   * Found on disk. Only the detail view checks; lists leave it out.
   */
  available?: boolean;
};

export type StarInfo = {
  x: number;
  y: number;
  hfr: number;
  fwhm: number;
  brightness: number;
  eccentricity: number;
  /**
   * PSF orientation in radians (elongation direction), when a PSF model
   * was fitted. The tilt inspector uses the per-region mean direction to
   * tell tilt from curvature and astigmatism.
   */
  theta: number | null;
};

export type StarDetectionResponse = {
  detected_stars: number;
  average_hfr: number;
  average_fwhm: number;
  /**
   * Frame dimensions in pixels, so a client can place stars into
   * regions (tilt and aberration inspection) without a second lookup.
   */
  width: number | null;
  height: number | null;
  stars: Array<StarInfo>;
  /**
   * Per-region star statistics over the 3×3 grid, computed server-side by
   * `seiza-stars` so every consumer reads the same numbers the inspector
   * shows. Defaulted so star caches written before this field deserialize;
   * the handler recomputes on serve either way.
   */
  cells: Array<TiltCell>;
  /**
   * ASTAP-style corner-vs-center tilt and curvature verdict, when frame
   * dimensions are known.
   */
  tilt: TiltSummaryInfo | null;
};

/**
 * One 3×3 grid cell's aggregate star statistics, for tilt and aberration
 * inspection. Mirrors `seiza_stars::tilt::CellStats`.
 */
export type TiltCell = {
  row: number;
  col: number;
  star_count: number;
  median_hfr: number | null;
  median_eccentricity: number | null;
  /**
   * Mean elongation direction in radians over [0, π); axial circular mean.
   */
  mean_theta: number | null;
  /**
   * Direction agreement, 0 (random) to 1 (aligned).
   */
  theta_coherence: number;
};

/**
 * One corner's median HFR. `corner` is kebab-case: "top-left" et al.
 */
export type TiltCorner = {
  corner: 'top-left' | 'top-right' | 'bottom-left' | 'bottom-right';
  hfr: number | null;
};

/**
 * The tilt-versus-curvature verdict. Mirrors `seiza_stars::tilt::TiltSummary`.
 */
export type TiltSummaryInfo = {
  center_hfr: number | null;
  corners: Array<TiltCorner>;
  mean_hfr: number | null;
  /**
   * (worst corner − best corner) / mean HFR, percent.
   */
  tilt_percent: number | null;
  /**
   * mean(corners) / center − 1, percent.
   */
  curvature_percent: number | null;
  worst_corner: string | null;
  best_corner: string | null;
};

export type SatelliteTrackPrediction = {
  name: string;
  label: string;
  norad_id?: number;
  cospar_id?: string;
  association: string;
  element_epoch_utc: string;
  element_age_seconds: number;
  sample_interval_seconds: number;
  clipped_segments: Array<[[number, number], [number, number]]>;
  clipped_length_px: number;
  maximum_elevation_deg: number;
  minimum_range_km: number;
  maximum_sunlight_fraction: number;
  maximum_apparent_rate_arcsec_per_second?: number;
  maximum_pixel_rate_px_per_second?: number;
  /**
   * Heuristic 0..1 chance of a visible trail. This is deliberately not an
   * apparent magnitude and does not claim a pixel detection.
   */
  bright_trail_risk: number;
  risk_level: BrightTrailRiskLevel;
  /**
   * Pixel evidence fitted inside a bounded corridor around this orbital
   * prediction. The predicted segments above remain unchanged.
   */
  pixel_alignment?: PixelTrailAlignment;
};

export type SatelliteAnalysis = {
  image_id: number;
  association: 'predicted_not_pixel_detected' | 'predicted_pixel_checked' | 'predicted_with_pixel_alignment';
  seiza_version: string;
  seiza_satellites_version: string;
  pixel_alignment_version: number;
  source_fingerprint: AstrometrySourceFingerprint;
  /**
   * Exact WCS used for projection; also invalidates predictions after a
   * re-solve even when the FITS file itself did not change.
   */
  astrometry_wcs: WcsResponse;
  image_width: number;
  image_height: number;
  exposure: SatelliteExposureContext;
  catalog: SatelliteCatalogProvenance;
  elements_considered: number;
  propagation_failures: number;
  stale_elements: number;
  tracks: Array<SatelliteTrackPrediction>;
  risk: SatelliteRiskSummary;
  pixel_alignment_error?: string;
  computed_at: number;
};

export type SatelliteAnalysisStatus = {
  analysis?: SatelliteAnalysis;
  orbital_elements_cached: boolean;
};

export type ImageQuery = {
  /**
   * Comma-separated query fields to return instead of complete image records.
   */
  fields?: string;
  /**
   * Use the same score settings as the Sequence view.
   */
  scoring?: PenaltyScaleParams;
  /**
   * Flat group or session key for flat_group and flat_flagged.
   */
  group?: string;
  /**
   * Narrow the rows before evaluating aggregates in the expression.
   */
  scope?: string;
  where?: string;
  /**
   * Comma-separated fields. Prefix a field with - for descending order.
   */
  sort?: string;
  /**
   * Group exposure families across the project’s mosaic panels.
   */
  mosaic?: boolean;
  project_id?: number;
  target_id?: number;
  status?: 'pending' | 'accepted' | 'rejected';
  /**
   * Only this filter's frames, matched without regard to case; paging
   * counts the matching frames only.
   */
  filter_name?: string;
  limit?: number;
  offset?: number;
  /**
   * The view's night split, `rig` or `catalog`, over the `light_nights`
   * calibration setting.
   */
  nights?: 'rig' | 'catalog';
};

export type UpdateGradeRequest = {
  status: 'pending' | 'accepted' | 'rejected';
  reason?: string;
};

export type PreviewOptions = {
  size?: 'screen' | 'large' | 'original';
  stretch?: boolean;
  midtone?: number;
  shadow?: number;
  max_stars?: number;
  /**
   * Render a one-shot-color mosaic in colour instead of luminance.
   *
   * On by default — a colour camera's frame should look like what it
   * recorded. Pass `color=false` for the luminance rendition, which is
   * what the grader measures. A frame with no `BAYERPAT` has no colour to
   * show and renders greyscale either way.
   */
  color?: boolean;
  /**
   * A calibrated or registered copy's uuid, to render it instead of the
   * light's own file.
   */
  copy?: string;
};

/**
 * One thing wrong with one light.
 */
export type LightCalibrationFinding = {
  code: CalibrationHealthCode;
  level: CalibrationHealthLevel;
  /**
   * In plain words, with its numbers.
   */
  reason: string;
  /**
   * The kinds of calibration frame it is about, so a view of one light
   * can point at them. Every kind when nothing matches the light.
   */
  kinds?: Array<CalibrationKind>;
};

export type CalibrationNightFrames = {
  night: string;
  frames: number;
  /**
   * The coldest and warmest sensor reading among them.
   */
  temp_min_c?: number;
  temp_max_c?: number;
};

export type CalibrationKeptOutFrame = {
  file: string;
  night: string;
  reason: string;
};

export type CalibrationSuspectFrame = {
  file: string;
  night: string;
  reason: string;
};

export type CalibrationKindExplanation = {
  /**
   * `bias`, `dark` or `flat`.
   */
  kind: CalibrationKind;
  /**
   * The frames a master would take, in sum: how many, their sensor
   * temperatures and their nights, to set against the light's.
   */
  master: CalibrationFrameSpan;
  /**
   * The nights whose frames a master would take.
   */
  used: Array<CalibrationNightFrames>;
  /**
   * Frames that match, but another set was taken instead.
   */
  matching_unused: Array<CalibrationNightFrames>;
  /**
   * Frames that do not match, by night and reason, newest night first.
   */
  refused: Array<CalibrationRefusedFrames>;
  /**
   * Frames that match but stay out, each with its file and why: graded
   * poor or kept out by hand. They are counted under `refused` too.
   */
  kept_out: Array<CalibrationKeptOutFrame>;
  /**
   * Frames the master would take though they are graded suspect, each
   * with its file and the grade's reason.
   */
  suspect: Array<CalibrationSuspectFrame>;
  /**
   * Flats for other filters, counted rather than listed.
   */
  other_filters: number;
  /**
   * Frames from another camera or sensor size, counted.
   */
  other_cameras: number;
  /**
   * Flats only: how they were chosen around a measured change, in words.
   */
  chosen_by?: string;
  /**
   * Flats only: the choice itself, for the panel to mark.
   */
  basis?: FlatBasis;
  /**
   * Flats only: the response family they come from, when measured
   * grouping chose one at another angle than the light's or by its own
   * pixels.
   */
  family?: FlatFamilyNote;
  /**
   * Flats only: when the master mixes nights measured alike, the largest
   * difference between them, fractions of the background.
   */
  alike?: CalibrationMeasuredAlike;
  /**
   * Flats only: a person's choices for this light, in force or orphaned.
   */
  choices?: Array<ChoiceNote>;
  /**
   * Flats only, with measured grouping: the changes a person could put
   * this light on a side of, and the groups it could take.
   */
  choice_options?: FlatChoiceOptions;
};

/**
 * What a person can choose for one light's flats.
 */
export type FlatChoiceOptions = {
  /**
   * Changes it can be put on a side of: those whose window holds it,
   * those its flats were chosen around, and those with a choice.
   */
  changes: Array<FlatChangeOption>;
  /**
   * Groups its flats can come from: every group of the families whose
   * flats pass its other gates, the one it takes now first.
   */
  groups: Array<FlatGroupOption>;
};

/**
 * One change a light can be put on a side of.
 */
export type FlatChangeOption = {
  key: string;
  start: number;
  end: number;
  /**
   * "new dust: 1 shadow near (1423, 3545)".
   */
  what: string;
  camera_side: boolean;
  filters: Array<string>;
  /**
   * Where its time, session or pixels put the light, and by which.
   */
  side: 'before' | 'after' | null;
  by: 'time' | 'session' | 'pixels' | 'undetermined' | 'person';
  /**
   * The side a person chose, when one did.
   */
  chosen: 'before' | 'after' | null;
  /**
   * The light was shot inside the change's window.
   */
  inside: boolean;
};

/**
 * One group a light can take.
 */
export type FlatGroupOption = {
  /**
   * The response key of the group's first session: what a choice names.
   */
  response_key: string;
  family: string;
  first_night: string;
  last_night: string;
  sessions: number;
  /**
   * The light's flats come from it now.
   */
  current: boolean;
  /**
   * A person chose it for the light.
   */
  chosen: boolean;
};

/**
 * For one light, every frame the library holds for its camera and what
 * became of it: the frames each master would take, the frames that match
 * but lose to a nearer set, and the frames refused, with the reason, all
 * grouped by night.
 */
export type ImageCalibrationExplanation = {
  light: CalibrationExplainedLight;
  kinds: Array<CalibrationKindExplanation>;
  /**
   * What the library's health check finds for this light now, poor
   * first, each naming the kinds it is about.
   */
  findings: Array<LightCalibrationFinding>;
  /**
   * What a check would have found had a setting not turned it off, so
   * the account can say why the light was not flagged.
   */
  waived: Array<LightCalibrationFinding>;
  /**
   * The rules the light was matched and checked with.
   */
  rules: LightCalibrationRules;
};

/**
 * The rules one light was matched and checked with: its rig, and every
 * setting that differs from its default, with who set it.
 */
export type LightCalibrationRules = {
  /**
   * The library's key for the light's rig, from its telescope, camera,
   * frame size and binning; the key a rig's own settings are kept under.
   */
  rig_uuid: string;
  /**
   * How the light's header names the rig.
   */
  rig_name: string;
  /**
   * Whether the rig has settings of its own.
   */
  rig_has_settings: boolean;
  notes: Array<RuleNote>;
};

export type SequenceAnalysisResponse = {
  sequences: Array<ScoredSequence>;
  target_filter_rollups: Array<TargetFilterRollup>;
};

export type TargetFilterScore = {
  image_id: number;
  quality_score: number;
  normalized_metrics: NormalizedMetrics;
  details: string | null;
};

export type TargetFilterRollup = {
  target_id: number;
  target_name: string;
  filter_name: string;
  session_start: number | null;
  session_end: number | null;
  image_count: number;
  unavailable_image_count: number;
  images: Array<TargetFilterScore>;
  summary: SequenceSummary;
};

export type ScoredSequence = {
  target_id: number;
  target_name: string;
  filter_name: string;
  session_start: number | null;
  session_end: number | null;
  image_count: number;
  reference_values: ReferenceValues;
  images: Array<ImageQualityResult>;
  summary: SequenceSummary;
};

/**
 * Per-cell evidence that can be drawn over an image. Every mask is
 * row-major and has `grid_cols * grid_rows` entries.
 */
export type QualityRegionOverlay = {
  grid_cols: number;
  grid_rows: number;
  image_width: number;
  image_height: number;
  low_star_cells: Array<boolean>;
  extinction_cells: Array<boolean>;
  star_loss_cells: Array<boolean>;
  background_rise_cells: Array<boolean>;
  background_fall_cells: Array<boolean>;
  glow_cells: Array<boolean>;
};

/**
 * A star count and the HFR measured with it.
 */
export type StarMeasure = {
  star_count: number | null;
  hfr: number | null;
};

/**
 * A frame's star count and HFR from each source that measured them, and
 * which source each check used, for the UI to show both values and mark
 * the one in use.
 */
export type FrameStars = {
  /**
   * What the capture software recorded.
   */
  capture?: StarMeasure;
  /**
   * What PSF Guard's quality scan measured. A failed scan has none.
   */
  scan?: StarMeasure;
  /**
   * The source the Min stars limit and the zero-star cap read.
   */
  star_count_source?: StarSource;
  /**
   * The source the Max HFR limit reads.
   */
  hfr_source?: StarSource;
  /**
   * The source every frame of the set is compared on, for each value.
   */
  compared_on: ComparedOn;
};

/**
 * Quality analysis result for a single image within its sequence context.
 */
export type ImageQualityResult = {
  image_id: number;
  quality_score: number;
  temporal_anomaly_score: number;
  category: IssueCategory | null;
  flags: Array<IssueCategory>;
  normalized_metrics: NormalizedMetrics;
  pointing?: PointingQuality;
  satellite?: SatelliteFrameMetrics;
  regrade_reason?: string;
  /**
   * Measured image regions that support a localized quality finding. The
   * UI may draw these cells over the image; global findings leave it empty.
   */
  spatial_overlay?: QualityRegionOverlay;
  /**
   * The frame's star count and HFR from each source, and which one
   * scoring used.
   */
  stars?: FrameStars;
  details: string | null;
};

/**
 * Progress of the (singleton per-DB) spatial scan.
 */
export type SpatialScanProgress = {
  running: boolean;
  /**
   * `spatial`, `astrometry`, or `complete`.
   */
  stage: string;
  target_id: number | null;
  filter_name: string | null;
  total: number;
  processed: number;
  /**
   * Images skipped because a cached entry already existed.
   */
  skipped_cached: number;
  spatial_processed: number;
  astrometry_processed: number;
  solved: number;
  solve_failed: number;
  operational_errors: number;
  /**
   * Images whose FITS file could not be found or read.
   */
  errors: number;
  current_file: string | null;
  started_at: number | null;
  finished_at: number | null;
  last_error: string | null;
  /**
   * Started by background work (a database-wide analysis or new frames),
   * not by a person; it steps aside while interactive work runs.
   */
  automatic: boolean;
  /**
   * What an automatic scan waits for while it steps aside, such as
   * `a stack build`; `None` while it runs.
   */
  waiting_for: string | null;
};

/**
 * Status returned by both the scan-start and scan-progress endpoints.
 */
export type SpatialScanStatus = {
  /**
   * POST: whether this request started a new scan. GET: whether a scan is
   * currently running.
   */
  started: boolean;
  progress: SpatialScanProgress;
  /**
   * Total number of images with cached spatial metrics in this database.
   */
  cached_count: number;
  /**
   * Work left in the requested target/filter scope. GET only.
   */
  scope?: QualityScanScopeStatus;
};

/**
 * Cached pixel-quality work left in a target/filter scope.
 */
export type QualityScanScopeStatus = {
  target_id: number;
  filter_name: string | null;
  total_frames: number;
  pending_frames: number;
  new_frames: number;
  outdated_frames: number;
  needs_analysis: boolean;
};

/**
 * Optional target/filter scope for the quality-scan status endpoint.
 */
export type SpatialScanStatusRequest = {
  target_id?: number;
  filter_name?: string;
};

/**
 * Request body for starting a spatial (occlusion) metrics scan.
 */
export type SpatialScanRequest = {
  target_id: number;
  filter_name?: string;
  /**
   * Recompute all cached quality evidence, including satellite predictions.
   */
  force?: boolean;
  force_spatial?: boolean;
  force_astrometry?: boolean;
  force_satellites?: boolean;
  /**
   * Write measured star count and HFR into imported images' metadata
   * (missing keys only; default true).
   */
  fill_metadata?: boolean;
};

export type QualityBackfillProgress = {
  running: boolean;
  force: boolean;
  total_targets: number;
  processed_targets: number;
  current_target_id: number | null;
  started_at: number | null;
  finished_at: number | null;
};

export type QualityBackfillStatus = {
  started: boolean;
  progress: QualityBackfillProgress;
  /**
   * Frames arriving by sync, upload or auto-import are analyzed too.
   */
  analyze_new_frames: boolean;
  /**
   * A person paused the analysis: it resumes at Resume or the next
   * start.
   */
  paused: boolean;
};

export type QualityBackfillRequest = {
  /**
   * Recompute cached star, background, photometry, and pointing evidence.
   */
  force?: boolean;
  /**
   * Write measured star count and HFR into imported images' metadata
   * (missing keys only; default true).
   */
  fill_metadata?: boolean;
};

/**
 * Summary statistics for a scored sequence.
 */
export type SequenceSummary = {
  excellent_count: number;
  good_count: number;
  fair_count: number;
  poor_count: number;
  bad_count: number;
  cloud_events_detected: number;
  focus_drift_detected: boolean;
  tracking_issues_detected: boolean;
  out_of_target_count: number;
  plate_solve_failed_count: number;
  /**
   * Frames whose solved field rotation departs from their framing segment.
   */
  rotation_skew_count: number;
  satellite_risk_count: number;
};

/**
 * Reference values representing the best metrics observed in a sequence.
 */
export type ReferenceValues = {
  best_star_count: number | null;
  best_hfr: number | null;
  best_eccentricity: number | null;
  best_snr: number | null;
  best_background: number | null;
};

export type ImageQualityResponse = {
  image_id: number;
  quality: ImageQualityResult | null;
  sequence_target_id: number | null;
  sequence_filter_name: string | null;
  sequence_image_count: number | null;
  reference_values: ReferenceValues | null;
};
