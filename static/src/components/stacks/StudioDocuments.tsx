import { useMemo, useState } from 'react';
import { Link, useLocation } from 'react-router-dom';
import type { ReactNode } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import axios from 'axios';
import { apiClient } from '../../api/client';
import type {
  ApiResponse,
  StudioDocumentSummary,
  StudioRenderPreviewDescriptor,
} from '../../api/types';
import { useAsyncImage } from '../../hooks/useAsyncImage';
import { studioLink } from '../../utils/studioLink';
import { picturesOfProject, refreshFinishedPictures, useFinishedPictures } from '../finishedPictures/pictureQueries';
import { useOpenInStudio } from '../../utils/useOpenInStudio';
import { PROCESSING_SETUPS_QUERY_KEY } from './defaultColorSetup';
import { studioDocumentsKey, useStudioDocuments } from './studioDocumentsQuery';
import { studioPicturePath } from '../studioPicture/rows';
import { groupByTarget } from './studioDocumentGroups';

function errorMessage(error: unknown): string {
  if (axios.isAxiosError<ApiResponse<unknown>>(error)) {
    return error.response?.data?.error || error.message;
  }
  return error instanceof Error ? error.message : String(error);
}

function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024 / 1024).toFixed(1)} GB`;
  if (bytes >= 1024 * 1024) return `${Math.round(bytes / 1024 / 1024)} MB`;
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

function formatDate(seconds: number): string {
  return new Date(seconds * 1000).toLocaleString(undefined, {
    dateStyle: 'medium',
    timeStyle: 'short',
  });
}

/** What a picture is called when nothing better names it. */
const UNTITLED_PICTURE = 'Untitled picture';

/**
 * A document's name for a person. A picture made from a stack file stored
 * under its hash took that hash as its name; it reads as "Untitled picture".
 */
function shownName(name: string): string {
  let bare = name.trim();
  while (bare.endsWith(' (copy)')) bare = bare.slice(0, -' (copy)'.length).trimEnd();
  if (bare === '' || /^[0-9a-f]{16,}$/i.test(bare)) return UNTITLED_PICTURE;
  return name;
}

/** Who a server without accounts records as saving. */
const NO_ACCOUNT = 'this computer';

/**
 * Who saved a document's newest revision, and from which computer. A
 * server without accounts records every save as by "this computer", so that
 * save reads by the computer it came from.
 */
function savedBy(document: StudioDocumentSummary): string {
  const from = document.saved_from;
  if (from && document.saved_by === NO_ACCOUNT) return `saved from ${from}`;
  if (from) return `saved by ${document.saved_by} from ${from}`;
  return `saved by ${document.saved_by}`;
}

/** The server's render of a document's newest revision. */
interface ServerRender {
  /** The picture's image: the server's render once it is ready, and until
   *  then, or when the server cannot render the picture, the preview PSF
   *  Studio uploaded. */
  picture: ReactNode;
  /** What the document asks for that the server's render does not have. */
  notDrawn: string[];
  /** Why the server could not run each tool it left out. */
  reasons: string[];
}

/**
 * Shows the server's render of a document's newest revision where the
 * uploaded preview was. The server prepares and renders the picture when
 * the image is first asked for, and the shared preview poller loads it
 * once it is ready. The uploaded preview stays meanwhile, and when the
 * server cannot render the picture, as one made from stack files on
 * another computer.
 */
function ServerRendered({
  dbId,
  document,
  children,
}: {
  dbId: string;
  document: StudioDocumentSummary;
  children: (render: ServerRender) => ReactNode;
}) {
  const descriptor = useMemo<StudioRenderPreviewDescriptor>(
    () => ({ kind: 'studio_render', documentId: document.id, revision: document.revision, size: 'screen' }),
    [document.id, document.revision],
  );
  const image = useAsyncImage(
    dbId,
    apiClient.studioRenderUrl(dbId, document.id, document.revision),
    descriptor,
  );
  const ready = image.state === 'ready';
  const status = useQuery({
    queryKey: ['studioRenderStatus', dbId, document.id, document.revision],
    queryFn: () => apiClient.getStudioRenderStatus(dbId, document.id, document.revision),
    enabled: ready,
  });
  const picture = (
    <>
      {/* Kept in the page while it loads, so the poller can load it again. */}
      {image.state !== 'error' && (
        <img
          className="studio-document-preview"
          src={image.src}
          alt=""
          hidden={!ready}
          data-testid="studio-server-render"
          onLoad={image.onLoad}
          onError={image.onError}
        />
      )}
      {!ready && (document.preview ? (
        <img
          className="studio-document-preview"
          src={apiClient.studioFileUrl(dbId, document.preview)}
          alt=""
          data-testid="studio-uploaded-preview"
        />
      ) : (
        <div className="studio-document-preview studio-document-no-preview" aria-hidden="true" />
      ))}
    </>
  );
  return children({
    picture,
    notDrawn: ready ? status.data?.not_drawn ?? [] : [],
    reasons: ready ? status.data?.tools_unavailable ?? [] : [],
  });
}

interface StudioDocumentsProps {
  dbId: string;
  projectId: number;
  canWrite: boolean;
  /** The target the page is scoped to. Only its pictures are listed. */
  targetId?: number | null;
  /** The project's targets, when the caller has them. */
  targets?: { id: number; name: string }[];
}

/**
 * The project's PSF Studio documents: what each was last saved as, its
 * exports, and **Open in PSF Studio**. An editor can save a document as a
 * Color processing setup or delete it.
 */
export default function StudioDocuments({ dbId, projectId, canWrite, targetId, targets: known }: StudioDocumentsProps) {
  const queryClient = useQueryClient();
  const location = useLocation();
  const studio = useOpenInStudio(dbId, projectId);
  const serverOrigin = studio.origin;
  const targets = useQuery({
    queryKey: ['studioDocumentTargets', dbId, projectId],
    queryFn: () => apiClient.getTargets(dbId, projectId),
    enabled: !known,
  });
  const queryKey = studioDocumentsKey(dbId, projectId);
  const documents = useStudioDocuments(dbId, projectId);
  const [status, setStatus] = useState<{ id: string; text: string; error: boolean } | null>(null);
  const [naming, setNaming] = useState<{ id: string; name: string } | null>(null);
  const [renaming, setRenaming] = useState<{ id: string; name: string } | null>(null);

  const remove = useMutation({
    mutationFn: (document: StudioDocumentSummary) => apiClient.deleteStudioDocument(dbId, document.id),
    onSuccess: () => void queryClient.invalidateQueries({ queryKey }),
    onError: (error, document) => setStatus({ id: document.id, text: errorMessage(error), error: true }),
  });
  const rename = useMutation({
    mutationFn: ({ id, name }: { id: string; name: string }) =>
      apiClient.renameStudioDocument(dbId, id, name),
    onSuccess: () => {
      setRenaming(null);
      void queryClient.invalidateQueries({ queryKey });
    },
    onError: (error, { id }) => setStatus({ id, text: errorMessage(error), error: true }),
  });
  const finished = picturesOfProject(useFinishedPictures().data, dbId, projectId);
  const finish = useMutation({
    mutationFn: (document: StudioDocumentSummary) => apiClient.addStudioFinishedPicture({
      catalog: dbId,
      project_id: projectId,
      document_id: document.id,
    }),
    onSuccess: (_, { id }) => {
      setStatus({ id, text: 'Added to Finished pictures. The Sky shows it once its place is found.', error: false });
      void refreshFinishedPictures(queryClient);
    },
    onError: (error, { id }) => setStatus({ id, text: errorMessage(error), error: true }),
  });
  const saveSetup = useMutation({
    mutationFn: async ({ id, name }: { id: string; name: string }) => {
      const settings = await apiClient.getStudioDocumentProcessing(dbId, id);
      return apiClient.saveProcessingSetup(name, 'color', settings);
    },
    onSuccess: (setup, { id }) => {
      setNaming(null);
      setStatus({ id, text: `Saved as the Color setup “${setup.name}”.`, error: false });
      void queryClient.invalidateQueries({ queryKey: PROCESSING_SETUPS_QUERY_KEY });
    },
    onError: (error, { id }) => setStatus({ id, text: errorMessage(error), error: true }),
  });

  const confirmDelete = (document: StudioDocumentSummary) => {
    const exports = document.exports.length;
    const question =
      `Delete the Studio document “${shownName(document.name)}” and its saved revisions` +
      (exports > 0 ? `, and its ${exports} export${exports === 1 ? '' : 's'}` : '') +
      '? Files no other document uses are deleted from the server. This cannot be undone. ' +
      'A copy open in PSF Studio stays on that computer.';
    if (window.confirm(question)) remove.mutate(document);
  };

  if (documents.isLoading) return null;
  if (documents.isError) {
    return <div className="status-message error">{errorMessage(documents.error)}</div>;
  }
  const list = (documents.data ?? []).filter(
    (document) => targetId == null || document.target_id === targetId,
  );
  if (list.length === 0) return null;
  // The picture's page is scoped by these, also when this page is not.
  const scope = new URLSearchParams(location.search);
  scope.set('db', dbId);
  scope.set('project', String(projectId));
  const groups = groupByTarget(list, known ?? targets.data ?? [], projectId);

  return (
    <section className="studio-documents" aria-labelledby="studio-documents-title">
      <div className="studio-documents-heading">
        <div className="stack-preview-eyebrow">PSF Studio</div>
        <h3 id="studio-documents-title">PSF Studio documents</h3>
        <p>
          Pictures edited in PSF Studio from this project's stacks. The color stacks they
          were made from are listed after them.
        </p>
      </div>
      {studio.error && <span className="status-message error" role="alert">{studio.error}</span>}
      {groups.map((group) => (
      <section
        key={group.key}
        className="studio-document-group"
        aria-label={group.target ?? 'Pictures with no target in this project'}
      >
      <h4>{group.target ?? 'Pictures with no target in this project'}</h4>
      <ul>
        {group.documents.map((document) => {
          const target = document.target_id;
          return (
            <ServerRendered key={document.id} dbId={dbId} document={document}>
              {(server) => (
            <li className="studio-document">
              {server.picture}
              <div className="studio-document-main">
                {renaming?.id === document.id ? (
                  <form
                    className="studio-document-setup"
                    onSubmit={(event) => {
                      event.preventDefault();
                      if (renaming.name.trim()) rename.mutate({ id: document.id, name: renaming.name.trim() });
                    }}
                  >
                    <label>
                      Name{' '}
                      <input
                        value={renaming.name}
                        onChange={(event) => setRenaming({ id: document.id, name: event.target.value })}
                        maxLength={120}
                        autoFocus
                      />
                    </label>
                    <button type="submit" className="save-button" disabled={rename.isPending}>
                      {rename.isPending ? 'Renaming…' : 'Rename'}
                    </button>
                    <button type="button" className="cancel-button" onClick={() => setRenaming(null)}>
                      Cancel
                    </button>
                  </form>
                ) : (
                  <strong>{shownName(document.name)}</strong>
                )}
                <span className="muted">
                  Revision {document.revision}, {savedBy(document)} on {formatDate(document.saved_at)}
                </span>
                {server.notDrawn.length > 0 && (
                  <span
                    className="studio-document-not-drawn"
                    title={server.reasons.length > 0 ? server.reasons.join('\n') : undefined}
                  >
                    Not drawn on the server: {server.notDrawn.join(', ')}
                  </span>
                )}
                {document.exports.length > 0 && (
                  <ul className="studio-document-exports" aria-label="Exports">
                    {document.exports.map((exported) => (
                      <li key={`${exported.sha256}-${exported.saved_at}`}>
                        <a href={apiClient.studioFileUrl(dbId, exported.sha256)} download={exported.name}>
                          {exported.name}
                        </a>{' '}
                        <span className="muted">
                          {formatBytes(exported.size)}, from revision {exported.revision}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}
                {naming?.id === document.id && (
                  <form
                    className="studio-document-setup"
                    onSubmit={(event) => {
                      event.preventDefault();
                      if (naming.name.trim()) saveSetup.mutate({ id: document.id, name: naming.name.trim() });
                    }}
                  >
                    <label>
                      Setup name{' '}
                      <input
                        value={naming.name}
                        onChange={(event) => setNaming({ id: document.id, name: event.target.value })}
                        maxLength={64}
                        autoFocus
                      />
                    </label>
                    <button type="submit" className="save-button" disabled={saveSetup.isPending}>
                      {saveSetup.isPending ? 'Saving…' : 'Save setup'}
                    </button>
                    <button type="button" className="cancel-button" onClick={() => setNaming(null)}>
                      Cancel
                    </button>
                  </form>
                )}
                {status?.id === document.id && (
                  <span className={status.error ? 'status-message error' : 'muted'} role="status">
                    {status.text}
                  </span>
                )}
              </div>
              <div className="studio-document-actions">
                <Link
                  className="stack-preview-card-action"
                  to={studioPicturePath(scope, document.id, document.revision)}
                  title={canWrite
                    ? "Opens the picture's page: its tree, the server's render of each row, and the settings that need no canvas."
                    : "Opens the picture's page: its tree and the server's render of each row."}
                >
                  Open in PSF Guard
                </Link>
                {serverOrigin && target !== undefined && (
                  <a
                    className="stack-preview-card-action"
                    href={studioLink(serverOrigin, dbId, projectId, target, undefined, document.id)}
                    onClick={(event) => void studio.open(event, target, document.id)}
                    title="PSF Studio opens this document, with the target's current channel stacks. PSF Studio must be installed on this computer."
                  >
                    Open in PSF Studio
                  </a>
                )}
                {canWrite && (
                  <button
                    type="button"
                    className="stack-preview-card-action"
                    onClick={() => {
                      setStatus(null);
                      setNaming({ id: document.id, name: shownName(document.name).slice(0, 64) });
                    }}
                    title="Saves the document's steps as a Color processing setup, which color previews can start from. Works when every step is one PSF Guard's color pipeline runs."
                  >
                    Save as a Color setup
                  </button>
                )}
                {canWrite && !finished.some((picture) => picture.studio?.document_id === document.id) && (
                  <button
                    type="button"
                    className="stack-preview-card-action"
                    onClick={() => finish.mutate(document)}
                    disabled={finish.isPending}
                    title="Add to Finished pictures, which the Sky shows"
                  >
                    Use as finished picture
                  </button>
                )}
                {canWrite && renaming?.id !== document.id && (
                  <button
                    type="button"
                    className="stack-preview-card-action"
                    onClick={() => {
                      setStatus(null);
                      const name = shownName(document.name);
                      setRenaming({ id: document.id, name: name === UNTITLED_PICTURE ? '' : name });
                    }}
                    title="Renames the document here and in PSF Studio. Adds no revision."
                  >
                    Rename
                  </button>
                )}
                {canWrite && (
                  <button
                    type="button"
                    className="stack-preview-card-action remove-button"
                    onClick={() => confirmDelete(document)}
                    disabled={remove.isPending}
                  >
                    Delete
                  </button>
                )}
              </div>
            </li>
              )}
            </ServerRendered>
          );
        })}
      </ul>
      </section>
      ))}
    </section>
  );
}
