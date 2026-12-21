// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

import type { AutoImportSettings, ImportJobProgress } from './import';

export type TsSyncSettings = {
  source_path: string;
  /**
   * Automatically export local grade changes. Explicit Preview/Apply is separate.
   */
  writeback: boolean;
  on_open: boolean;
  on_change: boolean;
  /**
   * Zero disables the schedule; change detection and on-open remain separate.
   */
  interval_minutes: number;
};

export type TsSyncReport = {
  inserted: number;
  updated: number;
  grades_written: number;
  conflicts: number;
};

export type TsSyncJob = {
  stopping: boolean;
  waiting_for: string | null;
  started_at: number;
  id: string;
  catalog_id: string | null;
  name: string;
  running: boolean;
  automatic: boolean;
  source_connected: boolean;
  stage: string;
  pages_done: number;
  pages_total: number;
  error: string | null;
  report: TsSyncReport | null;
};

/**
 * A database's scan rules, as stored in its registry entry. The defaults
 * change nothing: every image file is read, every frame that looks like a
 * light is one, and a light attaches to a target by name or by position.
 */
export type ScanRules = {
  /**
   * Patterns for files and folders to leave out, relative to the image
   * folder that holds them. A pattern that matches a folder skips
   * everything below it.
   */
  exclude: Array<string>;
  /**
   * When any are set, only files matching one of these, or inside a
   * folder matching one, are read.
   */
  include: Array<string>;
  /**
   * A frame with no IMAGETYP (or FRAME) is left out instead of being
   * taken for a light.
   */
  lights_must_say_light: boolean;
  /**
   * A light with no OBJECT is left out instead of becoming
   * "Unknown Target".
   */
  require_object: boolean;
  /**
   * Lights shorter than this, or of unknown length, are left out.
   */
  min_exposure_seconds: number | null;
  /**
   * Attach a light whose OBJECT matches no target name to a target
   * within 0.5° of it, including a light with no OBJECT. On by default;
   * off, only an exact name match attaches.
   */
  match_by_position: boolean;
};

export type RemoteImageUploadPlacement = "flat" | "target_tree";

export type RemoteImageUploadDirectoryTemplateSource = "preset" | "catalog";

/**
 * What a paired credential belongs to. Each kind has its own sync grant:
 * [`RemoteImageUploadConfig::sync_enabled`] for the plugin,
 * [`RemoteImageUploadConfig::peer_sync_enabled`] for another PSF Guard.
 */
export type RemoteClientKind = "plugin" | "peer";

/**
 * A client's last Sync request, as Settings shows it.
 */
export type SyncContactSummary = {
  /**
   * Unix seconds.
   */
  at: number;
  /**
   * The plugin version it reported; `None` when it sent none: a Sync
   * plugin older than the version header, or another PSF Guard.
   */
  version?: string;
  capabilities: Array<string>;
  /**
   * The client writes new projects into its own N.I.N.A. profile.
   * Otherwise the server places them before sending.
   */
  places_new_projects: boolean;
};

export type RemoteClientSummary = {
  client_uuid: string;
  name: string;
  paired_at: number;
  /**
   * `plugin` for the N.I.N.A. Sync plugin, `peer` for another PSF Guard.
   */
  kind: RemoteClientKind;
  /**
   * The client's last Sync request since contacts were first recorded.
   */
  last_contact?: SyncContactSummary;
};

export type RemoteImageUploadSummary = {
  enabled: boolean;
  image_directory?: string;
  placement: RemoteImageUploadPlacement;
  /**
   * Operator-selected fallback below the receive directory.
   */
  directory_template: string;
  /**
   * Effective catalog-derived template, when detection found one.
   */
  catalog_directory_template?: string;
  directory_template_source: RemoteImageUploadDirectoryTemplateSource;
  directory_template_samples: number;
  token_configured: boolean;
  /**
   * The single remote API key is set, apart from any paired client.
   */
  key_configured: boolean;
  /**
   * Paired Sync plugins may sync.
   */
  sync_enabled: boolean;
  /**
   * Paired PSF Guard servers, and clients using the remote API key, may
   * sync.
   */
  peer_sync_enabled: boolean;
  /**
   * Paired clients, for the Settings lists and per-client revocation.
   */
  clients: Array<RemoteClientSummary>;
  /**
   * The last request made with the remote API key, which belongs to no
   * paired client.
   */
  key_contact?: SyncContactSummary;
};

