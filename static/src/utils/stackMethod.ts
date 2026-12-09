import type { StackMethod, StackMethodSettings } from '../api/types';
import { isPreset, sameJson } from './choices';

export const STACK_METHOD_QUERY_KEY = ['stack-method'] as const;

/**
 * Whether two methods build the same stack. The rotation margin only
 * matters when Seiza chooses the reference, as on the server. A method
 * without a drizzle and one with `drizzle: null` are the same.
 */
export function sameMethod(left: StackMethod, right: StackMethod): boolean {
  const margins =
    left.reference !== 'auto' && right.reference !== 'auto'
      ? { reference_rotation_margin_degrees: 0 }
      : {};
  return sameJson({ ...left, ...margins }, { ...right, ...margins });
}

/** A short name for a method: a preset's, or "Custom". */
export function methodName(method: StackMethod, settings: StackMethodSettings | undefined): string {
  if (!settings) return '';
  return settings.choices.presets.find((preset) => isPreset(method, preset))?.label ?? 'Custom';
}
