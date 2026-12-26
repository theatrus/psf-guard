import { Link } from 'react-router-dom';
import { apiClient } from '../../api/client';
import { formatIntegration } from '../stacks/integrationTime';
import { fusedMatches, fusedStateOf, rigNames, useFusedProjects } from './fusedProjects';
import { fusedProjectHref } from './fusionKeys';
import './fusion.css';

/** The Library's fused projects, narrowed as its projects are. */
export default function FusedProjectsSection({ search, database }: { search: string; database: string | null }) {
  const { data } = useFusedProjects();
  const shown = (data ?? []).filter((summary) =>
    (!database || summary.project.members.some((member) => member.catalog === database))
    && fusedMatches(summary, search));
  if (shown.length === 0) return null;
  return (
    <section className="fused-list" aria-label="Fused projects">
      <h3>Fused projects</h3>
      <ul>
        {shown.map((summary) => {
          const { project } = summary;
          const { label, tone } = fusedStateOf(summary);
          return (
            <li key={project.id}>
              <Link to={fusedProjectHref(project.id)}>
                {summary.shown
                  ? <img src={apiClient.fusedStackImageUrl(summary.shown)} alt="" loading="lazy" />
                  : <span className="fused-list-empty" aria-hidden="true" />}
                <span>
                  <strong>{project.name}</strong>
                  <small>{rigNames(project).join(' + ')}</small>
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
