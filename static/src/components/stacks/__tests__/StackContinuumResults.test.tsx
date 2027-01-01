import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { http, HttpResponse } from 'msw';
import { expect, it, vi } from 'vitest';
import { server } from '../../../test/msw-server';
import type { ContinuumPlan, StackColorJob, StackContinuumResult } from '../../../api/types';
import StackContinuumResults from '../StackContinuumResults';
type LineFields = Pick<StackContinuumResult, 'role' | 'references' | 'status' | 'detail' | 'clipping_maps'>;

const source = (name: string) => ({ name, revision: `${name}-1`, transfer: 'linear' as const });
const manualPlan: ContinuumPlan = {
  schemaVersion: 1,
  sources: { width: 100, height: 100, narrowband: source('ha'), references: [source('red')] },
  coefficients: [0.2], referenceFluxRatios: [1], origin: 'manual', diagnostics: null,
};

function mount(fields: LineFields & Partial<StackContinuumResult>) {
  const line: StackContinuumResult = {
    plan: null, diagnostics: null, residual_fits_url: null, residual_preview_url: null,
    background_offset: null, cache_id: null, report_url: null, ...fields,
  };
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  render(<QueryClientProvider client={client}><StackContinuumResults dbId="test" job={{ job_id: 'fit', continuum: [line] } as StackColorJob} /></QueryClientProvider>);
}
it('loads stellar diagnostics on demand and preserves signed artifact links', async () => {
  const fetched = vi.fn();
  server.use(http.get('/api/db/test/stack-previews/color/fit/continuum/ha/report', () => {
    fetched(); return HttpResponse.json({ status: 'fitted', plan: { diagnostics: { stars: [
      { flux: 100, used: true, validation: false, fractionalResidual: 0.02 },
      { flux: 500, used: false, validation: true, fractionalResidual: -0.03 },
    ] } } });
  }));
  mount({ role: 'ha', references: ['red'], status: 'manual', detail: 'Explicit weights', clipping_maps: false,
    plan: manualPlan, report_url: '/report', residual_fits_url: '/signed.fits',
    flux_fits_url: '/flux.fits', flux_unit: 'erg/s/cm²', flux_report_url: '/flux-report' });
  expect(fetched).not.toHaveBeenCalled();
  await userEvent.click(screen.getByText(/Hα · Manual/));
  expect(screen.getByRole('link', { name: 'Download signed Hα residual FITS' })).toHaveAttribute('href', '/signed.fits');
  const flux = screen.getByRole('link', { name: 'Download calibrated Hα line flux FITS (erg/s/cm²)' });
  expect(flux).toHaveAttribute('href', '/flux.fits');
  expect(flux).toHaveAttribute('download');
  expect(screen.getByRole('link', { name: 'Response and uncertainty report' })).toHaveAttribute('href', '/flux-report');
  await userEvent.click(screen.getByRole('button', { name: 'Inspect stellar residuals' }));
  const chart = await screen.findByRole('img', { name: /fractional stellar residual versus log flux/ });
  expect(chart.querySelectorAll('circle')).toHaveLength(2);
  expect(fetched).toHaveBeenCalledOnce();
  expect(within(chart).getByText(/Held out · flux/)).toBeInTheDocument();
});
it('shows Off without suggesting unavailable fit evidence', async () => {
  mount({ role: 'ha', references: ['red'], status: 'disabled', detail: 'Continuum subtraction off', clipping_maps: false });
  await userEvent.click(screen.getByText(/Hα · Off/));
  expect(screen.queryByText('Review saturation evidence in the report')).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Inspect stellar residuals' })).not.toBeInTheDocument();
});

it('explains a clipped-core rejection even when held-out profiles are clean', async () => {
  mount({ role: 'ha', references: ['red'], status: 'skipped', detail: 'Clipped core residuals', clipping_maps: true,
    diagnostics: { candidateStars: 30, measuredStars: 30, eligibleStars: 20, sampledStars: 20, usedStars: 15, validationStars: 5,
      validationFractionalRms: 0.01, samplingStabilityRms: null, rejected: {}, referenceFluxRatios: [1], fractionalRms: 0.01,
      conditionNumber: null, spatialResiduals: [], brightnessResidualDifference: null, stars: [],
      pixelValidation: { expectedStars: 5, stars: 5, accepted: false, p90AbsoluteFraction: 0.02, maximumAbsoluteFraction: 0.8,
        medianCoreFraction: 0, medianHaloFraction: 0, limit: 0.15, clippedStars: 2, clippedProfiles: 2,
        clippedMaxAbsoluteFraction: 0.8, target: 'with_stars' } } });
  await userEvent.click(screen.getByText(/Hα · Skipped/));
  expect(screen.getByText(/Clipped stellar cores: 2 \/ 2 profiles checked · maximum absolute residual 80.0%/)).toBeInTheDocument();
});

it('lists the weights and the galaxy when the subtraction followed color', async () => {
  mount({ role: 'ha', references: ['red', 'green', 'blue'], status: 'applied', detail: 'Follows the galaxy\u2019s colors',
    clipping_maps: true, report_url: '/report', residual_fits_url: '/signed.fits',
    by_color: { colors: 'galaxy', star_weights: [0.0712, -0.0213], stars_used: 128, starlight_left: 0.021,
      galaxy_slopes: [0.4, 0.52, 0.61], galaxy_covered: 0.124 } });
  await userEvent.click(screen.getByText(/Hα · Applied/));
  expect(screen.getByText('Star weights: R 0.0712, G -0.0213 · 128 stars · 2.1% of their light left')).toBeInTheDocument();
  expect(screen.getByText(/0.40 in the reddest third, 0.52 in the middle, 0.61 in the bluest · 12.4% of the picture/)).toBeInTheDocument();
  expect(screen.getByRole('link', { name: 'Full report' })).toHaveAttribute('href', '/report');
  // The report has no residuals of a one-scale fit to plot.
  expect(screen.queryByRole('button', { name: 'Inspect stellar residuals' })).not.toBeInTheDocument();
});
