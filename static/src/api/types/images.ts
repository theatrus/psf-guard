// Types for light frames: lists, previews, grades and analysis.

import type { GenerationProgress, CalibrationMasterSource, CalibrationFrameView, CalibrationFrameSize, CalibrationFrameStretch, StudioRenderSize, CalibrationRuleValue, CalibrationKind, PenaltyScaleParams } from './common';
import type { ExposureGroup, GenerationState } from '../../generated/api/common';
import type { StarSource } from '../../generated/api/stacking';
import type { CalibrationHealthCode, CalibrationHealthLevel } from '../../generated/api/calibrations';

export interface Image {
  exposure_group?: ExposureGroup | null;
  id: number;
  project_id: number;
  project_name: string;
  project_display_name: string;
  target_id: number;
  target_name: string;
  acquired_date: number | null;
  /** The observing night, `YYYY-MM-DD`, split at its rig's local noon.
   *  Absent from the single-image view and from older servers. */
  night?: string;
  filter_name: string | null;
  grading_status: number;
  reject_reason: string | null;
  metadata: Record<string, any>; // eslint-disable-line @typescript-eslint/no-explicit-any
  filesystem_path: string | null;
  /** Calibrated and registered copies of this light (absent when none). */
  copies?: ImageCopy[];
  /** The frame's size in pixels, read once per camera setup, to shape its
   *  thumbnail. Absent until the server has read it. */
  /**
   * The frame's size in pixels, and the part of it the viewer draws when
   * its rig hides overscan (`visible`, in the frame's pixels).
   */
  frame_size?: {
    width: number;
    height: number;
    visible?: { x: number; y: number; width: number; height: number };
  };
}

/** A calibrated or registered copy of a light that other software wrote. */
export interface ImageCopy {
  /** Pass as `copy` to previews, stars and PSF to view this copy. */
  uuid: string;
  kind: 'calibrated' | 'registered';
  /** `calibrated,cosmetic,registered`. */
  steps: string;
  /** "Calibrated + registered". */
  label: string;
  file_name: string;
  /** The light's own file is this copy: no raw frame yet. */
  primary: boolean;
  /** Found on disk; only the image detail checks. */
  available?: boolean;
}

export interface StarInfo {
  x: number;
  y: number;
  hfr: number;
  fwhm: number;
  brightness: number;
  eccentricity: number;
  /** PSF orientation in radians (elongation direction), when fitted. */
  theta?: number | null;
}

export interface StarDetectionResponse {
  detected_stars: number;
  average_hfr: number;
  average_fwhm: number;
  /** Frame dimensions in pixels; absent from pre-v3 cached results. */
  width?: number | null;
  height?: number | null;
  stars: StarInfo[];
  /** Per-region statistics over the 3×3 grid, computed server-side by
   * seiza-stars. Absent only from a server predating the field. */
  cells?: TiltCell[];
  tilt?: TiltSummaryInfo | null;
}

/** One 3×3 grid cell's aggregate star statistics (server-computed). */
export interface TiltCell {
  row: number;
  col: number;
  star_count: number;
  median_hfr: number | null;
  median_eccentricity: number | null;
  /** Mean elongation direction in radians over [0, π); axial circular mean. */
  mean_theta: number | null;
  /** Direction agreement, 0 (random) to 1 (aligned). */
  theta_coherence: number;
}

export type TiltCornerName = 'top-left' | 'top-right' | 'bottom-left' | 'bottom-right';

export interface TiltCorner {
  corner: TiltCornerName;
  hfr: number | null;
}

/** ASTAP-style corner-vs-center tilt and curvature verdict (server-computed). */
export interface TiltSummaryInfo {
  center_hfr: number | null;
  corners: TiltCorner[];
  mean_hfr: number | null;
  tilt_percent: number | null;
  curvature_percent: number | null;
  worst_corner: TiltCornerName | null;
  best_corner: TiltCornerName | null;
}

export type BrightTrailRiskLevel = 'low' | 'possible' | 'high';

