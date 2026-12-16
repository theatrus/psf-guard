// Types for what the server reports about itself and its running work.

import type { PausableJob } from './common';

export interface SiteBanner {
  title: string;
  message: string;
  link_text?: string;
  link_url?: string;
}

/** The route a job row's Stop and move buttons call. Mirrors `RowControl`
 *  in `src/server/jobs.rs`. */
export type JobControl =
  | { kind: 'stack'; job_id: string }
  | { kind: 'duplicates'; db_id: string }
  | { kind: 'rejects'; db_id: string }
  | { kind: 'backup' }
  | { kind: 'ts-sync'; job_id: string }
  | { kind: 'wbpp-running'; db_id: string }
  | { kind: 'wbpp-queued'; db_id: string; queue_id: string }
  | { kind: 'preview'; preview: PreviewKind; key: string }
  | { kind: 'import'; db_id: string }
  | { kind: 'export'; db_id: string }
  | { kind: 'catalog-install' }
  | { kind: 'noise-model-download' }
  | { kind: 'sky-map-install' }
  | { kind: 'license-check'; key: string }
  | { kind: 'studio-home'; db_id: string };

/** The job a row's Pause or Resume button calls. Mirrors `RowPause` in
 *  `src/server/jobs.rs`. */
export interface JobPause {
  db_id: string;
  job: PausableJob;
  /** A person paused the job: the row shows Resume instead of Pause. */
  paused: boolean;
}

/** What a preview previews. Mirrors `PreviewKind` in
 *  `src/server/previews.rs`. */
export type PreviewKind = 'sync' | 'import' | 'export' | 'peer_sync' | 'incoming' | 'night_plans';

/** The view that shows what a job works on: `/{view}?db=…&project=…&target=…`,
 *  then `params` in order. */
export interface JobLink {
  view: 'grid' | 'sequence' | 'stacks' | 'calibration';
  db: string;
  project?: number;
  target?: number;
  params?: [string, string][];
}

/** One job in the header's list, as `GET /api/jobs` returns it. */
export interface JobRow {
  key: string;
  kind: 'refresh' | 'quality' | 'flats' | 'sites' | 'duplicates' | 'rejects' | 'stack' | 'processing' | 'wbpp' | 'transfer' | 'backup' | 'catalog' | 'grading' | 'health' | 'headers' | 'flat_use' | 'upkeep' | 'preview' | 'import' | 'export' | 'artifact_search' | 'planning_push' | 'pregeneration' | 'wbpp_cleanup' | 'studio_files';
  title: string;
  scope: string;
  detail: string;
  status: 'attention' | 'running' | 'queued' | 'waiting' | 'paused';
  /** Automatic or database-wide work, listed after a person's work. */
  background: boolean;
  automatic: boolean;
  waiting_for?: string;
  percent: number | null;
  remaining?: string;
  hint?: string;
  queue?: 'stack' | 'wbpp';
  position?: number;
  control?: JobControl;
  stoppable: boolean;
  /** Pause or Resume, for automatic work a person can pause. */
  pause?: JobPause;
  state_label?: string;
  transfer?: import('../transferTypes').TransferJob;
  link?: JobLink;
  /** When a running processing run started, Unix seconds. */
  started_at?: number;
}

/** One database's state, for the header's effects. */
export interface DatabaseJobs {
  id: string;
  name: string;
  /** Whether work that changes the database's images, metrics or grades runs. */
  busy: boolean;
  /** Whether a quality scan or analysis runs. */
  scanning: boolean;
  /** The last quality scan's frame errors. */
  scan: {
    errors: number;
    last_error: string | null;
    target_id: number | null;
    project_id: number | null;
  };
}

export interface JobsResponse {
  jobs: JobRow[];
  databases: DatabaseJobs[];
}

export interface ServerInfo {
  version: string;
  cache_directory: string;
  /** Whether database mutations and sync are accepted on this server. */
  allow_database_management: boolean;
  /** Optional plain-text notice configured by the server administrator. */
  banner?: SiteBanner;
}

export interface ReleaseNotice {
  schema_version: number;
  version: string;
  release_url: string;
  summary?: string;
  urgency: 'normal' | 'recommended' | 'required';
  minimum_supported_version?: string;
  published_at?: string;
}

export interface UpdateNoticeStatus {
  notice?: ReleaseNotice;
  checking: boolean;
  checked_at_unix_seconds?: number;
}
