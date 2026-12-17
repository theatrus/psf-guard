import { isAxiosError } from 'axios';
import type { CollaborationConnection, CollaborationOperation, CollaborationWorkReply } from '../../api/types';

/** A work route reply, typed by the operation that was sent. The server
 *  answers each operation with the shape `CollaborationWorkReplies` lists,
 *  which TypeScript cannot follow through a mutation's input. */
export const workReply = <O extends CollaborationOperation>(_operation: O, result: CollaborationWorkReply) =>
  result as CollaborationWorkReply<O>;

export const collaborationMessage = (error: unknown) => isAxiosError(error)
  ? error.response?.data?.error || 'Collaboration request failed'
  : error instanceof Error ? error.message : 'Collaboration request failed';

export const connectionStates: Record<CollaborationConnection['status'], string> = {
  not_connected: 'Not connected', registered: 'Connected', disconnected: 'Disconnected',
  credential_missing: 'Credential missing', reauth_required: 'Credential rejected',
  storage_unavailable: 'Credential file unavailable', outcome_unknown: 'Registration outcome unknown',
  awaiting_browser: 'Waiting for browser approval',
};