export interface PixelTrailSegment {
  start: { x: number; y: number };
  end: { x: number; y: number };
}

export interface PixelTrailAlignment {
  status: 'detected' | 'not_detected' | 'not_evaluated';
  not_evaluated_reason?: 'empty_path' | 'too_short' | 'insufficient_coverage';
  aligned_segments?: PixelTrailSegment[];
  start_normal_offset_px: number;
  end_normal_offset_px: number;
  mean_normal_offset_px: number;
  angle_delta_deg: number;
  contrast_adu: number;
  contrast_sigma: number;
  continuity: number;
  coverage: number;
  search_radius_px: number;
}

export interface SatelliteTrackPrediction {
  name: string;
  label: string;
  norad_id?: number;
  cospar_id?: string;
  association: 'predicted';
  element_epoch_utc: string;
  element_age_seconds: number;
  sample_interval_seconds: number;
  clipped_segments: [[number, number], [number, number]][];
  clipped_length_px: number;
  maximum_elevation_deg: number;
  minimum_range_km: number;
  maximum_sunlight_fraction: number;
  maximum_apparent_rate_arcsec_per_second?: number;
  maximum_pixel_rate_px_per_second?: number;
  bright_trail_risk: number;
  risk_level: BrightTrailRiskLevel;
  pixel_alignment?: PixelTrailAlignment;
}

export interface SatelliteAnalysis {
  image_id: number;
  association: 'predicted_not_pixel_detected' | 'predicted_pixel_checked' | 'predicted_with_pixel_alignment';
  seiza_version: string;
  seiza_satellites_version: string;
  pixel_alignment_version: number;
  image_width: number;
  image_height: number;
  exposure: {
    start_utc: string;
    end_utc: string;
    duration_seconds: number;
    latitude_deg: number;
    longitude_deg: number;
    altitude_m: number;
    provenance: string;
    header_keywords: string[];
  };
  catalog: {
    source: string;
    provider?: 'celes_trak_active' | 'seiza_mirror' | 'iau_sat_checker';
    state: 'configured' | 'fresh' | 'downloaded' | 'stale_fallback' | 'cached';
    cache_path?: string;
    size_bytes?: number;
    modified_unix_seconds?: number;
    retrieved_at?: string;
    query_epoch?: string;
    content_sha256?: string;
    warning?: string;
  };
  elements_considered: number;
  propagation_failures: number;
  stale_elements: number;
  tracks: SatelliteTrackPrediction[];
  risk: {
    track_count: number;
    potentially_bright_count: number;
    high_risk_count: number;
    maximum_bright_trail_risk: number;
    pixel_alignment_attempted: boolean;
    pixel_aligned_count: number;
    pixel_aligned_high_risk_count: number;
    reject_recommended: boolean;
  };
  pixel_alignment_error?: string;
  computed_at: number;
}

export interface SatelliteAnalysisStatus {
  analysis?: SatelliteAnalysis;
  orbital_elements_cached: boolean;
}

export interface ImageQuery {
  mosaic?: boolean;
  project_id?: number;
  target_id?: number;
  status?: 'pending' | 'accepted' | 'rejected';
  limit?: number;
  offset?: number;
  /** The view's night split over the server's setting (useNightSplit). */
  nights?: 'rig' | 'catalog';
}

export interface UpdateGradeRequest {
  status: 'pending' | 'accepted' | 'rejected';
  reason?: string;
}

export interface PreviewOptions {
  size?: 'screen' | 'large' | 'original';
  stretch?: boolean;
  midtone?: number;
  shadow?: number;
  max_stars?: number;
  /** Render a one-shot-color mosaic in colour. Mono frames ignore it. */
  color?: boolean;
  /** A calibrated or registered copy's uuid, to render it instead. */
  copy?: string;
}

export interface GenerationStatus {
  state: GenerationState;
  error?: string;
  /** The HTTP status of the answer, when the server refused the status
   *  request itself: 404 for a draft the server no longer has. */
  refused?: number;
  /** What the server is doing while the artifact is generated, for the
   *  artifacts whose status says: a PSF Studio picture's render. */
  progress?: GenerationProgress;
}

