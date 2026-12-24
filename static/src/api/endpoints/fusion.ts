// Fused projects: projects of several databases whose stacks are fused.

import type {
  ApiResponse,
  FusedProject,
  FusedProjectDraft,
  FusedProjectId,
  FusedProjectSummary,
  FusedProjectView,
  FusedStackId,
  FusionCandidate,
  FusionProposal,
  FusionUse,
  ProjectChoice,
  UpdateFusedProjectRequest,
} from '../types';
import { getApi, withServerUrl } from '../http';

function read<T>(data: ApiResponse<T>, failed: string): T {
  if (data.data == null) throw new Error(data.error || failed);
  return data.data;
}

const stackPath = (id: FusedStackId) => `/api/fusion/stacks/${encodeURIComponent(id)}`;

export const fusionApi = {
  getFusedProjects: async (): Promise<FusedProjectSummary[]> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<FusedProjectSummary[]>>('/fusion/projects');
    return read(data, 'Failed to read the fused projects');
  },

  getFusedProject: async (id: FusedProjectId): Promise<FusedProjectView> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<FusedProjectView>>(`/fusion/projects/${encodeURIComponent(id)}`);
    return read(data, 'Failed to read the fused project');
  },

  /** Projects of other databases that show the same sky as this one. */
  getFusionCandidates: async (of: ProjectChoice): Promise<FusionCandidate[]> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<FusionCandidate[]>>('/fusion/candidates', { params: of });
    return read(data, 'Failed to look for projects of the same sky');
  },

  /** Match the targets of these projects. Nothing is saved. */
  matchProjects: async (projects: ProjectChoice[]): Promise<FusionProposal> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<FusionProposal>>('/fusion/match', { projects });
    return read(data, 'Failed to match the targets');
  },

  createFusedProject: async (draft: FusedProjectDraft): Promise<FusedProject> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<FusedProject>>('/fusion/projects', draft);
    return read(data, 'Failed to save the fused project');
  },

  updateFusedProject: async (id: FusedProjectId, request: UpdateFusedProjectRequest): Promise<FusedProject> => {
    const api = await getApi();
    const { data } = await api.put<ApiResponse<FusedProject>>(`/fusion/projects/${encodeURIComponent(id)}`, request);
    return read(data, 'Failed to save the fused project');
  },

  deleteFusedProject: async (id: FusedProjectId): Promise<void> => {
    const api = await getApi();
    await api.delete(`/fusion/projects/${encodeURIComponent(id)}`);
  },

  /** Fuse every filter that is new or out of date. */
  fuseProject: async (id: FusedProjectId): Promise<void> => {
    const api = await getApi();
    await api.post(`/fusion/projects/${encodeURIComponent(id)}/fuse`);
  },

  stopFusing: async (id: FusedProjectId): Promise<void> => {
    const api = await getApi();
    await api.post(`/fusion/projects/${encodeURIComponent(id)}/stop`);
  },

  /** The fused projects that use a project's stacks, or one of its frames. */
  getFusionUses: async (of: ProjectChoice & { image_id?: number }): Promise<FusionUse[]> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<FusionUse[]>>('/fusion/uses', { params: of });
    return read(data, 'Failed to read where this project is used');
  },

  fusedStackImageUrl: (id: FusedStackId, size: 'screen' | 'original' = 'screen'): string =>
    withServerUrl(`${stackPath(id)}/image?size=${size}`),

  fusedStackFitsUrl: (id: FusedStackId): string => withServerUrl(`${stackPath(id)}/fits`),
};
