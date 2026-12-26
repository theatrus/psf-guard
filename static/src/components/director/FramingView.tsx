import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { isAxiosError } from 'axios';
import { Link } from 'react-router-dom';
import { Check, Crosshair, Eye, Globe, Grid3x3, Images, Layers, LocateFixed, Magnet, Move, Orbit, RefreshCw, RotateCw, Sparkles, SquareDashedMousePointer, Sun, Telescope, Undo2 } from 'lucide-react';
import NumberInput from '../shared/NumberInput';
import { useDraftSection } from './pageDraftsState';
import { describeFramingChanges } from './draftChanges';
import { apiClient } from '../../api/client';
import { useAccess } from '../../auth/access';
import { fusedProjectHref } from '../fusion/fusionKeys';
import OfflineMapOffer from './OfflineMapOffer';
import type { SkyPreview } from '../../api/types';
import type { DirectorCutoutRequest, DirectorFramingDraftView, DirectorFramingPreview, DirectorLayout, DirectorMosaicPanel, DirectorPanelSize, DirectorRigFraming, DirectorRigProfileSummary, DirectorSkyMarks, DirectorSkyPosition } from '../../api/types';
import {
  DEFAULT_STAGE, MAX_VIEW_FOV, MIN_VIEW_FOV, TILE_MAX_FOV, angleAt, clampFov, deprojectFrom, deprojectOn, draftFromState, fitViewFov, formatDec, formatDegrees, formatRaHours, framingBackdrop, framingGraticule, framingProblems, fromStage,
  compassDirections, insidePolygon, markLabelBudget, normaliseAngle, offsetFrom, panelForRig, pixelScale, polygonPoints, preferredSurveyId, previewRequest, projectOn, rigGeometries, rotationHandleSky, roundRa, stackMatrix, stageAngleAt, stageCorners, stageFor, stageProject, stateFromDraft, stateFromSeed, tileMatrix, tileSize, toStage, trueWidth, viewAt, type FramingSeed, type FramingState, type Stage, type StageView, chipSurveys, framingGeometry, tileFor, viewLeftTile, type SkyTile, defaultSurveyId,
  cameraDegreesToPlane, coverageFor, framingBoxes, framingShapes, lockedOutlines, panelHandleSky, readFraming, rigLayout, turnToward, type CoverageFraming,
} from './framingModel';
import VisibilityPanel from './VisibilityPanel';
import { SkyInViewLayer, SkyInViewPanel } from './SkyInView';
import { useSkyInView } from './useSkyInView';
import type { ShownRig } from './visibilityRig';
import MosaicPanels, { type ExtendScope } from './MosaicPanels';
import { asGrid, cameraStep, keepHandUnlocks, cameraToPlane, describeIssue, extendFrom, extendMosaic, fillHoles, findPanel, flaggedPanels, freshIssues, labelOf, movePanel, panelLabel, planeToCamera, ringAround, setLocked, snapPlacement, snapTurn, turnOf, turnPanel, wrapTurn, type Direction, fitPanelLabel } from './mosaicLayout';
import { shapeCenter, shapeOverlap, sharedStrips, splitApart, type PanelShape, type Point, type ShapeReading } from './panelShape';
import CometFraming from './CometFraming';
import TargetSearch, { type TargetPick } from './TargetSearch';
import SkyCanvas, { type SkyTileImage } from './SkyCanvas';
import { useDebounced, useSurveyCutout } from './useSurveyCutout';
import NeedsObjectiveNote from './NeedsObjectiveNote';
import './FramingView.css';

/** A value shown to the places that mean something; the state keeps every digit. */
const round = (value: number, places: number) => Number(value.toFixed(places));
const message = (error: unknown) => error instanceof Error ? error.message : 'Framing request failed';
/** Director writes take turns at the metadata store; one that waited its full turn answers 503 with Retry-After. */
const httpStatus = (error: unknown) => isAxiosError(error) ? error.response?.status
  : error instanceof Error && isAxiosError(error.cause) ? error.cause.response?.status : undefined;
const retryWhenBusy = (count: number, error: unknown) => httpStatus(error) === 503 && count < 5;
const DEFAULT_SURVEY = 'dss2_color';
/** A wheel notch of about 100 pixels zooms 1.2 times. */
const WHEEL_ZOOM_PER_PIXEL = Math.log(1.2) / 100;
/** A stage narrower than this, in CSS pixels, folds its survey chips behind one. */
const NARROW_STAGE_PX = 560;
/** How a drag on the stage behaves, as N.I.N.A. offers it: move the
 *  rectangle over a still sky, or keep the rectangle where it is and move
 *  the sky (and the target with it) under it. `panel` moves one mosaic
 *  panel and leaves the rest. Remembered in this browser. */
type DragMode = 'rectangle' | 'panel' | 'sky';
/** A dragged panel settles on a lined-up or minimum-overlap place this
 *  many screen pixels away. */
const SNAP_PX = 14;
/** The handles on the stage take a press this close, in stage units, and at
 *  least this close in CSS pixels, so a phone's finger finds them. */
const HANDLE_PX = 15;
const HANDLE_CSS_PX = 22;
/** Handles are drawn at least this wide in CSS pixels: wider for a finger. */
const HANDLE_DRAWN_CSS_PX = { fine: 18, coarse: 30 };
/** Whether the main pointer is a finger, as the browser says. */
const coarsePointer = () => { try { return window.matchMedia?.('(pointer: coarse)').matches ?? false; } catch { return false; } };
/** Arrow keys nudge the chosen panel by this share of a panel; Shift ten times as far. */
const NUDGE = 0.01;
/** [ and ] turn the chosen panel by this many degrees; Shift ten times as far. */
const TURN_STEP = 1;
/** A turned panel settles on the framing's angle, a neighbour's or a shot
 *  panel's this many degrees away. */
const SNAP_TURN_DEG = 2;
/** Two panel sizes the same to a billionth of a degree. */
const sameSize = (a: DirectorPanelSize, b: DirectorPanelSize) => Math.abs(a.width_degrees - b.width_degrees) <= 1e-9 && Math.abs(a.height_degrees - b.height_degrees) <= 1e-9;
/** A turn as said beside the panels: signed, to a tenth of a degree. */
const signedTurn = (degrees: number) => `${degrees < 0 ? '−' : '+'}${Math.abs(degrees).toFixed(1)}°`;
/** The way a panel's up edge leans in the camera frame, as a turn. */
const shapeTurn = (shape: PanelShape) => {
  const [top, bottom] = shape.corners;
  return wrapTurn((Math.atan2(-(top[0] - bottom[0]), top[1] - bottom[1]) * 180) / Math.PI);
};
const DRAG_MODE_KEY = 'psf-guard.framing.dragMode';
const ROTATE_SKY_KEY = 'psf-guard.framing.rotateSky';
const SNAP_KEY = 'psf-guard.framing.snap';
/** The survey layer last picked in this browser: how the sky is shown, not
 *  part of the framing. */
const SURVEY_KEY = 'psf-guard.framing.survey';
const MARK_KEYS = { objects: 'psf-guard.framing.marks.objects', bodies: 'psf-guard.framing.marks.bodies', solar: 'psf-guard.framing.marks.solar' } as const;
const SHOWN_CATALOGS_KEY = 'psf-guard.framing.marks.catalogs';
/** Whether finished stacks are drawn on the sky, in this browser. */
const STACKS_KEY = 'psf-guard.framing.stacks';
/** Whether the sky the rig can shoot is marked over the stage. */
const SKY_IN_VIEW_KEY = 'psf-guard.framing.skyInView';
/** How long the target must rest before its nights in view are counted. */
const SKY_TARGET_REST_MS = 500;
/** The stack picked for one plan, by its key; none means each panel's best. */
const STACK_CHOICE_KEY = 'psf-guard.framing.stack.';
/** The catalog families a mark can come from, by the letters a designation
 *  starts with. Messier, NGC, IC, Sharpless, the Lynds catalogs and the
 *  supernova remnants start on: the map an imager frames by. The rest, PGC's faint galaxies and HD's stars above all,
 *  swamp a field and wait for a chip. The choice is remembered in this browser. */
const CATALOG_FAMILIES: ReadonlyArray<{ prefix: string; label: string; title: string }> = [
  { prefix: 'M', label: 'Messier', title: 'Messier objects' },
  { prefix: 'NGC', label: 'NGC', title: 'New General Catalogue' },
  { prefix: 'IC', label: 'IC', title: 'Index Catalogue' },
  { prefix: 'Sh', label: 'Sh2', title: 'Sharpless H II regions' },
  { prefix: 'LDN', label: 'LDN', title: 'Lynds dark nebulae' },
  { prefix: 'LBN', label: 'LBN', title: 'Lynds bright nebulae' },
  { prefix: 'B', label: 'Barnard', title: 'Barnard dark nebulae' },
  { prefix: 'vdB', label: 'vdB', title: 'van den Bergh reflection nebulae' },
  { prefix: 'SNR', label: 'SNR', title: 'Supernova remnants' },
  { prefix: 'UGC', label: 'UGC', title: 'Uppsala galaxies' },
  { prefix: 'PGC', label: 'PGC', title: 'Principal Galaxies Catalogue: hundreds per field' },
  { prefix: 'HD', label: 'HD', title: 'Henry Draper stars' },
  { prefix: 'WR', label: 'WR', title: 'Wolf-Rayet stars' },
];
const DEFAULT_SHOWN_CATALOGS = ['M', 'NGC', 'IC', 'Sh', 'LDN', 'LBN', 'SNR'];
function rememberedCatalogs(): string[] {
  try {
    const value = window.localStorage.getItem(SHOWN_CATALOGS_KEY);
    if (value === null) return DEFAULT_SHOWN_CATALOGS;
    const known = new Set(CATALOG_FAMILIES.map(family => family.prefix.toLowerCase()));
    return value.split(',').map(entry => entry.trim()).filter(entry => known.has(entry.toLowerCase()));
  } catch { return DEFAULT_SHOWN_CATALOGS; }
}
/** Marks are asked for at a time rounded to ten minutes, so a view that
 *  moves a little reuses the answer; comets do not move far in that. */
const MARKS_TIME_BUCKET_MS = 10 * 60 * 1000;
const SOLAR_SYSTEM_LABEL: Record<string, string> = { sun: 'Sun', moon: 'Moon' };
function remembered<T extends string>(key: string, allowed: readonly T[], fallback: T): T {
  try { const value = window.localStorage.getItem(key); return allowed.includes(value as T) ? (value as T) : fallback; } catch { return fallback; }
}
function rememberedSurvey(): string | null {
  try { return window.localStorage.getItem(SURVEY_KEY); } catch { return null; }
}
function remember(key: string, value: string) {
  try { window.localStorage.setItem(key, value); } catch { /* a private window or blocked storage keeps the default */ }
}
/** Where to point when the project has no catalog target yet: a name the
 *  catalogs know, or coordinates typed in. */
/** How the picker names a stack. */
const stackName = (stack: SkyPreview) => stack.kind === 'color' ? `Color ${stack.label}` : stack.label;
/** The picker's key for a stack fused from several rigs, apart from a
 *  panel's own of the same filter. */
const fusedKey = (stack: SkyPreview) => `fused:${stack.key}`;
const fusedName = (stack: SkyPreview) => `${stack.kind === 'color' ? 'color ' : ''}${stack.label}`;
const placedText = (stack: SkyPreview) => stack.wcs ? 'stack placed by its plate solve' : 'stack is not plate-solved yet';
/** The stack a panel shows: the one picked, or its best. */
const shownStack = (panel: DirectorMosaicPanel, choice: string): SkyPreview | null =>
  choice ? panel.stacks.find(stack => stack.key === choice) ?? null : panel.stacks[0] ?? panel.preview;
/** One line per panel: whose it is, how far along, and whether the stack it
 *  shows can be placed. Before an activation a panel is a linked project's
 *  target, so it goes by the target's name; after one, by what the plan
 *  calls it (`called`), or its id. */
function describeStack(panel: DirectorMosaicPanel, choice: string, choiceName: string, fused: boolean, activated = true, called = panel.panel_id): string {
  const who = `${!activated && panel.target_name ? panel.target_name : called}, ${panel.catalog_name || panel.rig.name}`;
  const done = panel.progress ? `${panel.progress.accepted}/${panel.progress.desired} frames accepted` : 'no exposure plans';
  if (panel.status === 'missing_target') return `${who}: target no longer in the database.`;
  if (panel.status === 'missing_catalog') return `${who}: database no longer registered.`;
  // A fused stack is the rigs' together, so the panel's own is not drawn.
  if (fused) return `${who}: ${done}.`;
  const stack = shownStack(panel, choice);
  if (!stack) return choice && panel.stacks.length > 0 ? `${who}: ${done}; no ${choiceName} stack.` : `${who}: ${done}; no stack yet.`;
  return stack.wcs ? `${who}: ${done}; ${stackName(stack)} stack placed by its plate solve.` : `${who}: ${done}; the ${stackName(stack)} stack is not plate-solved yet.`;
}

/** The nearest of `places` within `reach` of `point`. */
function nearestWithin<T extends { at: [number, number] }>(places: T[], point: [number, number], reach: number): T | undefined {
  let best: T | undefined; let distance = reach;
  for (const place of places) {
    const d = Math.hypot(place.at[0] - point[0], place.at[1] - point[1]);
    if (d <= distance) { best = place; distance = d; }
  }
  return best;
}
/** How far a handle takes a press, in stage units, on a stage drawn at
 *  `unitsPerPx` stage units per CSS pixel. */
const handleReach = (unitsPerPx: number) => Math.max(HANDLE_PX, HANDLE_CSS_PX * unitsPerPx);

/** A layout of the shared framing (`null`) or of a rig framed on its own. */
const layoutIn = (current: FramingState, rig: string | null) => rig ? current.rigFramings.find(own => own.rig_id === rig)?.layout ?? null : current.layout;
const withLayout = (current: FramingState, rig: string | null, layout: DirectorLayout): Partial<FramingState> => rig
  ? { rigFramings: current.rigFramings.map(own => own.rig_id === rig ? { ...own, layout } : own) } : { layout };

function StartFraming({ canWrite, focusSearch, onStart }: { canWrite: boolean; focusSearch: boolean; onStart: (seed: FramingSeed) => void }) {
  const [name, setName] = useState('');
  const [ra, setRa] = useState('');
  const [dec, setDec] = useState('');
  const [problem, setProblem] = useState('');
  const byCoordinates = () => {
    const [r, d] = [Number(ra), Number(dec)];
    if (!Number.isFinite(r) || !Number.isFinite(d) || r < 0 || r >= 360 || d < -90 || d > 90) { setProblem('Enter RA in degrees from 0 to 360 and Dec from -90 to 90.'); return; }
    setProblem('');
    onStart({ name: name.trim() || 'Target', center: { ra_degrees: r, dec_degrees: d }, position_angle_degrees: 0 });
  };
  if (!canWrite) return <p className="director-muted">This project has no framing yet.</p>;
  return <form className="framing-start" aria-label="Start framing" onSubmit={event => event.preventDefault()}>
    <p className="director-muted">No catalog target yet. Search for a name or enter coordinates.</p>
    <TargetSearch label="Object name" ariaLabel="Object name to resolve" placeholder="IC 1805" buttonLabel="Look up name" hint="Online lookups go to CDS Sesame." focusOnMount={focusSearch}
      onPick={pick => onStart({ name: pick.name, center: pick.center, position_angle_degrees: 0 })} />
    <div className="framing-grid">
      <label>Name for coordinates<input aria-label="Name for typed coordinates" value={name} maxLength={128} placeholder="Target" onChange={event => setName(event.target.value)} /></label>
      <label>RA<span className="framing-input"><input aria-label="Start RA degrees" type="number" step="any" min={0} max={359.99999} value={ra} onChange={event => setRa(event.target.value)} /><small>°</small></span></label>
      <label>Dec<span className="framing-input"><input aria-label="Start Dec degrees" type="number" step="any" min={-90} max={90} value={dec} onChange={event => setDec(event.target.value)} /><small>°</small></span></label>
    </div>
    {problem && <p className="director-error" role="alert">{problem}</p>}
    <div className="director-actions">
      <button type="button" disabled={ra.trim() === '' || dec.trim() === ''} onClick={byCoordinates}>Use these coordinates</button>
    </div>
  </form>;
}

export interface FramingViewProps {
  projectId: string;
  seed: FramingSeed | null;
  /** Rigs already holding this project; the first with optics frames by default. */
  preferredRigIds?: string[];
  /** On a page that keeps the plan: the rigs shooting it, and how to add or
   *  drop one. A rig's row then toggles it. `false` says the rig did not
   *  join, such as when no exposure template matches it. */
  shootingRigIds?: string[];
  onToggleRig?: (rigId: string, on: boolean) => boolean | void;
  /** Why a rig cannot join yet, such as a plan with no objectives. */
  joinBlocked?: string;
  /** Given when the plan has no objectives: adds one, so rigs can join. */
  onAddObjective?: () => void;
  /** Focus the target search of a plan New plan just made: it has no
   *  target yet, so this is Object name on the starter form. */
  focusTargetSearch?: boolean;
}

