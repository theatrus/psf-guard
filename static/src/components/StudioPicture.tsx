import { useCallback, useContext, useEffect, useId, useMemo, useRef, useState } from 'react';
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
import Dialog from './Dialog';
import { withCommand, withCommands } from './studioPicture/edits';
import StudioPictureControls from './studioPicture/StudioPictureControls';
import StudioPictureExport from './studioPicture/StudioPictureExport';
import StudioPictureTreeView from './studioPicture/StudioPictureTree';
import { isInputHead, isLayerRow, stageWords } from './studioPicture/rows';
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
}

const NO_EDITS: Session = { commands: [], draft: null, tree: null };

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

/** A caller waiting for the page's edits to be posted again. */
interface Repost {
  resolve: (session: Session) => void;
  reject: (failure: unknown) => void;
}

/**
 * The page's edits, sent to the server in order, one request at a time. A
 * slider that moves sends its last value once it rests, and a later edit of
 * the same setting takes the place of one not sent yet. Each request starts
 * from the draft the one before it made. When the server no longer has that
 * draft, every edit since the saved revision is posted again, which makes
 * the same draft. Posting the edits again for a render, a save or an export
 * takes its turn in the same line, so it never replaces a newer draft.
 * Discard changes drops the answer of a request that is still on its way.
 */
