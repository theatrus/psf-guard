// The settings types the server's Rust types cannot describe: Seiza's
// calibration rules and their fields, and the file a processing setups
// export writes. The other settings types are generated; see
// `src/generated/api/settings.ts`.

import type { CalibrationRuleValue } from './common';
import type { ProcessingSetupsDocument } from '../../generated/api/settings';

export type ExternalMasterPolicy = 'prefer' | 'fallback' | 'ignore';

/** Which darks a master starts from when several sets match a light. */
export type DarkChoice = 'complete' | 'nearest';

/** What a light check does when it finds something. */
export type CalibrationCheckMode = 'flag' | 'advisory' | 'off';

/** Settings by key. A key not listed inherits. */
export type CalibrationRuleValues = Record<string, CalibrationRuleValue>;

export type CalibrationRuleFieldKind =
  | { type: 'number'; min: number; max: number; step: number; unit: string; zero?: string }
  | { type: 'count'; min: number; max: number; unit: string }
  | { type: 'toggle' }
  | { type: 'choice'; options: { value: string; label: string }[] }
  /** `levels`: the levels the check raises on its own. */
  | { type: 'check'; levels: ('poor' | 'check')[] }
  | {
      type: 'limits';
      min: number;
      max: number;
      step: number;
      unit: string;
      /** Show the limits times a hundred. */
      percent: boolean;
      lower_is_worse: boolean;
    };

/** One tunable calibration check. */
export interface CalibrationRuleField {
  key: string;
  group: 'matching' | 'darks' | 'flat_groups' | 'checks' | 'grades';
  label: string;
  help: string;
  /** What changing it changes: which frames match, what is flagged, or how frames grade. */
  effect: 'matching' | 'flags' | 'grades';
  kind: CalibrationRuleFieldKind;
  default: CalibrationRuleValue;
}

/** How the overscan level is measured: one median per frame, row or column. */
export type OverscanLevel = 'frame' | 'row' | 'column';

/** A processing setups export file: the setups without the server's defaults. */
export type ProcessingSetupsFile = Pick<ProcessingSetupsDocument, 'schema_version' | 'setups'>;
