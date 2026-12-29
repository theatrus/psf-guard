import { useId, useLayoutEffect, useRef, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { RotateCcw, SquareFunction, TriangleAlert, X } from 'lucide-react';
import { apiClient } from '../../api/client';
import type { useFrameQuery } from '../../hooks/useFrameQuery';
import './FrameQuery.css';

type Selection = ReturnType<typeof useFrameQuery>;
type Field = Awaited<ReturnType<typeof apiClient.getQueryFields>>[number];
type Input = 'scope' | 'where';

export function FrameQueryToggle({ selection }: { selection: Selection }) {
  const { expanded, setExpanded, panelId, advanced, error } = selection;
  const title = expanded ? 'Close query editor' : error ? 'Check the query error'
    : advanced ? 'Edit the applied query' : 'Edit filters as a query';
  return (
    <button type="button" title={title} aria-label="Advanced query" aria-description={title} data-close-menu
      aria-expanded={expanded} aria-controls={expanded ? panelId : undefined}
      className={`tool-button toolbar-menu-button frame-query-toggle${advanced ? ' is-set' : ''}`}
      onClick={() => setExpanded(!expanded)}>
      {error ? <TriangleAlert className="frame-query-warning" size={14} aria-hidden="true" />
        : <SquareFunction size={14} aria-hidden="true" />}
      <span>Advanced query</span>
    </button>
  );
}

export function FrameQuery({ selection, count = selection.matches.length }: { selection: Selection; count?: number }) {
  const panel = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    if (selection.expanded) panel.current?.focus({ preventScroll: true });
  }, [selection.expanded]);
  if (!selection.expanded) return null;
  return (
    <section ref={panel} tabIndex={-1} className="frame-query" id={selection.panelId} aria-label="Frame query">
      <Editor key={JSON.stringify([selection.scope, selection.expression])} selection={selection} count={count} />
    </section>
  );
}

// Replace the whole identifier under the caret, including a suffix after it.
// Skip quoted values such as a partially typed filter name.
function identifier(input: HTMLInputElement) {
  const { value, selectionStart, selectionEnd } = input;
  if (selectionStart === null || selectionStart !== selectionEnd) return null;
  const before = value.slice(0, selectionStart);
  const prefix = before.match(/\b[A-Za-z_]\w*$/)?.[0];
  if (!prefix) return null;
  let quote = '';
  for (const char of before) {
    if (quote === char) quote = '';
    else if (!quote && (char === "'" || char === '"')) quote = char;
  }
  if (quote) return null;
  const suffix = value.slice(selectionStart).match(/^\w*/)?.[0] ?? '';
  return { prefix, start: selectionStart - prefix.length, end: selectionStart + suffix.length };
}

