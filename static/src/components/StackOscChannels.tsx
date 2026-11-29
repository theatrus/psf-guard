import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../api/client';
import type { OscMode } from '../api/types';

function oscChannelsQueryKey(dbId: string, projectId: number) {
  return ['db', dbId, 'project', projectId, 'osc-channels'] as const;
}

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

/**
 * What a one-shot-color stack is split into, on its card. PSF Guard splits
 * the stack into channel stacks after it is built, and color composition
 * and PSF Studio read them as they read a mono filter's stacks. The mode is
 * chosen per filter, for the project.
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
  const channels = useQuery({
    queryKey: oscChannelsQueryKey(dbId, projectId),
    queryFn: () => apiClient.getOscChannels(dbId, projectId),
    // The server splits a stack just after its card shows the new build,
    // so a card with no channels yet reads again for about half a minute.
    refetchInterval: (query) => {
      const waiting = !query.state.data?.channels.some(
        (entry) =>
          entry.group.target_id === targetId && entry.osc?.parent_filter_name === filterName
      );
      return waiting && query.state.dataUpdateCount < 15 ? 2000 : false;
    },
  });
  const setMode = useMutation({
    mutationFn: (mode: OscMode) =>
      apiClient.setOscMode(dbId, projectId, { filter_name: filterName, mode }),
    onSuccess: (data) => {
      queryClient.setQueryData(oscChannelsQueryKey(dbId, projectId), data);
      // The channels are sources for color builds now.
      queryClient.invalidateQueries({ queryKey: ['db', dbId] });
    },
  });
  const filter = channels.data?.filters.find((entry) => entry.filter_name === filterName);
  if (!filter) return null;
  const selectId = `osc-mode-${projectId}-${targetId}-${filterName}`;
  const names = (channels.data?.channels ?? [])
    .filter(
      (entry) =>
        entry.group.target_id === targetId && entry.osc?.parent_filter_name === filterName
    )
    .map((entry) => entry.group.filter_name);
  const chosen = MODES.find((entry) => entry.mode === filter.mode);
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
      <p className="muted">
        {chosen?.help} The mode applies to every {filterName} stack in this project.{' '}
        {setMode.isPending
          ? 'Splitting the stack…'
          : names.length > 0
            ? `Channel stacks for color builds and PSF Studio: ${names.join(', ')}.`
            : 'The channel stacks are made when the stack is next built, or when you choose a mode.'}
      </p>
      {setMode.error && (
        <p className="stack-stretch-error" role="alert">
          {setMode.error.message}
        </p>
      )}
    </div>
  );
}
