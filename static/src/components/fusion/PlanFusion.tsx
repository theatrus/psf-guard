import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Link } from 'react-router-dom';
import { apiClient } from '../../api/client';
import type { FusedProjectView, LeftOutTarget, ProjectChoice, ProjectsTogether } from '../../api/types';
import { useAccess } from '../../auth/access';
import { listNames } from '../director/listNames';
import { formatIntegration } from '../stacks/integrationTime';
import FusedPill from './FusedPill';
import FusedProjectDialog from './FusedProjectDialog';
import { fusedStateOf, rigNames } from './fusedProjects';
import { formOf, withRigs, type FusionForm } from './fusionDraft';
import { choiceKey, FUSION_KEY, fusedProjectHref, refreshFusion } from './fusionKeys';
import './fusion.css';

const WORKING_MS = 2_000;
const IDLE_MS = 30_000;

function useTogether(projects: ProjectChoice[]) {
  return useQuery({
    queryKey: [...FUSION_KEY, 'together', projects.map(choiceKey).join(',')],
    queryFn: () => apiClient.getProjectsTogether(projects),
    enabled: projects.length > 0,
    refetchInterval: (query) => (query.state.data?.fused.some((fused) => fused.job) ? WORKING_MS : IDLE_MS),
  });
}

/** What the fused project lacks: what a person left out of it on purpose,
 *  or what they did not. */
function lackingOf({ left_out: leftOut, left_out_targets: targets }: ProjectsTogether, dismissed: boolean) {
  return {
    rigs: leftOut.filter((rig) => rig.dismissed === dismissed),
    targets: targets.filter((target) => target.dismissed === dismissed),
  };
}
type Lacking = ReturnType<typeof lackingOf>;

const isEmpty = ({ rigs, targets }: Lacking) => rigs.length === 0 && targets.length === 0;

/** In the plan's summary: its fused projects, or a button to the rigs when
 *  a fused project lacks something that nobody left out on purpose. */
export function PlanFusionPill({ projects, onRigs }: { projects: ProjectChoice[]; onRigs: () => void }) {
  const { data } = useTogether(projects);
  if (!data || data.fused.length === 0) return null;
  if (isEmpty(lackingOf(data, false))) return <FusedPill fused={data.fused} />;
  return (
    <button
      type="button"
      className="fused-state fused-pill"
      data-state="out_of_date"
      title={`The fused project ${data.fused[0].project.name} does not have all of this plan's rigs and targets`}
      onClick={onRigs}
    >
      Fused · Incomplete
    </button>
  );
}

const targetText = (target: LeftOutTarget) => `${target.name} (${listNames(target.rigs)})`;
const lackingText = ({ rigs, targets }: Lacking) =>
  listNames([...rigs.map((rig) => rig.catalog_name), ...targets.map(targetText)]);

type Opened = { of: { fused: FusedProjectView } | { start: ProjectChoice; name: string }; matched: FusionForm };

/** On the plan's Rigs tab: the fused projects of its rigs' stacks, what they
 *  lack, and a button that fuses the rigs when none does yet. */