/** Frame one project on the sky: target, angle, mosaic and rig footprints over a survey. */
export default function FramingView({ projectId, seed, preferredRigIds = [], shootingRigIds, onToggleRig, joinBlocked, onAddObjective, focusTargetSearch = false }: FramingViewProps) {
  const { canWrite } = useAccess();
  const client = useQueryClient();
  const draftKey = ['directorFraming', projectId];
  const draft = useQuery({ queryKey: draftKey, queryFn: () => apiClient.getDirectorFramingDraft(projectId), retry: retryWhenBusy, retryDelay: 700, refetchOnWindowFocus: false });
  const surveys = useQuery({ queryKey: ['directorSurveys'], queryFn: apiClient.getDirectorSurveys, staleTime: Infinity, retry: retryWhenBusy, retryDelay: 700 });
  const rigs = useQuery({ queryKey: ['directorRigProfiles'], queryFn: apiClient.getDirectorRigProfiles, retry: retryWhenBusy, retryDelay: 700, refetchOnWindowFocus: false });
  const [state, setState] = useState<FramingState | null>(null);
  // What the framing was when it loaded, with the same automatic choices
  // applied (a survey this server stands in for, a panel rig picked for an
  // empty framing). Only a difference from this is an edit someone made.
  const [baseline, setBaseline] = useState<FramingState | null>(null);
  const adjust = useCallback((change: (current: FramingState | null) => FramingState | null) => {
    setState(change);
    setBaseline(change);
  }, []);
  const [notice, setNotice] = useState('');
  // What the last panel edit did, or why it did not, said beside the panels;
  // counted, so the same words said again are announced again, and with
  // what it offers, such as placing a sprung-back panel anyway.
  type NoticeAction = { label: string; run: () => void };
  const [panelNotice, setPanelNoticeState] = useState<{ text: string; count: number; action: NoticeAction | null }>({ text: '', count: 0, action: null });
  const setPanelNotice = useCallback((text: string, action: NoticeAction | null = null) => setPanelNoticeState(current => ({ text, count: current.count + 1, action })), []);
  // Panel edits undo one step at a time; the save bar's Discard goes back to
  // the save, and a framing replaced as a whole starts a new history. Each
  // step remembers which framing it belongs to.
  type Step = { rig: string | null; layout: DirectorLayout };
  const [past, setPast] = useState<Step[]>([]);
  const [future, setFuture] = useState<Step[]>([]);
  const forgetHistory = useCallback(() => { setPast([]); setFuture([]); }, []);
  // What the save bar was told when a drag began, held until it ends.
  const [heldReport, setHeldReport] = useState<{ unsaved: boolean; changes: string[] } | null>(null);
  const [problem, setProblem] = useState('');
  // A project with no linked catalog target starts from a typed or resolved
  // position instead; the start form supplies it.
  const [started, setStarted] = useState<FramingSeed | null>(null);
  // The saved revision the state on screen stands on: the one it loaded
  // from, or the one it was saved as. An answer at that revision is this
  // view's own save coming back, or a refetch that found nothing new; it
  // leaves the state, the view and any edit typed meanwhile alone. Only a
  // revision saved from elsewhere replaces them.
  const shownRevision = useRef<number | null>(null);
  useEffect(() => {
    if (!draft.data) return;
    if (draft.data.draft && draft.data.draft.revision === shownRevision.current) return;
    shownRevision.current = draft.data.draft?.revision ?? null;
    const loaded = draft.data.draft ? stateFromDraft(draft.data.draft)
      : seed ? stateFromSeed(seed, DEFAULT_SURVEY)
      : null;
    if (loaded) {
      setState(loaded);
      setBaseline(loaded);
      forgetHistory();
    } else if (started) {
      // Typed into the start form: that is an edit, against nothing saved.
      setState(stateFromSeed(started, DEFAULT_SURVEY));
      setBaseline(null);
    }
  }, [draft.data, seed, started, forgetHistory]);
  // The layer last picked in this browser comes first. Else a fresh framing
  // starts on the offline DSS map when the server has one, and a saved
  // survey gives way to the offline map that stands in for it. The list may
  // land after the draft did; a layer picked by hand stays.
  const surveyChosen = useRef(false);
  useEffect(() => {
    if (!surveys.data || surveyChosen.current) return;
    adjust(current => {
      if (!current) return current;
      const picked = rememberedSurvey();
      const wanted = picked && surveys.data!.some(entry => entry.id === picked) ? picked
        : current.surveyId === DEFAULT_SURVEY && !draft.data?.draft ? defaultSurveyId(surveys.data, DEFAULT_SURVEY) : current.surveyId;
      const preferred = preferredSurveyId(wanted, surveys.data, DEFAULT_SURVEY);
      return preferred === current.surveyId ? current : { ...current, surveyId: preferred };
    });
  }, [surveys.data, draft.data, state?.surveyId, adjust]);
  // A layer picked by hand is kept in this browser for every plan; the
  // framing's next save carries it along, but it is never an edit.
  const chooseSurvey = (id: string) => {
    surveyChosen.current = true;
    remember(SURVEY_KEY, id);
    adjust(current => current && { ...current, surveyId: id });
  };
  const rigList = useMemo(() => rigs.data ?? [], [rigs.data]);
  const rigName = (id: string) => rigList.find(entry => entry.rig.id === id)?.catalog_name ?? 'Rig';
  // A rig framed on a center of its own is timed where the view has it,
  // saved or not, so the visibility chart follows the drag.
  const liveRigCenters = useMemo(() => Object.fromEntries((state?.rigFramings ?? [])
    .filter(own => own.center !== null)
    .map(own => [own.rig_id, own.center!])), [state?.rigFramings]);
  // The shared framing is drawn only while some rig shoots it: when every
  // rig that is on has a separate framing, no shared target is planned.
  const sharedInUse = !onToggleRig || !state || rigList.some(entry => (shootingRigIds ?? []).includes(entry.rig.id) && !state.rigFramings.some(own => own.rig_id === entry.rig.id));

  // A rig that is off, or gone from the list, keeps its separate framing,
  // drawn dim and left where it is.
  const rigLive = (id: string) => rigList.some(entry => entry.rig.id === id) && (!onToggleRig || (shootingRigIds ?? []).includes(id));
  // The rigs that can size the shared framing: on, when the page keeps a
  // plan, knowing their optics, and not framed separately.
  const sizesShared = useCallback((current: FramingState, rig: DirectorRigProfileSummary) => !!rig.field_of_view
    && (!onToggleRig || (shootingRigIds ?? []).includes(rig.rig.id)) && !current.rigFramings.some(own => own.rig_id === rig.rig.id), [onToggleRig, shootingRigIds]);
  // Like the framing assistant, start with a rectangle: the first rig that
  // can size it, else the first that holds this project and knows its
  // optics, else any rig that does.
  useEffect(() => {
    if (!state || state.panel || state.panelRigId || rigList.length === 0) return;
    const candidates = [...rigList.filter(r => sizesShared(state, r)), ...preferredRigIds.map(id => rigList.find(r => r.rig.id === id)).filter((r): r is DirectorRigProfileSummary => !!r), ...rigList];
    const first = candidates.find(r => r.field_of_view);
    if (first) adjust(current => current && !current.panel ? { ...current, panelRigId: first.rig.id, panel: panelForRig(rigList, first.rig.id) } : current);
  }, [state, rigList, preferredRigIds, adjust, sizesShared]);
  const update = useCallback((patch: Partial<FramingState> | ((current: FramingState) => Partial<FramingState>)) => {
    setState(current => current ? { ...current, ...(typeof patch === 'function' ? patch(current) : patch) } : current);
  }, []);
  // The rig that sizes the shared framing must shoot it. Once it is off,
  // here or on another tab, the first rig that can size the framing takes
  // over; with none, the size stays and says its rig is off. The check runs
  // when the rigs that are on change, not on every edit: a rig switched on
  // here frames the plan at once, before the page has heard it is on. The
  // first check, once the plan's rigs are known, is the view's own choice
  // and is saved quietly; after that a switch is an edit the save bar lists.
  const checkedShooting = useRef<string | null>(null);
  useEffect(() => {
    if (!state || !onToggleRig || !shootingRigIds?.length || rigList.length === 0) return;
    const key = shootingRigIds.join(',');
    if (checkedShooting.current === key) return;
    const first = checkedShooting.current === null;
    checkedShooting.current = key;
    if (!state.panelRigId || shootingRigIds.includes(state.panelRigId)) return;
    // A locked panel off the center holds the size it was placed at.
    if (state.layout.panels.some(panel => panel.locked && (Math.abs(panel.x) > 1e-9 || Math.abs(panel.y) > 1e-9))) return;
    // A rig with the same field first, so a mosaic keeps its size.
    const eligible = rigList.filter(r => sizesShared(state, r));
    const next = eligible.find(r => state.panel && r.field_of_view && sameSize(r.field_of_view, state.panel)) ?? eligible[0];
    if (!next) return;
    // A mosaic keeps its size rather than move every panel to another field.
    const field = panelForRig(rigList, next.rig.id);
    if (state.layout.panels.length > 1 && state.panel && field && !sameSize(field, state.panel)) return;
    const take = (current: FramingState | null) => current ? { ...current, panelRigId: next.rig.id, panel: panelForRig(rigList, next.rig.id) } : current;
    if (first) adjust(take); else setState(take);
  }, [state, onToggleRig, shootingRigIds, rigList, sizesShared, adjust]);

  // The rectangle is drawn here, with the same tangent-plane math the server
  // uses when it activates, so it follows the pointer without a round trip.
  const request = useMemo(() => state ? previewRequest(state, rigList) : null, [state, rigList]);
  const geometry = useMemo(() => request ? framingGeometry(request) : undefined, [request]);
  // Rigs framed on their own: their grids over the same target, each in its own colour.
  const ownRigs = useMemo(() => state ? rigGeometries(state, rigList) : [], [state, rigList]);
  const visibilityFraming = useMemo(() => state && ({
    target_name: state.targetName,
    panel_center: geometry?.panels.length === 1 ? geometry.panels[0].center : state.center,
    rig_panel_centers: Object.fromEntries(ownRigs.map(({ rigId, geometry: grid, layout }) =>
      [rigId, grid.panels.length === 1 ? grid.panels[0].center : layout.center])),
  }), [state, geometry, ownRigs]);
  const [editingRig, setEditingRig] = useState<string | null>(null);
  // The framing the panel tools work on: a rig framed on its own while its
  // editor is open, else the shared one. Each has its own panels and locks.
  // A rig that is off keeps its framing where it is, drawn dim.
  const activeRig = editingRig && rigLive(editingRig) && state?.rigFramings.some(own => own.rig_id === editingRig) ? editingRig : null;
  // The panels the tools work on are on the sky: a rig being framed on its
  // own, or the shared framing while some rig shoots it.
  const activeShown = !!activeRig || sharedInUse;
  const active = useMemo(() => {
    if (!state) return null;
    if (activeRig) {
      const own = state.rigFramings.find(entry => entry.rig_id === activeRig)!;
      return {
        rig: activeRig as string | null, center: own.center ?? state.center, positionAngle: own.position_angle_degrees ?? state.positionAngle,
        panel: rigLayout(state, activeRig, rigList)?.panel ?? null, layout: own.layout, geometry: ownRigs.find(entry => entry.rigId === activeRig)?.geometry,
      };
    }
    return { rig: null as string | null, center: state.center, positionAngle: state.positionAngle, panel: state.panel, layout: state.layout, geometry };
  }, [state, activeRig, rigList, ownRigs, geometry]);
  // Each panel's outline in the active framing's camera frame, and its reach
  // in panel sizes: a shot panel at its real edges. Read once per layout, so
  // a pan or a zoom does not clip every pair of panels again.
  const activeShapes = useMemo(() => active?.panel ? readFraming(active.center, active.positionAngle, active.panel, active.layout).shapes : [], [active]);
  const activeBoxes = useMemo(() => active?.panel ? framingBoxes(active.center, active.positionAngle, active.panel, active.layout) : undefined, [active]);
  // The object's cover: the shared framing while a rig shoots it, and every
  // rig that is on and framed on its own, in the order activation reads
  // them. Gaps, lone panels and groups apart are read across all of them.
  // Read from the framings alone, not the view, so a pan or a zoom reads
  // nothing again.
  const sharedCenter = state?.center; const sharedAngle = state?.positionAngle; const sharedPanel = state?.panel;
  const sharedLayout = state?.layout; const rigFramings = state?.rigFramings;
  const cover = useMemo(() => {
    if (!sharedCenter || sharedAngle === undefined || !sharedLayout || !rigFramings) return [];
    const live = (id: string) => rigList.some(entry => entry.rig.id === id) && (!onToggleRig || (shootingRigIds ?? []).includes(id));
    const out: Array<{ key: string | null; label: string; framing: CoverageFraming }> = [];
    if (sharedInUse && sharedPanel) out.push({ key: null, label: 'shared', framing: { center: sharedCenter, positionAngle: sharedAngle, panel: sharedPanel, layout: sharedLayout } });
    for (const own of rigFramings) {
      const panel = own.panel ?? panelForRig(rigList, own.rig_id);
      if (!live(own.rig_id) || !panel) continue;
      const label = rigList.find(entry => entry.rig.id === own.rig_id)?.catalog_name ?? 'Rig';
      out.push({ key: own.rig_id, label, framing: { center: own.center ?? sharedCenter, positionAngle: own.position_angle_degrees ?? sharedAngle, panel, layout: own.layout } });
    }
    return out;
  }, [sharedCenter, sharedAngle, sharedPanel, sharedLayout, rigFramings, sharedInUse, rigList, onToggleRig, shootingRigIds]);
  // Whether the active framing's issues are read across several framings.
  const across = !!active && cover.length > 1 && cover.some(entry => entry.key === active.rig);
  // The rule's reading of a layout of the active framing, across the cover:
  // what falls short, and which panels are joined.
  const readingOf = (layout: DirectorLayout): ShapeReading => !active?.panel ? { issues: [], groups: new Map() }
    : coverageFor(cover, active.rig, layout) ?? readFraming(active.center, active.positionAngle, active.panel, layout).reading;
  /** What placing or turning panel `id` leaves short that `before` did not. */
  const freshFrom = (before: DirectorLayout, after: DirectorLayout, id: string) => {
    const was = readingOf(before); const now = readingOf(after);
    return freshIssues(was.issues, now.issues, id, splitApart(was.groups, now.groups));
  };
  // How two of the active framing's panels overlap, read from their outlines.
  const overlapOf = (layout: DirectorLayout, a: string, b: string) => {
    if (!active?.panel) return null;
    const shapes = framingShapes(active.center, active.positionAngle, active.panel, layout);
    const first = shapes.find(shape => shape.id === a); const second = shapes.find(shape => shape.id === b);
    return first && second ? shapeOverlap(first, second)?.thickness ?? null : null;
  };

  // A found target moves the target and the view, and a separate framing
  // with a center of its own keeps its offset from the target. Undo puts
  // back only what the pick moved, so a later edit stays; the saved draft
  // is the other way back.
  const [undo, setUndo] = useState<Pick<FramingState, 'targetName' | 'center' | 'viewCenter'> | null>(null);
  const carry = (framings: DirectorRigFraming[], from: DirectorSkyPosition, to: DirectorSkyPosition) => framings.map(own => {
    if (!own.center) return own;
    const offset = offsetFrom(from, own.center);
    return { ...own, center: offset ? deprojectFrom(to, offset) : null };
  });
  const pickTarget = (pick: TargetPick) => {
    if (!state || !canWrite) return;
    setUndo({ targetName: state.targetName, center: state.center, viewCenter: state.viewCenter });
    update(current => ({ targetName: pick.name, center: pick.center, viewCenter: pick.center, rigFramings: carry(current.rigFramings, current.center, pick.center) }));
    setNotice(`Moved the target to ${pick.name}.`);
  };
  const undoPick = () => {
    if (!undo) return;
    update(current => ({ ...undo, rigFramings: carry(current.rigFramings, current.center, undo.center) }));
    setUndo(null);
    setNotice('Put the target back where it was.');
  };
  const savedState = useMemo(() => draft.data?.draft ? stateFromDraft(draft.data.draft) : null, [draft.data]);
  // The name is saved trimmed, so a trailing space is no difference.
  // The survey layer is how the sky is shown, so it is no difference.
  const planFields = (s: FramingState) => JSON.stringify([s.targetName.trim(), s.center, s.positionAngle, s.layout, s.panelRigId, s.panel, s.shownRigIds, s.rigFramings]);
  const differsFromSaved = !!state && !!savedState && planFields(state) !== planFields(savedState);
  // The stage takes the shape of its element, so the sky fills whatever
  // width and height the window gives it. The element is held in state as
  // well, so its listeners follow it if it is drawn anew.
  const stage = useRef<HTMLDivElement | null>(null);
  const [stageElement, setStageElement] = useState<HTMLDivElement | null>(null);
  const stageRef = useCallback((element: HTMLDivElement | null) => { stage.current = element; setStageElement(element); }, []);
  // The stage projects about the view center, as N.I.N.A.'s framing
  // assistant does: a drag turns the globe under the pointer, and a
  // rectangle away from the center leans with its local north. Every move
  // of a drag is read against the view as it was when the drag began: with
  // the sky turned by the camera, the handle's own turn would otherwise
  // turn the view it is read in.
  const drag = useRef<{
    rig?: string | null; kind: 'look' | 'sky' | 'target' | 'rotate' | 'panel' | 'turn'; x: number; y: number; view: StageView; center: FramingState['viewCenter']; target: FramingState['center']; grab: [number, number];
    /** The pointer that holds the drag; any other is ignored until it lets go. */
    pointer: number;
    /** What the drag may change, as it was when it began, for a cancel:
     *  the camera angle, and a rig's own center (`null` when it follows the shared one). */
    angle: number; ownCenter?: DirectorSkyPosition | null;
    /** The panel being dragged or turned, its framing (`null` for the
     *  shared one), the layout before the drag, whether the pointer has
     *  moved, and where the last move put it: the drop is checked there. */
    panel?: { id: string; rig: string | null; before: DirectorLayout; moved: boolean; last?: DirectorLayout };
    /** The panel a press landed on, chosen on release if the pointer did not move. */
    pressed?: string | null;
  } | null>(null);
  const [dragMode, setDragMode] = useState<DragMode>(() => remembered(DRAG_MODE_KEY, ['rectangle', 'panel', 'sky'] as const, 'rectangle'));
  const [rotateSky, setRotateSky] = useState(() => remembered(ROTATE_SKY_KEY, ['true', 'false'] as const, 'false') === 'true');
  const chooseDragMode = (mode: DragMode) => { setDragMode(mode); remember(DRAG_MODE_KEY, mode); };
  const chooseRotateSky = (on: boolean) => { setRotateSky(on); remember(ROTATE_SKY_KEY, String(on)); };
  // Off, a dragged or turned panel stays where it is dropped, and the
  // mosaic says what is wrong with it instead of putting it back.
  const [snap, setSnap] = useState(() => remembered(SNAP_KEY, ['true', 'false'] as const, 'true') === 'true');
  const chooseSnap = (on: boolean) => { setSnap(on); remember(SNAP_KEY, String(on)); };
  const [showObjects, setShowObjects] = useState(() => remembered(MARK_KEYS.objects, ['true', 'false'] as const, 'true') === 'true');
  // Comets, asteroids and the solar system wait for their switch: a zoomed-in
  // field otherwise fills with faint asteroids.
  const [showBodies, setShowBodies] = useState(() => remembered(MARK_KEYS.bodies, ['true', 'false'] as const, 'false') === 'true');
  const [showSolar, setShowSolar] = useState(() => remembered(MARK_KEYS.solar, ['true', 'false'] as const, 'false') === 'true');
  const [shownCatalogs, setShownCatalogs] = useState<string[]>(rememberedCatalogs);
  const toggleCatalog = (prefix: string) => setShownCatalogs(current => {
    const next = current.some(entry => entry.toLowerCase() === prefix.toLowerCase()) ? current.filter(entry => entry.toLowerCase() !== prefix.toLowerCase()) : [...current, prefix];
    remember(SHOWN_CATALOGS_KEY, next.join(','));
    return next;
  });
  const chooseMarks = (key: keyof typeof MARK_KEYS, on: boolean) => {
    ({ objects: setShowObjects, bodies: setShowBodies, solar: setShowSolar })[key](on);
    remember(MARK_KEYS[key], String(on));
  };
  const skyRotation = rotateSky && state ? state.positionAngle : 0;
  // Kept while only the panels change, so the sky, grid and chart under them
  // are not drawn again for every step of a panel drag.
  const viewCenter = state?.viewCenter;
  const stageView: StageView | null = useMemo(() => viewCenter ? viewAt(viewCenter, viewCenter, skyRotation) : null, [viewCenter, skyRotation]);
  const [stageSize, setStageSize] = useState<Stage>(DEFAULT_STAGE);
  // The stage's width in device pixels, so survey tiles are asked for at the
  // density the screen shows; two pixels per logical unit until measured.
  const [stagePixels, setStagePixels] = useState(DEFAULT_STAGE.width * 2);
  // A stage narrower than a tablet has no room for a row of survey chips.
  const [narrow, setNarrow] = useState(false);
  // The stage's width in CSS pixels, so handles are drawn and taken at a
  // size a hand can use however small the stage is shown.
  const [stageCssWidth, setStageCssWidth] = useState(0);
  const [coarse] = useState(coarsePointer);
  const [layersOpen, setLayersOpen] = useState(false);
  useEffect(() => {
    const element = stageElement;
    if (!element || typeof ResizeObserver === 'undefined') return;
    const measure = () => {
      const { width, height } = element.getBoundingClientRect();
      if (width > 0 && height > 0) {
        setStageSize(stageFor(width / height));
        setStagePixels(Math.round(width * Math.min(2, window.devicePixelRatio || 1)));
        setNarrow(width < NARROW_STAGE_PX);
        setStageCssWidth(width);
      }
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [stageElement]);
  // The sky behind the rectangle is a tile twice the view. While the pointer
  // moves, the loaded tile slides and scales under the view at once; a new
  // tile is asked for when the view leaves it, and once the pointer rests
  // the settled view gets a tile of its own so the rectangle sits exactly.
  // A picture is asked for at every zoom, out to a hemisphere.
  const [tile, setTile] = useState<SkyTile | null>(null);
  // One object per distinct view, so the settle timers below count from the
  // last move and not from the last render (a tile arriving must not push
  // the settled view back).
  const viewNow = useMemo(() => state ? { center: state.viewCenter, fov: state.viewFov } : null,
    [state?.viewCenter.ra_degrees, state?.viewCenter.dec_degrees, state?.viewFov]); // eslint-disable-line react-hooks/exhaustive-deps
  const settledView = useDebounced(viewNow, 700);
  // Marks are cheap to ask for, so they follow the view sooner than the tile.
  const marksView = useDebounced(viewNow, 250);
  useEffect(() => {
    if (!viewNow) return;
    if (!tile || viewLeftTile(tile, viewNow.center, viewNow.fov, stageSize)) setTile(tileFor(viewNow.center, viewNow.fov));
  }, [viewNow?.center.ra_degrees, viewNow?.center.dec_degrees, viewNow?.fov, stageSize]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!settledView || !tile) return;
    const rested = tileFor(settledView.center, settledView.fov);
    const moved = stageProject(tile.center, rested.center);
    if (!moved || Math.hypot(moved[0], moved[1]) > settledView.fov * 0.01 || Math.abs(rested.fov - tile.fov) > tile.fov * 0.05) setTile(rested);
  }, [settledView?.center.ra_degrees, settledView?.center.dec_degrees, settledView?.fov]); // eslint-disable-line react-hooks/exhaustive-deps
  const tilePixels = tileSize(stageSize, stagePixels);
  const tileRequest = (center: DirectorSkyPosition, fov: number, survey: string): DirectorCutoutRequest => {
    const version = surveys.data?.find(entry => entry.id === survey)?.version;
    return {
      survey, ra: roundRa(center.ra_degrees, 5), dec: Number(center.dec_degrees.toFixed(5)),
      fov: Number(fov.toFixed(5)), width: tilePixels.width, height: tilePixels.height, rotation: 0,
      ...(version ? { v: version } : {}),
    };
  };
  // Once the settled view's tile is up, wider views of the same place are
  // fetched quietly, out to a hemisphere, so a zoom out already has a
  // picture; the server keeps them, so the next visit has them at once.
  const prefetch = useMemo(() => {
    if (!state || !settledView) return [];
    const steps: number[] = [];
    for (let fov = tileFor(settledView.center, settledView.fov).fov * 4; fov < TILE_MAX_FOV; fov *= 4) steps.push(fov);
    steps.push(TILE_MAX_FOV);
    return steps.map(fov => tileRequest(settledView.center, fov, state.surveyId));
  }, [state?.surveyId, surveys.data, settledView?.center.ra_degrees, settledView?.center.dec_degrees, settledView?.fov, tilePixels.width, tilePixels.height]); // eslint-disable-line react-hooks/exhaustive-deps
  const cutout = useSurveyCutout(state && tile && viewNow ? tileRequest(tile.center, tile.fov, state.surveyId) : null, 150, prefetch);
  // Marks for the settled view: what the catalogs know is in the field, and
  // where the Sun, Moon, planets, comets and asteroids are at this moment.
  const marksWanted = showObjects || showBodies || showSolar;
  const marksQuery = marksView ? {
    ra: roundRa(marksView.center.ra_degrees, 2), dec: Number(marksView.center.dec_degrees.toFixed(2)),
    fov: Number(marksView.fov.toFixed(2)), aspect: Number((stageSize.width / stageSize.height).toFixed(3)),
    at: Math.floor(Date.now() / MARKS_TIME_BUCKET_MS) * MARKS_TIME_BUCKET_MS,
    catalogs: shownCatalogs.join(','),
  } : null;
  const marks = useQuery({
    queryKey: ['directorSkyMarks', marksQuery],
    queryFn: () => apiClient.getDirectorSkyMarks(marksQuery!),
    enabled: marksWanted && !!marksQuery, staleTime: 5 * 60_000, retry: retryWhenBusy, retryDelay: 700, refetchOnWindowFocus: false, placeholderData: previous => previous,
  });
  // The picture is re-projected on the GPU for every frame from the tiles
  // fetched so far. Without WebGL the newest tile is laid in through one
  // fitted matrix instead, which is right at the center and drifts toward
  // the edges of a wide view.
  const [webgl, setWebgl] = useState(true);
  // The GPU can drop the canvas's context (a driver reset, too many pages
  // open); the sky is then black until it comes back, so the drawn stars
  // stand in meanwhile.
  const [skyLost, setSkyLost] = useState(false);
  const skyTiles: SkyTileImage[] = useMemo(() => cutout.tiles.map(tile => ({
    key: tile.key, url: tile.url, center: { ra_degrees: tile.request.ra, dec_degrees: tile.request.dec }, fov: tile.request.fov, width: tile.request.width, height: tile.request.height,
  })), [cutout.tiles]);
  const skyMatrix = !webgl && cutout.image && state && stageView
    ? tileMatrix({ center: { ra_degrees: cutout.image.request.ra, dec_degrees: cutout.image.request.dec }, fov: cutout.image.request.fov }, { width: cutout.image.request.width, height: cutout.image.request.height }, stageView, state.viewFov, stageSize)
    : null;
  // The chart under the sky: grid, stars, figures and names, each once the view is wide enough.
  const [showGrid, setShowGrid] = useState(true);
  const [showChart, setShowChart] = useState(true);
  const graticule = useMemo(() => state && stageView && showGrid ? framingGraticule(stageView, state.viewFov, stageSize) : null, [stageView, state?.viewFov, stageSize, showGrid]); // eslint-disable-line react-hooks/exhaustive-deps
  const backdrop = useMemo(() => state && stageView && showChart ? framingBackdrop(stageView, state.viewFov, stageSize) : null, [stageView, state?.viewFov, stageSize, showChart]); // eslint-disable-line react-hooks/exhaustive-deps
  // The survey shows the real stars and the Milky Way; the drawn ones stand in only until a picture is up.
  const pictureUp = !!cutout.image && (webgl ? !skyLost : !!skyMatrix);
  // Finished per-panel stacks, drawn where their plate solves put them: a
  // review of coverage and seams over the plan, never a processed image.
  // Both are remembered in this browser: the layer for every plan, the
  // stack picked for this one.
  // Sky in view: on until it is switched off, for the rig the Visibility
  // panel shows, or the plan's first rig while that panel has none.
  const [showSkyInView, setShowSkyInView] = useState(() => remembered(SKY_IN_VIEW_KEY, ['on', 'off'] as const, 'on') === 'on');
  const chooseShowSkyInView = (on: boolean) => { setShowSkyInView(on); remember(SKY_IN_VIEW_KEY, on ? 'on' : 'off'); };
  const [visibility, setVisibility] = useState<ShownRig>({ state: 'loading' });
  // The rig Visibility shows, by Visibility's own rule and once it knows,
  // so the sky is measured for one rig and not for a guess first. When no
  // rig could be timed, the plan's first rig, which says what it lacks.
  const skyRigId = visibility.state === 'loading' ? null : visibility.state === 'ready' && visibility.rigId ? visibility.rigId : preferredRigIds[0] ?? null;
  const skyRig = useMemo(() => {
    const entry = rigList.find(rig => rig.rig.id === skyRigId);
    return entry ? { id: entry.rig.id, name: entry.catalog_name, slug: entry.catalog_slug } : null;
  }, [rigList, skyRigId]);
  const skyWaiting = rigs.isPending ? 'Loading the rigs…'
    : rigs.isError ? `The rigs could not be loaded: ${message(rigs.error)}`
    : visibility.state === 'loading' ? 'Working out the sky in view…'
    : null;
  // What that rig shoots: its own framing's center when it has one, else
  // the shared target. It is counted once it rests: after a drag has
  // ended or typing has stopped, not at every move.
  const skyOwn = skyRig ? liveRigCenters[skyRig.id] : undefined;
  const skyTargetNow = skyOwn ?? state?.center ?? null;
  const skyTargetRa = skyTargetNow?.ra_degrees;
  const skyTargetDec = skyTargetNow?.dec_degrees;
  const skyTargetLive = useMemo(() => (skyTargetRa === undefined || skyTargetDec === undefined ? null : { ra_degrees: skyTargetRa, dec_degrees: skyTargetDec }), [skyTargetRa, skyTargetDec]);
  const skyTarget = useDebounced(skyTargetLive, SKY_TARGET_REST_MS);
  const skyInView = useSkyInView({ rig: skyRig, waiting: skyWaiting, on: showSkyInView && state !== null, target: skyTarget, targetMoving: skyTarget !== skyTargetLive, ownFraming: skyOwn !== undefined, viewCenter: settledView?.center ?? null });
  const [showStacks, setShowStacks] = useState(() => remembered(STACKS_KEY, ['on', 'off'] as const, 'on') === 'on');
  const chooseShowStacks = (on: boolean) => { setShowStacks(on); remember(STACKS_KEY, on ? 'on' : 'off'); };
  const [stackPick, setStackPick] = useState(() => { try { return window.localStorage.getItem(STACK_CHOICE_KEY + projectId) ?? ''; } catch { return ''; } });
  const chooseStack = (key: string) => { setStackPick(key); remember(STACK_CHOICE_KEY + projectId, key); };
  const mosaic = useQuery({ queryKey: ['directorMosaic', projectId], queryFn: () => apiClient.getDirectorMosaic(projectId), retry: retryWhenBusy, retryDelay: 700, refetchOnWindowFocus: false, staleTime: 60_000 });
  const refreshMosaic = () => client.invalidateQueries({ queryKey: ['directorMosaic', projectId] });
  // Every stack some panel has, colour first, each once.
  const stackChoices = useMemo(() => {
    const found = new Map<string, SkyPreview>();
    for (const panel of mosaic.data?.panels ?? []) for (const stack of panel.stacks ?? []) if (!found.has(stack.key)) found.set(stack.key, stack);
    return [...found.values()].sort((a, b) => (a.kind === b.kind ? 0 : a.kind === 'color' ? -1 : 1) || a.label.localeCompare(b.label));
  }, [mosaic.data]);
  // Every kind of stack the plan's rigs are fused into, each once.
  const fusedChoices = useMemo(() => [...new Map((mosaic.data?.fused ?? []).flatMap(fused => fused.stacks).map(stack => [fusedKey(stack), stack])).entries()]
    .map(([key, stack]) => ({ key, stack }))
    .sort((a, b) => (a.stack.kind === b.stack.kind ? 0 : a.stack.kind === 'color' ? -1 : 1) || a.stack.label.localeCompare(b.stack.label)), [mosaic.data]);
  // A stack picked before that no panel has now falls back to each panel's best.
  const stackChoice = stackChoices.some(stack => stack.key === stackPick) || fusedChoices.some(({ key }) => key === stackPick) ? stackPick : '';
  const stackChoiceName = stackChoices.find(stack => stack.key === stackChoice);
  const hasStacks = stackChoices.length > 0 || fusedChoices.length > 0;
  // The fused stacks of the kind picked, one per fused target; none when a
  // panel's own stack is picked.
  const fusedShown = useMemo(() => (mosaic.data?.fused ?? []).flatMap(fused => fused.stacks.filter(stack => fusedKey(stack) === stackChoice)
    .map(stack => ({ id: `${fused.fused_project}-${fused.name}`, fused, stack }))), [mosaic.data, stackChoice]);
  const viewFov = state?.viewFov;
  const placedStacks = useMemo(() => {
    if (!showStacks || viewFov === undefined || !stageView || !mosaic.data) return [];
    const wanted = fusedShown.length > 0
      ? fusedShown.map(({ id, stack }) => ({ id, preview: stack as SkyPreview | null }))
      : mosaic.data.panels.map(panel => ({ id: `${panel.rig.id}-${panel.panel_id}`, preview: shownStack(panel, stackChoice) }));
    return wanted.flatMap(({ id, preview }) => {
      const matrix = preview ? stackMatrix(preview, stageView, viewFov, stageSize) : null;
      return preview && matrix ? [{ id, preview, matrix }] : [];
    });
  }, [showStacks, viewFov, stageView, mosaic.data, stageSize, stackChoice, fusedShown]);
  // The active framing's panels: which one is chosen, what each has shot,
  // and which are locked, by hand or by their frames. A panel with frames
  // is where those frames were taken, so it never moves.
  const [selectedPanel, setSelectedPanel] = useState<string | null>(null);
  // Frames belong to the framing they were shot under: the saved one, as the
  // server reads them. A rig framed separately since keeps its frames on the
  // shared panels until the save.
  const savedRigFramings = draft.data?.draft?.rig_framings;
  const framesByKey = useMemo(() => {
    const shot = new Map<string, number>();
    for (const panel of mosaic.data?.panels ?? []) {
      // A rig framed on its own shoots its own panels under the same ids.
      const key = `${savedRigFramings?.some(own => own.rig_id === panel.rig.id) ? panel.rig.id : ''}|${panel.panel_id}`;
      shot.set(key, (shot.get(key) ?? 0) + (panel.progress?.acquired ?? 0));
    }
    return shot;
  }, [mosaic.data, savedRigFramings]);
  const framesOf = useCallback((rig: string | null, id: string) => framesByKey.get(`${rig ?? ''}|${id}`) ?? 0, [framesByKey]);
  // Rigs outlined because a locked shot panel hides their field, only on a
  // plan page, where it is known which rigs are on; not the rigs that shot
  // a locked panel. A person may hide one for the visit; nothing is saved.
  const [hiddenOutlines, setHiddenOutlines] = useState<string[]>([]);
  const lockedShown = useMemo(() => {
    if (!state || !onToggleRig) return [];
    const locked = new Set(state.layout.panels.filter(panel => panel.locked && panel.measured).map(panel => panel.id));
    const shotBy = new Set((mosaic.data?.panels ?? [])
      .filter(panel => locked.has(panel.panel_id) && (panel.progress?.acquired ?? 0) > 0 && !state.rigFramings.some(own => own.rig_id === panel.rig.id))
      .map(panel => panel.rig.id));
    return lockedOutlines(state, rigList, shootingRigIds ?? [], shotBy);
  }, [state, onToggleRig, mosaic.data, rigList, shootingRigIds]);
  // Where each shot panel's frames say it was, as the server reads them.
  const measuredByKey = useMemo(() => new Map((mosaic.data?.measured ?? []).map(entry => [`${entry.framing_rig_id ?? ''}|${entry.panel_id}`, entry.geometry])), [mosaic.data]);
  const targetAngleByKey = useMemo(() => new Map((mosaic.data?.measured ?? []).map(entry => [`${entry.framing_rig_id ?? ''}|${entry.panel_id}`, entry.target_angle_degrees ?? null])), [mosaic.data]);
  const activeKey = active?.rig ?? null;
  const panelFrames = useCallback((id: string) => framesOf(activeKey, id), [framesOf, activeKey]);
  const panelLocked = useCallback((id: string) => { const panel = active && findPanel(active.layout, id); return !!panel && (panel.locked || (!panel.unlocked_by_hand && panelFrames(id) > 0)); }, [active, panelFrames]);
  const heldIn = useCallback((rig: string | null, layout: DirectorLayout) => layout.panels.some(panel => panel.locked || (!panel.unlocked_by_hand && framesOf(rig, panel.id) > 0)), [framesOf]);
  // Locked panels hold the shared center and angle: the shared framing's,
  // and those of a rig framed on its own that follows either.
  const followersHeld = (follows: (own: DirectorRigFraming) => boolean): string[] => !state ? [] : state.rigFramings.filter(own => follows(own) && heldIn(own.rig_id, own.layout)).map(own => own.rig_id);
  const sharedHeld = !!state && heldIn(null, state.layout);
  const centerHolders = followersHeld(own => own.center === null);
  const angleHolders = followersHeld(own => own.position_angle_degrees === null);
  const centerHeld = sharedHeld || centerHolders.length > 0;
  const angleHeld = sharedHeld || angleHolders.length > 0;
  const layoutLocked = centerHeld || angleHeld;
  // Who holds the shared center or angle, in a few words.
  const heldBy = (rigs: string[]) => sharedHeld || rigs.length === 0 ? 'Locked panels' : `Locked panels of ${rigs.map(rigName).join(' and ')}`;
  const holders = [...new Set([...centerHolders, ...angleHolders])];
  const followed = centerHeld && angleHeld ? 'center and camera angle' : centerHeld ? 'center' : 'camera angle';
  const heldNote = sharedHeld ? 'Locked panels prevent changes to the center and camera angle. Unlock them to move the whole mosaic.'
    : `${heldBy(holders)} prevent changes to the shared ${followed}. Unlock them, or give ${holders.length === 1 ? rigName(holders[0]) : 'those rigs'} ${holders.length === 1 ? 'its' : 'their'} own ${followed}.`;
  // A new panel size moves every planned panel off the center; one locked
  // there holds the size. A shot panel stays as shot whatever the size.
  const holdsSize = useCallback((rig: string | null, layout: DirectorLayout) => layout.panels.some(panel => !panel.measured && (panel.locked || (!panel.unlocked_by_hand && framesOf(rig, panel.id) > 0)) && (Math.abs(panel.x) > 1e-9 || Math.abs(panel.y) > 1e-9)), [framesOf]);
  const sizeLocked = !!state && holdsSize(null, state.layout);
  // A panel with frames is locked in the draft too, so the server holds it
  // there for every client, and a locked panel is drawn where its frames
  // say it was shot. Both are the view's own choices, saved quietly, and
  // neither touches a panel someone unlocked by hand. A panel moved before
  // its frames were known goes back to its saved place.
  useEffect(() => {
    if (!state || (framesByKey.size === 0 && measuredByKey.size === 0)) return;
    const settle = (rig: string | null, layout: DirectorLayout, restored?: string[]): DirectorLayout | null => {
      let changed = false;
      const savedLayout = savedState ? layoutIn(savedState, rig) : null;
      const panels = layout.panels.map(panel => {
        let next = panel;
        if (!next.locked && !next.unlocked_by_hand && framesOf(rig, next.id) > 0) {
          next = { ...next, locked: true };
          const saved = savedLayout ? findPanel(savedLayout, next.id) : undefined;
          if (saved && (Math.abs(saved.x - next.x) > 1e-9 || Math.abs(saved.y - next.y) > 1e-9 || turnOf(saved) !== turnOf(next))) {
            next = { ...next, x: saved.x, y: saved.y };
            if (turnOf(saved) === 0) delete next.angle_offset_degrees; else next.angle_offset_degrees = turnOf(saved);
            restored?.push(panelLabel(next));
          }
        }
        const shot = next.locked ? measuredByKey.get(`${rig ?? ''}|${next.id}`) : undefined;
        if (shot && JSON.stringify(shot) !== JSON.stringify(next.measured ?? null)) next = { ...next, measured: shot };
        if (next !== panel) changed = true;
        return next;
      });
      return changed ? { ...layout, panels } : null;
    };
    const restored: string[] = [];
    const shared = settle(null, state.layout, restored);
    const own = state.rigFramings.map(entry => settle(entry.rig_id, entry.layout, restored));
    if (!shared && own.every(entry => !entry)) return;
    adjust(current => current && {
      ...current, layout: settle(null, current.layout) ?? current.layout,
      rigFramings: current.rigFramings.map(entry => ({ ...entry, layout: settle(entry.rig_id, entry.layout) ?? entry.layout })),
    });
    if (restored.length > 0) setPanelNotice(`${restored.join(', ')} ${restored.length === 1 ? 'has' : 'have'} frames: moved back to the saved place and locked.`);
  }, [state, savedState, framesByKey, measuredByKey, framesOf, adjust, setPanelNotice]);
  // Another framing's panels start with nothing chosen and nothing to undo.
  useEffect(() => { setPast([]); setFuture([]); setSelectedPanel(null); }, [activeRig]);
  const [extendScope, setExtendScope] = useState<ExtendScope>('mosaic');
  const [extendOverlap, setExtendOverlap] = useState<number | null>(null);
  const editLayout = useCallback((next: DirectorLayout, what: string) => {
    if (!active || next === active.layout) return;
    setPast(list => [...list.slice(-49), { rig: active.rig, layout: active.layout }]);
    setFuture([]);
    const rig = active.rig;
    update(current => withLayout(current, rig, next));
    setPanelNotice(what);
  }, [active, update, setPanelNotice]);
  const stepHistory = (back: boolean) => {
    if (!state) return;
    const from = back ? past : future;
    const entry = from[from.length - 1];
    if (!entry) return;
    (back ? setPast : setFuture)(from.slice(0, -1));
    const now = layoutIn(state, entry.rig);
    if (!now) return;
    (back ? setFuture : setPast)(list => [...list, { rig: entry.rig, layout: now }]);
    if (selectedPanel && !findPanel(entry.layout, selectedPanel)) setSelectedPanel(null);
    update(current => withLayout(current, entry.rig, entry.layout));
    setPanelNotice(back ? 'Undid the last panel change.' : 'Redid the panel change.');
  };
  const addOverlap = Math.max(active?.layout.min_overlap_percent ?? 0, extendOverlap ?? active?.layout.min_overlap_percent ?? 0);
  const extend = (direction: Direction) => {
    if (!active) return;
    const step = cameraStep(direction, active.positionAngle);
    const chosen = extendScope === 'panel' && selectedPanel && findPanel(active.layout, selectedPanel);
    const result = chosen ? extendFrom(active.layout, chosen.id, step, addOverlap, activeBoxes, overlapOf) : extendMosaic(active.layout, step, addOverlap, activeBoxes, overlapOf);
    if (result.added.length === 0) { setPanelNotice(result.skipped.length ? `A panel is already there: ${result.skipped.map(id => labelOf(active.layout, id)).join(', ')}.` : 'Nothing to add.'); return; }
    editLayout(result.layout, `Added ${result.added.map(id => labelOf(result.layout, id)).join(', ')} ${chosen ? `${direction} of ${panelLabel(chosen)}` : `on the ${direction} side`}.`);
    if (result.added.length === 1) setSelectedPanel(result.added[0]);
  };
  const addAt = (fromId: string, step: [number, number]) => {
    if (!active) return;
    const result = extendFrom(active.layout, fromId, step, addOverlap, activeBoxes, overlapOf);
    if (result.added.length === 0) { setPanelNotice(`A panel is already there: ${result.skipped.map(id => labelOf(active.layout, id)).join(', ')}.`); return; }
    editLayout(result.layout, `Added ${labelOf(result.layout, result.added[0])} beside ${labelOf(active.layout, fromId)}.`);
    setSelectedPanel(result.added[0]);
  };
  // The turns a turned panel settles on: the framing's own, and each other
  // panel's, a shot one's as its outline leans.
  const turnCandidates = (id: string) => [0, ...activeShapes.filter(shape => shape.id !== id).map(shapeTurn)];
  /** Turn the chosen panel to `degrees` from the framing's angle, saying
   *  what the turn leaves short of the rule. */
  const turnChosen = (id: string, degrees: number) => {
    if (!active) return;
    const next = turnPanel(active.layout, id, degrees);
    const fresh = freshFrom(active.layout, next, id);
    const turn = turnOf(findPanel(next, id) ?? { id, x: 0, y: 0, locked: false });
    editLayout(next, `${turn === 0 ? `Turned ${labelOf(next, id)} back to the framing angle` : `Turned ${labelOf(next, id)} ${signedTurn(turn)} from the framing`}${fresh.length ? `, but ${fresh.map(issue => describeIssue(issue, panel => labelOf(next, panel))).join('; ')}` : ''}.`);
  };
  // What each panel is short of, for the sky and the list.
  const layoutIssueList = useMemo(() => (active?.panel && coverageFor(cover, active.rig, active.layout)?.issues) || (active?.geometry?.issues ?? []), [active, cover]);
  const flagged = useMemo(() => flaggedPanels(layoutIssueList), [layoutIssueList]);
  // A view narrower than the footprint hides its edges and handle. The fit
  // takes every panel corner as it is drawn, turned by the camera angle,
  // and the handle past the top edge. It widens the view once when the
  // geometry first arrives, and fits it exactly on request.
  const fitView = useCallback((widenOnly: boolean) => update(current => {
    const request = previewRequest(current, rigList);
    const own = rigGeometries(current, rigList).flatMap(entry => entry.geometry.panels);
    const shared = request && (sharedInUse || own.length === 0) ? framingGeometry(request) : null;
    const corners = [...(shared?.panels ?? []), ...own].flatMap(panel => panel.corners);
    const handle = shared && shared.panels.length > 0 ? (fov: number) => rotationHandleSky(current, shared.extent, fov) : null;
    // Panels added on one side leave the target off the mosaic's middle;
    // the view centers on the middle of the shared panels.
    const xs = current.layout.panels.map(panel => panel.x);
    const ys = current.layout.panels.map(panel => panel.y);
    const middle = shared && current.panel && xs.length > 0
      ? deprojectFrom(current.center, cameraToPlane((Math.min(...xs) + Math.max(...xs)) / 2, (Math.min(...ys) + Math.max(...ys)) / 2, current.panel, current.positionAngle))
      : current.center;
    const fov = fitViewFov(corners, handle, middle, rotateSky ? current.positionAngle : 0, stageSize);
    return fov === null ? {} : { viewFov: widenOnly ? Math.max(current.viewFov, fov) : fov, viewCenter: middle };
  }), [update, rigList, sharedInUse, rotateSky, stageSize]);
  const fitted = useRef(false);
  const hasGeometry = !!geometry;
  useEffect(() => {
    if (!hasGeometry || fitted.current) return;
    fitted.current = true;
    fitView(true);
  }, [hasGeometry, fitView]);

  const save = useMutation({
    retry: false,
    mutationFn: (sent: FramingState | null) => {
      if (!sent || !draft.data) throw new Error('Nothing to save');
      return apiClient.saveDirectorFramingDraft(draftFromState(sent, projectId, draft.data.draft?.revision ?? 0));
    },
    onSuccess: (saved, sent) => {
      setNotice(`Saved framing revision ${saved.draft?.revision ?? 0}.`);
      setUndo(null);
      // What was saved is the new baseline. The state stays as it is, so
      // the view does not jump back to the target and an edit typed while
      // the save was out is still an edit.
      if (saved.draft && sent) {
        shownRevision.current = saved.draft.revision;
        const stored = stateFromDraft(saved.draft);
        setBaseline({ ...stored, targetName: sent.targetName.trim() === stored.targetName ? sent.targetName : stored.targetName, viewCenter: sent.viewCenter, viewFov: sent.viewFov });
      }
      client.setQueryData<DirectorFramingDraftView>(draftKey, saved);
    },
    // The server writes each locked panel's shot geometry from its frames on
    // every save, so the panels are read again after one, and after a
    // refusal, in case frames landed since they were read.
    onSettled: () => { void refreshMosaic(); },
  });
  const httpError = isAxiosError(save.error) ? save.error : save.error instanceof Error && isAxiosError(save.error.cause) ? save.error.cause : null;
  const stale = httpError?.response?.status === 409;
  // On the project page the save bar saves the framing with the plan. Only
  // someone's edit counts as unsaved; a framing taken from the catalog, or
  // one this view filled in, is saved quietly with the next save, since
  // activation needs it stored.
  // Unsaved means the bar can say what changed: a difference the list cannot
  // name, such as the same rigs in another order, is no edit.
  const changes = baseline ? describeFramingChanges(baseline, state, id => rigList.find(rig => rig.rig.id === id)?.catalog_name ?? 'a rig') : ['new framing'];
  const edited = !!state && !!draft.data && changes.length > 0;
  const firstSave = !!state && !!draft.data && !edited && (!savedState || planFields(state) !== planFields(savedState));
  const reported = { unsaved: canWrite && edited, changes };
  // What the server would refuse, said at the field before a save.
  const problems = useMemo(() => state ? framingProblems(state, rigList, id => rigList.find(entry => entry.rig.id === id)?.catalog_name ?? 'A rig') : [], [state, rigList]);
  const refusal = problems.length > 0 ? problems.map(problem => problem.message).join('; ') : null;
  const problemAt = (field: string) => problems.some(problem => problem.field === field);
  const managed = useDraftSection('framing', {
    label: 'Framing',
    order: 1,
    unsaved: heldReport?.unsaved ?? reported.unsaved,
    pending: canWrite && firstSave,
    changes: heldReport?.changes ?? reported.changes,
    save: async () => {
      if (stale) return 'the framing changed elsewhere; reload it first';
      if (refusal) return refusal;
      if (!state || !draft.data) return false;
      setNotice('');
      setProblem('');
      try { await save.mutateAsync(state); } catch (error) { return message(error); }
      return true;
    },
    discard: () => {
      setState(baseline ?? savedState);
      setUndo(null);
      setNotice('');
      setPanelNotice('');
      forgetHistory();
      save.reset();
    },
  });

  // Drag pans the view; the wheel zooms about the center. Every drag works
  // on the sky: the grabbed point is deprojected from the stage, so a pan
  // near the pole or a wide view behaves like a narrow one at the equator.
  const stageScale = () => (stage.current ? stageSize.width / Math.max(1, stage.current.clientWidth) : 1);
  const stagePoint = (event: ReactPointerEvent<HTMLDivElement>): [number, number] => {
    const rect = event.currentTarget.getBoundingClientRect();
    const k = stageSize.width / Math.max(1, rect.width);
    return [(event.clientX - rect.left) * k, (event.clientY - rect.top) * k];
  };
  const geometryRef = useRef<DirectorFramingPreview | undefined>(undefined);
  // A camera-frame place of the active framing, in panel sizes (or degrees),
  // on the stage; and a stage point back as a camera-frame place.
  const cameraOnStage = (x: number, y: number, view: StageView): [number, number] | null => {
    if (!state || !active?.panel) return null;
    const at = projectOn(view, deprojectFrom(active.center, cameraToPlane(x, y, active.panel, active.positionAngle)));
    return at ? toStage(at, state.viewFov, stageSize) : null;
  };
  const degreesOnStage = (place: Point, view: StageView): [number, number] | null => {
    if (!state || !active) return null;
    const at = projectOn(view, deprojectFrom(active.center, cameraDegreesToPlane(place, active.positionAngle)));
    return at ? toStage(at, state.viewFov, stageSize) : null;
  };
  const stageToCamera = (point: [number, number], view: StageView): [number, number] | null => {
    if (!state || !active?.panel) return null;
    const sky = deprojectOn(view, fromStage(point[0], point[1], state.viewFov, stageSize));
    const offset = offsetFrom(active.center, sky);
    return offset ? planeToCamera(offset, active.panel, active.positionAngle) : null;
  };
  /** The active framing's panel under a stage point, the last drawn first. */
  const panelAt = (point: [number, number], view: StageView): string | null => {
    const shown = geometryRef.current?.panels ?? [];
    for (let index = shown.length - 1; index >= 0; index -= 1) {
      const corners = stageCorners(shown[index].corners, view);
      if (corners && insidePolygon(point, corners, state!.viewFov, stageSize)) return shown[index].id;
    }
    return null;
  };
  /** The add handles round the chosen panel: one on each side and corner. */
  const ADD_STEPS: Array<[number, number]> = [[-1, 1], [0, 1], [1, 1], [-1, 0], [1, 0], [-1, -1], [0, -1], [1, -1]];
  const addHandles = (view: StageView): Array<{ step: [number, number]; at: [number, number] }> => {
    const chosen = active && selectedPanel ? findPanel(active.layout, selectedPanel) : undefined;
    if (!chosen || !canWrite || !activeShown || !activeBoxes) return [];
    // At the middle of each side and each corner of its real outline.
    const box = activeBoxes(chosen);
    const [cx, cy] = [(box[0] + box[1]) / 2, (box[2] + box[3]) / 2];
    return ADD_STEPS.flatMap(step => {
      const at = cameraOnStage(cx + (step[0] * (box[1] - box[0])) / 2, cy + (step[1] * (box[3] - box[2])) / 2, view);
      return at ? [{ step, at }] : [];
    });
  };
  /** The chosen panel's turn handle: past its top edge along its own up. */
  const turnHandle = (view: StageView): { at: [number, number]; middle: [number, number] } | null => {
    const chosen = active && selectedPanel ? findPanel(active.layout, selectedPanel) : undefined;
    if (!state || !chosen || !canWrite || !activeShown || !active?.panel || panelLocked(chosen.id)) return null;
    const shape = activeShapes.find(entry => entry.id === chosen.id);
    if (!shape) return null;
    const tip = projectOn(view, panelHandleSky(active.center, active.positionAngle, shapeCenter(shape), turnOf(chosen), active.panel.height_degrees / 2, state.viewFov));
    const middle = degreesOnStage(shapeCenter(shape), view);
    return tip && middle ? { at: toStage(tip, state.viewFov, stageSize), middle } : null;
  };
  const stateRef = useRef(state);
  stateRef.current = state;
  /** End the drag in hand and put back what it moved: a cancelled touch, a
   *  lost capture, Escape, or a pointer that let go without a pointerup. */
  const cancelDrag = (say = true) => {
    const ended = drag.current;
    if (!ended) return false;
    drag.current = null;
    setHeldReport(null);
    if (ended.panel) {
      const { id, rig, before, moved } = ended.panel;
      if (moved) {
        update(current => withLayout(current, rig, before));
        if (say) setPanelNotice(`Put ${labelOf(before, id)} back.`);
      }
    } else if (ended.kind === 'look') update({ viewCenter: ended.center });
    else if (ended.kind === 'sky') update({ viewCenter: ended.center, center: ended.target });
    else if (ended.kind === 'rotate') update({ positionAngle: ended.angle });
    else if (ended.kind === 'target') {
      const { rig, ownCenter, target } = ended;
      if (rig) update(current => ({ rigFramings: current.rigFramings.map(own => own.rig_id === rig ? { ...own, center: ownCenter ?? null } : own) }));
      else update({ center: target });
    }
    return true;
  };
  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!state || !stageView || event.button !== 0) return;
    // One pointer drags at a time: a second finger or a pen while a drag is
    // in hand is ignored. The same pointer pressing again lost its last
    // release, so that drag is put back first.
    if (drag.current) {
      if (drag.current.pointer !== event.pointerId) return;
      cancelDrag(false);
    }
    const point = stagePoint(event);
    const geometry = geometryRef.current;
    // Handles take a press within a finger's reach on a small stage, the nearest first.
    const reach = handleReach(stageSize.width / Math.max(1, event.currentTarget.getBoundingClientRect().width));
    const begin = { x: event.clientX, y: event.clientY, view: stageView, center: state.viewCenter, target: state.center, pointer: event.pointerId, angle: state.positionAngle };
    // A press on an add handle round the chosen panel adds a panel there;
    // the chosen panel's own handle turns it alone.
    if (selectedPanel && !event.shiftKey) {
      const turning = turnHandle(stageView);
      const hit = nearestWithin([...addHandles(stageView).map(entry => ({ at: entry.at, step: entry.step as [number, number] | null })), ...(turning ? [{ at: turning.at, step: null }] : [])], point, reach);
      if (hit?.step) { addAt(selectedPanel, hit.step); return; }
      if (hit && active) {
        drag.current = { ...begin, kind: 'turn', rig: active.rig, grab: [0, 0], panel: { id: selectedPanel, rig: active.rig, before: active.layout, moved: false } };
        setHeldReport({ unsaved: reported.unsaved, changes: reported.changes });
        event.currentTarget.setPointerCapture(event.pointerId);
        return;
      }
    }
    // The handle turns the camera in either mode. Otherwise a drag moves the
    // rectangle when it starts on it, or the sky under a pinned rectangle;
    // Shift looks around without moving the target in both modes.
    let kind: 'look' | 'sky' | 'target' | 'rotate' | 'panel' = event.shiftKey ? 'look' : dragMode === 'sky' ? 'sky' : 'look';
    // The rig being framed on its own comes first: a drag on its grid moves
    // its own center, and detaches it from the shared one if it followed it.
    // A rig that is off, or no longer listed, is drawn dim and stays put.
    const own = ownRigsRef.current.find(entry => entry.rigId === editingRef.current && rigLive(entry.rigId));
    let rig: string | null = null;
    const pressed = activeShown && active?.geometry ? panelAt(point, stageView) : null;
    if (own && kind === 'look' && !event.shiftKey && dragMode === 'rectangle' && own.geometry.panels.some(panel => { const corners = stageCorners(panel.corners, stageView); return corners && insidePolygon(point, corners, state.viewFov, stageSize); })) {
      kind = 'target';
      rig = own.rigId;
      // Its locked panels hold its center where it is.
      if (heldIn(own.rigId, own.layout.layout)) {
        kind = 'look';
        setPanelNotice(`Locked panels keep ${rigName(own.rigId)}'s framing in place. Choose Panel to drag one panel, or unlock them.`);
      }
    } else if (geometry && geometry.panels.length > 0 && sharedInUse) {
      // A hidden shared framing has no handle to take hold of, and a
      // locked one shows none.
      const handleAt = angleHeld ? null : projectOn(stageView, rotationHandleSky(state, geometry.extent));
      const handle = handleAt ? toStage(handleAt, state.viewFov, stageSize) : null;
      if (handle && Math.hypot(handle[0] - point[0], handle[1] - point[1]) <= Math.max(18, reach)) kind = 'rotate';
      else if (kind === 'look' && !event.shiftKey && dragMode === 'rectangle' && pressed) kind = 'target';
    }
    let panel: { id: string; rig: string | null; before: DirectorLayout; moved: boolean } | undefined;
    // Panel mode moves the one panel under the pointer; a locked one stays
    // and the drag looks around instead.
    if (dragMode === 'panel' && !event.shiftKey && pressed && kind !== 'rotate' && active) {
      if (canWrite && !panelLocked(pressed)) {
        kind = 'panel';
        panel = { id: pressed, rig: active.rig, before: active.layout, moved: false };
      } else {
        kind = 'look';
        if (canWrite) setPanelNotice(`${labelOf(active.layout, pressed)} is locked${panelFrames(pressed) > 0 ? ` by its ${panelFrames(pressed)} frames` : ''}.`);
      }
    }
    // Locked panels hold the shared center and angle: dragging the
    // rectangle, or the sky with the target on it, looks around instead.
    const holders = (kind === 'target' && rig === null) || kind === 'sky' ? (centerHeld ? centerHolders : null) : kind === 'rotate' && angleHeld ? angleHolders : null;
    if (holders) {
      kind = 'look';
      setPanelNotice(`${heldBy(holders)} keep the mosaic in place. Choose Panel to drag one panel, or unlock them.`);
    }
    // Where the pointer took hold, relative to the target (or the panel),
    // so it follows the hand instead of jumping to it.
    const pointerOffset = fromStage(point[0], point[1], state.viewFov, stageSize);
    const target = own && rig ? own.layout.center : state.center;
    const targetOffset = projectOn(stageView, target) ?? [0, 0];
    let grab: [number, number] = [pointerOffset[0] - targetOffset[0], pointerOffset[1] - targetOffset[1]];
    if (panel && active) {
      const at = stageToCamera(point, stageView);
      const placed = findPanel(active.layout, panel.id)!;
      grab = at ? [at[0] - placed.x, at[1] - placed.y] : [0, 0];
    }
    const ownCenter = rig ? state.rigFramings.find(entry => entry.rig_id === rig)?.center ?? null : undefined;
    drag.current = { ...begin, kind, rig, target, grab, panel, pressed, ownCenter };
    // The save bar keeps what it said until the drag ends: a bar appearing
    // mid-drag would push the stage down under the pointer.
    setHeldReport({ unsaved: reported.unsaved, changes: reported.changes });
    event.currentTarget.setPointerCapture(event.pointerId);
  };
  const onPointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!drag.current || !state || event.pointerId !== drag.current.pointer) return;
    // No button held: the release never arrived. A panel goes back to where
    // it was, since its drop was never checked; a look around simply ends.
    if (event.buttons === 0) {
      if (drag.current.panel) cancelDrag();
      else { drag.current = null; setHeldReport(null); }
      return;
    }
    const { view } = drag.current;
    if (drag.current.kind === 'look' || drag.current.kind === 'sky') {
      const scale = pixelScale(state.viewFov, stageSize) * stageScale();
      const dx = (event.clientX - drag.current.x) * scale;
      const dy = (event.clientY - drag.current.y) * scale;
      if (drag.current.kind === 'look') {
        // Slide the window over the plane from where the drag began; the target stays.
        update({ viewCenter: deprojectOn(viewAt(drag.current.center, drag.current.center, view.rotation), [dx, dy]) });
      } else {
        // Move the sky: the view turns and the target goes with it, keeping
        // its place on the stage, as N.I.N.A. does with a pinned rectangle.
        const from = viewAt(drag.current.center, drag.current.center, view.rotation);
        const targetAt = projectOn(from, drag.current.target) ?? [0, 0];
        const viewCenter = deprojectOn(from, [dx, dy]);
        update({ viewCenter, center: deprojectOn(viewAt(viewCenter, viewCenter, view.rotation), targetAt) });
      }
      return;
    }
    const point = stagePoint(event);
    const pointerOffset = fromStage(point[0], point[1], state.viewFov, stageSize);
    if (drag.current.kind === 'panel' && drag.current.panel && active?.panel) {
      // The panel follows the hand, and settles on a place lined up with
      // another panel or at the minimum overlap beside one when near it,
      // against a shot or turned panel's real edges, so a straight drag
      // does not drift off its row by a hair. Alt only keeps a drop short
      // of the rule; arrow keys place it finer.
      const held = drag.current.panel;
      const at = stageToCamera(point, view);
      if (!at) return;
      const tolerance = (SNAP_PX * pixelScale(state.viewFov, stageSize) * stageScale()) / Math.min(active.panel.width_degrees, active.panel.height_degrees);
      const rawX = at[0] - drag.current.grab[0], rawY = at[1] - drag.current.grab[1];
      const { x, y } = snap ? snapPlacement(held.before, held.id, rawX, rawY, tolerance, activeBoxes, overlapOf) : { x: rawX, y: rawY };
      if (Math.hypot(event.clientX - drag.current.x, event.clientY - drag.current.y) > 2) held.moved = true;
      if (held.moved) {
        const placed = movePanel(held.before, held.id, x, y);
        held.last = placed;
        update(current => withLayout(current, held.rig, placed));
      }
      return;
    }
    if (drag.current.kind === 'turn' && drag.current.panel && active?.panel) {
      // The panel turns about its middle toward the hand, read on the
      // framing's plane, and settles on the framing's angle, a neighbour's
      // or a shot panel's when near it.
      const held = drag.current.panel;
      const shape = readFraming(active.center, active.positionAngle, active.panel, held.before).shapes.find(entry => entry.id === held.id);
      const raw = shape ? turnToward(active.center, active.positionAngle, shapeCenter(shape), deprojectOn(view, pointerOffset)) : null;
      if (raw === null) return;
      const degrees = snap ? snapTurn(Math.round(raw * 10) / 10, turnCandidates(held.id), SNAP_TURN_DEG).degrees : Math.round(raw * 10) / 10;
      if (Math.hypot(event.clientX - drag.current.x, event.clientY - drag.current.y) > 2) held.moved = true;
      if (held.moved) {
        const turned = turnPanel(held.before, held.id, degrees);
        held.last = turned;
        update(current => withLayout(current, held.rig, turned));
      }
      return;
    }
    if (drag.current.kind === 'target') {
      const { grab, rig } = drag.current;
      // A press that has not moved is a click: it chooses the panel.
      if (Math.hypot(event.clientX - drag.current.x, event.clientY - drag.current.y) <= 2) return;
      const center = deprojectOn(view, [pointerOffset[0] - grab[0], pointerOffset[1] - grab[1]]);
      if (rig) update(current => ({ rigFramings: current.rigFramings.map(own => own.rig_id === rig ? { ...own, center } : own) }));
      else update({ center });
    } else if (drag.current.kind === 'rotate') {
      // The angle is read on the target's plane, where the camera angle
      // lives, so the handle and the rectangle agree wherever the view is.
      const at = deprojectOn(view, pointerOffset);
      update({ positionAngle: normaliseAngle(Math.round(angleAt(state.center, at) * 10) / 10) });
    }
  };
  /** Keep a placement or a turn the rule found short, as one undoable step. */
  const keepAnyway = (rig: string | null, id: string, before: DirectorLayout, after: DirectorLayout, said: string) => () => {
    const now = stateRef.current ? layoutIn(stateRef.current, rig) : null;
    if (!now || JSON.stringify(now) !== JSON.stringify(before)) { setPanelNotice(`The panels changed since; drag ${labelOf(before, id)} again.`); return; }
    setPast(list => [...list.slice(-49), { rig, layout: before }]);
    setFuture([]);
    update(current => withLayout(current, rig, after));
    setPanelNotice(said);
  };
  const onPointerUp = (event: ReactPointerEvent<HTMLDivElement>) => {
    const ended = drag.current;
    if (!ended || event.pointerId !== ended.pointer) return;
    drag.current = null;
    setHeldReport(null);
    if (!stateRef.current) return;
    const still = Math.hypot(event.clientX - ended.x, event.clientY - ended.y) <= 3;
    if ((ended.kind === 'panel' || ended.kind === 'turn') && ended.panel) {
      const { id, before, moved, rig, last } = ended.panel;
      setSelectedPanel(id);
      // The drop is where the last move put the panel, whether or not the
      // screen has drawn it yet.
      if (!moved || !last) return;
      const after = last;
      update(current => withLayout(current, rig, after));
      const turned = ended.kind === 'turn';
      // A placement or a turn that leaves a thin overlap, a gap or a lone
      // panel the layout did not have springs back unless Alt asks for it.
      const fresh = freshFrom(before, after, id);
      const short = fresh.map(issue => describeIssue(issue, panel => labelOf(after, panel))).join('; ');
      const offRule = `${turned ? 'Turned' : 'Placed'} ${labelOf(after, id)}, but ${short}.`;
      if (fresh.length > 0 && snap && !event.altKey) {
        update(current => withLayout(current, rig, before));
        setPanelNotice(`Not ${turned ? 'turned' : 'placed'}: ${short}.`,
          { label: turned ? 'Turn anyway' : 'Place anyway', run: keepAnyway(rig, id, before, after, offRule) });
        return;
      }
      setPast(list => [...list.slice(-49), { rig, layout: before }]);
      setFuture([]);
      const turn = turnOf(findPanel(after, id) ?? { id, x: 0, y: 0, locked: false });
      const done = turned ? (turn === 0 ? `Turned ${id} back to the framing angle` : `Turned ${id} ${signedTurn(turn)} from the framing`) : `Moved ${id}`;
      setPanelNotice(fresh.length > 0 ? offRule : `${done}.`);
      return;
    }
    // A click chooses the panel under it, or none.
    if (still && (ended.kind === 'look' || ended.kind === 'target' || ended.kind === 'sky')) setSelectedPanel(ended.pressed ?? null);
  };
  // A cancelled touch or a capture taken away puts back what the drag moved.
  const onPointerCancel = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (drag.current && event.pointerId === drag.current.pointer) cancelDrag();
  };
  /** Arrow keys nudge the chosen panel along the camera axis nearest the
   *  arrow's way on screen; [ and ] turn it a degree (Shift: ten); Delete
   *  removes it, L locks it, Escape cancels a drag or lets go, and Ctrl+Z /
   *  Ctrl+Shift+Z undo and redo panel edits. A key pressed on a button over
   *  the sky is that button's, apart from undo, redo and cancelling a drag. */
  const onStageKey = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'Escape' && drag.current) { event.preventDefault(); cancelDrag(); return; }
    if (!state || !active) return;
    const mod = event.metaKey || event.ctrlKey;
    const key = event.key.toLowerCase();
    if (mod && (key === 'z' || key === 'y')) { event.preventDefault(); stepHistory(key === 'z' && !event.shiftKey); return; }
    if (event.target !== event.currentTarget) return;
    if (!selectedPanel) return;
    const layout = active.layout;
    const chosen = findPanel(layout, selectedPanel);
    if (!chosen) return;
    if (event.key === 'Escape') { event.preventDefault(); setSelectedPanel(null); return; }
    if (!canWrite) return;
    // By the key's place, as [ and ] are, so a keyboard layout without an L still has one.
    if (event.code === 'KeyL' && !mod) {
      event.preventDefault();
      const held = panelLocked(chosen.id);
      editLayout(setLocked(layout, chosen.id, !held, panelFrames(chosen.id) > 0), held ? `Unlocked ${panelLabel(chosen)}.` : `Locked ${panelLabel(chosen)}.`);
      return;
    }
    if (event.key === 'Delete' || event.key === 'Backspace') {
      event.preventDefault();
      if (panelLocked(chosen.id)) { setPanelNotice(`${panelLabel(chosen)} is locked: unlock it to remove it.`); return; }
      if (layout.panels.length < 2) { setPanelNotice(`${panelLabel(chosen)} is the only panel. A framing needs at least one.`); return; }
      editLayout({ ...layout, panels: layout.panels.filter(panel => panel.id !== chosen.id) }, `Removed ${panelLabel(chosen)}.`);
      setSelectedPanel(null);
      return;
    }
    // By the key's place, so Shift and keyboard layouts do not change it.
    if (!mod && (event.code === 'BracketLeft' || event.code === 'BracketRight')) {
      event.preventDefault();
      if (panelLocked(chosen.id)) { setPanelNotice(`${panelLabel(chosen)} is locked: unlock it to turn it.`); return; }
      turnChosen(chosen.id, turnOf(chosen) + (event.code === 'BracketRight' ? 1 : -1) * TURN_STEP * (event.shiftKey ? 10 : 1));
      return;
    }
    const arrows: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
    const arrow = arrows[event.key];
    if (!arrow || !active.panel) return;
    event.preventDefault();
    if (panelLocked(chosen.id)) { setPanelNotice(`${panelLabel(chosen)} is locked: unlock it to move it.`); return; }
    // The arrow's way on screen, taken onto the sky and into the camera frame.
    const rad = (skyRotation * Math.PI) / 180;
    const screen: [number, number] = [-arrow[0], -arrow[1]];
    const plane: [number, number] = [screen[0] * Math.cos(-rad) - screen[1] * Math.sin(-rad), screen[0] * Math.sin(-rad) + screen[1] * Math.cos(-rad)];
    const camera = planeToCamera(plane, { width_degrees: 1, height_degrees: 1 }, active.positionAngle);
    const size = NUDGE * (event.shiftKey ? 10 : 1);
    const step: [number, number] = Math.abs(camera[0]) >= Math.abs(camera[1]) ? [Math.sign(camera[0]) * size, 0] : [0, Math.sign(camera[1]) * size];
    editLayout(movePanel(layout, chosen.id, chosen.x + step[0], chosen.y + step[1]), `Nudged ${panelLabel(chosen)}.`);
  };
  const turn = (delta: number) => update(current => ({ positionAngle: normaliseAngle(current.positionAngle + delta) }));
  const zoomBy = (factor: number) => update(current => ({ viewFov: clampFov(current.viewFov * factor) }));
  useEffect(() => {
    const element = stageElement;
    if (!element) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      // The zoom follows how far the wheel turned: a mouse notch is about
      // 100 pixels and zooms 1.2 times, and a trackpad's many small steps
      // add up to the same for the same distance.
      const pixels = event.deltaY * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? element.clientHeight || 800 : 1);
      const factor = Math.exp(Math.max(-Math.LN2, Math.min(Math.LN2, pixels * WHEEL_ZOOM_PER_PIXEL)));
      update(current => ({ viewFov: clampFov(current.viewFov * factor) }));
    };
    element.addEventListener('wheel', onWheel, { passive: false });
    return () => element.removeEventListener('wheel', onWheel);
  }, [update, stageElement]);

  const survey = surveys.data?.find(entry => entry.id === state?.surveyId);
  const panelRig = rigList.find(entry => entry.rig.id === state?.panelRigId);
  const ownRigsRef = useRef(ownRigs);
  ownRigsRef.current = ownRigs;
  const editingRef = useRef<string | null>(null);
  editingRef.current = editingRig;
  const editing = state?.rigFramings.find(own => own.rig_id === editingRig) ?? null;
  const editOwn = (patch: Partial<DirectorRigFraming>) => update(current => ({ rigFramings: current.rigFramings.map(own => own.rig_id === editingRig ? { ...own, ...patch } : own) }));
  const frameRig = (id: string) => {
    if (!id) return;
    update(current => current.rigFramings.some(own => own.rig_id === id) ? {} : ({ rigFramings: [...current.rigFramings, { rig_id: id, center: null, position_angle_degrees: null, layout: keepHandUnlocks({ ...current.layout, panels: current.layout.panels.map(panel => setLocked({ ...current.layout, panels: [panel] }, panel.id, false).panels[0]) }, current.layout), panel: panelForRig(rigList, id) ? null : current.panel }] }));
    setEditingRig(id);
  };
  // A rig whose field would move a shared mosaic's panels asks first: frame
  // it on its own, or size the shared mosaic by it anyway.
  const [askRig, setAskRig] = useState<string | null>(null);
  const movesMosaic = (rigId: string) => {
    const field = panelForRig(rigList, rigId);
    return !!state && state.layout.panels.length > 1 && !!field && !!state.panel && !sameSize(field, state.panel);
  };
  // The question takes the focus, and gives it back to its rig's card.
  // Focused as it is drawn: a rig just turned on is drawn asking only once
  // the page has heard it is on.
  const askRef = useCallback((element: HTMLDivElement | null) => element?.focus(), []);
  const cardRefs = useRef(new Map<string, HTMLLIElement>());
  const [focusCard, setFocusCard] = useState<{ id: string } | null>(null);
  useEffect(() => { if (focusCard) cardRefs.current.get(focusCard.id)?.focus(); }, [focusCard]);
  const answer = (id: string, then: () => void) => { setAskRig(null); then(); setFocusCard({ id }); };
  // A question whose rig went off, or whose mosaic is down to one panel,
  // goes. A rig just turned on asks before the page has heard it is on, so
  // only a rig seen on and then off counts.
  const shootingBefore = useRef(shootingRigIds);
  useEffect(() => {
    const before = shootingBefore.current;
    shootingBefore.current = shootingRigIds;
    if (!askRig || !state) return;
    const field = panelForRig(rigList, askRig);
    const wentOff = !!onToggleRig && (before ?? []).includes(askRig) && !(shootingRigIds ?? []).includes(askRig);
    const still = !wentOff && !state.rigFramings.some(own => own.rig_id === askRig) && state.layout.panels.length > 1 && !!field && !!state.panel && !sameSize(field, state.panel);
    if (!still) setAskRig(null);
  }, [askRig, state, rigList, onToggleRig, shootingRigIds]);
  const chooseRig = (rigId: string, ask = true) => {
    // A new size moves every panel off the center, a locked one too.
    if (sizeLocked) { setPanelNotice('A locked panel away from the center prevents changes to panel size. Unlock it to frame with another rig.'); return; }
    if (ask && rigId && movesMosaic(rigId)) { setAskRig(rigId); return; }
    setAskRig(null);
    update({ panelRigId: rigId || null, panel: rigId ? panelForRig(rigList, rigId) : null });
  };
  const number = (value: string, fallback: number) => { const parsed = Number(value); return Number.isFinite(parsed) ? parsed : fallback; };

  // The rigs that shoot this plan come first; the rest fold away.
  const inPlan = (id: string) => preferredRigIds.includes(id) || (shootingRigIds ?? []).includes(id);
  const planRigs = rigList.filter(entry => inPlan(entry.rig.id));
  const otherRigs = rigList.filter(entry => !inPlan(entry.rig.id));
  const onRigs = rigList.filter(entry => (shootingRigIds ?? []).includes(entry.rig.id));
  const offRigs = rigList.filter(entry => !(shootingRigIds ?? []).includes(entry.rig.id));
  const orphans = state?.rigFramings.filter(own => !rigList.some(entry => entry.rig.id === own.rig_id)) ?? [];
  if (draft.isPending) return <p role="status">Loading framing...</p>;
  // A refetch that fails keeps the framing on screen, edits and all, under
  // a line that offers to try again; only a first load has nothing to show.
  if (draft.isError && !draft.data) return <p className="director-error" role="alert">{message(draft.error)} <button type="button" onClick={() => void draft.refetch()}>Retry</button></p>;
  if (!state) return <StartFraming canWrite={canWrite} focusSearch={focusTargetSearch} onStart={setStarted} />;
  geometryRef.current = active?.geometry;
  const ownEditor = editing && (() => {
          const own = ownRigs.find(entry => entry.rigId === editing.rig_id);
          const field = panelForRig(rigList, editing.rig_id);
          const size = editing.panel ?? field;
          const center = editing.center ?? state.center;
          const at = (field: string) => problemAt(`rig:${editing.rig_id}:${field}`);
          const said = problems.filter(problem => problem.field.startsWith(`rig:${editing.rig_id}:`));
          // Its locked panels hold its center and angle, as the shared ones do.
          const held = heldIn(editing.rig_id, editing.layout);
          // A locked planned panel off the center holds the panel size too.
          const sized = holdsSize(editing.rig_id, editing.layout);
          const follows = editing.center === null && editing.position_angle_degrees === null ? 'center and camera angle'
            : editing.center === null ? 'center' : editing.position_angle_degrees === null ? 'camera angle' : null;
          return <div className="framing-own" data-testid="framing-own-rig">
            <div className="framing-grid">
              <label>RA<span className="framing-input"><NumberInput aria-label={`${rigName(editing.rig_id)} right ascension degrees`} disabled={held} step="any" min={0} max={359.99999} value={Number(center.ra_degrees.toFixed(5))} onChange={event => editOwn({ center: { ra_degrees: normaliseAngle(number(event.target.value, center.ra_degrees)), dec_degrees: center.dec_degrees } })} /><small>°</small></span></label>
              <label>Dec<span className="framing-input"><NumberInput aria-label={`${rigName(editing.rig_id)} declination degrees`} disabled={held} step="any" min={-90} max={90} value={Number(center.dec_degrees.toFixed(5))} onChange={event => editOwn({ center: { ra_degrees: center.ra_degrees, dec_degrees: Math.max(-90, Math.min(90, number(event.target.value, center.dec_degrees))) } })} /><small>°</small></span></label>
            </div>
            <p className="director-muted"><label className="framing-check"><input type="checkbox" aria-label={`${rigName(editing.rig_id)} follows the shared center`} checked={editing.center === null} disabled={held && editing.center !== null} onChange={event => editOwn({ center: event.target.checked ? null : state.center })} />Shared center</label>
              {editing.center && <> <button type="button" className="link-button" disabled={held} onClick={() => editOwn({ center: state.viewCenter })}>Move to view center</button></>}
              </p>
            <label>Camera angle<span className="framing-input">
              <NumberInput aria-label={`${rigName(editing.rig_id)} camera angle degrees`} disabled={held} step="any" min={0} max={359.99} value={Number((editing.position_angle_degrees ?? state.positionAngle).toFixed(2))} onChange={event => editOwn({ position_angle_degrees: normaliseAngle(number(event.target.value, 0)) })} /><small>° E of N</small>
              <label className="framing-check"><input type="checkbox" aria-label={`${rigName(editing.rig_id)} follows the shared angle`} checked={editing.position_angle_degrees === null} disabled={held && editing.position_angle_degrees !== null} onChange={event => editOwn({ position_angle_degrees: event.target.checked ? null : state.positionAngle })} />Shared angle</label>
            </span></label>
            <div className="framing-grid">
              <label>Panel width<span className="framing-input"><NumberInput aria-label={`${rigName(editing.rig_id)} panel width degrees`} disabled={sized} aria-invalid={at('panel') || undefined} step="any" min={0.01} max={30} value={size ? round(size.width_degrees, 3) : ''} onChange={event => editOwn({ panel: { width_degrees: number(event.target.value, size?.width_degrees ?? 1), height_degrees: size?.height_degrees ?? 1 } })} /><small>°</small></span></label>
              <label>Panel height<span className="framing-input"><NumberInput aria-label={`${rigName(editing.rig_id)} panel height degrees`} disabled={sized} aria-invalid={at('panel') || undefined} step="any" min={0.01} max={30} value={size ? round(size.height_degrees, 3) : ''} onChange={event => editOwn({ panel: { width_degrees: size?.width_degrees ?? 1, height_degrees: number(event.target.value, size?.height_degrees ?? 1) } })} /><small>°</small></span></label>
            </div>
            <p className="director-muted">{editing.panel ? <>Typed size {field && <button type="button" className="link-button" disabled={sized} onClick={() => editOwn({ panel: null })}>Use rig field</button>}</> : field ? `Rig field ${formatDegrees(field.width_degrees)} × ${formatDegrees(field.height_degrees)}` : 'No optics: type a size'}</p>
            {held && <p className="director-muted framing-mosaic-note">Locked panels prevent changes to this rig's center and camera angle{follows ? `, and to the shared ${follows}` : ''}.{sized ? ' A locked panel away from the center also prevents changes to panel size.' : ''}</p>}
            <p className="director-muted" data-testid="framing-own-extent">{own ? `${own.geometry.panels.length} panel${own.geometry.panels.length === 1 ? '' : 's'} · ${formatDegrees(own.geometry.extent.width_degrees)} × ${formatDegrees(own.geometry.extent.height_degrees)}` : 'Type a size'}</p>
            {said.map(problem => <p key={problem.field} className="framing-problem">{problem.message}</p>)}
          </div>;
  })();
  /** One rig: its outline colour, its field, and what it shoots. */
  const rigCard = (entry: DirectorRigProfileSummary) => {
    const id = entry.rig.id;
    const own = state.rigFramings.find(framing => framing.rig_id === id);
    const ownIndex = ownRigs.findIndex(framed => framed.rigId === id);
    const sizes = state.panelRigId === id;
    const shownByLock = lockedShown.some(outline => outline.rigId === id);
    const shown = shownByLock ? !hiddenOutlines.includes(id) : state.shownRigIds.includes(id);
    const field = entry.field_of_view;
    const grid = (layout: DirectorRigFraming['layout']) => { const g = asGrid(layout); return g ? (g.rows * g.columns > 1 ? `${g.rows} × ${g.columns}, ${g.overlap_percent}%` : '1 panel') : `${layout.panels.length} panels`; };
    const shooting = shootingRigIds?.includes(id) ?? false;
    const off = !!onToggleRig && !shooting;
    const role = own
      ? `Separate framing · ${grid(own.layout)} · ${round(own.position_angle_degrees ?? state.positionAngle, 1)}°${own.center ? ' · moved center' : ''}`
      : sizes ? `Frames the plan · ${grid(state.layout)}`
      : field ? `Shared framing · ${grid(state.layout)}${state.layout.panels.length > 1 && state.panel && !sameSize(field, state.panel) ? ' · field differs' : ''}` : 'No optics';
    const swatch = own ? `is-own-${ownIndex % 4}` : sizes ? 'is-shared' : shown ? 'is-compared' : 'is-none';
    const blocked = !shooting && !!joinBlocked;
    // A rig that is off shoots nothing; it may still hold the panel size
    // until a rig that is on can take it.
    const shownRole = off && !own ? (sizes ? 'Not in this plan · sets the panel size' : 'Not in this plan') : off ? `Not in this plan · ${role}` : role;
    // Only a rig that is on frames the plan, on a page that keeps one.
    const canFrame = !own && !!field && !off && !sizeLocked;
    // Its field would move a shared mosaic: the card asks what to do.
    const asking = canWrite && canFrame && askRig === id && movesMosaic(id);
    return <li key={id} className={`framing-rig-card${editingRig === id ? ' is-editing' : ''}${sizes && !own && !off ? ' is-framing' : ''}`} role="group" aria-label={entry.catalog_name}
      tabIndex={-1} ref={element => { if (element) cardRefs.current.set(id, element); else cardRefs.current.delete(id); }}>
      <div className="framing-rig-head">
        {onToggleRig && <button type="button" role="switch" className="framing-rig-switch" aria-checked={shooting}
          aria-label={`${entry.catalog_name} on`} title={blocked ? joinBlocked : shooting ? 'Shoots this plan' : 'Off: not in this plan'}
          disabled={!canWrite || blocked} onClick={() => {
            const joined = onToggleRig(id, !shooting) !== false;
            // A rig turned on frames the plan at once, as though its heading
            // were clicked too; one that could not join frames nothing.
            if (!shooting && joined && field && !own) chooseRig(id);
          }}><span aria-hidden="true" /></button>}
        {(() => {
          // Swatch, name and field are one click target that frames the
          // plan with this rig; the framing rig's card is highlighted.
          const inner = <>
            <span className={`framing-rig-swatch ${swatch}`} aria-hidden="true" />
            <strong>{entry.catalog_name}</strong>
            {field && <small>{formatDegrees(field.width_degrees)} × {formatDegrees(field.height_degrees)}, {field.pixel_scale_arcsec.toFixed(2)}″/px</small>}
          </>;
          return canFrame
            ? <button type="button" className="framing-rig-pick" aria-pressed={sizes}
                aria-label={sizes ? `${entry.catalog_name} frames the plan` : `Frame with ${entry.catalog_name}`}
                title={sizes ? 'Frames the plan' : 'Frame with this rig'} disabled={!canWrite || sizes} onClick={() => chooseRig(id)}>{inner}</button>
            : <span className="framing-rig-pick is-static">{inner}</span>;
        })()}
      </div>
      <p className="framing-rig-role">{shownRole}</p>
      {asking && <div className="framing-rig-ask" role="group" aria-labelledby={`framing-rig-ask-${id}`} tabIndex={-1} ref={askRef} data-testid="framing-rig-ask">
        <span id={`framing-rig-ask-${id}`}>Its field moves all {state.layout.panels.length} panels.</span>{' '}
        <button type="button" className="link-button" onClick={() => answer(id, () => frameRig(id))}>Frame separately</button>{' '}
        <button type="button" className="link-button" onClick={() => answer(id, () => chooseRig(id, false))}>Use its field</button>{' '}
        <button type="button" className="link-button" onClick={() => answer(id, () => {})}>Cancel</button>
      </div>}
      {canWrite && <div className="framing-rig-actions">
        {!own && field && <label className="framing-check" title={shownByLock ? 'Drawn because a locked panel hides this field' : 'Draw its field on the sky'}><input type="checkbox" aria-label={`${entry.catalog_name} outline`} checked={shown}
          onChange={event => shownByLock
            ? setHiddenOutlines(list => event.target.checked ? list.filter(other => other !== id) : [...list, id])
            : update(current => ({ shownRigIds: event.target.checked ? [...current.shownRigIds, id] : current.shownRigIds.filter(other => other !== id) }))} />Outline</label>}
        {!own && !asking && <button type="button" className="link-button" onClick={() => frameRig(id)}>Frame separately</button>}
        {own && <button type="button" className="link-button" aria-expanded={editingRig === id} onClick={() => setEditingRig(editingRig === id ? null : id)}>{editingRig === id ? 'Done' : 'Edit'}</button>}
        {own && <button type="button" className="link-button" onClick={() => { update(current => ({ rigFramings: current.rigFramings.filter(framing => framing.rig_id !== id) })); if (editingRig === id) setEditingRig(null); }}>Use shared</button>}
      </div>}
      {editingRig === id && ownEditor}
    </li>;
  };
  const view = stageView ?? viewAt(state.center, state.viewCenter);
  const onStage = (position: { ra_degrees: number; dec_degrees: number }) => { const offset = projectOn(view, position); return offset ? toStage(offset, state.viewFov, stageSize) : null; };
  const handle = sharedInUse && !angleHeld && geometry && geometry.panels.length > 0 ? onStage(rotationHandleSky(state, geometry.extent)) : null;
  // The chosen panel's overlaps with its neighbours, read from their real
  // outlines, and where to add beside it or turn it.
  const chosenPanel = selectedPanel && activeShown && active ? findPanel(active.layout, selectedPanel) : undefined;
  const strips = chosenPanel && active ? sharedStrips(activeShapes, chosenPanel.id, active.layout.min_overlap_percent).flatMap(strip => {
    const corners = strip.polygon.map(point => degreesOnStage(point, view));
    const middle = degreesOnStage([strip.polygon.reduce((sum, p) => sum + p[0], 0) / strip.polygon.length, strip.polygon.reduce((sum, p) => sum + p[1], 0) / strip.polygon.length], view);
    return corners.every(Boolean) && middle ? [{ strip, points: (corners as Array<[number, number]>).map(point => point.map(v => v.toFixed(1)).join(',')).join(' '), middle }] : [];
  }) : [];
  const handles = canWrite ? addHandles(view) : [];
  // Handles drawn r = 11 stage units, scaled up so they are at least a
  // fingertip wide on a small stage or a touch screen.
  const unitsPerPx = stageCssWidth > 0 ? stageSize.width / stageCssWidth : 1;
  const handleScale = Math.max(1, ((coarse ? HANDLE_DRAWN_CSS_PX.coarse : HANDLE_DRAWN_CSS_PX.fine) / 2) * unitsPerPx / 11);
  const turning = canWrite ? turnHandle(view) : null;
  const centerOnStage = geometry ? onStage(state.center) : null;
  const panelPolygons = activeShown ? (active?.geometry?.panels ?? []).map(panel => ({ panel, corners: stageCorners(panel.corners, view) })) : [];
  // A rig framed on its own keeps its colour while its panels are edited.
  const activeIndex = activeRig ? ownRigs.findIndex(entry => entry.rigId === activeRig) % 4 : null;
  // Locked panels draw over the rest, so their outline and lock stay in sight, and the chosen one over all.
  const drawRank = (id: string) => (id === selectedPanel ? 2 : panelLocked(id) ? 1 : 0);
  const drawOrder = [...panelPolygons].sort((a, b) => drawRank(a.panel.id) - drawRank(b.panel.id));
  const chips = chipSurveys(surveys.data ?? []);
  // The layer's short chip name, so a note on the sky stays a few words.
  const layerLabel = chips.find(chip => chip.survey.id === state.surveyId)?.label ?? survey?.name;
  return <section className="framing" aria-label="Framing">
    {draft.isError && <p className="director-error framing-banner" role="alert">The framing could not be reloaded: {message(draft.error)} <button type="button" onClick={() => void draft.refetch()}>Retry</button></p>}
    <div className="framing-stage-wrap">
      {/* The sky and the line under it share the room the page gives them. */}
      <div className="framing-sky-box">
      <div ref={stageRef} className={`framing-stage${cutout.stale ? ' is-stale' : ''}`} role="application" aria-label="Sky view" aria-roledescription="sky view"
        aria-description={selectedPanel ? `Panel ${selectedPanel} chosen: arrow keys nudge it, [ and ] turn it, Delete removes it, L locks it, Escape clears the selection.` : 'Click a panel to choose it.'}
        tabIndex={0} data-testid="framing-stage" data-drag={dragMode}
        onPointerDown={onPointerDown} onPointerMove={onPointerMove} onPointerUp={onPointerUp} onPointerCancel={onPointerCancel} onLostPointerCapture={onPointerCancel} onKeyDown={onStageKey}>
        {!pictureUp && <div className="framing-stage-empty" />}
        {webgl && view && <SkyCanvas className={`framing-sky${cutout.image ? '' : ' is-empty'}`} tiles={skyTiles} view={view} viewFov={state.viewFov} stage={stageSize} onUnsupported={() => setWebgl(false)} onLost={setSkyLost} />}
        <svg viewBox={`0 0 ${stageSize.width} ${stageSize.height}`} aria-hidden="true">
          {!webgl && cutout.image && skyMatrix && <image className="framing-sky" data-testid="framing-sky" href={cutout.image.url} x={0} y={0} width={cutout.image.request.width} height={cutout.image.request.height} preserveAspectRatio="none" transform={skyMatrix} />}
          {backdrop && !pictureUp && backdrop.milkyWay.length > 0 && <g className="framing-milky-way">{backdrop.milkyWay.map((d, i) => <path key={i} d={d} />)}</g>}
          {skyInView.layer && <SkyInViewLayer layer={skyInView.layer} view={view} viewFov={state.viewFov} stage={stageSize} />}
          {graticule && <g className="framing-graticule" data-testid="framing-graticule">
            {graticule.paths.map((line, i) => <path key={i} d={line.d} />)}
            {graticule.labels.map((label, i) => <text key={i} x={label.x} y={label.y}>{label.text}</text>)}
          </g>}
          {backdrop && backdrop.figures.length > 0 && <g className="framing-figures">{backdrop.figures.map((d, i) => <path key={i} d={d} />)}</g>}
          {backdrop && !pictureUp && backdrop.stars.length > 0 && <g className="framing-stars" data-testid="framing-stars">{backdrop.stars.map((star, i) => <circle key={i} cx={star.x} cy={star.y} r={star.r} />)}</g>}
          {backdrop && backdrop.names.length > 0 && <g className="framing-names" data-testid="framing-names">{backdrop.names.map(name => <text key={name.text} x={name.x} y={name.y}>{name.text}</text>)}</g>}
          {marks.data && marksWanted && <SkyMarks marks={marks.data} view={view} viewFov={state.viewFov} stage={stageSize} objects={showObjects} bodies={showBodies} solar={showSolar} />}
          {placedStacks.map(({ id, preview, matrix }) => <image key={id} className="framing-stack" data-testid="framing-stack" href={preview.url} x={0} y={0} width={preview.width} height={preview.height} preserveAspectRatio="none" transform={matrix} />)}
          {[...(geometry?.overlays.filter(overlay => !lockedShown.some(outline => outline.rigId === overlay.id)).map(overlay => ({ id: overlay.id, sky: overlay.corners })) ?? []),
            ...lockedShown.filter(outline => !hiddenOutlines.includes(outline.rigId)).map(outline => ({ id: outline.rigId, sky: outline.corners }))].map(({ id, sky }) => { const corners = stageCorners(sky, view); return corners && <g key={id} className="framing-overlay-group">
            <polygon className="framing-overlay" points={polygonPoints(corners, state.viewFov, stageSize)} />
            <text className="framing-overlay-label" x={toStage(corners[0], state.viewFov, stageSize)[0] + 6} y={toStage(corners[0], state.viewFov, stageSize)[1] + 14}>{rigName(id)}</text>
          </g>; })}
          {/* While a rig's own panels are edited, the shared framing stays in sight, drawn plain. */}
          {activeRig && sharedInUse && geometry && <g className="framing-shared-panels" data-testid="framing-shared-panels">
            {geometry.panels.map(panel => { const corners = stageCorners(panel.corners, view); return corners && <polygon key={panel.id} className="framing-panel-outline" points={polygonPoints(corners, state.viewFov, stageSize)} />; })}
          </g>}
          {ownRigs.map(({ rigId, geometry: own }, index) => rigId === activeRig ? null : <g key={rigId} className={`framing-rig-panels framing-rig-${index % 4}${rigId === editingRig ? ' is-editing' : ''}${rigLive(rigId) ? '' : ' is-off'}`} data-testid="framing-rig-panels" data-rig={rigId}>
            {own.panels.map(panel => { const corners = stageCorners(panel.corners, view); return corners && <g key={panel.id}>
              <polygon points={polygonPoints(corners, state.viewFov, stageSize)} />
              <text x={toStage(corners[0], state.viewFov, stageSize)[0] + 8} y={toStage(corners[0], state.viewFov, stageSize)[1] + 20}>{rigName(rigId)}{own.panels.length > 1 ? ` ${panel.name ?? panel.id}` : ''}</text>
            </g>; })}
          </g>)}
          <g className="framing-panels" data-testid="framing-panels" data-framing={activeRig ? 'rig' : 'shared'} data-rig-index={activeIndex ?? undefined}>
          {drawOrder.map(({ panel, corners }) => {
            if (!corners) return null;
            const held = panelLocked(panel.id);
            // A mosaic's names sit inside the panels, a third of the way up
            // from the middle, clear of the edges where neighbours overlap;
            // a lone panel needs none. A locked panel's lock goes before it.
            const shape = activeShapes.find(entry => entry.id === panel.id);
            const lift = 0.15 * (active?.panel?.height_degrees ?? 0);
            const [lx, ly] = (shape && degreesOnStage([shapeCenter(shape)[0], shapeCenter(shape)[1] + lift], view)) ?? toStage(corners[0], state.viewFov, stageSize);
            const label = panelPolygons.length > 1;
            // A name wider than its panel is cut short, so it stays clear
            // of the neighbours; hovering shows all of it.
            const across = corners.map(corner => toStage(corner, state.viewFov, stageSize)[0]);
            const called = panel.name ?? panel.id;
            const shown = fitPanelLabel(called, Math.max(...across) - Math.min(...across));
            const half = label ? (shown.length * 7.5) / 2 + 10 : 0;
            return <g key={panel.id} className="framing-panel" data-testid="framing-panel" data-panel-id={panel.id}
              data-panel-state={held ? 'locked' : flagged.has(panel.id) ? 'invalid' : undefined} data-selected={panel.id === selectedPanel ? 'true' : undefined}
              data-shot={panel.measured ? panel.measured.source : undefined}>
              <polygon points={polygonPoints(corners, state.viewFov, stageSize)} />
              {held && <g className="framing-panel-lock" transform={`translate(${(lx - half).toFixed(1)} ${(ly - (label ? 9 : 4)).toFixed(1)})`}><rect x={-6} y={-1} width={12} height={10} rx={2} /><path d="M-3.5 -1 v-3 a3.5 3.5 0 0 1 7 0 v3" /></g>}
              {label && <text x={lx} y={ly} textAnchor="middle">{shown}{shown !== called && <title>{called}</title>}</text>}
            </g>;
          })}
          </g>
          {strips.map(({ strip, points, middle }) => <g key={strip.other} className="framing-overlap" data-testid="framing-overlap" data-short={strip.belowMinimum ? 'true' : undefined}>
            <polygon points={points} />
            <text x={middle[0]} y={middle[1] + 5} textAnchor="middle">{strip.percent}%</text>
          </g>)}
          {handles.map(({ step, at }) => <g key={step.join(',')} className="framing-add-handle" data-testid="framing-add-handle" transform={`translate(${at[0].toFixed(1)} ${at[1].toFixed(1)}) scale(${handleScale.toFixed(2)})`}>
            <circle r={11} /><path d="M-5 0 H5 M0 -5 V5" />
          </g>)}
          {turning && <g className="framing-turn-handle" data-testid="framing-turn-handle"><line x1={turning.middle[0]} y1={turning.middle[1]} x2={turning.at[0]} y2={turning.at[1]} /><circle cx={turning.at[0]} cy={turning.at[1]} r={9 * handleScale} /></g>}
          {centerOnStage && <g className="framing-target"><line x1={centerOnStage[0] - 14} y1={centerOnStage[1]} x2={centerOnStage[0] + 14} y2={centerOnStage[1]} /><line x1={centerOnStage[0]} y1={centerOnStage[1] - 14} x2={centerOnStage[0]} y2={centerOnStage[1] + 14} /></g>}
          {handle && centerOnStage && <g className="framing-rotate" data-testid="framing-rotate-handle"><line x1={centerOnStage[0]} y1={centerOnStage[1]} x2={handle[0]} y2={handle[1]} /><circle cx={handle[0]} cy={handle[1]} r={9 * handleScale} /></g>}
          {(() => { const { north, east } = compassDirections(skyRotation); return <g className="framing-compass" data-testid="framing-compass" data-rotation={skyRotation.toFixed(1)} transform={`translate(${stageSize.width - 44} 44)`}>
            <line x1={0} y1={0} x2={north[0] * 28} y2={north[1] * 28} /><text x={north[0] * 36} y={north[1] * 36 + 5} textAnchor="middle">N</text>
            <line x1={0} y1={0} x2={east[0] * 28} y2={east[1] * 28} /><text x={east[0] * 36} y={east[1] * 36 + 5} textAnchor="middle">E</text>
          </g>; })()}
        </svg>
        {/* The tools and the notes under them share one column, so a note
            always sits below the tools however many rows they wrap to. */}
        <div className="framing-stage-top">
        <div className="framing-stage-tools" onPointerDown={event => event.stopPropagation()}>
          <div className="framing-seg" role="group" aria-label="A drag moves">
            <button type="button" aria-pressed={dragMode === 'rectangle'} aria-label="Drag moves the rectangle" title="Drag the rectangle over a still sky" onClick={() => chooseDragMode('rectangle')}><SquareDashedMousePointer size={15} /><span>Rectangle</span></button>
            <button type="button" aria-pressed={dragMode === 'panel'} aria-label="Drag moves one panel" title="Drag one unlocked panel. Hold Alt to keep a drop that Snap would undo." onClick={() => chooseDragMode('panel')}><Move size={15} /><span>Panel</span></button>
            <button type="button" aria-pressed={dragMode === 'sky'} aria-label="Drag moves the sky" title="Drag the sky and target under a fixed rectangle. Shift-drag to look around." onClick={() => chooseDragMode('sky')}><Globe size={15} /><span>Sky</span></button>
          </div>
          <div className="framing-seg" role="group" aria-label="Panel placement"><button type="button" aria-pressed={snap} aria-label="Snap panels" title="Snap panels to their neighbours, and undo a drop that leaves a gap or too little overlap" onClick={() => chooseSnap(!snap)}><Magnet size={15} /><span>Snap</span></button></div>
          <div className="framing-seg framing-seg-icons" role="group" aria-label="Sky layers">
            <button type="button" aria-pressed={rotateSky} aria-label="Turn the sky with the camera" title="Turn the sky with the camera, so the rectangle stands upright" onClick={() => chooseRotateSky(!rotateSky)}><RotateCw size={15} /></button>
            <button type="button" aria-pressed={showGrid} aria-label="Equatorial grid" title="Equatorial grid" onClick={() => setShowGrid(!showGrid)}><Grid3x3 size={15} /></button>
            <button type="button" aria-pressed={showChart} aria-label="Constellations" title="Constellation figures and names when zoomed out" onClick={() => setShowChart(!showChart)}><Sparkles size={15} /></button>
            <button type="button" aria-pressed={showObjects} aria-label="Deep-sky marks" title="Deep-sky marks from the object catalog" onClick={() => chooseMarks('objects', !showObjects)}><Telescope size={15} /></button>
            <button type="button" aria-pressed={showBodies} aria-label="Comets and asteroids" title="Comets and asteroids where they are now" onClick={() => chooseMarks('bodies', !showBodies)}><Orbit size={15} /></button>
            <button type="button" aria-pressed={showSolar} aria-label="Sun, Moon and planets" title="Sun, Moon and planets where they are now" onClick={() => chooseMarks('solar', !showSolar)}><Sun size={15} /></button>
            <button type="button" aria-pressed={showSkyInView} aria-label="Sky in view" title="Sky in view: cover the sky the rig cannot shoot" onClick={() => chooseShowSkyInView(!showSkyInView)}><Eye size={15} /></button>
            {hasStacks && <button type="button" aria-pressed={showStacks} aria-label="Finished stacks" title="Finished stacks, placed by their plate solves" onClick={() => chooseShowStacks(!showStacks)}><Images size={15} /></button>}
          </div>
        </div>
        <div className="framing-stage-status">
          {cutout.status === 'loading' && <span role="status">Loading {layerLabel ?? 'survey'}...</span>}
          {cutout.status === 'failed' && <span role="alert">{cutout.error}</span>}
          {/* Notes stay a few words, so they keep clear of the sky; the reason is in the title. */}
          {marks.data && showObjects && !marks.data.objects.available && <span role="note" title={`Deep-sky marks need the Seiza object catalog on this server${marks.data.objects.note ? ` (${marks.data.objects.note})` : ''}.`}>No deep-sky catalog</span>}
          {marks.data && showBodies && !marks.data.minor_bodies.available && <span role="note" title={`Comets and asteroids need the Seiza minor-body catalog on this server${marks.data.minor_bodies.note ? ` (${marks.data.minor_bodies.note})` : ''}.`}>No comet catalog</span>}
          {marks.isError && marksWanted && <span role="alert">Marks could not be loaded: {message(marks.error)}</span>}
          {skyInView.notes.map(note => <span key={note.text} role="note" title={note.title} data-testid="sky-in-view-note">{note.text}</span>)}
        </div>
        </div>
        <div className="framing-stage-zoom" onPointerDown={event => event.stopPropagation()}>
          <button type="button" aria-label="Zoom in" title="Zoom in" onClick={() => zoomBy(1 / 1.5)}>+</button>
          <button type="button" aria-label="Zoom out" title="Zoom out" onClick={() => zoomBy(1.5)}>−</button>
          {geometry && <button type="button" aria-label="Fit the footprint" title="Fit the footprint" onClick={() => fitView(false)}>⌖</button>}
        </div>
        <div className="framing-stage-scale">{formatDegrees(trueWidth(state.viewFov))} across · {skyRotation === 0 ? 'N up, E left' : `sky turned ${skyRotation.toFixed(1)}°`}</div>
        {/* On a narrow stage the chips wait behind one, so they do not
            climb over the sky and the scale. */}
        <div className={`framing-stage-surveys${narrow ? ' is-narrow' : ''}`} onPointerDown={event => event.stopPropagation()}>
          {narrow && <button type="button" className="framing-layers-chip" aria-expanded={layersOpen} aria-label="Survey layers" title="Survey layers" onClick={() => setLayersOpen(!layersOpen)}>
            <Layers size={14} aria-hidden="true" /><span>{layerLabel ?? 'Layers'}</span></button>}
          {(!narrow || layersOpen) && <div className="framing-stage-chips" role="group" aria-label="Survey layers">
            {chips.map(({ survey: entry, label }) => <button key={entry.id} type="button" aria-pressed={entry.id === state.surveyId} title={`${entry.name}: ${entry.bandpass}`} onClick={() => { setLayersOpen(false); chooseSurvey(entry.id); }}>{label}</button>)}
          </div>}
        </div>
      </div>
      <p className="framing-readout" data-testid="framing-readout">
        <span className="director-muted" data-testid="framing-view-center">view {formatRaHours(state.viewCenter.ra_degrees)}, {formatDec(state.viewCenter.dec_degrees)}</span>
      </p>
      </div>
      {mosaic.data && mosaic.data.panels.length > 0 && <div className="framing-stacks" data-testid="framing-stacks">
        {hasStacks && <div className="framing-stacks-pick">
          <label className="framing-check"><input type="checkbox" checked={showStacks} onChange={event => chooseShowStacks(event.target.checked)} />Stacks</label>
          <select aria-label="Stack shown" value={stackChoice} disabled={!showStacks} onChange={event => chooseStack(event.target.value)}>
            <option value="">Best per panel</option>
            {stackChoices.map(stack => <option key={stack.key} value={stack.key}>{stackName(stack)}</option>)}
            {fusedChoices.map(({ key, stack }) => <option key={key} value={key}>Fused {fusedName(stack)}</option>)}
          </select>
        </div>}
        {mosaic.data.framing_stale && <p className="director-muted">The framing changed since the last activation, so stacks may not line up with the panels.</p>}
        {mosaic.data.warnings.map(warning => <p key={warning} className="director-muted">{warning}</p>)}
        <ul>{fusedShown.map(({ id, fused, stack }) => <li key={id}><Link to={fusedProjectHref(fused.fused_project)}>{fused.name}</Link>: fused {fusedName(stack)} {placedText(stack)}.</li>)}
          {mosaic.data.panels.map(panel => <li key={`${panel.rig.id}-${panel.panel_id}`}>{describeStack(panel, stackChoice, stackChoiceName ? stackName(stackChoiceName) : '', fusedShown.length > 0, mosaic.data!.activation_revision !== null, labelOf(state.rigFramings.find(own => own.rig_id === panel.rig.id)?.layout ?? state.layout, panel.panel_id))}</li>)}</ul>
      </div>}
      <p className="director-muted framing-attribution">{survey ? `${survey.name}: ${survey.bandpass}. ${survey.attribution}.` : 'Choose a survey.'}</p>
      <OfflineMapOffer surveys={surveys.data} canWrite={canWrite} />
      <VisibilityPanel projectId={projectId} center={state.center} rigCenters={liveRigCenters} framing={visibilityFraming ?? undefined} compact onRig={setVisibility} />
    </div>
    <form className="framing-controls" onSubmit={event => { event.preventDefault(); if (canWrite && !save.isPending && !stale && !refusal) { setNotice(''); setProblem(''); save.mutate(state); } }}>
      <fieldset>
        <legend>Target</legend>
        {layoutLocked && <p className="director-muted framing-mosaic-note" data-testid="framing-held">{heldNote}</p>}
        <TargetSearch label="Find a target" ariaLabel="Find a target" placeholder="M 31, NGC 7000, Heart Nebula" buttonLabel="Find" disabled={!canWrite || centerHeld}
          hint="Online lookups go to CDS Sesame." onPick={pickTarget} />
        <CometFraming state={state} update={update} disabled={!canWrite || layoutLocked}
          fixedCamera={!!panelRig?.profile?.optics && panelRig.profile.optics.value.rotation.mode !== 'rotator'} />
        <label>Target name<input aria-label="Target name" value={state.targetName} maxLength={256} onChange={event => update({ targetName: event.target.value })} /></label>
        <div className="framing-grid">
          <label>RA<span className="framing-input"><NumberInput aria-label="Right ascension degrees" disabled={centerHeld} aria-invalid={problemAt('center') || undefined} step="any" min={0} max={359.99999} value={round(state.center.ra_degrees, 5)} onChange={event => update(current => ({ center: { ...current.center, ra_degrees: normaliseAngle(number(event.target.value, current.center.ra_degrees)) } }))} /><small>°</small></span><small>{formatRaHours(state.center.ra_degrees)}</small></label>
          <label>Dec<span className="framing-input"><NumberInput aria-label="Declination degrees" disabled={centerHeld} aria-invalid={problemAt('center') || undefined} step="any" min={-90} max={90} value={round(state.center.dec_degrees, 5)} onChange={event => update(current => ({ center: { ...current.center, dec_degrees: Math.max(-90, Math.min(90, number(event.target.value, current.center.dec_degrees))) } }))} /><small>°</small></span><small>{formatDec(state.center.dec_degrees)}</small></label>
          <label className="framing-span">Camera angle<span className="framing-input"><NumberInput aria-label="Position angle degrees" disabled={angleHeld} step="any" min={0} max={359.99} value={round(state.positionAngle, 2)} onChange={event => update({ positionAngle: normaliseAngle(number(event.target.value, state.positionAngle)) })} /><small>° E of N</small></span>
            <span className="framing-turns"><button type="button" aria-label="Turn 90 degrees counter-clockwise" disabled={angleHeld} onClick={() => turn(-90)}>−90°</button><button type="button" aria-label="Turn 90 degrees clockwise" disabled={angleHeld} onClick={() => turn(90)}>+90°</button>
              {panelRig?.profile?.optics && panelRig.profile.optics.value.rotation.mode !== 'rotator' && <button type="button" disabled={angleHeld} onClick={() => update({ positionAngle: normaliseAngle((panelRig.profile!.optics!.value.rotation as { angle_degrees: number }).angle_degrees) })}>Rig's camera angle</button>}</span></label>
        </div>
        <div className="director-actions framing-target-actions">
          <button type="button" onClick={() => update(current => ({ viewCenter: current.center }))}><Crosshair size={16} />Center view on target</button>
          <button type="button" disabled={!canWrite || centerHeld} onClick={() => update(current => ({ center: current.viewCenter }))}><LocateFixed size={16} />Set target to view center</button>
          {seed && <button type="button" disabled={!canWrite || layoutLocked} onClick={() => update({ targetName: seed.name, center: seed.center, positionAngle: seed.position_angle_degrees, viewCenter: seed.center })}><Undo2 size={16} />Use catalog target</button>}
          {savedState && <button type="button" disabled={!differsFromSaved} title="Discard changes since the last save" onClick={() => { setState(savedState); setUndo(null); forgetHistory(); setNotice(`Restored framing revision ${draft.data?.draft?.revision ?? 0}.`); }}><Undo2 size={16} />Restore saved framing</button>}
        </div>
      </fieldset>
      <SkyInViewPanel model={skyInView} onShow={chooseShowSkyInView} />
      <fieldset className="framing-rigs">
        <legend>Rigs</legend>
        {rigs.isError && <p className="director-error" role="alert">Rigs could not be loaded: {message(rigs.error)} <button type="button" onClick={() => void rigs.refetch()}>Retry</button></p>}
        {!rigs.isError && rigList.length === 0 && <p className="director-muted">{rigs.isPending ? 'Loading rigs...' : 'No rigs yet'}</p>}
        {onAddObjective && rigList.length > 0 && <NeedsObjectiveNote onAdd={onAddObjective} />}
        {onToggleRig ? <>
          {/* On a page that keeps the plan: rigs that shoot it, then the rest. */}
          <h4 className="framing-rig-group">On</h4>
          {onRigs.length > 0 ? <ul className="framing-rig-list">{onRigs.map(rigCard)}</ul> : <p className="director-muted">No rigs on</p>}
          {offRigs.length > 0 && <><h4 className="framing-rig-group">Off</h4><ul className="framing-rig-list">{offRigs.map(rigCard)}</ul></>}
        </> : <>
          {planRigs.length > 0 && <ul className="framing-rig-list">{planRigs.map(rigCard)}</ul>}
          {otherRigs.length > 0 && <details className="framing-other-rigs" open>
            <summary>Other rigs ({otherRigs.length})</summary>
            <ul className="framing-rig-list">{otherRigs.map(rigCard)}</ul>
          </details>}
        </>}
        {/* A rig gone from the list has no card; its framing is listed so it can go. */}
        {rigs.isSuccess && orphans.length > 0 && <ul className="framing-orphans" aria-label="Framings of rigs not listed">
          {orphans.map(own => <li key={own.rig_id}>
            <span>Rig not listed · separate framing, {own.layout.panels.length} panel{own.layout.panels.length === 1 ? '' : 's'}</span>
            {canWrite && <button type="button" className="link-button" onClick={() => update(current => ({ rigFramings: current.rigFramings.filter(framing => framing.rig_id !== own.rig_id) }))}>Remove</button>}
          </li>)}
        </ul>}
      </fieldset>
      <fieldset>
        <legend>Shared framing <span className="framing-legend-swatch" title="Its outline on the sky" aria-hidden="true" /></legend>
        {/* The panel size comes from the rig picked by its swatch, or is typed. */}
        {/* The size shown is the one the rectangle uses, copied from the
            rig when it was picked; the rig's field may have moved since. */}
        <p className="framing-panel-source" data-testid="framing-panel-source">
          {(() => {
            if (!state.panelRigId) return <>Typed size{rigList.some(entry => entry.field_of_view) ? ' · or pick a rig by its swatch' : ''}</>;
            if (!panelRig) return rigs.isPending ? 'Loading the panel rig…' : 'The saved panel rig is no longer listed. Pick a rig or type a size.';
            const field = panelForRig(rigList, panelRig.rig.id);
            const off = !!onToggleRig && !(shootingRigIds ?? []).includes(panelRig.rig.id);
            const moved = !!field && !!state.panel && (Math.abs(field.width_degrees - state.panel.width_degrees) > 1e-9 || Math.abs(field.height_degrees - state.panel.height_degrees) > 1e-9);
            return <>Size from <strong>{panelRig.catalog_name}</strong>{off ? ' (off)' : ''}
              {state.panel && ` · ${formatDegrees(state.panel.width_degrees)} × ${formatDegrees(state.panel.height_degrees)}`}{field ? '' : ' · no optics now'}
              {canWrite && moved && !sizeLocked && <> <button type="button" className="link-button" title={`The rig's field is now ${formatDegrees(field!.width_degrees)} × ${formatDegrees(field!.height_degrees)}`} onClick={() => update({ panel: field })}>Use current field</button></>}
              {canWrite && <> <button type="button" className="link-button" onClick={() => update(current => ({ panelRigId: null, panel: current.panel }))}>Type a size</button></>}</>;
          })()}
        </p>
        {!panelRig && <div className="framing-grid">
          <label>Panel width<span className="framing-input"><NumberInput aria-label="Panel width degrees" disabled={sizeLocked} aria-invalid={problemAt('panel') || undefined} step="any" min={0.01} max={30} value={state.panel ? round(state.panel.width_degrees, 3) : ''} onChange={event => update(current => ({ panel: { width_degrees: number(event.target.value, current.panel?.width_degrees ?? 1), height_degrees: current.panel?.height_degrees ?? 1 } }))} /><small>°</small></span></label>
          <label>Panel height<span className="framing-input"><NumberInput aria-label="Panel height degrees" disabled={sizeLocked} aria-invalid={problemAt('panel') || undefined} step="any" min={0.01} max={30} value={state.panel ? round(state.panel.height_degrees, 3) : ''} onChange={event => update(current => ({ panel: { width_degrees: current.panel?.width_degrees ?? 1, height_degrees: number(event.target.value, current.panel?.height_degrees ?? 1) } }))} /><small>°</small></span></label>
        </div>}
        <p className="director-muted" data-testid="framing-extent">{geometry ? `${geometry.panels.length} panel${geometry.panels.length === 1 ? '' : 's'} · ${formatDegrees(geometry.extent.width_degrees)} × ${formatDegrees(geometry.extent.height_degrees)}` : 'Pick a rig or type a size'}</p>
        {problems.filter(problem => !problem.field.startsWith('rig:')).map(problem => <p key={problem.field} className="framing-problem" data-testid="framing-problem">{problem.message}</p>)}
      </fieldset>
      {active && <fieldset className="framing-mosaic-fieldset">
        <legend>Mosaic panels{activeRig ? ` · ${rigName(activeRig)}` : ''}</legend>
        {activeRig && <p className="director-muted framing-mosaic-note" data-testid="framing-panels-of">Click Done under Rigs to edit the shared framing.</p>}
        <MosaicPanels layout={active.layout} issues={layoutIssueList} across={across} selected={selectedPanel && findPanel(active.layout, selectedPanel) ? selectedPanel : null} onSelect={setSelectedPanel}
          frames={panelFrames} isLocked={panelLocked} canWrite={canWrite} invalid={problemAt(activeRig ? `rig:${activeRig}:mosaic` : 'mosaic')}
          namePrefix={activeRig ? rigName(activeRig) : undefined}
          onEdit={editLayout} onExtend={extend}
          onRing={() => { const result = ringAround(active.layout, addOverlap, activeBoxes, overlapOf); if (result.added.length) editLayout(result.layout, `Added ${result.added.length} panels around the mosaic.`); else setPanelNotice('Every place around the mosaic has a panel.'); }}
          onFill={() => { const result = fillHoles(active.layout); if (!result) setPanelNotice('No holes to fill: the panels are not on one grid. Add panels beside them instead.'); else if (result.added.length) editLayout(result.layout, `Filled ${result.added.length} hole${result.added.length === 1 ? '' : 's'}: ${result.added.join(', ')}.`); else setPanelNotice('The mosaic has no holes.'); }}
          scope={extendScope} onScope={setExtendScope} overlap={addOverlap} onOverlap={setExtendOverlap}
          undo={{ can: past.length > 0, run: () => stepHistory(true) }} redo={{ can: future.length > 0, run: () => stepHistory(false) }}
          notice={panelNotice.text} noticeKey={panelNotice.count} noticeAction={panelNotice.action}
          shot={id => active.geometry?.panels.find(panel => panel.id === id) ?? null}
          onTurn={(id, degrees) => turnChosen(id, degrees)}
          targetAngle={id => targetAngleByKey.get(`${activeKey ?? ''}|${id}`) ?? null}
          gridBlocked={heldIn(active.rig, active.layout) ? 'Unlock the locked panels to lay out a new grid.' : null} />
      </fieldset>}
      <fieldset>
        <legend>View</legend>
        <div className="framing-grid">
          <label>Survey
            <select aria-label="Survey" value={state.surveyId} onChange={event => chooseSurvey(event.target.value)}>
              {(surveys.data ?? []).map(entry => <option key={entry.id} value={entry.id}>{entry.name}{entry.kind === 'narrowband' ? ' (narrowband)' : ''}</option>)}
            </select>
          </label>
          <label>Width of view<span className="framing-input"><NumberInput aria-label="View width degrees" step="any" min={MIN_VIEW_FOV} max={MAX_VIEW_FOV} value={round(state.viewFov, 2)} onChange={event => update({ viewFov: clampFov(number(event.target.value, state.viewFov)) })} /><small>°</small>
            {geometry && <button type="button" onClick={() => fitView(false)}>Fit</button>}</span></label>
        </div>
        <div className="framing-catalogs" role="group" aria-label="Catalogs marked">
          <span className="framing-catalogs-title">Catalogs marked</span>
          {CATALOG_FAMILIES.map(family => { const shown = shownCatalogs.some(entry => entry.toLowerCase() === family.prefix.toLowerCase()); return <button key={family.prefix} type="button" aria-pressed={shown} title={family.title} onClick={() => toggleCatalog(family.prefix)}>{family.label}</button>; })}
        </div>
      </fieldset>
      {notice && <p role="status">{notice}{undo && <> <button type="button" className="link-button" onClick={undoPick}>Undo</button></>}</p>}
      {stale && <p className="director-error" role="alert">This framing was changed elsewhere. Reload it before editing.</p>}
      {(problem || (save.isError && !stale)) && <p className="director-error" role="alert">{problem || message(save.error)}</p>}
      <div className="director-actions">
        {canWrite && !managed && <button type="submit" disabled={save.isPending || stale || !!refusal} title={refusal ?? undefined}><Check size={16} />{save.isPending ? 'Saving...' : 'Save framing'}</button>}
        <button type="button" aria-label="Reload framing" title="Reload framing" onClick={() => { setNotice(''); setProblem(''); save.reset(); void draft.refetch(); void refreshMosaic(); }}><RefreshCw size={16} /></button>
        {!canWrite && <span className="director-muted">Read only</span>}
      </div>
    </form>
  </section>;
}

/** Catalog marks over the sky: deep-sky objects at their size and angle,
 *  comets with their tail, asteroids with their motion, and the Sun, Moon
 *  and planets. Positions are catalog places at the asked time, drawn
 *  through the same projection as everything else on the stage. */
function SkyMarks({ marks, view, viewFov, stage, objects, bodies, solar }: { marks: DirectorSkyMarks; view: StageView; viewFov: number; stage: Stage; objects: boolean; bodies: boolean; solar: boolean }) {
  const scale = pixelScale(viewFov, stage);
  const place = (position: DirectorSkyPosition): [number, number] | null => {
    const offset = projectOn(view, position);
    if (!offset) return null;
    const at = toStage(offset, viewFov, stage);
    return at[0] < -40 || at[0] > stage.width + 40 || at[1] < -40 || at[1] > stage.height + 40 ? null : at;
  };
  const labels = markLabelBudget(viewFov);
  return <g className="framing-marks" data-testid="framing-marks">
    {objects && marks.objects.items.map((object, index) => {
      const position = { ra_degrees: object.ra_degrees, dec_degrees: object.dec_degrees };
      const at = place(position);
      if (!at) return null;
      // The catalog's major axis lies along the position angle, east of
      // north, turned onto the stage at this place. Without an angle the
      // shape is not known, so it is drawn as a circle of the same area
      // rather than an ellipse lying along the screen.
      const known = object.position_angle_degrees !== null;
      const major = ((object.major_arcmin ?? 0) / 60 / 2) / scale;
      const minor = ((object.minor_arcmin ?? object.major_arcmin ?? 0) / 60 / 2) / scale;
      const rx = Math.max(4, known ? major : Math.sqrt(major * minor));
      const ry = Math.max(4, known ? minor : Math.sqrt(major * minor));
      const angle = known ? stageAngleAt(view, position, object.position_angle_degrees!, viewFov, stage) ?? 0 : 0;
      const label = object.common_name || object.name;
      // An object wider than the stage (Cygnus X is 18° across) would be
      // one arc through everything: it gets a dotted centre mark instead,
      // and a label that stays near the centre for anything big.
      const wider = 2 * Math.min(rx, ry) > stage.width * 1.25;
      return <g key={`${object.id || object.name}#${index}`} className={`framing-mark framing-mark-${object.kind}${wider ? ' is-wider-than-view' : ''}`} data-testid="framing-mark-object">
        {wider
          ? <ellipse cx={at[0]} cy={at[1]} rx={10} ry={10} />
          : <ellipse cx={0} cy={0} rx={rx} ry={ry} transform={`translate(${at[0].toFixed(1)} ${at[1].toFixed(1)}) rotate(${angle.toFixed(1)})`} />}
        {index < labels && <text x={at[0] + Math.min(wider ? 10 : rx, 40) + 6} y={at[1] + 4}>{label}</text>}
      </g>;
    })}
    {bodies && marks.minor_bodies.items.map(body => {
      const at = place({ ra_degrees: body.ra_degrees, dec_degrees: body.dec_degrees });
      if (!at) return null;
      const angle = body.direction_pa_degrees !== null ? stageAngleAt(view, { ra_degrees: body.ra_degrees, dec_degrees: body.dec_degrees }, body.direction_pa_degrees, viewFov, stage) : null;
      const reach = body.kind === 'comet' ? 22 : 10;
      return <g key={`${body.kind}:${body.name}`} className={`framing-mark framing-mark-${body.kind}`} data-testid="framing-mark-body">
        <polygon points={`${at[0]},${at[1] - 6} ${at[0] + 6},${at[1]} ${at[0]},${at[1] + 6} ${at[0] - 6},${at[1]}`} />
        {angle !== null && <line x1={at[0]} y1={at[1]} x2={at[0] + reach * Math.cos((angle * Math.PI) / 180)} y2={at[1] + reach * Math.sin((angle * Math.PI) / 180)} />}
        <text x={at[0] + 9} y={at[1] + 4}>{body.name}{Number.isFinite(body.mag) ? ` ${body.mag.toFixed(1)}` : ''}</text>
      </g>;
    })}
    {solar && marks.solar_system.map(body => {
      const at = place({ ra_degrees: body.ra_degrees, dec_degrees: body.dec_degrees });
      if (!at) return null;
      // The Moon and Sun are half a degree across; the planets get a fixed mark.
      const r = body.kind === 'planet' ? 6 : Math.max(7, (0.26 / scale));
      return <g key={body.name} className={`framing-mark framing-mark-${body.kind}`} data-testid="framing-mark-solar">
        <circle cx={at[0]} cy={at[1]} r={r} />
        <text x={at[0] + r + 6} y={at[1] + 4}>{SOLAR_SYSTEM_LABEL[body.kind] ?? body.name}</text>
      </g>;
    })}
  </g>;
}
