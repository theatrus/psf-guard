import { useEffect, useRef, useState, type Ref } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../api/client';
import { openSettings } from '../utils/settingsIntent';
import type {
  AstrometryResourceCapability,
  CatalogInstallPreset,
} from '../api/types';

const PRESETS: Array<{
  value: CatalogInstallPreset;
  label: string;
  description: string;
}> = [
  {
    value: 'blind_deep',
    label: 'Blind solving (recommended)',
    description: 'Deep Gaia stars, blind index, objects, minor bodies, and transients.',
  },
  {
    value: 'solver_lite',
    label: 'Compact hinted solving',
    description: 'Tycho-2 stars and overlays for systems with reliable coordinates.',
  },
  {
    value: 'solver_gaia',
    label: 'Dense hinted solving',
    description: 'A denser Gaia catalog for narrow or crowded fields; no blind index.',
  },
  {
    value: 'blind_deep_gaia20',
    label: 'Deepest blind solving',
    description: 'G≤20 Gaia data plus the blind index. This adds about 9 GB.',
  },
];

const RESOURCE_LABELS: Array<[string, string]> = [
  ['objects', 'Objects and outlines'],
  ['stars', 'Plate-solving stars'],
  ['blind_index', 'Blind-solve index'],
  ['star_identifiers', 'Star identifiers'],
  ['transients', 'Transient objects'],
  ['minor_bodies', 'Minor bodies'],
];

function formatBytes(bytes?: number): string {
  if (bytes === undefined) return '';
  if (bytes < 1024) return `${bytes} B`;
  const units = ['KiB', 'MiB', 'GiB', 'TiB'];
  let value = bytes / 1024;
  let unit = units[0];
  for (let index = 1; index < units.length && value >= 1024; index += 1) {
    value /= 1024;
    unit = units[index];
  }
  return `${value >= 10 ? value.toFixed(0) : value.toFixed(1)} ${unit}`;
}

function resourceDetail(resource: AstrometryResourceCapability): string {
  if (resource.status === 'available') {
    return [resource.format, formatBytes(resource.size_bytes)].filter(Boolean).join(' · ');
  }
  return resource.error || resource.status.replace('_', ' ');
}

/** Where a view sends a person to install Gaia colors. */
export const GAIA_COLORS_FIELD = 'gaia_photometry';

/** One optional catalog: what it is for, whether it is installed, and a
 *  button that installs or updates it. */
function OptionalCatalog({
  id,
  name,
  about,
  resource,
  installing,
  busy,
  onInstall,
  buttonRef,
}: {
  id: string;
  name: string;
  about: string;
  resource?: AstrometryResourceCapability;
  installing: boolean;
  busy: boolean;
  onInstall: () => void;
  buttonRef?: Ref<HTMLButtonElement>;
}) {
  const installed = resource?.status === 'available';
  return (
    <section className="catalog-optional" aria-labelledby={id}>
      <div>
        <strong id={id}>{name}</strong>
        <small>{about}</small>
      </div>
      <span className="catalog-optional-state" data-installed={installed ? 'true' : 'false'}>
        {installed
          ? `Installed${resource?.size_bytes ? ` · ${formatBytes(resource.size_bytes)}` : ''}`
          : installing ? 'Installing…' : 'Not installed'}
      </span>
      <button
        ref={buttonRef}
        type="button"
        className="browse-button"
        aria-label={installed ? `Update ${name}` : `Install ${name}`}
        onClick={onInstall}
        disabled={busy}
      >
        {installing ? 'Installing…' : installed ? 'Update' : 'Install'}
      </button>
      {resource?.status === 'invalid' && resource.error && (
        <small className="catalog-optional-error">{resource.error}</small>
      )}
    </section>
  );
}

