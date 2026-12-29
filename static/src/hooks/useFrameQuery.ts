import { useId, useMemo, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { apiClient } from '../api/client';
import type { Image } from '../api/types';
import { parseFlatGroupFilter } from '../utils/flatGroupFilter';
import { statusWords } from '../utils/statusFilter';
import { useDbProjectTarget, useFilters, useUrlParams } from './useUrlState';
import { penaltyParamsOf, useScoringPreferences } from './useScoringPreferences';
import { useNightSplit } from './useNightSplit';

type Filters = ReturnType<typeof useFilters>['filters'];
const quote = (s: string) => `'${s.replaceAll("'", "''")}'`;
const oneOf = (field: string, values: string[]) => `${field} in (${values.map(quote).join(', ')})`;

// Only build expressions here. The server evaluates every condition, including
// those from ordinary controls. Aggregates run over this first selection.
export function filterScope(filters: Filters, dbId: string | null) {
  const parts: string[] = [];
  if (filters.status !== 'all') parts.push(oneOf('status', statusWords(filters.status)));
  if (filters.filterNames.length) parts.push(oneOf('filter', filters.filterNames));
  const { start, end } = filters.dateRange;
  // Night links use UTC instants down to milliseconds. Capture dates are
  // whole seconds. Keep the inclusive upper second and date-only precision.
  const instant = (s: string) => quote(s.replace(/\.\d+Z$/, 'Z'));
  if (start) parts.push(`date >= ${instant(start)}`);
  if (end) parts.push(`date <= ${instant(end)}`);
  if (filters.searchTerm) parts.push(`includes(target, ${quote(filters.searchTerm)})`);
  if (filters.flags.length) parts.push(`(${filters.flags.map(f => `has(${quote(f)})`).join(' or ')})`);
  if (filters.calibration.length) {
    parts.push(`(${filters.calibration.map(c => c === 'poor' || c === 'check'
      ? `calibration == ${quote(c)}`
      : `includes(calibration_codes, ${quote(',' + c + ',')})`).join(' or ')})`);
  }
  const flat = parseFlatGroupFilter(filters.flatGroup);
  if (flat && flat.dbId === dbId) {
    parts.push(`flat_group == ${quote(flat.key)}`);
    if (flat.flagged) parts.push('flat_flagged');
  }
  if (filters.scope) parts.push(parts.length ? `(${filters.scope})` : filters.scope);
  return parts.join(' and ');
}

export function useFrameQuery(images: Image[], ready = true) {
  // The applied selection travels with the URL. Opening the editor is local to this view.
  const panelId = useId();
  const [expanded, setExpanded] = useState(false);
  const { dbId, projectId, targetId } = useDbProjectTarget();
  const { filters, clearFilters } = useFilters();
  const { getParam, updateParams } = useUrlParams();
  const { override, queryKey } = useNightSplit();
  const scoring = penaltyParamsOf(useScoringPreferences());
  const scope = filterScope(filters, dbId);
  const expression = filters.expression;
  const active = !!(scope || expression);
  const flat = parseFlatGroupFilter(filters.flatGroup ?? getParam('queryGroup'));
  const group = flat?.dbId === dbId ? flat?.key : undefined;
  const request = {
    project_id: projectId ?? undefined, target_id: targetId ?? undefined,
    nights: override ?? undefined, group, scope, where: expression, scoring,
  };
  const query = useQuery({
    queryKey: ['db', dbId, 'all-images', projectId, targetId, queryKey, 'matching-ids', request],
    queryFn: ({ signal }) => apiClient.matchingImageIds(dbId!, request, signal),
    enabled: !!dbId && active && ready,
    retry: false,
    staleTime: 5_000,
    refetchInterval: 30_000,
  });
  const ids = useMemo(() => active ? new Set(ready && !query.error ? query.data : []) : null,
    [active, ready, query.data, query.error]);
  const matches = useMemo(() => ids ? images.filter(image => ids.has(image.id)) : images, [images, ids]);
  function apply(nextScope: string, where: string) {
    // If the generated expression was edited, it replaces the controls that
    // produced it. A where-only edit keeps the controls live and editable.
    const changed = nextScope.trim() !== scope;
    updateParams({
      ...(changed ? {
        status: null, filter: null, filterName: null, search: null, dateStart: null, dateEnd: null,
        calib: null, flag: null, flatGroup: null, scopeExpr: nextScope.trim() || null,
        queryGroup: /\bflat_(group|flagged)\b/i.test(nextScope + ' ' + where) ? filters.flatGroup ?? getParam('queryGroup') : null,
      } : {}),
      where: where.trim() || null,
    });
  }
  const advanced = !!(filters.scope || expression);
  const error = ready ? query.error as (Error & { position?: number; input?: string }) | null : null;
  return {
    panelId, expanded, setExpanded, advanced, error,
    viewNote: error ? 'query error' : advanced ? 'query applied' : undefined,
    dbId, ids, matches, scope, expression, apply, clear: clearFilters, active,
    pending: active && (!ready || query.isLoading),
  };
}
