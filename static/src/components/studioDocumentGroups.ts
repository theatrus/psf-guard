import type { StudioDocumentSummary } from '../api/types';

/** The pictures of one target, or the pictures no target of the project has. */
export interface PictureGroup {
  key: string;
  /** The target's name. `null` for pictures of no target of this project. */
  target: string | null;
  documents: StudioDocumentSummary[];
}

/**
 * The pictures grouped by target, in the project's target order, each
 * group's newest save first. Pictures of no listed target come last.
 */
export function groupByTarget(
  documents: StudioDocumentSummary[],
  targets: { id: number; name: string }[],
): PictureGroup[] {
  const newestFirst = (list: StudioDocumentSummary[]) =>
    [...list].sort((left, right) => right.saved_at - left.saved_at);
  const groups: PictureGroup[] = [];
  const listed = new Set<string>();
  for (const target of targets) {
    const own = documents.filter((document) => document.target_id === target.id);
    if (own.length === 0) continue;
    own.forEach((document) => listed.add(document.id));
    groups.push({ key: `target-${target.id}`, target: target.name, documents: newestFirst(own) });
  }
  const others = documents.filter((document) => !listed.has(document.id));
  if (others.length > 0) groups.push({ key: 'no-target', target: null, documents: newestFirst(others) });
  return groups;
}