// Identifies one artifact for the batch generation-status poll. Mirrors the
// query params of getPreviewUrl / getAnnotatedUrl.
export interface ImagePreviewDescriptor {
  imageId: number;
  kind: 'preview' | 'annotated';
  size: 'screen' | 'large' | 'original';
  stretch?: boolean;
  midtone?: number;
  shadow?: number;
  maxStars?: number;
  /**
   * Must match the flag the `<img>` requested. The server keys colour and
   * greyscale renditions separately, so polling without it would report on
   * the wrong artifact.
   */
  color?: boolean;
  /** The copy the `<img>` requested, if any; keyed separately like colour. */
  copy?: string;
}

export interface CalibrationMasterPreviewDescriptor {
  kind: 'calibration_master';
  source: CalibrationMasterSource;
  masterId: string;
  size: 'screen' | 'original';
  midtone?: number;
  shadow?: number;
}

export interface CalibrationFramePreviewDescriptor {
  kind: 'calibration_frame';
  frameUuid: string;
  view: CalibrationFrameView;
  size: CalibrationFrameSize;
  stretch: CalibrationFrameStretch;
}

/** The ratio picture of two flat sessions, later ÷ earlier. */
export interface FlatRatioPreviewDescriptor {
  kind: 'flat_ratio';
  earlier: string;
  later: string;
  stretch: CalibrationFrameStretch;
}

/** A PSF Studio picture rendered on the server: one revision of a document,
 *  or a draft an edit on the web made, at one place of its tree. */
export interface StudioRenderPreviewDescriptor {
  kind: 'studio_render';
  documentId: string;
  /** The revision rendered. Left out for a draft. */
  revision?: number;
  /** The draft rendered, by its hash. */
  draft?: string;
  /** The place rendered, as the server's tree gives it: JSON text. The
   *  final picture when left out. */
  place?: string;
  size: StudioRenderSize;
}

export type PreviewDescriptor =
  | ImagePreviewDescriptor
  | CalibrationMasterPreviewDescriptor
  | CalibrationFramePreviewDescriptor
  | FlatRatioPreviewDescriptor
  | StudioRenderPreviewDescriptor;

/** Where one picture's render stands in the answer to the batch status
 *  request (`POST …/studio-documents/render/generation-status`). */
export interface StudioRenderBatchStatus extends GenerationProgress {
  state: GenerationState;
  error?: string;
  /** The HTTP status the picture's own status route answers with, when the
   *  server refuses this picture's request: 404 or 409. */
  refused?: number;
  /** What the request names that the server does not have: a draft it no
   *  longer keeps, which the page posts again, or the document. */
  missing?: 'draft' | 'document';
}

/** One thing wrong with one light's calibration. */
export interface LightCalibrationFinding {
  code: CalibrationHealthCode;
  level: CalibrationHealthLevel;
  /** In plain words, with its numbers. */
  reason: string;
  /** The kinds of calibration frame it is about. */
  kinds?: CalibrationKind[];
}

/** Frames of one night, with the coldest and warmest sensor reading. */
export interface CalibrationNightFrames {
  night: string;
  frames: number;
  temp_min_c?: number;
  temp_max_c?: number;
}

/** A named frame and why it is called out. */
export interface CalibrationNamedFrame {
  file: string;
  night: string;
  reason: string;
}

