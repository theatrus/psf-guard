import { useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import {
  UNSAFE_DataRouterContext,
  useBlocker,
  useNavigate,
  useParams,
  type Blocker,
} from 'react-router-dom';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import axios from 'axios';
import { apiClient } from '../api/client';
import type {
  ApiResponse,
  StudioDocumentRecord,
  StudioEditCommand,
  StudioPictureSource,
  StudioPictureTree,
  StudioRenderPreviewDescriptor,
  StudioTreeRow,
} from '../api/types';
import { EDITOR_ONLY } from '../api/stepControls';
import { useAccess } from '../auth/access';
import { useAsyncImage } from '../hooks/useAsyncImage';
import { useUnsavedChanges } from '../hooks/useUnsavedChanges';
import { useLatestSearchParams, useUrlParams } from '../hooks/useUrlState';
import { studioLink } from '../utils/studioLink';
import { useOpenInStudio } from '../utils/useOpenInStudio';
import { withCommand, withCommands } from './studioPicture/edits';
import StudioPictureControls from './studioPicture/StudioPictureControls';
import StudioPictureExport from './studioPicture/StudioPictureExport';
import StudioPictureTreeView from './studioPicture/StudioPictureTree';
import { isLayerRow, stageWords } from './studioPicture/rows';
import './studioPicture/StudioPicture.css';

/** How long a slider rests before its value is sent to the server. */
const SETTLE_MS = 250;
/** Who a server without accounts records as saving. */
const NO_ACCOUNT = 'this computer';
/** What a revision saved on this page records as where it was saved. */
const SAVED_ON_THE_WEB = 'PSF Guard web';

/** The server's answer behind a failed request. A refusal with a message
 *  reaches a caller as an Error whose cause is that answer. */
function answerOf<T>(error: unknown) {
  const cause = error instanceof Error && axios.isAxiosError(error.cause) ? error.cause : error;
  return axios.isAxiosError<ApiResponse<T>>(cause) ? cause.response : undefined;
}

function errorMessage(error: unknown): string {
  return answerOf(error)?.data?.error || (error instanceof Error ? error.message : String(error));
}

function statusOf(error: unknown): number | undefined {
  return answerOf(error)?.status;
}

function formatDate(seconds: number): string {
  return new Date(seconds * 1000).toLocaleString(undefined, {
    dateStyle: 'medium',
    timeStyle: 'short',
  });
}

/** Who saved a revision and where, as the project's list of pictures words
 *  it. */
function savedBy(saved: { saved_by: string; saved_from?: string }): string {
  const from = saved.saved_from === SAVED_ON_THE_WEB ? 'PSF Guard' : saved.saved_from;
  if (from && saved.saved_by === NO_ACCOUNT) return `saved from ${from}`;
  if (from) return `saved by ${saved.saved_by} from ${from}`;
  return `saved by ${saved.saved_by}`;
}

/** The edits made on the page since the saved revision, and the draft the
 *  server made of them. */
interface Session {
  commands: StudioEditCommand[];
  draft: string | null;
  tree: StudioPictureTree | null;
  changed: string[];
}

const NO_EDITS: Session = { commands: [], draft: null, tree: null, changed: [] };

interface PictureEdits {
  session: Session;
  /** Whether an edit waits to be sent or is on its way. */
  busy: boolean;
  error: string;
  send: (command: StudioEditCommand, moving?: boolean) => void;
  /** Resolves once every edit made so far is answered, with the session
   *  as it then is. */
  settled: () => Promise<Session>;
  /** Posts every edit again from the saved revision, which gives the
   *  server back a draft it no longer has. */
  repost: () => Promise<Session>;
  discard: () => void;
}

/**
 * The page's edits, sent to the server in order. A slider that moves sends
 * its last value once it rests, and a later edit of the same setting takes
 * the place of one not sent yet. Each request starts from the draft the one
 * before it made. When the server no longer has that draft, every edit
 * since the saved revision is posted again, which makes the same draft.
 */
function usePictureEdits(dbId: string, documentId: string, revision: number): PictureEdits {
  const [session, setSession] = useState<Session>(NO_EDITS);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const sessionRef = useRef(session);
  const queue = useRef<StudioEditCommand[]>([]);
  const flight = useRef<Promise<void> | null>(null);
  const timer = useRef<number | null>(null);
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
      if (timer.current !== null) window.clearTimeout(timer.current);
    };
  }, []);

  const commit = useCallback((next: Session) => {
    sessionRef.current = next;
    if (live.current) setSession(next);
  }, []);

  const flush = useCallback((): Promise<void> => {
    if (timer.current !== null) {
      window.clearTimeout(timer.current);
      timer.current = null;
    }
    if (flight.current) return flight.current;
    const run = async () => {
      while (queue.current.length > 0) {
        const batch = queue.current.splice(0);
        const before = sessionRef.current;
        try {
          let answer;
          let commands;
          try {
            answer = await apiClient.editStudioPicture(
              dbId,
              documentId,
              before.draft ? { draft: before.draft } : { revision },
              batch,
            );
            commands = withCommands(before.commands, answer.commands);
          } catch (failure) {
            // The server keeps a picture's last few drafts. One it has
            // forgotten is made again from the saved revision.
            if (statusOf(failure) !== 404 || !before.draft) throw failure;
            answer = await apiClient.editStudioPicture(
              dbId,
              documentId,
              { revision },
              [...before.commands, ...batch],
            );
            commands = answer.commands;
          }
          commit({ commands, draft: answer.draft, tree: answer.tree, changed: answer.changed });
          if (live.current) setError('');
        } catch (failure) {
          // The edit is dropped: the controls show the picture as the
          // server has it.
          if (live.current) setError(errorMessage(failure));
        }
      }
    };
    const started = run().finally(() => {
      flight.current = null;
      if (live.current) setBusy(queue.current.length > 0);
    });
    flight.current = started;
    return started;
  }, [commit, dbId, documentId, revision]);

  const send = useCallback((command: StudioEditCommand, moving = false) => {
    queue.current = withCommand(queue.current, command);
    setBusy(true);
    if (timer.current !== null) window.clearTimeout(timer.current);
    if (moving) {
      timer.current = window.setTimeout(() => {
        timer.current = null;
        void flush();
      }, SETTLE_MS);
    } else {
      timer.current = null;
      void flush();
    }
  }, [flush]);

  const settled = useCallback(async () => {
    while (queue.current.length > 0 || flight.current) {
      await flush();
    }
    return sessionRef.current;
  }, [flush]);

  const repost = useCallback(async () => {
    const before = await settled();
    if (before.commands.length === 0) return before;
    const answer = await apiClient.editStudioPicture(dbId, documentId, { revision }, before.commands);
    const next = { commands: answer.commands, draft: answer.draft, tree: answer.tree, changed: before.changed };
    commit(next);
    return next;
  }, [commit, dbId, documentId, revision, settled]);

  const discard = useCallback(() => {
    queue.current = [];
    if (timer.current !== null) {
      window.clearTimeout(timer.current);
      timer.current = null;
    }
    commit(NO_EDITS);
    setBusy(false);
    setError('');
  }, [commit]);

  return { session, busy, error, send, settled, repost, discard };
}

