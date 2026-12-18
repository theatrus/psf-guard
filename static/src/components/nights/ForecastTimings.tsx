import type { ResolvedTiming } from '../../api/directorPreferences';
import { describeTiming, TIMINGS, type TimingKey } from '../director/timingModel';

const SCOPE_NAMES: Record<string, string> = { global: 'every rig', site: 'site', rig: 'rig' };

/** The step times a rig's forecast used, each with the scope that set it
 *  when one did. */
export default function ForecastTimings({ timing }: { timing: ResolvedTiming }) {
  const { values, sources } = timing;
  const where = (key: TimingKey) => {
    const scope = sources[key]?.scope;
    return scope ? ` (${SCOPE_NAMES[scope] ?? scope})` : '';
  };
  const spec = (key: TimingKey) => TIMINGS.find(item => item.key === key)!;
  const autofocus = values.autofocus_every_minutes > 0
    ? `autofocus ${describeTiming(spec('autofocus_seconds'), values.autofocus_seconds)}${where('autofocus_seconds')} every ${describeTiming(spec('autofocus_every_minutes'), values.autofocus_every_minutes)}${where('autofocus_every_minutes')}`
    : `no autofocus${where('autofocus_every_minutes')}`;
  const parts = [
    `download ${describeTiming(spec('download_seconds'), values.download_seconds)}${where('download_seconds')}`,
    `dither ${describeTiming(spec('dither_seconds'), values.dither_seconds)}${where('dither_seconds')}`,
    `target change ${describeTiming(spec('target_change_seconds'), values.target_change_seconds)}${where('target_change_seconds')}`,
    `filter change ${describeTiming(spec('filter_change_seconds'), values.filter_change_seconds)}${where('filter_change_seconds')}`,
    autofocus,
  ];
  return <p className="director-muted" role="note" aria-label="Forecast timings">
    Forecast times: {parts.join(' · ')}. Change them in Rig setup, under Limits and delivery.
  </p>;
}
