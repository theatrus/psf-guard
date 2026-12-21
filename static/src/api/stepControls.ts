/**
 * The controls of each step of a PSF Studio picture, as PSF Studio has them.
 *
 * `../generated/stepControls.json` is written from the core crate
 * (`crates/shared/psf-studio-core/src/studio/controls.rs`) by
 * `src/web_step_defaults.rs`. A Rust test fails when the file differs from the
 * core. Do not edit the file, and do not write a control's label or range in
 * a component: read it here. To change a control, change it in the core and
 * run `PSF_GUARD_WRITE_STEP_DEFAULTS=1 cargo test -p psf-guard --lib web_step_defaults`.
 */
import generated from '../generated/stepControls.json';

/** When a control or a choice is shown. The server evaluates these and
 *  lists only the controls a step shows; the page does not. */
export interface ControlCondition {
  when: string;
  id?: string;
  any_of?: string[];
  /** For `stack_group`: the group of inputs the step works on. */
  group?: string;
  value?: number;
}

export interface ControlChoice {
  value: string;
  label: string;
  shown_when?: ControlCondition[];
}

interface ControlBase {
  /** The control's name among its step's controls. */
  id: string;
  /** The keys down to the setting in the step's settings, joined by `/`. */
  path: string;
  label: string;
  /** The heading the control is listed under. */
  heading?: string;
  shown_when?: ControlCondition[];
}

export interface SliderControl extends ControlBase {
  kind: 'slider';
  min: number;
  max: number;
  step: number;
  decimals: number;
  unit?: string;
  signed: boolean;
  by_ratio: boolean;
  /** Whether the value is shown as a percentage: 0.4 as 40%. */
  percent?: boolean;
}

export interface ChoiceControl extends ControlBase {
  kind: 'choice';
  choices: ControlChoice[];
}

export interface SwitchControl extends ControlBase {
  kind: 'switch';
}

/** Pixel math a person writes: text, which may have several lines. */
export interface ExpressionControl extends ControlBase {
  kind: 'expression';
}

export type StepControl = SliderControl | ChoiceControl | SwitchControl | ExpressionControl;

type StepEntry = { controls: StepControl[] } | { no_controls: string };

interface StepControlsFile {
  steps: Record<string, StepEntry>;
  layer: StepControl[];
  step_opacity: StepControl;
  picture: StepControl[];
  range_mask: StepControl[];
  range_brightest: number;
  picture_steps: string[];
  pixel_math_help: string;
  editor_only: string[];
}

const file = generated as unknown as StepControlsFile;

/** The controls of a step of `operation`, in the order PSF Studio lists
 *  them. Empty for an operation with none. */
export function stepControls(operation: string): StepControl[] {
  const entry = file.steps[operation];
  return entry && 'controls' in entry ? entry.controls : [];
}

/** The control `id` of a step of `operation`. */
export function stepControl(operation: string, id: string): StepControl | undefined {
  return stepControls(operation).find((control) => control.id === id);
}

/** A layer's controls: its opacity and how it blends. */
export const LAYER_CONTROLS: StepControl[] = file.layer;
/** The opacity of a layer, or of a step that has one. */
export const OPACITY_CONTROL = file.step_opacity as SliderControl;
/** The picture's controls: HDR, its headroom and its knee. */
export const PICTURE_CONTROLS: StepControl[] = file.picture;
/** The numbers of a mask by brightness: From, To and Softness. */
export const RANGE_MASK_CONTROLS: StepControl[] = file.range_mask;
/** The steps a person can add to a picture here, in PSF Studio's order. */
export const PICTURE_STEPS: string[] = file.picture_steps;
/** What a person can enter in a Pixel math expression. */
export const PIXEL_MATH_HELP: string = file.pixel_math_help;
/** What a person edits in PSF Studio, because it needs the canvas. */
export const EDITOR_ONLY: string[] = file.editor_only;

/** Every operation the file lists. */
export const STEP_OPERATIONS: string[] = Object.keys(file.steps);

/** One of a set of controls, by its id. */
export function controlOf(controls: StepControl[], id: string): StepControl | undefined {
  return controls.find((control) => control.id === id);
}

/** A slider's value as its label shows it: "0.40", "+0.25", "12 px", "40%". */
export function formatSliderValue(control: SliderControl, value: number): string {
  if (control.percent) return `${Math.round(value * 100)}%`;
  const sign = control.signed && value > 0 ? '+' : '';
  const unit = control.unit ? (control.unit === '°' || control.unit === 'σ' ? control.unit : ` ${control.unit}`) : '';
  return `${sign}${value.toFixed(control.decimals)}${unit}`;
}

/** Where a slider's thumb stands for `value`, from 0 to 1000: evenly by
 *  difference, or by ratio for a control that says so. */
export function sliderPosition(control: SliderControl, value: number): number {
  const held = Math.min(control.max, Math.max(control.min, value));
  const share = control.by_ratio && control.min > 0
    ? Math.log(held / control.min) / Math.log(control.max / control.min)
    : (held - control.min) / (control.max - control.min);
  return Math.round(share * 1000);
}

/** The value at a slider position from 0 to 1000, rounded to the control's
 *  step. */
export function sliderValueAt(control: SliderControl, position: number): number {
  const share = Math.min(1, Math.max(0, position / 1000));
  const value = control.by_ratio && control.min > 0
    ? control.min * (control.max / control.min) ** share
    : control.min + (control.max - control.min) * share;
  const rounded = control.step > 0 ? Math.round(value / control.step) * control.step : value;
  return Number(Math.min(control.max, Math.max(control.min, rounded)).toFixed(6));
}

/** A key that moves a slider, as the keys of a native range input move it. */
export type SliderKey =
  | 'ArrowLeft' | 'ArrowDown' | 'ArrowRight' | 'ArrowUp'
  | 'PageDown' | 'PageUp' | 'Home' | 'End';

const SLIDER_KEYS: Record<SliderKey, { up: boolean; positions: number }> = {
  ArrowLeft: { up: false, positions: 1 },
  ArrowDown: { up: false, positions: 1 },
  ArrowRight: { up: true, positions: 1 },
  ArrowUp: { up: true, positions: 1 },
  // A tenth of the track.
  PageDown: { up: false, positions: 100 },
  PageUp: { up: true, positions: 100 },
  // The ends of the range.
  Home: { up: false, positions: 1000 },
  End: { up: true, positions: 1000 },
};

/** Whether `key` moves a slider. */
export function isSliderKey(key: string): key is SliderKey {
  return key in SLIDER_KEYS;
}

/**
 * The value a slider that goes by ratio takes when `key` is pressed at
 * `value`. An arrow moves to the next value the control's step allows, so a
 * press always changes the value until the end of the range. One position
 * of the track is often less than one step, and a move by position alone
 * would round back to the value it started from.
 */
export function sliderValueAfterKey(control: SliderControl, value: number, key: SliderKey): number {
  if (key === 'Home') return control.min;
  if (key === 'End') return control.max;
  const { up, positions } = SLIDER_KEYS[key];
  const from = sliderPosition(control, value);
  const beyond = (candidate: number) => (up ? candidate > value : candidate < value);
  const jump = sliderValueAt(control, from + (up ? positions : -positions));
  if (positions > 1 && beyond(jump)) return jump;
  for (let position = from + (up ? 1 : -1); position >= 0 && position <= 1000; position += up ? 1 : -1) {
    const candidate = sliderValueAt(control, position);
    if (beyond(candidate)) return candidate;
  }
  const end = up ? control.max : control.min;
  return beyond(end) ? end : value;
}
