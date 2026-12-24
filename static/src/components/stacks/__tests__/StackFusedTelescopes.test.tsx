import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import type { FusedTelescope } from '../../../api/types';
import StackFusedTelescopes from '../StackFusedTelescopes';

const telescope = (label: string, more: Partial<FusedTelescope> = {}): FusedTelescope => ({
  label, image_ids: [1, 2, 3], accepted_frames: 0, rejected_frames: 0, total_exposure_seconds: 0, ...more,
});

describe('StackFusedTelescopes', () => {
  it('shows what each telescope adds, and links to its own stack', () => {
    render(<StackFusedTelescopes fusion={{
      telescopes: [
        telescope('Small', {
          accepted_frames: 20, total_exposure_seconds: 6000, share: 0.62, star_width_arcsec: 2.84,
          missing: 0.001, fits_url: '/small.fits',
        }),
        telescope('Large', {
          accepted_frames: 8, total_exposure_seconds: 2400, share: 0.38, star_width_arcsec: 2.1,
          missing: 0.25, fits_url: '/large.fits',
        }),
      ],
      summary: '', notes: ['Large is off to one side.'],
    }} />);
    expect(screen.getByText("Fused from 2 telescopes' stacks")).toBeInTheDocument();
    expect(screen.getByText('62% of the stack · 20 frames · 1h 40m · stars 2.8″ wide')).toBeInTheDocument();
    expect(screen.getByText(
      '38% of the stack · 8 frames · 40m · stars 2.1″ wide · covers 75% of the picture'
    )).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Download the linear FITS of the Large stack' }))
      .toHaveAttribute('href', '/large.fits');
    expect(screen.getByText('Large is off to one side.')).toBeVisible();
  });

  it('lists the lights of each telescope before they are stacked', () => {
    render(<StackFusedTelescopes fusion={{
      telescopes: [telescope('Small'), telescope('Large')], stacking: 0, summary: '', notes: [],
    }} />);
    expect(screen.getByText("Fusing 2 telescopes' stacks")).toBeInTheDocument();
    expect(screen.getAllByText('3 lights')).toHaveLength(2);
    expect(screen.queryByRole('link')).not.toBeInTheDocument();
  });
});
