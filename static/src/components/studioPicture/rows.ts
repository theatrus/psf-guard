import type { GenerationProgress, StudioTreeRow } from '../../api/types';

/** Whether a row is the head of an input's group: the row that folds it. */
export function isInputHead(row: StudioTreeRow): boolean {
  return typeof row.row === 'object' && row.row !== null && 'input' in row.row;
}

/** Whether a row is a layer, which is shown or hidden; a step is on or off. */
export function isLayerRow(row: StudioTreeRow): boolean {
  return typeof row.row === 'object' && row.row !== null && 'layer' in row.row;
}

// Queued and waiting are different: a queued picture has its place in the
// job line, and a waiting one needs the channel stacks first.
const STAGES: Record<NonNullable<GenerationProgress['stage']>, string> = {
  queued: 'Queued',
  waiting_for_channels: 'Waiting for the channel stacks',
  preparing: 'Preparing the picture',
  running_tools: 'Running tools',
  rendering: 'Rendering',
};

/** What the server is doing for a render or an export, in a few words. */
export function stageWords(status: GenerationProgress | undefined): string {
  if (!status?.stage) return '';
  const words = status.detail ? `${STAGES[status.stage]}: ${status.detail}` : STAGES[status.stage];
  return status.percent !== undefined ? `${words}, ${status.percent}%` : words;
}

/** The address of a picture's page: the database, the project and target
 *  the list was scoped to, the picture, and the revision when one is
 *  named. */
export function studioPicturePath(
  search: URLSearchParams | string,
  documentId: string,
  revision?: number,
): string {
  const params = new URLSearchParams(search);
  // The picture's own state starts fresh on its page.
  params.delete('row');
  if (revision === undefined) params.delete('revision');
  else params.set('revision', String(revision));
  return `/studio-picture/${encodeURIComponent(documentId)}?${params}`;
}