export default function PlanFusion({ projects, name, mosaic }: {
  /** The plan's project on each rig that has one. */
  projects: ProjectChoice[];
  name: string;
  /** Whether the plan has several panels, which its rigs may share out. */
  mosaic: boolean;
}) {
  const { canWrite } = useAccess();
  const client = useQueryClient();
  const { data } = useTogether(projects);
  const [opened, setOpened] = useState<Opened | null>(null);
  const open = useMutation({
    // Adds what was left out on purpose, or what was not. The others stay
    // unselected in the form.
    mutationFn: async (dismissed: boolean): Promise<Opened> => {
      const { fused } = data!;
      const others = lackingOf(data!, !dismissed).targets.flatMap((target) => target.sources);
      const added = lackingOf(data!, dismissed).rigs.map(({ catalog, project_id }) => ({ catalog, project_id }));
      if (fused.length === 0) {
        const proposal = await apiClient.matchProjects(added, mosaic);
        return {
          of: { start: added[0], name },
          matched: { ...formOf(proposal.draft, proposal.members), name },
        };
      }
      const view = await apiClient.getFusedProject(fused[0].project.id);
      const away = view.members.find((rig) => rig.project_id === undefined);
      if (away) throw new Error(`${away.member.catalog_name} cannot be read now, so nothing can be added.`);
      const reached = view.members.map((rig) => ({ catalog: rig.member.catalog, project_id: rig.project_id! }));
      const proposal = await apiClient.matchProjects([...reached, ...added], view.project.mosaic);
      return {
        of: { fused: view },
        matched: withRigs(
          formOf(view.project, view.members), proposal, new Set(others.map((source) => source.guid))),
      };
    },
    onSuccess: setOpened,
  });
  const dismiss = useMutation({
    mutationFn: ({ rigs, targets }: Lacking) => apiClient.dismissLeftOut(data!.fused[0].project.id, [
      ...rigs.map(({ catalog, guid }) => ({ catalog, guid })),
      ...targets.flatMap((target) => target.sources),
    ]),
    onSuccess: () => refreshFusion(client),
  });
  if (!data) return null;
  const { fused } = data;
  const lacking = lackingOf(data, false);
  const dismissed = lackingOf(data, true);
  if (fused.length === 0 && (!canWrite || lacking.rigs.length === 0)) return null;
  const busy = open.isPending || dismiss.isPending;
  const error = open.error ?? dismiss.error;
  const add = (which: boolean) => {
    dismiss.reset();
    open.mutate(which);
  };
  const addButton = (which: boolean) => (
    <button type="button" className="header-button" disabled={busy} onClick={() => add(which)}>
      {open.isPending && open.variables === which ? 'Matching targets…' : 'Add to fused project…'}
    </button>
  );
  return (
    <section className="plan-fusion" aria-labelledby="plan-fusion-heading">
      <h3 id="plan-fusion-heading" className="director-section-heading">
        {fused.length > 1 ? 'Fused projects' : 'Fused project'}
      </h3>
      {fused.length > 0 && (
        <ul className="fusion-uses">
          {fused.map((summary) => {
            const { label, tone } = fusedStateOf(summary);
            return (
              <li key={summary.project.id}>
                <Link to={fusedProjectHref(summary.project.id)}>{summary.project.name}</Link>
                {' '}{rigNames(summary.project).join(' + ')}
                {summary.filters.length > 0 && ` · ${summary.filters.join(', ')} · ${formatIntegration(summary.exposure_seconds)}`}
                <span className="fused-state" data-state={tone}>{label}</span>
              </li>
            );
          })}
        </ul>
      )}
      {fused.length > 0 && !isEmpty(lacking) && (
        <p className="plan-fusion-lacking" role="status">
          {fused.length > 1 ? fused[0].project.name : 'The fused project'} does not have {lackingText(lacking)} yet.
          {canWrite && addButton(false)}
          {canWrite && (
            <button
              type="button"
              className="header-button"
              title="Leave these out of the fused project"
              disabled={busy}
              onClick={() => {
                open.reset();
                dismiss.mutate(lacking);
              }}
            >
              Dismiss
            </button>
          )}
        </p>
      )}
      {fused.length > 0 && !isEmpty(dismissed) && (
        <p>
          Left out on purpose: {lackingText(dismissed)}.
          {canWrite && addButton(true)}
        </p>
      )}
      {fused.length === 0 && (
        <p>
          Combine each filter&apos;s stacks from {lackingText(lacking)} into one.
          <button type="button" className="header-button" disabled={busy} onClick={() => add(false)}>
            {open.isPending ? 'Matching targets…' : 'Fuse these rigs…'}
          </button>
        </p>
      )}
      {error && <p className="fusion-error" role="alert">{error.message}</p>}
      {opened && (
        <FusedProjectDialog
          of={opened.of}
          matched={opened.matched}
          onSaved={() => setOpened(null)}
          onClose={() => setOpened(null)}
        />
      )}
    </section>
  );
}
