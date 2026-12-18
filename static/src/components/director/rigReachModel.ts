import type { DirectorPairedClient, DirectorRigProblem, DirectorRigReach } from '../../api/directorTypes';
import { formatAge } from './dashboardModel';

const PLUGIN: Record<'sync' | 'director', string> = { sync: 'Sync plugin', director: 'Director plugin' };

const since = (at: number | null, now: number) => at == null ? 'yet' : `for ${formatAge(now - at).replace(/ ago$/, '')}`;

/** A pairing in a few words: when it was made, and its last call. */
export function describePairing(client: DirectorPairedClient, now: number): string {
  const paired = `paired ${new Date(client.paired_at_ms).toLocaleDateString()}`;
  if (client.last_contact_ms == null) return `${paired}, no calls`;
  return `${paired}, last call ${formatAge(now - client.last_contact_ms)}${client.version ? ` (${client.version})` : ''}`;
}

/** What keeps the server's changes from a rig, and what to do about it. */
export function describeRigProblem(problem: DirectorRigProblem, now: number): string {
  switch (problem.kind) {
    case 'planning_not_pulled':
      return `The Sync plugin sends captures but has not pulled planning ${since(problem.planning_pulled_ms, now)}`
        + (problem.changes_waiting ? ', so N.I.N.A. does not have the latest plan changes.' : '.')
        + ' Click Pull planning in the Sync plugin, or add the Pull PSF Guard Planning instruction to the sequence.';
    case 'program_not_pulled':
      return problem.active_from === 'target_scheduler'
        ? `The Director plugin has not pulled its program ${since(problem.program_pulled_ms, now)}, and the Sync plugin still calls: Target Scheduler picks the targets. Check the Director plugin in N.I.N.A.`
        : `The Director plugin calls in but has not pulled its program ${since(problem.program_pulled_ms, now)}. Check the Director plugin in N.I.N.A.`;
    case 'duplicate_pairing':
      return `The ${PLUGIN[problem.plugin]} is paired ${problem.clients.length} times as ${problem.name}. Remove the pairings it no longer uses in Rig setup.`;
    case 'no_plugin_paired':
      return 'No plugin is paired, so this rig sends no captures and gets no planning. Pair the Sync plugin in Rig setup.';
  }
}

/** A key for a problem, stable while the problem lasts. */
export function rigProblemKey(problem: DirectorRigProblem): string {
  return problem.kind === 'duplicate_pairing' ? `${problem.kind}:${problem.plugin}:${problem.name}` : problem.kind;
}

/** When the rig's Sync plugin last pulled and sent, for a rig's history. */
export function describeReach(reach: DirectorRigReach, now: number): string | null {
  const parts = [
    reach.planning_pulled_ms != null && `planning pulled ${formatAge(now - reach.planning_pulled_ms)}`,
    reach.grades_pulled_ms != null && `grades pulled ${formatAge(now - reach.grades_pulled_ms)}`,
    reach.merged_ms != null && `captures sent ${formatAge(now - reach.merged_ms)}`,
    reach.scheduling_applied_ms != null && `rig scheduling applied ${formatAge(now - reach.scheduling_applied_ms)}`,
  ].filter((part): part is string => !!part);
  if (parts.length === 0) return null;
  const text = parts.join(', ');
  return text.charAt(0).toUpperCase() + text.slice(1);
}
