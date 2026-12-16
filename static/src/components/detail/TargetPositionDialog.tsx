import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { isAxiosError } from 'axios';
import { apiClient } from '../../api/client';
import type { SkyPosition, TargetPositionOutcome, TargetPositionPreview } from '../../api/types';
import { formatAngle, formatDec, formatRa } from '../../utils/skyProjection';
import Dialog from '../shared/Dialog';
import './TargetPositionDialog.css';

interface Props {
  dbId: string;
  targetId: number;
  onClose: () => void;
}

const message = (error: unknown) => isAxiosError(error)
  ? error.response?.data?.error || error.message
  : error instanceof Error ? error.message : 'The request failed.';
const count = (value: number, word: string) => `${value.toLocaleString()} ${word}${value === 1 ? '' : 's'}`;
const position = (at: SkyPosition) => `${formatRa(at.ra_deg)} · ${formatDec(at.dec_deg)}`;

/** Why the target is not moved, for a preview that is not ready. */
function notOffered(preview: TargetPositionPreview): string | null {
  switch (preview.status) {
    case 'no_solves':
      return `None of this target's ${count(preview.frames, 'frame')} has a plate solve from its pixels. `
        + 'Click Solve field on a frame, or run a quality scan, then open this again.';
    case 'frames_disagree':
      return `Only ${preview.agreeing.toLocaleString()} of ${count(preview.solved, 'solved frame')} point within a quarter `
        + 'of a field of each other. PSF Guard moves a target only when most of its frames point at one place, '
        + 'so a mosaic or a drift stays as it is.';
    case 'already_there':
      return `${preview.target_name} is already within ${formatAngle(preview.move_arcsec ?? 0)} of where its frames `
        + 'point. Nothing needs to change.';
    default:
      return null;
  }
}

/** Move a target to where its solved frames agree it is. The server
 *  refuses a move whose preview is out of date and answers with a new one. */
export default function TargetPositionDialog({ dbId, targetId, onClose }: Props) {
  const client = useQueryClient();
  const [changed, setChanged] = useState<TargetPositionPreview | null>(null);
  const [moved, setMoved] = useState<Extract<TargetPositionOutcome, { result: 'moved' }> | null>(null);
  const query = useQuery({
    queryKey: ['targetPositionFromFrames', dbId, targetId],
    queryFn: () => apiClient.getTargetPositionFromFrames(dbId, targetId),
    retry: false,
    gcTime: 0,
    // The move names the positions the dialog shows; a background refetch
    // would change them without a word.
    staleTime: Infinity,
    refetchInterval: false,
    refetchOnWindowFocus: false,
  });
  const preview = changed ?? query.data ?? null;
  const move = useMutation({
    retry: false,
    mutationFn: (shown: TargetPositionPreview) =>
      apiClient.moveTargetToFrames(dbId, targetId, shown.stored, shown.measured!),
    onSuccess: (outcome) => {
      if (outcome.result === 'changed') {
        setChanged(outcome.preview);
        return;
      }
      setMoved(outcome);
      // Pointing, quality and grades of every frame of the target change.
      for (const family of ['image', 'image-quality', 'sequence-analysis', 'all-images', 'targets', 'project', 'project-scheduler', 'target-position']) {
        void client.invalidateQueries({ queryKey: ['db', dbId, family] });
      }
    },
  });
  const busy = move.isPending;
  const blocked = preview ? notOffered(preview) : null;
  const unsolved = preview ? preview.frames - preview.solved : 0;

  return (
    <Dialog
      open
      title="Fix target position"
      className="target-position-dialog"
      onClose={() => { if (!busy) onClose(); }}
      footer={moved
        ? <button type="button" className="header-button" onClick={onClose}>Close</button>
        : <>
            <button type="button" className="header-button" disabled={busy} onClick={onClose}>Cancel</button>
            <button
              type="button"
              className="action-button"
              disabled={!preview || preview.status !== 'ready' || !preview.measured || busy}
              onClick={() => preview && move.mutate(preview)}
            >
              {busy ? 'Moving...' : 'Move target'}
            </button>
          </>}
    >
      {query.isLoading && <p role="status">Reading the plate solves of the target's frames...</p>}
      {query.isError && <p className="target-position-error" role="alert">{message(query.error)}</p>}
      {moved && (
        <p role="status">
          Moved <strong>{moved.preview.target_name}</strong> to {moved.preview.stored && position(moved.preview.stored)}.
          {moved.returned_to_pending > 0 && ` ${count(moved.returned_to_pending, 'frame')} rejected as off target ${moved.returned_to_pending === 1 ? 'is' : 'are'} Pending again.`}
          {' '}Astrometry grading now measures from the new position.
        </p>
      )}
      {preview && !moved && (
        <>
          <p>
            <strong>{preview.target_name}</strong>{' '}
            {preview.stored ? <>is stored at {position(preview.stored)}.</> : 'has no stored position.'}
          </p>
          {preview.measured && preview.status !== 'frames_disagree' && (
            <p>
              {preview.agreeing.toLocaleString()} of {count(preview.solved, 'solved frame')} point
              within {formatAngle(preview.spread_arcsec ?? 0)} of {position(preview.measured)}.
            </p>
          )}
          {preview.status === 'ready' && (
            <>
              <p>
                Move target sets the target to that position
                {preview.move_arcsec != null && `, ${formatAngle(preview.move_arcsec)} from where it is now`}.
                Its frames, grades and exposure plans stay on the target.
              </p>
              {preview.off_target_rejects > 0 && (
                <p>
                  {count(preview.off_target_rejects, 'frame')} rejected as off target
                  {preview.off_target_rejects === 1 ? ' returns' : ' return'} to Pending. Other grades stay as they are.
                </p>
              )}
              {preview.off_target_kept > 0 && (
                <p>
                  {count(preview.off_target_kept, 'frame')} rejected as off target
                  {preview.off_target_kept === 1 ? ' keeps its' : ' keep their'} grade: no pixel solve shows
                  {preview.off_target_kept === 1 ? ' it' : ' them'} at the new position.
                </p>
              )}
              <p className="target-position-note">
                When N.I.N.A. uses this database, Target Scheduler points at the new position the next time it
                schedules the target.
              </p>
            </>
          )}
          {unsolved > 0 && preview.status !== 'no_solves' && (
            <p className="target-position-note">
              {count(unsolved, 'frame')} {unsolved === 1 ? 'has' : 'have'} no plate solve from{' '}
              {unsolved === 1 ? 'its' : 'their'} pixels and{' '}
              {unsolved === 1 ? 'is' : 'are'} not counted.
            </p>
          )}
          {changed && !busy && (
            <p className="target-position-error" role="alert">
              The target or its frames changed after you opened this dialog. Check the new positions, then move again.
            </p>
          )}
          {blocked && <p className="target-position-note" role="status">{blocked}</p>}
          {move.isError && <p className="target-position-error" role="alert">{message(move.error)}</p>}
        </>
      )}
    </Dialog>
  );
}
