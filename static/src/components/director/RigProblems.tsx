import { useAccess } from '../../auth/access';
import type { DirectorRigProblem } from '../../api/directorTypes';
import { openSettings } from '../../utils/settingsIntent';
import { describePairing, describeRigProblem } from './rigReachModel';

/** One reason the server's changes do not reach a rig, with a way to the
 *  pairings when they are the cause. Rendered as `li` in a list, else `div`. */
export function RigProblem({ problem, slug, now, item = false }: { problem: DirectorRigProblem; slug: string | null; now: number; item?: boolean }) {
  const { canWrite } = useAccess();
  const Tag = item ? 'li' : 'div';
  const pairing = problem.kind === 'duplicate_pairing' || problem.kind === 'no_plugin_paired';
  return <Tag className="director-error" data-testid="rig-problem">
    {describeRigProblem(problem, now)}
    {problem.kind === 'duplicate_pairing' && <span className="director-muted"> {problem.clients.map(client => describePairing(client, now)).join(' · ')}</span>}
    {canWrite && slug && pairing && <> <button type="button" className="director-link-button" onClick={() => openSettings('rigs', { databaseId: slug, field: 'plugins' })}>Open Rig setup</button></>}
  </Tag>;
}
