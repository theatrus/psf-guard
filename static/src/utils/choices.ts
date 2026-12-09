import type { ChoiceGroup, ChoicePreset, ChoiceSetting } from '../api/types';

/**
 * Settings described once, in Rust (`crates/psf-stacking/src/choices.rs`),
 * and drawn here and in PSF Studio from the same list. These helpers do what
 * the Rust ones of the same names do: a setting is a dotted path into the
 * value's JSON and the JSON it takes, and `null` clears it.
 */

type Json = unknown;

function isObject(value: Json): value is Record<string, Json> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** What `path` holds in `value`; `undefined` when it is absent or null. */
export function getPath(value: Json, path: string): Json {
  let at: Json = value;
  for (const key of path.split('.')) {
    if (!isObject(at)) return undefined;
    at = at[key];
  }
  return at === null ? undefined : at;
}

/** `value` with `path` set, making the objects on the way. */
export function setPath<T>(value: T, path: string, next: Json): T {
  const keys = path.split('.');
  const copy = (isObject(value) ? { ...value } : {}) as Record<string, Json>;
  const [key, ...rest] = keys;
  if (rest.length === 0) {
    if (next === null || next === undefined) delete copy[key];
    else copy[key] = next;
  } else {
    copy[key] = setPath(copy[key], rest.join('.'), next);
  }
  return copy as T;
}

/** Whether two JSON values are equal, with absent and null alike. */
export function sameJson(left: Json, right: Json): boolean {
  if (left === undefined || left === null) return right === undefined || right === null;
  if (isObject(left) && isObject(right)) {
    const keys = new Set([...Object.keys(left), ...Object.keys(right)]);
    return [...keys].every((key) => sameJson(left[key], right[key]));
  }
  return left === right;
}

/** Whether every one of `sets` holds in `value`. */
export function holds(value: Json, sets: ChoiceSetting[]): boolean {
  return sets.every((setting) => sameJson(getPath(value, setting.path), setting.value));
}

/** `value` with `sets` applied. */
export function applySettings<T>(value: T, sets: ChoiceSetting[]): T {
  return sets.reduce((next, setting) => setPath(next, setting.path, setting.value), value);
}

/** `current` with `preset` chosen: its value, with the paths it keeps. */
export function applyPreset<T>(current: T, preset: ChoicePreset): T {
  return preset.keeps.reduce(
    (next, path) => setPath(next, path, getPath(current, path) ?? null),
    preset.value as unknown as T
  );
}

/** Whether `current` is `preset`. */
export function isPreset(current: Json, preset: ChoicePreset): boolean {
  return sameJson(applyPreset(current, preset), current);
}

/** Whether `group` matters for `value`. */
export function applies(group: ChoiceGroup, value: Json): boolean {
  const condition = group.applies_when;
  if (!condition) return true;
  const held = getPath(value, condition.path);
  return condition.equals === undefined ? held !== undefined : sameJson(held, condition.equals);
}
