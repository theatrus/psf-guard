import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import axios from 'axios';
import { apiClient } from '../../api/client';
import type {
  ApiResponse,
  StudioExportFormat,
  StudioExportStatus,
  StudioPictureSource,
} from '../../api/types';
import { stageWords } from './rows';

/** The formats the server writes, as a person chooses between them. */
const FORMATS: { value: StudioExportFormat; label: string }[] = [
  { value: 'tiff', label: 'TIFF, 16-bit' },
  { value: 'tiff32', label: 'TIFF, 32-bit float' },
  { value: 'png', label: 'PNG, 16-bit' },
  { value: 'jpeg', label: 'JPEG, 8-bit' },
  { value: 'fits', label: 'FITS, 32-bit float' },
  { value: 'xisf', label: 'XISF, 32-bit float' },
  { value: 'avif', label: 'AVIF, HDR' },
];

/** A status request that failed this many times in a row ends the wait. */
const MAX_FAILED_POLLS = 5;
/** How long after an answer the export's status is asked for again. */
const POLL_MS = 1000;

/** The server's answer behind a failed request. A refusal with a message
 *  reaches a caller as an Error whose cause is that answer. */
function answerOf(error: unknown) {
  const cause = error instanceof Error && axios.isAxiosError(error.cause) ? error.cause : error;
  return axios.isAxiosError<ApiResponse<unknown>>(cause) ? cause.response : undefined;
}

function errorMessage(error: unknown): string {
  return answerOf(error)?.data?.error || (error instanceof Error ? error.message : String(error));
}

/** Whether the server refused the request, which asking again does not
 *  change: a draft it no longer has, or a session that ended. */
function refusal(error: unknown): number | undefined {
  const status = answerOf(error)?.status;
  return status !== undefined && status >= 400 && status < 500 ? status : undefined;
}

const FORGOTTEN = 'The server no longer has the changes this export started from, and the export stopped. '
  + 'Click Export to start it again.';

interface StudioPictureExportProps {
  dbId: string;
  documentId: string;
  projectId: number;
  /** The saved revision on the page, or its draft when it has unsaved
   *  changes. */
  source: StudioPictureSource;
  canWrite: boolean;
  /** Posts the page's edits again when the server has forgotten the draft.
   *  Resolves to whether there was a draft to post. */
  onForgotten: () => Promise<boolean>;
}

/** An export the server was asked for: what of, and whether it is kept in
 *  the picture's exports. */
interface Started {
  /** The source and the format, as one key. */
  of: string;
  kept: boolean;
  status: StudioExportStatus;
}

/**
 * Export: the server writes the final picture as a file. A person chooses
 * the format and whether the file is kept in the picture's exports, where
 * the project's list of pictures shows it with its revision. An export
 * kept there is of a saved revision; a picture with unsaved changes is
 * exported as it is on the page, to download.
 *
 * While the server writes the file, the page asks where it stands a second
 * after each answer. A refusal ends the wait with its reason. When the
 * server has forgotten the draft, the page posts its edits again and starts
 * the export again, once.
 */
