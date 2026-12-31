import type { ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { DesktopWorker, SaveDesktopWorker } from '../../../utils/tauri';
import DesktopWorkerSettings from '../DesktopWorkerSettings';

const native = vi.hoisted(() => ({
  get: vi.fn(), save: vi.fn(), start: vi.fn(), stop: vi.fn(), pause: vi.fn(),
  noiseModel: vi.fn(), downloadNoiseModel: vi.fn(),
}));
vi.mock('../../../utils/tauri', async importOriginal => {
  const original = await importOriginal<typeof import('../../../utils/tauri')>();
  return { ...original, isTauriApp: () => true, desktopWorker: native };
});

let worker: DesktopWorker;
beforeEach(() => {
  worker = {
    supported: true,
    settings: null,
    has_token: false,
    start_at_login: false,
    status: null,
    service: null,
    settings_path: '/home/ann/.config/psf-guard/worker.json',
  };
  native.get.mockImplementation(async () => worker);
  native.noiseModel.mockReset();
  native.downloadNoiseModel.mockReset();
  native.noiseModel.mockImplementation(async () => null);
  native.save.mockImplementation(async (saved: SaveDesktopWorker) => {
    const { token, start_at_login, ...settings } = saved;
    worker = { ...worker, settings, has_token: worker.has_token || !!token, start_at_login };
    return worker;
  });
  native.start.mockImplementation(async () => {
    worker = {
      ...worker,
      status: {
        server: 'http://observatory:3000', name: 'studio-pc', version: '0.13.0',
        connection: 'connected', paused: false, problem: null,
        tasks: [{ id: 'a', label: 'Stack of 30 frames, Ha channel', fraction: 0.5 }],
      },
    };
    return worker;
  });
  native.pause.mockImplementation(async (paused: boolean) => {
    worker = { ...worker, status: worker.status && { ...worker.status, paused, tasks: [] } };
    return worker;
  });
});

function mount(children: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(<QueryClientProvider client={client}>{children}</QueryClientProvider>);
}

describe('this computer\'s worker', () => {
  it('saves the settings, then starts, shows and pauses the worker', async () => {
    mount(<DesktopWorkerSettings />);
    const start = await screen.findByRole('button', { name: 'Start worker' });
    expect(start).toBeDisabled();
    expect(screen.getByText(/Save a server address and a worker token/)).toBeInTheDocument();

    fireEvent.change(screen.getByLabelText('Server address'), { target: { value: 'http://observatory:3000' } });
    fireEvent.change(screen.getByLabelText('Worker token'), { target: { value: 'psfw_secret' } });
    await userEvent.click(screen.getByRole('checkbox', { name: 'Processing steps' }));
    await userEvent.click(screen.getByRole('checkbox', { name: 'Use shared storage' }));
    fireEvent.change(screen.getByLabelText('Server folder 1'), { target: { value: '/srv/astro' } });
    fireEvent.change(screen.getByLabelText('Folder on this computer 1'), { target: { value: 'Z:\\astro' } });
    await userEvent.click(screen.getByRole('checkbox', { name: 'Start worker at login' }));
    await userEvent.click(screen.getByRole('button', { name: 'Save worker settings' }));

    await waitFor(() => expect(native.save).toHaveBeenCalledTimes(1));
    expect(native.save.mock.calls[0][0]).toEqual({
      server: 'http://observatory:3000',
      name: null,
      files: 'shared',
      maps: [{ server: '/srv/astro', local: 'Z:\\astro' }],
      work_dir: null,
      rc_astro: null,
      onnxruntime: null,
      both_engines: false,
      work: ['stack'],
      slots: 1,
      token: 'psfw_secret',
      start_at_login: true,
    });
    expect(await screen.findByLabelText('Worker token')).toHaveAttribute('placeholder', 'Saved token');
    expect(screen.getByLabelText('Worker token')).toHaveAccessibleDescription('Leave blank to keep the saved token.');
    expect(screen.getByLabelText('Worker name')).toHaveAccessibleDescription("Leave blank to use this computer's host name.");
    expect(screen.getByLabelText('Concurrent tasks')).toHaveAccessibleDescription(/Maximum tasks.*1 to 16/);
    expect(screen.getByLabelText('Temporary task folder')).toHaveAccessibleDescription(/Leave blank to use the system temporary folder/);

    await userEvent.click(await screen.findByRole('button', { name: 'Start worker' }));
    expect(await screen.findByText('Connected to http://observatory:3000.')).toBeInTheDocument();
    expect(screen.getByText('Stack of 30 frames, Ha channel: 50%')).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Pause worker' }));
    expect(native.pause).toHaveBeenCalledWith(true);
    expect(await screen.findByText('Paused. Connected to http://observatory:3000.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Resume worker' })).toBeInTheDocument();
  });

  it('keeps a saved token when the field is left blank, and refuses no work at all', async () => {
    worker = {
      ...worker,
      has_token: true,
      settings: {
        server: 'http://observatory:3000', name: 'studio-pc', files: 'remote', maps: [],
        work_dir: null, rc_astro: null, work: [], slots: 2,
      },
    };
    mount(<DesktopWorkerSettings />);
    const stack = await screen.findByRole('checkbox', { name: 'Stack builds' });
    expect(stack).toBeChecked();
    await userEvent.click(stack);
    await userEvent.click(screen.getByRole('checkbox', { name: 'Processing steps' }));
    await userEvent.click(screen.getByRole('button', { name: 'Save worker settings' }));
    expect(await screen.findByText('Select at least one task type: Stack builds or Processing steps.')).toBeInTheDocument();
    expect(native.save).not.toHaveBeenCalled();

    await userEvent.click(stack);
    await userEvent.click(screen.getByRole('button', { name: 'Save worker settings' }));
    await waitFor(() => expect(native.save).toHaveBeenCalledTimes(1));
    expect(native.save.mock.calls[0][0]).toMatchObject({ token: null, work: ['stack'], slots: 2, name: 'studio-pc' });
  });

  it.each(['running', 'changing'] as const)('prevents a desktop worker while the Windows service is %s', async (service) => {
    worker = {
      ...worker,
      has_token: true,
      service,
      settings: {
        server: 'http://observatory:3000', name: null, files: 'remote', maps: [],
        work_dir: null, rc_astro: null, work: [], slots: 1,
      },
    };
    mount(<DesktopWorkerSettings />);
    expect(await screen.findByText(service === 'running'
      ? 'The PSF Guard Worker Windows service is running.'
      : 'The PSF Guard Worker Windows service has not stopped. Stop it in Windows Services to use the desktop worker.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Start worker' })).toBeDisabled();
    expect(screen.getByText(/updates the service's copies/)).toBeInTheDocument();
    expect(screen.getByRole('checkbox', { name: 'Start worker at login' })).toBeDisabled();
  });

  it('lets a desktop worker that starts beside the Windows service be turned off', async () => {
    worker = { ...worker, service: 'running', start_at_login: true };
    mount(<DesktopWorkerSettings />);
    const login = await screen.findByRole('checkbox', { name: 'Start worker at login' });
    expect(login).toBeEnabled();
    await userEvent.click(login);
    expect(login).not.toBeChecked();
    expect(login).toBeDisabled();
  });

  it('points Linux at the systemd service', async () => {
    worker = { ...worker, supported: false };
    mount(<DesktopWorkerSettings />);
    expect(await screen.findByText(/psf-guard-worker/)).toBeInTheDocument();
    expect(screen.queryByLabelText('Server address')).not.toBeInTheDocument();
  });

  it('downloads the noise model only when asked, and saves an ONNX Runtime path', async () => {
    worker = {
      ...worker,
      has_token: true,
      settings: {
        server: 'http://observatory:3000', name: null, files: 'remote', maps: [],
        work_dir: null, rc_astro: null, onnxruntime: null, work: [], slots: 1,
      },
    };
    native.noiseModel.mockImplementation(async () => ({
      installed: { folder: '/home/ann/.local/share/psf-guard/noise-model', runtime_problem: 'ONNX Runtime is not installed' },
      runtime_download: '1.31.1',
    }));
    native.downloadNoiseModel.mockImplementation(async () => ({
      installed: { folder: '/home/ann/.local/share/psf-guard/noise-model', runtime_path: '/home/ann/.local/share/psf-guard/noise-model/onnxruntime-1.31.1-a/libonnxruntime.so', runtime_version: '1.31.1', model: 'noise-v1-d33' },
      runtime_download: '1.31.1',
    }));
    mount(<DesktopWorkerSettings />);

    const model = await screen.findByRole('group', { name: 'Seiza models' });
    expect(model).toHaveTextContent(
      'On this computer: ONNX Runtime is not installed; the noise model is not installed.'
    );
    // An app older than the sharpen model reports nothing about it.
    expect(screen.queryByRole('button', { name: 'Download sharpen model' })).toBeNull();
    expect(native.downloadNoiseModel).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole('button', { name: 'Download noise model' }));
    expect(native.downloadNoiseModel).toHaveBeenCalledWith({ runtime: true, model: true });
    expect(await screen.findByText(
      /On this computer: ONNX Runtime 1\.31\.1; noise model noise-v1-d33\. Restart the worker/
    )).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Update noise model' })).toBeInTheDocument();

    fireEvent.change(screen.getByLabelText('ONNX Runtime path'), { target: { value: ' /opt/onnxruntime/lib ' } });
    await userEvent.click(screen.getByRole('button', { name: 'Save worker settings' }));
    await waitFor(() => expect(native.save).toHaveBeenCalledTimes(1));
    expect(native.save.mock.calls[0][0]).toMatchObject({ onnxruntime: '/opt/onnxruntime/lib', work: [] });
  });

  it('uses the ONNX Runtime inside the app: no path field, and no runtime download', async () => {
    worker = {
      ...worker,
      has_token: true,
      settings: {
        server: 'http://observatory:3000', name: null, files: 'remote', maps: [],
        work_dir: null, rc_astro: null, onnxruntime: null, work: [], slots: 1,
      },
    };
    native.noiseModel.mockImplementation(async () => ({
      installed: {
        folder: '/Users/ann/Library/Application Support/psf-guard/noise-model',
        runtime_path: '/Applications/PSF Guard.app/Contents/Helpers/PSF Studio.app/Contents/Frameworks/libonnxruntime.dylib',
      },
      runtime_download: '1.31.1',
      runtime_in_app: true,
    }));
    mount(<DesktopWorkerSettings />);

    const models = await screen.findByRole('group', { name: 'Seiza models' });
    expect(models).toHaveTextContent(
      'On this computer: ONNX Runtime inside the PSF Guard app; the noise model is not installed.'
    );
    expect(screen.queryByLabelText('ONNX Runtime path')).toBeNull();
    await userEvent.click(screen.getByRole('button', { name: 'Download noise model' }));
    expect(native.downloadNoiseModel).toHaveBeenCalledWith({ runtime: false, model: true });
  });

  it('offers both engines on a computer that has them and saves the choice', async () => {
    worker = {
      ...worker,
      has_token: true,
      settings: {
        server: 'http://observatory:3000', name: null, files: 'remote', maps: [],
        work_dir: null, rc_astro: null, onnxruntime: null, work: [], slots: 1,
      },
    };
    native.noiseModel.mockImplementation(async () => ({
      installed: { folder: '/Users/ann/Library/Application Support/psf-guard/noise-model' },
      runtime_download: '1.31.1',
      offers_both_engines: true,
    }));
    mount(<DesktopWorkerSettings />);

    // Settings saved by an app older than the choice run on the GPU alone.
    const choice = await screen.findByRole('checkbox', { name: 'Use the GPU and Neural Engine together' });
    expect(choice).not.toBeChecked();
    expect(choice).toHaveAccessibleDescription(/Runs a model on both at once/);
    await userEvent.click(choice);
    await userEvent.click(screen.getByRole('button', { name: 'Save worker settings' }));
    expect(native.save.mock.calls[0][0]).toMatchObject({ both_engines: true });
  });

  it('does not offer both engines on a computer without them', async () => {
    worker = {
      ...worker,
      has_token: true,
      settings: {
        server: 'http://observatory:3000', name: null, files: 'remote', maps: [],
        work_dir: null, rc_astro: null, onnxruntime: null, work: [], slots: 1,
      },
    };
    native.noiseModel.mockImplementation(async () => ({
      installed: { folder: '/home/ann/.local/share/psf-guard/noise-model' },
      runtime_download: '1.31.1',
    }));
    mount(<DesktopWorkerSettings />);

    await screen.findByRole('group', { name: 'Seiza models' });
    expect(screen.queryByRole('checkbox', { name: /GPU and Neural Engine/ })).toBeNull();
  });

  it('downloads the sharpen model on its own, without ONNX Runtime when that is installed', async () => {
    worker = {
      ...worker,
      has_token: true,
      settings: {
        server: 'http://observatory:3000', name: null, files: 'remote', maps: [],
        work_dir: null, rc_astro: null, onnxruntime: null, work: [], slots: 1,
      },
    };
    const installed = {
      folder: '/home/ann/.local/share/psf-guard/noise-model',
      runtime_path: '/home/ann/.local/share/psf-guard/noise-model/onnxruntime-1.31.1-a/libonnxruntime.so',
      runtime_version: '1.31.1',
      model: 'noise-v1-d33',
    };
    native.noiseModel.mockImplementation(async () => ({
      installed: { ...installed, sharpen: { problem: 'The sharpen model is not installed' } },
      runtime_download: '1.31.1',
    }));
    native.downloadNoiseModel.mockImplementation(async () => ({
      installed: { ...installed, sharpen: { model: 'sharpen-v1-s102' } },
      runtime_download: '1.31.1',
    }));
    mount(<DesktopWorkerSettings />);

    const models = await screen.findByRole('group', { name: 'Seiza models' });
    expect(models).toHaveTextContent(
      'On this computer: ONNX Runtime 1.31.1; noise model noise-v1-d33; the sharpen model is not installed.'
    );
    expect(native.downloadNoiseModel).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole('button', { name: 'Download sharpen model' }));
    expect(native.downloadNoiseModel).toHaveBeenCalledWith({ runtime: false, model: false, sharpen: true });
    expect(await screen.findByText(/sharpen model sharpen-v1-s102\. Restart the worker/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Update sharpen model' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Update noise model' })).toBeInTheDocument();
  });
});