/**
 * Summary of one configured database, returned by `GET /api/databases`.
 */
export type DatabaseSummary = {
  id: string;
  name: string;
  database_path: string;
  ts_sync?: TsSyncSettings;
  image_directories: Array<string>;
  remote_image_upload: RemoteImageUploadSummary;
  /**
   * Operator-configured server-side export destination. When present the
   * UI offers a server export that runs without database management.
   */
  export_directory?: string;
  /**
   * Where this rig's finished work lives; a WBPP run's masters can be
   * saved below it. When present the run dialog offers the save.
   */
  process_directory?: string;
  /**
   * Automatic import of new frames, when turned on.
   */
  autoimport?: AutoImportSettings;
  /**
   * What every import from the image folders leaves out, when set.
   */
  scan_rules?: ScanRules;
};

/**
 * Database-to-database operations exposed by the management UI.
 */
export type SchedulerSyncKind = "pull" | "push_planning" | "push_grades";

/**
 * Body of `POST /api/databases/{db_id}/sync`. `db_id` is the local working
 * database; `peer_db_id` is the telescope scheduler database.
 */
export type SchedulerSyncRequest = {
  peer_db_id: string;
  kind: SchedulerSyncKind;
  /**
   * Plan and count without changing either database. Omitted means true:
   * callers must opt in to a live write.
   */
  dry_run?: boolean;
  /**
   * Pull image-data BLOBs. Defaults to true and has no effect on a planning
   * push.
   */
  with_image_data?: boolean;
  /**
   * Optional project-name substring filter.
   */
  project?: string;
  /**
   * Optional target-name substring filter for grade pushes.
   */
  target?: string;
  /**
   * Optional exact source grade for grade pushes.
   */
  status?: 'pending' | 'accepted' | 'rejected';
  /**
   * When no exact status is selected, send Accepted and Rejected rows but
   * leave Pending rows alone. Defaults to true.
   */
  reviewed_only?: boolean;
};

/**
 * Insert/update counts for one scheduler table.
 */
export type SchedulerSyncTableCounts = {
  inserted: number;
  updated: number;
  unchanged: number;
  skipped: number;
  /**
   * Rows deleted because the source catalog deleted their project and
   * nothing was captured for it in the destination; for exposure
   * templates, the destination's repeated templates merged into another.
   * Absent on older responses.
   */
  deleted: number;
};

/**
 * Grade-push counts. Present only for `push_grades`.
 */
export type SchedulerSyncGradeCounts = {
  source_considered: number;
  source_no_guid: number;
  matched: number;
  changed: number;
  unchanged: number;
  unmatched_source: number;
  destination_only: number;
  duplicate_guids: number;
  transitions: { [key in string]: number };
};

/**
 * PSF Guard's calibration library as a full pull carries it.
 */
export type SchedulerSyncCalibrationCounts = {
  /**
   * Calibration frame records.
   */
  frames: SchedulerSyncTableCounts;
  /**
   * Their measurements, grades and choices.
   */
  grades: SchedulerSyncTableCounts;
  /**
   * Frames the pull sets to Keep out.
   */
  kept_out: number;
  /**
   * Frames the pull sets to Use anyway.
   */
  used_anyway: number;
  /**
   * Frames whose choice the pull clears, leaving their grade to decide.
   */
  cleared: number;
  /**
   * Splits and joins of flat groups the pull sets or resets.
   */
  flat_groups: number;
  /**
   * Lights whose side of a flat change, or group, the pull sets or
   * resets.
   */
  flat_lights: number;
};

/**
 * Result of a database-to-database scheduler sync or dry-run preview.
 */
