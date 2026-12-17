// Types for stack previews, color previews and the stacking queue.

import type { StackCalibrationMaster, StackStretchRequest, RcAstroProcessing, StackDeconvolutionConfig, StackColorCalibration } from './common';
import type { StackColorFit, StackColorRole, StackColorSourceReference, StackRcAstroResult } from '../../generated/api/stackPreviews';

export interface StackCalibrationMasters {
  masters: StackCalibrationMaster[];
  notes: string[];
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

export interface StackViewProcessingRequest extends StackStretchRequest {
  deconvolution?: StackDeconvolutionConfig | null;
  rc_astro?: RcAstroProcessing | null;
  /** One-shot-color stacks only; the server calibrates when this is absent. */
  color_calibration?: StackColorCalibration | null;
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

export interface StackStretchStatistics {
  min: number;
  max: number;
  median: number;
  mad: number;
  count: number;
}

export type StackColorCombination = 'emission' | 'broadband_structure';

export type StackColorInputSources = Partial<Record<StackColorRole, StackColorSourceReference>>;

/** How a continuum was matched to an emission line's stack: Seiza's plan. */
export interface StackContinuumPsfMatching { targetFwhm: number; measuredFwhm: number[]; kernelSigma: number[] }

export interface StackContinuumPlan {
  coefficients: number[];
  referenceFluxRatios: number[];
  origin: string;
  psfMatching?: StackContinuumPsfMatching | null;
}

/** The stars a continuum match measured, and how well the match held. */
export type StackContinuumDiagnostics = { candidateStars: number; eligibleStars: number; sampledStars: number; usedStars: number; validationStars: number; validationFractionalRms: number | null; samplingStabilityRms: number | null; rejected: Record<string, number>; psfMatching?: StackContinuumPsfMatching | null; pixelValidation?: { clippedStars?: number; clippedProfiles?: number; clippedMaxAbsoluteFraction?: number | null; stars: number; p90AbsoluteFraction: number; medianCoreFraction: number; medianHaloFraction: number; limit: number; accepted: boolean } | null };

/** How each narrowband channel was balanced before the palette mixed them. */
export interface StackNarrowbandBalance {
  channels: {
    channel: string; status: string; reason: string | null; samples: number;
    median: number | null; background: number | null; positiveDeviation: number | null; midtone: number | null;
  }[];
}
export type StackColorCalibrationSkipReason =
  | 'no_plate_solve'
  | 'no_mosaic_solve'
  | 'no_gaia_catalog'
  | 'too_few_stars'
  | 'failed';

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

/** Cached linear SXT outputs referenced by the final composition. */
export type StackLinearStarSeparation = StackRcAstroResult & {
  cache_id: string;
  processing: RcAstroProcessing;
  fits_url: string;
  stars_fits_url?: string | null;
};

/** What a channel card had applied when a color build that follows the
 *  cards was prepared. */
export interface StackFollowedChannelProcessing {
  deconvolution?: StackDeconvolutionConfig;
  rc_astro?: RcAstroProcessing;
}
