import { describe, expect, it } from 'vitest';
import type { DirectorMoonlight, DirectorMoonlightTonight, DirectorRigFeasibility } from '../../../api/types';
import { filterWords, strength, times, usableSteps } from '../moonlightModel';

const filter = (penalties: Array<number | null>, over: Partial<DirectorMoonlightTonight> = {}): DirectorMoonlightTonight => ({
  filter_name: 'Ha', exposure_seconds: 300, frames: 400, moonlit_frames: 120,
  response: { moonlight: 0.3, sky: 0.5 }, basis: { kind: 'measured' }, penalties, ...over,
});

describe('moonlight', () => {
  it('counts only the steps the rig can image the target in', () => {
    const view = { start_ms: 1000, step_ms: 100 } as DirectorMoonlight;
    const target = (allowed: boolean, meridian_blocked = false) => ({ allowed, meridian_blocked });
    const rig = { curve: { samples: [
      { t_ms: 1000, targets: [target(true)] }, { t_ms: 1100, targets: [target(false)] },
      { t_ms: 1200, targets: [target(true, true)] }, { t_ms: 1300, targets: [target(true)] },
    ] } } as unknown as DirectorRigFeasibility;
    expect(usableSteps(view, filter([1, 2, 3, 4, 5]), rig)).toEqual([{ t: 1000, penalty: 1 }, { t: 1300, penalty: 4 }]);
    expect(usableSteps(view, filter([null, 2, 3, 4]), rig)).toEqual([{ t: 1300, penalty: 4 }]);
  });

  it('puts a filter into words', () => {
    const steps = (...values: number[]) => values.map((penalty, t) => ({ t, penalty }));
    expect(filterWords(filter([]), steps(1, 1.62, 1.3))).toBe('Ha: 1.0× to 1.6×');
    expect(filterWords(filter([]), steps(1, 1.01))).toBe('Ha: no extra exposure');
    expect(filterWords(filter([], { filter_name: 'OIII', basis: { kind: 'estimated', from: 'Ha' } }), steps(2, 12.3)))
      .toBe('OIII: 2.0× to 12× (estimated from Ha)');
    expect(filterWords(filter([], { response: null, basis: null }), [])).toBe('Ha: not enough scanned frames to tell');
    expect(filterWords(filter([]), [])).toBe('Ha: no prediction for tonight');
  });

  it('draws costlier steps more strongly, up to 6×', () => {
    expect(strength(1)).toBeCloseTo(0.08);
    expect(strength(2)).toBeGreaterThan(strength(1.5));
    expect(strength(20)).toBe(strength(6));
    expect(times(9.96)).toBe('10×');
  });
});
