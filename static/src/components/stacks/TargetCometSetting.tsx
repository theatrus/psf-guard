import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import type { TargetComet } from '../../api/types';

/** Why the target is, or is not, a comet, in a few words. */
function sourceNote(comet: TargetComet): string | null {
  switch (comet.source) {
    case 'name': return 'from the target name';
    case 'chosen': return 'chosen';
    case 'not_a_comet': return comet.named_comet ? `the name matches ${comet.named_comet}` : null;
    default: return null;
  }
}

/**
 * Whether a target's frames are also stacked on a comet. A target named
 * for a comet is one; anyone who can change the catalog can choose another
 * comet, or mark the target as not a comet.
 */
export default function TargetCometSetting({ dbId, targetId, targetName, canChange }: {
  dbId: string;
  targetId: number;
  targetName: string;
  canChange: boolean;
}) {
  const queryClient = useQueryClient();
  const queryKey = ['db', dbId, 'target', targetId, 'comet'];
  const current = useQuery({
    queryKey,
    queryFn: ({ signal }) => apiClient.getTargetComet(dbId, targetId, signal),
  });
  const [choosing, setChoosing] = useState(false);
  const [query, setQuery] = useState('');
  const search = useQuery({
    queryKey: ['comets', query.trim()],
    queryFn: ({ signal }) => apiClient.searchComets(query.trim(), signal),
    enabled: choosing && query.trim().length >= 2,
    staleTime: 60_000,
  });
  const save = useMutation({
    mutationFn: (change: { comet: string | null } | 'forget') => change === 'forget'
      ? apiClient.forgetTargetComet(dbId, targetId)
      : apiClient.setTargetComet(dbId, targetId, change.comet),
    onSuccess: (result) => {
      queryClient.setQueryData(queryKey, result);
      setChoosing(false);
      setQuery('');
    },
  });
  const comet = current.data;
  if (!comet) return null;
  // A target nothing marks and no comet's name matches shows the control
  // only to someone who can mark it.
  if (!comet.comet && !comet.source && !canChange) return null;
  const note = sourceNote(comet);
  const error = save.error ?? search.error;
  return (
    <section className="target-comet" aria-label={`${targetName} comet`}>
      <span className="target-comet-name">
        <span aria-hidden="true">☄</span>{' '}
        {comet.comet
          ? <>Stacked on <strong>{comet.comet}</strong> as well as on the stars</>
          : comet.source === 'not_a_comet' ? 'Not stacked on a comet' : 'Not a comet'}
        {note && <small> ({note})</small>}
      </span>
      {comet.catalog_error && <small className="target-comet-warning">{comet.catalog_error}</small>}
      {canChange && !choosing && (
        <span className="target-comet-actions">
          <button type="button" className="link-button" onClick={() => setChoosing(true)}>
            {comet.comet ? 'Choose another comet' : 'Choose a comet'}
          </button>
          {comet.comet && (
            <button type="button" className="link-button" disabled={save.isPending}
              onClick={() => save.mutate({ comet: null })}>
              Not a comet
            </button>
          )}
          {(comet.source === 'chosen' || comet.source === 'not_a_comet') && (
            <button type="button" className="link-button" disabled={save.isPending}
              onClick={() => save.mutate('forget')}>
              Use the target name
            </button>
          )}
        </span>
      )}
      {choosing && (
        <div className="target-comet-search">
          <input
            type="search"
            aria-label={`Search comets for ${targetName}`}
            placeholder="Comet name or designation"
            value={query}
            autoFocus
            onChange={(event) => setQuery(event.target.value)}
          />
          <button type="button" className="link-button" onClick={() => { setChoosing(false); setQuery(''); }}>
            Cancel
          </button>
          {search.data && (
            <ul aria-label="Comets found">
              {search.data.length === 0 && <li>No comet matches.</li>}
              {search.data.map((match) => (
                <li key={match.name}>
                  <button type="button" disabled={save.isPending} onClick={() => save.mutate({ comet: match.name })}>
                    {match.name}
                    {match.magnitude !== undefined && <small> · magnitude {match.magnitude.toFixed(1)} now</small>}
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
      {choosing && <small className="target-comet-help">
        The next build of each channel adds a stack made on the comet. Color pictures can then join the comet with the stars.
      </small>}
      {error && <span className="error" role="alert">
        {error instanceof Error ? error.message : 'The comet could not be saved.'}
      </span>}
    </section>
  );
}