function Editor({ selection, count }: { selection: Selection; count: number }) {
  const { dbId, active, pending } = selection;
  const { data: fields = [] } = useQuery({
    queryKey: ['db', dbId, 'query-fields'],
    queryFn: () => apiClient.getQueryFields(dbId!),
    enabled: !!dbId,
    staleTime: Infinity,
  });
  const [draft, setDraft] = useState({ scope: selection.scope, where: selection.expression });
  const [focus, setFocus] = useState<Input>('where');
  const scopeRef = useRef<HTMLInputElement>(null);
  const whereRef = useRef<HTMLInputElement>(null);
  const error = draft.scope === selection.scope && draft.where === selection.expression ? selection.error : null;
  const invalid = Array.from(error?.input === 'scope' ? draft.scope : draft.where);
  const listId = useId();
  const [cursor, setCursor] = useState<{ at: number; prefix: string } | null>(null);
  const [index, setIndex] = useState(-1);
  const suggestions = cursor
    ? fields.filter(f => f.name.startsWith(cursor.prefix) && f.name !== cursor.prefix).slice(0, 8)
    : [];
  const input = focus === 'scope' ? scopeRef : whereRef;

  function insert(name: string, complete = true) {
    const el = input.current;
    if (!el) return;
    const token = complete ? identifier(el) : null;
    const start = token?.start ?? el.selectionStart ?? 0;
    const end = token?.end ?? el.selectionEnd ?? start;
    setDraft({ ...draft, [focus]: el.value.slice(0, start) + name + el.value.slice(end) });
    setCursor(null);
    el.focus();
    requestAnimationFrame(() => el.setSelectionRange(start + name.length, start + name.length));
  }

  return (
    <form onSubmit={event => { event.preventDefault(); setCursor(null); selection.apply(draft.scope, draft.where); }}>
      {(['scope', 'where'] as const).map(key => {
        const open = focus === key && suggestions.length > 0;
        const id = selection.panelId + '-' + key;
        return (
          <div className="frame-query-field" key={key}>
            <label htmlFor={id} title={key === 'scope' ? 'Editing Scope replaces the current filters.' : 'Statistics use all frames in Scope.'}>
              {key === 'scope' ? 'Scope' : 'Match'}
            </label>
            <input ref={key === 'scope' ? scopeRef : whereRef} id={id} spellCheck={false} autoComplete="off"
              role="combobox" aria-autocomplete="list" aria-expanded={open}
              aria-controls={open ? listId : undefined}
              aria-activedescendant={open && index >= 0 ? listId + '-' + index : undefined}
              aria-invalid={error?.input === key || undefined}
              placeholder={key === 'scope' ? "filter in ('R', 'G', 'B')" : 'hfr < median(hfr) + 2 * mad(hfr)'}
              value={draft[key]}
              onFocus={() => setFocus(key)}
              onBlur={() => setCursor(null)}
              onSelect={event => {
                const el = event.currentTarget;
                if (cursor && (el.selectionStart !== cursor.at || el.selectionEnd !== cursor.at)) setCursor(null);
              }}
              onChange={event => {
                const el = event.currentTarget;
                const token = identifier(el);
                setDraft({ ...draft, [key]: el.value });
                setIndex(-1);
                setCursor(token ? { at: el.selectionStart!, prefix: token.prefix.toLowerCase() } : null);
              }}
              onKeyDown={event => {
                if (!open || event.nativeEvent.isComposing) return;
                const n = suggestions.length;
                switch (event.key) {
                  case 'ArrowDown': setIndex((index + 1) % n); break;
                  case 'ArrowUp': setIndex(index <= 0 ? n - 1 : index - 1); break;
                  case 'Escape': setCursor(null); break;
                  case 'Enter':
                    if (!suggestions[index]) return;
                    insert(suggestions[index].name);
                    break;
                  default: return;
                }
                event.preventDefault();
                event.stopPropagation();
              }}
            />
            {open && cursor && <Suggestions id={listId} fields={suggestions} index={index}
              before={draft[key].slice(0, cursor.at)} insert={insert} />}
          </div>
        );
      })}
      <div className="frame-query-actions">
        <select aria-label="Insert field" value="" onChange={event => insert(event.target.value, false)}>
          <option value="" disabled>Insert field…</option>
          {fields.map(f => <option key={f.name} value={f.name}>{f.name} · {f.description} ({f.unit || f.type})</option>)}
        </select>
        <button type="submit" className="tool-button frame-query-apply">Apply query</button>
        {active && <>
          <span aria-live="polite">{error ? 'Query failed' : pending ? 'Finding frames…'
            : `${count} ${count === 1 ? 'match' : 'matches'}`}</span>
          <button type="button" className="tool-button tool-button-quiet frame-query-reset"
            onClick={selection.clear} aria-label="Reset query" title="Reset query">
            <RotateCcw size={14} aria-hidden="true" /><span>Reset query</span>
          </button>
        </>}
      </div>
      <button type="button" className="tool-button tool-button-quiet frame-query-close"
        aria-label="Close query editor" title="Close query editor" onClick={() => selection.setExpanded(false)}>
        <X size={15} aria-hidden="true" />
      </button>
      {draft.scope !== selection.scope && <div className="frame-query-note">
        Applying this scope replaces the current filters.
      </div>}
      {error && <div role="alert">
        {error.message}{error.position ? ` at column ${error.position}` : ''}
        {error.position && <pre>{invalid.slice(0, error.position - 1).join('')}<u>{invalid[error.position - 1] ?? '\u00a0'}</u>{invalid.slice(error.position).join('')}</pre>}
      </div>}
    </form>
  );
}

function Suggestions({ id, fields, before, index, insert }: {
  id: string; fields: Field[]; before: string; index: number; insert: (name: string) => void;
}) {
  const mirror = useRef<HTMLSpanElement>(null);
  const list = useRef<HTMLUListElement>(null);
  useLayoutEffect(() => {
    const menu = list.current!;
    const text = mirror.current!;
    const input = text.previousElementSibling as HTMLInputElement;
    // The mirror has the input's font. Account for horizontal scrolling in
    // a long expression and keep the menu inside the viewport on phones.
    const place = () => {
      const rect = input.getBoundingClientRect();
      const padding = parseFloat(getComputedStyle(input).paddingLeft);
      const caret = rect.left + input.clientLeft + padding + text.scrollWidth - input.scrollLeft;
      const left = Math.max(8, Math.min(caret, window.innerWidth - menu.offsetWidth - 12));
      menu.style.left = `${left - menu.parentElement!.getBoundingClientRect().left}px`;
    };
    place();
    window.addEventListener('resize', place);
    input.addEventListener('scroll', place);
    return () => {
      window.removeEventListener('resize', place);
      input.removeEventListener('scroll', place);
    };
  }, [before]);
  useLayoutEffect(() => {
    if (index >= 0) list.current?.children[index]?.scrollIntoView({ block: 'nearest' });
  }, [index]);
  return <>
    <span ref={mirror} className="frame-query-measure" aria-hidden="true">{before}</span>
    <ul id={id} ref={list} role="listbox" aria-label="Matching fields"
      onMouseDown={event => event.preventDefault()}>
      {fields.map((field, i) => (
        <li key={field.name} id={id + '-' + i} role="option" aria-selected={i === index}
          onClick={() => insert(field.name)}>
          <code>{field.name}</code><span>{field.description}{field.unit && ` (${field.unit})`}</span>
        </li>
      ))}
    </ul>
  </>;
}
