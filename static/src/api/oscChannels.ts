/** The query key of a project's one-shot-color channels
 *  (`GET …/stack-previews/osc`): each filter's saved mode, its pending or
 *  failed split, and the channel stacks. Code that builds a stack or
 *  changes a mode invalidates it. */
export function oscChannelsQueryKey(dbId: string, projectId: number) {
  return ['db', dbId, 'project', projectId, 'osc-channels'] as const;
}
