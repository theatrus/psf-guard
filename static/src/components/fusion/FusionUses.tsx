import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Link } from 'react-router-dom';
import { apiClient } from '../../api/client';
import type { FusionUse } from '../../api/types';
import { useAccess } from '../../auth/access';
import FusedProjectDialog from './FusedProjectDialog';
import { choiceKey, FUSION_KEY, fusedProjectHref } from './fusionKeys';
import './fusion.css';

function useFusionUses(dbId: string, projectId: number, imageId?: number) {
  return useQuery({
    queryKey: [...FUSION_KEY, 'uses', dbId, projectId, imageId ?? null],
    queryFn: () => apiClient.getFusionUses({
      catalog: dbId,
      project_id: projectId,
      ...(imageId === undefined ? {} : { image_id: imageId }),
    }),
    staleTime: 60_000,
  });
}

const filtersOf = (use: FusionUse) => [...new Set(use.stacks.map((stack) => stack.filter))].join(', ');

/** On a project's Stacks page: the fused projects that use its stacks, or
 *  a button that starts one when another rig has the same sky. */
export function ProjectFusion({ dbId, projectId, name }: { dbId: string; projectId: number; name: string }) {
  const { canWrite } = useAccess();
  const [open, setOpen] = useState(false);
  const start = { catalog: dbId, project_id: projectId };
  const { data: uses } = useFusionUses(dbId, projectId);
  const { data: candidates } = useQuery({
    queryKey: [...FUSION_KEY, 'candidates', choiceKey(start)],
    queryFn: () => apiClient.getFusionCandidates(start),
    enabled: canWrite && uses?.length === 0,
    staleTime: 5 * 60_000,
    refetchInterval: false,
  });
  if (uses && uses.length > 0) {
    return (
      <ul className="fusion-uses" aria-label="Fused projects">
        {uses.map((use) => (
          <li key={use.project}>
            Fused with {use.with.join(', ')} in <Link to={fusedProjectHref(use.project)}>{use.name}</Link>
            {use.stacks.length > 0 && `: ${filtersOf(use)}`}
            {use.out_of_date && <span className="fused-state" data-state="out_of_date">Out of date</span>}
          </li>
        ))}
      </ul>
    );
  }
  // A synced copy of this project alone gives nothing to fuse.
  if (!canWrite || !candidates?.some((candidate) => candidate.shared_frames === 0)) return null;
  return (
    <>
      <button type="button" className="header-button" onClick={() => setOpen(true)}>Fuse with other rigs</button>
      {open && <FusedProjectDialog of={{ start, name }} onClose={() => setOpen(false)} />}
    </>
  );
}

/** In a frame's details: the fused stacks it is part of. */
export function FrameFusion({ dbId, projectId, imageId }: { dbId: string; projectId: number; imageId: number }) {
  const { data: uses } = useFusionUses(dbId, projectId, imageId);
  if (!uses?.length) return null;
  return (
    <div className="date-row">
      <span className="date-label">Fused in:</span>
      <span className="date-value">
        {uses.map((use, at) => (
          <span key={use.project}>
            {at > 0 && ', '}
            <Link to={fusedProjectHref(use.project)}>{use.name}</Link>
            {use.with.length > 0 && ` with ${use.with.join(', ')}`}
          </span>
        ))}
      </span>
    </div>
  );
}
