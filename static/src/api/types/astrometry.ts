// The processing tools' capabilities. RC-Astro's tool schema is Seiza's
// type, so these stay written by hand. The astrometry, catalog install,
// comet and license types are generated; see `src/generated/api/astrometry.ts`.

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
