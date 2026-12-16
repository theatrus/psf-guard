// Imports, exports, AstroBin exports and stacking runs in another program.

import type {
  AstroBinDetail,
  ApiResponse,
  ExportLayout,
  WbppOptions,
  WbppRunStatus,
  StartWbppRunRequest,
  AstroBinExport,
  AstroBinFilterEntry,
  AstroBinFilterMap,
  ImportRequest,
  ImportStatus,
  AutoImportStatus,
  CalibratedCopies,
  WbppActivity,
} from '../types';
import { dbPath, getApi, withServerUrl } from '../http';

export interface AstroBinExportParams {
  project_id?: number;
  target_id?: number;
  include_pending?: boolean;
  detail?: AstroBinDetail;
}

const astroBinQuery = (params: AstroBinExportParams): Record<string, string> => {
  const query: Record<string, string> = {};
  if (params.project_id !== undefined) query.project_id = String(params.project_id);
  if (params.target_id !== undefined) query.target_id = String(params.target_id);
  if (params.include_pending) query.include_pending = 'true';
  if (params.detail && params.detail !== 'essentials') query.detail = params.detail;
  return query;
};

export const transferApi = {
  /** Stack a project or target with WBPP on the server. Management-gated server-side. */
  startWbppRun: async (dbId: string, request: StartWbppRunRequest): Promise<WbppRunStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<WbppRunStatus>>(
      dbPath(dbId, '/wbpp/runs'),
      request
    );
    if (!data.data) throw new Error(data.error || 'Failed to start the WBPP run');
    return data.data;
  },

  getWbppRun: async (dbId: string): Promise<WbppRunStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<WbppRunStatus>>(
      dbPath(dbId, '/wbpp/runs/current')
    );
    if (!data.data) throw new Error(data.error || 'Failed to read the WBPP run');
    return data.data;
  },

  cancelWbppRun: async (dbId: string): Promise<WbppRunStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<WbppRunStatus>>(
      dbPath(dbId, '/wbpp/runs/current')
    );
    if (!data.data) throw new Error(data.error || 'Failed to stop the WBPP run');
    return data.data;
  },

  /** Clear a finished run from view; its folder stays on disk. */
  dismissWbppRun: async (dbId: string): Promise<WbppRunStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<WbppRunStatus>>(
      dbPath(dbId, '/wbpp/runs/current/dismiss')
    );
    if (!data.data) throw new Error(data.error || 'Failed to dismiss the WBPP run');
    return data.data;
  },

  /** Take a waiting run out of the line. */
  removeQueuedWbppRun: async (dbId: string, queueId: string): Promise<WbppRunStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<WbppRunStatus>>(
      dbPath(dbId, `/wbpp/runs/queue/${encodeURIComponent(queueId)}`)
    );
    if (!data.data) throw new Error(data.error || 'Failed to remove the queued run');
    return data.data;
  },

  /** Save the finished run's masters to `<process_dir>/<folder>/master/`. */
  publishWbppRun: async (dbId: string, folder: string): Promise<WbppRunStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<WbppRunStatus>>(
      dbPath(dbId, '/wbpp/runs/current/publish'),
      { folder }
    );
    if (!data.data) throw new Error(data.error || 'Failed to save the masters');
    return data.data;
  },

  /** Absolute URL of a file the current WBPP run wrote, by its path below the run folder. */
  wbppRunFileUrl: (dbId: string, path: string): string =>
    withServerUrl(
      `/api${dbPath(dbId, '/wbpp/runs/current/files/')}${path
        .split('/')
        .map(encodeURIComponent)
        .join('/')}`
    ),

  /** The catalog's own filter map: what each filter name meant on its rig, and when. */
  getAstroBinFilters: async (dbId: string): Promise<AstroBinFilterMap> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<AstroBinFilterMap>>(
      dbPath(dbId, '/astrobin/filters')
    );
    if (!data.data) throw new Error(data.error || 'Failed to read the AstroBin filter map');
    return data.data;
  },

  /** Replaces the catalog's whole filter map. Management-gated server-side. */
  updateAstroBinFilters: async (
    dbId: string,
    entries: AstroBinFilterEntry[]
  ): Promise<AstroBinFilterMap> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<AstroBinFilterMap>>(
      dbPath(dbId, '/astrobin/filters'),
      { entries }
    );
    if (!data.data) throw new Error(data.error || 'Failed to save the AstroBin filter map');
    return data.data;
  },

  /** The AstroBin acquisition rows for one target or project, with the CSV they render to. */
  getAstroBinExport: async (dbId: string, params: AstroBinExportParams): Promise<AstroBinExport> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<AstroBinExport>>(
      dbPath(dbId, '/astrobin-export'),
      { params: astroBinQuery(params) }
    );
    if (!data.data) throw new Error(data.error || 'Failed to build the AstroBin export');
    return data.data;
  },

  /** Absolute URL for the AstroBin CSV download. */
  astroBinCsvUrl: (dbId: string, params: AstroBinExportParams): string => {
    const qs = new URLSearchParams(astroBinQuery(params)).toString();
    return withServerUrl(`/api${dbPath(dbId, '/astrobin-export.csv')}${qs ? `?${qs}` : ''}`);
  },

  /** Start a background FITS import into an existing database. */
  startImport: async (dbId: string, req: ImportRequest): Promise<ImportStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<ImportStatus>>(
      dbPath(dbId, '/import'),
      req
    );
    if (!data.data) throw new Error(data.error || 'Failed to start import');
    return data.data;
  },

  /** The configured image roots and two levels of their subdirectories. */
  getImportFolders: async (dbId: string): Promise<import('../types').ImportFolder[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<import('../types').ImportFolder[]>>(
      dbPath(dbId, '/import/folders')
    );
    if (!data.data) throw new Error(data.error || 'Failed to list import folders');
    return data.data;
  },

  /** Import job progress (poll ~1s while running). */
  getImportStatus: async (dbId: string): Promise<ImportStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ImportStatus>>(dbPath(dbId, '/import'));
    if (!data.data) throw new Error('Failed to get import status');
    return data.data;
  },

  /** The automatic import's settings, schedule, and last run. */
  getAutoImportStatus: async (dbId: string): Promise<AutoImportStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<AutoImportStatus>>(
      dbPath(dbId, '/autoimport')
    );
    if (!data.data) throw new Error(data.error || 'Failed to read automatic import status');
    return data.data;
  },

  /** Run the automatic import now, with its configured scope. */
  runAutoImport: async (dbId: string): Promise<ImportStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<ImportStatus>>(
      dbPath(dbId, '/autoimport/run')
    );
    if (!data.data) throw new Error(data.error || 'Failed to start the import');
    return data.data;
  },

  /** Stop the database's export before its next file. The files placed
   *  stay, and the next export skips them. */
  stopServerExport: async (dbId: string): Promise<void> => {
    const apiInstance = await getApi();
    await apiInstance.post(dbPath(dbId, '/export/server/stop'));
  },

  /** Stop the database's import or import preview. An import that is
   *  writing rolls back. */
  stopImport: async (dbId: string): Promise<void> => {
    const apiInstance = await getApi();
    await apiInstance.post(dbPath(dbId, '/import/stop'));
  },

  /** Absolute URL for the streaming light and calibration export zip. */
  exportDownloadUrl: (
    dbId: string,
    params: {
      project_id?: number;
      target_id?: number;
      include_pending?: boolean;
      exclude_calibration?: boolean;
      layout?: ExportLayout;
      /** `reference` downloads only the WBPP runner scripts, which name the frames where they are. */
      placement?: import('../types').ExportPlacement;
      local_root?: string;
      remote_root?: string;
      /** The WBPP settings the runner passes; sent only with the WBPP layout. */
      wbpp?: WbppOptions;
    }
  ): string => {
    const query = new URLSearchParams();
    if (params.project_id !== undefined) query.set('project_id', String(params.project_id));
    if (params.target_id !== undefined) query.set('target_id', String(params.target_id));
    if (params.include_pending) query.set('include_pending', 'true');
    if (params.exclude_calibration) query.set('exclude_calibration', 'true');
    if (params.layout && params.layout !== 'standard') query.set('layout', params.layout);
    if (params.layout === 'wbpp' && params.wbpp) {
      query.set('wbpp_quality', params.wbpp.quality);
      query.set('wbpp_fast_integration', params.wbpp.fast_integration);
      query.set('wbpp_drizzle', params.wbpp.drizzle);
      if (params.wbpp.autocrop !== undefined) query.set('wbpp_autocrop', String(params.wbpp.autocrop));
      if (params.wbpp.rejection) query.set('wbpp_rejection', params.wbpp.rejection);
    }
    if (params.placement === 'reference') {
      query.set('placement', 'reference');
      if (params.local_root) query.set('local_root', params.local_root);
      if (params.remote_root) query.set('remote_root', params.remote_root);
    }
    const qs = query.toString();
    return withServerUrl(`/api${dbPath(dbId, '/export')}${qs ? `?${qs}` : ''}`);
  },

  /**
   * Run the folder export on the server's own filesystem (desktop mode:
   * server and user share a machine). Hardlinks by default, falling back to
   * copy. Management-gated server-side.
   */
  exportLocal: async (
    dbId: string,
    req: {
      dest: string;
      project_id?: number;
      target_id?: number;
      include_pending?: boolean;
      exclude_calibration?: boolean;
      filter_name?: string;
      layout?: ExportLayout;
      link?: boolean;
      placement?: import('../types').ExportPlacement;
      local_root?: string;
      remote_root?: string;
      dry_run?: boolean;
    }
  ): Promise<import('../types').ExportSummary> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<import('../types').ExportSummary>>(
      dbPath(dbId, '/export/local'),
      req
    );
    if (!data.data) throw new Error(data.error || 'Failed to export');
    return data.data;
  },

  /**
   * Start the background export into the server's configured export
   * directory. Reflinks where the filesystem supports it, copies elsewhere.
   * Only offered when the database reports an `export_directory`.
   */
  startServerExport: async (
    dbId: string,
    req: {
      project_id?: number;
      target_id?: number;
      include_pending?: boolean;
      exclude_calibration?: boolean;
      filter_name?: string;
      layout?: ExportLayout;
      subdirectory?: string;
      scope_label?: string;
      placement?: import('../types').ExportPlacement;
      local_root?: string;
      remote_root?: string;
    }
  ): Promise<import('../types').ExportStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<import('../types').ExportStatus>>(
      dbPath(dbId, '/export/server'),
      req
    );
    if (!data.data) throw new Error(data.error || 'Failed to start the export');
    return data.data;
  },

  getServerExportStatus: async (dbId: string): Promise<import('../types').ExportStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<import('../types').ExportStatus>>(
      dbPath(dbId, '/export/server')
    );
    if (!data.data) throw new Error(data.error || 'Failed to read export progress');
    return data.data;
  },

  getWbppActivity: async (): Promise<WbppActivity> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<WbppActivity>>('/wbpp/activity');
    return data.data ?? { running: [], queued: [] };
  },

  /** Move a waiting WBPP run to `position` in the line (0 is next). */
  moveQueuedWbppRun: async (queueId: string, position: number): Promise<WbppActivity> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<WbppActivity>>(
      `/wbpp/queue/${encodeURIComponent(queueId)}/move`,
      { position }
    );
    if (!data.data) throw new Error(data.error || 'Failed to move the queued run');
    return data.data;
  },

  /** Whether this database pairs calibrated copies, and how many it has. */
  getCalibratedCopies: async (dbId: string): Promise<CalibratedCopies> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<CalibratedCopies>>(
      dbPath(dbId, '/calibrated-copies')
    );
    if (!data.data) throw new Error(data.error || 'Failed to read the calibrated copies');
    return data.data;
  },

  /** Change either setting; a field left out keeps its value. */
  updateCalibratedCopies: async (
    dbId: string,
    settings: { pair?: boolean; scan_calibrated?: boolean }
  ): Promise<CalibratedCopies> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<CalibratedCopies>>(
      dbPath(dbId, '/calibrated-copies'),
      settings
    );
    if (!data.data) throw new Error(data.error || 'Failed to save the setting');
    return data.data;
  },
};
