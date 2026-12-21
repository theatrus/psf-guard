import { describe, expect, it } from 'vitest';
import type { ChoiceList, ChoicePreset, StackMethod } from '../../api/types';
import choices from '../../__fixtures__/stack-method-choices.json';
import {
  applies,
  applyPreset,
  applySettings,
  getPath,
  holds,
  isPreset,
  opensByItself,
  sectionSummary,
  setPath,
} from '../choices';

// The same cases as crates/shared/psf-stacking/src/choices.rs, so a choice reads
// and applies alike in PSF Guard's page and in PSF Studio.
describe('choices', () => {
  it('sets and reads a path through the objects on its way', () => {
    const value = setPath({ a: 1 }, 'b.c', 2);
    expect(value).toEqual({ a: 1, b: { c: 2 } });
    expect(getPath(value, 'b.c')).toBe(2);
    expect(getPath(value, 'b.d')).toBeUndefined();
    const cleared = setPath(value, 'b', null);
    expect(cleared).toEqual({ a: 1 });
    expect(holds(cleared, [{ path: 'b', value: null }])).toBe(true);
    expect(holds(cleared, [{ path: 'b.c', value: 2 }])).toBe(false);
  });

  it('keeps the paths a preset names', () => {
    const preset = { label: 'P', help: '', value: { a: 1, b: 2 }, keeps: ['b', 'c'] } as unknown as ChoicePreset;
    expect(applyPreset({ a: 5, b: 3, c: 4 }, preset)).toEqual({ a: 1, b: 3, c: 4 });
    expect(isPreset({ a: 1, b: 9 }, preset)).toBe(true);
    expect(isPreset({ a: 2, b: 9 }, preset)).toBe(false);
  });

  it("applies the server's drizzle choices as Rust does", () => {
    const recommended = choices.presets[0].value as StackMethod;
    const drizzle = choices.groups.find((group) => group.key === 'drizzle')!;
    const dropSize = choices.groups.find((group) => group.key === 'drop_shrink')!;
    const double = (drizzle.control as { options: { label: string; sets: { path: string; value: unknown }[] }[] })
      .options.find((option) => option.label === '2×')!;
    const draft = { ...recommended, final_pass: 'draft' as const };
    const next = applySettings(draft, double.sets);
    expect(next).toEqual({ ...recommended, drizzle: { scale: 2 } });
    expect(applies(dropSize as never, draft)).toBe(false);
    expect(applies(dropSize as never, next)).toBe(true);
  });

  it('sums up and opens Method details as Rust does', () => {
    const list = choices as unknown as ChoiceList;
    const recommended = list.presets[0].value as StackMethod;
    const section = list.sections.find((candidate) => candidate.key === 'method_details')!;
    expect(sectionSummary(list, 'method_details', recommended, true)).toBe(
      'Final pass: Reintegrate · Normalization: Local background · Frame weights: By noise · ' +
        'Reference frame: Chosen by Seiza · Margin: 1° · Registration: Quadratic · Resampling: Lanczos-3'
    );
    expect(sectionSummary(list, 'method_details', recommended, false)).not.toContain('Reference frame');
    expect(opensByItself(list, section, recommended)).toBe(false);
    const custom = { ...recommended, reference_rotation_margin_degrees: 2.5 };
    expect(opensByItself(list, section, custom)).toBe(true);
    expect(sectionSummary(list, 'method_details', custom, true)).toContain('Margin: 2.5°');
  });
});
