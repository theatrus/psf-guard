import type { DirectorMoonlight, DirectorMoonlightTonight, DirectorRigFeasibility } from '../../api/types';

export interface MoonlightStep { t: number; penalty: number }

/** A filter's penalties while the rig can image the target: dark, inside
 *  the limits and outside the meridian pause. */
export function usableSteps(view: DirectorMoonlight, filter: DirectorMoonlightTonight, rig: DirectorRigFeasibility): MoonlightStep[] {
  const open = new Set(rig.curve.samples
    .filter(sample => sample.targets[0]?.allowed && !sample.targets[0].meridian_blocked)
    .map(sample => sample.t_ms));
  return filter.penalties.flatMap((penalty, index) => {
    const t = view.start_ms + index * view.step_ms;
    return penalty !== null && open.has(t) ? [{ t, penalty }] : [];
  });
}

/** `1.6×`, or `12×` once a decimal says nothing. */
export const times = (penalty: number): string => `${penalty.toFixed(penalty < 9.95 ? 1 : 0)}×`;

/** How strongly a step is drawn: faint at 1×, full from 6×. */
export function strength(penalty: number): number {
  const share = Math.min(1, Math.max(0, Math.log(penalty) / Math.log(6)));
  return 0.08 + 0.87 * share;
}

/** One filter's night in words. */
export function filterWords(filter: DirectorMoonlightTonight, steps: MoonlightStep[]): string {
  const name = filter.filter_name;
  if (!filter.response) return `${name}: not enough scanned frames to tell`;
  if (steps.length === 0) return `${name}: no prediction for tonight`;
  const values = steps.map(step => step.penalty);
  const low = times(Math.min(...values));
  const high = times(Math.max(...values));
  const range = high === times(1) ? 'no extra exposure' : low === high ? high : `${low} to ${high}`;
  return `${name}: ${range}${filter.basis?.kind === 'estimated' ? ` (estimated from ${filter.basis.from})` : ''}`;
}
