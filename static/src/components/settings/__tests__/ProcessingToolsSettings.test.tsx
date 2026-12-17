import { describe, expect, it } from 'vitest';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import ProcessingToolsSettings from '../ProcessingToolsSettings';
import type { ProcessingCapabilities, SeizaNoiseModel } from '../../../api/types';
import { OPEN_SETTINGS_EVENT } from '../../../utils/settingsIntent';

function ok(data: unknown) {
  return HttpResponse.json({ success: true, data, error: null });
}

function wrapper() {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  };
}

const noiseVersion = 'noise-v1-d33 cpu f32, seiza-model 0.1.0, band scale 5';

const seizaMissing: SeizaNoiseModel = {
  installed: {
    folder: '/data/psf-guard/noise-model',
    runtime_problem: 'ONNX Runtime is not installed',
    model_problem: 'The noise model is not installed',
    sharpen: {},
    starless: {},
  },
  runtime_download: '1.31.1',
  download: { running: false, message: '' },
};

const seizaReady: SeizaNoiseModel = {
  installed: {
    folder: '/data/psf-guard/noise-model',
    runtime_path: '/data/psf-guard/noise-model/onnxruntime/libonnxruntime.so',
    runtime_version: '1.31.1',
    model: 'noise-v1-d33',
    sharpen: {},
    starless: {},
  },
  runtime_download: '1.31.1',
  download: { running: false, message: '' },
};

const rcAstro: ProcessingCapabilities['providers'] = [
  { category: 'sharpen', provider: 'bxt', name: 'RC-Astro BlurXTerminator', state: 'ready',
    version: '2.6.6', this_server: true, workers: ['studio'] },
  { category: 'denoise', provider: 'nxt', name: 'RC-Astro NoiseXTerminator', state: 'not_licensed',
    reason: 'RC-Astro NoiseXTerminator is not licensed on this server (Trial expired)',
    remedy: 'install_rc_astro', version: '2.6.6', this_server: true, workers: [] },
  { category: 'star_removal', provider: 'sxt', name: 'RC-Astro StarXTerminator', state: 'not_installed',
    reason: 'rc-astro is not installed on this server or on a connected worker',
    remedy: 'install_rc_astro', this_server: false, workers: [] },
];

function answer(seiza: SeizaNoiseModel, ready = false): ProcessingCapabilities {
  return {
    available: true,
    executable: '/usr/local/bin/rc-astro',
    tools: [],
    this_server: true, workers: ['studio'], tool_workers: {},
    providers: [
      ...rcAstro!,
      ready
        ? { category: 'denoise', provider: 'noise-model', name: 'Seiza noise model', state: 'ready',
          version: noiseVersion, this_server: true, workers: [] }
        : { category: 'denoise', provider: 'noise-model', name: 'Seiza noise model', state: 'not_installed',
          reason: 'The Seiza noise model is not downloaded.', remedy: 'download_noise_model',
          this_server: false, workers: [] },
    ],
    seiza,
  };
}

const row = (provider: string) =>
  within(document.querySelector<HTMLElement>(`[data-provider='${provider}']`)!);

