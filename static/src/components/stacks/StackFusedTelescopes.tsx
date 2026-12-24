import type { FusedTelescope, StackFusion } from '../../api/types';
import { formatIntegration } from './integrationTime';

/** What one telescope adds to a fused stack: its share, frames, exposure and
 *  star width, as far as they are known. */
function contribution(telescope: FusedTelescope): string {
  const parts = [
    telescope.share != null ? `${Math.round(telescope.share * 100)}% of the stack` : null,
    telescope.accepted_frames > 0
      ? `${telescope.accepted_frames} frames`
      : `${telescope.image_ids.length} lights`,
    telescope.total_exposure_seconds > 0 ? formatIntegration(telescope.total_exposure_seconds) : null,
    telescope.star_width_arcsec != null ? `stars ${telescope.star_width_arcsec.toFixed(1)}″ wide` : null,
    // Rounding hides a sliver at the edge.
    telescope.missing != null && telescope.missing >= 0.005
      ? `covers ${Math.round((1 - telescope.missing) * 100)}% of the picture`
      : null,
  ];
  return parts.filter(Boolean).join(' · ');
}

/** The telescopes whose stacks a channel's stack is fused from, each with
 *  what it adds and its own stack to download. */
export default function StackFusedTelescopes({ fusion }: { fusion: StackFusion }) {
  const fused = fusion.telescopes.every((telescope) => telescope.share != null);
  return (
    <details className="stack-fused-telescopes" open={fusion.notes.length > 0}>
      <summary>
        {fused ? 'Fused from' : 'Fusing'} {fusion.telescopes.length} telescopes&apos; stacks
      </summary>
      <ul>
        {fusion.telescopes.map((telescope) => (
          <li key={telescope.label}>
            <span>
              <strong>{telescope.label}</strong>
              <small>{contribution(telescope)}</small>
            </span>
            {telescope.fits_url && (
              <a
                className="stack-preview-card-action"
                href={telescope.fits_url}
                download
                title={`Download the linear FITS of the ${telescope.label} stack`}
                aria-label={`Download the linear FITS of the ${telescope.label} stack`}
              >
                FITS
              </a>
            )}
          </li>
        ))}
      </ul>
      {fusion.notes.map((note) => <p key={note}>{note}</p>)}
    </details>
  );
}
