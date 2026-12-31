// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

/**
 * Where one kind of work runs: on workers, on this server, or on workers
 * with this server as the fallback.
 */
export type WorkPlacement = "workers_first" | "workers_only" | "this_server";

export type WorkerFileMode = "remote" | "shared";

/**
 * One RC-Astro tool on a worker and its local license state.
 */
export type WorkerToolLicense = {
  provider: string;
  name: string;
  version: string;
  licensed: boolean;
  /**
   * The license line the tool printed. It gives the licensee, and
   * Settings › Workers is for people who run the server.
   */
  message?: string;
};

export type WorkerRunningTask = {
  label: string;
  fraction: number;
};

/**
 * Tasks waiting for a worker, for Settings › Workers.
 */
export type WorkerQueuedTask = {
  label: string;
  needs: string;
};

/**
 * A connected worker, for Settings › Workers.
 */
export type WorkerSessionSummary = {
  session: string;
  token_id: string;
  name: string;
  version: string;
  local: boolean;
  connected: boolean;
  connected_at: number;
  seconds_since_seen: number;
  threads: number;
  /**
   * How many tasks it runs at once.
   */
  slots: number;
  /**
   * The licensed RC-Astro tools it takes, as "StarXTerminator 2.6.6".
   */
  rc_astro: Array<string>;
  /**
   * The rc-astro it found, when it reported one.
   */
  rc_astro_path?: string;
  /**
   * Each RC-Astro tool it has, with the license state the tool itself
   * reports. This is the local state: no online check is made for it.
   */
  rc_astro_tools: Array<WorkerToolLicense>;
  /**
   * Whether it can be asked for an online license check.
   */
  license_check: boolean;
  /**
   * The Seiza stacking version it stacks builds with, when it takes
   * stack builds.
   */
  stacking_version?: string;
  /**
   * The noise model it runs, as "noise-v1-d33 cpu f32, …".
   */
  noise_model?: string;
  /**
   * The sharpen model it runs, as "sharpen-v1-s102 cpu f32, …".
   */
  sharpen_model?: string;
  file_mode: WorkerFileMode;
  /**
   * Whether task files reach it by path.
   */
  exchange_shared: boolean;
  exchange_problem?: string;
  /**
   * Whether another worker tries to connect with the same token and name
   * while this one runs. The server refuses it.
   */
  duplicate: boolean;
  /**
   * The tasks it runs now, with how much of each is done.
   */
  running: Array<WorkerRunningTask>;
};

/**
 * A worker token, without its secret.
 */
export type WorkerTokenSummary = {
  id: string;
  name: string;
  created_at: number;
};

/**
 * Where each kind of work runs. WBPP runs stay on this server.
 */
export type WorkPlacements = {
  rc_astro: WorkPlacement;
  /**
   * Omitted keeps the current choice.
   */
  stack?: WorkPlacement | null;
};

/**
 * `GET /api/workers`
 */
export type WorkersSettings = {
  tokens: Array<WorkerTokenSummary>;
  /**
   * This server's worker first, then the others by name.
   */
  workers: Array<WorkerSessionSummary>;
  /**
   * Tasks waiting for a worker, the next first.
   */
  queued: Array<WorkerQueuedTask>;
  /**
   * The folder task files go through now.
   */
  exchange_folder: string;
  /**
   * The folder chosen in Settings, when one was.
   */
  exchange_folder_setting?: string;
  /**
   * Where task files go when no folder is chosen.
   */
  default_exchange_folder: string;
  /**
   * The folder inside the exchange folder that holds task files.
   */
  exchange_subfolder: string;
  /**
   * Where each kind of work runs.
   */
  placement: WorkPlacements;
};

/**
 * `POST /api/workers/tokens`
 */
export type CreateWorkerTokenRequest = {
  name: string;
};

/**
 * A new token. `token` is the only time the secret leaves the server.
 */
export type CreatedWorkerToken = {
  token: string;
  summary: WorkerTokenSummary;
  workers: WorkersSettings;
};
