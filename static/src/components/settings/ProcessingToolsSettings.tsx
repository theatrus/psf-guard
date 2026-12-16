import { useEffect, useRef, useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import RcAstroLicenseCheck from './RcAstroLicenseCheck';
import { useRcAstroCapabilities } from '../stacks/rcAstroSchema';
import {
  NOISE_MODEL_PROVIDER,
  PROCESSING_CATEGORIES,
  SHARPEN_MODEL_PROVIDER,
  processingCapabilitiesKey,
} from '../stacks/processingTools';
import { openSettings } from '../../utils/settingsIntent';
import type {
  NoiseModelDownloadPart,
  NoiseModelInstalled,
  ProcessingCapabilities,
  ProcessingProvider,
} from '../../api/types';

/** Seiza's models among the providers: the part of a download that fetches
 *  each, and what the server reports when it has none. */
const SEIZA_MODELS = [
  { provider: NOISE_MODEL_PROVIDER, part: 'model', noun: 'noise model',
    missing: 'The noise model is not installed' },
  { provider: SHARPEN_MODEL_PROVIDER, part: 'sharpen_model', noun: 'sharpen model',
    missing: 'The sharpen model is not installed' },
] as const;

/** One model on the server: its name when it is installed, or why not. */
function modelOnServer(
  installed: NoiseModelInstalled | undefined,
  part: (typeof SEIZA_MODELS)[number]['part'],
): { model?: string; problem?: string } {
  if (part === 'sharpen_model') return installed?.sharpen ?? {};
  return { model: installed?.model, problem: installed?.model_problem };
}

function megabytes(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(bytes < 10 * 1024 * 1024 ? 1 : 0)} MB`;
}

const stateLabel: Record<ProcessingProvider['state'], string> = {
  ready: 'Ready',
  not_licensed: 'Not licensed',
  not_installed: 'Not installed',
  excluded: 'Not used',
};

/** Where a provider is installed, as "this server, studio". */
function machines(provider: ProcessingProvider): string {
  return [...(provider.this_server ? ['this server'] : []), ...provider.workers].join(', ');
}

/**
 * Settings › Processing › Processing tools: every provider of a processing
 * step with its state, and what a person can do about it. The RC-Astro tools
 * show their license state and version. Seiza's noise model, its sharpen
 * model and the ONNX Runtime they need have downloads, which start only on
 * a click, and a path for an ONNX Runtime the person installed.
 */
export default function ProcessingToolsSettings({
  canManage,
}: {
  /** Whether this person may set a path on the server. */
  canManage: boolean;
}) {
  const queryClient = useQueryClient();
  const capabilities = useRcAstroCapabilities({ refetchOnMount: 'always' });

  const data = capabilities.data;
  const seiza = data?.seiza;
  const [path, setPath] = useState<string | null>(null);
  const savedPath = seiza?.onnxruntime ?? '';
  const shownPath = path ?? savedPath;

  const refresh = () => queryClient.invalidateQueries({ queryKey: processingCapabilitiesKey });
  const download = useMutation({
    // Asking for ONNX Runtime alone when it is installed asks for it again.
    mutationFn: (parts: NoiseModelDownloadPart[]) => apiClient.downloadNoiseModel(
      parts,
      parts.length === 1 && parts[0] === 'runtime' && !!capabilities.data?.seiza?.installed.runtime_version,
    ),
    onSuccess: (progress) => {
      queryClient.setQueryData<ProcessingCapabilities>(processingCapabilitiesKey, (current) =>
        current?.seiza ? { ...current, seiza: { ...current.seiza, download: progress } } : current);
      return refresh();
    },
  });
  const stop = useMutation({ mutationFn: apiClient.stopNoiseModelDownload, onSuccess: refresh });
  const savePath = useMutation({
    mutationFn: (value: string) => apiClient.updateNoiseModelSettings(value),
    onSuccess: (saved) => {
      queryClient.setQueryData<ProcessingCapabilities>(processingCapabilitiesKey, (current) =>
        current ? { ...current, seiza: saved } : current);
      setPath(null);
      // A new path can change whether Seiza's models are ready.
      return refresh();
    },
  });

  // The saved path goes with the choice: a request without a path clears it.
  const saveEngines = useMutation({
    mutationFn: (both: boolean) => apiClient.updateNoiseModelSettings(savedPath, both),
    onSuccess: (saved) => {
      queryClient.setQueryData<ProcessingCapabilities>(processingCapabilitiesKey, (current) =>
        current ? { ...current, seiza: saved } : current);
      // The choice changes what each model's step runs on.
      return refresh();
    },
  });

  const progress = seiza?.download;
  const running = !!progress?.running;
  // Ask once more when a download ends, so the providers include what it
  // installed.
  const wasRunning = useRef(false);
  useEffect(() => {
    if (wasRunning.current && !running) {
      void queryClient.invalidateQueries({ queryKey: processingCapabilitiesKey });
    }
    wasRunning.current = running;
  }, [queryClient, running]);
  const busy = running || download.isPending;
  const installed = seiza?.installed;
  const runtimeReady = !!installed?.runtime_version;
  const runtimeInApp = !!seiza?.runtime_in_app;
  const usesOwnRuntime = !!seiza?.onnxruntime || runtimeInApp;
  const missing: NoiseModelDownloadPart[] = seiza ? [
    ...(!runtimeReady && !usesOwnRuntime && seiza.runtime_download ? ['runtime' as const] : []),
    ...(!installed?.model ? ['model' as const] : []),
  ] : [];
  const providers = PROCESSING_CATEGORIES.flatMap(({ category, label }) =>
    (data?.providers ?? [])
      .filter((provider) => provider.category === category)
      .map((provider) => ({ provider, label })));

  return (
    <section className="settings-section catalog-settings" aria-labelledby="processing-tools-title">
      <div className="catalog-heading">
        <div>
          <h3 id="processing-tools-title">Processing tools</h3>
          <p>
            The tools that extract a stack’s background, sharpen it, reduce its noise and remove its stars.
            {seiza && (runtimeInApp
              ? ' PSF Guard downloads Seiza’s models only when you click Download.'
              : ' PSF Guard downloads ONNX Runtime and Seiza’s models only when you click Download.')}
          </p>
        </div>
      </div>

      {capabilities.isError && !data && (
        <div className="catalog-error">Could not check the processing tools: {capabilities.error.message}</div>
      )}
      {data?.error && <div className="catalog-error">{data.error}</div>}
      {data && !providers.length && !seiza && (
        <p className="catalog-footnote">No processing tools are installed on this server or a connected worker.</p>
      )}

      {providers.map(({ provider, label }) => {
        const seizaModel = seiza
          ? SEIZA_MODELS.find((model) => model.provider === provider.provider)
          : undefined;
        const onServer = seizaModel ? modelOnServer(installed, seizaModel.part) : {};
        const where = machines(provider);
        return (
          <div className="catalog-optional" data-provider={provider.provider} key={provider.provider}>
            <div>
              <strong>{provider.name}</strong>
              <small>
                {label}
                {provider.version ? ` · ${provider.version}` : ''}
                {where ? ` · on ${where}` : ''}
              </small>
              {provider.state !== 'ready' && provider.reason && <small>{provider.reason}</small>}
              {provider.remedy === 'change_placement' && (
                <button type="button" className="link-button" onClick={() => openSettings('workers')}>
                  Open Workers
                </button>
              )}
            </div>
            <span className="catalog-optional-state" data-installed={provider.state === 'ready' ? 'true' : 'false'}>
              {stateLabel[provider.state]}
            </span>
            {seizaModel ? (
              <button type="button" className="browse-button" disabled={busy}
                aria-label={`${onServer.model ? 'Update' : 'Download'} the ${seizaModel.noun}`}
                onClick={() => download.mutate([seizaModel.part])}>
                {running && progress?.part === seizaModel.part
                  ? 'Downloading…'
                  : onServer.model ? 'Update' : 'Download'}
              </button>
            ) : <span />}
            {seizaModel && onServer.problem && onServer.problem !== seizaModel.missing && (
              <small className="catalog-optional-error">{onServer.problem}</small>
            )}
          </div>
        );
      })}

      {data?.executable && (
        <p className="catalog-footnote">rc-astro on this server: <code>{data.executable}</code></p>
      )}

      {(data?.this_server || !!data?.executable) && (
        <RcAstroLicenseCheck where="this server"
          start={() => apiClient.startRcAstroLicenseCheck()}
          read={apiClient.getRcAstroLicenseCheck}
          stop={apiClient.stopRcAstroLicenseCheck} />
      )}

      {seiza && installed && (
        <div className="catalog-optional" data-part="runtime">
          <div>
            <strong>ONNX Runtime</strong>
            <small>
              {runtimeInApp
                ? 'Inside the PSF Guard app'
                : installed.runtime_path
                ?? (seiza.runtime_download
                  ? `For the Seiza noise model and the Seiza sharpen model · Microsoft’s ONNX Runtime ${seiza.runtime_download}, checked against its SHA-256`
                  : 'PSF Guard has no download for this computer. Install ONNX Runtime 1.17 or later and set its path.')}
            </small>
          </div>
          <span className="catalog-optional-state" data-installed={runtimeReady ? 'true' : 'false'}>
            {runtimeReady ? `Installed · ${installed.runtime_version}` : 'Not installed'}
          </span>
          {seiza.runtime_download && !usesOwnRuntime ? (
            <button type="button" className="browse-button" disabled={busy}
              aria-label={runtimeReady ? 'Download ONNX Runtime again' : 'Download ONNX Runtime'}
              onClick={() => download.mutate(['runtime'])}>
              {running && progress?.part === 'runtime' ? 'Downloading…' : 'Download'}
            </button>
          ) : <span />}
          {installed.runtime_problem && installed.runtime_problem !== 'ONNX Runtime is not installed' && (
            <small className="catalog-optional-error">{installed.runtime_problem}</small>
          )}
        </div>
      )}

      {missing.length === 2 && (
        <div className="catalog-actions">
          <button type="button" className="save-button" disabled={busy}
            onClick={() => download.mutate(missing)}>
            {busy ? 'Downloading…' : 'Download ONNX Runtime and the noise model'}
          </button>
        </div>
      )}

      {seiza && installed && canManage && !runtimeInApp && (
        <form className="catalog-install-controls" onSubmit={(event) => {
          event.preventDefault();
          savePath.mutate(shownPath);
        }}>
          <label htmlFor="processing-tools-onnxruntime">ONNX Runtime path</label>
          <input id="processing-tools-onnxruntime" type="text" value={shownPath}
            placeholder={installed.folder ? `Downloaded to ${installed.folder}` : ''}
            onChange={(event) => setPath(event.target.value)} />
          <small>
            Leave empty to use the downloaded ONNX Runtime. To use one you installed, enter its
            library file or the folder that contains it. Restart PSF Guard after you change the
            path of an ONNX Runtime that has already run.
          </small>
          <div className="catalog-actions">
            <button type="submit" className="browse-button"
              disabled={savePath.isPending || shownPath.trim() === savedPath}>
              {savePath.isPending ? 'Saving…' : 'Save path'}
            </button>
          </div>
        </form>
      )}

      {seiza && installed?.both_engines_available && canManage && (
        <label className="review-preference">
          <input
            type="checkbox"
            checked={!!seiza.both_engines}
            disabled={saveEngines.isPending}
            onChange={(event) => saveEngines.mutate(event.target.checked)}
          />
          <span>
            <span className="stack-method-label">Use the GPU and Neural Engine together</span>
            <small>
              Runs the Seiza noise model and sharpen model on both at once, which is faster.
              Bright star cores can differ by about 1% from a run on the GPU alone, and two
              runs can differ slightly from each other. Processing steps that use a model run
              again after you change this. It has no effect while Use the GPU is off.
            </small>
          </span>
        </label>
      )}

      {(download.error || savePath.error || saveEngines.error || stop.error) && (
        <div className="catalog-error" role="alert">
          {(download.error ?? savePath.error ?? saveEngines.error ?? stop.error)?.message}
        </div>
      )}

      {progress && (running || progress.finished_at !== undefined) && (
        <div className={`catalog-progress catalog-progress-${running ? 'downloading' : progress.error ? 'error' : 'complete'}`}
          role="status" aria-live="polite">
          <strong>{progress.message}</strong>
          {running && progress.bytes_total !== undefined && progress.bytes_completed !== undefined && (
            <>
              <progress value={progress.bytes_completed} max={progress.bytes_total} />
              <small>{megabytes(progress.bytes_completed)} of {megabytes(progress.bytes_total)}</small>
            </>
          )}
          {running && (
            <div className="catalog-actions">
              <button type="button" className="browse-button" disabled={stop.isPending}
                onClick={() => stop.mutate()}>
                Stop download
              </button>
            </div>
          )}
        </div>
      )}
    </section>
  );
}
