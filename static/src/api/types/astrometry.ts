// RC-Astro's tool schema. It is Seiza's type, so it stays written by hand;
// the generated processing types in `src/generated/api/tools.ts` import it.

import type { ProcessingCapabilities } from '../../generated/api/tools';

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

/** `GET /api/tools/rc-astro` gives the same answer as `GET /api/tools/processing`. */
export type RcAstroCapabilities = ProcessingCapabilities;
