// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

export type AstrometryResourceStatus = "not_configured" | "missing" | "available" | "invalid";

export type AstrometryResourceCapability = {
  name: string;
  status: AstrometryResourceStatus;
  path?: string;
  format?: string;
  size_bytes?: number;
  modified_unix_seconds?: number;
  modified_subsec_nanos?: number;
  error?: string;
};

export type AstrometryResources = {
  objects: AstrometryResourceCapability;
  stars: AstrometryResourceCapability;
  star_identifiers: AstrometryResourceCapability;
  blind_index: AstrometryResourceCapability;
  transients: AstrometryResourceCapability;
  minor_bodies: AstrometryResourceCapability;
  gaia_photometry: AstrometryResourceCapability;
  /**
   * The optional Gaia XP spectra catalog a calibration through filter
   * and sensor curves predicts stars from. Absent from a server older
   * than it.
   */
  gaia_spectra?: AstrometryResourceCapability;
};

export type AstrometryFeatures = {
  object_association: boolean;
  object_name_search: boolean;
  stellar_name_search: boolean;
  hinted_solve: boolean;
  blind_solve: boolean;
  transient_annotations: boolean;
  minor_body_annotations: boolean;
  /**
   * Gaia colors are installed, so RGB and LRGB previews can be color
   * calibrated.
   */
  color_calibration: boolean;
};

export type AstrometryCapabilities = {
  seiza_version: string;
  seiza_fits_version: string;
  data_dir?: string;
  resources: AstrometryResources;
  features: AstrometryFeatures;
};

export type AstrometryResourceValidation = {
  name: string;
  status: AstrometryResourceStatus;
  path?: string;
  validated: boolean;
  error?: string;
};

export type AstrometryValidationReport = {
  all_configured_valid: boolean;
  resources: Array<AstrometryResourceValidation>;
};

/**
 * What can be installed to calibrate a picture against Gaia DR4, as the
 * preview card shows it.
 */
export type GaiaDr4Offer =
  | { "state": "download", cell: number, bytes: number, files: Array<string>, }
  | { "state": "installed", cell: number, }
  | { "state": "not_published", cell: number, }
  | { "state": "crosses_cells", cells: Array<number>, };

export type CatalogInstallPreset = "solver_lite" | "solver_gaia" | "blind_deep" | "blind_deep_gaia20" | "gaia_photometry" | "gaia_spectra" | "gaia_dr4" | "gaia_dr4_smaller" | "gaia_dr4_bigger" | "gaia_dr4_deepest";

export type CatalogInstallPhase = "idle" | "manifest" | "downloading" | "installing" | "complete" | "error";

export type CatalogInstallProgress = {
  running: boolean;
  phase: CatalogInstallPhase;
  message: string;
  preset?: CatalogInstallPreset;
  output_dir?: string;
  file_name?: string;
  files_completed: number;
  files_total: number;
  bytes_completed?: number;
  bytes_total?: number;
  written_bytes?: number;
  installed_version?: string;
  error?: string;
  started_at?: number;
  finished_at?: number;
};

export type CatalogInstallStatus = {
  started: boolean;
  progress: CatalogInstallProgress;
};

/**
 * One product's line of RC-Astro's license table.
 */
export type RcAstroLicenseProduct = {
  /**
   * The product's key, such as `nxt`.
   */
  product: string;
  name: string;
  /**
   * RC-Astro's status token. The vocabulary is open: show `message`.
   */
  status: string;
  /**
   * The text RC-Astro prints for this product, as given.
   */
  message: string;
  /**
   * The command that resolves this state, when one does.
   */
  command?: string;
  days_left?: number;
  ml_version?: number;
  used?: number;
  limit?: number;
  /**
   * The address this product is registered to, on a computer with
   * licenses under more than one.
   */
  email?: string;
};

/**
 * A step RC-Astro needs a person to take at a terminal.
 */
export type RcAstroLicenseAttention = {
  reason: string;
  message: string;
  command?: string;
};

/**
 * RC-Astro's account status report.
 */
export type RcAstroLicenseReport = {
  /**
   * The computer the report is about, as `user@computer`: the account
   * rc-astro ran under.
   */
  computer: string;
  /**
   * The RC-Astro account this computer is registered to. `None` means
   * it is registered to none.
   */
  account_email?: string;
  /**
   * Where a person gets an activation code.
   */
  activation_url?: string;
  products: Array<RcAstroLicenseProduct>;
  attention?: RcAstroLicenseAttention;
};

/**
 * What one run of `rc-astro license --json` gave: the report, an error, or
 * both, since a refusal sends its report first.
 */
export type RcAstroLicenseCheck = {
  /**
   * The rc-astro that ran.
   */
  executable: string;
  cli_version?: string;
  report?: RcAstroLicenseReport;
  /**
   * What RC-Astro itself reported as an error, in its words: a refusal,
   * or that it could not reach its server.
   */
  error?: string;
  /**
   * Why PSF Guard got no answer from rc-astro, in PSF Guard's words:
   * it could not be started, it ended without a report, it took too
   * long, or it is too old to have the check.
   */
  failure?: string;
};

/**
 * A check's state, for the page that started it. It holds the RC-Astro
 * account's address, so it goes only to accounts that may write, and
 * never into the job line.
 */
export type RcAstroLicenseCheckStatus = {
  /**
   * What the page polls with.
   */
  key: string;
  /**
   * The computer checked: "this server", or a worker's name.
   */
  computer: string;
  running: boolean;
  started_at: number;
  /**
   * The report, once the check has ended with one.
   */
  check?: RcAstroLicenseCheck;
  /**
   * Why there is no check to show: the worker did not answer, or
   * rc-astro was not found.
   */
  problem?: string;
};

/**
 * One comet a search found.
 */
export type CometMatch = {
  name: string;
  /**
   * Where the comet is at the asked time, seen from Earth's centre, in
   * ICRS degrees. Absent when its orbit cannot be propagated then.
   */
  ra_degrees?: number;
  dec_degrees?: number;
  /**
   * The brightness the catalog's magnitude model predicts then.
   */
  magnitude?: number;
};
