// Types for calibration frames, masters, flat groups and calibration health.

import type { CalibrationGrade, CalibrationKind } from './common';
import type { CalibrationQualityProgress } from '../../generated/api/calibrations';

/** Seiza's verdict on a flat master's set of flats, as recorded. */
export interface CalibrationFlatSetVerdict {
  measured_frames?: number;
  frames?: number;
  master?: { grade: CalibrationGrade; findings: unknown[] };
  steady_features?: number;
  changing_features?: number;
  carried_features?: number;
}

export type CalibrationGradeFilter = CalibrationGrade | 'ungraded';

export type CalibrationFrameSort = 'newest' | 'oldest' | 'file' | 'grade' | 'night';

/** What the frame and session lists keep. */
export interface CalibrationListFilters {
  rig?: string;
  kind?: CalibrationKind;
  filter?: string;
  exposure?: number;
  temp_min?: number;
  temp_max?: number;
  night_from?: string;
  night_to?: string;
  grade?: CalibrationGradeFilter;
  kept_out?: boolean;
  missing?: boolean;
  /** A rotator angle in degrees, matched within 2°. */
  rotation?: number;
  session?: string;
  /** Keep only the sessions this project's lights use. */
  project?: number;
  sort?: CalibrationFrameSort;
  page?: number;
  per_page?: number;
  /** Sessions only: the page holding this session, in place of `page`. */
  locate?: string;
  /** Frames only: a flat group's flats, by the group's key or one of its
   *  sessions; night by night, in one page of up to 5,000. */
  group?: string;
}

/** A limit the frame crossed, with the numbers behind it. */
export interface CalibrationFinding {
  code: string;
  grade: 'suspect' | 'poor';
  value: number;
  limit: number;
  text: string;
}

/** What a dust shadow looks like. */
export type DustShape = 'compact' | 'irregular' | 'disk' | 'donut' | 'patch';

/** One dust feature of a flat, in sensor pixels: a compact or irregular dip,
 *  an out-of-focus disk or donut, or a patch of overlapping ones. */
export interface CalibrationFlatFeature {
  x: number;
  y: number;
  left: number;
  top: number;
  right: number;
  bottom: number;
  pixels: number;
  /** As a fraction of the light around it. */
  depth: number;
  /** Measurements made before shapes were reported have none: compact. */
  shape?: DustShape;
  /** A disk's or donut's rim; a dip's or patch's, of a disc of its area. */
  radius?: number;
  /** A donut's hole, as a fraction of `radius`. */
  hole?: number;
  /** How far in front of the sensor the dust sits, in millimetres. */
  distance_mm?: number;
  /** In how many of its session's flats it shows. */
  seen_in?: { frames: number; of: number };
}

/** Which part of the border a vignetting shadow hangs from. */
export type VignettingEdge =
  | 'top' | 'bottom' | 'left' | 'right'
  | 'top_left' | 'top_right' | 'bottom_left' | 'bottom_right';

/** A large, smooth shadow hanging from the border: not dust. */
export interface CalibrationVignetting {
  edge: VignettingEdge;
  x: number;
  y: number;
  area: number;
  depth: number;
}

/** What was measured on a frame, as the server stores it. */
export interface CalibrationMeasurement {
  type: 'flat' | 'dark';
  width: number;
  height: number;
  features?: CalibrationFlatFeature[];
  feature_count?: number;
  vignetting?: CalibrationVignetting[];
}

export interface CalibrationQualityStatus {
  progress: CalibrationQualityProgress;
}
