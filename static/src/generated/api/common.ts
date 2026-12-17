// Generated from the server's Rust types by src/server/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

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
