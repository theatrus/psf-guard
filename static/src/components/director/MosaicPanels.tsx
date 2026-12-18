import { useState } from 'react';
import { Lock, LockOpen, Redo2, RotateCcw, Trash2, Undo2 } from 'lucide-react';
import type { DirectorFramingPreview, DirectorLayout, DirectorLayoutIssue } from '../../api/directorTypes';
import NumberInput from '../NumberInput';
import { formatDegrees } from './framingModel';
import { DIRECTIONS, DIRECTION_NAMES, LETTERED_PATTERN, MAX_PANEL_NAME_LEN, NUMBERED_PATTERN, OFF_PLAN_DEGREES, SHOT_ANGLE_OFFER_DEGREES, asGrid, describeIssue, findPanel, gridLayout, keepHandUnlocks, keepNames, labelOf, layoutCells, nameByPattern, namePatternProblem, namesOutOfOrder, offsetFromPlan, panelLabel, panelNameProblem, patternName, renameInOrder, renamePanel, setLocked, setPlanAtShotAngle, turnOf, typedNames, type Direction } from './mosaicLayout';

/** A turn, signed, to a tenth of a degree. */
const signed = (degrees: number) => `${degrees < 0 ? '−' : '+'}${Math.abs(degrees).toFixed(1)}°`;

/** Where an extension starts: the chosen panel, or every panel on the
 *  mosaic's edge that way. */
export type ExtendScope = 'panel' | 'mosaic';

export interface MosaicPanelsProps {
  layout: DirectorLayout;
  issues: DirectorLayoutIssue[];
  /** The issues are read across several framings on the sky; another
   *  framing's panel is given as its rig's name, or `shared`, then its id. A
   *  seam with one is held to the larger of the two minimums. */
  across?: boolean;
  selected: string | null;
  onSelect: (id: string | null) => void;
  /** Frames captured per panel, from the rigs that shoot this framing. */
  frames: (id: string) => number;
  /** Locked by hand or by its frames. */
  isLocked: (id: string) => boolean;
  canWrite: boolean;
  /** Replace the layout as one undoable step; `what` is said in the notice. */
  onEdit: (layout: DirectorLayout, what: string) => void;
  onExtend: (direction: Direction) => void;
  onRing: () => void;
  onFill: () => void;
  scope: ExtendScope;
  onScope: (scope: ExtendScope) => void;
  overlap: number;
  onOverlap: (percent: number) => void;
  undo: { can: boolean; run: () => void };
  redo: { can: boolean; run: () => void };
  /** The server would refuse the panels as they are. */
  invalid: boolean;
  /** What the last panel edit did, or why it did not. */
  notice: string;
  /** Counts notices, so the same words said twice are announced twice. */
  noticeKey?: number;
  /** What the notice offers, such as placing a sprung-back panel anyway. */
  noticeAction?: { label: string; run: () => void } | null;
  /** Why the grid cannot be laid out again, such as a locked panel. */
  gridBlocked: string | null;
  /** A rig framed on its own names its grid fields after itself. */
  namePrefix?: string;
  /** A panel as the framing lays it out: its camera angle and shot geometry. */
  shot?: (id: string) => DirectorFramingPreview['panels'][number] | null;
  /** Turn a panel to so many degrees from the framing's angle. */
  onTurn?: (id: string, degrees: number) => void;
  /** The angle a shot panel's target is planned at in the rig database,
   *  which Sequence grades its frames against; null when not known. */
  targetAngle?: (id: string) => number | null;
}

const clamp = (value: number, low: number, high: number) => Math.max(low, Math.min(high, value));

/** How the panels of a layout are named: by id, by one of the two patterns
 *  offered by name, or by a pattern someone typed. */
type NameScheme = 'id' | 'number' | 'letter' | 'custom';
/** The longest name the middle of the direction pad has room for; a longer
 *  one shows the panel's id there, and the button above the pad has the name. */
const PAD_CENTER_CHARS = 6;
/** The pattern the field starts with for panels called by their ids. */
const OWN_PATTERN_START = 'P{n}';
const schemeOf = (pattern: string | undefined): NameScheme => pattern === undefined ? 'id' : pattern === NUMBERED_PATTERN ? 'number' : pattern === LETTERED_PATTERN ? 'letter' : 'custom';

/** How every panel is named, and how panels added later are. Choosing
 *  another way renames every panel as one undoable step. */
