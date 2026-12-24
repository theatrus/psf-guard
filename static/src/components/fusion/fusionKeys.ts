import type { QueryClient } from '@tanstack/react-query';
import type { FusionCandidate, ProjectChoice } from '../../api/types';

/** Every fusion query starts with this, so one invalidation reads them all. */
export const FUSION_KEY = ['fusion'] as const;

export const fusedProjectsKey = [...FUSION_KEY, 'projects'] as const;
export const fusedProjectKey = (id: string) => [...FUSION_KEY, 'project', id] as const;

export const refreshFusion = (client: QueryClient) => client.invalidateQueries({ queryKey: FUSION_KEY });

export const choiceKey = (choice: ProjectChoice) => `${choice.catalog}:${choice.project_id}`;

/** A project needs a GUID, and must not hold copies of the same frames. */
export const canFuse = (candidate: FusionCandidate) => !!candidate.project && candidate.shared_frames === 0;

/** The page of a fused project. */
export const fusedProjectHref = (id: string) => `/fused?${new URLSearchParams({ id })}`;