/** For one kind, what the library gives a light and what it passes over. */
export interface CalibrationKindExplanation {
  kind: CalibrationKind;
  /** The frames the master would take, in sum. */
  master: {
    frames: number;
    temp_min_c?: number;
    temp_max_c?: number;
    first_night?: string;
    last_night?: string;
    nights: number;
  };
  /** The nights whose frames the master takes, newest first. */
  used: CalibrationNightFrames[];
  /** Frames that match, but another set was taken instead. */
  matching_unused: CalibrationNightFrames[];
  /** Frames that do not match, by night and reason. */
  refused: { night: string; frames: number; reason: string }[];
  /** Matching frames graded poor or kept out by hand. */
  kept_out: CalibrationNamedFrame[];
  /** Frames the master takes though they are graded suspect. */
  suspect: CalibrationNamedFrame[];
  other_filters: number;
  other_cameras: number;
  /** Flats only: how its flats were chosen around a measured change, in a sentence. */
  chosen_by?: string;
  /** Flats only: absent when the nearest flats were taken and no change was involved. */
  basis?: FlatBasis;
  /** Flats only: the master mixes nights measured alike. Fractions, not percent. */
  alike?: { nights: number; dust: number; broad: number };
  /** Flats only: the response family they come from, when measured grouping
   *  chose one at another angle than the light's, or by its own pixels. */
  family?: FlatFamilyNote;
  /** Flats only: a person's choices for this light, in force or orphaned. */
  choices?: FlatChoiceNote[];
  /** Flats only, with measured grouping: what a person can choose. */
  choice_options?: FlatChoiceOptions;
}

/** A person's choice for one light's flats. */
export interface FlatChoiceNote {
  choice: 'before' | 'after' | 'group';
  /** The change it is about, as recorded; absent for a group. */
  change_key?: string;
  /** What it was about, in words. */
  label: string;
  chosen_at: number;
  /** Why it does not apply now: its change or flats are gone. It stays until reset. */
  orphaned?: string;
}

/** What a person can choose for one light's flats. */
export interface FlatChoiceOptions {
  /** Changes it can be put on a side of: its window holds the light, its
   *  flats were chosen around it, or a person chose a side. */
  changes: FlatChangeOption[];
  /** Groups its flats can come from, the one it takes now first. */
  groups: FlatGroupOption[];
}

export interface FlatChangeOption {
  key: string;
  start: number;
  end: number;
  what: string;
  camera_side: boolean;
  filters: string[];
  /** Where its time, session or pixels put the light. */
  side: 'before' | 'after' | null;
  by: 'time' | 'session' | 'pixels' | 'undetermined' | 'person';
  /** The side a person chose. */
  chosen: 'before' | 'after' | null;
  /** The light was shot inside the change's window. */
  inside: boolean;
}

export interface FlatGroupOption {
  /** Its first session's response key: what a choice names. */
  response_key: string;
  family: string;
  first_night: string;
  last_night: string;
  sessions: number;
  /** The light's flats come from it now. */
  current: boolean;
  /** A person chose it. */
  chosen: boolean;
}

/** The response family a light's flats come from, and how it was chosen. */
export interface FlatFamilyNote {
  key: string;
  /** Filter, as the flats name it, and measured angle range: "OIII at
   *  72.6° & 82.2°". */
  label: string;
  /** `angle`: the only family near it, at its recorded angle; `pixels`:
   *  its own lights follow these flats; `nearest`: the family at its
   *  recorded angle, its lights not read or unable to tell; `disputed`:
   *  its lights pointed to another family and nothing confirmed it. */
  by: 'angle' | 'pixels' | 'nearest' | 'disputed' | 'person';
  /** `pixels` and `disputed`: how many lights, of which targets, said so. */
  lights?: number;
  targets?: string[];
  /** `pixels`: whether they moved it off its recorded angle, and what
   *  confirmed the move ("its OIII lights", "the rotator's epochs"). */
  moved?: boolean;
  corroborated?: string | null;
  /** `nearest`: its lights were read and could not tell. */
  undecided?: boolean;
  /** `disputed`: the family its lights pointed to. */
  pointed?: string;
  /** Whether the family has flats at the light's recorded angle. */
  at_recorded: boolean;
  light_angle: number;
  /** How far the rotator's epochs turn the light's angle into the flats'. */
  shift: number;
  /** The families within the angle prior, nearest first. */
  candidates: string[];
  /** When its master's flats lie at another angle inside a span the
   *  family's flats measure alike across: the span and its evidence. */
  alike_range?: FlatAlikeRangeNote;
}