export type SchedulerSyncResponse = {
  kind: SchedulerSyncKind;
  dry_run: boolean;
  source_db_id: string;
  destination_db_id: string;
  exposuretemplate: SchedulerSyncTableCounts;
  project: SchedulerSyncTableCounts;
  ruleweight: SchedulerSyncTableCounts;
  target: SchedulerSyncTableCounts;
  exposureplan: SchedulerSyncTableCounts;
  /**
   * Present only for a full pull.
   */
  acquiredimage: SchedulerSyncTableCounts | null;
  /**
   * Present only for a full pull with image-data syncing enabled.
   */
  imagedata: SchedulerSyncTableCounts | null;
  /**
   * Present only for a grade push.
   */
  grades: SchedulerSyncGradeCounts | null;
  /**
   * Present only for a full pull. A Keep out or Use anyway it carries
   * changes which frames the destination's masters take.
   */
  calibration: SchedulerSyncCalibrationCounts | null;
  grade_filled: number;
  grade_preserved: number;
  /**
   * Local rows (import or upload) recognized as telescope frames and
   * updated in place rather than duplicated. Absent on older responses.
   */
  adopted: number;
  imagedata_bytes: number;
  total_inserted: number;
  total_updated: number;
  /**
   * Human-readable per-entity change lines ("update target <guid>",
   * "grade <guid>: Pending → Rejected"), capped — the tail line says how
   * many more there are. Empty on responses stored before this field.
   */
  changes: Array<string>;
};

export type SchedulerSyncPreviewResponse = {
  preview_id: string;
  created_at: number;
  expires_at: number;
  result: SchedulerSyncResponse;
};

/**
 * One entry of `GET /api/databases/{db_id}/sync/previews`: every unexpired
 * staged transfer for that catalog, wherever it was created — the UI's own
 * preview flow or a remote client's push.
 */
export type SchedulerSyncPreviewListEntry = {
  preview_id: string;
  /**
   * Operation kind label: "pull", "push_planning", or "push_grades".
   */
  kind: string;
  /**
   * The peer that produced the staged rows — a configured peer database
   * id for UI transfers, or the remote catalog id a plugin sent.
   */
  source: string;
  created_at: number;
  expires_at: number;
  result: SchedulerSyncResponse;
};

/**
 * Body of `POST /api/databases/create` — create a brand-new Target
 * Scheduler database (vendored schema, user_version 23) and start a
 * background import of the given directories.
 */
export type CreateDatabaseRequest = {
  name: string;
  /**
   * Directories of FITS files to import; also become the registry entry's
   * image_dirs.
   */
  image_dirs: Array<string>;
  /**
   * Where to create the .sqlite file. Defaults to
   * `<registry dir>/databases/<name-slug>.sqlite`.
   */
  db_path?: string;
  /**
   * Optional user-supplied registry slug; derived from the path if absent.
   */
  slug?: string;
  time_gap_days?: number;
  profile_id?: string;
  /**
   * Queue the separate database quality job after import (default false).
   */
  backfill?: boolean;
  /**
   * Let the queued quality job write measured star count and HFR into
   * imported images' metadata (missing keys only; default true).
   */
  fill_metadata?: boolean;
  /**
   * Applied to the first import and saved for subsequent imports.
   */
  scan_rules?: ScanRules;
};

/**
 * `POST /api/databases/create` response: the registered database plus the
 * just-started import job's first progress snapshot.
 */
export type CreateDatabaseResponse = {
  database: DatabaseSummary;
  import: ImportJobProgress;
};

/**
 * A peer as the browser sees it: everything but the key.
 */
export type PeerSummary = {
  id: string;
  name: string;
  base_url: string;
  catalog_id: string | null;
  token_configured: boolean;
};

export type PeerCheck = {
  reachable: boolean;
  product: string | null;
  product_version: string | null;
  protocol_version: number | null;
  catalogs: Array<string>;
  capabilities: Array<string>;
  error: string | null;
};

export type RemoteSyncRequest = {
  peer_id: string;
  /**
   * `pull`, `push_planning`, or `push_grades`.
   */
  direction: SchedulerSyncKind;
  dry_run?: boolean;
  reviewed_only?: boolean;
  with_image_data?: boolean;
  /**
   * For a pull that writes: the project and exposure template GUIDs its
   * preview listed for deletion (`deleted_projects` and
   * `deleted_templates` of the dry run). An apply reads the peer again,
   * so it deletes only these; absent means none.
   */
  previewed_deletions?: Array<string>;
};

export type RemoteSyncResult = {
  applied: boolean;
  peer_product: string;
  peer_catalog: string;
  summary: { [key in string]: number };
  /**
   * For a pull: the GUIDs of local projects it deleted, or for a
   * preview would delete, because the peer's catalog deleted them. The
   * page sends a preview's list back with the apply.
   */
  deleted_projects: Array<string>;
  /**
   * The same for exposure templates the peer's catalog deleted.
   */
  deleted_templates: Array<string>;
};