describe('ProcessingToolsSettings', () => {
  it('lists every provider with its state, version and where it is installed', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(answer(seizaReady, true))));
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });

    expect(await screen.findByRole('heading', { name: 'Processing tools' })).toBeInTheDocument();
    await screen.findByText('RC-Astro BlurXTerminator');
    expect(row('bxt').getByText('Ready')).toBeInTheDocument();
    expect(row('bxt').getByText('Sharpening · 2.6.6 · on this server, studio')).toBeInTheDocument();
    expect(row('nxt').getByText('Not licensed')).toBeInTheDocument();
    expect(row('nxt').getByText(/is not licensed on this server \(Trial expired\)/)).toBeInTheDocument();
    expect(row('sxt').getByText('Not installed')).toBeInTheDocument();
    // RC-Astro tools have no download.
    expect(row('sxt').queryByRole('button')).toBeNull();
    expect(row('noise-model').getByText('Ready')).toBeInTheDocument();
    expect(row('noise-model').getByText(`Noise reduction · ${noiseVersion} · on this server`)).toBeInTheDocument();
    expect(screen.getByText('/usr/local/bin/rc-astro')).toBeInTheDocument();
    expect(screen.getByText('Installed · 1.31.1')).toBeInTheDocument();
  });

  it('downloads nothing until asked, then downloads both missing parts', async () => {
    let state = answer(seizaMissing);
    const requested: unknown[] = [];
    server.use(
      http.get('/api/tools/rc-astro', () => ok(state)),
      http.post('/api/tools/noise-model/download', async ({ request }) => {
        requested.push(await request.json());
        const download = {
          running: true, part: 'runtime' as const, message: 'Downloading ONNX Runtime 1.31.1…',
          bytes_completed: 5 * 1024 * 1024, bytes_total: 11 * 1024 * 1024,
        };
        state = answer({ ...seizaMissing, download });
        return ok(download);
      }),
    );
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });

    const both = await screen.findByRole('button', { name: 'Download ONNX Runtime and the noise model' });
    expect(row('noise-model').getByText('The Seiza noise model is not downloaded.')).toBeInTheDocument();
    expect(requested).toEqual([]);

    await userEvent.click(both);
    expect(requested).toEqual([{ parts: ['runtime', 'model'] }]);
    const progress = await screen.findByRole('status');
    expect(progress).toHaveTextContent('Downloading ONNX Runtime 1.31.1…');
    expect(progress).toHaveTextContent('5.0 MB of 11 MB');
    // One download at a time.
    expect(screen.getByRole('button', { name: 'Download the noise model' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Download ONNX Runtime' })).toBeDisabled();
  });

  it('downloads ONNX Runtime or the model on its own', async () => {
    const requested: unknown[] = [];
    server.use(
      http.get('/api/tools/rc-astro', () => ok(answer(seizaMissing))),
      http.post('/api/tools/noise-model/download', async ({ request }) => {
        requested.push(await request.json());
        return ok({ running: false, message: '' });
      }),
    );
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });
    await userEvent.click(await screen.findByRole('button', { name: 'Download ONNX Runtime' }));
    await waitFor(() => expect(requested).toEqual([{ parts: ['runtime'] }]));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Download the noise model' })).toBeEnabled());
    await userEvent.click(screen.getByRole('button', { name: 'Download the noise model' }));
    await waitFor(() => expect(requested).toEqual([{ parts: ['runtime'] }, { parts: ['model'] }]));
  });

  it('stops a download under way', async () => {
    let stopped = 0;
    server.use(
      http.get('/api/tools/rc-astro', () => ok(answer({ ...seizaMissing, download: {
        running: true, part: 'model', message: 'Downloading noise-v1-d33.onnx…',
      } }))),
      http.post('/api/tools/noise-model/download/stop', () => { stopped += 1; return ok(true); }),
    );
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });
    await userEvent.click(await screen.findByRole('button', { name: 'Stop download' }));
    await waitFor(() => expect(stopped).toBe(1));
  });

  it('offers an update of an installed model', async () => {
    const requested: unknown[] = [];
    server.use(
      http.get('/api/tools/rc-astro', () => ok(answer(seizaReady, true))),
      http.post('/api/tools/noise-model/download', async ({ request }) => {
        requested.push(await request.json());
        return ok({ running: true, part: 'model', message: 'Starting…' });
      }),
    );
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });

    const update = await screen.findByRole('button', { name: 'Update the noise model' });
    expect(update).toHaveTextContent('Update');
    expect(screen.queryByRole('button', { name: 'Download ONNX Runtime and the noise model' })).toBeNull();
    await userEvent.click(update);
    expect(requested).toEqual([{ parts: ['model'] }]);
  });

  it('checks this server\u2019s RC-Astro license only when asked', async () => {
    let asked = 0;
    server.use(
      http.get('/api/tools/rc-astro', () => ok({ ...answer(seizaMissing), this_server: true })),
      http.post('/api/tools/rc-astro/license-check', () => {
        asked += 1;
        return ok({
          key: 'server', computer: 'this server', running: false, started_at: 1,
          check: {
            executable: '/opt/rc-astro/rc-astro',
            report: { computer: 'ann@server', account_email: 'user@example.com', products: [
              { product: 'bxt', name: 'BlurXTerminator', status: 'permanent', message: 'Permanent license' },
            ] },
          },
        });
      }),
    );
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });

    const button = await screen.findByRole('button', { name: 'Check license on this server' });
    expect(asked).toBe(0);
    await userEvent.click(button);
    const report = await screen.findByRole('status');
    expect(report).toHaveTextContent('RC-Astro account: user@example.com');
    expect(report).toHaveTextContent('BlurXTerminator: Permanent license');
    expect(asked).toBe(1);
  });

  it('asks for ONNX Runtime again when it is installed already', async () => {
    const requested: unknown[] = [];
    server.use(
      http.get('/api/tools/rc-astro', () => ok(answer(seizaReady, true))),
      http.post('/api/tools/noise-model/download', async ({ request }) => {
        requested.push(await request.json());
        return ok({ running: true, part: 'runtime', message: 'Starting…' });
      }),
    );
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });

    // Without force the server answers that the release is installed.
    await userEvent.click(await screen.findByRole('button', { name: 'Download ONNX Runtime again' }));
    await waitFor(() => expect(requested).toEqual([{ parts: ['runtime'], force: true }]));
  });

  it('saves the path of an ONNX Runtime the person installed', async () => {
    let state = answer(seizaMissing);
    const saved: unknown[] = [];
    server.use(
      http.get('/api/tools/rc-astro', () => ok(state)),
      http.put('/api/settings/noise-model', async ({ request }) => {
        saved.push(await request.json());
        const seiza = { ...seizaReady, onnxruntime: '/opt/onnxruntime/lib' };
        state = answer(seiza, true);
        // The answer is the Seiza part alone.
        return ok(seiza);
      }),
    );
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });

    const path = await screen.findByRole('textbox', { name: 'ONNX Runtime path' });
    const save = screen.getByRole('button', { name: 'Save path' });
    expect(save).toBeDisabled();
    await userEvent.type(path, ' /opt/onnxruntime/lib ');
    await userEvent.click(save);
    await waitFor(() => expect(saved).toEqual([{ onnxruntime: '/opt/onnxruntime/lib' }]));
    // With a path set, PSF Guard offers no download of its own.
    await waitFor(() =>
      expect(screen.queryByRole('button', { name: /Download ONNX Runtime/ })).toBeNull());
    expect(path).toHaveValue('/opt/onnxruntime/lib');
    await waitFor(() => expect(row('noise-model').getByText('Ready')).toBeInTheDocument());
  });

  it('offers both engines only where the server can run them, and saves the choice with the path', async () => {
    const both = { ...seizaReady.installed, both_engines_available: true };
    let state = answer({ ...seizaReady, installed: both, onnxruntime: '/opt/onnxruntime/lib' }, true);
    const saved: unknown[] = [];
    server.use(
      http.get('/api/tools/rc-astro', () => ok(state)),
      http.put('/api/settings/noise-model', async ({ request }) => {
        saved.push(await request.json());
        const seiza = { ...state.seiza!, both_engines: true };
        state = answer(seiza, true);
        return ok(seiza);
      }),
    );
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });

    const choice = await screen.findByRole('checkbox', { name: /^Use the GPU and Neural Engine together/ });
    expect(choice).not.toBeChecked();
    await userEvent.click(choice);
    // A request without the path would clear it, so the saved path is sent.
    await waitFor(() => expect(saved).toEqual([
      { onnxruntime: '/opt/onnxruntime/lib', both_engines: true },
    ]));
    await waitFor(() => expect(choice).toBeChecked());
  });

  it('does not offer both engines where the server cannot run them, or to a viewer', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(answer(seizaReady, true))));
    const first = render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });
    await screen.findByRole('textbox', { name: 'ONNX Runtime path' });
    expect(screen.queryByRole('checkbox', { name: /GPU and Neural Engine/ })).toBeNull();
    first.unmount();

    server.use(http.get('/api/tools/rc-astro', () => ok(answer({
      ...seizaReady,
      installed: { ...seizaReady.installed, both_engines_available: true },
    }, true))));
    render(<ProcessingToolsSettings canManage={false} />, { wrapper: wrapper() });
    await screen.findByText('Installed · 1.31.1');
    expect(screen.queryByRole('checkbox', { name: /GPU and Neural Engine/ })).toBeNull();
  });

  it('offers no ONNX Runtime download or path when the library is inside the app', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(answer({
      ...seizaReady,
      installed: {
        ...seizaReady.installed,
        runtime_path: '/Applications/PSF Guard.app/Contents/Helpers/PSF Studio.app/Contents/Frameworks/libonnxruntime.dylib',
      },
      runtime_in_app: true,
    }))));
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });

    expect(await screen.findByText('Inside the PSF Guard app')).toBeInTheDocument();
    expect(screen.getByText('Installed · 1.31.1')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Download ONNX Runtime/ })).toBeNull();
    expect(screen.queryByRole('textbox', { name: 'ONNX Runtime path' })).toBeNull();
  });

  it('shows a viewer no path field, and no ONNX Runtime download where there is none', async () => {
    server.use(http.get('/api/tools/rc-astro', () =>
      ok(answer({ ...seizaMissing, runtime_download: undefined }))));
    render(<ProcessingToolsSettings canManage={false} />, { wrapper: wrapper() });

    expect(await screen.findByText(
      'PSF Guard has no download for this computer. Install ONNX Runtime 1.17 or later and set its path.'
    )).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Download ONNX Runtime' })).toBeNull();
    expect(screen.queryByRole('textbox', { name: 'ONNX Runtime path' })).toBeNull();
    // The model alone has a download, so no button downloads both.
    expect(screen.queryByRole('button', { name: 'Download ONNX Runtime and the noise model' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Download the noise model' })).toBeEnabled();
  });

  it('lists the Seiza sharpen model beside BlurXTerminator and downloads it on its own', async () => {
    const sharpenMissing = {
      category: 'sharpen' as const, provider: 'sharpen-model', name: 'Seiza sharpen model',
      state: 'not_installed' as const,
      reason: 'The sharpen model is not installed on this server or on a connected worker. '
        + 'Open Settings › Processing › Processing tools and click Download',
      remedy: 'download_sharpen_model' as const, this_server: false, workers: [],
    };
    const sharpenReady = {
      category: 'sharpen' as const, provider: 'sharpen-model', name: 'Seiza sharpen model',
      state: 'ready' as const, version: 'sharpen-v1-s102 cpu f32, seiza-model 0.1.0',
      this_server: true, workers: [],
    };
    const withSharpen = (
      provider: typeof sharpenMissing | typeof sharpenReady,
      sharpen: { model?: string; problem?: string },
      download = seizaReady.download,
    ): ProcessingCapabilities => {
      const base = answer({
        ...seizaReady,
        installed: { ...seizaReady.installed, sharpen },
        download,
      }, true);
      return { ...base, providers: [...base.providers!, provider] };
    };
    let state = withSharpen(sharpenMissing, { problem: 'The sharpen model is not installed' });
    const requested: unknown[] = [];
    server.use(
      http.get('/api/tools/rc-astro', () => ok(state)),
      http.post('/api/tools/noise-model/download', async ({ request }) => {
        requested.push(await request.json());
        const download = {
          running: true, part: 'sharpen_model' as const, message: 'Downloading body-f32.onnx…',
        };
        state = withSharpen(sharpenMissing, { problem: 'The sharpen model is not installed' }, download);
        return ok(download);
      }),
    );
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });

    await screen.findByText('Seiza sharpen model');
    // Both sharpening providers are listed, BlurXTerminator first.
    const rows = [...document.querySelectorAll<HTMLElement>('[data-provider]')]
      .map((element) => element.dataset.provider);
    expect(rows.slice(0, 2)).toEqual(['bxt', 'sharpen-model']);
    expect(row('sharpen-model').getByText('Sharpening')).toBeInTheDocument();
    expect(row('sharpen-model').getByText('Not installed')).toBeInTheDocument();
    expect(row('sharpen-model').getByText(/The sharpen model is not installed on this server/))
      .toBeInTheDocument();
    // "Not installed" is the row's state, not a problem to repeat.
    expect(row('sharpen-model').queryByText('The sharpen model is not installed')).toBeNull();
    // ONNX Runtime and the noise model are installed, so nothing else is offered.
    expect(screen.queryByRole('button', { name: 'Download ONNX Runtime and the noise model' })).toBeNull();
    expect(requested).toEqual([]);

    await userEvent.click(screen.getByRole('button', { name: 'Download the sharpen model' }));
    expect(requested).toEqual([{ parts: ['sharpen_model'] }]);
    const progress = await screen.findByRole('status');
    expect(progress).toHaveTextContent('Downloading body-f32.onnx…');
    expect(row('sharpen-model').getByRole('button')).toHaveTextContent('Downloading…');
    // One download at a time.
    expect(screen.getByRole('button', { name: 'Update the noise model' })).toBeDisabled();

    // Once it is installed, the row offers an update and shows a problem
    // the server reports with the model.
    state = withSharpen(sharpenReady, { model: 'sharpen-v1-s102', problem: 'no backend here is on its card' });
    await waitFor(() => expect(
      screen.getByRole('button', { name: 'Update the sharpen model' })
    ).toBeEnabled(), { timeout: 4000 });
    expect(row('sharpen-model').getByText('Ready')).toBeInTheDocument();
    expect(row('sharpen-model').getByText('no backend here is on its card')).toBeInTheDocument();
  });

  it('lists GraXpert first, under Background extraction, ready or with what is missing', async () => {
    const graxpert = (state: 'ready' | 'not_installed') => ({
      category: 'background' as const, provider: 'graxpert', name: 'GraXpert', state,
      ...(state === 'ready'
        ? { version: '3.1.0 bge-ai 1.0.1', this_server: false, workers: ['studio'] }
        : { reason: 'GraXpert with a background model is not installed on this server or on a connected worker.',
          remedy: 'install_graxpert' as const, this_server: false, workers: [] }),
    });
    const listed = (state: 'ready' | 'not_installed'): ProcessingCapabilities => {
      const all = answer(seizaReady, true);
      return { ...all, providers: [...all.providers!, graxpert(state)] };
    };
    server.use(http.get('/api/tools/rc-astro', () => ok(listed('not_installed'))));
    const first = render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });
    await screen.findByText('GraXpert');
    expect(row('graxpert').getByText('Not installed')).toBeInTheDocument();
    expect(row('graxpert').getByText('Background extraction')).toBeInTheDocument();
    expect(row('graxpert').getByText(/with a background model is not installed/)).toBeInTheDocument();
    // PSF Guard downloads nothing for GraXpert.
    expect(row('graxpert').queryByRole('button')).toBeNull();
    // Background extraction is the first thing a chain does, so it is
    // listed first whatever order the server sends.
    const rows = [...document.querySelectorAll<HTMLElement>('[data-provider]')];
    expect(rows[0].dataset.provider).toBe('graxpert');
    first.unmount();

    server.use(http.get('/api/tools/rc-astro', () => ok(listed('ready'))));
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });
    await screen.findByText('GraXpert');
    expect(row('graxpert').getByText('Ready')).toBeInTheDocument();
    expect(row('graxpert').getByText('Background extraction · 3.1.0 bge-ai 1.0.1 · on studio')).toBeInTheDocument();
  });

  it('lists the RC-Astro tools of a server that sends no provider list', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok({
      available: true,
      tools: [{ schema_version: 6, cli_version: '2.6.6', key: 'bxt', name: 'RC-Astro BlurXTerminator',
        ml_version: 4, licensed: false, license_message: 'Trial expired', parameters: [] }],
    })));
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });
    await screen.findByText('RC-Astro BlurXTerminator');
    expect(row('bxt').getByText('Not licensed')).toBeInTheDocument();
    expect(row('bxt').getByText('Trial expired')).toBeInTheDocument();
    // Nothing of Seiza's shows.
    expect(screen.queryByText('ONNX Runtime')).toBeNull();
    expect(screen.queryByRole('textbox', { name: 'ONNX Runtime path' })).toBeNull();
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('says why an installed model does not run under Workers only, with the setting to open', async () => {
    const base = answer(seizaReady);
    server.use(http.get('/api/tools/rc-astro', () => ok({
      ...base,
      providers: base.providers!.map((provider) => provider.provider !== 'noise-model' ? provider : {
        ...provider, state: 'excluded', remedy: 'change_placement',
        reason: 'Seiza noise model is installed on this server, but Processing steps is set to Workers only in Settings › Performance › Workers, and no connected worker has it',
      }),
    })));
    const opened: unknown[] = [];
    const listen = (event: Event) => opened.push((event as CustomEvent).detail);
    window.addEventListener(OPEN_SETTINGS_EVENT, listen);
    try {
      render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });
      await screen.findByText('Seiza noise model');
      expect(row('noise-model').getByText('Not used')).toBeInTheDocument();
      expect(row('noise-model').getByText(/installed on this server, but Processing steps is set to Workers only/)).toBeInTheDocument();
      expect(row('noise-model').getByRole('button', { name: 'Update the noise model' })).toBeEnabled();
      await userEvent.click(row('noise-model').getByRole('button', { name: 'Open Workers' }));
      expect(opened).toEqual([{ intent: 'workers' }]);
    } finally {
      window.removeEventListener(OPEN_SETTINGS_EVENT, listen);
    }
  });

  it('asks again when a download ends, so the model shows as ready', async () => {
    // The last poll of a download can carry the providers from before it
    // ended; only the read after it lists the model as ready.
    const finished = { running: false, message: 'Downloaded', finished_at: 1 };
    let phase: 'running' | 'ending' | 'ended' = 'running';
    server.use(http.get('/api/tools/rc-astro', () => {
      if (phase === 'running') {
        return ok(answer({ ...seizaMissing, download: { running: true, part: 'model', message: 'Installing noise-v1-d33…' } }));
      }
      if (phase === 'ending') {
        phase = 'ended';
        return ok(answer({ ...seizaReady, download: finished }));
      }
      return ok(answer({ ...seizaReady, download: finished }, true));
    }));
    render(<ProcessingToolsSettings canManage />, { wrapper: wrapper() });
    expect(await screen.findByText('Installing noise-v1-d33…')).toBeInTheDocument();
    phase = 'ending';
    await screen.findByText('Downloaded', {}, { timeout: 3000 });
    expect(await row('noise-model').findByText('Ready', {}, { timeout: 3000 })).toBeInTheDocument();
  });
});
