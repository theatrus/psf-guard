import type { RcAstroProcessing, StackLinearStarSeparation } from '../../api/types';
import StackRcAstroControls from './StackRcAstroControls';
import StackFitsDownload from './StackFitsDownload';

const defaultSeparation: RcAstroProcessing = { steps: [{ tool: 'sxt', parameters: {} }] };
const separationCategories = ['star_removal'] as const;
const outputParameters = ['stars', 'difference', 'unscreen'] as const;

/** Managed linear SXT: parameters are editable; the Stars policy controls its use. */
export default function StackStarSeparationControls({ label, config, result, disabled, onChange }: {
  label: string;
  config: RcAstroProcessing | null | undefined;
  result?: StackLinearStarSeparation | null;
  disabled: boolean;
  onChange: (config: RcAstroProcessing | null) => void;
}) {
  return <section className="stack-color-channel-tools">
    <StackRcAstroControls label={`${label} separation`} heading="Star separation" required
      config={config ?? defaultSeparation} result={result ?? undefined} disabled={disabled}
      categories={separationCategories} excludedParameters={outputParameters} onChange={onChange} />
    <p className="processing-setups-hint">Runs on linear data before stretching and keeps both the starless image and stars. Unscreen Stars stays off.
      Changing these settings runs this branch again. Stretch, palette and star-reduction edits reuse the cached linear outputs.</p>
    {result && <div className="stack-fits-downloads">
      <StackFitsDownload href={result.fits_url}>linear {label} starless FITS</StackFitsDownload>
      {result.stars_fits_url && <StackFitsDownload href={result.stars_fits_url}>linear {label} stars FITS</StackFitsDownload>}
    </div>}
  </section>;
}
