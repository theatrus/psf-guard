// Types for remote workers and their tokens.

/** A worker token, without its secret. */
export interface WorkerTokenSummary {
  id: string;
  name: string;
  created_at: number;
}

/** A worker connected to this server, as Settings › Workers lists it. */
export interface WorkerSessionSummary {
  session: string;
  token_id: string;
  name: string;
  version: string;
  /** This server's own worker. */
  local: boolean;
  connected: boolean;
  connected_at: number;
  seconds_since_seen: number;
  threads: number;
  /** How many tasks it runs at once. */
  slots: number;
  /** The RC-Astro tools it takes, as "RC-Astro StarXTerminator 2.6.10". */
  rc_astro: string[];
  /** The Seiza stacking version it stacks builds with, when it takes them. */
  stacking_version?: string;
  /** The noise model it runs, as "noise-v1-d33 cpu f32, …". */
  noise_model?: string;
  /** The sharpen model it runs, as "sharpen-v1-s102 cpu f32, …". */
  sharpen_model?: string;
  /** The rc-astro it found. */
  rc_astro_path?: string;
  /** Each RC-Astro tool it has, with the license state the tool reports
   *  itself: no online check is made for it. Absent from an older server. */
  rc_astro_tools?: Array<{ provider: string; name: string; version: string; licensed: boolean; message?: string }>;
  /** Whether it can be asked for an online license check. */
  license_check?: boolean;
  file_mode: 'remote' | 'shared';
  /** Whether task files reach it by path. */
  exchange_shared: boolean;
  exchange_problem?: string;
  running: Array<{ label: string; fraction: number }>;
}

/** Where one kind of work runs. */
export type WorkPlacement = 'workers_first' | 'workers_only' | 'this_server';

export interface WorkersSettings {
  tokens: WorkerTokenSummary[];
  workers: WorkerSessionSummary[];
  queued: Array<{ label: string; needs: string }>;
  exchange_folder: string;
  exchange_folder_setting?: string;
  default_exchange_folder: string;
  /** The folder inside the exchange folder that holds task files. */
  exchange_subfolder: string;
  placement: { rc_astro: WorkPlacement; stack?: WorkPlacement };
}

export interface CreatedWorkerToken {
  token: string;
  summary: WorkerTokenSummary;
  workers: WorkersSettings;
}
