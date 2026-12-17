export type { TsSyncSettings } from '../generated/api/databases';

export const TS_SYNC_QUERY_KEY = ['ts-sync'] as const;

export interface TsSyncJob {
  stopping: boolean;
  waiting_for: string | null;
  id: string;
  catalog_id: string | null;
  name: string;
  running: boolean;
  automatic: boolean;
  source_connected?: boolean;
  stage: string;
  pages_done: number;
  pages_total: number;
  started_at: number;
  error: string | null;
  report: { inserted: number; updated: number; grades_written: number; conflicts: number } | null;
}
