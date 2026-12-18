import type { TimingOverrides, TimingValues } from '../../api/directorPreferences';

export type TimingKey = keyof TimingValues;

/** One step time a night forecast adds, as settings show and edit it. */
export interface TimingSpec {
  key: TimingKey;
  label: string;
  unit: 's' | 'min';
  max: number;
  step: number | 'any';
  /** What 0 means, when it turns the step off. */
  zero?: string;
  hint: string;
}

export const TIMINGS: TimingSpec[] = [
  { key: 'download_seconds', label: 'Download', unit: 's', max: 3600, step: 'any', hint: 'Time to download and save each exposure.' },
  { key: 'dither_seconds', label: 'Dither', unit: 's', max: 3600, step: 'any', hint: 'One dither, settling included. Forecasts add it at each exposure template\'s dither interval.' },
  { key: 'target_change_seconds', label: 'Target change', unit: 's', max: 3600, step: 'any', hint: 'Slew, centering and rotation when the rig changes target.' },
  { key: 'filter_change_seconds', label: 'Filter change', unit: 's', max: 3600, step: 'any', hint: 'One filter change, focus offset included.' },
  { key: 'autofocus_seconds', label: 'Autofocus run', unit: 's', max: 3600, step: 'any', hint: 'One autofocus run.' },
  { key: 'autofocus_every_minutes', label: 'Autofocus every', unit: 'min', max: 1440, step: 1, zero: 'off', hint: "Minutes between autofocus runs. Forecasts add a run before the night's first exposure and then at this interval. 0 leaves autofocus out." },
];

/** The times a forecast uses when no scope sets them. */
export const TIMING_DEFAULTS: TimingValues = {
  download_seconds: 15, dither_seconds: 15, target_change_seconds: 90, filter_change_seconds: 10, autofocus_seconds: 120, autofocus_every_minutes: 0,
};

export function describeTiming(spec: TimingSpec, value: number): string {
  if (value === 0 && spec.zero) return spec.zero;
  return `${value} ${spec.unit}`;
}

/** Timings with unset values dropped, as the server stores them. */
export function compactTiming(overrides: TimingOverrides): TimingOverrides {
  return Object.fromEntries(Object.entries(overrides).filter(([, value]) => value !== null && value !== undefined)) as TimingOverrides;
}

export function sameTiming(left: TimingOverrides, right: TimingOverrides): boolean {
  return JSON.stringify(compactTiming(left)) === JSON.stringify(compactTiming(right));
}

/** What a scope inherits from the scopes above it, most general first: each
 *  value and where it comes from. Unset everywhere is the default. */
export function inheritedTimings(layers: Array<{ overrides?: TimingOverrides; from: string } | null>): { values: TimingValues; from: Record<TimingKey, string> } {
  const values = { ...TIMING_DEFAULTS };
  const from = Object.fromEntries(TIMINGS.map(spec => [spec.key, 'default'])) as Record<TimingKey, string>;
  for (const layer of layers) {
    if (!layer?.overrides) continue;
    for (const spec of TIMINGS) {
      const value = layer.overrides[spec.key];
      if (value === null || value === undefined) continue;
      values[spec.key] = value;
      from[spec.key] = layer.from;
    }
  }
  return { values, from };
}
