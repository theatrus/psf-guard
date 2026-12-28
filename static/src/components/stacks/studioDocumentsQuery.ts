import { useQuery } from '@tanstack/react-query';
import { apiClient } from '../../api/client';

export const studioDocumentsKey = (dbId: string, projectId: number) => ['studioDocuments', dbId, projectId] as const;

/** The PSF Studio pictures saved to a project. */
export function useStudioDocuments(dbId: string, projectId: number, enabled = true) {
  return useQuery({
    queryKey: studioDocumentsKey(dbId, projectId),
    queryFn: () => apiClient.getStudioDocuments(dbId, projectId),
    enabled,
  });
}
