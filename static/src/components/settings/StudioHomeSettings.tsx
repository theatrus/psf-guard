import { useId, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import axios from 'axios';
import { apiClient } from '../../api/client';
import type { ApiResponse, StudioHome, StudioHomeMove, StudioHomeMovePreview } from '../../api/types';
import PathField from '../shared/PathField';
import './StudioHomeSettings.css';

const studioHomeKey = (dbId: string) => ['studio-home', dbId];

function size(bytes: number): string {
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
  if (bytes >= 1024 ** 2) return `${Math.round(bytes / 1024 ** 2)} MB`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${bytes} bytes`;
}

const count = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** The server's own message for a refused request, when it sent one. */
function reason(error: unknown): string {
  if (axios.isAxiosError<ApiResponse<unknown>>(error) && error.response?.data?.error) {
    return error.response.data.error;
  }
  return error instanceof Error ? error.message : String(error);
}

function holds(home: StudioHome): string {
  const { pictures, exports, bytes } = home.usage;
  if (pictures === 0) return 'No pictures yet';
  return `${count(pictures, 'picture', 'pictures')}, ${count(exports, 'export', 'exports')}, ${size(bytes)}`;
}

function MoveStatus({
  move,
  busy,
  onStop,
  onFinish,
  onUndo,
}: {
  move: StudioHomeMove;
  busy: boolean;
  onStop: () => void;
  onFinish: () => void;
  onUndo: () => void;
}) {
  if (move.state === 'running') {
    const copying = move.stage !== 'removing_old';
    return (
      <div className="studio-home-move" role="status">
        {copying ? (
          <>
            <span>
              Copying {move.done_files} of {count(move.total_files, 'file', 'files')} ({size(move.done_bytes)} of{' '}
              {size(move.total_bytes)}) to <code>{move.to}</code>. PSF Studio can open pictures but cannot save to
              this database until the move finishes.
            </span>
            <progress
              aria-label="PSF Studio files copied"
              max={Math.max(move.total_bytes, 1)}
              value={move.done_bytes}
            />
            <div className="studio-home-actions">
              <button type="button" className="browse-button" disabled={busy || move.stop_requested} onClick={onStop}>
                {move.stop_requested ? 'Stopping after this file…' : 'Stop move'}
              </button>
            </div>
          </>
        ) : (
          <span>
            This database now uses <code>{move.to}</code>. Removing the old copies from <code>{move.from}</code>.
          </span>
        )}
      </div>
    );
  }
  if (move.state === 'switched') {
    return (
      <div className="studio-home-move studio-home-attention" role="status">
        <span>
          This database now uses <code>{move.to}</code>. Copies of its files are still in <code>{move.from}</code>.
        </span>
        <div className="studio-home-actions">
          <button type="button" className="browse-button" disabled={busy} onClick={onFinish}>
            Remove old copies
          </button>
        </div>
      </div>
    );
  }
  return (
    <div className="studio-home-move studio-home-attention" role="status">
      <span>
        A move to <code>{move.to}</code> stopped after it copied {count(move.done_files, 'file', 'files')}. The
        files are still in <code>{move.from}</code>, and PSF Studio uses them there. Finish the move, or undo it to
        remove the copied files from the new folder.
      </span>
      <div className="studio-home-actions">
        <button type="button" className="browse-button" disabled={busy} onClick={onFinish}>
          Finish move
        </button>
        <button type="button" className="browse-button" disabled={busy} onClick={onUndo}>
          Undo move
        </button>
      </div>
    </div>
  );
}

function Preview({ preview }: { preview: StudioHomeMovePreview }) {
  const conflict = preview.conflicts > 0;
  return (
    <div className={`studio-home-preview${conflict || !preview.enough_space ? ' studio-home-attention' : ''}`} role="status">
      {preview.files === 0 && !conflict ? (
        <span>
          Nothing needs copying. The database will use <code>{preview.to}</code>.
        </span>
      ) : (
        <span>
          The move would copy {count(preview.files, 'file', 'files')} ({size(preview.bytes)}) for{' '}
          {count(preview.pictures, 'picture', 'pictures')} from <code>{preview.from}</code> to{' '}
          <code>{preview.to}</code>, then remove them from the old folder.
        </span>
      )}
      {preview.already_there > 0 && (
        <span>
          {count(preview.already_there, 'file is', 'files are')} already in the new folder with the same contents
          and will not be copied again.
        </span>
      )}
      {conflict && (
        <span>
          The new folder already holds {count(preview.conflicts, 'file', 'files')} with different contents, such as{' '}
          <code>{preview.conflicting_files[0]}</code>. PSF Guard never overwrites a file, so the move cannot start.
          Choose an empty folder.
        </span>
      )}
      {!preview.enough_space && preview.free_bytes != null && (
        <span>
          The new folder&apos;s drive has {size(preview.free_bytes)} free, and the files need {size(preview.bytes)}.
          Free some space or choose another folder.
        </span>
      )}
      {!conflict && preview.enough_space && (
        <span>PSF Studio can open pictures but cannot save to this database while the files move.</span>
      )}
    </div>
  );
}

/**
 * Where one database keeps its PSF Studio files, and the control that moves
 * them to another folder.
 */
export default function StudioHomeSettings({ dbId }: { dbId: string }) {
  const queryClient = useQueryClient();
  const fieldId = useId();
  const helpId = useId();
  const [folder, setFolder] = useState('');
  const [preview, setPreview] = useState<StudioHomeMovePreview | null>(null);
  const [error, setError] = useState<string | null>(null);

  const { data: home, error: loadError } = useQuery({
    queryKey: studioHomeKey(dbId),
    queryFn: () => apiClient.getStudioHome(dbId),
    refetchInterval: (query) => (query.state.data?.move?.state === 'running' ? 1000 : false),
  });

  const settled = (result?: StudioHome) => {
    if (result) queryClient.setQueryData(studioHomeKey(dbId), result);
    else queryClient.invalidateQueries({ queryKey: studioHomeKey(dbId) });
    queryClient.invalidateQueries({ queryKey: ['jobs'] });
  };
  const previewMove = useMutation({
    mutationFn: (to: string) => apiClient.previewStudioHomeMove(dbId, to),
    onMutate: () => {
      setError(null);
      setPreview(null);
    },
    onSuccess: setPreview,
    onError: (failure) => setError(reason(failure)),
  });
  const move = useMutation({
    mutationFn: (to: string) => apiClient.moveStudioHome(dbId, to),
    onMutate: () => setError(null),
    onSuccess: (result) => {
      setPreview(null);
      setFolder('');
      settled(result);
    },
    onError: (failure) => setError(reason(failure)),
  });
  const stop = useMutation({
    mutationFn: () => apiClient.stopStudioHomeMove(dbId),
    onSettled: () => settled(),
    onError: (failure) => setError(reason(failure)),
  });
  const undo = useMutation({
    mutationFn: () => apiClient.undoStudioHomeMove(dbId),
    onMutate: () => setError(null),
    onSuccess: settled,
    onError: (failure) => setError(reason(failure)),
  });

  const busy = previewMove.isPending || move.isPending || stop.isPending || undo.isPending;
  const typed = folder.trim();
  // A blank field goes back to the default folder, which only makes sense
  // when another folder is in use.
  const canPreview = !!home && !home.move && !busy && (typed !== '' || !home.is_default);
  const previewIsCurrent = !!preview && !previewMove.isPending;
  const canMove = previewIsCurrent && preview.conflicts === 0 && preview.enough_space && !busy;

  return (
    <fieldset className="studio-home-settings">
      <legend>PSF Studio files</legend>
      <p className="muted">
        PSF Studio saves this database&apos;s pictures to one folder on the server: each picture and its history,
        files saved from an external editor, image files that layers show, and exports. Tile stores and tool
        results are not kept there, because PSF Studio makes them again when it opens a picture.
      </p>
      {loadError && (
        <p className="studio-home-error" role="alert">
          {reason(loadError)}
        </p>
      )}
      {home && (
        <dl className="studio-home-facts">
          <dt>Folder in use</dt>
          <dd>
            <code>{home.folder}</code>
            {home.is_default && <span className="muted"> (the default, beside PSF Guard&apos;s settings)</span>}
          </dd>
          <dt>Holds</dt>
          <dd>{home.folder_error ? <span className="studio-home-error">Could not be read: {home.folder_error}</span> : holds(home)}</dd>
        </dl>
      )}
      {home?.move && (
        <MoveStatus
          move={home.move}
          busy={busy}
          onStop={() => stop.mutate()}
          onFinish={() => home.move && move.mutate(home.move.to)}
          onUndo={() => undo.mutate()}
        />
      )}
      {home && !home.move && home.last_note && (
        <p className="studio-home-note" role="status">
          {home.last_note}
        </p>
      )}
      {home && !home.move && home.last_error && (
        <p className="studio-home-error" role="alert">
          The last move failed: {home.last_error}
        </p>
      )}
      {home && !home.can_change && (
        <p className="muted">
          This server does not allow choosing folders. To move these files, restart it with
          --allow-database-management.
        </p>
      )}
      {home?.can_change && !home.move && (
        <>
          <label htmlFor={fieldId}>Move PSF Studio files to:</label>
          <PathField
            id={fieldId}
            className="file-path-input"
            dialogTitle="Select the folder for PSF Studio files"
            placeholder={home.is_default ? 'Absolute server path' : 'Absolute server path; blank moves back to the default folder'}
            aria-describedby={helpId}
            value={folder}
            disabled={busy}
            onChange={(value) => {
              setFolder(value);
              setPreview(null);
              setError(null);
            }}
          />
          <small id={helpId} className="muted studio-home-help">
            Enter a folder on the server, then preview the move. PSF Guard copies the files to the new folder
            before it removes them from the old one, and never overwrites a file that is already there. The
            move carries only PSF Studio&apos;s files: any other file in the old folder stays there. The new
            folder cannot be an image folder or one of the server&apos;s cache, stack or calibration folders.
            {!home.is_default && (
              <>
                {' '}
                Leave the field blank to move the files back to <code>{home.default_folder}</code>.
              </>
            )}
          </small>
          <div className="studio-home-actions">
            <button
              type="button"
              className="browse-button"
              disabled={!canPreview}
              onClick={() => previewMove.mutate(typed)}
            >
              {previewMove.isPending ? 'Checking…' : 'Preview move'}
            </button>
            {previewIsCurrent && (
              <button type="button" className="browse-button" disabled={!canMove} onClick={() => move.mutate(typed)}>
                {move.isPending ? 'Starting…' : 'Move files'}
              </button>
            )}
          </div>
          {previewIsCurrent && <Preview preview={preview} />}
        </>
      )}
      {error && (
        <p className="studio-home-error" role="alert">
          {error}
        </p>
      )}
    </fieldset>
  );
}
