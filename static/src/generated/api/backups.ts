// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

/**
 * What a backup holds.
 */
export type BackupScope = "meta" | "full";

/**
 * Who asked for a backup.
 */
export type BackupTrigger = "manual" | "schedule" | "cli";

export type BackupSecretsMode = "redacted" | "included";

export type BackupFrequency = "daily" | "weekly";

/**
 * Which of the job's own backups a run keeps.
 */
export type BackupRetention =
  | { "kind": "count", count: number, }
  | { "kind": "age", days: number, };

/**
 * The periodic backup a person set up in Settings.
 */
export type BackupSettings = {
  /**
   * Off unless a person turns it on.
   */
  enabled: boolean;
  frequency: BackupFrequency;
  /**
   * For a weekly schedule: 0 is Monday, 6 is Sunday.
   */
  weekday: number;
  /**
   * Local time of day, `HH:MM`.
   */
  time: string;
  /**
   * The folder the archives go to. Required to turn the schedule on.
   */
  destination?: string | null;
  scope: BackupScope;
  /**
   * Keep peer keys and other credentials in the archive.
   */
  include_secrets: boolean;
  retention: BackupRetention;
  /**
   * Unix seconds when the schedule was turned on or last changed. Slots
   * before it never count as missed.
   */
  since?: number | null;
  /**
   * This install's id, minted when the schedule is first saved. Archives
   * carry it, and pruning removes only archives with the same id.
   */
  install_id?: string | null;
};

/**
 * The secrets PSF Guard holds now, for Settings to say what "include
 * secrets" would keep.
 */
export type BackupSecretsSummary = {
  peer_keys: number;
  collaboration_credentials: boolean;
  server_config_tokens: number;
};

/**
 * One archive found in a folder.
 */
export type BackupFile = {
  file_name: string;
  bytes: number;
  created_at: string;
  created_unix: number;
  scope: BackupScope;
  trigger: BackupTrigger;
  secrets: BackupSecretsMode;
  psf_guard_version: string;
  catalogs: number;
  problems: number;
};

/**
 * Where an archive is: the schedule's folder, or the server's download area.
 */
export type BackupLocation = "destination" | "downloads" | "elsewhere";

/**
 * The run under way, for Settings and the job line.
 */
export type BackupJob = {
  trigger: BackupTrigger;
  scope: BackupScope;
  include_secrets: boolean;
  destination: string;
  location: BackupLocation;
  /**
   * `preparing`, `copying`, `compressing`, `finishing` or `pruning`.
   */
  stage: string;
  /**
   * The file at hand: `catalog imaging-rig`, `config.json`.
   */
  current: string | null;
  files_done: number;
  files_total: number;
  bytes_done: number;
  bytes_total: number;
  /**
   * What a scheduled run steps aside for, while it does.
   */
  waiting_for: string | null;
  started_at: number;
  /**
   * Stop was asked; the run ends at its next step.
   */
  stopping: boolean;
  /**
   * The run's step in words, as Settings and the job list show it:
   * `Copying catalog imaging-rig · 2/9 files`, or what it waits for.
   */
  description: string;
  /**
   * The stage alone, such as `Backup: Copying`, for a screen reader: it
   * changes a few times a run, where the counts change every second.
   */
  stage_label: string;
  /**
   * 0–100 by bytes, or `None` before the total is known.
   */
  percent: number | null;
};

export type BackupOutcome = "succeeded" | "failed" | "stopped";

/**
 * How the last run went. Kept across restarts in `backup-state.json`.
 */
export type BackupLastRun = {
  trigger: BackupTrigger;
  scope: BackupScope;
  started_at: number;
  finished_at: number;
  outcome: BackupOutcome;
  location: BackupLocation;
  destination: string;
  file_name: string | null;
  bytes: number | null;
  error: string | null;
  /**
   * Files the archive had to leave out, such as an unreachable catalog.
   */
  problems: Array<string>;
  /**
   * Older scheduled archives the run removed.
   */
  pruned: Array<string>;
  /**
   * Older archives the retention would remove, kept because they hold
   * catalogs this run left out.
   */
  prune_kept: Array<string>;
  /**
   * Those catalogs, by name.
   */
  prune_kept_for: Array<string>;
  /**
   * Why the run removed nothing at all, when it did not prune.
   */
  prune_skipped: string | null;
};

/**
 * One archive, where it is and how to fetch it.
 */
export type BackupListing = {
  location: BackupLocation;
  /**
   * Below `/api`.
   */
  download_path: string;
  file_name: string;
  bytes: number;
  created_at: string;
  created_unix: number;
  scope: BackupScope;
  trigger: BackupTrigger;
  secrets: BackupSecretsMode;
  psf_guard_version: string;
  catalogs: number;
  problems: number;
};

/**
 * `GET /api/backups`: everything Settings › Backups shows.
 */
export type BackupsOverview = {
  settings: BackupSettings;
  /**
   * `~/Documents/psf-guard/backups`, for a person who has not chosen a
   * folder.
   */
  suggested_destination: string;
  job: BackupJob | null;
  last_run: BackupLastRun | null;
  /**
   * Unix seconds; at or before now means due.
   */
  next_run_at: number | null;
  destination_warnings: Array<string>;
  /**
   * The schedule's folder, then the download area, newest first.
   */
  backups: Array<BackupListing>;
  secrets: BackupSecretsSummary;
  /**
   * The size of what each scope copies, on disk now.
   */
  meta_bytes: number;
  catalog_bytes: number;
  catalogs: number;
  /**
   * Catalogs a full backup cannot reach now.
   */
  unreachable_catalogs: Array<string>;
};

/**
 * `GET /api/backups/status`: the run under way and the last one, for the
 * job line.
 */
export type BackupJobView = {
  job: BackupJob | null;
  last_run: BackupLastRun | null;
};

export type BackupRunRequest = {
  scope: BackupScope;
  include_secrets: boolean;
  /**
   * A server folder; absent or empty makes an archive to download.
   */
  destination?: string | null;
};

export type BackupDestinationCheck = {
  /**
   * Why the folder cannot be used, if it cannot.
   */
  error: string | null;
  warnings: Array<string>;
  exists: boolean;
};
