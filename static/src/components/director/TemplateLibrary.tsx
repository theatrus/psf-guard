import { useId, useMemo, useState } from 'react';
import { useMutation, useQueries, useQuery, useQueryClient } from '@tanstack/react-query';
import { Check, Copy, Plus, Trash2 } from 'lucide-react';
import { apiClient } from '../../api/client';
import { useAccess } from '../../auth/access';
import type { DirectorLibraryTemplate, DirectorTemplate } from '../../api/types';
import TemplateDither from './TemplateDither';
import TemplateRow from './TemplateRow';
import { useUnsavedChanges } from '../../hooks/useUnsavedChanges';
import NumberInput from '../shared/NumberInput';
import { retryWhenBusy } from './retry';
import { newId } from './planModel';
import MoonSettings from './MoonSettings';
import MoonlightLimit, { MOONLIGHT_LIMIT_HELP } from './MoonlightLimit';
import { defaultMoonPolicy, moonlightLimitProblem, moonProblem } from './moonPolicy';
import './TemplateLibrary.css';

const message = (error: unknown) => error instanceof Error ? error.message : 'Template request failed';
type Draft = Omit<DirectorLibraryTemplate, 'bandpass'>;
const blank = (): Draft => ({ id: newId(), revision: 0, name: '', filter_name: '', gain: null, offset: null, bin: 1, readout_mode: null, default_exposure_seconds: 120, updated_at_ms: 0 });
const fromRig = (template: DirectorTemplate): Draft => ({ id: newId(), revision: 0, name: template.name, filter_name: template.filter_name, gain: template.gain, offset: template.offset, bin: template.bin, readout_mode: template.readout_mode, default_exposure_seconds: template.default_exposure > 0 ? template.default_exposure : 120, moon: template.moon, dither_every: template.dither_every, updated_at_ms: 0 });
const numberOrNull = (value: string): number | null => { const parsed = Number(value); return value.trim() === '' || !Number.isFinite(parsed) ? null : Math.round(parsed); };
/** Moon settings compared field by field, whatever order the keys arrived in. */
const moonKey = (moon: Draft['moon']) => moon ? JSON.stringify(moon, Object.keys(moon).sort()) : '';
const same = (a: Draft, b: Draft) => a.name === b.name && a.filter_name === b.filter_name && a.gain === b.gain && a.offset === b.offset && a.bin === b.bin && a.readout_mode === b.readout_mode && a.default_exposure_seconds === b.default_exposure_seconds && moonKey(a.moon) === moonKey(b.moon)
  && (a.dither_every ?? null) === (b.dither_every ?? null) && (a.moonlight_limit ?? null) === (b.moonlight_limit ?? null);
/** A rig template set beside the library's of the same name and filter:
 *  whether one of them has the same settings, and if none does and there is
 *  just one, that row brought up to the rig's. A row without Moon settings
 *  has the defaults, as activation writes it. */
function inLibrary(template: DirectorTemplate, saved: Draft[]): { matches: boolean; differs?: Draft } {
  const twins = saved.filter(t => t.name === template.name && t.filter_name.toLowerCase() === template.filter_name.toLowerCase());
  const settings = (draft: Draft) => ({ ...draft, bin: draft.bin ?? 1, moon: draft.moon ?? defaultMoonPolicy() });
  const as = (twin: Draft): Draft => ({ ...fromRig(template), id: twin.id, revision: twin.revision, updated_at_ms: twin.updated_at_ms, filter_name: twin.filter_name, moonlight_limit: twin.moonlight_limit });
  if (twins.some(twin => same(settings(as(twin)), settings(twin)))) return { matches: true };
  return twins.length === 1 ? { matches: false, differs: as(twins[0]) } : { matches: false };
}

/** Director's exposure template library: settings any rig can shoot with.
 *  Rows are edited in place and saved one at a time; a rig's own templates
 *  can be copied in so every database offers the same choices. */
