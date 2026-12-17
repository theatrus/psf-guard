import { useEffect, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { isAxiosError } from 'axios';
import { apiClient } from '../../api/client';
import type { TargetPositionsReport, TargetPositionsStatus } from '../../api/types';
import { formatAngle } from '../../utils/skyProjection';
import { targetPositionsKey, targetPositionsPollMs } from './targetPositionsJob';

/** How many misplaced targets the list shows before it counts the rest. */
const LISTED = 20;

const message = (error: unknown) => isAxiosError(error)
  ? error.response?.data?.error || error.message
  : error instanceof Error ? error.message : 'The request failed.';
const count = (value: number, one: string, many: string) => `${value.toLocaleString()} ${value === 1 ? one : many}`;

/** The query families a move changes: positions, pointing grades and the
 *  frames that returned to Pending. */
const MOVED_FAMILIES = ['image', 'image-quality', 'sequence-analysis', 'all-images', 'targets', 'project', 'project-scheduler', 'target-position'];

/** Why the other checked targets stay where they are. */
function others(report: TargetPositionsReport): string {
  const notes: string[] = [];
  if (report.in_place > 0) {
    notes.push(`${count(report.in_place, 'target is', 'targets are')} where ${report.in_place === 1 ? 'its' : 'their'} frames point.`);
  }
  if (report.no_solves > 0) {
    notes.push(`${count(report.no_solves, 'target has', 'targets have')} no frame with a plate solve from its pixels; `
      + 'a quality scan solves them.');
  }
  if (report.frames_disagree > 0) {
    notes.push(`${count(report.frames_disagree, 'target\'s frames point', 'targets\' frames point')} at several places, `
      + 'such as mosaic panels recorded under one target, so PSF Guard leaves them as they are.');
  }
  return notes.join(' ');
}

/** What this page's own move did. */
function movedNotice(status: TargetPositionsStatus): string {
  const moved = status.moved?.run === status.run ? status.moved : null;
  if (!moved) return status.state === 'stopped' ? 'Stopped. Nothing was moved.' : '';
  let text = moved.moved > 0
    ? `Moved ${count(moved.moved, 'target', 'targets')}.`
    : 'No target was moved.';
  if (moved.returned_to_pending > 0) {
    text += ` ${count(moved.returned_to_pending, 'frame', 'frames')} rejected as off target ${moved.returned_to_pending === 1 ? 'is' : 'are'} Pending again.`;
  }
  if (status.state === 'stopped') text += ' Stopped before the rest; they stay where they are.';
  if (moved.changed.length > 0) {
    text += ` ${count(moved.changed.length, 'target', 'targets')} changed since the check and stayed where `
      + `${moved.changed.length === 1 ? 'it is' : 'they are'}: ${moved.changed.slice(0, 5).join(', ')}`
      + `${moved.changed.length > 5 ? ', …' : ''}. Check again to review ${moved.changed.length === 1 ? 'it' : 'them'}.`;
  }
  return text;
}

/** Check every target's stored position against where its frames point,
 *  and move the misplaced ones at once: the catalog-wide form of Fix target
 *  position on an image. The check and the move run as the catalog's job,
 *  which the header's job line lists. Only for accounts that can edit. */
export default function TargetPositionsRepair({ dbId, dbName, canManage }: { dbId: string; dbName: string; canManage: boolean }) {
  const client = useQueryClient();
  const key = targetPositionsKey(dbId);
  const job = useQuery({
    queryKey: key,
    queryFn: () => apiClient.getTargetPositions(dbId),
    enabled: canManage,
    retry: false,
    refetchInterval: (query) => targetPositionsPollMs(query.state.data),
  });
  /** The run this page started, whose end it reports. */
  const [mine, setMine] = useState<number | null>(null);
  const [notice, setNotice] = useState('');
  const start = useMutation({
    retry: false,
    mutationFn: (begin: () => Promise<TargetPositionsStatus>) => begin(),
    onSuccess: (next) => {
      client.setQueryData(key, next);
      setMine(next.run);
      setNotice('');
    },
  });
  const stop = useMutation({
    retry: false,
    mutationFn: () => apiClient.stopTargetPositions(dbId),
    onSuccess: (next) => client.setQueryData(key, next),
  });
  const status = job.data;
  const running = status?.state === 'running';
  const finished = status && !running ? status.finished_at : null;
  useEffect(() => {
    if (!finished || !status || status.run !== mine) return;
    if (status.action === 'move') {
      setNotice(movedNotice(status));
      for (const family of MOVED_FAMILIES) void client.invalidateQueries({ queryKey: ['db', dbId, family] });
    } else if (status.state === 'stopped') {
      setNotice('Stopped before every target was checked.');
    }
    // Only a new end matters.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [finished, status?.run]);
  if (!canManage) return null;
  const report = status?.report ?? null;
  const misplaced = report?.misplaced ?? [];
  const busy = running || start.isPending;
  const failure = status?.state === 'failed' && status.run === mine ? status.error : null;
  const error = start.error ?? stop.error;
  const moveAll = () => start.mutate(() => apiClient.moveTargetPositions(dbId, misplaced.map((target) => ({
    target_id: target.target_id,
    from: target.stored,
    to: target.measured!,
  }))));
  return (
    <div className={`settings-note${misplaced.length > 0 ? ' settings-warning' : ''}`} role="group" aria-label={`Target positions in ${dbName}`}>
      <p>
        <strong>Target positions.</strong>{' '}
        A target stored away from where its frames point marks those frames off target.
        Check target positions measures each target from its frames' plate solves.
      </p>
      <p>
        <button type="button" className="browse-button" disabled={busy}
          onClick={() => start.mutate(() => apiClient.checkTargetPositions(dbId))}>
          {running && status?.action === 'check' ? 'Checking…' : 'Check target positions'}
        </button>
      </p>
      {running && status && <p role="status" aria-label="Target position progress">
        {status.title} · {status.label}{' '}
        <button type="button" className="browse-button" disabled={stop.isPending} onClick={() => stop.mutate()}
          title={status.action === 'move' ? 'Stop the move; targets already moved stay moved' : 'Stop the check'}>
          Stop
        </button>
      </p>}
      {report && !running && <>
        {misplaced.length === 0
          ? <p role="status">No checked target is stored away from where its frames point. {others(report)}</p>
          : <>
              <p>
                <strong>{count(misplaced.length, 'target is', 'targets are')} stored away from where {misplaced.length === 1 ? 'its' : 'their'} frames point.</strong>
              </p>
              <ul data-testid="misplaced-targets">
                {misplaced.slice(0, LISTED).map((target) => <li key={target.target_id}>
                  {target.target_name}: {formatAngle(target.move_arcsec ?? 0)} away;{' '}
                  {target.agreeing.toLocaleString()} of {count(target.solved, 'solved frame', 'solved frames')} agree
                  {target.off_target_rejects > 0 && `; ${count(target.off_target_rejects, 'off-target reject returns', 'off-target rejects return')} to Pending`}
                </li>)}
                {misplaced.length > LISTED && <li>and {count(misplaced.length - LISTED, 'other', 'others')}</li>}
              </ul>
              <p>
                <button type="button" className="browse-button" disabled={busy} onClick={moveAll}>
                  {`Move ${count(misplaced.length, 'target', 'targets')}`}
                </button>{' '}
                PSF Guard stores where each target's frames agree as its J2000 position. The targets keep their
                frames, grades and exposure plans. A frame rejected as off target returns to Pending when its own
                plate solve agrees with the new position. When N.I.N.A. uses this database, Target Scheduler
                points at the new positions the next time it schedules the targets.
              </p>
              {others(report) && <p>{others(report)}</p>}
            </>}
      </>}
      {notice && !running && <p role="status">{notice}</p>}
      {failure && <p className="settings-error" role="alert">{failure}</p>}
      {error && <p className="settings-error" role="alert">{message(error)}</p>}
    </div>
  );
}
