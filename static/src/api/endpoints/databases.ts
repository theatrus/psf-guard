// The list of databases, sync between them, Target Scheduler sync and peers.

import type {
  RemoteImageUploadDirectoryTemplateSource,
  ApiResponse,
  SchedulerSyncRequest,
  SchedulerSyncPreviewListEntry,
  SchedulerSyncPreviewResponse,
  SchedulerSyncResponse,
  DatabaseSummary,
  CreateDatabaseRequest,
  CreateDatabaseResponse,
  AutoImportSettings,
  ScanRules,
  PeerSummary,
  PeerCheck,
  RemoteSyncRequest,
  RemoteSyncResult,
} from '../types';
import { getApi } from '../http';

export const databasesApi = {
  /** List every configured database. */
  getDatabases: async (): Promise<DatabaseSummary[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<DatabaseSummary[]>>('/databases');
    return data.data || [];
  },

  stopTsSync: async (id: string): Promise<void> => {
    const api = await getApi();
    await api.post(`/ts-sync/${encodeURIComponent(id)}/stop`);
  },

  getTsSyncJobs: async (): Promise<import('../tsSyncTypes').TsSyncJob[]> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<import('../tsSyncTypes').TsSyncJob[]>>('/ts-sync');
    return data.data || [];
  },

  importTsDatabase: async (request: { name: string; db_path: string; image_dirs: string[]; slug?: string; connect_source?: boolean; destination_path?: string }): Promise<import('../tsSyncTypes').TsSyncJob> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<import('../tsSyncTypes').TsSyncJob>>('/databases/import-ts', request);
    if (!data.data) throw new Error(data.error || 'Could not start the Target Scheduler import.');
    return data.data;
  },

  /** Register a legacy database. New UI imports create an owned catalog. */
  addDatabase: async (req: {
    name: string;
    db_path: string;
    image_dirs: string[];
    slug?: string;
  }): Promise<DatabaseSummary> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<DatabaseSummary>>('/databases', req);
    if (!data.data) throw new Error(data.error || 'Failed to add database');
    return data.data;
  },

  /** Update an existing database. */
  updateDatabase: async (
    dbId: string,
    req: {
      ts_sync?: import('../tsSyncTypes').TsSyncSettings;
      name?: string;
      slug?: string;
      db_path?: string;
      image_dirs?: string[];
      remote_image_upload?: {
        enabled: boolean;
        image_directory?: string;
        token?: string;
        /** Remove the remote API key; ignored when `token` sets a new one. */
        clear_token?: boolean;
        sync_enabled?: boolean;
        /** Sync for paired PSF Guard servers and the remote API key. */
        peer_sync_enabled?: boolean;
        placement?: 'flat' | 'target_tree';
        directory_template?: string;
        /** `preset`: use `directory_template`; `catalog`: keep the catalog match (any template is ignored). Omit when the layout select was not touched. */
        directory_template_source?: RemoteImageUploadDirectoryTemplateSource;
        rescan_directory_layout?: boolean;
      };
      /** New export directory; empty string clears it. */
      export_dir?: string;
      /** New process directory; empty string clears it. */
      process_dir?: string;
      /** Replace the automatic import settings; the defaults (off) clear them. */
      autoimport?: AutoImportSettings;
      /** Replace the scan rules; rules that change nothing clear them. */
      scan_rules?: ScanRules;
    }
  ): Promise<DatabaseSummary> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<DatabaseSummary>>(
      `/databases/${encodeURIComponent(dbId)}`,
      req
    );
    if (!data.data) throw new Error(data.error || 'Failed to update database');
    return data.data;
  },

  /** Remove a database by slug, with its rig's Director records. */
  removeDatabase: async (dbId: string): Promise<boolean> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<{ removed: boolean }>>(
      `/databases/${encodeURIComponent(dbId)}`
    );
    return data.data?.removed ?? false;
  },

  /** Preview or run a safe scheduler database sync. */
  syncDatabase: async (
    dbId: string,
    req: SchedulerSyncRequest
  ): Promise<SchedulerSyncResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<SchedulerSyncResponse>>(
      `/databases/${encodeURIComponent(dbId)}/sync`,
      req
    );
    if (!data.data) throw new Error(data.error || 'Failed to sync databases');
    return data.data;
  },

  /** Remote PSF Guard peers this instance can sync with. */
  getPeers: async (): Promise<PeerSummary[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<PeerSummary[]>>('/peers');
    return data.data ?? [];
  },

  addPeer: async (req: {
    name: string;
    base_url: string;
    /** The peer's remote API key, for a peer that cannot pair. */
    token?: string;
    /** A pairing code generated on the peer; this server exchanges it for its own credential. */
    pairing_code?: string;
    catalog_id?: string | null;
  }): Promise<PeerSummary> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<PeerSummary>>('/peers', req);
    if (!data.data) throw new Error(data.error || 'Failed to add peer');
    return data.data;
  },

  /** Omit `token` to keep the stored key: the browser never receives it. */
  updatePeer: async (
    peerId: string,
    req: { name: string; base_url: string; token?: string; catalog_id?: string | null }
  ): Promise<PeerSummary> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<PeerSummary>>(
      `/peers/${encodeURIComponent(peerId)}`,
      req
    );
    if (!data.data) throw new Error(data.error || 'Failed to update peer');
    return data.data;
  },

  removePeer: async (peerId: string): Promise<void> => {
    const apiInstance = await getApi();
    await apiInstance.delete(`/peers/${encodeURIComponent(peerId)}`);
  },

  /** Ask a peer who it is. An unreachable peer is a normal answer. */
  checkPeer: async (peerId: string): Promise<PeerCheck> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<PeerCheck>>(
      `/peers/${encodeURIComponent(peerId)}/check`
    );
    if (!data.data) throw new Error(data.error || 'Failed to reach peer');
    return data.data;
  },

  /** Sync one local catalog with a peer over HTTP. Dry run unless told otherwise. */
  syncWithPeer: async (
    dbId: string,
    req: RemoteSyncRequest
  ): Promise<RemoteSyncResult> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<RemoteSyncResult>>(
      `/databases/${encodeURIComponent(dbId)}/sync/remote`,
      req
    );
    if (!data.data) throw new Error(data.error || 'Failed to sync with the peer');
    return data.data;
  },

  /** Create a server-owned dry preview that must be applied by its ID. */
  previewDatabaseSync: async (
    dbId: string,
    req: SchedulerSyncRequest
  ): Promise<SchedulerSyncPreviewResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<SchedulerSyncPreviewResponse>>(
      `/databases/${encodeURIComponent(dbId)}/sync/preview`,
      req
    );
    if (!data.data) throw new Error(data.error || 'Failed to preview database sync');
    return data.data;
  },

  /** Reload one durable preview after the Settings UI closes or reloads. */
  getDatabaseSyncPreview: async (
    dbId: string,
    previewId: string
  ): Promise<SchedulerSyncPreviewResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<SchedulerSyncPreviewResponse>>(
      `/databases/${encodeURIComponent(dbId)}/sync/previews/${encodeURIComponent(previewId)}`
    );
    if (!data.data) throw new Error(data.error || 'Database sync preview not found');
    return data.data;
  },

  /** Mint a one-time pairing code for a catalog. The client exchanges it
   * once at /api/sync/v1/pair for the durable bearer token. */
  issuePairingCode: async (
    dbId: string,
    /** What the code pairs: the N.I.N.A. Sync plugin (the default) or another PSF Guard. */
    kind: 'plugin' | 'peer' = 'plugin'
  ): Promise<{ pairing_token: string; expires_at: number }> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<
      ApiResponse<{ pairing_token: string; expires_at: number }>
    >(`/databases/${encodeURIComponent(dbId)}/pairing-token`, undefined, kind === 'peer' ? { params: { kind } } : undefined);
    if (!data.data) throw new Error(data.error || 'Failed to issue pairing code');
    return data.data;
  },

  /** Revoke one paired client's credential. Other clients keep working. */
  revokePairedClient: async (dbId: string, clientUuid: string): Promise<void> => {
    const apiInstance = await getApi();
    await apiInstance.delete(
      `/databases/${encodeURIComponent(dbId)}/clients/${encodeURIComponent(clientUuid)}`
    );
  },

  /** Every unexpired staged preview for one catalog, including previews a
   * remote client (the N.I.N.A. plugin) parked and never applied. */
  listDatabaseSyncPreviews: async (
    dbId: string
  ): Promise<SchedulerSyncPreviewListEntry[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<SchedulerSyncPreviewListEntry[]>>(
      `/databases/${encodeURIComponent(dbId)}/sync/previews`
    );
    return data.data ?? [];
  },

  /** Re-run one preview's dry run against the catalog as it stands now. */
  refreshDatabaseSyncPreview: async (
    dbId: string,
    previewId: string
  ): Promise<SchedulerSyncPreviewResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<SchedulerSyncPreviewResponse>>(
      `/databases/${encodeURIComponent(dbId)}/sync/previews/${encodeURIComponent(previewId)}/refresh`
    );
    if (!data.data) throw new Error(data.error || 'Failed to refresh database sync preview');
    return data.data;
  },

  deleteDatabaseSyncPreview: async (dbId: string, previewId: string): Promise<void> => {
    const apiInstance = await getApi();
    await apiInstance.delete(
      `/databases/${encodeURIComponent(dbId)}/sync/previews/${encodeURIComponent(previewId)}`
    );
  },

  /** Apply one unexpired server-owned preview. */
  applyDatabaseSyncPreview: async (
    dbId: string,
    previewId: string
  ): Promise<SchedulerSyncResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<SchedulerSyncResponse>>(
      `/databases/${encodeURIComponent(dbId)}/sync/previews/${encodeURIComponent(previewId)}/apply`
    );
    if (!data.data) throw new Error(data.error || 'Failed to apply database sync preview');
    return data.data;
  },

  /**
   * Create a brand-new Target Scheduler database (full upstream schema) and
   * start a background import of the given FITS folders.
   */
  createDatabaseFromImages: async (
    req: CreateDatabaseRequest
  ): Promise<CreateDatabaseResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<CreateDatabaseResponse>>(
      '/databases/create',
      req
    );
    if (!data.data) throw new Error(data.error || 'Failed to create database');
    return data.data;
  },
};
