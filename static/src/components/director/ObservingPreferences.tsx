import { useEffect, useRef, useState } from 'react';
import { SKY_INPUTS_MUTATION } from './skyInputs';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { ArrowDown, ArrowUp, RefreshCw, Save } from 'lucide-react';
import { apiClient } from '../../api/client';
import { useAccess } from '../../auth/access';
import Dialog from '../shared/Dialog';
import { EditedMark } from './pageDrafts';
import { useDraftSection, useDrafts } from './pageDraftsState';
import type { ObservingSettings, PreferenceScope, SchedulingOverrides, TimingOverrides } from '../../api/types';
import SchedulingFields from './SchedulingFields';
import { compactOverrides, inheritedLimits, sameOverrides } from './schedulingModel';
import TimingFields from './TimingFields';
import { compactTiming, inheritedTimings, sameTiming } from './timingModel';
import './ObservingPreferences.css';

// Matches MAX_PLANS, enforced when the server saves an observing order.
const MAX_PLANS = 1024;
type Project = { id: string; name: string };
const errorText = (error: unknown) => error instanceof Error ? error.message : 'Project priority failed';
function ordered(projects: Project[], ids: string[]) {
  const ranks = new Map(ids.map((id, i) => [id, i]));
  const compare = (a: string, b: string) => a < b ? -1 : a > b ? 1 : 0;
  return [...projects].sort((a, b) => (ranks.get(a.id) ?? Infinity) - (ranks.get(b.id) ?? Infinity) || compare(a.name, b.name) || compare(a.id, b.id));
}

export default function ObservingPreferences({ projectId, rigs, projects, folded = true }: { projectId: string; rigs: Project[]; projects: Project[]; folded?: boolean }) {
  const [rigPick, setRigPick] = useState('');
  const [scope, setScope] = useState<PreferenceScope>('global');
  // Switching scope or rig shows another order and would drop an edit to
  // this one, so both wait until it is saved or discarded.
  const [editing, setEditing] = useState(false);
  const drafts = useDrafts();
  const available = useQuery({ queryKey: ['directorRigProfiles'], queryFn: apiClient.getDirectorRigProfiles });
  const choices = [...rigs, ...(available.data ?? []).filter(r => !rigs.some(existing => existing.id === r.rig.id)).map(r => ({ id: r.rig.id, name: r.catalog_name }))];
  const rig = choices.some(r => r.id === rigPick) ? rigPick : choices[0]?.id ?? '';
  const defaults = useQuery({ queryKey: ['observingDefaults'], queryFn: apiClient.getObservingDefaults });
  const effective = useQuery({ queryKey: ['observingEffective', rig], queryFn: () => apiClient.getEffectiveObserving(rig), enabled: !!rig, refetchOnWindowFocus: false });
  const site = effective.data?.settings.find(s => s.scope === 'rig')?.site_id;
  const id = scope === 'rig' ? rig : scope === 'site' ? site : defaults.data?.global_id;
  const settings = useQuery({ queryKey: ['observingSettings', scope, id], queryFn: () => apiClient.getObservingSettings(scope, id!), enabled: !!id, refetchOnWindowFocus: false });
  const globalOrder = effective.data?.settings.find(s => s.scope === 'global')?.project_order ?? [];
  // Folded, the ranking is about every plan; the line says where this one stands.
  const place = folded ? ordered(projects, globalOrder).findIndex(project => project.id === projectId) : -1;
  const body = <>
    <div className="observing-context">
      <label>Scope<select aria-label="Priority scope" value={scope} disabled={editing} title={editing ? 'Save or discard the priority change first' : undefined} onChange={e => setScope(e.target.value as PreferenceScope)}><option value="global">Global order</option><option value="site" disabled={!site}>Site override</option><option value="rig" disabled={!rig}>Rig override</option></select></label>
      <label>Rig<select aria-label="Priority rig" value={rig} disabled={editing} title={editing ? 'Save or discard the priority change first' : undefined} onChange={e => setRigPick(e.target.value)}>{choices.map(r => <option key={r.id} value={r.id}>{r.name}</option>)}</select></label>
      {effective.data && <span className="observing-mode">{effective.data.order_source ? `Following ${effective.data.order_source.scope} order` : 'No order set'}</span>}
    </div>
    {(settings.error || effective.error || defaults.error || available.error) && <p role="alert">{errorText(settings.error ?? effective.error ?? defaults.error ?? available.error)}</p>}
    {id && settings.isPending && <p role="status">Loading priority...</p>}
    {settings.data && defaults.data && (scope === 'global' || effective.data) && <PriorityEditor key={`${scope}:${id}`} initial={settings.data} globalOrder={globalOrder} globalScheduling={effective.data?.settings.find(s => s.scope === 'global')?.scheduling} globalTiming={effective.data?.settings.find(s => s.scope === 'global')?.timing} projects={projects} currentProject={projectId} sites={defaults.data.sites} onEditing={setEditing} />}
  </>;
  return <section className="observing-preferences" aria-label="Project priority">
    {folded
      ? <details className="observing-fold">
    <summary><h3>Project priority{drafts && <EditedMark drafts={drafts} id="priority" />}</h3>{effective.data && place >= 0 && <span className="director-muted"> · this plan is {place + 1} of {projects.length} in the global order</span>}</summary>
    {body}
    </details>
      : <><div className="observing-heading"><h3>Project priority{drafts && <EditedMark drafts={drafts} id="priority" />}</h3></div>{body}</>}
  </section>;
}

