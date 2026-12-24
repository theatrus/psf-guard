import { describe, expect, it } from 'vitest';
import { masterBuildLabel, stackGroupPercent, stackPhaseLabel } from '../stackProgress';

const group = { state: 'running' as const, eligible_frames: 10, processed_frames: 4 };

describe('stack progress', () => {
  it('counts the final pass reads, so the bar keeps moving after the frames', () => {
    // Calibration settled, then 4 frames: 14 of 50 units (10 + 10 live + 30 final).
    expect(stackGroupPercent(group, undefined)).toBeCloseTo(28, 5);
    expect(stackGroupPercent(group, { final_pass: 'draft' } as never)).toBeCloseTo(70, 5);
    const final = { ...group, processed_frames: 10, final_pass: { pass: 2, passes: 3, frame: 3, frames: 8 } };
    // (10 + 10 + 11) of (10 + 10 + 24)
    expect(stackGroupPercent(final, undefined)).toBeCloseTo(70.45, 1);
    expect(stackGroupPercent({ ...final, state: 'ready' as const }, undefined)).toBe(100);
  });

  it('grows through the calibration share while masters build', () => {
    const dark = { kind: 'dark' as const, stage: 'integrate' as const, done: 4, total: 20, fraction: 0.6, build: 1 };
    const building = { ...group, processed_frames: 0, phase: 'calibration', calibration_progress: dark };
    // The first build at 0.6 fills 0.3 of the share: 3 of 50 units.
    expect(stackGroupPercent(building, undefined)).toBeCloseTo(6, 5);
    expect(masterBuildLabel(dark)).toBe('master dark · integrating frame 5/20');
    expect(masterBuildLabel({ kind: 'flat', filter: 'Ha', stage: 'combine', done: 2, total: 8, fraction: 0.8, build: 1 }))
      .toBe('master flat Ha · combining tile 3/8');
    // A later build starts from where the earlier ones left the share.
    const next = { ...building, calibration_progress: { ...dark, build: 2, stage: 'read' as const, done: 0, fraction: 0 } };
    expect(stackGroupPercent(next, undefined)).toBeGreaterThan(stackGroupPercent(building, undefined));
    // Once stacking starts the share is settled.
    expect(stackGroupPercent({ ...building, phase: 'stacking' }, undefined)).toBeCloseTo(20, 5);
  });
});

describe('a channel stacked by telescope', () => {
  const telescope = (label: string, lights: number) => ({
    label,
    image_ids: Array.from({ length: lights }, (_, at) => at + 1),
    accepted_frames: 0,
    rejected_frames: 0,
    total_exposure_seconds: 0,
  });
  const fused = (stacking: number | undefined, processed: number) => ({
    state: 'running' as const,
    phase: 'registering',
    eligible_frames: 20,
    processed_frames: processed,
    final_pass: null,
    calibration_progress: null,
    fusion: { telescopes: [telescope('Small', 10), telescope('Large', 10)], stacking, summary: '', notes: [] },
  });

  it('adds the telescopes up, and never moves back', () => {
    const steps = [fused(0, 0), fused(0, 10), fused(1, 10), fused(1, 20), fused(undefined, 20)]
      .map((group) => stackGroupPercent(group, null));
    expect(steps).toEqual([...steps].sort((left, right) => left - right));
    // Half of the lights are the first telescope's.
    expect(steps[2]).toBeCloseTo(50 + 10);
    expect(steps[4]).toBe(100);
  });

  it('shows the telescope being stacked, and what the fusion does', () => {
    expect(stackPhaseLabel(fused(1, 12), 'Registering frames')).toBe('Large: Registering frames');
    expect(stackPhaseLabel({ ...fused(undefined, 20), phase: 'Fusing: Solving Small' }, 'Registering frames'))
      .toBe('Fusing: Solving Small');
  });
});
