import type { FusedChannelState, FusedSourceView, FusionJob } from '../../api/types';
import { formatIntegration } from '../stacks/integrationTime';

export const STATE_LABELS: Record<FusedChannelState, string> = {
  new: 'Not fused yet',
  current: 'Up to date',
  out_of_date: 'Out of date',
  kept: 'Kept as it was',
};

/** What the work is doing, or what it waits for. */
export function jobText(job: FusionJob): string {
  if (job.stopping) return 'Stopping…';
  if (job.waiting_for) return `Waiting for ${job.waiting_for}`;
  if (job.queued) return 'Waiting for another fused project to finish';
  return job.doing;
}

/** What a rig's stack is made of, and what it adds to a fused stack. */
export function sourceText(source: FusedSourceView): string {
  const { part } = source;
  return [
    part ? `${Math.round(part.share * 100)}% of the stack` : null,
    `${source.frames} ${source.frames === 1 ? 'frame' : 'frames'}`,
    formatIntegration(source.exposure_seconds),
    part?.star_width_arcsec !== undefined ? `stars ${part.star_width_arcsec.toFixed(1)}″ wide` : null,
    part ? `${part.scale_arcsec.toFixed(2)}″/px` : null,
    part && part.nights.length > 0 ? `${part.nights.length} ${part.nights.length === 1 ? 'night' : 'nights'}` : null,
    // Rounding hides a sliver at the edge.
    part && part.missing >= 0.005 ? `covers ${Math.round((1 - part.missing) * 100)}% of the picture` : null,
  ].filter(Boolean).join(' · ');
}

/** "Rig · Refractor · Panel 2": the rig, its telescope when it has several, its panel. */
export function sourceName(source: FusedSourceView): string {
  return [
    source.telescope && source.telescope !== source.catalog_name
      ? `${source.catalog_name} (${source.telescope})`
      : source.catalog_name,
    source.panel !== undefined ? `Panel ${source.panel}` : null,
  ].filter(Boolean).join(' · ');
}

/** Where a rig's own stacks or lights of a source are shown. */
export function sourceHref(source: FusedSourceView, view: 'stacks' | 'grid'): string | null {
  if (source.project_id === undefined) return null;
  const search = new URLSearchParams({ db: source.catalog, project: String(source.project_id) });
  if (source.target_id !== undefined) search.set('target', String(source.target_id));
  if (view === 'grid') search.set('filter', encodeURIComponent(source.filter));
  return `/${view}?${search}`;
}
