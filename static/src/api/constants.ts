// Constants that go with the API types: the grading status values and the
// default settings the browser starts from.

import type { ScanRules } from '../generated/api/databases';
import type { AutoImportSettings } from '../generated/api/import';
import type { WbppOptions } from '../generated/api/transfer';

export const GradingStatus = {
  Pending: 0,
  Accepted: 1,
  Rejected: 2,
} as const;

export type GradingStatus = typeof GradingStatus[keyof typeof GradingStatus];

export const DEFAULT_WBPP_OPTIONS: WbppOptions = {
  quality: 'maximum',
  fast_integration: 'off',
  drizzle: 'off',
};

export const DEFAULT_AUTOIMPORT_SETTINGS: AutoImportSettings = {
  enabled: false,
  on_open: true,
  interval_minutes: 0,
  scope: 'all',
  backfill: true,
  accept_other_rigs: false,
  new_targets: 'ask',
};

export const DEFAULT_SCAN_RULES: ScanRules = {
  exclude: [],
  include: [],
  lights_must_say_light: false,
  require_object: false,
  min_exposure_seconds: null,
  match_by_position: true,
};

export const TS_SYNC_QUERY_KEY = ['ts-sync'] as const;

export const BACKUPS_QUERY_KEY = ['backups'] as const;
export const BACKUP_STATUS_QUERY_KEY = ['backups', 'status'] as const;

/** The query key of the transfer job list. */
export const TRANSFER_QUERY_KEY = ['transfers'] as const;