function PanelNames({ layout, prefix, onEdit }: { layout: DirectorLayout; prefix: string; onEdit: MosaicPanelsProps['onEdit'] }) {
  const saved = schemeOf(layout.name_pattern);
  // Someone who asks for their own pattern keeps the field, also while the
  // pattern in it is one of the two offered by name.
  const [typing, setTyping] = useState(saved === 'custom');
  const [draft, setDraft] = useState(layout.name_pattern ?? OWN_PATTERN_START);
  const [problem, setProblem] = useState<string | null>(null);
  // Naming every panel again replaces the names someone typed, so that
  // waits here for a yes.
  const [pending, setPending] = useState<{ scheme: NameScheme; pattern: string | null; what: string } | null>(null);
  const typed = typedNames(layout);
  const scheme: NameScheme = pending?.scheme ?? (typing ? 'custom' : saved);
  const apply = (pattern: string | null, what: string) => { setProblem(null); setPending(null); onEdit(nameByPattern(layout, pattern), what); };
  const request = (next: NameScheme, pattern: string | null, what: string) => {
    if (typed.length > 0) setPending({ scheme: next, pattern, what });
    else apply(pattern, what);
  };
  const choose = (next: NameScheme) => {
    setTyping(next === 'custom');
    setProblem(null);
    setPending(null);
    if (next === 'custom') {
      // The field starts from the pattern in use; panels called by their
      // ids get a short one to change.
      setDraft(layout.name_pattern ?? OWN_PATTERN_START);
      if (layout.name_pattern === undefined) request('custom', OWN_PATTERN_START, `Named the panels by ${OWN_PATTERN_START}.`);
      return;
    }
    if (next === saved) return;
    if (next === 'id') request('id', null, 'Named the panels by their ids.');
    else request(next, next === 'number' ? NUMBERED_PATTERN : LETTERED_PATTERN, next === 'number' ? 'Numbered the panels.' : 'Lettered the panels.');
  };
  const enter = () => {
    const pattern = draft.trim();
    if (pattern === (layout.name_pattern ?? '')) { setProblem(null); return; }
    const refused = namePatternProblem(pattern);
    if (refused) { setProblem(refused); return; }
    if (pending?.pattern === pattern) return;
    request('custom', pattern, `Named the panels by ${pattern}.`);
  };
  const keep = () => { setPending(null); setTyping(saved === 'custom'); setDraft(layout.name_pattern ?? OWN_PATTERN_START); };
  const problemId = `${prefix}-name-pattern-problem`;
  // The first names the pattern in the field makes, shown while it is typed.
  const typedPattern = draft.trim();
  const makes = scheme === 'custom' && namePatternProblem(typedPattern) === null
    ? [1, 2, 3].map(number => patternName(typedPattern, number)).join(', ')
    : null;
  return <div className="framing-panel-names">
    <div className="framing-panel-names-scheme">
      <label>Panel names
        <select aria-label="Panel names" value={scheme} onChange={event => choose(event.target.value as NameScheme)}>
          <option value="id">Panel id (r1c2)</option>
          <option value="number">Numbered (Panel 1)</option>
          <option value="letter">Lettered (A)</option>
          <option value="custom">Your own pattern</option>
        </select>
      </label>
      {/* Panels added on the north or east side are numbered after the
          others, so the numbers no longer run from the top left. Names
          someone typed stay as they are. */}
      {!pending && layout.name_pattern !== undefined && namesOutOfOrder(layout) &&
        <button type="button" title="Row by row from the top left" onClick={() => { setProblem(null); onEdit(renameInOrder(layout), 'Renamed the panels in order.'); }}>Rename in order</button>}
    </div>
    {scheme === 'custom' && <label>Pattern
      <input type="text" aria-label="Panel name pattern" value={draft} maxLength={MAX_PANEL_NAME_LEN} aria-invalid={problem ? true : undefined} aria-describedby={problem ? problemId : undefined}
        onChange={event => { setDraft(event.target.value); setProblem(null); }} onBlur={enter}
        onKeyDown={event => { if (event.key === 'Enter') { event.preventDefault(); enter(); } }} />
    </label>}
    {scheme === 'custom' && problem && <p id={problemId} className="director-error" role="alert">Pattern: {problem}.</p>}
    {makes && !problem && <p className="director-muted" data-testid="framing-panel-names-makes">
      Makes {makes}.{typedPattern !== (layout.name_pattern ?? '') && !pending ? ' Press Enter to rename the panels.' : ''}
    </p>}
    {pending && <div className="framing-panel-names-replace" role="group" aria-label="Replace the names you typed" data-testid="framing-panel-names-replace">
      <p>This replaces {typed.length === 1 ? 'the name you typed' : 'the names you typed'} ({typed.join(', ')}).</p>
      <div className="director-actions">
        <button type="button" onClick={() => apply(pending.pattern, pending.what)}>Rename every panel</button>
        <button type="button" onClick={keep}>Keep the names</button>
      </div>
    </div>}
    <p className="director-muted framing-mosaic-note">
      {scheme === 'custom' ? '{n} becomes the panel\'s number and {a} its letter. ' : ''}
      {layout.panels.length < 2
        ? 'With one panel, the target has the target\'s name alone. Panel names are used once there are more panels.'
        : scheme === 'id'
          ? 'Target Scheduler shows a panel\'s id after the target\'s name. A target that already exists keeps its name.'
          : 'Target Scheduler shows a panel\'s name after the target\'s name. Activation renames the targets that already exist.'}
    </p>
  </div>;
}

