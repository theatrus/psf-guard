// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

/**
 * How an export arranges its files under the destination root.
 */
export type ExportLayout = "standard" | "wbpp";

/**
 * How much each admitted frame counts toward the mean.
 */
export type StackWeighting = "noise" | "equal";

/**
 * How frame backgrounds are matched to the reference.
 */
export type StackNormalization = "local_background" | "global" | "local";

/**
 * The transform registration fits from reference to frame.
 */
export type StackRegistration = "quadratic" | "affine" | "similarity";

/**
 * How registration resamples each frame onto the reference grid.
 */
export type StackInterpolation = "lanczos3" | "bilinear";

/**
 * Which frame sets the stack's grid and, under local background
 * normalization, the background every frame is matched to.
 */
export type StackReference = "auto" | "best_graded";

/**
 * What follows the live pass.
 */
export type StackFinalPass = "reintegrate" | "draft";

/**
 * A drizzle in the final pass: after rejection, each admitted frame's
 * calibrated pixels, shrunk to drops, are carried through its registration
 * onto a grid `scale` times finer than the reference, so nothing is
 * interpolated. It pays when frames are dithered by several pixels.
 */
export type StackDrizzle = {
  /**
   * Output pixels per reference pixel along each axis, 1 to
   * [`MAX_DRIZZLE_SCALE`].
   */
  scale: number;
  /**
   * Each drop's side in source pixels, above 0 and at most 1. `None`
   * uses WBPP's: [`seiza_stacking::MONOCHROME_DROP_SHRINK`] for a
   * monochrome frame, [`seiza_stacking::BAYER_DROP_SHRINK`] for a Bayer
   * frame.
   */
  drop_shrink?: number | null;
};

export type StackMethod = {
  normalization: StackNormalization;
  weighting: StackWeighting;
  registration: StackRegistration;
  interpolation: StackInterpolation;
  /**
   * Integrate a Bayer frame's photosites rather than its demosaiced
   * pixels. Pays only when frames are dithered by several pixels.
   */
  bayer_drizzle: boolean;
  reference: StackReference;
  final_pass: StackFinalPass;
  /**
   * With an automatic reference, how far inside Seiza's rotation limit a
   * frame must sit to count toward the reference's orientation group.
   */
  reference_rotation_margin_degrees: number;
  /**
   * A drizzle in the final pass; `None` publishes the integration.
   */
  drizzle?: StackDrizzle | null;
};

/**
 * A concrete scoring-policy snapshot attached to every stack artifact.
 * Unlike the request overrides, every penalty has a value and disabled
 * absolute limits are explicit, making persisted artifacts comparable.
 */
export type StackScoringSettings = {
  penalty_satellite: number;
  penalty_pointing: number;
  penalty_temporal: number;
  penalty_hfr_rise: number;
  penalty_star_loss: number;
  hfr_reject_above: number | null;
  star_count_reject_below: number | null;
  /**
   * Left out at its default, so settings recorded before it existed read
   * and compare the same.
   */
  star_source?: StarSource;
};

/**
 * Which measurement of a frame's stars and HFR scoring prefers: what the
 * capture software (N.I.N.A.) recorded, or what PSF Guard's quality scan
 * measured. The two use different detectors, so their values differ.
 */
export type StarSource = "scan" | "capture";
