// Types for astrometry catalogs, sky maps, comets and installable tools.

import type { ProcessingCategory, SeizaNoiseModel } from './common';

/** One RC-Astro schema parameter's type, default, and range. */
export type ExternalParameterKind =
  | { type: 'float'; default: number; min: number; max: number }
  | { type: 'bool'; default: boolean }
  | { type: 'int'; default: number; min: number; max: number };

export interface ExternalToolParameter {
  name: string;
  /** The CLI flag; null marks a GUI-only parameter that cannot be set. */
  flag: string | null;
  label: string;
  description: string;
  kind: ExternalParameterKind;
}

/** One RC-Astro tool's live contract, read from `rc-astro <tool> --json`. */
export interface ExternalToolSchema {
  schema_version: number;
  cli_version: string;
  key: string;
  name: string;
  ml_version: number | null;
  licensed: boolean;
  license_message: string | null;
  parameters: ExternalToolParameter[];
}

/** One tool that can fill a category, and whether it can run. */
export interface ProcessingProvider {
  category: ProcessingCategory;
  /** The step's key: `graxpert`, `bxt`, `sharpen-model`, `nxt`,
   *  `noise-model`, `sxt`. */
  provider: string;
  name: string;
  /** `excluded`: only machines that Settings › Workers keeps processing
   *  steps off have it, such as this server under Workers only. */
  state: 'ready' | 'not_licensed' | 'not_installed' | 'excluded';
  /** Why it cannot run, with what to do about it. */
  reason?: string;
  remedy?: 'install_rc_astro' | 'license' | 'download_noise_model' | 'download_sharpen_model'
    | 'install_graxpert' | 'change_placement' | 'run_in_psf_studio';
  /** The version the next run uses, for display. */
  version?: string;
  /** Present when some machine has the provider. */
  schema?: ExternalToolSchema;
  this_server: boolean;
  /** The connected workers that have it, by name. */
  workers: string[];
}

/** `GET /api/tools/rc-astro`: every processing provider and its state. */
export interface RcAstroCapabilities {
  /** Whether rc-astro is on this server or a connected worker. */
  available: boolean;
  /** The rc-astro path on the server; sent to people who manage it. */
  executable?: string;
  /** The schema of each provider some machine has. */
  tools: ExternalToolSchema[];
  /** Whether this server has rc-astro. */
  this_server?: boolean;
  /** The connected workers that have rc-astro, by name. */
  workers?: string[];
  /** For each tool, the connected workers that take it. A tool no worker
   *  takes runs on this server. */
  tool_workers?: Record<string, string[]>;
  error?: string;
  /** Absent from a server older than the provider list. */
  providers?: ProcessingProvider[];
  /** Absent from a server older than the noise model. */
  seiza?: SeizaNoiseModel;
}

/** The capabilities every view reads: `providers` is always filled, from
 *  `tools` when the server sent none. */
export interface ProcessingCapabilities extends RcAstroCapabilities {
  providers: ProcessingProvider[];
}

/** What can be installed to calibrate a picture against Gaia DR4. */
export type GaiaDr4Offer =
  /** These files of the picture's sky cell are not installed. */
  | { state: 'download'; cell: number; bytes: number; files: string[] }
  | { state: 'installed'; cell: number }
  /** Seiza has not published the cell. */
  | { state: 'not_published'; cell: number }
  /** The picture crosses the edges of these cells. */
  | { state: 'crosses_cells'; cells: number[] };

export type AstrometryResourceStatus =
  | 'not_configured'
  | 'missing'
  | 'available'
  | 'invalid';

export interface AstrometryResourceCapability {
  name: string;
  status: AstrometryResourceStatus;
  path?: string;
  format?: string;
  size_bytes?: number;
  modified_unix_seconds?: number;
  error?: string;
}

export interface AstrometryCapabilities {
  seiza_version: string;
  seiza_fits_version: string;
  data_dir?: string;
  resources: {
    objects: AstrometryResourceCapability;
    stars: AstrometryResourceCapability;
    star_identifiers: AstrometryResourceCapability;
    blind_index: AstrometryResourceCapability;
    transients: AstrometryResourceCapability;
    minor_bodies: AstrometryResourceCapability;
    gaia_photometry?: AstrometryResourceCapability;
    gaia_spectra?: AstrometryResourceCapability;
  };
  features: {
    object_association: boolean;
    object_name_search: boolean;
    stellar_name_search: boolean;
    hinted_solve: boolean;
    blind_solve: boolean;
    transient_annotations: boolean;
    minor_body_annotations: boolean;
    color_calibration?: boolean;
  };
}

export interface AstrometryValidationReport {
  all_configured_valid: boolean;
  resources: Array<{
    name: string;
    status: AstrometryResourceStatus;
    path?: string;
    validated: boolean;
    error?: string;
  }>;
}

export type CatalogInstallPreset =
  | 'solver_lite'
  | 'solver_gaia'
  | 'blind_deep'
  | 'blind_deep_gaia20'
  | 'gaia_photometry'
  | 'gaia_spectra'
  /** The Gaia DR4 sky cell a picture lies in; started from a preview card. */
  | 'gaia_dr4'
  /** A whole set of Gaia DR4 catalogs: stars to magnitude 13, or to 17. */
  | 'gaia_dr4_smaller'
  | 'gaia_dr4_bigger'
  /** The Gaia DR4 star catalog to magnitude 20, with its blind index. */
  | 'gaia_dr4_deepest';

export interface CatalogInstallProgress {
  running: boolean;
  phase: 'idle' | 'manifest' | 'downloading' | 'installing' | 'complete' | 'error';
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
}

export interface CatalogInstallStatus {
  started: boolean;
  progress: CatalogInstallProgress;
}

/** One product's line of RC-Astro's license table. */
export interface RcAstroLicenseProduct {
  product: string;
  name: string;
  /** RC-Astro's status token; the vocabulary is open, so show `message`. */
  status: string;
  /** RC-Astro's own text for this product, shown as given. */
  message: string;
  command?: string;
  days_left?: number;
  ml_version?: number;
  used?: number;
  limit?: number;
  email?: string;
}

/** What one online `rc-astro license --json` gave: a report, an error, or
 *  both, since a refusal sends its report first. */
export interface RcAstroLicenseCheck {
  /** The rc-astro that ran. */
  executable: string;
  cli_version?: string;
  report?: {
    /** `user@computer`: the account rc-astro ran under. */
    computer: string;
    /** Absent when the computer is registered to no RC-Astro account. */
    account_email?: string;
    activation_url?: string;
    products: RcAstroLicenseProduct[];
    /** A step RC-Astro needs a person to take at a terminal. */
    attention?: { reason: string; message: string; command?: string };
  };
  /** What RC-Astro itself reported as an error, in its words. */
  error?: string;
  /** Why PSF Guard got no answer from rc-astro, in PSF Guard's words. */
  failure?: string;
}

/** A license check a person started: a tracked job the page polls. */
export interface RcAstroLicenseCheckStatus {
  key: string;
  /** "this server", or a worker's name. */
  computer: string;
  running: boolean;
  started_at: number;
  check?: RcAstroLicenseCheck;
  /** Why there is no check to show, such as a worker that did not answer. */
  problem?: string;
}

/** One comet a search found, with where it is now. */
export interface CometMatch {
  name: string;
  ra_degrees?: number;
  dec_degrees?: number;
  magnitude?: number;
}