/** The chosen panel's name. An empty field takes the name away, and the
 *  panel is called by its id again. */
function PanelName({ layout, id, shot, onEdit }: { layout: DirectorLayout; id: string; shot: boolean; onEdit: MosaicPanelsProps['onEdit'] }) {
  const panel = findPanel(layout, id);
  const [draft, setDraft] = useState(panel?.name ?? '');
  const [problem, setProblem] = useState<string | null>(null);
  if (!panel) return null;
  const enter = () => {
    const name = draft.trim();
    if (name === (panel.name ?? '')) { setDraft(name); setProblem(null); return; }
    if (name === '') { setProblem(null); onEdit(renamePanel(layout, id, null), `${panelLabel(panel)} is called ${id} again.`); return; }
    const refused = panelNameProblem(name);
    if (refused) { setProblem(refused); return; }
    const other = layout.panels.find(entry => entry.id !== id && panelLabel(entry).toLowerCase() === name.toLowerCase());
    if (other) { setProblem(`another panel is called ${panelLabel(other)}`); return; }
    setProblem(null);
    onEdit(renamePanel(layout, id, name), `Renamed ${panelLabel(panel)} to ${name}.`);
  };
  const problemId = `panel-name-problem-${id}`;
  return <div className="framing-rename">
    <label>Name
      <input type="text" aria-label={`Name of panel ${id}`} value={draft} placeholder={id} maxLength={MAX_PANEL_NAME_LEN} aria-invalid={problem ? true : undefined} aria-describedby={problem ? problemId : undefined}
        onChange={event => { setDraft(event.target.value); setProblem(null); }} onBlur={enter}
        onKeyDown={event => {
          if (event.key === 'Enter') { event.preventDefault(); enter(); }
          if (event.key === 'Escape') { setDraft(panel.name ?? ''); setProblem(null); }
        }} />
    </label>
    {problem && <p id={problemId} className="director-error" role="alert">Name: {problem}.</p>}
    {shot && panel.name !== undefined && <p className="director-muted">Activation renames its target. Frames already shot keep their file names.</p>}
  </div>;
}

/** The panels of the shared framing: a grid laid out by rows and columns,
 *  or panels placed one by one around those that are locked; the chosen
 *  panel and how to add more beside it or around the whole mosaic. */
