import { useEffect, useRef } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import { JOBS_QUERY_KEY } from '../../api/jobs';
import { oscChannelsQueryKey } from '../../api/oscChannels';
import type { OscMode, OscSplitStatus } from '../../api/types';

const MODES: { mode: OscMode; label: string; help: string }[] = [
  {
    mode: 'rgb',
    label: 'RGB',
    help: 'Red, green and blue channel stacks, for a camera with no filter or a broadband one.',
  },
  {
    mode: 'ha_oiii',
    label: 'Dual narrowband (H-alpha and OIII)',
    help: 'H-alpha and OIII channel stacks, separated from red, green and blue, for a dual-band filter such as the L-eXtreme.',
  },
  {
    mode: 'sii_oiii',
    label: 'Dual narrowband (SII and OIII)',
    help: 'SII and OIII channel stacks, for a dual-band filter that passes SII and no H-alpha.',
  },
];

/** How often the card reads a split's state while one waits or runs. */
const SPLIT_POLL_MS = 1000;

/** Whether the server is splitting, or about to split, the filter's stacks. */
function isPending(split: OscSplitStatus | undefined): boolean {
  return split != null && split.state !== 'failed';
}

/** The state of a split that waits or runs, in words. */
function pendingText(split: OscSplitStatus): string {
  if (split.state === 'queued') return 'The split starts when the split ahead of it ends.';
  if (split.stacks_total > 1) {
    return `Splitting the stacks: ${split.stacks_done} of ${split.stacks_total} split.`;
  }
  return 'Splitting the stack…';
}

/**
 * What a one-shot-color stack is split into, on its card. PSF Guard splits
 * the stack into channel stacks after it is built, and color composition
 * and PSF Studio read them as they read a mono filter's stacks. The mode is
 * chosen per filter, for the project.
 *
 * Choosing a mode saves it and starts a split job on the server. The card
 * shows the saved mode and the job's state, and reads the state again only
 * while the server reports a split of this filter queued or running.
 */
export default function StackOscChannels({
  dbId,
  projectId,
  targetId,
  filterName,
  canChange,
}: {
  dbId: string;
  projectId: number;
  targetId: number;
  filterName: string;
  /** Changing the mode writes channel stacks, so it needs an editor. */
  canChange: boolean;
}) {
  const queryClient = useQueryClient();
  const queryKey = oscChannelsQueryKey(dbId, projectId);
  const channels = useQuery({
    queryKey,
    queryFn: () => apiClient.getOscChannels(dbId, projectId),
    refetchInterval: (query) =>
      isPending(query.state.data?.filters.find((entry) => entry.filter_name === filterName)?.split)
        ? SPLIT_POLL_MS
        : false,
  });
  const setMode = useMutation({
    mutationFn: (mode: OscMode) =>
      apiClient.setOscMode(dbId, projectId, { filter_name: filterName, mode }),
    // The answer has the saved mode and the split the server queued.
    onSuccess: (data) => queryClient.setQueryData(queryKey, data),
    onSettled: () => {
      queryClient.invalidateQueries({ queryKey });
      queryClient.invalidateQueries({ queryKey: JOBS_QUERY_KEY });
    },
  });
  const filter = channels.data?.filters.find((entry) => entry.filter_name === filterName);
  const split = filter?.split;
  const pending = isPending(split);
  // When a split ends, its channel stacks are sources for color builds, so
  // the database's views read again.
  const wasPending = useRef(false);
  useEffect(() => {
    if (wasPending.current && !pending) {
      queryClient.invalidateQueries({ queryKey: ['db', dbId] });
    }
    wasPending.current = pending;
  }, [pending, dbId, queryClient]);
  // The server lists only the filters of one-shot-color stacks it splits.
  if (!filter) return null;
  const selectId = `osc-mode-${projectId}-${targetId}-${filterName}`;
  const names = (channels.data?.channels ?? [])
    .filter(
      (entry) =>
        entry.group.target_id === targetId && entry.osc?.parent_filter_name === filterName
    )
    .map((entry) => entry.group.filter_name);
  const chosen = MODES.find((entry) => entry.mode === filter.mode);
  const canSplitNow = canChange && !pending && !setMode.isPending && names.length === 0;
  return (
    <div className="stack-osc-channels">
      <label htmlFor={selectId}>Split into</label>
      <select
        id={selectId}
        value={filter.mode}
        disabled={!canChange || setMode.isPending}
        title={canChange ? undefined : 'This account can view stacks but cannot change how they are split.'}
        onChange={(event) => setMode.mutate(event.target.value as OscMode)}
      >
        {MODES.map((entry) => (
          <option key={entry.mode} value={entry.mode}>
            {entry.label}
            {entry.mode === filter.suggested_mode ? ' (suggested by the filter name)' : ''}
          </option>
        ))}
      </select>
      {canSplitNow && (
        <button type="button" onClick={() => setMode.mutate(filter.mode)}>
          Split the stack
        </button>
      )}
      <p className="muted" role={pending || setMode.isPending ? 'status' : undefined}>
        {chosen?.help} The mode applies to every {filterName} stack in this project.{' '}
        {setMode.isPending
          ? 'Saving the mode…'
          : split && pending
            ? pendingText(split)
            : names.length > 0
              ? `Channel stacks for color builds and PSF Studio: ${names.join(', ')}.`
              : 'This stack has no channel stacks yet. PSF Guard splits it when the stack is next built, or when you choose a mode or Split the stack.'}
      </p>
      {split?.state === 'failed' && !setMode.isPending && (
        <p className="stack-stretch-error" role="alert">
          {split.error ?? 'PSF Guard saved the mode but could not split the stack.'}
        </p>
      )}
      {setMode.error && (
        <p className="stack-stretch-error" role="alert">
          {setMode.error.message}
        </p>
      )}
    </div>
  );
}
