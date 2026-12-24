import { useQuery } from '@tanstack/react-query';
import { Link } from 'react-router-dom';
import { apiClient } from '../../api/client';
import type { FusedProjectSummary } from '../../api/types';
import { formatIntegration } from '../stacks/integrationTime';
import { fusedProjectHref, fusedProjectsKey } from './fusionKeys';
import './fusion.css';

function stateOf({ job, shown, out_of_date: outOfDate }: FusedProjectSummary) {
  if (job) return { label: job.queued ? 'Waiting' : 'Fusing', tone: 'new' };
  if (!shown) return { label: 'Not fused yet', tone: 'new' };
  return outOfDate ? { label: 'Out of date', tone: 'out_of_date' } : { label: 'Up to date', tone: 'current' };
}

/** The Library's fused projects, narrowed as its projects are. */
export default function FusedProjectsSection({ search, database }: { search: string; database: string | null }) {
  const { data } = useQuery({ queryKey: fusedProjectsKey, queryFn: apiClient.getFusedProjects });
  const wanted = search.trim().toLowerCase();
  const shown = (data ?? []).filter(({ project }) =>
    (!database || project.members.some((member) => member.catalog === database))
    && (!wanted || [project.name, ...project.targets.map((target) => target.name)]
      .some((name) => name.toLowerCase().includes(wanted))));
  if (shown.length === 0) return null;
  return (
    <section className="fused-list" aria-label="Fused projects">
      <h3>Fused projects</h3>
      <ul>
        {shown.map((summary) => {
          const { project } = summary;
          const { label, tone } = stateOf(summary);
          return (
            <li key={project.id}>
              <Link to={fusedProjectHref(project.id)}>
                {summary.shown
                  ? <img src={apiClient.fusedStackImageUrl(summary.shown)} alt="" loading="lazy" />
                  : <span className="fused-list-empty" aria-hidden="true" />}
                <span>
                  <strong>{project.name}</strong>
                  <small>{project.members.map((member) => member.catalog_name).join(' + ')}</small>
                  {summary.filters.length > 0 && (
                    <small>{summary.filters.join(', ')} · {formatIntegration(summary.exposure_seconds)}</small>
                  )}
                </span>
                <span className="fused-state" data-state={tone}>{label}</span>
              </Link>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
