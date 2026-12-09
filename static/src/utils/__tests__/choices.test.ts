import { describe, expect, it } from 'vitest';
import type { ChoicePreset, StackMethod } from '../../api/types';
import choices from '../../__fixtures__/stack-method-choices.json';
import { applies, applyPreset, applySettings, getPath, holds, isPreset, setPath } from '../choices';

// The same cases as crates/psf-stacking/src/choices.rs, so a choice reads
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
});
