import { useState } from 'react';
import { useMutation, useQuery } from '@tanstack/react-query';
import { Link } from 'react-router-dom';
import { apiClient } from '../../api/client';
import type { FusedProjectView, LeftOutTarget, ProjectChoice } from '../../api/types';
import { useAccess } from '../../auth/access';
import { listNames } from '../director/listNames';
import { formatIntegration } from '../stacks/integrationTime';
import FusedPill from './FusedPill';
import FusedProjectDialog from './FusedProjectDialog';
import { fusedStateOf, rigNames } from './fusedProjects';
import { formOf, withRigs, type FusionForm } from './fusionDraft';
import { choiceKey, FUSION_KEY, fusedProjectHref } from './fusionKeys';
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

/** In the plan's summary: its fused projects, or a button to the rigs when
 *  a fused project lacks something of the plan. */
export function PlanFusionPill({ projects, onRigs }: { projects: ProjectChoice[]; onRigs: () => void }) {
  const { data } = useTogether(projects);
  if (!data || data.fused.length === 0) return null;
  if (data.left_out.length === 0 && data.left_out_targets.length === 0) return <FusedPill fused={data.fused} />;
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
  const { data } = useTogether(projects);
  const [opened, setOpened] = useState<Opened | null>(null);
  const open = useMutation({
    mutationFn: async (): Promise<Opened> => {
      const { fused, left_out: leftOut } = data!;
      const added = leftOut.map(({ catalog, project_id }) => ({ catalog, project_id }));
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
        matched: withRigs(formOf(view.project, view.members), proposal, true),
      };
    },
    onSuccess: setOpened,
  });
  if (!data) return null;
  const { fused, left_out: leftOut, left_out_targets: targets } = data;
  const lacking = [...leftOut.map((rig) => rig.catalog_name), ...targets.map(targetText)];
  if (fused.length === 0 && (!canWrite || leftOut.length === 0)) return null;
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
      {fused.length > 0 && lacking.length > 0 && (
        <p className="plan-fusion-lacking" role="status">
          {fused.length > 1 ? fused[0].project.name : 'The fused project'} does not have {listNames(lacking)} yet.
          {canWrite && (
            <button type="button" className="header-button" disabled={open.isPending} onClick={() => open.mutate()}>
              {open.isPending ? 'Matching targets…' : 'Add to fused project…'}
            </button>
          )}
        </p>
      )}
      {fused.length === 0 && (
        <p>
          Combine each filter&apos;s stacks from {listNames(lacking)} into one.
          <button type="button" className="header-button" disabled={open.isPending} onClick={() => open.mutate()}>
            {open.isPending ? 'Matching targets…' : 'Fuse these rigs…'}
          </button>
        </p>
      )}
      {open.error && <p className="fusion-error" role="alert">{open.error.message}</p>}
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