interface PictureRenderProps {
  dbId: string;
  documentId: string;
  source: StudioPictureSource;
  place: string;
  alt: string;
  /** Posts the page's edits again when the server has forgotten the draft.
   *  Resolves to whether there was a draft to post. */
  onForgotten: () => Promise<boolean>;
}

/**
 * The server's render of the selected row. The image is asked for at once
 * and the shared preview poller follows it while the server prepares and
 * renders. The picture rendered before stays on screen until the new one
 * has loaded, with what the server is doing over it.
 */
function PictureRender({ dbId, documentId, source, place, alt, onForgotten }: PictureRenderProps) {
  const [attempt, setAttempt] = useState(0);
  const src = apiClient.studioPictureRenderUrl(dbId, documentId, source, place, 'screen', attempt);
  const draft = 'draft' in source ? source.draft : undefined;
  const revision = 'revision' in source ? source.revision : undefined;
  const descriptor = useMemo<StudioRenderPreviewDescriptor>(
    () => ({ kind: 'studio_render', documentId, revision, draft, place, size: 'screen' }),
    [documentId, revision, draft, place],
  );
  const image = useAsyncImage(dbId, src, descriptor);
  // The last picture that loaded, kept on screen while the next renders.
  const [shown, setShown] = useState<string | null>(null);
  const ready = image.state === 'ready';
  const pending = image.state === 'loading' || image.state === 'generating';
  const statusSource = useMemo<StudioPictureSource>(
    () => (draft !== undefined ? { draft } : { revision: revision ?? 0 }),
    [draft, revision],
  );
  const status = useQuery({
    queryKey: ['studioPictureRenderStatus', dbId, documentId, draft ?? revision, place, ready],
    queryFn: () => apiClient.getStudioPictureRenderStatus(dbId, documentId, statusSource, place),
    enabled: image.state === 'generating' || ready,
    refetchInterval: image.state === 'generating' ? 1000 : false,
    retry: false,
  });

  // A draft the server has forgotten is posted again, once for each draft.
  const reposted = useRef<string | null>(null);
  useEffect(() => {
    if (image.state !== 'error' || draft === undefined || reposted.current === draft) return;
    reposted.current = draft;
    void onForgotten().then((again) => {
      if (again) setAttempt((count) => count + 1);
    });
  }, [image.state, draft, onForgotten]);

  const doing = stageWords(status.data);
  const notDrawn = ready ? status.data?.not_drawn ?? [] : [];
  const unavailable = ready ? status.data?.tools_unavailable ?? [] : [];
  return (
    <div className="studio-picture-view">
      <div className="studio-picture-canvas" aria-busy={pending} data-testid="studio-picture-canvas">
        {shown && !ready && (
          <img className="studio-picture-image" src={shown} alt="" data-testid="studio-picture-previous" />
        )}
        {image.state !== 'error' && (
          <img
            // One element for each address, so a picture that was loaded is
            // not shown under the address of the one still rendering.
            key={src}
            className="studio-picture-image"
            src={image.src}
            alt={alt}
            hidden={!ready}
            data-testid="studio-picture-render"
            onLoad={() => {
              setShown(image.src);
              image.onLoad();
            }}
            onError={image.onError}
          />
        )}
        {pending && (
          <p className="studio-picture-rendering" role="status">
            <span className="loading-spinner" aria-hidden="true" />
            {doing ? `Rendering. ${doing}` : 'Rendering'}
          </p>
        )}
        {image.state === 'error' && (
          <p className="status-message error" role="alert">
            {image.error ?? 'The server could not render this picture.'}
          </p>
        )}
      </div>
      {notDrawn.length > 0 && (
        <p className="studio-picture-note">Not drawn on the server: {notDrawn.join(', ')}</p>
      )}
      {unavailable.length > 0 && (
        <ul className="studio-picture-note" aria-label="Tools the server cannot run">
          {unavailable.map((reason) => <li key={reason}>{reason}</li>)}
        </ul>
      )}
    </div>
  );
}

