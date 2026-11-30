import { useEffect, useId, useState } from 'react';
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
  { value: 'fits', label: 'FITS, 32-bit float' },
  { value: 'xisf', label: 'XISF, 32-bit float' },
  { value: 'avif', label: 'AVIF, HDR' },
];

function errorMessage(error: unknown): string {
  if (axios.isAxiosError<ApiResponse<unknown>>(error)) {
    return error.response?.data?.error || error.message;
  }
  return error instanceof Error ? error.message : String(error);
}

interface StudioPictureExportProps {
  dbId: string;
  documentId: string;
  projectId: number;
  /** The saved revision on the page, or its draft when it has unsaved
   *  changes. */
  source: StudioPictureSource;
  canWrite: boolean;
}

/**
 * Export: the server writes the final picture as a file. A person chooses
 * the format and whether the file is kept in the picture's exports, where
 * the project's list of pictures shows it with its revision. An export
 * kept there is of a saved revision; a picture with unsaved changes is
 * exported as it is on the page, to download.
 */
export default function StudioPictureExport({
  dbId, documentId, projectId, source, canWrite,
}: StudioPictureExportProps) {
  const queryClient = useQueryClient();
  const formatId = useId();
  const keepId = useId();
  const [format, setFormat] = useState<StudioExportFormat>('tiff');
  const [keep, setKeep] = useState(true);
  const [status, setStatus] = useState<StudioExportStatus | null>(null);
  const [error, setError] = useState('');
  const unsaved = 'draft' in source;
  const sourceKey = 'draft' in source ? `d${source.draft}` : `r${source.revision}`;

  // An export of another document or format is another export.
  useEffect(() => {
    setStatus(null);
    setError('');
  }, [sourceKey, format]);

  const generating = status?.state === 'generating';
  useEffect(() => {
    if (!generating) return;
    let stopped = false;
    const timer = window.setInterval(() => {
      void apiClient.getStudioExportStatus(dbId, documentId, source, format)
        .then((next) => {
          if (stopped) return;
          setStatus(next);
          if (next.state === 'ready') {
            void queryClient.invalidateQueries({ queryKey: ['studioDocuments', dbId, projectId] });
          }
        })
        .catch((failure: unknown) => {
          if (!stopped) setError(errorMessage(failure));
        });
    }, 1000);
    return () => {
      stopped = true;
      window.clearInterval(timer);
    };
    // `source` is named by `sourceKey`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [generating, dbId, documentId, sourceKey, format, projectId, queryClient]);

  const start = async () => {
    setError('');
    try {
      const next = await apiClient.exportStudioPicture(dbId, documentId, source, format, keep && !unsaved);
      setStatus(next);
      if (next.state === 'ready') {
        void queryClient.invalidateQueries({ queryKey: ['studioDocuments', dbId, projectId] });
      }
    } catch (failure) {
      setError(errorMessage(failure));
    }
  };

  if (!canWrite) return null;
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
      <button type="button" className="stack-preview-card-action" disabled={generating} onClick={() => void start()}>
        {generating ? 'Exporting…' : 'Export'}
      </button>
      {generating && (
        <p role="status" className="muted">{stageWords(status ?? undefined) || 'Exporting'}</p>
      )}
      {status?.state === 'ready' && (
        <p role="status">
          <a href={apiClient.studioExportFileUrl(dbId, documentId, source, format)} download>
            Download the export
          </a>
          {keep && !unsaved ? ' It is also kept in this picture\'s exports.' : ''}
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
