import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import type { EmissionProcessing } from '../../../api/types';
import { continuumByColorProblem } from '../stackColorProcessing';
import StackEmissionControls from '../StackEmissionControls';

describe('continuum controls', () => {
  it('clears an optional manual B/G ratio back to measured photometry', () => {
    const onChange = vi.fn();
    render(<StackEmissionControls value={{ mode: 'manual', lines: { oiii: { amount: 0.25, coefficients: [0.1, 0.2], reference_flux_ratios: [1, 1.4] } }, saturation: {}, positive_contribution: true, broadband_amount: 0 }} combination="emission" disabled={false} onChange={onChange} />);
    fireEvent.change(screen.getByLabelText('OIII stellar B/G flux ratio'), { target: { value: '' } });
    expect(onChange.mock.lastCall?.[0].lines.oiii.reference_flux_ratios).toEqual([]);
  });
});

it('can turn matching off after switching to manual weights', () => {
  const onChange = vi.fn();
  render(<StackEmissionControls value={{ mode: 'manual', lines: { ha: { amount: 0.25, coefficients: [0.1], reference_flux_ratios: [] } }, photometry: { psfMatching: {} }, positive_contribution: true, broadband_amount: 0 }} combination="emission" disabled={false} onChange={onChange} />);
  const matching = screen.getByLabelText('Match continuum PSFs');
  expect(matching).toBeEnabled();
  fireEvent.click(matching);
  expect(onChange.mock.lastCall?.[0].photometry.psfMatching).toBeNull();
});

describe('the continuum method', () => {
  const oneScale: EmissionProcessing = {
    mode: 'automatic', lines: { ha: { amount: 0.25, coefficients: [], reference_flux_ratios: [] } },
    positive_contribution: true, broadband_amount: 0,
  };
  const color = { colors: 'galaxy' as const, strength: 1.1, core_strength: 0.9, edge: 12 };
  const show = (value: EmissionProcessing) => {
    const onChange = vi.fn();
    render(<StackEmissionControls value={value} combination="emission" disabled={false} onChange={onChange} />);
    return () => onChange.mock.lastCall?.[0] as EmissionProcessing;
  };

  it('is One scale in settings made before it', () => {
    const changed = show(oneScale);
    const method = screen.getByLabelText('Continuum method');
    expect(method).toHaveValue('one_scale');
    expect(screen.queryByLabelText('Strength %')).not.toBeInTheDocument();
    fireEvent.change(method, { target: { value: 'stars' } });
    expect(changed().color).toEqual({ colors: 'stars', strength: 1, core_strength: 1, edge: 10 });
  });

  it('keeps the numbers between Stars and Galaxy and drops them for One scale', () => {
    const changed = show({ ...oneScale, color });
    fireEvent.change(screen.getByLabelText('Core strength %'), { target: { value: '80' } });
    expect(changed().color).toEqual({ ...color, core_strength: 0.8 });
    fireEvent.change(screen.getByLabelText('Continuum method'), { target: { value: 'stars' } });
    expect(changed().color).toEqual({ ...color, colors: 'stars' });
    fireEvent.change(screen.getByLabelText('Continuum method'), { target: { value: 'one_scale' } });
    expect(changed()).not.toHaveProperty('color');
  });

  it('turns off what only One scale runs', () => {
    show({ ...oneScale, color });
    expect(screen.getByLabelText('Match continuum PSFs')).toBeDisabled();
    expect(screen.getByLabelText('Response calibration JSON')).toBeDisabled();
  });

  it('does not apply to manual weights', () => {
    show({ ...oneScale, mode: 'manual', color });
    expect(screen.queryByLabelText('Continuum method')).not.toBeInTheDocument();
    expect(screen.getByLabelText('Response calibration JSON')).toBeEnabled();
  });

  it('refuses numbers a build would refuse', () => {
    expect(continuumByColorProblem({ ...oneScale, color })).toBeNull();
    expect(continuumByColorProblem({ ...oneScale, color: { ...color, strength: 2 } })).toMatch(/50 to 150/);
    expect(continuumByColorProblem({ ...oneScale, color: { ...color, edge: Number.NaN } })).toMatch(/3 to 60/);
    expect(continuumByColorProblem({ ...oneScale, mode: 'off', color: { ...color, strength: 2 } })).toBeNull();
  });
});
