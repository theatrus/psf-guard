// Types for light frames: lists, previews, grades and analysis.

import type { GenerationProgress, CalibrationMasterSource, CalibrationFrameView, CalibrationFrameSize, CalibrationFrameStretch, StudioRenderSize, CalibrationRuleValue, PenaltyScaleParams } from './common';
import type { GenerationState } from '../../generated/api/common';

export type TiltCornerName = 'top-left' | 'top-right' | 'bottom-left' | 'bottom-right';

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

/** A named frame and why it is called out. */
export interface CalibrationNamedFrame {
  file: string;
  night: string;
  reason: string;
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

/** One setting that differs from its default for a light, and who set it. */
export interface CalibrationRuleNote {
  key: string;
  label: string;
  value: CalibrationRuleValue;
  /** The value in words. */
  text: string;
  source: 'default' | 'global' | 'rig';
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

