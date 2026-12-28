import type { DirectorRigSummary } from '../../api/types';
import { describeRigNow, rigIsExposing, rigIsRunning } from '../director/rigNow';

export interface LiveSummary {
  /** "2 rigs · 1 exposing", "2 rigs · 1 running" when none is exposing, or
   *  "2 rigs · 1 online" when none is running. */
  label: string;
  /** Every rig that has ever called is running. */
  allRunning: boolean;
  /** One line per rig for the tooltip. */
  title: string;
}

/** Count the rigs for the header's Rigs tab. A rig is exposing, or running,
 *  when a fresh report from either plugin says so. */
export function liveSummary(rows: DirectorRigSummary[], nowMs: number): LiveSummary {
  const rigs = rows.length;
  const exposing = rows.filter(view => rigIsExposing(view, nowMs)).length;
  const online = rows.filter(view => view.connectivity.state === 'online').length;
  const running = rows.filter(view => rigIsRunning(view, nowMs)).length;
  const seen = rows.filter(view => view.connectivity.state !== 'never').length;
  const plural = rigs === 1 ? 'rig' : 'rigs';
  const count = exposing > 0 ? `${exposing} exposing` : running > 0 ? `${running} running` : `${online} online`;
  const label = `${rigs} ${plural} · ${count}`;
  const title = rows.map(view => `${view.catalog_name ?? view.rig.name}: ${describeRigNow(view, nowMs)}`).join('\n');
  return { label, allRunning: running > 0 && running >= seen, title };
}