export default function TemplateLibrary() {
  const { canWrite } = useAccess();
  const client = useQueryClient();
  const library = useQuery({ queryKey: ['directorTemplateLibrary'], queryFn: apiClient.getDirectorTemplateLibrary, retry: retryWhenBusy, retryDelay: 1200, refetchOnWindowFocus: false });
  const rigs = useQuery({ queryKey: ['directorRigProfiles'], queryFn: apiClient.getDirectorRigProfiles, retry: retryWhenBusy, retryDelay: 1200, refetchOnWindowFocus: false });
  const rigList = useMemo(() => rigs.data ?? [], [rigs.data]);
  // Every rig's filter names, offered while typing a template's filter.
  const filterListId = useId();
  const knownFilters = useMemo(() => {
    const names = new Map<string, string>();
    for (const rig of rigList) for (const { name } of rig.filter_list?.filters ?? []) if (!names.has(name.toLowerCase())) names.set(name.toLowerCase(), name);
    return [...names.values()];
  }, [rigList]);
  const [copyFrom, setCopyFrom] = useState('');
  const rigTemplates = useQueries({ queries: rigList.map(rig => ({ queryKey: ['directorTemplates', rig.catalog_slug], queryFn: () => apiClient.getDirectorTemplates(rig.catalog_slug), enabled: rig.catalog_slug === copyFrom, retry: retryWhenBusy, retryDelay: 1200, refetchOnWindowFocus: false })) });
  const source = rigList.findIndex(rig => rig.catalog_slug === copyFrom);
  const copyable: DirectorTemplate[] = source >= 0 ? rigTemplates[source]?.data?.templates ?? [] : [];
  const otherProfiles = source >= 0 ? rigTemplates[source]?.data?.other_profile_templates ?? 0 : 0;
  // Rows being edited, by id; a new row has revision 0 and no saved twin.
  const [drafts, setDrafts] = useState<Record<string, Draft>>({});
  const [notice, setNotice] = useState('');
  const [problem, setProblem] = useState('');
  const saved = useMemo(() => library.data ?? [], [library.data]);
  const rows: Draft[] = useMemo(() => {
    const fresh = Object.values(drafts).filter(draft => draft.revision === 0 && !saved.some(t => t.id === draft.id));
    return [...fresh.reverse(), ...saved.map(t => drafts[t.id] ?? t)];
  }, [saved, drafts]);
  useUnsavedChanges('Exposure templates', rows.some(row => {
    const stored = saved.find(t => t.id === row.id);
    return !stored || !same(stored, row);
  }));
  const edit = (id: string, patch: Partial<Draft>) => setDrafts(current => {
    const base = current[id] ?? saved.find(t => t.id === id);
    if (!base) return current;
    return { ...current, [id]: { ...base, ...patch } };
  });
  const forget = (id: string) => setDrafts(current => { const next = { ...current }; delete next[id]; return next; });
  const save = useMutation({
    retry: false,
    mutationFn: (draft: Draft) => apiClient.saveDirectorLibraryTemplate(draft),
    onSuccess: template => {
      setProblem(''); setNotice(`Saved ${template.name}.`);
      forget(template.id);
      client.setQueryData<DirectorLibraryTemplate[]>(['directorTemplateLibrary'], current => {
        const list = current ?? [];
        return list.some(t => t.id === template.id) ? list.map(t => t.id === template.id ? template : t) : [template, ...list];
      });
    },
    onError: error => setProblem(message(error)),
  });
  const remove = useMutation({
    retry: false,
    mutationFn: (template: DirectorLibraryTemplate) => apiClient.deleteDirectorLibraryTemplate(template.id, template.revision),
    onSuccess: (_, template) => {
      setProblem(''); setNotice(`Removed ${template.name}.`);
      forget(template.id);
      client.setQueryData<DirectorLibraryTemplate[]>(['directorTemplateLibrary'], current => (current ?? []).filter(t => t.id !== template.id));
    },
    onError: error => setProblem(message(error)),
  });
  const problemWith = (draft: Draft): string | null => {
    if (!draft.name.trim()) return 'The template needs a name.';
    if (!draft.filter_name.trim()) return 'Enter the filter as the rig spells it.';
    if (!(draft.default_exposure_seconds > 0)) return 'The exposure must be above zero seconds.';
    if (draft.dither_every != null && (!Number.isInteger(draft.dither_every) || draft.dither_every < 0 || draft.dither_every > 10_000)) return 'Enter a whole number from 1 to 10,000 frames between dithers.';
    return moonlightLimitProblem(draft.moonlight_limit) ?? moonProblem(draft.moon);
  };
  return <section aria-label="Exposure template library" className="director-records template-library">
    <div className="director-toolbar"><h2>Exposure templates</h2>
      {canWrite && <div className="director-actions">
        <button type="button" onClick={() => { const draft = blank(); setDrafts(current => ({ ...current, [draft.id]: draft })); }}><Plus size={16} />New template</button>
        {rigList.length > 0 && <label className="template-copy">Copy from
          <select aria-label="Copy templates from" value={copyFrom} onChange={event => setCopyFrom(event.target.value)}>
            <option value="">Choose a rig…</option>
            {rigList.map(rig => <option key={rig.rig.id} value={rig.catalog_slug}>{rig.catalog_name}</option>)}
          </select></label>}
      </div>}
    </div>
    <p className="director-muted">When you activate a plan, PSF Guard copies its templates to the rigs that use them.</p>
    {library.isError && <p className="director-error" role="alert">{message(library.error)} <button type="button" onClick={() => void library.refetch()}>Retry</button></p>}
    {copyFrom && <div className="template-copy-list" role="group" aria-label="Templates to copy">
      {source >= 0 && rigTemplates[source]?.isPending && <p role="status">Loading templates...</p>}
      {source >= 0 && rigTemplates[source]?.isError && <p className="director-error" role="alert">{message(rigTemplates[source].error)} <button type="button" onClick={() => void rigTemplates[source].refetch()}>Retry</button></p>}
      {copyable.length === 0 && source >= 0 && rigTemplates[source]?.isSuccess && <p className="director-muted">That database has no exposure templates.</p>}
      {copyable.map(template => {
        const { matches, differs } = inLibrary(template, saved);
        const title = matches ? 'Already in the library'
          : differs ? `Replace the library's ${template.name} with this database's settings` : `Copy ${template.name} into the library`;
        return <button key={template.id} type="button" disabled={matches || save.isPending} title={title}
          onClick={() => {
            if (differs && !window.confirm(`Replace the library's ${template.name} with this database's settings? Plans that use it change at their next activation${drafts[differs.id] ? ', and your unsaved changes to it are lost' : ''}.`)) return;
            save.mutate(differs ?? fromRig(template));
          }}><Copy size={14} />{template.name} <small>({template.filter_name}{template.bin && template.bin > 1 ? `, ${template.bin}×${template.bin}` : ''}{matches ? ', in the library' : differs ? ', differs from the library' : ''})</small></button>;
      })}
      {otherProfiles > 0 && <p className="director-muted">{otherProfiles === 1 ? '1 template' : `${otherProfiles} templates`} from other N.I.N.A. profiles {otherProfiles === 1 ? 'is' : 'are'} not listed.</p>}
    </div>}
    {rows.length === 0 && !library.isPending && <p className="director-muted">No library templates yet.</p>}
    {rows.length > 0 && <ul className="template-list">{rows.map(row => {
      const stored = saved.find(t => t.id === row.id);
      const dirty = !stored || !same(row, stored);
      const trouble = problemWith(row);
      const band = stored?.filter_name === row.filter_name ? stored.bandpass : undefined;
      return <TemplateRow key={row.id} name={row.name} filter={row.filter_name} seconds={row.default_exposure_seconds}
        note={band && `${band.name}${band.kind === 'narrowband' ? ' (narrowband)' : ''}`} camera={row}
        dirty={dirty} fresh={!stored} readOnly={!canWrite}
        conditions={<>
          <MoonSettings value={row.moon} disabled={!canWrite || save.isPending} onChange={moon => edit(row.id, { moon })} />
          <fieldset className="template-moon" disabled={!canWrite || save.isPending}><legend>Moonlight</legend>
            <MoonlightLimit label={row.name || 'template'} value={row.moonlight_limit} onChange={moonlight_limit => edit(row.id, { moonlight_limit })} />
            <p className="template-hint">{MOONLIGHT_LIMIT_HELP} The cost is measured from each rig's own frames. A rig needs a Director plugin that supports moonlight limits; an older one starts no new work from a plan with a limit.</p>
          </fieldset>
        </>}
        actions={<>
            {canWrite && dirty && <button type="button" className="save-button" aria-label={`Save ${row.name || 'template'}`} title={trouble ?? 'Save'} disabled={!!trouble || save.isPending} onClick={() => save.mutate(row)}><Check size={16} />Save</button>}
            {canWrite && dirty && stored && <button type="button" aria-label={`Drop changes to ${stored.name}`} title="Drop changes" disabled={save.isPending} onClick={() => forget(row.id)}>Undo</button>}
            {canWrite && (!dirty || !stored) && (stored
              ? <button type="button" aria-label={`Remove ${stored.name}`} title="Remove from the library" disabled={remove.isPending} onClick={() => { if (window.confirm(`Remove ${stored.name} from the library? Plans keep their copy.`)) remove.mutate(stored); }}><Trash2 size={16} /></button>
              : <button type="button" aria-label="Discard new template" title="Discard" disabled={save.isPending} onClick={() => forget(row.id)}><Trash2 size={16} /></button>)}
        </>}>
          <fieldset className="template-fields" disabled={!canWrite || save.isPending}><legend>Exposure</legend>
            <label>Name<input autoFocus={!stored} aria-label="Template name" value={row.name} maxLength={256} onChange={event => edit(row.id, { name: event.target.value })} /></label>
            <label>Filter<input aria-label="Template filter" list={knownFilters.length > 0 ? filterListId : undefined} value={row.filter_name} maxLength={128} placeholder="Ha, L, OIII" onChange={event => edit(row.id, { filter_name: event.target.value })} /></label>
            <label>Exposure (s)<NumberInput aria-label="Template exposure seconds" min={1} step="any" value={row.default_exposure_seconds} onChange={event => edit(row.id, { default_exposure_seconds: Number(event.target.value) })} /></label>
          </fieldset>
          <fieldset className="template-fields" disabled={!canWrite || save.isPending}><legend>Camera</legend>
            <label>Gain<input placeholder="Default" aria-label="Template gain" type="number" min={0} step={1} value={row.gain ?? ''} onChange={event => edit(row.id, { gain: numberOrNull(event.target.value) })} /></label>
            <label>Offset<input placeholder="Default" aria-label="Template offset" type="number" min={0} step={1} value={row.offset ?? ''} onChange={event => edit(row.id, { offset: numberOrNull(event.target.value) })} /></label>
            <label>Binning<input aria-label="Template binning" type="number" min={1} max={8} step={1} value={row.bin ?? ''} onChange={event => edit(row.id, { bin: numberOrNull(event.target.value) })} /></label>
            <label>Readout mode<input placeholder="Default" aria-label="Template readout mode" type="number" min={0} step={1} value={row.readout_mode ?? ''} onChange={event => edit(row.id, { readout_mode: numberOrNull(event.target.value) })} /></label>
          </fieldset>
          <fieldset className="template-fields" disabled={!canWrite || save.isPending}>
            <TemplateDither value={row.dither_every} max={10000} onChange={dither_every => edit(row.id, { dither_every })} />
          </fieldset>
          <p className="template-hint">The default follows the project or Director session.</p>
          {dirty && trouble && trouble !== moonProblem(row.moon) && <p className="director-error" role="alert">{trouble}</p>}
      </TemplateRow>;
    })}</ul>}
    {notice && <p role="status">{notice}</p>}
    {problem && <p className="director-error" role="alert">{problem}</p>}
    {knownFilters.length > 0 && <datalist id={filterListId}>{knownFilters.map(name => <option key={name} value={name} />)}</datalist>}
  </section>;
}
