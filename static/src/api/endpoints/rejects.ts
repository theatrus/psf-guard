// Removing rejected frames and restoring removed ones.

import type { ApiResponse } from '../types';
import { dbPath, getApi } from '../http';

export const rejectsApi = {
  /** Where the catalog's reject removal job stands, with the latest
   *  preview and outcome. */
  getRejectRemoval: async (dbId: string): Promise<import('../types').RejectRemovalStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<import('../types').RejectRemovalStatus>>(
      dbPath(dbId, '/rejects/removal'));
    if (!data.data) throw new Error(data.error || 'Failed to read reject removal');
    return data.data;
  },

  /** Start working out what removing old rejects would take; changes
   *  nothing. Answers with the job's status. */
  previewRejectRemoval: async (dbId: string, minAgeDays: number): Promise<import('../types').RejectRemovalStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<import('../types').RejectRemovalStatus>>(
      dbPath(dbId, '/rejects/removal/preview'), { min_age_days: minAgeDays });
    if (!data.data) throw new Error(data.error || 'Failed to preview removing rejects');
    return data.data;
  },

  /** Start removing what the preview showed. A removal that finds the
   *  rejects changed removes nothing and leaves the new preview. */
  applyRejectRemoval: async (dbId: string, minAgeDays: number, digest: string, retentionDays: number): Promise<import('../types').RejectRemovalStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<import('../types').RejectRemovalStatus>>(
      dbPath(dbId, '/rejects/removal/apply'), { min_age_days: minAgeDays, digest, retention_days: retentionDays });
    if (!data.data) throw new Error(data.error || 'Failed to remove rejects');
    return data.data;
  },

  /** Stop the reject removal job between frames. */
  stopRejectRemoval: async (dbId: string): Promise<import('../types').RejectRemovalStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<import('../types').RejectRemovalStatus>>(
      dbPath(dbId, '/rejects/removal/stop'));
    if (!data.data) throw new Error(data.error || 'Failed to stop reject removal');
    return data.data;
  },

  getRemovedRejects: async (dbId: string): Promise<import('../types').RemovedRejects> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<import('../types').RemovedRejects>>(dbPath(dbId, '/rejects/removed'));
    if (!data.data) throw new Error(data.error || 'Failed to list removed rejects');
    return data.data;
  },

  /** Start bringing a removal batch back. Answers with the job's status. */
  restoreRemovedRejects: async (dbId: string, batchId: string): Promise<import('../types').RejectRemovalStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<import('../types').RejectRemovalStatus>>(
      dbPath(dbId, '/rejects/removed/restore'), { batch_id: batchId });
    if (!data.data) throw new Error(data.error || 'Failed to restore removed rejects');
    return data.data;
  },

  /** Forget the saved rows of one emptied removal batch; markers stay. */
  purgeRemovedRejects: async (dbId: string, batchId: string): Promise<import('../types').RejectPurgeReport> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<import('../types').RejectPurgeReport>>(
      dbPath(dbId, '/rejects/removed/purge'), { batch_id: batchId });
    if (!data.data) throw new Error(data.error || 'Failed to purge removed rejects');
    return data.data;
  },

  /** Start deleting the files of removals past their retention. Answers
   *  with the job's status. */
  emptyRejectTrash: async (dbId: string): Promise<import('../types').RejectRemovalStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<import('../types').RejectRemovalStatus>>(dbPath(dbId, '/rejects/trash/empty'));
    if (!data.data) throw new Error(data.error || 'Failed to empty the trash');
    return data.data;
  },
};