/** A newer revision another save made while this page had edits. */
interface Conflict {
  revision: number;
  saved_at: number;
  saved_by: string;
  saved_from?: string;
}

interface LeaveGuardProps {
  dirty: boolean;
  /** Whether a navigation leaves the page's picture and revision. */
  leaves: (next: { pathname: string; search: string }) => boolean;
  children: (blocker: Blocker | null) => ReactNode;
}

/** Holds a link that leaves the page while it has unsaved changes. Leaving
 *  by a link can only be held under a data router, which the app uses. */
function LeaveGuard(props: LeaveGuardProps) {
  return useContext(UNSAFE_DataRouterContext)
    ? <BlockingLeaveGuard {...props} />
    : <>{props.children(null)}</>;
}

function BlockingLeaveGuard({ dirty, leaves, children }: LeaveGuardProps) {
  const blocker = useBlocker(({ nextLocation }) => dirty && leaves(nextLocation));
  return <>{children(blocker)}</>;
}

interface EditorProps {
  dbId: string;
  documentId: string;
  revision: number;
  projectId: number | null;
}

/** The page for one revision of a picture. */
function StudioPictureEditor({ dbId, documentId, revision, projectId }: EditorProps) {
  const access = useAccess();
  const canWrite = access.canWrite;
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const latestParams = useLatestSearchParams();
  const { getParam, updateParams } = useUrlParams();
  const saved = useQuery({
    queryKey: ['studioPictureTree', dbId, documentId, revision],
    queryFn: () => apiClient.getStudioPictureTree(dbId, documentId, { revision }),
    retry: false,
    refetchInterval: false,
    staleTime: Number.POSITIVE_INFINITY,
  });
  // Whether a newer revision was saved elsewhere, such as in PSF Studio.
  const newest = useQuery({
    queryKey: ['studioPictureNewest', dbId, documentId],
    queryFn: () => apiClient.getStudioPictureTree(dbId, documentId),
    retry: false,
    refetchInterval: 30000,
  });
  const edits = usePictureEdits(dbId, documentId, revision);
  const { session } = edits;
  const tree = session.tree ?? saved.data;
  const dirty = session.commands.length > 0 || edits.busy;
  useUnsavedChanges('this picture', dirty && canWrite);

  const [openInputs, setOpenInputs] = useState<ReadonlySet<string>>(new Set());
  const rowParam = getParam('row');
  const selected = useMemo(() => {
    const rows = tree?.rows ?? [];
    return rows.find((row) => row.key === rowParam) ?? rows[0];
  }, [tree, rowParam]);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState('');
  const [conflict, setConflict] = useState<Conflict | null>(null);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  // Set while the page itself moves to another revision, so the move is
  // not held as leaving with unsaved changes.
  const moving = useRef(false);

  const projectIdOfTree = tree?.project_id ?? projectId ?? 0;
  const studio = useOpenInStudio(dbId, projectIdOfTree);
  const target = tree?.target_id;
  const openInStudio = studio.origin && target !== undefined ? (
    <a
      className="stack-preview-card-action"
      href={studioLink(studio.origin, dbId, projectIdOfTree, target, undefined, documentId)}
      onClick={(event) => void studio.open(event, target, documentId)}
      title="PSF Studio opens this picture, with the target's current channel stacks. PSF Studio must be installed on this computer."
    >
      Open in PSF Studio
    </a>
  ) : null;

  const openRevision = useCallback((next: number) => {
    moving.current = true;
    edits.discard();
    void queryClient.invalidateQueries({ queryKey: ['studioDocuments', dbId] });
    void queryClient.invalidateQueries({ queryKey: ['studioPictureNewest', dbId, documentId] });
    updateParams({ revision: next });
  }, [dbId, documentId, edits, queryClient, updateParams]);

  // `thenOpen` moves the page to the revision the save wrote. A save made
  // on the way out of the page leaves that to the link that was held.
  const save = useCallback(async (thenOpen = true): Promise<boolean> => {
    setSaving(true);
    setSaveError('');
    try {
      let current = await edits.settled();
      if (!current.draft) return true;
      let record: StudioDocumentRecord;
      try {
        record = await apiClient.saveStudioPicture(dbId, documentId, current.draft, revision);
      } catch (failure) {
        // The server keeps a picture's last few drafts: one it has
        // forgotten is posted again, and then saved.
        if (statusOf(failure) !== 404) throw failure;
        current = await edits.repost();
        if (!current.draft) return true;
        record = await apiClient.saveStudioPicture(dbId, documentId, current.draft, revision);
      }
      const written = record.revisions[record.revisions.length - 1];
      if (thenOpen) {
        openRevision(written.revision);
      } else {
        moving.current = true;
        edits.discard();
        void queryClient.invalidateQueries({ queryKey: ['studioDocuments', dbId] });
      }
      return true;
    } catch (failure) {
      const answer = answerOf<StudioDocumentRecord>(failure);
      const record = answer?.status === 409 ? answer.data?.data : undefined;
      const current = record?.revisions[record.revisions.length - 1];
      if (current) setConflict(current);
      else setSaveError(errorMessage(failure));
      return false;
    } finally {
      setSaving(false);
    }
  }, [dbId, documentId, edits, openRevision, queryClient, revision]);

  const leaves = useCallback((next: { pathname: string; search: string }) => {
    if (moving.current) return false;
    if (next.pathname !== `/studio-picture/${encodeURIComponent(documentId)}`
      && next.pathname !== `/studio-picture/${documentId}`) return true;
    const params = new URLSearchParams(next.search);
    return params.get('db') !== dbId || params.get('revision') !== String(revision);
  }, [dbId, documentId, revision]);

  const { repost } = edits;
  const onForgotten = useCallback(async () => {
    try {
      return (await repost()).draft !== null;
    } catch {
      return false;
    }
  }, [repost]);

  const changed = useMemo(() => new Set(session.changed), [session.changed]);

  if (saved.isLoading) return <p className="studio-picture-page muted" role="status">Loading the picture…</p>;
  if (saved.isError || !tree || !selected) {
    return (
      <div className="studio-picture-page">
        <p className="status-message error" role="alert">
          {saved.isError ? errorMessage(saved.error) : 'This picture has no rows to show.'}
        </p>
        <button
          type="button"
          className="stack-preview-card-action"
          onClick={() => navigate(`/stacks?${latestParams()}`)}
        >
          Back to Stacks
        </button>
      </div>
    );
  }

  const newer = !conflict && newest.data && newest.data.revision > revision ? newest.data : null;
  const source: StudioPictureSource = session.draft ? { draft: session.draft } : { revision };
  const place = JSON.stringify(selected.place);
  const backSearch = () => {
    const params = latestParams();
    params.delete('row');
    params.delete('revision');
    return params.toString();
  };

  return (
    <LeaveGuard dirty={dirty && canWrite} leaves={leaves}>
      {(blocker) => (
        <div className="studio-picture-page" data-testid="studio-picture-page">
          <header className="studio-picture-header">
            <div className="studio-picture-title">
              <button
                type="button"
                className="stack-preview-card-action"
                onClick={() => navigate(`/stacks?${backSearch()}`)}
              >
                Back to Stacks
              </button>
              <h2>{tree.name}</h2>
              <span className="muted">
                Revision {revision}
                {revision === tree.revision ? `, ${savedBy(tree)} on ${formatDate(tree.saved_at)}` : ''}
              </span>
              {dirty && canWrite && <span className="studio-picture-unsaved">Unsaved changes</span>}
            </div>
            <div className="studio-picture-actions">
              {openInStudio}
              {canWrite && (
                <>
                  <button
                    type="button"
                    className="stack-preview-card-action"
                    disabled={!dirty || saving}
                    onClick={() => setConfirmDiscard(true)}
                    title="Returns the picture to the saved revision."
                  >
                    Discard changes
                  </button>
                  <button
                    type="button"
                    className="save-button"
                    disabled={!dirty || saving || conflict !== null}
                    onClick={() => void save()}
                    title={`Saves the picture as revision ${revision + 1}. Earlier revisions are kept.`}
                  >
                    {saving ? 'Saving…' : 'Save'}
                  </button>
                </>
              )}
            </div>
          </header>

          {studio.error && <p className="status-message error" role="alert">{studio.error}</p>}
          {edits.error && <p className="status-message error" role="alert">{edits.error}</p>}
          {saveError && <p className="status-message error" role="alert">{saveError}</p>}
          {tree.stacks_note && <p className="studio-picture-note">{tree.stacks_note}</p>}

          {confirmDiscard && (
            <div className="studio-picture-confirm" role="alertdialog" aria-labelledby="studio-picture-discard-text">
              <p id="studio-picture-discard-text">
                Discard the changes made on this page? The picture returns to revision {revision}.
              </p>
              <button type="button" className="cancel-button" onClick={() => setConfirmDiscard(false)}>
                Keep editing
              </button>
              <button
                type="button"
                className="stack-preview-card-action remove-button"
                onClick={() => {
                  setConfirmDiscard(false);
                  setConflict(null);
                  setSaveError('');
                  edits.discard();
                }}
              >
                Discard changes
              </button>
            </div>
          )}

          {conflict && (
            <div className="studio-picture-confirm" role="alertdialog" aria-labelledby="studio-picture-conflict-text">
              <p id="studio-picture-conflict-text">
                Revision {conflict.revision} was {savedBy(conflict)} on {formatDate(conflict.saved_at)}, after
                this page opened revision {revision}. Your changes are not saved. Opening the newer version
                discards them.
              </p>
              <button type="button" className="cancel-button" onClick={() => setConflict(null)}>
                Keep editing
              </button>
              <button
                type="button"
                className="stack-preview-card-action"
                onClick={() => {
                  setConflict(null);
                  openRevision(conflict.revision);
                }}
              >
                Open the newer version
              </button>
            </div>
          )}

          {newer && (
            <div className="studio-picture-confirm" role="status">
              <p>
                Revision {newer.revision} is newer: {savedBy(newer)} on {formatDate(newer.saved_at)}.
                {dirty ? ' A save from this page will not replace it. Opening it discards the changes made here.' : ''}
              </p>
              <button type="button" className="stack-preview-card-action" onClick={() => openRevision(newer.revision)}>
                Open the newer version
              </button>
            </div>
          )}

          {blocker?.state === 'blocked' && (
            <div className="studio-picture-confirm" role="alertdialog" aria-labelledby="studio-picture-leave-text">
              <p id="studio-picture-leave-text">Leave with unsaved changes to this picture?</p>
              <button type="button" className="cancel-button" onClick={() => blocker.reset?.()}>
                Stay
              </button>
              <button
                type="button"
                className="stack-preview-card-action remove-button"
                onClick={() => blocker.proceed?.()}
              >
                Leave without saving
              </button>
              <button
                type="button"
                className="save-button"
                disabled={saving || conflict !== null}
                onClick={async () => {
                  if (await save(false)) blocker.proceed?.();
                  else blocker.reset?.();
                }}
              >
                Save and leave
              </button>
            </div>
          )}

          <div className="studio-picture-layout">
            <StudioPictureTreeView
              tree={tree}
              selected={selected.key}
              openInputs={openInputs}
              canWrite={canWrite}
              changed={changed}
              onSelect={(row: StudioTreeRow) => updateParams({ row: row.key })}
              onToggleInput={(input) => setOpenInputs((open) => {
                const next = new Set(open);
                if (!next.delete(input)) next.add(input);
                return next;
              })}
              onSwitch={(row, on) => {
                if (isLayerRow(row) && row.edit.layer) {
                  edits.send({ command: 'set_layer_enabled', layer: row.edit.layer, enabled: on });
                } else if (row.edit.step) {
                  edits.send({ command: 'set_step_enabled', step: row.edit.step, enabled: on });
                }
              }}
            />
            <PictureRender
              dbId={dbId}
              documentId={documentId}
              source={source}
              place={place}
              alt={`${tree.name}: ${selected.name}`}
              onForgotten={onForgotten}
            />
            <div className="studio-picture-side">
              <StudioPictureControls
                key={selected.key}
                tree={tree}
                row={selected}
                canWrite={canWrite}
                busy={edits.busy}
                send={edits.send}
                openInStudio={openInStudio}
              />
              <StudioPictureExport
                dbId={dbId}
                documentId={documentId}
                projectId={projectIdOfTree}
                source={source}
                canWrite={canWrite}
              />
              <p className="muted studio-picture-editor-only">
                PSF Studio edits what needs its canvas or a file on your computer: {EDITOR_ONLY.join(', ')}.
              </p>
            </div>
          </div>
        </div>
      )}
    </LeaveGuard>
  );
}

