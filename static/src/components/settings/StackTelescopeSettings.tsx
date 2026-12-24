import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import type { TelescopeStacking } from '../../api/types';
import ChoiceOptions from './ChoiceOptions';

const STACK_TELESCOPES_QUERY_KEY = ['stack-telescopes'] as const;

/**
 * What stack previews do with a filter's lights from several telescopes.
 * Server-wide, saved as soon as a choice changes, and applied to the next
 * build. The choices, their labels and help come from the server, which PSF
 * Studio shares.
 */
export default function StackTelescopeSettings() {
  const queryClient = useQueryClient();
  const settings = useQuery({
    queryKey: STACK_TELESCOPES_QUERY_KEY,
    queryFn: apiClient.getStackTelescopes,
  });
  const save = useMutation({
    mutationFn: apiClient.updateStackTelescopes,
    onSuccess: (updated) => queryClient.setQueryData(STACK_TELESCOPES_QUERY_KEY, updated),
  });

  if (settings.isLoading) return null;
  if (settings.isError || !settings.data) {
    return (
      <div className="stack-method-settings">
        <h3>Several telescopes</h3>
        <p className="muted" role="alert">Could not load the settings for several telescopes.</p>
      </div>
    );
  }

  const { stacking, groups } = settings.data;
  return (
    <div className="stack-method-settings">
      <h3>Several telescopes</h3>
      <p className="muted">
        How stack previews combine a target&apos;s lights from more than one telescope or camera in
        the same database. A change applies to the next build, automatic refreshes included. Lights
        stacked on a comet are always stacked together.
      </p>
      <fieldset className="stack-method-choices" disabled={save.isPending}>
        {groups.map((group) => (
          <ChoiceOptions<TelescopeStacking>
            key={group.key}
            name="stack-telescopes"
            group={group}
            value={stacking}
            onChange={(next) => save.mutate(next)}
          />
        ))}
      </fieldset>
      {save.isError && (
        <p className="error-text" role="alert">{(save.error as Error).message}</p>
      )}
    </div>
  );
}
