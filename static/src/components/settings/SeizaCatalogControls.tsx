import { useEffect, useRef, useState, type Ref } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import { openSettings } from '../../utils/settingsIntent';
import type {
  AstrometryResourceCapability,
  CatalogInstallPreset,
} from '../../api/types';
import { formatBytes } from '../../utils/byteSize';

const PRESETS: Array<{
  value: CatalogInstallPreset;
  label: string;
  description: string;
}> = [
  {
    value: 'gaia_dr4_smaller',
    label: 'Gaia DR4, smaller set (recommended)',
    description:
      'Gaia DR4 stars to magnitude 13 with their blind index, star colors and star distances,'
      + ' plus objects, minor bodies, and transients. About 2 GB. A narrow field holds few'
      + ' stars this bright, so it needs the bigger set.',
  },
  {
    value: 'gaia_dr4_bigger',
    label: 'Gaia DR4, bigger set',
    description:
      'Gaia DR4 stars to magnitude 17 with their blind index, star colors and star distances,'
      + ' plus objects, minor bodies, and transients. About 18 GB. The star colors are'
      + ' 11.6 GB of that and install last.',
  },
  {
    value: 'gaia_dr4_deepest',
    label: 'Gaia DR4 stars to magnitude 20',
    description:
      'The deepest star catalog for plate solving, for the whole sky, with its blind index.'
      + ' About 12 GB. It holds no star colors or distances, so install a Gaia DR4 set as well.',
  },
  {
    value: 'blind_deep',
    label: 'Gaia DR3 blind solving',
    description:
      'Gaia DR3 stars to magnitude 17, blind index, objects, minor bodies, and transients.'
      + ' About 3.5 GB.',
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
    label: 'Gaia DR3 deepest blind solving',
    description: 'Gaia DR3 stars to magnitude 20 plus the blind index. This adds about 9 GB.',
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
  fromSet = false,
}: {
  id: string;
  name: string;
  about: string;
  resource?: AstrometryResourceCapability;
  installing: boolean;
  busy: boolean;
  onInstall: () => void;
  buttonRef?: Ref<HTMLButtonElement>;
  /** The file in use came with a Gaia DR4 set, so the button installs
   *  this item's own Gaia DR3 catalog beside it rather than updating it. */
  fromSet?: boolean;
}) {
  const installed = resource?.status === 'available';
  const size = resource?.size_bytes ? ` · ${formatBytes(resource.size_bytes)}` : '';
  return (
    <section className="catalog-optional" aria-labelledby={id}>
      <div>
        <strong id={id}>{name}</strong>
        <small>{about}</small>
      </div>
      <span className="catalog-optional-state" data-installed={installed ? 'true' : 'false'}>
        {installing && fromSet
          ? 'Installing…'
          : installed
            ? `${fromSet ? 'Installed with a Gaia DR4 set' : 'Installed'}${size}`
            : installing ? 'Installing…' : 'Not installed'}
      </span>
      <button
        ref={buttonRef}
        type="button"
        className="browse-button"
        aria-label={
          fromSet ? `Install ${name} from Gaia DR3` : installed ? `Update ${name}` : `Install ${name}`
        }
        onClick={onInstall}
        disabled={busy}
      >
        {installing ? 'Installing…' : fromSet ? 'Install Gaia DR3' : installed ? 'Update' : 'Install'}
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
  const [preset, setPreset] = useState<CatalogInstallPreset>('gaia_dr4_smaller');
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
        about={
          'Gaia DR3 star colors for color calibration · about 480 MB. A Gaia DR4 set has its'
          + ' own star colors. With the smaller set, install these as well: color calibration'
          + ' then measures fainter stars.'
        }
        resource={resources?.gaia_photometry}
        installing={running && progress?.preset === 'gaia_photometry'}
        busy={busy}
        onInstall={() => install.mutate('gaia_photometry')}
        buttonRef={gaiaInstall}
        fromSet={
          resources?.gaia_photometry?.status === 'available'
          && /(^|[\\/])gaia-dr4\.bin$/.test(resources.gaia_photometry.path ?? '')
        }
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
        Packages are additive: PSF Guard keeps existing catalog files. It reads the Gaia DR4
        stars to magnitude 20 first, then a Gaia DR4 set, then Gaia DR3 catalogs.
      </p>
    </section>
  );
}
