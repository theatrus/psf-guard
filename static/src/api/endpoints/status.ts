// What the server reports about itself and the work it is running.

import type { ApiResponse, ServerInfo, UpdateNoticeStatus, JobsResponse } from '../types';
import { getApi } from '../http';

export const statusApi = {
  getServerInfo: async (): Promise<ServerInfo> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ServerInfo>>('/info');
    if (!data.data) throw new Error('Failed to get server info');
    return data.data;
  },

  getUpdateNotice: async (): Promise<UpdateNoticeStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<UpdateNoticeStatus>>('/update-notice');
    if (!data.data) throw new Error('Failed to get update notice');
    return data.data;
  },

  /** Stop a preview under way. The request that started it fails with a
   *  conflict. */
  stopPreview: async (preview: import('../types').PreviewKind, key: string): Promise<void> => {
    const api = await getApi();
    await api.post(`/previews/${preview}/${encodeURIComponent(key)}/stop`);
  },

  /** Every running, queued and waiting job on the server, as the header lists them. */
  getJobs: async (): Promise<JobsResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<JobsResponse>>('/jobs');
    return data.data ?? { jobs: [], databases: [] };
  },
};
