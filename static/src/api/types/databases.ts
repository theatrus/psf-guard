// Types for the list of databases, sync between them and peers.

import type { AutoImportSettings, ImportJobProgress } from './common';

/** One configured database, returned by /api/databases. */
export interface DatabaseSummary {
  ts_sync?: import('../tsSyncTypes').TsSyncSettings;
  id: string;
  name: string;
  database_path: string;
  image_directories: string[];
  remote_image_upload: RemoteImageUploadSummary;
  /**
   * Operator-configured server-side export destination. When present the
   * UI offers a server export that runs without database management.
   */
  export_directory?: string;
  /** Where this rig's finished work lives; a WBPP run's masters can be saved below it. */
  process_directory?: string;
  /** Automatic import of new frames, when turned on. */
  autoimport?: AutoImportSettings;
  /** What every import from the image folders leaves out, when set. */
  scan_rules?: ScanRules;
}

/**
 * What every import from a database's image folders leaves out. Patterns
 * match paths relative to the image folder; one with no `/` matches a file
 * or folder name at any depth.
 */
export interface ScanRules {
  exclude: string[];
  /** When any are set, only files matching one, or inside a folder matching one, are read. */
  include: string[];
  /** A frame with no IMAGETYP is left out instead of taken for a light. */
  lights_must_say_light: boolean;
  /** A light with no OBJECT is left out instead of becoming "Unknown Target". */
  require_object: boolean;
  /** Lights shorter than this, or of unknown length, are left out. */
  min_exposure_seconds?: number | null;
  /** Attach a light whose name matches no target to a target within 0.5°. On by default. */
  match_by_position: boolean;
}

export const DEFAULT_SCAN_RULES: ScanRules = {
  exclude: [],
  include: [],
  lights_must_say_light: false,
  require_object: false,
  min_exposure_seconds: null,
  match_by_position: true,
};

/** A client's last Sync request, with what its plugin reported. */
export interface SyncContactSummary {
  /** Unix seconds. */
  at: number;
  /** Absent from Sync plugins older than the version header, and from PSF Guard. */
  version?: string;
  capabilities: string[];
  /** The client writes new projects into its own N.I.N.A. profile; else the server places them. */
  places_new_projects: boolean;
}

export interface RemoteClientSummary {
  client_uuid: string;
  name: string;
  paired_at: number;
  /** What paired: the N.I.N.A. Sync plugin or another PSF Guard. Absent from older servers, where only the plugin paired. */
  kind?: 'plugin' | 'peer';
  last_contact?: SyncContactSummary;
}

export type RemoteImageUploadPlacement = 'flat' | 'target_tree';

export type RemoteImageUploadDirectoryTemplateSource = 'catalog' | 'preset';

export interface RemoteImageUploadSummary {
  enabled: boolean;
  image_directory?: string;
  /** Server-owned layout below the configured receive directory. */
  placement?: RemoteImageUploadPlacement;
  /** Persisted fallback used when no catalog layout can be detected. */
  directory_template: string;
  /** Catalog-derived layout currently taking precedence over the fallback. */
  catalog_directory_template?: string;
  /** Whether the effective layout came from existing catalog paths or configuration. */
  directory_template_source: RemoteImageUploadDirectoryTemplateSource;
  /** Number of catalog paths supporting a detected layout. */
  directory_template_samples: number;
  token_configured: boolean;
  /** The single remote API key is set, apart from paired clients. Absent from older servers. */
  key_configured?: boolean;
  /** Paired Sync plugins may sync. A separate grant from image upload. */
  sync_enabled: boolean;
  /** Paired PSF Guard servers, and clients using the remote API key, may sync. Absent from older servers, where it follows `sync_enabled`. */
  peer_sync_enabled?: boolean;
  /** Paired clients; each holds its own revocable credential. */
  clients?: RemoteClientSummary[];
  /** The last request made with the remote API key. */
  key_contact?: SyncContactSummary;
}

export type SchedulerSyncKind = 'pull' | 'push_planning' | 'push_grades';

export interface SchedulerSyncRequest {
  peer_db_id: string;
  kind: SchedulerSyncKind;
  dry_run?: boolean;
  with_image_data?: boolean;
  project?: string;
  target?: string;
  status?: 'pending' | 'accepted' | 'rejected';
  reviewed_only?: boolean;
}

export interface SchedulerSyncTableCounts {
  inserted: number;
  updated: number;
  unchanged: number;
  skipped: number;
  /** Rows deleted because the source catalog deleted their project and
   *  nothing was captured for it in the destination. Absent on older
   *  responses. */
  deleted?: number;
}

