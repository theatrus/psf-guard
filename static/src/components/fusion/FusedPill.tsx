import { Link } from 'react-router-dom';
import type { FusedProjectSummary } from '../../api/types';
import { fusedStateOf, rigNames } from './fusedProjects';
import { fusedProjectHref } from './fusionKeys';
import './fusion.css';

/** On a project's row: a link to each fused project that uses it, with what
 *  its stacks stand at when they are not up to date. */
export default function FusedPill({ fused }: { fused: FusedProjectSummary[] }) {
  return fused.map((summary) => {
    const { project } = summary;
    const { label, tone } = fusedStateOf(summary);
    return (
      <Link
        key={project.id}
        to={fusedProjectHref(project.id)}
        className="fused-state fused-pill"
        data-state={tone}
        aria-label={`Fused project ${project.name}: ${label}`}
        title={`Fused project ${project.name}: ${rigNames(project).join(' + ')}. ${label}.`}
      >
        {tone === 'current' ? 'Fused' : summary.job || !summary.shown ? label : `Fused · ${label}`}
      </Link>
    );
  });
}