export default function MosaicPanels(props: MosaicPanelsProps) {
  const { layout, issues, selected, onSelect, frames, isLocked, canWrite, onEdit, scope, overlap } = props;
  const grid = asGrid(layout);
  const chosen = selected ? findPanel(layout, selected) : undefined;
  const locked = layout.panels.filter(panel => isLocked(panel.id));
  const cells = layoutCells(layout);
  const ordered = layout.panels.map((panel, index) => ({ panel, cell: cells[index] })).sort((a, b) => a.cell[0] - b.cell[0] || a.cell[1] - b.cell[1]);
  const flagged = new Map<string, string[]>();
  const label = (id: string) => labelOf(layout, id);
  for (const issue of issues) for (const id of issue.kind === 'disconnected' ? [] : issue.panels) flagged.set(id, [...(flagged.get(id) ?? []), describeIssue(issue, label)]);
  const fromChosen = scope === 'panel' && chosen;
  const chosenLabel = chosen ? panelLabel(chosen) : '';
  const where = (direction: Direction) => fromChosen ? `${DIRECTION_NAMES[direction]} of ${chosenLabel}` : `on the mosaic's ${DIRECTION_NAMES[direction]} side`;
  const setGrid = (rows: number, columns: number, overlapPercent: number) => onEdit(keepNames(keepHandUnlocks(gridLayout({ rows: clamp(Math.round(rows), 1, 16), columns: clamp(Math.round(columns), 1, 16), overlap_percent: clamp(Math.round(overlapPercent), 0, 90) }), layout), layout), 'Laid the panels out as a grid.');
  const number = (value: string, fallback: number) => { const parsed = Number(value); return Number.isFinite(parsed) ? parsed : fallback; };
  const rowsNow = Math.max(...cells.map(cell => cell[0]), 1);
  const columnsNow = Math.max(...cells.map(cell => cell[1]), 1);
  return <div className="framing-mosaic" data-testid="framing-mosaic">
    {grid && !props.gridBlocked
      ? <div className="framing-grid">
          <label>Rows<NumberInput aria-label={props.namePrefix ? `${props.namePrefix} rows` : 'Mosaic rows'} aria-invalid={props.invalid || undefined} min={1} max={16} step={1} value={grid.rows} disabled={!canWrite} onChange={event => setGrid(number(event.target.value, grid.rows), grid.columns, grid.overlap_percent)} /></label>
          <label>Columns<NumberInput aria-label={props.namePrefix ? `${props.namePrefix} columns` : 'Mosaic columns'} aria-invalid={props.invalid || undefined} min={1} max={16} step={1} value={grid.columns} disabled={!canWrite} onChange={event => setGrid(grid.rows, number(event.target.value, grid.columns), grid.overlap_percent)} /></label>
          <label>Overlap<span className="framing-input"><NumberInput aria-label={props.namePrefix ? `${props.namePrefix} overlap percent` : 'Panel overlap percent'} aria-invalid={props.invalid || undefined} min={0} max={90} step={1} value={grid.overlap_percent} disabled={!canWrite} onChange={event => setGrid(grid.rows, grid.columns, number(event.target.value, grid.overlap_percent))} /><small>%</small></span></label>
        </div>
      : <div className="framing-grid">
          <label>Minimum overlap<span className="framing-input"><NumberInput aria-label="Minimum panel overlap percent" min={0} max={90} step={1} value={layout.min_overlap_percent} disabled={!canWrite}
            onChange={event => onEdit({ ...layout, min_overlap_percent: clamp(Math.round(number(event.target.value, layout.min_overlap_percent)), 0, 90) }, 'Changed the minimum overlap.')} /><small>%</small></span></label>
        </div>}
    {!grid && canWrite && <details className="framing-regrid">
      <summary>Lay out as a grid instead</summary>
      {props.gridBlocked
        ? <p className="director-muted">{props.gridBlocked}</p>
        : <p className="director-muted">Replaces every panel with a {rowsNow} × {columnsNow} grid at {layout.min_overlap_percent}% overlap. <button type="button" className="link-button" onClick={() => setGrid(rowsNow, columnsNow, layout.min_overlap_percent)}>Replace with grid</button></p>}
    </details>}
    {grid && props.gridBlocked && <p className="director-muted framing-mosaic-note">{props.gridBlocked}</p>}

    <div className="framing-extend" role="group" aria-label="Add panels">
      <div className="framing-extend-head">
        <span className="framing-catalogs-title">Add panels</span>
        <div className="framing-scope" role="group" aria-label="Add beside">
          <button type="button" aria-pressed={scope === 'panel' && !!chosen} disabled={!chosen} title={chosen ? `Beside ${chosenLabel}` : 'Choose a panel first'} onClick={() => props.onScope('panel')}>{chosen ? `Beside ${chosenLabel}` : 'Beside a panel'}</button>
          <button type="button" aria-pressed={scope === 'mosaic' || !chosen} onClick={() => props.onScope('mosaic')}>Whole mosaic</button>
        </div>
      </div>
      <div className="framing-extend-body">
        <div className="framing-pad" role="group" aria-label="Direction">
          {DIRECTIONS.slice(0, 4).map(direction => <button key={direction} type="button" disabled={!canWrite} aria-label={`Add ${fromChosen ? 'a panel' : direction.length === 2 ? 'panels' : direction === 'N' || direction === 'S' ? 'a row' : 'a column'} ${where(direction)}`} onClick={() => props.onExtend(direction)}>{direction}</button>)}
          <span className="framing-pad-center" aria-hidden="true">{fromChosen ? (chosenLabel.length <= PAD_CENTER_CHARS ? chosenLabel : chosen.id) : 'all'}</span>
          {DIRECTIONS.slice(4).map(direction => <button key={direction} type="button" disabled={!canWrite} aria-label={`Add ${fromChosen ? 'a panel' : direction.length === 2 ? 'panels' : direction === 'N' || direction === 'S' ? 'a row' : 'a column'} ${where(direction)}`} onClick={() => props.onExtend(direction)}>{direction}</button>)}
        </div>
        <div className="framing-extend-side">
          <label>Overlap<span className="framing-input"><NumberInput aria-label="Overlap of added panels percent" min={layout.min_overlap_percent} max={90} step={1} value={overlap} disabled={!canWrite} onChange={event => props.onOverlap(clamp(Math.round(number(event.target.value, overlap)), layout.min_overlap_percent, 90))} /><small>%</small></span></label>
          <button type="button" disabled={!canWrite} title="Add a panel on every side and corner of the mosaic" onClick={props.onRing}>Ring around</button>
          <button type="button" disabled={!canWrite || layout.panels.length < 3} title="Fill the holes in the mosaic's rectangle" onClick={props.onFill}>Fill holes</button>
        </div>
      </div>
      <p className="director-muted framing-mosaic-note">N, E, S and W are sky directions.</p>
    </div>

    {canWrite && <PanelNames key={`${props.namePrefix ?? 'shared'}:${layout.name_pattern ?? ''}`} layout={layout} prefix={props.namePrefix ?? 'shared'} onEdit={onEdit} />}

    {/* Mounted before it has words, so a screen reader hears the first. */}
    <p className="framing-mosaic-notice" role="status" data-testid="framing-mosaic-notice" data-empty={props.notice ? undefined : 'true'}>
      {props.notice && <span key={props.noticeKey ?? 0}>{props.notice}</span>}
      {props.notice && props.noticeAction && canWrite && <> <button type="button" className="link-button" onClick={props.noticeAction.run}>{props.noticeAction.label}</button></>}
    </p>
    <div className="framing-panel-head">
      <span className="framing-catalogs-title">{layout.panels.length} panel{layout.panels.length === 1 ? '' : 's'}{locked.length > 0 ? ` · ${locked.length} locked` : ''}</span>
      <span className="framing-history">
        <button type="button" aria-label="Undo panel change" title="Undo (Ctrl+Z)" disabled={!props.undo.can} onClick={props.undo.run}><Undo2 size={15} /></button>
        <button type="button" aria-label="Redo panel change" title="Redo (Ctrl+Shift+Z)" disabled={!props.redo.can} onClick={props.redo.run}><Redo2 size={15} /></button>
      </span>
    </div>
    <ul className="framing-panel-list" aria-label="Panels">
      {ordered.map(({ panel }) => {
        const held = isLocked(panel.id);
        const shot = frames(panel.id);
        const problems = flagged.get(panel.id) ?? [];
        return <li key={panel.id}>
          <button type="button" className="framing-panel-pick" aria-pressed={panel.id === selected} aria-invalid={problems.length > 0 || undefined}
            data-panel-state={held ? 'locked' : problems.length > 0 ? 'invalid' : undefined} title={problems.join('; ') || undefined}
            onClick={() => onSelect(panel.id === selected ? null : panel.id)}>
            <strong>{panelLabel(panel)}</strong>
            {held && <Lock size={13} aria-label="locked" />}
            <small>{shot > 0 ? `${shot} frame${shot === 1 ? '' : 's'}` : held ? 'locked' : problems.length > 0 ? 'check overlap' : turnOf(panel) !== 0 ? `turned ${signed(turnOf(panel))}` : ''}</small>
          </button>
        </li>;
      })}
    </ul>
    {chosen && <div className="framing-chosen" data-testid="framing-chosen">
      <p>
        <strong>{chosenLabel}</strong>{' '}
        {chosen.name !== undefined && <span className="director-muted">· id {chosen.id}. </span>}
        {isLocked(chosen.id)
          ? <span className="director-muted">Locked.</span>
          : frames(chosen.id) > 0 ? <span className="director-muted">Has frames: a far move or a turn starts a new target.</span>
          : null}
      </p>
      {canWrite && <PanelName key={`${chosen.id}:${chosen.name ?? ''}`} layout={layout} id={chosen.id} shot={frames(chosen.id) > 0} onEdit={onEdit} />}
      {(() => {
        const laid = props.shot?.(chosen.id);
        if (!laid) return null;
        const angle = `${laid.position_angle_degrees.toFixed(1)}°`;
        const turn = turnOf(chosen);
        return <div className="framing-chosen-angle" data-testid="framing-chosen-angle">
          {laid.measured
            ? <p className="director-muted" data-testid="framing-chosen-shot">Drawn as shot: {formatDegrees(laid.measured.size.width_degrees)} × {formatDegrees(laid.measured.size.height_degrees)} at {angle}.</p>
            : <p className="director-muted">Camera angle {angle} east of north{turn !== 0 ? `, turned ${signed(turn)} from the framing` : ''}.</p>}
          {(() => {
            const planned = props.targetAngle?.(chosen.id) ?? null;
            if (!laid.measured || laid.measured.source === 'plan' || planned === null || !isLocked(chosen.id)) return null;
            const offset = offsetFromPlan(laid.measured.position_angle_degrees, planned);
            const on = !!chosen.plan_at_shot_angle;
            if (!on && Math.abs(offset) <= SHOT_ANGLE_OFFER_DEGREES) return null;
            const shotAngle = `${(planned + offset).toFixed(1)}°`;
            return <div className="framing-shot-angle" data-testid="framing-shot-angle">
              <p className="director-muted">
                {Math.abs(offset) <= SHOT_ANGLE_OFFER_DEGREES
                  ? `Its target is planned at ${planned.toFixed(1)}°, the angle its frames were shot at.`
                  : `Its target is planned at ${planned.toFixed(1)}°, ${Math.abs(offset).toFixed(1)}° from the angle its frames were shot at.`}
                {!on && Math.abs(offset) > OFF_PLAN_DEGREES && ` Sequence grades frames more than ${OFF_PLAN_DEGREES}° from the planned angle as Rotation off plan.`}
                {on && ` Activation sets the target's angle to ${shotAngle}, the angle its frames were shot at, and keeps following them. The frames stay with the target. Frames already rejected for Rotation off plan stay rejected until you grade them again.`}
              </p>
              {canWrite && <button type="button" aria-pressed={on} title="Plan the target at the angle its frames were shot at"
                onClick={() => onEdit(setPlanAtShotAngle(layout, chosen.id, !on), on ? `${chosenLabel} keeps its target's planned angle.` : `${chosenLabel} will plan its target at ${shotAngle} when the plan is activated.`)}>
                <RotateCcw size={15} />Plan at the shot angle</button>}
            </div>;
          })()}
          {canWrite && !isLocked(chosen.id) && props.onTurn && <div className="framing-turn">
            <label>Turn<span className="framing-input"><NumberInput aria-label={`${chosenLabel} turn degrees`} min={-180} max={180} step={0.1} value={Number(turn.toFixed(2))}
              onChange={event => { const value = Number(event.target.value); if (Number.isFinite(value)) props.onTurn!(chosen.id, value); }} /><small>°</small></span></label>
            <button type="button" disabled={turn === 0} title="Back to the camera angle of the framing" onClick={() => props.onTurn!(chosen.id, 0)}><RotateCcw size={15} />Framing angle</button>
          </div>}
        </div>;
      })()}
      {canWrite && <div className="director-actions">
        {(() => {
          const held = isLocked(chosen.id);
          return <button type="button" aria-pressed={held} onClick={() => onEdit(setLocked(layout, chosen.id, !held, frames(chosen.id) > 0), held ? `Unlocked ${chosenLabel}.` : `Locked ${chosenLabel}.`)}>
            {held ? <><LockOpen size={15} />Unlock</> : <><Lock size={15} />Lock</>}</button>;
        })()}
        <button type="button" disabled={isLocked(chosen.id) || layout.panels.length < 2} title={isLocked(chosen.id) ? 'Unlock it first' : undefined}
          onClick={() => { onEdit({ ...layout, panels: layout.panels.filter(panel => panel.id !== chosen.id) }, `Removed ${chosenLabel}.`); onSelect(null); }}><Trash2 size={15} />Remove</button>
      </div>}
    </div>}
    {issues.length > 0 && <ul className="framing-issues" data-testid="framing-issues" aria-label="Panel problems">
      {issues.map(issue => <li key={`${issue.kind}:${issue.panels.join(',')}`}>{describeIssue(issue, label)}{issue.kind === 'thin_overlap' ? (props.across && issue.panels.some(panel => panel.includes(' ')) ? ', under the minimum' : `, under the ${layout.min_overlap_percent}% minimum`) : ''}.</li>)}
    </ul>}
  </div>;
}
