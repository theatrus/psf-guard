import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useNavigate } from 'react-router-dom';
import { apiClient } from '../../api/client';
import type { FusedMemberView, FusedProjectView, ProjectChoice } from '../../api/types';
import Dialog from '../shared/Dialog';
import { canFuse, choiceKey, FUSION_KEY, fusedProjectHref, refreshFusion } from './fusionKeys';
import { draftOf, formOf, formProblem, withRigs, type FusionForm } from './fusionDraft';
import FusionRigChoice from './FusionRigChoice';
import FusedProjectForm from './FusedProjectForm';
import './fusion.css';

interface Props {
  /** The project to fuse with others, or the fused project to change. */
  of: { start: ProjectChoice; name: string } | { fused: FusedProjectView };
  /** The rigs and targets to start from, matched already. A person still
   *  looks them over, and saving also fuses. */
  matched?: FusionForm;
  /** Given by a page that stays open once it is saved. */
  onSaved?: () => void;
  onClose: () => void;
}

/** The projects of the rigs that can be read now. */
const readable = (rigs: FusedMemberView[]): ProjectChoice[] => rigs.flatMap((rig) =>
  (rig.project_id === undefined ? [] : [{ catalog: rig.member.catalog, project_id: rig.project_id }]));

const message = (error: unknown) => (error instanceof Error ? error.message : 'The request failed.');

/** Choose the rigs and match their targets, for a new fused project or one
 *  that exists. */
export default function FusedProjectDialog({ of, matched, onSaved, onClose }: Props) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const fused = 'fused' in of ? of.fused : null;
  const reached = readable(fused?.members ?? []);
  const start = 'start' in of ? of.start : reached[0];
  const startName = 'start' in of
    ? of.name
    : fused?.members.find((rig) => rig.project_id !== undefined)?.member.catalog_name;
  const missing = (fused?.members ?? []).filter((rig) => rig.project_id === undefined);

  const [form, setForm] = useState<FusionForm | null>(() => matched ?? (fused && formOf(fused.project, fused.members)));
  const [choosing, setChoosing] = useState(!fused && !matched);
  const [chosen, setChosen] = useState<Set<string> | null>(
    () => (matched
      ? new Set(readable(matched.rigs).slice(1).map(choiceKey))
      : fused ? new Set(reached.slice(1).map(choiceKey)) : null),
  );
  const candidates = useQuery({
    queryKey: [...FUSION_KEY, 'candidates', start && choiceKey(start)],
    queryFn: () => apiClient.getFusionCandidates(start!),
    enabled: choosing && !!start,
    refetchInterval: false,
  });
  // Until the person changes it: the same project on other rigs, or the
  // only project there is.
  const usable = (candidates.data ?? []).filter(canFuse);
  const picked = chosen ?? new Set(
    usable.filter((candidate) => candidate.same_project || usable.length === 1).map(choiceKey));
  const pickedProjects = (candidates.data ?? []).filter((candidate) => picked.has(choiceKey(candidate)));

  const match = useMutation({
    mutationFn: () => apiClient.matchProjects([
      start!,
      ...pickedProjects.map(({ catalog, project_id }) => ({ catalog, project_id })),
    ]),
    onSuccess: (proposal) => {
      setForm((current) => (current ? withRigs(current, proposal) : formOf(proposal.draft, proposal.members)));
      setChoosing(false);
    },
  });
  const save = useMutation({
    mutationFn: async () => {
      const draft = draftOf(form!);
      const saved = fused
        ? await apiClient.updateFusedProject(fused.project.id, { revision: fused.project.revision, draft })
        : await apiClient.createFusedProject(draft);
      // The page offers Fuse again when this fails.
      if (!fused || matched) await apiClient.fuseProject(saved.id).catch(() => undefined);
      return saved;
    },
    onSuccess: (saved) => {
      void refreshFusion(client);
      onClose();
      if (onSaved) onSaved();
      else if (!fused) void navigate(fusedProjectHref(saved.id));
    },
  });
  const busy = match.isPending || save.isPending;
  const problem = form && formProblem(form);
  const error = choosing ? match.error ?? candidates.error : save.error;

  const footer = choosing ? (
    <>
      <button type="button" className="header-button" onClick={fused ? () => setChoosing(false) : onClose} disabled={busy}>
        {fused ? 'Back' : 'Cancel'}
      </button>
      <button
        type="button"
        className="action-button accept"
        disabled={busy || pickedProjects.length === 0}
        onClick={() => match.mutate()}
      >
        {match.isPending ? 'Matching targets…' : 'Match targets'}
      </button>
    </>
  ) : (
    <>
      {start && (
        <button type="button" className="header-button" onClick={() => setChoosing(true)} disabled={busy}>
          {fused ? 'Change rigs' : 'Back'}
        </button>
      )}
      <button type="button" className="header-button" onClick={onClose} disabled={busy}>Cancel</button>
      <button type="button" className="action-button accept" disabled={busy || !!problem} onClick={() => save.mutate()}>
        {save.isPending ? 'Saving…' : !fused ? 'Create and fuse' : matched ? 'Save and fuse' : 'Save'}
      </button>
    </>
  );

  return (
    <Dialog
      open
      title={fused ? 'Edit fused project' : 'Fuse with other rigs'}
      className="fusion-dialog"
      onClose={() => { if (!busy) onClose(); }}
      footer={footer}
    >
      {choosing ? (
        <>
          <p className="dialog-intro">
            Choose the projects to fuse with {startName}. PSF Guard combines each filter&apos;s stacks into one, and
            changes nothing in the rigs&apos; databases.
          </p>
          {missing.map((rig) => (
            <p key={`${rig.member.catalog}:${rig.member.project}`} className="fusion-hint">
              {rig.member.catalog_name} cannot be read now. <strong>Match targets</strong> takes it out of this project.
            </p>
          ))}
          {candidates.isLoading && <p role="status">Looking for projects of the same sky…</p>}
          {candidates.data?.length === 0 && <p>No other project has a target within 1° of this one.</p>}
          <FusionRigChoice
            candidates={candidates.data ?? []}
            chosen={picked}
            disabled={busy}
            onToggle={(key) => {
              const next = new Set(picked);
              if (!next.delete(key)) next.add(key);
              setChosen(next);
            }}
          />
        </>
      ) : form && (
        <>
          <FusedProjectForm form={form} onChange={setForm} disabled={busy} />
          {problem && <p className="fusion-hint">{problem}</p>}
        </>
      )}
      {error && <p className="fusion-error" role="alert">{message(error)}</p>}
    </Dialog>
  );
}