function usePictureEdits(dbId: string, documentId: string, revision: number): PictureEdits {
  const [session, setSession] = useState<Session>(NO_EDITS);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const sessionRef = useRef(session);
  const queue = useRef<StudioEditCommand[]>([]);
  const reposts = useRef<Repost[]>([]);
  const flight = useRef<Promise<void> | null>(null);
  const timer = useRef<number | null>(null);
  // Counts the discards. An answer to a request sent before a discard
  // belongs to edits the person threw away.
  const discards = useRef(0);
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

    /** Sends the edits that wait. */
    const sendEdits = async () => {
      const batch = queue.current.splice(0);
      const before = sessionRef.current;
      const sentAt = discards.current;
      const discarded = () => discards.current !== sentAt;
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
          if (statusOf(failure) !== 404 || !before.draft || discarded()) throw failure;
          answer = await apiClient.editStudioPicture(
            dbId,
            documentId,
            { revision },
            [...before.commands, ...batch],
          );
          commands = answer.commands;
        }
        if (discarded()) return;
        commit({ commands, draft: answer.draft, tree: answer.tree });
        if (live.current) setError('');
      } catch (failure) {
        // The edit is dropped: the controls show the picture as the
        // server has it.
        if (live.current && !discarded()) setError(errorMessage(failure));
      }
    };

    /** Posts every edit again from the saved revision, for the callers
     *  that wait for it. */
    const postAgain = async () => {
      const waiting = reposts.current.splice(0);
      const before = sessionRef.current;
      const sentAt = discards.current;
      try {
        if (before.commands.length > 0) {
          const answer = await apiClient.editStudioPicture(dbId, documentId, { revision }, before.commands);
          if (discards.current === sentAt) {
            commit({ commands: answer.commands, draft: answer.draft, tree: answer.tree });
          }
        }
        waiting.forEach((caller) => caller.resolve(sessionRef.current));
      } catch (failure) {
        waiting.forEach((caller) => caller.reject(failure));
      }
    };

    const run = async () => {
      // Edits go first: what is posted again includes them.
      while (queue.current.length > 0 || reposts.current.length > 0) {
        if (queue.current.length > 0) await sendEdits();
        else await postAgain();
      }
    };
    const started = run().finally(() => {
      flight.current = null;
      if (live.current) setBusy(queue.current.length > 0);
      // Work that arrived as the line emptied starts a line of its own. A
      // slider still moving is sent when it rests.
      if (reposts.current.length > 0 || (queue.current.length > 0 && timer.current === null)) {
        void flushAgain.current();
      }
    });
    flight.current = started;
    return started;
  }, [commit, dbId, documentId, revision]);
  const flushAgain = useRef(flush);
  useEffect(() => {
    flushAgain.current = flush;
  }, [flush]);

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

  const repost = useCallback(() => new Promise<Session>((resolve, reject) => {
    reposts.current.push({ resolve, reject });
    void flush();
  }), [flush]);

  const discard = useCallback(() => {
    discards.current += 1;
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
  const statusSource = useMemo<StudioPictureSource>(
    () => (draft !== undefined ? { draft } : { revision: revision ?? 0 }),
    [draft, revision],
  );
  // What the rendered picture is without, asked once the picture has
  // loaded. While the server renders, the shared preview poller follows the
  // picture and gives what the server is doing: nothing here asks on a
  // timer.
  const drawn = useQuery({
    queryKey: ['studioPictureRenderStatus', dbId, documentId, draft ?? revision, place],
    queryFn: () => apiClient.getStudioPictureRenderStatus(dbId, documentId, statusSource, place),
    enabled: ready,
    refetchInterval: false,
    retry: false,
  });

  // A draft the server has forgotten is posted again, once for each draft.
  // Any other refusal is an error to show.
  const forgotten = image.state === 'error' && draft !== undefined && image.refused === 404;
  const [repostedFor, setRepostedFor] = useState<string | null>(null);
  const [reposting, setReposting] = useState(false);
  useEffect(() => {
    if (!forgotten || draft === undefined || repostedFor === draft) return;
    setRepostedFor(draft);
    setReposting(true);
    void onForgotten()
      .then((again) => {
        if (again) setAttempt((count) => count + 1);
      })
      .finally(() => setReposting(false));
  }, [forgotten, draft, repostedFor, onForgotten]);
  const recovering = forgotten && (repostedFor !== draft || reposting);
  const failed = image.state === 'error' && !recovering;
  const pending = image.state === 'loading' || image.state === 'generating' || recovering;

  const notDrawn = ready ? drawn.data?.not_drawn ?? [] : [];
  const unavailable = ready ? drawn.data?.tools_unavailable ?? [] : [];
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
            {stageWords(image.progress) || 'Rendering'}
          </p>
        )}
        {failed && (
          <p className="status-message error" role="alert">
            {forgotten
              // The server's own words for a forgotten draft tell a program
              // what to do, not a person.
              ? 'The server could not render the picture with your changes. Change a control to try again.'
              : image.error ?? 'The server could not render this picture.'}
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
  // The set of open inputs alone decides which inputs list their steps.
  // When a row inside an input becomes the selected row, as on a reload or
  // with the browser's Back, its input is added to the set once. The set is
  // changed while rendering so the rows are right on the first paint.
  const [openedFor, setOpenedFor] = useState<string | null>(null);
  if (selected && openedFor !== selected.key) {
    setOpenedFor(selected.key);
    if (selected.input && !isInputHead(selected) && !openInputs.has(selected.input)) {
      setOpenInputs(new Set([...openInputs, selected.input]));
    }
  }
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState('');
  // The newer revision a refused save found, and whether the page is
  // asking what to do about it.
  const [conflict, setConflict] = useState<Conflict | null>(null);
  const [conflictOpen, setConflictOpen] = useState(false);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const [choosingRecipe, setChoosingRecipe] = useState(false);
  // The recipe or partial recipe clicked in the dialog. The picture changes
  // only on Use this recipe, or on Make these changes for a partial recipe.
  const [askedRecipe, setAskedRecipe] = useState<string | null>(null);
  const askedPartial = tree?.partial_recipes.find((offered) => offered.name === askedRecipe);
  const recipeId = useId();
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
      if (current) {
        setConflict(current);
        setConflictOpen(true);
        void queryClient.invalidateQueries({ queryKey: ['studioPictureNewest', dbId, documentId] });
      } else {
        setSaveError(errorMessage(failure));
      }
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

  // The newest revision known to be newer than the page's: the one the
  // page found by asking, or the one a refused save found.
  const found = newest.data && newest.data.revision > revision ? newest.data : null;
  const newer: Conflict | null = conflict && (!found || conflict.revision >= found.revision) ? conflict : found;
  // No edit is taken while a save is on its way: the save would leave it out.
  const locked = saving;
  const source: StudioPictureSource = session.draft ? { draft: session.draft } : { revision };
  const place = JSON.stringify(selected.place);
  const backSearch = () => {
    const params = latestParams();
    params.delete('row');
    params.delete('revision');
    return params.toString();
  };
  const keepEditing = () => setConflictOpen(false);
  const saveTitle = newer
    ? `Save is not available: revision ${newer.revision} is newer than revision ${revision}, which this page shows.`
    : `Saves the picture as revision ${revision + 1}. Earlier revisions are kept.`;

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
                    disabled={locked || (tree.recipes.length === 0 && tree.partial_recipes.length === 0)}
                    onClick={() => {
                      setAskedRecipe(null);
                      setChoosingRecipe(true);
                    }}
                    title="Makes the picture again from a recipe, or adds one thing to the picture as it is."
                  >
                    Recipe
                  </button>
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
                    disabled={!dirty || saving || newer !== null}
                    onClick={() => void save()}
                    title={saveTitle}
                  >
                    {saving ? 'Saving…' : 'Save'}
                  </button>
                </>
              )}
            </div>
          </header>

          <Dialog
            open={choosingRecipe}
            title="Choose a recipe"
            onClose={() => setChoosingRecipe(false)}
            footer={(
              <>
                <button type="button" className="cancel-button" onClick={() => setChoosingRecipe(false)}>
                  Cancel
                </button>
                <button
                  type="button"
                  className="save-button"
                  disabled={askedRecipe === null}
                  onClick={() => {
                    if (askedRecipe === null) return;
                    setChoosingRecipe(false);
                    edits.send({ command: 'choose_recipe', name: askedRecipe });
                  }}
                >
                  {askedPartial ? 'Make these changes' : 'Use this recipe'}
                </button>
              </>
            )}
          >
            {tree.partial_recipes.length > 0 && tree.recipes.length > 0 && (
              <h3 className="studio-picture-recipe-heading">Start again from a recipe</h3>
            )}
            {tree.recipes.length > 0 && <p>Click a recipe, then click Use this recipe.</p>}
            <div className="studio-picture-recipes">
              {tree.recipes.map((offered, index) => (
                <button
                  key={offered.name}
                  type="button"
                  className="studio-picture-recipe"
                  aria-pressed={askedRecipe === offered.name}
                  aria-labelledby={`${recipeId}-name-${index}`}
                  aria-describedby={offered.help ? `${recipeId}-help-${index}` : undefined}
                  onClick={() => setAskedRecipe(offered.name)}
                >
                  <span id={`${recipeId}-name-${index}`} className="studio-picture-recipe-name">
                    {offered.name}
                  </span>
                  {offered.help && (
                    <span id={`${recipeId}-help-${index}`} className="studio-picture-recipe-help">
                      {offered.help}
                    </span>
                  )}
                  {offered.chosen && <span className="studio-picture-recipe-in-use">In use</span>}
                </button>
              ))}
            </div>
            {tree.partial_recipes.length > 0 && (
              <>
                <h3 className="studio-picture-recipe-heading">Add to this picture</h3>
                <p>
                  Each of these adds one thing to the picture, or changes some of its steps. The rest of
                  the picture stays as it is. Click one to read what it changes.
                </p>
                <div className="studio-picture-recipes">
                  {tree.partial_recipes.map((offered, index) => (
                    <button
                      key={offered.name}
                      type="button"
                      className="studio-picture-recipe"
                      disabled={offered.changes.length === 0}
                      aria-pressed={askedRecipe === offered.name}
                      aria-labelledby={`${recipeId}-partial-name-${index}`}
                      aria-describedby={`${recipeId}-partial-help-${index}`}
                      onClick={() => setAskedRecipe(offered.name)}
                    >
                      <span id={`${recipeId}-partial-name-${index}`} className="studio-picture-recipe-name">
                        {offered.name}
                      </span>
                      <span id={`${recipeId}-partial-help-${index}`} className="studio-picture-recipe-help">
                        {offered.help}
                      </span>
                      {offered.changes.length === 0 && (
                        <span className="studio-picture-recipe-in-use">In the picture</span>
                      )}
                    </button>
                  ))}
                </div>
              </>
            )}
            {askedPartial && (
              <div role="status" className="studio-picture-recipe-question">
                <p>Add {askedPartial.name} to this picture? These are the changes:</p>
                <ul className="studio-picture-recipe-changes">
                  {askedPartial.changes.map((change) => (
                    <li
                      key={change.text}
                      className={change.replaces ? 'studio-picture-recipe-replaces' : undefined}
                    >
                      {change.text}
                    </li>
                  ))}
                </ul>
                <p>
                  {askedPartial.changes.some((change) => change.replaces)
                    && 'The changes in bold remove or replace something in the picture. '}
                  Everything else stays. Nothing is saved until you click Save.
                </p>
              </div>
            )}
            {askedRecipe !== null && !askedPartial && (
              <p role="status" className="studio-picture-recipe-question">
                Use the recipe {askedRecipe}? It replaces the layers that show your inputs, and every group.
                Adjustment layers stay.
                {(() => {
                  const changes = tree.recipes.find((offered) => offered.name === askedRecipe)?.changes;
                  return changes ? ` ${changes}` : '';
                })()}
                {' '}Nothing is saved until you click Save.
              </p>
            )}
          </Dialog>

          <Dialog
            open={confirmDiscard}
            title="Discard the changes made on this page?"
            onClose={() => setConfirmDiscard(false)}
            footer={(
              <>
                <button type="button" className="cancel-button" onClick={() => setConfirmDiscard(false)}>
                  Keep editing
                </button>
                <button
                  type="button"
                  className="stack-preview-card-action remove-button"
                  onClick={() => {
                    setConfirmDiscard(false);
                    setSaveError('');
                    edits.discard();
                  }}
                >
                  Discard changes
                </button>
              </>
            )}
          >
            <p>The picture returns to revision {revision}.</p>
          </Dialog>

          <Dialog
            open={conflictOpen && conflict !== null}
            title="Your changes are not saved"
            onClose={keepEditing}
            footer={conflict && (
              <>
                <button type="button" className="cancel-button" onClick={keepEditing}>
                  Keep editing
                </button>
                <button
                  type="button"
                  className="stack-preview-card-action"
                  onClick={() => {
                    keepEditing();
                    openRevision(conflict.revision);
                  }}
                >
                  Open revision {conflict.revision}
                </button>
              </>
            )}
          >
            {conflict && (
              <p>
                Revision {conflict.revision} was {savedBy(conflict)} on {formatDate(conflict.saved_at)}, after
                this page opened revision {revision}. Your changes are not saved. Opening
                revision {conflict.revision} discards them.
              </p>
            )}
          </Dialog>

          <Dialog
            open={blocker?.state === 'blocked'}
            title="Leave with unsaved changes to this picture?"
            onClose={() => blocker?.reset?.()}
            footer={(
              <>
                <button type="button" className="cancel-button" onClick={() => blocker?.reset?.()}>
                  Stay
                </button>
                <button
                  type="button"
                  className="stack-preview-card-action remove-button"
                  onClick={() => blocker?.proceed?.()}
                >
                  Leave without saving
                </button>
                <button
                  type="button"
                  className="save-button"
                  disabled={saving || newer !== null}
                  title={newer ? saveTitle : undefined}
                  onClick={async () => {
                    if (await save(false)) blocker?.proceed?.();
                    else blocker?.reset?.();
                  }}
                >
                  Save and leave
                </button>
              </>
            )}
          >
            <p>Leaving without saving discards the changes made on this page.</p>
          </Dialog>

          <div className="studio-picture-layout">
            <StudioPictureTreeView
              tree={tree}
              selected={selected.key}
              openInputs={openInputs}
              disabled={!canWrite || locked}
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
            {/* Messages that arrive on their own are listed over the
                picture, in its column: the tree and the controls keep
                their place under the pointer. */}
            <div className="studio-picture-middle">
              {tree.stacks_note && <p className="studio-picture-note">{tree.stacks_note}</p>}
              {studio.error && <p className="status-message error" role="alert">{studio.error}</p>}
              {edits.error && <p className="status-message error" role="alert">{edits.error}</p>}
              {saveError && <p className="status-message error" role="alert">{saveError}</p>}
              {newer && !conflictOpen && (
                <div className="studio-picture-confirm" role="status">
                  <p>
                    Revision {newer.revision} is newer: {savedBy(newer)} on {formatDate(newer.saved_at)}.
                    {dirty && canWrite
                      ? ` Your changes cannot be saved, because they started from revision ${revision}. Opening revision ${newer.revision} discards them.`
                      : ''}
                  </p>
                  <button
                    type="button"
                    className="stack-preview-card-action"
                    onClick={() => openRevision(newer.revision)}
                  >
                    Open revision {newer.revision}
                  </button>
                </div>
              )}
              <PictureRender
                dbId={dbId}
                documentId={documentId}
                source={source}
                place={place}
                alt={`${tree.name}: ${selected.name}`}
                onForgotten={onForgotten}
              />
            </div>
            <div className="studio-picture-side">
              <StudioPictureControls
                key={selected.key}
                row={selected}
                canWrite={canWrite}
                locked={locked}
                busy={edits.busy}
                refusal={edits.error}
                send={edits.send}
                openInStudio={openInStudio}
              />
              <StudioPictureExport
                dbId={dbId}
                documentId={documentId}
                projectId={projectIdOfTree}
                source={source}
                canWrite={canWrite}
                onForgotten={onForgotten}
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
        This link does not identify a picture. Open a picture from a project's PSF Studio documents, under Stacks.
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
