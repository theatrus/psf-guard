// Types for removing rejected frames and restoring removed ones.

/** One rejected frame a removal takes, and its files. */
export interface RejectRemovalFrame {
  image_id: number;
  guid: string;
  target_id: number | null;
  target_name: string;
  file_name: string | null;
  rejected_at: number;
  reject_reason: string | null;
  files: Array<{ kind: 'light' | 'sidecar' | 'copy'; path: string; bytes: number }>;
}

/** A reject a removal leaves, and why. */
export interface RejectRemovalSkip {
  image_id: number;
  guid: string | null;
  target_name: string;
  file_name: string | null;
  reason: string;
}

/** What a removal would take; Apply sends its digest back. */
export interface RejectRemovalPlan {
  min_age_days: number;
  frames: RejectRemovalFrame[];
  skipped: RejectRemovalSkip[];
  /** Rejects still inside the grace period. */
  waiting: number;
  next_eligible_at: number | null;
  without_files: number;
  bytes: number;
  digest: string;
}

export interface RejectRemovalReport {
  batch_id: string;
  removed: Array<{ image_id: number; guid: string }>;
  failed: RejectRemovalSkip[];
  files_moved: number;
  bytes: number;
  trash_until: number;
  /** Stopped before every frame went: `removed` lists those that did. */
  stopped?: boolean;
}

export interface RemovedRejectBatch {
  batch_id: string;
  removed_at: number;
  frames: number;
  bytes: number;
  trash_until: number;
  /** Frames whose files are already gone from the trash. */
  files_deleted: number;
  /** Frames whose saved rows were purged; only markers remain. */
  purged: number;
}

export interface RemovedRejects {
  batches: RemovedRejectBatch[];
}

export interface RejectRestoreReport {
  restored: Array<{ guid: string; image_id: number }>;
  failed: RejectRemovalSkip[];
  renamed: string[];
  /** Stopped before every frame came back. */
  stopped?: boolean;
}

export interface RejectTrashReport {
  frames: number;
  files_deleted: number;
  bytes: number;
  problems: string[];
  /** Stopped before every removal past its retention was emptied. */
  stopped?: boolean;
}

/** What the last Remove, Restore or Empty trash did, and its run. */
export interface RejectRemovalOutcome {
  run: number;
  finished_at: number;
  action: 'remove' | 'restore' | 'empty_trash';
  removed?: RejectRemovalReport;
  restored?: RejectRestoreReport;
  emptied?: RejectTrashReport;
}

/** A catalog's reject removal job: Preview, Remove, Restore and Empty trash
 *  read the image folders and move files, so each runs as a job. */
export interface RejectRemovalStatus {
  state: 'idle' | 'running' | 'done' | 'stopped' | 'failed';
  /** What the run is, such as `Removing rejects`. */
  title: string;
  /** The stage and count, such as `Moving to the trash 37 of 203`. */
  label: string;
  /** 0–100 for the stage, or null before its size is known. */
  percent: number | null;
  action: 'preview' | 'remove' | 'restore' | 'empty_trash' | null;
  stage: 'indexing' | 'checking' | 'moving' | 'restoring' | 'deleting' | null;
  done: number;
  total: number;
  /** Counts up with each run, so a page knows which result is its own. */
  run: number;
  started_at: number | null;
  finished_at: number | null;
  /** The latest preview; a removal that applied leaves none. */
  plan: RejectRemovalPlan | null;
  /** A removal found the rejects changed, removed nothing, and left the
   *  new preview in `plan`. */
  changed: boolean;
  outcome: RejectRemovalOutcome | null;
  error: string | null;
  priority: string | null;
}

export interface RejectPurgeReport {
  frames: number;
  bytes: number;
}
