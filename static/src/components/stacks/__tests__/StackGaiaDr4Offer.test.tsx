import type { ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { HttpResponse, http } from 'msw';
import { describe, expect, it } from 'vitest';
import { server } from '../../../test/msw-server';
import StackColorCalibrationLine from '../StackColorCalibrationLine';
import type { CatalogInstallProgress, StackColorCalibrationOutcome } from '../../../api/types';
import { AccessContext, type AccessContextValue } from '../../../auth/access';

function wrapper() {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: { retry: false, gcTime: 0 },
      mutations: { retry: false },
    },
  });
  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  };
}

const calibrated: StackColorCalibrationOutcome = {
  status: 'calibrated',
  gains: [1.12, 1, 0.87],
  offsets: [0, 0, 0],
  background: [0, 0, 0],
  white_bp_rp: 0.82,
  red_fit: { intercept: 0, slope: 0, scatter: 0, stars: 29 },
  blue_fit: { intercept: 0, slope: 0, scatter: 0, stars: 29 },
  aperture_radius: 4,
  stars_offered: 40,
  stars_measured: 31,
  stars_used: 29,
  gaia_dr4_cells: [211],
};

const readOnly: AccessContextValue = {
  status: { authentication_required: true, authenticated: true, role: 'read_only', can_compute: true },
  canWrite: false,
  canCompute: true,
  logout: async () => undefined,
};

const ok = <T,>(data: T) => HttpResponse.json({ success: true, data, error: null, status: 'ready' });

const progress = (changes: Partial<CatalogInstallProgress>): CatalogInstallProgress => ({
  running: true,
  phase: 'downloading',
  message: 'Downloading Gaia DR4…',
  preset: 'gaia_dr4',
  files_completed: 0,
  files_total: 2,
  ...changes,
});

describe('Gaia DR4 on a calibration line', () => {
  it('checks the sky cell, shows the size, installs it and asks for a rebuild', async () => {
    const user = userEvent.setup();
    const requests: unknown[] = [];
    let reads = 0;
    server.use(
      http.post('/api/astrometry/catalogs/gaia-dr4/offer', async ({ request }) => {
        requests.push(await request.json());
        return ok({ state: 'download', cell: 211, bytes: 213 * 1024 * 1024, files: ['a.bin', 'b.bin'] });
      }),
      http.post('/api/astrometry/catalogs/install', async ({ request }) => {
        requests.push(await request.json());
        return ok({
          started: true,
          progress: progress({ bytes_completed: 50 * 1024 * 1024, bytes_total: 200 * 1024 * 1024 }),
        });
      }),
      // The card reads the installation once while it runs, then finds it
      // complete.
      http.get('/api/astrometry/catalogs/install', () => {
        reads += 1;
        return ok({
          started: false,
          progress: reads === 1
            ? progress({ bytes_completed: 50 * 1024 * 1024, bytes_total: 200 * 1024 * 1024 })
            : progress({ running: false, phase: 'complete', message: 'Catalogs are ready.' }),
        });
      }),
    );
    render(<StackColorCalibrationLine outcome={calibrated} />, { wrapper: wrapper() });
    expect(screen.getByText('Calibrated on 29 stars · R ×1.12, B ×0.87')).toBeInTheDocument();

    // Nothing is asked of the server until a person clicks.
    expect(requests).toEqual([]);
    await user.click(screen.getByRole('button', { name: 'Check Gaia DR4' }));
    // The size is on the button before anything is downloaded.
    const download = await screen.findByRole('button', { name: 'Download Gaia DR4 (213 MiB)' });
    expect(requests).toEqual([{ cells: [211] }]);

    await user.click(download);
    expect(await screen.findByText('Downloading Gaia DR4… 50 MiB of 200 MiB')).toBeInTheDocument();
    expect(requests[1]).toEqual({ preset: 'gaia_dr4', gaia_dr4_cells: [211] });

    // The installation ended: the card says how to use it.
    expect(await screen.findByText(
      'Gaia DR4 is installed for this part of the sky. Build the preview again to calibrate against it.',
      {},
      { timeout: 3000 },
    )).toBeInTheDocument();
  });

  it('says when Seiza has not published the sky cell', async () => {
    const user = userEvent.setup();
    server.use(
      http.post('/api/astrometry/catalogs/gaia-dr4/offer', () => ok({ state: 'not_published', cell: 211 })),
    );
    render(
      <StackColorCalibrationLine outcome={{
        status: 'skipped', reason: 'too_few_stars', detail: 'four stars', gaia_dr4_cells: [211],
      }} />,
      { wrapper: wrapper() },
    );
    await user.click(screen.getByRole('button', { name: 'Check Gaia DR4' }));
    expect(await screen.findByText('Seiza has not published Gaia DR4 for this part of the sky yet.'))
      .toBeInTheDocument();
    expect(screen.queryByRole('button')).not.toBeInTheDocument();
  });

  it('says why a check failed and lets it be tried again', async () => {
    const user = userEvent.setup();
    server.use(
      http.post('/api/astrometry/catalogs/gaia-dr4/offer', () =>
        HttpResponse.json(
          { success: false, data: null, error: 'Seiza did not answer in time', status: 'error' },
          { status: 500 },
        )),
    );
    render(<StackColorCalibrationLine outcome={calibrated} />, { wrapper: wrapper() });
    await user.click(screen.getByRole('button', { name: 'Check Gaia DR4' }));
    expect(await screen.findByText(/^Gaia DR4 could not be checked: /)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Check Gaia DR4' })).toBeEnabled();
  });

  it('offers nothing where Gaia DR4 cannot help or the person cannot install', () => {
    const cases: Array<[StackColorCalibrationOutcome, boolean]> = [
      // Measured against Gaia DR4 already: the server records no cell.
      [{ ...calibrated, gaia_release: 'dr4', gaia_dr4_cells: undefined }, true],
      // The picture crosses a cell edge, so no cell's catalog serves it.
      [{ ...calibrated, gaia_dr4_cells: [162, 211] }, true],
      // A viewer cannot install catalogs.
      [calibrated, false],
    ];
    for (const [outcome, canInstall] of cases) {
      const { unmount } = render(
        <StackColorCalibrationLine outcome={outcome} canInstall={canInstall} />,
        { wrapper: wrapper() },
      );
      expect(screen.queryByRole('button', { name: 'Check Gaia DR4' })).not.toBeInTheDocument();
      unmount();
    }
    // A read-only account that may compute previews still cannot install.
    const { unmount } = render(
      <AccessContext.Provider value={{ ...readOnly, canCompute: true }}>
        <StackColorCalibrationLine outcome={calibrated} />
      </AccessContext.Provider>,
      { wrapper: wrapper() },
    );
    expect(screen.queryByRole('button', { name: 'Check Gaia DR4' })).not.toBeInTheDocument();
    unmount();
    // With no Gaia colors at all, Install opens Settings; one button, not two.
    render(
      <StackColorCalibrationLine outcome={{
        status: 'skipped', reason: 'no_gaia_catalog', detail: 'not installed', gaia_dr4_cells: [211],
      }} />,
      { wrapper: wrapper() },
    );
    expect(screen.getByRole('button', { name: 'Install' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Check Gaia DR4' })).not.toBeInTheDocument();
  });
});
