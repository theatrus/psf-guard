// A catalog's caches, paused jobs, GUIDs, duplicate rows and file organization.

import type { SyncLatestAction } from '../directorTypes';
import type {
  GuidFillReport,
  GuidReport,
  ImportedCopiesMerge,
  ImportedCopiesReport,
  RenamedLightsMerged,
  RenamedLightsReport,
  ApiResponse,
  OrganizationOperation,
  OrganizationPreview,
  OrganizationResult,
  OrganizationDestinations,
  FileCheckResponse,
  DirectoryTreeResponse,
  CacheRefreshProgress,
  PausableJob,
} from '../types';
import { dbPath, getApi } from '../http';

export const catalogApi = {
  /** The plugins' recent actions on a database, newest first. */
  getPluginHistory: async (dbId: string, limit = 50): Promise<SyncLatestAction[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<SyncLatestAction[]>>(dbPath(dbId, '/plugin-history'), { params: { limit } });
    if (!data.data) throw new Error(data.error || 'Failed to read plugin history');
    return data.data;
  },

  /** Target Scheduler rows its own migration left without a GUID. */
  getMissingGuids: async (dbId: string): Promise<GuidReport> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<GuidReport>>(dbPath(dbId, '/guids'));
    if (!data.data) throw new Error(data.error || 'Failed to count missing GUIDs');
    return data.data;
  },

  /** Copy the database beside itself, then give every such row a GUID. Management-gated server-side. */
  fillMissingGuids: async (dbId: string): Promise<GuidFillReport> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<GuidFillReport>>(dbPath(dbId, '/guids/fill'));
    if (!data.data) throw new Error(data.error || 'Failed to fill missing GUIDs');
    return data.data;
  },

  /** Lights catalogued twice because their file was renamed after it was imported. */
  getRenamedLights: async (dbId: string): Promise<RenamedLightsReport> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<RenamedLightsReport>>(dbPath(dbId, '/renamed-lights'));
    if (!data.data) throw new Error(data.error || 'Failed to check for renamed lights');
    return data.data;
  },

  /** Copy the database beside itself, then fold each second light into the first. */
  mergeRenamedLights: async (dbId: string): Promise<RenamedLightsMerged> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<RenamedLightsMerged>>(dbPath(dbId, '/renamed-lights/merge'));
    if (!data.data) throw new Error(data.error || 'Failed to merge renamed lights');
    return data.data;
  },

  /** Lights an import catalogued beside Target Scheduler's records of the same files. */
  getImportedCopies: async (dbId: string): Promise<ImportedCopiesReport> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ImportedCopiesReport>>(dbPath(dbId, '/imported-copies'));
    if (!data.data) throw new Error(data.error || 'Failed to check for imported copies');
    return data.data;
  },

  /** Merge as previewed; a changed database answers with a new preview. */
  mergeImportedCopies: async (dbId: string, digest: string): Promise<ImportedCopiesMerge> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<ImportedCopiesMerge>>(dbPath(dbId, '/imported-copies/merge'), { digest });
    if (!data.data) throw new Error(data.error || 'Failed to merge imported copies');
    return data.data;
  },

  /** Pause one of the database's automatic jobs until Resume or until the
   *  server restarts. Resolves to false when it was paused already. */
  pauseJob: async (dbId: string, job: PausableJob): Promise<boolean> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<boolean>>(dbPath(dbId, `/jobs/${job}/pause`));
    if (data.data == null) throw new Error(data.error || 'Failed to pause the job');
    return data.data;
  },

  /** Resume a paused job; the work it held starts. Resolves to false when
   *  it was not paused. */
  resumeJob: async (dbId: string, job: PausableJob): Promise<boolean> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<boolean>>(dbPath(dbId, `/jobs/${job}/resume`));
    if (data.data == null) throw new Error(data.error || 'Failed to resume the job');
    return data.data;
  },

  getOrganizationDestinations: async (dbId: string): Promise<OrganizationDestinations> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<OrganizationDestinations>>(
      dbPath(dbId, '/organization/destinations'),
    );
    if (!data.data) throw new Error(data.error || 'Could not load destinations');
    return data.data;
  },

  previewOrganization: async (
    dbId: string,
    operation: OrganizationOperation,
  ): Promise<OrganizationPreview> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<OrganizationPreview>>(
      dbPath(dbId, '/organization/preview'), operation,
    );
    if (!data.data) throw new Error(data.error || 'Could not preview the change');
    return data.data;
  },

  applyOrganization: async (
    dbId: string,
    operation: OrganizationOperation,
    expectedFingerprint: string,
  ): Promise<OrganizationResult> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<OrganizationResult>>(
      dbPath(dbId, '/organization/apply'),
      { operation, expected_fingerprint: expectedFingerprint },
    );
    if (!data.data) throw new Error(data.error || 'Could not apply the change');
    return data.data;
  },

  // ── Per-DB ────────────────────────────────────────────────────────────────

  refreshFileCache: async (dbId: string): Promise<FileCheckResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<FileCheckResponse>>(
      dbPath(dbId, '/refresh-cache')
    );
    if (!data.data) throw new Error('Failed to refresh cache');
    return data.data;
  },

  refreshDirectoryCache: async (dbId: string): Promise<DirectoryTreeResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<DirectoryTreeResponse>>(
      dbPath(dbId, '/refresh-directory-cache')
    );
    if (!data.data) throw new Error('Failed to refresh directory cache');
    return data.data;
  },

  getCacheProgress: async (dbId: string): Promise<CacheRefreshProgress> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<CacheRefreshProgress>>(
      dbPath(dbId, '/cache-progress')
    );
    if (!data.data) throw new Error('Failed to get cache progress');
    return data.data;
  },
};