/** A span of angles a flat family's own flats measure alike across. */
export interface FlatAlikeRangeNote {
  /** The angle of the flats the light's master is built from. */
  flats_angle: number;
  low: number;
  high: number;
  /** The angles at its two ends: "101.5–102.2° and 104.2–104.4°". */
  label: string;
  pairs: number;
  nights: number;
  /** Its pairs were all measured in other groups of the family, across
   *  camera-side dust changes only. */
  carried: boolean;
}

/** A measured change near a light, as its account names it. Fractions. */
export interface FlatEventNote {
  key: string;
  start: number;
  end: number;
  dust: number;
  broad: number;
  camera_side: boolean;
  filters: string[];
  what: string;
  /** A split a person made where the flats measure alike. */
  by_hand?: boolean;
}

/** Which side of a change a light was put on, and by what. */
export type FlatPlacement =
  | { by: 'time'; side: 'before' | 'after' }
  | { by: 'session'; side: 'before' | 'after'; start: number; end: number }
  | { by: 'pixels'; side: 'before' | 'after'; targets: string[]; filters: string[]; lights: number }
  | { by: 'undetermined'; session: [number, number] | null; pixels: string | null }
  | { by: 'person'; side: 'before' | 'after' };

/** How a light's flats were chosen around a measured change. */
export type FlatBasis =
  | { basis: 'same_side'; event: FlatEventNote; placement: FlatPlacement; left_out: number }
  | {
      basis: 'other_angle';
      event: FlatEventNote;
      placement: FlatPlacement;
      rotation: number | null;
      angle_term: { pairs: number; dust: number; broad: number };
      /** The rotation tolerance the stacker holds this light to, wide enough for those flats. */
      rotation_tolerance_deg: number | null;
    }
  | {
      basis: 'corrected';
      event: FlatEventNote;
      placement: FlatPlacement;
      correction: {
        event: string;
        before_response: string;
        after_response: string;
        light_side: 'before' | 'after';
        key: string;
      };
    }
  | { basis: 'no_same_side'; event: FlatEventNote; placement: FlatPlacement }
  | { basis: 'undetermined'; event: FlatEventNote; placement: FlatPlacement }
  | {
      basis: 'group';
      group: { family: string; first_night: string; last_night: string; sessions: number };
    };