/**
 * A PSF Studio picture on the web: its tree in PSF Studio's order, the
 * server's render of the selected row, and the row's controls. The address
 * holds the database, the project and target the list was scoped to, the
 * picture, its revision and the selected row, so a reload or a shared link
 * shows the same view. An address without a revision opens the newest.
 */
export default function StudioPicture() {
  const { documentId } = useParams();
  const { getParam, getNumberParam, updateParams } = useUrlParams();
  const dbId = getParam('db');
  const projectId = getNumberParam('project');
  const revisionParam = getNumberParam('revision');
  const revision = revisionParam !== null && Number.isFinite(revisionParam) && revisionParam > 0
    ? revisionParam
    : null;
  const newest = useQuery({
    queryKey: ['studioPictureNewest', dbId, documentId],
    queryFn: () => apiClient.getStudioPictureTree(dbId!, documentId!),
    enabled: !!dbId && !!documentId && revision === null,
    retry: false,
  });
  const newestRevision = newest.data?.revision;
  useEffect(() => {
    if (revision === null && newestRevision !== undefined) updateParams({ revision: newestRevision });
  }, [revision, newestRevision, updateParams]);

  if (!dbId || !documentId) {
    return (
      <p className="studio-picture-page status-message error" role="alert">
        This address names no picture. Open a picture from a project's PSF Studio documents, under Stacks.
      </p>
    );
  }
  if (revision === null) {
    return newest.isError
      ? <p className="studio-picture-page status-message error" role="alert">{errorMessage(newest.error)}</p>
      : <p className="studio-picture-page muted" role="status">Loading the picture…</p>;
  }
  return (
    <StudioPictureEditor
      // Another revision is another picture to edit: nothing carries over.
      key={`${dbId}/${documentId}/${revision}`}
      dbId={dbId}
      documentId={documentId}
      revision={revision}
      projectId={projectId}
    />
  );
}