export default function SeizaCatalogControls({
  focus = null,
}: {
  /** The item to bring into view on open: `gaia_photometry` when a color
   *  card sent the person here to install Gaia colors. */
  focus?: string | null;
} = {}) {
  const queryClient = useQueryClient();
  const [preset, setPreset] = useState<CatalogInstallPreset>('blind_deep');
  const gaiaInstall = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (focus !== GAIA_COLORS_FIELD) return;
    gaiaInstall.current?.scrollIntoView?.({ block: 'center' });
    gaiaInstall.current?.focus();
  }, [focus]);
  const capabilities = useQuery({
    queryKey: ['astrometry', 'capabilities'],
    queryFn: apiClient.getAstrometryCapabilities,
  });
  const installStatus = useQuery({
    queryKey: ['astrometry', 'catalog-install'],
    queryFn: apiClient.getCatalogInstallStatus,
    refetchInterval: (query) => (query.state.data?.progress.running ? 1000 : false),
    refetchIntervalInBackground: true,
  });
  const install = useMutation({
    mutationFn: apiClient.installCatalogs,
    onSuccess: (status) => {
      queryClient.setQueryData(['astrometry', 'catalog-install'], status);
    },
  });
  const validation = useMutation({
    mutationFn: apiClient.validateAstrometryCatalogs,
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['astrometry', 'capabilities'] });
    },
  });

  const running = installStatus.data?.progress.running ?? false;
  const wasRunning = useRef(false);
  useEffect(() => {
    if (wasRunning.current && !running) {
      queryClient.invalidateQueries({ queryKey: ['astrometry', 'capabilities'] });
    }
    wasRunning.current = running;
  }, [queryClient, running]);

  const progress = installStatus.data?.progress;
  const selectedPreset = PRESETS.find((candidate) => candidate.value === preset)!;
  const resources = capabilities.data?.resources;
  const busy = running || install.isPending || validation.isPending;

  return (
    <section className="settings-section catalog-settings" aria-labelledby="seiza-catalog-title">
      <div className="catalog-heading">
        <div>
          <h3 id="seiza-catalog-title">Seiza Catalogs</h3>
          <p>
            Install the sky data used for object and star labels, overlays, and plate solving.
            Downloads are verified, cached, and safe to retry.
          </p>
        </div>
        {capabilities.data && (
          <div className="catalog-feature-summary" aria-label="Catalog feature status">
            <span className={capabilities.data.features.object_association ? 'ready' : ''}>
              {capabilities.data.features.object_association ? '✓' : '○'} Overlays
            </span>
            <span className={capabilities.data.features.hinted_solve ? 'ready' : ''}>
              {capabilities.data.features.hinted_solve ? '✓' : '○'} Hinted solve
            </span>
            <span className={capabilities.data.features.blind_solve ? 'ready' : ''}>
              {capabilities.data.features.blind_solve ? '✓' : '○'} Blind solve
            </span>
            <span className={capabilities.data.features.color_calibration ? 'ready' : ''}>
              {capabilities.data.features.color_calibration ? '✓' : '○'} Color calibration
            </span>
          </div>
        )}
      </div>

      <p className="catalog-footnote">
        Seiza&apos;s noise model and ONNX Runtime are in Processing tools.{' '}
        <button type="button" className="link-button" onClick={() => openSettings('processing-tools')}>
          Open Processing tools
        </button>
      </p>

      {capabilities.isError && (
        <div className="catalog-error">
          Could not inspect catalogs: {capabilities.error.message}
        </div>
      )}

      {resources && (
        <div className="catalog-resource-grid">
          {RESOURCE_LABELS.map(([key, label]) => {
            const resource = resources[key as keyof typeof resources];
            // A server older than the Gaia colors resource reports none.
            if (!resource) return null;
            return (
              <div className="catalog-resource" key={key}>
                <span
                  className={`catalog-status-dot catalog-status-${resource.status}`}
                  aria-hidden="true"
                />
                <span>
                  <strong>{label}</strong>
                  <small>{resourceDetail(resource)}</small>
                </span>
              </div>
            );
          })}
        </div>
      )}

      <OptionalCatalog
        id="gaia-colors-title"
        name="Gaia colors"
        about="Star colors for color calibration · about 480 MB"
        resource={resources?.gaia_photometry}
        installing={running && progress?.preset === 'gaia_photometry'}
        busy={busy}
        onInstall={() => install.mutate('gaia_photometry')}
        buttonRef={gaiaInstall}
      />
      {/* A server older than the spectra catalog does not report it. */}
      {resources?.gaia_spectra && (
        <OptionalCatalog
          id="gaia-spectra-title"
          name="Gaia spectra"
          about={
            'Star spectra for color calibration through filter and sensor curves: stars to'
            + ' magnitude 13 are predicted from their own spectra rather than as black bodies'
            + ' · about 720 MB'
          }
          resource={resources.gaia_spectra}
          installing={running && progress?.preset === 'gaia_spectra'}
          busy={busy}
          onInstall={() => install.mutate('gaia_spectra')}
        />
      )}

      <div className="catalog-install-controls">
        <label htmlFor="catalog-preset">Catalog package</label>
        <select
          id="catalog-preset"
          value={preset}
          onChange={(event) => setPreset(event.target.value as CatalogInstallPreset)}
          disabled={running || install.isPending || validation.isPending}
        >
          {PRESETS.map((candidate) => (
            <option key={candidate.value} value={candidate.value}>
              {candidate.label}
            </option>
          ))}
        </select>
        <small>{selectedPreset.description}</small>
        <div className="catalog-actions">
          <button
            className="save-button"
            onClick={() => install.mutate(preset)}
            disabled={running || install.isPending || validation.isPending}
          >
            {running || install.isPending ? 'Installing…' : 'Install / update catalogs'}
          </button>
          <button
            className="browse-button"
            onClick={() => validation.mutate()}
            disabled={running || install.isPending || validation.isPending}
          >
            {validation.isPending ? 'Validating…' : 'Validate installed files'}
          </button>
        </div>
      </div>

      {progress && progress.phase !== 'idle' && (
        <div
          className={`catalog-progress catalog-progress-${progress.phase}`}
          role="status"
          aria-live="polite"
        >
          <strong>{progress.message}</strong>
          {progress.running && progress.files_total > 0 && (
            <span>
              {progress.files_completed}/{progress.files_total} files
            </span>
          )}
          {progress.bytes_total !== undefined && progress.bytes_completed !== undefined && (
            <>
              <progress value={progress.bytes_completed} max={progress.bytes_total} />
              <small>
                {formatBytes(progress.bytes_completed)} of {formatBytes(progress.bytes_total)}
                {progress.written_bytes !== undefined &&
                  progress.written_bytes !== progress.bytes_completed &&
                  ` · ${formatBytes(progress.written_bytes)} written`}
              </small>
            </>
          )}
          {progress.output_dir && <code>{progress.output_dir}</code>}
        </div>
      )}

      {install.isError && (
        <div className="catalog-error">Could not start installation: {install.error.message}</div>
      )}

      {validation.data && (
        <div className={validation.data.all_configured_valid ? 'catalog-valid' : 'catalog-error'}>
          {validation.data.all_configured_valid
            ? 'All configured catalog files passed validation.'
            : 'Some catalog files are missing or invalid. See the status above.'}
        </div>
      )}
      {validation.isError && (
        <div className="catalog-error">Validation failed: {validation.error.message}</div>
      )}

      <p className="catalog-footnote">
        Packages are additive. PSF Guard keeps existing catalog files and uses the deepest
        compatible star catalog it finds.
      </p>
    </section>
  );
}
