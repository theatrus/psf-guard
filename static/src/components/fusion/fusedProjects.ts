import { useQuery } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import type { FusedProject, FusedProjectSummary } from '../../api/types';
import { fusedProjectsKey } from './fusionKeys';

/** Every fused project of the server. */
export function useFusedProjects() {
  return useQuery({ queryKey: fusedProjectsKey, queryFn: apiClient.getFusedProjects });
}

/** What a fused project's stacks stand at, and the tone it is shown in. */
export function fusedStateOf({ job, shown, out_of_date: outOfDate }: FusedProjectSummary) {
  if (job) return { label: job.queued ? 'Waiting' : 'Fusing', tone: 'new' };
  if (!shown) return { label: 'Not fused yet', tone: 'new' };
  return outOfDate ? { label: 'Out of date', tone: 'out_of_date' } : { label: 'Up to date', tone: 'current' };
}

export const rigNames = (project: FusedProject) => project.members.map((member) => member.catalog_name);

/** A project of a database, by the GUID a fused project knows it by. */
export interface GuidedProject {
  db_id: string;
  guid?: string | null;
}

/** The fused projects that use any of these projects. */
export function fusedWith(fused: FusedProjectSummary[] | undefined, projects: GuidedProject[]): FusedProjectSummary[] {
  return (fused ?? []).filter(({ project }) => project.members.some((member) =>
    projects.some(({ db_id: dbId, guid }) =>
      member.catalog === dbId && !!guid && member.project.toLowerCase() === guid.toLowerCase())));
}

/** Whether a fused project has this text in its name, a target's name or a
 *  rig's. Any project has an empty text. */
export function fusedMatches({ project }: FusedProjectSummary, search: string): boolean {
  const wanted = search.trim().toLowerCase();
  return !wanted || [project.name, ...project.targets.map((target) => target.name), ...rigNames(project)]
    .some((name) => name.toLowerCase().includes(wanted));
}