/** Why one light got the calibration it did, and what is wrong with it. */
export interface ImageCalibrationExplanation {
  light: {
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
  kinds: CalibrationKindExplanation[];
  /** Poor first. */
  findings: LightCalibrationFinding[];
  /** What a check would have found had a setting not turned it off. */
  waived?: LightCalibrationFinding[];
  /** The rules the light was matched and checked with. */
  rules?: LightCalibrationRules;
}

/** One setting that differs from its default for a light, and who set it. */
export interface CalibrationRuleNote {
  key: string;
  label: string;
  value: CalibrationRuleValue;
  /** The value in words. */
  text: string;
  source: 'default' | 'global' | 'rig';
}

export interface LightCalibrationRules {
  /** The light's rig, by the key its own settings are kept under. */
  rig_uuid: string;
  rig_name: string;
  rig_has_settings: boolean;
  notes: CalibrationRuleNote[];
}

export const GradingStatus = {
  Pending: 0,
  Accepted: 1,
  Rejected: 2,
} as const;

export type GradingStatus = typeof GradingStatus[keyof typeof GradingStatus];

export interface SequenceAnalysisRequest extends PenaltyScaleParams {
  target_id: number;
  filter_name?: string;
  session_gap_minutes?: number;
  weight_star_count?: number;
  weight_hfr?: number;
  weight_eccentricity?: number;
  weight_snr?: number;
  weight_background?: number;
  weight_spatial?: number;
  weight_pointing?: number;
}

export interface ProjectSequenceAnalysisRequest extends PenaltyScaleParams {
  project_id: number;
  filter_name?: string;
}

export interface DatabaseSequenceAnalysisRequest extends PenaltyScaleParams {
  all_projects: true;
  filter_name?: string;
}

export interface SequenceAnalysisResponse {
  sequences: ScoredSequence[];
  /** Scores across all stack candidates for each target/filter. Each score is
   * compared only with frames that have matching capture settings. */
  target_filter_rollups?: TargetFilterRollup[];
}

export interface TargetFilterScore {
  image_id: number;
  quality_score: number;
  normalized_metrics: ImageQualityResult['normalized_metrics'];
  details: string | null;
}

export interface TargetFilterRollup {
  target_id: number;
  target_name: string;
  filter_name: string;
  session_start?: number;
  session_end?: number;
  image_count: number;
  unavailable_image_count: number;
  images: TargetFilterScore[];
  summary: SequenceSummary;
}

export interface ScoredSequence {
  target_id: number;
  target_name: string;
  filter_name: string;
  session_start?: number;
  session_end?: number;
  image_count: number;
  reference_values: ReferenceValues;
  images: ImageQualityResult[];
  summary: SequenceSummary;
}

export interface QualityRegionOverlay {
  grid_cols: number;
  grid_rows: number;
  image_width: number;
  image_height: number;
  low_star_cells: boolean[];
  extinction_cells: boolean[];
  star_loss_cells: boolean[];
  background_rise_cells: boolean[];
  background_fall_cells: boolean[];
  glow_cells: boolean[];
}

export interface StarMeasure {
  star_count: number | null;
  hfr: number | null;
}

/** A frame's star count and HFR from each source that measured them, and
 *  which source each check used. */
export interface FrameStars {
  capture?: StarMeasure;
  scan?: StarMeasure;
  /** The source the Min stars limit read; absent when neither counted. */
  star_count_source?: StarSource;
  /** The source the Max HFR limit read; absent when neither measured. */
  hfr_source?: StarSource;
  /** The source the target's frames are compared on, for each value. */
  compared_on: { star_count: StarSource; hfr: StarSource };
}

export interface ImageQualityResult {
  image_id: number;
  quality_score: number;
  temporal_anomaly_score: number;
  category: string | null;
  flags?: string[];
  normalized_metrics: {
    star_count: number | null;
    hfr: number | null;
    eccentricity: number | null;
    snr: number | null;
    background: number | null;
    /** Spatial star coverage (1 = whole frame, 0 = half+ of grid cells dead).
     * Only populated when spatial metrics were computed from FITS files;
     * DB-metadata-only analysis leaves it null. Optional for older servers. */
    spatial_coverage?: number | null;
    /** Photometric transparency mapped to 0..1 (1 = nominal matched-star
     * flux, 0 = <=60% of the sequence reference). Populated after a spatial
     * scan; null otherwise. Optional for older servers. */
    transparency?: number | null;
    /** Pixel-derived pointing score. Missing until a quality scan runs. */
    pointing?: number | null;
  };
  /** Both sources' star count and HFR. Absent from older servers. */
  stars?: FrameStars;
  pointing?: {
    pixel_solved: boolean;
    solve_failed: boolean;
    image_quality_evidence: boolean;
    expected_target: boolean;
    flags: string[];
    east_offset_arcsec?: number;
    north_offset_arcsec?: number;
    separation_arcsec?: number;
    field_fraction_offset?: number;
    reference_offset_arcsec?: number;
    /** Residual from the segment's own robust center, as a field fraction. */
    reference_field_fraction?: number;
    drift_rate_arcsec_per_hour?: number;
    /** Direction of celestial north from image up, degrees, positive toward image right. */
    field_rotation_deg?: number;
    field_mirrored?: boolean;
    /** This frame's rotation against its framing segment, modulo a half turn, in (-90, 90]. */
    rotation_skew_deg?: number;
    /** The rotation Target Scheduler planned for the target, as recorded. */
    planned_rotation_deg?: number;
    /** Solved minus planned rotation, modulo a half turn, so a meridian
     *  flip matches the plan. */
    planned_rotation_offset_deg?: number;
    /** The solved rotation sits more than 5° from the planned rotation, so
     *  the frame is flagged `rotation_skew`. */
    rotation_off_plan?: boolean;
    /** Set when the field turned away from the target's framing while the
     *  rotator reported no such turn: degrees from the reported angle. */
    rotator_skew_deg?: number;
    matched_stars?: number;
    rms_arcsec?: number;
    error?: string;
  };
  satellite?: {
    predicted_tracks: number;
    potentially_bright_count: number;
    high_risk_count: number;
    maximum_bright_trail_risk: number;
    pixel_alignment_attempted: boolean;
    pixel_aligned_count: number;
    pixel_aligned_high_risk_count: number;
    reject_recommended: boolean;
    association: 'predicted_not_pixel_detected' | 'predicted_pixel_checked' | 'predicted_with_pixel_alignment';
  };
  regrade_reason?: string;
  /** Measured grid cells that support a localized quality finding. Global
   * findings do not offer an overlay. */
  spatial_overlay?: QualityRegionOverlay;
  details: string | null;
}

export interface SpatialScanProgress {
  running: boolean;
  stage: string;
  target_id: number | null;
  filter_name: string | null;
  total: number;
  processed: number;
  skipped_cached: number;
  spatial_processed: number;
  astrometry_processed: number;
  solved: number;
  solve_failed: number;
  operational_errors: number;
  errors: number;
  current_file: string | null;
  started_at: number | null;
  finished_at: number | null;
  last_error: string | null;
  /** Started by background work (a database-wide analysis or new frames),
   *  not by a person. It steps aside while interactive work runs. */
  automatic?: boolean;
  /** What an automatic scan waits for while it steps aside, such as
   *  `a stack build`; null while it runs. */
  waiting_for?: string | null;
}

export interface SpatialScanStatus {
  /** POST: whether this request started a scan. GET: whether one is running. */
  started: boolean;
  progress: SpatialScanProgress;
  /** Images with cached spatial metrics in this database. */
  cached_count: number;
  /** Work left in a requested target/filter scope. GET only. */
  scope?: QualityScanScopeStatus;
}

export interface QualityScanScopeStatus {
  target_id: number;
  filter_name: string | null;
  total_frames: number;
  pending_frames: number;
  new_frames: number;
  outdated_frames: number;
  needs_analysis: boolean;
}

export interface SpatialScanStatusRequest {
  target_id?: number;
  filter_name?: string;
}

export interface SpatialScanRequest {
  target_id: number;
  filter_name?: string;
  force?: boolean;
  force_spatial?: boolean;
  force_astrometry?: boolean;
  force_satellites?: boolean;
  /** Write measured star count/HFR into imported images' metadata
   *  (missing keys only; default true). */
  fill_metadata?: boolean;
}

export interface QualityBackfillProgress {
  running: boolean;
  force: boolean;
  total_targets: number;
  processed_targets: number;
  current_target_id: number | null;
  started_at: number | null;
  finished_at: number | null;
}

export interface QualityBackfillStatus {
  started: boolean;
  progress: QualityBackfillProgress;
  /** Frames arriving by sync, upload or auto-import are analyzed too. */
  analyze_new_frames?: boolean;
  /** A person paused the analysis: it resumes at Resume or the next start. */
  paused?: boolean;
}

export interface QualityBackfillRequest {
  force?: boolean;
  /** Write measured star count/HFR into imported images' metadata
   *  (missing keys only; default true). */
  fill_metadata?: boolean;
}

export interface SequenceSummary {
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
  /** Frames whose solved field rotation departs from their framing segment. */
  rotation_skew_count?: number;
  satellite_risk_count: number;
}

export interface ReferenceValues {
  best_star_count?: number;
  best_hfr?: number;
  best_eccentricity?: number;
  best_snr?: number;
  best_background?: number;
}

export interface ImageQualityResponse {
  image_id: number;
  quality?: ImageQualityResult;
  sequence_target_id?: number;
  sequence_filter_name?: string;
  sequence_image_count?: number;
  reference_values?: ReferenceValues;
}
