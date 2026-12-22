import type { PreferenceSource, SchedulingOverrides, SchedulingValues } from '../../api/types';

export type LimitKey = keyof SchedulingValues;

/** One Target Scheduler scheduling limit, as the plan shows and edits it. */
export interface LimitSpec {
  key: LimitKey;
  group: 'Altitude and horizon' | 'Timing and transit' | 'Exposure sequence';
  label: string;
  kind: 'number' | 'flag' | 'choice';
  /** The values a choice offers, with their labels. */
  choices?: ReadonlyArray<{ value: number; label: string }>;
  unit?: string;
  min?: number;
  max?: number;
  step?: number;
  /** What 0 means, when it means "off" rather than a value. */
  zero?: string;
  hint: string;
}

/** In the order Target Scheduler's own project editor lists them. */
/** Target Scheduler's flats handling values: off, a cadence in days, target
 *  completion and Immediate Flats, as its project editor lists them. */
export const FLATS_HANDLING_CHOICES: ReadonlyArray<{ value: number; label: string }> = [
  { value: 0, label: 'Off' },
  ...[1, 2, 3, 5, 7, 10, 14].map(days => ({ value: days, label: `Within ${days} day${days === 1 ? '' : 's'}` })),
  { value: 100, label: 'Target completion' },
  { value: 200, label: 'Immediate flats only' },
];

export const LIMITS: LimitSpec[] = [
  { group: 'Altitude and horizon', key: 'minimum_altitude_degrees', label: 'Minimum altitude', kind: 'number', unit: '°', min: 0, max: 90, step: 0.1, hint: 'Lowest altitude to image at.' },
  { group: 'Altitude and horizon', key: 'maximum_altitude_degrees', label: 'Maximum altitude', kind: 'number', unit: '°', min: 0, max: 90, step: 0.1, zero: 'none', hint: 'Highest altitude to image at; 0 for no limit.' },
  { group: 'Altitude and horizon', key: 'use_custom_horizon', label: 'Custom horizon', kind: 'flag', hint: "Follow the N.I.N.A. profile's custom horizon instead of a flat minimum altitude." },
  { group: 'Altitude and horizon', key: 'horizon_offset_degrees', label: 'Horizon offset', kind: 'number', unit: '°', min: -90, max: 90, step: 0.1, hint: 'Degrees added to the custom horizon.' },
  { group: 'Timing and transit', key: 'meridian_window_minutes', label: 'Meridian window', kind: 'number', unit: 'min', min: 0, max: 719, step: 1, zero: 'off', hint: 'Image only this many minutes either side of the meridian; 0 turns it off.' },
  { group: 'Timing and transit', key: 'meridian_avoidance_before_minutes', label: 'Avoid before transit', kind: 'number', unit: 'min', min: 0, max: 360, step: 1, zero: 'off', hint: 'Director pauses this plan before transit. Leave blank to inherit; 0 disables this side. N.I.N.A. meridian flips still apply.' },
  { group: 'Timing and transit', key: 'meridian_avoidance_after_minutes', label: 'Avoid after transit', kind: 'number', unit: 'min', min: 0, max: 360, step: 1, zero: 'off', hint: 'Director pauses this plan after transit. Leave blank to inherit; 0 allows imaging again at transit when before-transit avoidance is set.' },
  { group: 'Timing and transit', key: 'minimum_time_minutes', label: 'Minimum time', kind: 'number', unit: 'min', min: 0, max: 1440, step: 1, hint: 'Shortest stretch worth starting the project for.' },
  { group: 'Exposure sequence', key: 'dither_every', label: 'Dither every', kind: 'number', unit: 'frames', min: 0, max: 10000, step: 1, zero: 'per template', hint: "Exposures between dithers; 0 follows each exposure template's setting." },
  { group: 'Exposure sequence', key: 'filter_switch_frequency', label: 'Filter switch every', kind: 'number', unit: 'frames', min: 0, max: 10000, step: 1, zero: 'automatic', hint: 'Exposures before changing filter; 0 lets Target Scheduler decide.' },
  { group: 'Exposure sequence', key: 'smart_exposure_order', label: 'Smart exposure order', kind: 'flag', hint: 'Let Target Scheduler order exposures for the best conditions.' },
  { group: 'Exposure sequence', key: 'flats_handling', label: 'Flats handling', kind: 'choice', choices: FLATS_HANDLING_CHOICES, hint: "When Target Scheduler's flats instructions take flats for the project's lights: off, at most a number of days after a night's lights, once the target is complete, or only through the Immediate Flats instruction." },
];

/** Target Scheduler's defaults, what an unset limit falls back to. */
export const TS_DEFAULTS: SchedulingValues = {
  minimum_time_minutes: 30, minimum_altitude_degrees: 0, maximum_altitude_degrees: 0, use_custom_horizon: false,
  horizon_offset_degrees: 0, meridian_window_minutes: 0, filter_switch_frequency: 0, dither_every: 0, smart_exposure_order: false, flats_handling: 0,
};

export function describeLimit(spec: LimitSpec, value: number | boolean | null | undefined): string {
  if (value == null) return 'Director session';
  if (spec.kind === 'flag') return value ? 'on' : 'off';
  if (spec.kind === 'choice') return spec.choices?.find(choice => choice.value === value)?.label.toLowerCase() ?? String(value);
  if (value === 0 && spec.zero) return spec.zero;
  return `${value}${spec.unit === '°' ? '°' : ` ${spec.unit}`}`;
}

const SCOPE_NAMES: Record<string, string> = { global: 'every plan', site: 'site', rig: 'rig', project: 'this plan' };

/** Where a resolved value came from, in words. */
export function describeSource(source: PreferenceSource | undefined, key?: LimitKey): string {
  return source ? `from ${SCOPE_NAMES[source.scope] ?? source.scope}` : key?.startsWith('meridian_avoidance_') ? 'from Director session' : 'Target Scheduler default';
}

/** Overrides with unset limits dropped, as the server stores them. */
export function compactOverrides(overrides: SchedulingOverrides): SchedulingOverrides {
  return Object.fromEntries(Object.entries(overrides).filter(([, value]) => value !== null && value !== undefined)) as SchedulingOverrides;
}

/** Whether two sets of overrides set the same limits. */
export function sameOverrides(left: SchedulingOverrides, right: SchedulingOverrides): boolean {
  return JSON.stringify(compactOverrides(left)) === JSON.stringify(compactOverrides(right));
}

/** What a scope inherits from the scopes above it, most general first: each
 *  value and where it comes from. Unset everywhere is Target Scheduler's. */
export function inheritedLimits(layers: Array<{ overrides?: SchedulingOverrides; from: string } | null>): { values: SchedulingValues; from: Record<LimitKey, string> } {
  const values = { ...TS_DEFAULTS };
  const from = Object.fromEntries(LIMITS.map(spec => [spec.key, describeSource(undefined, spec.key)])) as Record<LimitKey, string>;
  for (const layer of layers) {
    if (!layer?.overrides) continue;
    for (const spec of LIMITS) {
      const value = layer.overrides[spec.key];
      if (value === null || value === undefined) continue;
      (values as Record<LimitKey, number | boolean>)[spec.key] = value;
      from[spec.key] = layer.from;
    }
  }
  return { values, from };
}
