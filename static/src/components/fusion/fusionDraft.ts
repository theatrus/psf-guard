import type {
  FusedMemberView,
  FusedProjectDraft,
  FusedTargetDraft,
  FusedTargetId,
  FusionProposal,
  SkyCover,
} from '../../api/types';

/** A target of the form: the target chosen on each rig, in the order of
 *  the form's rigs, or null where the rig has none. */
export interface TargetRow {
  key: number;
  id?: FusedTargetId;
  name: string;
  panel?: number;
  picks: (string | null)[];
}

/** A fused project as the form edits it. */
export interface FusionForm {
  name: string;
  cover: SkyCover;
  mosaic: boolean;
  rigs: FusedMemberView[];
  rows: TargetRow[];
}

const isTargetOf = (rig: FusedMemberView, target: string) => rig.targets.some((own) => own.target === target);
const sameRig = (left: FusedMemberView, right: FusedMemberView) =>
  left.member.catalog === right.member.catalog && left.member.project === right.member.project;

/** The targets of a row on each rig. A target that no rig lists now, as
 *  when its database cannot be read, stays with its database's rig. */
function picksOf(target: FusedTargetDraft, rigs: FusedMemberView[]): (string | null)[] {
  const picks = rigs.map((rig) => target.members
    .find((member) => member.catalog === rig.member.catalog && isTargetOf(rig, member.target))
    ?.target ?? null);
  for (const member of target.members) {
    if (picks.includes(member.target)) continue;
    const rig = rigs.findIndex((entry, at) => entry.member.catalog === member.catalog && picks[at] === null);
    if (rig >= 0) picks[rig] = member.target;
  }
  return picks;
}

export function formOf(draft: FusedProjectDraft, rigs: FusedMemberView[]): FusionForm {
  return {
    name: draft.name,
    cover: draft.cover,
    mosaic: draft.mosaic,
    rigs,
    rows: draft.targets.map((target, key) => ({
      key,
      id: target.id,
      name: target.name,
      panel: target.panel,
      picks: picksOf(target, rigs),
    })),
  };
}

const nextKey = (rows: TargetRow[]) => rows.reduce((next, row) => Math.max(next, row.key + 1), 0);

/** The form with one rig's target chosen for a row. The row that had it
 *  gives it up, since a target is part of one row only. */
export function pick(form: FusionForm, row: number, rig: number, target: string | null): FusionForm {
  return {
    ...form,
    rows: form.rows.map((entry) => ({
      ...entry,
      picks: entry.picks.map((chosen, at) => {
        if (at !== rig) return chosen;
        if (entry.key === row) return target;
        return target !== null && chosen === target ? null : chosen;
      }),
    })),
  };
}

export function addRow(form: FusionForm): FusionForm {
  const key = nextKey(form.rows);
  return { ...form, rows: [...form.rows, { key, name: '', picks: form.rigs.map(() => null) }] };
}

/** The form after its rigs changed. The matches of the rigs that stay are
 *  kept, and a new rig's targets go where the server matched them. With
 *  `except`, so do the targets of the other rigs that no row has, apart
 *  from those with these GUIDs. */
export function withRigs(form: FusionForm, proposal: FusionProposal, except?: ReadonlySet<string>): FusionForm {
  const matched = formOf(proposal.draft, proposal.members);
  const before = matched.rigs.map((rig) => form.rigs.findIndex((old) => sameRig(old, rig)));
  const rows: TargetRow[] = form.rows.map((row) => ({
    ...row,
    picks: before.map((old) => (old < 0 ? null : row.picks[old])),
  }));
  for (const found of matched.rows) {
    const added = found.picks.map((target, rig) => (before[rig] < 0
      || (except && target !== null && !except.has(target)
        && !form.rows.some((row) => row.picks[before[rig]] === target)) ? target : null));
    if (added.every((target) => target === null)) continue;
    const row = rows.find((kept) => kept.picks.some((target, rig) => target !== null && target === found.picks[rig]));
    if (row) row.picks = row.picks.map((target, rig) => target ?? added[rig]);
    else if (form.mosaic || added.filter(Boolean).length > 1) rows.push({ key: nextKey(rows), name: found.name, picks: added });
  }
  return { ...form, rigs: matched.rigs, rows: rows.filter((row) => row.picks.some(Boolean)) };
}

/** What the server saves. A row without any target is left out, and a row
 *  without a name takes the name of its first target. */
export function draftOf(form: FusionForm): FusedProjectDraft {
  const rows = form.rows.filter((row) => row.picks.some(Boolean));
  return {
    name: form.name.trim(),
    cover: form.cover,
    mosaic: form.mosaic,
    members: form.rigs.map((rig) => rig.member),
    targets: rows.map((row, at) => ({
      ...(row.id ? { id: row.id } : {}),
      name: row.name.trim() || firstName(form.rigs, row),
      ...(form.mosaic ? { panel: at + 1 } : {}),
      members: row.picks.flatMap((target, rig) =>
        (target ? [{ catalog: form.rigs[rig].member.catalog, target }] : [])),
    })),
  };
}

function firstName(rigs: FusedMemberView[], row: TargetRow): string {
  const rig = row.picks.findIndex(Boolean);
  return rigs[rig]?.targets.find((target) => target.target === row.picks[rig])?.name ?? '';
}

/** What the form still needs before it can be saved, or null. */
export function formProblem(form: FusionForm): string | null {
  if (!form.name.trim()) return 'Enter a name.';
  if (!form.rows.some((row) => row.picks.some(Boolean))) return 'Choose at least one target.';
  if (!form.mosaic && form.rows.some((row) => row.picks.filter(Boolean).length === 1)) {
    return 'Choose a target on at least two rigs in each row, or remove the row.';
  }
  return null;
}