function PriorityEditor({ initial, globalOrder, globalScheduling, globalTiming, projects, currentProject, sites, onEditing }: { initial: ObservingSettings; globalOrder: string[]; globalScheduling?: SchedulingOverrides; globalTiming?: TimingOverrides; projects: Project[]; currentProject: string; sites: Project[]; onEditing?: (editing: boolean) => void }) {
  const { canWrite } = useAccess();
  const client = useQueryClient();
  const [draft, setDraft] = useState(initial);
  const [stored, setStored] = useState(initial);
  const [saved, setSaved] = useState(false);
  const inherit = initial.scope !== 'global' && draft.project_order == null;
  const site = useQuery({ queryKey: ['observingSettings', 'site', draft.site_id], queryFn: () => apiClient.getObservingSettings('site', draft.site_id!), enabled: initial.scope === 'rig' && !!draft.site_id, refetchOnWindowFocus: false });
  const needsSite = inherit && initial.scope === 'rig' && !!draft.site_id;
  const parentPending = needsSite && (site.isPending || !!site.error);
  const inherited = initial.scope === 'rig' && draft.site_id ? site.data?.project_order ?? globalOrder : globalOrder;
  const list = ordered(projects, draft.project_order ?? inherited);
  // The scheduling defaults this scope inherits: Target Scheduler's, then
  // every plan's, then the rig's site.
  const parentLimits = inheritedLimits([
    initial.scope !== 'global' ? { overrides: globalScheduling, from: 'from every plan' } : null,
    initial.scope === 'rig' && draft.site_id ? { overrides: site.data?.scheduling, from: 'from the site' } : null,
  ]);
  const parentTimings = inheritedTimings([initial.scope === 'site' ? { overrides: globalTiming, from: 'from every rig' } : null]);
  const reload = useMutation({ mutationFn: () => apiClient.getObservingSettings(initial.scope, initial.scope_id), retry: false, onSuccess: fresh => { setDraft(fresh); setStored(fresh); setSaved(false); save.reset(); } });
  const save = useMutation({ mutationKey: SKY_INPUTS_MUTATION, mutationFn: () => apiClient.saveObservingSettings({ ...draft, project_order: inherit ? null : list.map(p => p.id) }), retry: false, onSuccess: result => {
    setSaved(true); setDraft(result); setStored(result);
    client.setQueryData(['observingSettings', result.scope, result.scope_id], result);
    void client.invalidateQueries({ queryKey: ['observingEffective'] });
  } });
  const unsaved = canWrite && JSON.stringify(draft) !== JSON.stringify(stored);
  useEffect(() => { onEditing?.(unsaved); }, [unsaved, onEditing]);
  useEffect(() => () => onEditing?.(false), [onEditing]);
  const savable = !parentPending && list.length > 0 && list.length <= MAX_PLANS;
  const managed = useDraftSection('priority', {
    label: 'Priority and defaults',
    order: 3,
    unsaved,
    changes: [
      JSON.stringify(draft.project_order ?? null) !== JSON.stringify(stored.project_order ?? null) && (draft.project_order == null ? 'back to the inherited order' : 'project order'),
      draft.site_id !== stored.site_id && 'planning site',
      !sameOverrides(draft.scheduling ?? {}, stored.scheduling ?? {}) && 'scheduling defaults',
      !sameTiming(draft.timing ?? {}, stored.timing ?? {}) && 'forecast timings',
    ].filter((change): change is string => !!change),
    save: async () => {
      if (!savable) return false;
      try { await save.mutateAsync(); } catch (error) { return error instanceof Error ? error.message : false; }
      return true;
    },
    discard: () => { setDraft(stored); setSaved(false); save.reset(); },
  });
  const change = (patch: Partial<ObservingSettings>) => { setSaved(false); setDraft(current => ({ ...current, ...patch })); };
  const ranking = useRef<HTMLOListElement>(null);
  const rank = list.findIndex(project => project.id === currentProject);
  function showRank(index: number, center = false) {
    const box = ranking.current;
    const row = box?.children[index];
    if (!box || !(row instanceof HTMLElement)) return;
    // Scroll just this list, without moving the workspace or the defaults.
    const top = row.offsetTop;
    const bottom = top + row.offsetHeight;
    if (center) {
      box.scrollTop = top - (box.clientHeight - row.offsetHeight) / 2;
      // Tab now reaches this plan's move buttons, even far down the order.
      row.focus({ preventScroll: true });
    } else if (top < box.scrollTop) box.scrollTop = top;
    else if (bottom > box.scrollTop + box.clientHeight) box.scrollTop = bottom - box.clientHeight;
  }
  const [moving, setMoving] = useState<string | null>(null);
  const selected = list.findIndex(project => project.id === moving);
  const move = (index: number, destination: number, focus = false) => {
    if (destination === index || destination < 0 || destination >= list.length) return;
    const ids = list.map(p => p.id);
    const [id] = ids.splice(index, 1);
    ids.splice(destination, 0, id);
    change({ project_order: ids });
    requestAnimationFrame(() => showRank(destination, focus));
  };
  return <>
  <form onSubmit={e => { e.preventDefault(); if (canWrite && !save.isPending && savable) save.mutate(); }}>
    <fieldset className="priority-order" disabled={!canWrite || save.isPending || reload.isPending}>
      <legend>{initial.scope === 'global' ? 'Global order' : `${initial.scope === 'rig' ? 'Rig' : 'Site'} override`}
        {rank >= 0 && <button type="button" onClick={() => showRank(rank, true)}>Show this plan ({rank + 1} of {list.length})</button>}
      </legend>
      {initial.scope !== 'global' && <label className="priority-inherit"><input type="checkbox" checked={inherit} disabled={parentPending} onChange={e => change({ project_order: e.target.checked ? null : list.map(p => p.id) })} />Use inherited order</label>}
      {initial.scope === 'rig' && <label>Planning site<select aria-label="Planning site" value={draft.site_id ?? ''} onChange={e => change({ site_id: e.target.value || null })}><option value="">None</option>{sites.map(s => <option key={s.id} value={s.id}>{s.name}</option>)}</select></label>}
      <ol ref={ranking} className="project-priority-list" aria-label="Ranked projects">
        {list.map((project, index) => <li key={project.id} tabIndex={-1} aria-current={project.id === currentProject ? 'true' : undefined}>
          <button type="button" className="priority-position" aria-label={`Move ${project.name} from position ${index + 1}`}
            disabled={inherit || list.length === 1} title="Move to position…" onClick={() => setMoving(project.id)}>{index + 1}</button>
          <span className="priority-project-name">{project.name}</span>
          <button type="button" title={`Move ${project.name} up`} aria-label={`Move ${project.name} up`} disabled={inherit || index === 0} onClick={() => move(index, index - 1)}><ArrowUp size={16} /></button>
          <button type="button" title={`Move ${project.name} down`} aria-label={`Move ${project.name} down`} disabled={inherit || index === list.length - 1} onClick={() => move(index, index + 1)}><ArrowDown size={16} /></button>
        </li>)}
      </ol>
      {list.length === 0 && <p>No projects.</p>}
      {!managed && <button type="submit" disabled={!savable}><Save size={16} />{save.isPending ? 'Saving...' : 'Save priority'}</button>}
      {needsSite && site.isPending && <p role="status">Loading site priority...</p>}
      {needsSite && site.error && <p role="alert">{errorText(site.error)} <button type="button" onClick={() => void site.refetch()}><RefreshCw size={16} />Retry</button></p>}
      {list.length > MAX_PLANS && <p role="alert">A priority order supports up to {MAX_PLANS} projects.</p>}
    </fieldset>
    {/* A rig's limits live with its setup, where Apply writes them into every project. */}
    {initial.scope === 'rig' ? <p className="director-muted">This rig's limits are in Rig setup, under Limits and delivery.</p>
    : <fieldset disabled={!canWrite || save.isPending || reload.isPending} className="scheduling-defaults">
      <legend>Scheduling defaults{initial.scope === 'global' ? ' for every plan' : ' for this site'}</legend>
      {initial.scope === 'global' && <p className="director-muted">Each plan can change these on its Rigs tab.</p>}
      <SchedulingFields label={`${initial.scope} scheduling defaults`} overrides={draft.scheduling ?? {}} onChange={next => change({ scheduling: compactOverrides(next) })}
        inherited={parentLimits.values} inheritedFrom={limit => parentLimits.from[limit]} disabled={!canWrite} />
    </fieldset>}
    {initial.scope !== 'rig' && <fieldset disabled={!canWrite || save.isPending || reload.isPending} className="scheduling-defaults">
      <legend>Forecast timings{initial.scope === 'global' ? ' for every rig' : ' for this site'}</legend>
      <p className="director-muted">Night forecasts use these times. Each rig can change them in Rig setup, under Limits and delivery.</p>
      <TimingFields label={`${initial.scope} forecast timings`} overrides={draft.timing ?? {}} onChange={next => change({ timing: compactTiming(next) })}
        inherited={parentTimings.values} inheritedFrom={key => parentTimings.from[key]} disabled={!canWrite} />
    </fieldset>}
    {save.error && <p role="alert">{errorText(reload.error ?? save.error)} <button type="button" disabled={reload.isPending} onClick={() => reload.mutate()}><RefreshCw size={16} />Reload saved priority</button></p>}
    {saved && <p role="status">Project priority saved.</p>}
  </form>
  {selected >= 0 && canWrite && !inherit && <PositionDialog project={list[selected]} current={selected + 1} count={list.length}
    onClose={() => setMoving(null)} onMove={position => { setMoving(null); move(selected, position - 1, true); }} />}
  </>;
}

function PositionDialog({ project, current, count, onMove, onClose }: {
  project: Project; current: number; count: number; onMove: (position: number) => void; onClose: () => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const [value, setValue] = useState(String(current));
  const position = Number(value);
  const valid = Number.isInteger(position) && position >= 1 && position <= count && position !== current;
  useEffect(() => { input.current?.focus(); input.current?.select(); }, []);
  return <Dialog open title="Move to position" onClose={onClose} className="position-dialog" footer={<>
    <button type="button" className="header-button" onClick={onClose}>Cancel</button>
    <button type="submit" className="action-button primary" form="priority-position-form" disabled={!valid}>Move</button>
  </>}>
    <form id="priority-position-form" className="director-edit" onSubmit={event => { event.preventDefault(); if (valid) onMove(position); }}>
      <p className="dialog-intro">{project.name} is at position {current} of {count}.</p>
      <label htmlFor="priority-destination">New position (1–{count})</label>
      <input id="priority-destination" type="number" ref={input} inputMode="numeric" min={1} max={count} step={1} required
        value={value} onChange={event => setValue(event.target.value)} />
    </form>
  </Dialog>;
}
