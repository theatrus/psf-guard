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
    expect(STEP_OPERATIONS).toContain('Channel stack');
    expect(stepControls('Channel stack')).toEqual([]);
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
    expect(formatSliderValue(hue, 120)).toBe('120°');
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
});
