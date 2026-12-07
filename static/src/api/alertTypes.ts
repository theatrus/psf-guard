/** Settings › Alerts: where night alerts go and which are on
 *  (`src/server/alerts.rs`). */

export type AlertDestinationKind = 'ntfy' | 'discord' | 'slack' | 'webhook' | 'chatstronomy';

/** How stacks-refreshed messages are grouped. */
export type AlertStacksMessages = 'each_target' | 'summary';

export interface AlertDestination {
  id: string;
  name: string;
  kind: AlertDestinationKind;
  url: string;
  /** Sent as `Authorization: Bearer` to ntfy and to a webhook. */
  token?: string | null;
  on: boolean;
}

export interface AlertSettings {
  destinations: AlertDestination[];
  frames_turning_bad: { on: boolean; frames: number };
  goal_reached: { on: boolean };
  stacks_refreshed: { on: boolean; send: AlertStacksMessages };
  /** Each rig's plan for tonight, sent this long before dusk at its site. */
  tonights_plan: { on: boolean; minutes_before_dusk: number };
  /** The address a phone reaches the server at; messages link to it. */
  server_address?: string | null;
}

export interface AlertSettingsResponse {
  settings: AlertSettings;
  /** False on a server started without a registry file. */
  can_save: boolean;
  min_bad_frames: number;
  max_bad_frames: number;
  max_minutes_before_dusk: number;
  /** The ids of the Chatstronomy destinations paired with their Hub. The
   *  credential itself stays on the server. */
  paired: string[];
}

/** What happened when a test message went to one destination. */
export interface AlertDelivery {
  destination: string;
  sent: boolean;
  status?: number;
  error?: string;
}
