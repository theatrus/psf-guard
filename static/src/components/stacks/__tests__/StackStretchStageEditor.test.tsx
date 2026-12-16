import { useState } from 'react';
import { describe, expect, it } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import type { StackStretchRequest } from '../../../api/types';
import StackStretchStageEditor from '../StackStretchStageEditor';
import { defaultStretchRequest, newStretchRequest, stretchModelLabels } from '../stackStretchModels';

function Editor({
  seen, channels = 3, start = defaultStretchRequest('auto-mtf'),
}: { seen: StackStretchRequest[]; channels?: 1 | 3; start?: StackStretchRequest }) {
  const [request, setRequest] = useState(start);
  return (
    <StackStretchStageEditor
      label="Stack"
      channels={channels}
      request={request}
      onChange={(next) => { seen.push(next); setRequest(next); }}
    />
  );
}

describe('StackStretchStageEditor', () => {
  it('starts each stretch a person chooses from the values PSF Studio starts it with', () => {
    const seen: StackStretchRequest[] = [];
    render(<Editor seen={seen} />);
    const choose = (value: string) => {
      fireEvent.change(screen.getByLabelText('Stack stretch model'), { target: { value } });
      return seen.at(-1)!.model;
    };
    expect(choose('asinh')).toEqual({ type: 'asinh', black: 0, white: 1, strength: 50 });
    expect(screen.getByLabelText('Stack Strength')).toHaveValue(50);
    expect(choose('percentile-asinh')).toEqual({
      type: 'percentile-asinh', black_percentile: 0.001, white_percentile: 0.999, strength: 50,
    });
    expect(choose('mtf')).toEqual({ type: 'mtf', shadows: 0, midtone: 0.25, highlights: 1 });
    expect(choose('ghs')).toMatchObject({
      type: 'ghs', stretch_factor: 1, local_intensity: 4, symmetry_point: 0.2,
    });
  });

  it('offers the median anchor stretch with its defaults and settings', () => {
    const seen: StackStretchRequest[] = [];
    render(<Editor seen={seen} />);
    fireEvent.change(screen.getByLabelText('Stack stretch model'), { target: { value: 'median-anchor' } });
    expect(seen.at(-1)!.model).toEqual({
      type: 'median-anchor',
      target_median: 0.25,
      black_point_sigma: 2.7,
      curves_boost: 0,
      hdr_amount: 0,
      hdr_knee: 0.75,
      normalize: false,
    });
    expect(screen.getByLabelText('Stack Black point σ')).toHaveValue(2.7);
    // The knee shows only once highlights are compressed.
    expect(screen.queryByLabelText('Stack Knee')).not.toBeInTheDocument();
    fireEvent.change(screen.getByLabelText('Stack Highlight compression'), { target: { value: '0.4' } });
    expect(screen.getByLabelText('Stack Knee')).toHaveValue(0.75);
    // Without black clipping the black point is the image minimum.
    fireEvent.click(screen.getByLabelText('Stack Clip black'));
    expect(seen.at(-1)!.model).toMatchObject({ type: 'median-anchor', black_point_sigma: null, hdr_amount: 0.4 });
    expect(screen.queryByLabelText('Stack Black point σ')).not.toBeInTheDocument();
    fireEvent.click(screen.getByLabelText('Stack Clip black'));
    expect(seen.at(-1)!.model).toMatchObject({ black_point_sigma: 2.7 });
    fireEvent.click(screen.getByLabelText('Stack Normalize'));
    expect(seen.at(-1)!.model).toMatchObject({ normalize: true });
    // The color strategy is unchanged by the model's settings.
    expect(seen.at(-1)!.color_strategy).toBe('linked');
  });

  it('offers the layered stretch and drops the color strategy it cannot use', () => {
    const seen: StackStretchRequest[] = [];
    render(<Editor seen={seen} />);
    fireEvent.change(screen.getByLabelText('Stack stretch color strategy'), { target: { value: 'unlinked' } });
    fireEvent.change(screen.getByLabelText('Stack stretch model'), { target: { value: 'layered' } });
    expect(seen.at(-1)).toEqual({
      model: {
        type: 'layered',
        target_background: 0.15,
        aggressiveness: 0.5,
        dynamic_range_compression: 0,
        scale_separation: 256,
        contrast_recovery: 0,
        saturation_amount: 0,
        saturation_boost: 0.5,
        lightness_mask: true,
        // Seiza writes its sky floor out; 0 keeps every level.
        sky_floor: 0,
        faint_light: 0.5,
      },
      color_strategy: 'linked',
    });
    expect(screen.queryByLabelText('Stack stretch color strategy')).not.toBeInTheDocument();
    // The scale only matters once contrast recovery is on.
    expect(screen.queryByLabelText('Stack Scale (px)')).not.toBeInTheDocument();
    fireEvent.change(screen.getByLabelText('Stack Contrast recovery'), { target: { value: '0.6' } });
    expect(screen.getByLabelText('Stack Scale (px)')).toHaveValue(256);
    // Saturation's own settings appear once saturation is lifted.
    expect(screen.queryByLabelText('Stack Saturation boost')).not.toBeInTheDocument();
    fireEvent.change(screen.getByLabelText('Stack Saturation'), { target: { value: '0.3' } });
    fireEvent.click(screen.getByLabelText('Stack Lightness mask'));
    expect(seen.at(-1)!.model).toMatchObject({
      type: 'layered', contrast_recovery: 0.6, saturation_amount: 0.3, lightness_mask: false,
    });
  });

  it('offers Layered, HDR under the name PSF Studio gives it, with its settings and help', () => {
    const seen: StackStretchRequest[] = [];
    render(<Editor seen={seen} />);
    expect(stretchModelLabels['layered-hdr']).toBe('Layered, HDR');
    expect(screen.getByRole('option', { name: 'Layered, HDR' })).toHaveValue('layered-hdr');
    fireEvent.change(screen.getByLabelText('Stack stretch color strategy'), { target: { value: 'unlinked' } });
    fireEvent.change(screen.getByLabelText('Stack stretch model'), { target: { value: 'layered-hdr' } });
    // Seiza's starting values, with every setting written out.
    expect(seen.at(-1)).toEqual({
      model: {
        type: 'layered-hdr',
        target_background: 0.15,
        aggressiveness: 0.5,
        dynamic_range_compression: 0,
        scale_separation: 256,
        contrast_recovery: 0,
        saturation_amount: 0,
        saturation_boost: 0.5,
        lightness_mask: true,
        sky_floor: 0,
        faint_light: 0.5,
        headroom: 2,
        knee: 0.75,
        core_compression: 0.7,
        core_threshold: 100,
        core_scale: 12,
      },
      color_strategy: 'linked',
    });
    expect(screen.queryByLabelText('Stack stretch color strategy')).not.toBeInTheDocument();
    // PSF Studio's labels, in its order.
    const shown: [string, number][] = [
      ['Background', 0.15], ['Black point', 0.5], ['Faint light', 0.5], ['Contrast', 0], ['Knee', 0.75],
      ['Core compression', 0.7], ['Core from, σ', 100], ['Core size, px', 12], ['Sky floor', 0],
    ];
    for (const [label, value] of shown) {
      expect(screen.getByLabelText(`Stack ${label}`)).toHaveValue(value);
    }
    const fields = screen.getAllByRole('spinbutton').map((field) => field.getAttribute('aria-label'));
    expect(fields).toEqual(shown.map(([label]) => `Stack ${label}`));
    // The plain layered stretch's star-core setting is not this stretch's.
    expect(screen.queryByLabelText('Stack Dynamic range compression')).not.toBeInTheDocument();
    const help = screen.getByText(/lowers the broad brightness of a bright core/);
    for (const [label] of shown) expect(help).toHaveTextContent(label);
    expect(help).toHaveTextContent('rolls off to white here');
    fireEvent.change(screen.getByLabelText('Stack Core compression'), { target: { value: '0.4' } });
    fireEvent.change(screen.getByLabelText('Stack Core from, σ'), { target: { value: '60' } });
    expect(seen.at(-1)!.model).toMatchObject({
      type: 'layered-hdr', core_compression: 0.4, core_threshold: 60, knee: 0.75,
    });
  });

  it('starts a new stretch as Layered, HDR and shows a stored stretch as it was stored', () => {
    expect(newStretchRequest()).toEqual(defaultStretchRequest('layered-hdr'));
    const seen: StackStretchRequest[] = [];
    const { unmount } = render(<Editor seen={seen} start={newStretchRequest()} />);
    expect(screen.getByLabelText('Stack stretch model')).toHaveValue('layered-hdr');
    expect(screen.getByLabelText('Stack Core compression')).toHaveValue(0.7);
    unmount();
    // A stored model keeps its kind and values; nothing is sent until a
    // person changes a setting.
    const stored: StackStretchRequest = {
      model: { type: 'auto-mtf', target_median: 0.31, shadows_clip: -2.1 },
      color_strategy: 'unlinked',
    };
    render(<Editor seen={seen} start={stored} />);
    expect(screen.getByLabelText('Stack stretch model')).toHaveValue('auto-mtf');
    expect(screen.getByLabelText('Stack Target median')).toHaveValue(0.31);
    expect(screen.getByLabelText('Stack stretch color strategy')).toHaveValue('unlinked');
    expect(seen).toEqual([]);
  });

  it('leaves saturation out of a mono layered stretch', () => {
    const seen: StackStretchRequest[] = [];
    render(<Editor seen={seen} channels={1} />);
    fireEvent.change(screen.getByLabelText('Stack stretch model'), { target: { value: 'layered' } });
    expect(screen.getByLabelText('Stack Dynamic range compression')).toHaveValue(0);
    expect(screen.queryByLabelText('Stack Saturation')).not.toBeInTheDocument();
  });
});