export default function StudioPictureExport({
  dbId, documentId, projectId, source, canWrite, onForgotten,
}: StudioPictureExportProps) {
  const queryClient = useQueryClient();
  const formatId = useId();
  const keepId = useId();
  const [format, setFormat] = useState<StudioExportFormat>('tiff');
  const [keep, setKeep] = useState(true);
  const [started, setStarted] = useState<Started | null>(null);
  // The export whose start is on its way, and the last failure with the
  // export it was of.
  const [startingOf, setStartingOf] = useState<string | null>(null);
  const [failure, setFailure] = useState<{ of: string; message: string } | null>(null);
  const unsaved = 'draft' in source;
  const of = `${'draft' in source ? `d${source.draft}` : `r${source.revision}`}|${format}`;
  // An export of another document or format is another export: what was
  // started for the last one is not shown for this one.
  const current = started?.of === of ? started : null;
  const status = current?.status ?? null;
  // What the page shows now, for an answer that arrives later to check.
  const shownOf = useRef(of);
  useEffect(() => {
    shownOf.current = of;
  }, [of]);
  const error = failure?.of === of ? failure.message : '';
  // The drafts whose edits were posted again for an export.
  const reposted = useRef<string | null>(null);

  const start = useCallback(async (kept: boolean) => {
    setFailure(null);
    setStartingOf(of);
    try {
      const next = await apiClient.exportStudioPicture(dbId, documentId, source, format, kept);
      // The format or the picture changed meanwhile: the answer is of an
      // export the page no longer shows.
      if (shownOf.current !== of) return;
      setStarted({ of, kept, status: next });
      if (next.state === 'ready') {
        void queryClient.invalidateQueries({ queryKey: ['studioDocuments', dbId, projectId] });
      }
    } catch (refused) {
      setFailure({ of, message: errorMessage(refused) });
    } finally {
      setStartingOf((before) => (before === of ? null : before));
    }
    // `source` is named by `of`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dbId, documentId, of, format, projectId, queryClient]);

  const generating = status?.state === 'generating';
  const kept = current?.kept ?? false;
  useEffect(() => {
    if (!generating) return;
    let stopped = false;
    let timer: number | null = null;
    let failures = 0;
    const stop = (message: string) => {
      setStarted(null);
      setFailure({ of, message });
    };
    const ask = async () => {
      timer = null;
      try {
        const next = await apiClient.getStudioExportStatus(dbId, documentId, source, format, kept);
        if (stopped) return;
        failures = 0;
        setStarted((before) => (before?.of === of ? { ...before, status: next } : before));
        if (next.state === 'ready') {
          void queryClient.invalidateQueries({ queryKey: ['studioDocuments', dbId, projectId] });
        }
        if (next.state !== 'generating') return;
      } catch (failed) {
        if (stopped) return;
        const refused = refusal(failed);
        if (refused === 404 && 'draft' in source) {
          // The server keeps a picture's last few drafts. The page posts
          // its edits again, as it does for the render, and starts over.
          if (reposted.current === source.draft) return stop(FORGOTTEN);
          reposted.current = source.draft;
          const again = await onForgotten();
          if (stopped) return;
          if (!again) return stop(FORGOTTEN);
          setStarted(null);
          return void start(kept);
        }
        failures += 1;
        if (refused !== undefined || failures >= MAX_FAILED_POLLS) return stop(errorMessage(failed));
      }
      // The next question waits for this answer.
      timer = window.setTimeout(() => void ask(), POLL_MS);
    };
    timer = window.setTimeout(() => void ask(), POLL_MS);
    return () => {
      stopped = true;
      if (timer !== null) window.clearTimeout(timer);
    };
    // `source` is named by `of`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [generating, dbId, documentId, of, format, kept, projectId, queryClient, onForgotten, start]);

  if (!canWrite) return null;
  const working = generating || startingOf === of;
  return (
    <section className="studio-picture-export" aria-label="Export">
      <h3>Export</h3>
      <div className="studio-picture-choice">
        <label htmlFor={formatId}>Format</label>
        <select id={formatId} value={format} onChange={(event) => setFormat(event.target.value as StudioExportFormat)}>
          {FORMATS.map((option) => (
            <option key={option.value} value={option.value}>{option.label}</option>
          ))}
        </select>
      </div>
      <label className="studio-picture-check" htmlFor={keepId}>
        <input
          id={keepId}
          type="checkbox"
          checked={keep && !unsaved}
          disabled={unsaved}
          onChange={(event) => setKeep(event.target.checked)}
        />
        Keep in this picture's exports
      </label>
      {unsaved && (
        <p className="muted">
          The picture has unsaved changes. The export is of the picture as it is on this page, and is not
          kept in the picture's exports. Save first to keep an export with its revision.
        </p>
      )}
      <button
        type="button"
        className="stack-preview-card-action"
        disabled={working}
        onClick={() => void start(keep && !unsaved)}
      >
        {working ? 'Exporting…' : 'Export'}
      </button>
      {generating && (
        <p role="status" className="muted">{stageWords(status ?? undefined) || 'Exporting'}</p>
      )}
      {status?.state === 'ready' && (
        <p role="status">
          <a href={apiClient.studioExportFileUrl(dbId, documentId, source, format)} download>
            Download the export
          </a>
          {kept ? ' It is also kept in this picture\'s exports.' : ''}
        </p>
      )}
      {status?.state === 'ready' && status.not_drawn.length > 0 && (
        <p className="studio-picture-note">Not drawn on the server: {status.not_drawn.join(', ')}</p>
      )}
      {status?.note && status.state === 'ready' && <p className="muted">{status.note}</p>}
      {(error || status?.state === 'error') && (
        <p className="status-message error" role="alert">{error || status?.error}</p>
      )}
    </section>
  );
}
