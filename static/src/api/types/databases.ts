// Types for the list of databases, sync between them and peers. The server's
// types are generated; see `src/generated/api/databases.ts`.

import type { ScanRules, SchedulerSyncKind } from '../../generated/api/databases';

export const DEFAULT_SCAN_RULES: ScanRules = {
  exclude: [],
  include: [],
  lights_must_say_light: false,
  require_object: false,
  min_exposure_seconds: null,
  match_by_position: true,
};


/** Which way a sync with a peer runs. */
export type RemoteSyncDirection = SchedulerSyncKind;
