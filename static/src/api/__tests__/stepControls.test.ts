import { describe, expect, it } from 'vitest';
import {
  EDITOR_ONLY,
  LAYER_CONTROLS,
  OPACITY_CONTROL,
  PICTURE_CONTROLS,
  PICTURE_STEPS,
  RANGE_MASK_CONTROLS,
  STEP_OPERATIONS,
  formatSliderValue,
  sliderValueAfterKey,
  sliderPosition,
  sliderValueAt,
  stepControl,
  stepControls,
} from '../stepControls';
import type { SliderControl } from '../stepControls';

describe('stepControls', () => {
  it('has controls with a label and a range for every step a person can add', () => {
    expect(PICTURE_STEPS.length).toBeGreaterThan(5);
    for (const operation of PICTURE_STEPS) {
      const controls = stepControls(operation);
      expect(controls.length, operation).toBeGreaterThan(0);
      for (const control of controls) {
        expect(control.label, `${operation} ${control.id}`).not.toBe('');
        if (control.kind === 'slider') expect(control.min).toBeLessThan(control.max);
        if (control.kind === 'choice') expect(control.choices.length).toBeGreaterThan(1);
      }
    }
    // An operation with no controls here has none, and is still listed.
    expect(STEP_OPERATIONS).toContain('Other settings');
    expect(stepControls('Other settings')).toEqual([]);
    // A stack's own step has one: what happens to its empty edges.
    expect(stepControls('Channel stack').map((control) => control.id)).toEqual(['empty_edges']);
    expect(stepControls('No such step')).toEqual([]);
  });

  it('reads a stretch setting by its kind, and the picture and layer controls', () => {
    const factor = stepControl('Stretch', 'ghs/stretch_factor') as SliderControl;
    expect(factor.path).toBe('model/stretch_factor');
    expect(factor.label).toBe('Stretch factor');
    expect(stepControl('Stretch', 'layered-hdr/knee')?.path).toBe('model/knee');
    expect(stepControl('Output stretch', 'color_strategy')?.kind).toBe('choice');
    expect(LAYER_CONTROLS.map((control) => control.label)).toEqual(['Opacity', 'Blend']);
    expect(PICTURE_CONTROLS.map((control) => control.label)).toEqual(['HDR', 'Headroom', 'Knee']);
    expect(RANGE_MASK_CONTROLS.map((control) => control.label)).toEqual(['From', 'To', 'Softness']);
    expect(EDITOR_ONLY).toContain('healing');
  });

  it('words a value as PSF Studio does', () => {
    expect(formatSliderValue(OPACITY_CONTROL, 0.4)).toBe('40%');
    const exposure = stepControl('Tone and color', 'exposure') as SliderControl;
    expect(formatSliderValue(exposure, 0.5)).toBe('+0.50');
    expect(formatSliderValue(exposure, -0.5)).toBe('-0.50');
    const size = stepControl('Stretch', 'core_compression/scale') as SliderControl;
    expect(formatSliderValue(size, 12)).toBe('12 px');
    const hue = stepControl('Color grading', 'shadows_hue') as SliderControl;
    expect(formatSliderValue(hue, 120)).toBe('120.0°');
    expect(formatSliderValue(hue, 27.4)).toBe('27.4°');
  });

  it('moves a slider by ratio where the control says so', () => {
    const size = stepControl('Stretch', 'core_compression/scale') as SliderControl;
    expect(size.by_ratio).toBe(true);
    expect(sliderPosition(size, size.min)).toBe(0);
    expect(sliderPosition(size, size.max)).toBe(1000);
    // Half way along is the geometric middle: 16 of 1 to 256.
    expect(sliderValueAt(size, 500)).toBe(16);
    expect(sliderValueAt(size, 5000)).toBe(size.max);
    const exposure = stepControl('Tone and color', 'exposure') as SliderControl;
    expect(sliderValueAt(exposure, 500)).toBe(0);
    expect(sliderPosition(exposure, exposure.max)).toBe(1000);
  });

  it('changes every slider that goes by ratio on each arrow key, to the end of its range', () => {
    const sliders: [string, SliderControl][] = [];
    const take = (where: string, control: { kind: string }) => {
      const slider = control as SliderControl;
      if (slider.kind === 'slider' && slider.by_ratio && slider.min > 0) sliders.push([where, slider]);
    };
    for (const operation of STEP_OPERATIONS) {
      for (const control of stepControls(operation)) take(`${operation} ${control.id}`, control);
    }
    for (const control of [...LAYER_CONTROLS, OPACITY_CONTROL, ...PICTURE_CONTROLS, ...RANGE_MASK_CONTROLS]) {
      take(control.id, control);
    }
    expect(sliders.map(([where]) => where)).toEqual(expect.arrayContaining([
      'Stretch core_compression/scale',
      'Stretch core_compression/threshold',
      'Background extraction config/model/scale',
    ]));
    for (const [where, control] of sliders) {
      // Every value the control's step allows is one a key can reach.
      const steps = Math.round((control.max - control.min) / control.step) + 2;
      for (const [key, end] of [['ArrowRight', control.max], ['ArrowLeft', control.min]] as const) {
        let value = key === 'ArrowRight' ? control.min : control.max;
        let presses = 0;
        while (value !== end) {
          const next = sliderValueAfterKey(control, value, key);
          expect(key === 'ArrowRight' ? next > value : next < value, `${where} ${key} at ${value}`).toBe(true);
          expect(next).toBeGreaterThanOrEqual(control.min);
          expect(next).toBeLessThanOrEqual(control.max);
          value = next;
          presses += 1;
          expect(presses, `${where} ${key}`).toBeLessThanOrEqual(steps);
        }
        expect(sliderValueAfterKey(control, end, key), `${where} ${key} at the end`).toBe(end);
      }
      // A value the server holds between two steps moves off it as well.
      const between = control.min + control.step * 1.5;
      expect(sliderValueAfterKey(control, between, 'ArrowUp')).toBeGreaterThan(between);
      expect(sliderValueAfterKey(control, between, 'ArrowDown')).toBeLessThan(between);
      expect(sliderValueAfterKey(control, between, 'Home')).toBe(control.min);
      expect(sliderValueAfterKey(control, between, 'End')).toBe(control.max);
      const middle = sliderValueAt(control, 500);
      expect(sliderValueAfterKey(control, middle, 'PageUp')).toBeGreaterThan(sliderValueAfterKey(control, middle, 'ArrowUp'));
      expect(sliderValueAfterKey(control, middle, 'PageDown')).toBeLessThan(sliderValueAfterKey(control, middle, 'ArrowDown'));
    }
  });

  it('shows why a move by one position of the track is not enough', () => {
    // The fault the keys had: one position on from here is the same value.
    const size = stepControl('Stretch', 'core_compression/scale') as SliderControl;
    const at = sliderPosition(size, 8);
    expect(sliderValueAt(size, at + 1)).toBe(8);
    expect(sliderValueAfterKey(size, 8, 'ArrowRight')).toBe(9);
  });
});
