import { useRef, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import type { useFrameQuery } from '../../hooks/useFrameQuery';
import './FrameQuery.css';

type Selection = ReturnType<typeof useFrameQuery>;

export function FrameQuery({ selection }: { selection: Selection }) {
  const { dbId, active, advanced, error, expression, scope, matches, pending } = selection;
  const [expanded, setExpanded] = useState(false);
  const open = expanded || !!error;
  const fields = useQuery({
    queryKey: ['db', dbId, 'query-fields'],
    queryFn: () => apiClient.getQueryFields(dbId!),
    enabled: open && !!dbId,
    staleTime: Infinity,
  });
  return (
    <section className="frame-query" aria-label="Frame query">
      <div className="frame-query-line">
        <button type="button" className={advanced ? 'tool-button is-set' : 'tool-button'}
          onClick={() => setExpanded(!open)} aria-expanded={open}>Advanced</button>
        {active && (
          <>
            <span aria-live="polite">{error ? 'Query failed' : pending ? 'Finding frames…'
              : `${matches.length} ${matches.length === 1 ? 'match' : 'matches'}`}</span>
            {!open && <code title={scope}>{[scope, expression].filter(Boolean).join(' → ')}</code>}
            <button type="button" className="tool-button" onClick={selection.clear}>Reset query</button>
          </>
        )}
      </div>
      {open && <Editor key={JSON.stringify([scope, expression])} selection={selection} fields={fields.data ?? []} />}
    </section>
  );
}

function Editor({ selection, fields }: {
  selection: Selection;
  fields: Awaited<ReturnType<typeof apiClient.getQueryFields>>;
}) {
  const [scope, setScope] = useState(selection.scope);
  const [where, setWhere] = useState(selection.expression);
  const [focus, setFocus] = useState<'scope' | 'where'>('where');
  const [prefix, setPrefix] = useState('');
  const scopeRef = useRef<HTMLInputElement>(null);
  const whereRef = useRef<HTMLInputElement>(null);
  const error = scope === selection.scope && where === selection.expression ? selection.error : null;
  const invalid = Array.from(error?.input === 'scope' ? scope : where);
  const input = focus === 'scope' ? scopeRef : whereRef;
  const suggestions = fields.filter(f => f.name.startsWith(prefix.toLowerCase())).slice(0, 8);
  function insert(name: string) {
    const el = input.current;
    if (!el) return;
    const start = (el.selectionStart ?? 0) - prefix.length;
    const result = el.value.slice(0, start) + name + el.value.slice(el.selectionEnd ?? start);
    (focus === 'scope' ? setScope : setWhere)(result);
    setPrefix('');
    el.focus();
    requestAnimationFrame(() => el.setSelectionRange(start + name.length, start + name.length));
  }
  return (
    <form onSubmit={event => { event.preventDefault(); selection.apply(scope, where); }}>
      <p>Scope starts with the current filters. Editing it replaces those filters. Statistics use every frame in scope.</p>
      {(['scope', 'where'] as const).map(key => (
        <label key={key}>
          {key === 'scope' ? 'Scope' : 'Match'}
          <input ref={key === 'scope' ? scopeRef : whereRef} spellCheck={false} autoComplete="off"
            placeholder={key === 'scope' ? "filter in ('R', 'G', 'B')" : 'hfr < median(hfr) + 2 * mad(hfr)'}
            value={key === 'scope' ? scope : where}
            onFocus={() => { setFocus(key); setPrefix(''); }}
            onChange={event => {
              const { value, selectionStart } = event.target;
              (key === 'scope' ? setScope : setWhere)(value);
              setPrefix(value.slice(0, selectionStart ?? 0).match(/[A-Za-z_]\w*$/)?.[0] ?? '');
            }} />
        </label>
      ))}
      <div className="frame-query-line">
        <button type="submit" className="tool-button">Apply query</button>
        <select aria-label="Insert field" value="" onChange={event => insert(event.target.value)}>
          <option value="" disabled>Insert field…</option>
          {fields.map(f => <option key={f.name} value={f.name}>{f.name} · {f.description} ({f.unit || f.type})</option>)}
        </select>
        {prefix && suggestions.map(f => <button key={f.name} type="button" className="tool-button"
          title={f.description} onClick={() => insert(f.name)}>{f.name}</button>)}
      </div>
      {error && <div role="alert">
        {error.message}{error.position ? ` at column ${error.position}` : ''}
        {error.position && <pre>{invalid.slice(0, error.position - 1).join('')}<u>{invalid[error.position - 1] ?? '\u00a0'}</u>{invalid.slice(error.position).join('')}</pre>}
      </div>}
    </form>
  );
}
