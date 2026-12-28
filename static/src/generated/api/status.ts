// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

import type { TransferJob } from './collaboration';

import type { FinishedPictureId } from './finishedPictures';

import type { FusedProjectId } from './fusion';

/**
 * Plain-text site notice configured by the server administrator.
 *
 * The frontend never renders these values as HTML. An optional link must use
 * HTTP(S), which prevents a config typo from exposing a script URL.
 */
export type SiteBanner = {
  title: string;
  message: string;
  link_text?: string;
  link_url?: string;
};

export type ServerInfo = {
  version: string;
  cache_directory: string;
  /**
   * Whether `/api/databases` accepts mutating requests and database sync.
   * Frontend hides those controls when false.
   */
  allow_database_management: boolean;
  /**
   * Optional plain-text notice displayed across the application.
   */
  banner?: SiteBanner;
};

/**
 * The automatic jobs a person can pause from the header. A pause holds the
 * job's automatic work in one catalog until Resume or until the server
 * stops; it is not stored. Work a person asked for, such as a quality scan
 * of one target, still runs.
 */
export type PausableJob = "quality" | "pregeneration" | "flats" | "sites";

/**
 * What a preview previews.
 */
export type PreviewKind = "sync" | "import" | "export" | "peer_sync" | "incoming" | "night_plans";

/**
 * Where a job stands.
 */
export type RowStatus = "attention" | "running" | "queued" | "waiting" | "paused";

/**
 * What kind of work a row lists.
 */
export type RowKind = "refresh" | "quality" | "flats" | "sites" | "duplicates" | "rejects" | "target_positions" | "stack" | "processing" | "wbpp" | "transfer" | "backup" | "catalog" | "grading" | "health" | "headers" | "flat_use" | "upkeep" | "preview" | "import" | "export" | "artifact_search" | "planning_push" | "pregeneration" | "wbpp_cleanup" | "studio_files" | "fusion" | "finished_picture";

/**
 * The two lines a person can reorder. Each runs one job at a time.
 */
export type RowQueue = "stack" | "wbpp";

/**
 * The route a row's Stop or move buttons call.
 */
export type JobControl =
  | { "kind": "stack", job_id: string, }
  | { "kind": "duplicates", db_id: string, }
  | { "kind": "rejects", db_id: string, }
  | { "kind": "target-positions", db_id: string, }
  | { "kind": "backup" }
  | { "kind": "ts-sync", job_id: string, }
  | { "kind": "wbpp-running", db_id: string, }
  | { "kind": "wbpp-queued", db_id: string, queue_id: string, }
  | { "kind": "preview", preview: PreviewKind, key: string, }
  | { "kind": "import", db_id: string, }
  | { "kind": "export", db_id: string, }
  | { "kind": "catalog-install" }
  | { "kind": "noise-model-download" }
  | { "kind": "sky-map-install" }
  | { "kind": "license-check", key: string, }
  | { "kind": "studio-home", db_id: string, }
  | { "kind": "fusion", project_id: FusedProjectId, }
  | { "kind": "finished-picture", picture_id: FinishedPictureId, };

/**
 * The job a row's Pause or Resume button calls
 * (`POST /api/db/{db_id}/jobs/{job}/pause` or `/resume`).
 */
export type JobPause = {
  db_id: string;
  job: PausableJob;
  /**
   * Whether a person paused the job: the row offers Resume.
   */
  paused: boolean;
};

/**
 * A view in the app.
 */
export type LinkView = "grid" | "sequence" | "stacks" | "calibration" | "fused";

/**
 * The view that shows what a job works on. The client builds the URL:
 * `/{view}?db=…&project=…&target=…`, then `params` in order.
 */
export type JobLink = {
  view: LinkView;
  /**
   * Absent for a view of several databases.
   */
  db?: string;
  project?: number;
  target?: number;
  /**
   * More query parameters, as name and value pairs.
   */
  params?: Array<[string, string]>;
};

/**
 * One job in the header's list.
 */
export type JobRow = {
  key: string;
  kind: RowKind;
  /**
   * What is happening: "Stacking", "Analyzing quality".
   */
  title: string;
  /**
   * What it happens to: a database, or a target and channel.
   */
  scope: string;
  /**
   * The progress in words: "1/3 frames", a stage, a file.
   */
  detail: string;
  status: RowStatus;
  /**
   * Automatic or database-wide work, which runs after a person's work.
   */
  background: boolean;
  /**
   * Work the server started rather than a person.
   */
  automatic: boolean;
  waiting_for?: string;
  /**
   * 0–100, or `null` when the job reports no progress. Waiting work
   * keeps the progress it had reached.
   */
  percent: number | null;
  /**
   * The work queued behind the current step, when the detail does not
   * include it: "1 more rig to check", "3 channels to stack".
   */
  remaining?: string;
  /**
   * The full path or file, for a tooltip.
   */
  hint?: string;
  queue?: RowQueue;
  /**
   * Place among the queued jobs of its line, 0 next.
   */
  position?: number;
  control?: JobControl;
  /**
   * Whether Stop can end the job while it runs.
   */
  stoppable: boolean;
  /**
   * Pause or Resume, for automatic work a person can pause.
   */
  pause?: JobPause;
  /**
   * Text for the row's corner in place of the status, such as
   * "Retry scheduled".
   */
  state_label?: string;
  /**
   * The transfer job, as the transfers route lists it, for its controls.
   */
  transfer?: TransferJob;
  link?: JobLink;
  /**
   * When a running processing run started, Unix seconds. The client
   * adds the local time to the detail.
   */
  started_at?: number;
};

/**
 * A quality scan's result, for the frame-error note the header shows once
 * the scan ends.
 */
export type ScanResult = {
  errors: number;
  last_error: string | null;
  target_id: number | null;
  project_id: number | null;
};

/**
 * One database's state, for the header's effects.
 */
export type DatabaseJobs = {
  id: string;
  name: string;
  /**
   * Whether work that changes the database's images, metrics or grades
   * runs. When it turns false, the header refreshes the database's views.
   */
  busy: boolean;
  /**
   * Whether a quality scan or analysis runs.
   */
  scanning: boolean;
  scan: ScanResult;
};

export type JobsResponse = {
  jobs: Array<JobRow>;
  databases: Array<DatabaseJobs>;
};

/**
 * One release's notice.
 */
export type ReleaseNotice = {
  schema_version: number;
  /**
   * The release's version, without a leading `v` once validated.
   */
  version: string;
  /**
   * The release's page: on GitHub or on PSF Guard's update site.
   */
  release_url: string;
  /**
   * The first sentence of the release notes.
   */
  summary?: string;
  /**
   * `normal`, `recommended` or `required`.
   */
  urgency: 'normal' | 'recommended' | 'required';
  /**
   * A version older than this one is told the update is required.
   */
  minimum_supported_version?: string;
  published_at?: string;
};

export type UpdateNoticeStatus = {
  notice?: ReleaseNotice;
  checking: boolean;
  checked_at_unix_seconds?: number;
};
