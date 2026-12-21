// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

/**
 * Which frames a run may take: one project, one target, or the database.
 */
export type RejectRemovalScope = {
  project_id: number | null;
  target_id: number | null;
};

/**
 * What a removed file was to its frame.
 */
export type RejectRemovalFileKind = "light" | "sidecar" | "copy";

export type RejectRemovalFile = {
  kind: RejectRemovalFileKind;
  path: string;
  bytes: number;
};

/**
 * A frame the plan takes, and its files.
 */
export type RejectRemovalFrame = {
  image_id: number;
  guid: string;
  project_id: number | null;
  target_id: number | null;
  exposure_id: number | null;
  target_name: string;
  file_name: string | null;
  acquired_at: number | null;
  rejected_at: number;
  reject_reason: string | null;
  files: Array<RejectRemovalFile>;
};

/**
 * A rejected frame the plan leaves out, and why.
 */
export type RejectRemovalSkip = {
  image_id: number;
  guid: string | null;
  target_name: string;
  file_name: string | null;
  reason: string;
};

export type RejectRemovalPlan = {
  scope: RejectRemovalScope;
  min_age_days: number;
  frames: Array<RejectRemovalFrame>;
  skipped: Array<RejectRemovalSkip>;
  /**
   * Rejects in scope still inside the grace period.
   */
  waiting: number;
  /**
   * When the first of them qualifies, in Unix seconds.
   */
  next_eligible_at: number | null;
  /**
   * Frames whose files were not found; their rows still go.
   */
  without_files: number;
  bytes: number;
  /**
   * What Apply checks it is still removing: the frames and their files.
   */
  digest: string;
};

export type RemovedRejectFrame = {
  image_id: number;
  guid: string;
  project_id: number | null;
  target_id: number | null;
};

export type RejectRemovalReport = {
  batch_id: string;
  removed: Array<RemovedRejectFrame>;
  /**
   * Frames the plan took that Apply could not remove, and why.
   */
  failed: Array<RejectRemovalSkip>;
  files_moved: number;
  bytes: number;
  trash_until: number;
  /**
   * Stopped before every frame was removed: `removed` lists the frames
   * that went, and the rest stay in the catalog.
   */
  stopped: boolean;
};

/**
 * One removal batch, as the list of removals shows it./// One removal batch, as the list of removals shows it.
 */
export type RemovedRejectBatch = {
  batch_id: string;
  removed_at: number;
  frames: number;
  bytes: number;
  trash_until: number;
  /**
   * Frames whose files are already gone from the trash.
   */
  files_deleted: number;
  /**
   * Frames whose saved rows were purged; only their markers remain.
   */
  purged: number;
};

/**
 * A removed frame, as the list of removals shows it.
 */
export type RemovedReject = {
  guid: string;
  image_id: number;
  batch_id: string;
  target_id: number | null;
  file_name: string | null;
  removed_at: number;
  rejected_at: number | null;
  trash_until: number;
  files_deleted_at: number | null;
  bytes: number;
};

export type RemovedRejects = {
  batches: Array<RemovedRejectBatch>;
  /**
   * The frames of the requested batch; empty when no batch was requested.
   */
  frames: Array<RemovedReject>;
};

export type RestoredReject = {
  guid: string;
  /**
   * The frame's row Id now: its old one when that was still free.
   */
  image_id: number;
  project_id: number | null;
  target_id: number | null;
};

export type RejectRestoreReport = {
  restored: Array<RestoredReject>;
  failed: Array<RejectRemovalSkip>;
  /**
   * Files that came back under another name because theirs was taken.
   */
  renamed: Array<string>;
  /**
   * Stopped before every frame came back: the rest stay removed.
   */
  stopped: boolean;
};

export type RejectTrashReport = {
  frames: number;
  files_deleted: number;
  bytes: number;
  problems: Array<string>;
  /**
   * Stopped before every removal past its retention was emptied.
   */
  stopped: boolean;
};

export type RejectPurgeReport = {
  frames: number;
  /**
   * Bytes of saved rows and file lists dropped from the database.
   */
  bytes: number;
};

/**
 * What the last Remove, Restore or Empty trash did, and its run.
 */
export type RejectRemovalOutcome = {
  run: number;
  finished_at: number;
  /**
   * `remove`, `restore` or `empty_trash`.
   */
  action: 'remove' | 'restore' | 'empty_trash';
  removed?: RejectRemovalReport;
  restored?: RejectRestoreReport;
  emptied?: RejectTrashReport;
};

/**
 * Where a catalog's reject removal job stands.
 */
export type RejectRemovalStatus = {
  /**
   * `idle` before the first run, `running`, then `done`, `stopped` or
   * `failed`.
   */
  state: 'idle' | 'running' | 'done' | 'stopped' | 'failed';
  /**
   * What the run is, as pages and the header name it, such as
   * `Removing rejects`.
   */
  title: string;
  /**
   * The run's stage and count, such as `Moving to the trash 37 of 203`.
   */
  label: string;
  /**
   * 0–100 for the run's stage, or `None` before its size is known.
   */
  percent: number | null;
  /**
   * `preview`, `remove`, `restore` or `empty_trash`: what runs, or ran
   * last.
   */
  action: 'preview' | 'remove' | 'restore' | 'empty_trash' | null;
  /**
   * `indexing`, `checking`, `moving`, `restoring` or `deleting`, while it
   * runs.
   */
  stage: 'indexing' | 'checking' | 'moving' | 'restoring' | 'deleting' | null;
  done: number;
  total: number;
  /**
   * Counts up with each run, so a page knows which result is its own.
   */
  run: number;
  started_at: number | null;
  finished_at: number | null;
  /**
   * The latest preview. A removal that applied leaves none.
   */
  plan: RejectRemovalPlan | null;
  /**
   * A removal found the rejects changed since its preview, applied
   * nothing, and left the new preview in `plan`.
   */
  changed: boolean;
  /**
   * What the last Remove, Restore or Empty trash did.
   */
  outcome: RejectRemovalOutcome | null;
  error: string | null;
  /**
   * `interactive` while it runs: a person starts every run.
   */
  priority: string | null;
};