export interface SchedulerSyncGradeCounts {
  source_considered: number;
  source_no_guid: number;
  matched: number;
  changed: number;
  unchanged: number;
  unmatched_source: number;
  destination_only: number;
  duplicate_guids: number;
  transitions: Record<string, number>;
}

/** PSF Guard's calibration library as a full pull carries it. */
export interface SchedulerSyncCalibrationCounts {
  frames: SchedulerSyncTableCounts;
  grades: SchedulerSyncTableCounts;
  /** Frames the pull sets to Keep out. */
  kept_out: number;
  /** Frames the pull sets to Use anyway. */
  used_anyway: number;
  /** Frames whose choice the pull clears, leaving their grade to decide. */
  cleared: number;
  /** Splits and joins of flat groups the pull sets or resets. */
  flat_groups?: number;
  /** Lights whose flat side or group the pull sets or resets. */
  flat_lights?: number;
}

export interface SchedulerSyncResponse {
  kind: SchedulerSyncKind;
  dry_run: boolean;
  source_db_id: string;
  destination_db_id: string;
  exposuretemplate: SchedulerSyncTableCounts;
  project: SchedulerSyncTableCounts;
  ruleweight: SchedulerSyncTableCounts;
  target: SchedulerSyncTableCounts;
  exposureplan: SchedulerSyncTableCounts;
  acquiredimage: SchedulerSyncTableCounts | null;
  imagedata: SchedulerSyncTableCounts | null;
  grades: SchedulerSyncGradeCounts | null;
  grade_filled: number;
  grade_preserved: number;
  /** Local import/upload rows recognized as telescope frames and updated in place; absent on old previews. */
  adopted?: number;
  imagedata_bytes: number;
  total_inserted: number;
  total_updated: number;
  /** Per-entity change lines, capped server-side; absent on old previews. */
  changes?: string[];
  /** Present only for a full pull; absent on old previews. */
  calibration?: SchedulerSyncCalibrationCounts | null;
}

export interface SchedulerSyncPreviewResponse {
  preview_id: string;
  created_at: number;
  expires_at: number;
  result: SchedulerSyncResponse;
}

/** One staged transfer for a catalog, wherever it was created — the UI's
 * own preview flow or a remote client's push. */
export interface SchedulerSyncPreviewListEntry {
  preview_id: string;
  kind: string;
  source: string;
  created_at: number;
  expires_at: number;
  result: SchedulerSyncResponse;
}

/** Body of `POST /api/databases/create`. */
export interface CreateDatabaseRequest {
  name: string;
  image_dirs: string[];
  db_path?: string;
  slug?: string;
  time_gap_days?: number;
  profile_id?: string;
  backfill?: boolean;
  /** Let the queued quality job write star count/HFR into imported images'
   *  metadata (missing keys only; default true). */
  fill_metadata?: boolean;
  /** Applied to the first import and saved for later imports. */
  scan_rules?: ScanRules;
}

export interface CreateDatabaseResponse {
  database: DatabaseSummary;
  import: ImportJobProgress;
}

/** A remote PSF Guard this instance can sync with. The key never leaves the server. */
export interface PeerSummary {
  id: string;
  name: string;
  base_url: string;
  catalog_id: string | null;
  token_configured: boolean;
}

export interface PeerCheck {
  reachable: boolean;
  product: string | null;
  product_version: string | null;
  protocol_version: number | null;
  catalogs: string[];
  capabilities: string[];
  error: string | null;
}

export type RemoteSyncDirection = 'pull' | 'push_planning' | 'push_grades';

export interface RemoteSyncRequest {
  peer_id: string;
  direction: RemoteSyncDirection;
  dry_run: boolean;
  reviewed_only?: boolean;
  with_image_data?: boolean;
  /** For a pull that writes: the projects and exposure templates its
   *  preview listed for deletion. The apply reads the peer again and
   *  deletes only these. */
  previewed_deletions?: string[];
}

export interface RemoteSyncResult {
  applied: boolean;
  peer_product: string;
  peer_catalog: string;
  summary: Record<string, number>;
  /** For a pull: GUIDs of local projects it deleted, or for a preview would
   *  delete, because the peer's catalog deleted them. Absent on older
   *  servers. */
  deleted_projects?: string[];
  /** The same for exposure templates. Absent on older servers. */
  deleted_templates?: string[];
}
