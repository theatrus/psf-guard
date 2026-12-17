import type { TargetPositionsStatus } from '../../api/types';

/** One catalog's target position check or move: one query, shared by the
 *  Settings section and the header's job line. */
export const targetPositionsKey = (dbId: string) => ['db', dbId, 'target-positions'] as const;

/** Polled while a run goes; at rest the status changes only when a person
 *  starts a run, which puts its status in the cache at once. */
export const TARGET_POSITIONS_POLL_MS = 1_000;

export function targetPositionsPollMs(status: TargetPositionsStatus | undefined): number | false {
  return status?.state === 'running' ? TARGET_POSITIONS_POLL_MS : false;
}
