// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

export type AlertDestinationKind = "ntfy" | "discord" | "slack" | "webhook" | "chatstronomy";

export type AlertStacksMessages = "each_target" | "summary";

/**
 * One place messages go.
 */
export type AlertDestination = {
  id: string;
  name: string;
  kind: AlertDestinationKind;
  url: string;
  /**
   * An access token, sent as `Authorization: Bearer` to ntfy and to a
   * webhook.
   */
  token?: string | null;
  on: boolean;
};

export type AlertFramesTurningBad = {
  on: boolean;
  /**
   * How many of the newest frames of one filter must all be bad.
   */
  frames: number;
};

export type AlertGoalReached = {
  on: boolean;
};

/**
 * A message when a night's frames have been stacked: once automatic
 * refreshes finish and no frame has arrived for a while.
 */
export type AlertStacksRefreshed = {
  on: boolean;
  send: AlertStacksMessages;
};

/**
 * A message for each rig before dusk at its site: what the rig is planned
 * to shoot tonight.
 */
export type AlertTonightsPlan = {
  on: boolean;
  /**
   * How long before dusk at the rig's site the message is sent.
   */
  minutes_before_dusk: number;
};

/**
 * The alerts settings: where messages go and which alerts are on. Stored
 * in the registry as `alerts`; absent means every alert is off.
 */
export type AlertSettings = {
  destinations: Array<AlertDestination>;
  frames_turning_bad: AlertFramesTurningBad;
  goal_reached: AlertGoalReached;
  stacks_refreshed: AlertStacksRefreshed;
  tonights_plan: AlertTonightsPlan;
  /**
   * The address a phone reaches this server at, such as
   * `https://guard.example.net`. When set, messages link to the target.
   */
  server_address?: string | null;
};

export type AlertSettingsResponse = {
  settings: AlertSettings;
  /**
   * Whether this server keeps settings. A server started without a
   * registry file cannot save them.
   */
  can_save: boolean;
  min_bad_frames: number;
  max_bad_frames: number;
  /**
   * The longest before dusk tonight's plan can be sent, in minutes.
   */
  max_minutes_before_dusk: number;
  /**
   * The ids of the Chatstronomy destinations paired with their Hub.
   */
  paired: Array<string>;
};

/**
 * What happened when a message went to one destination.
 */
export type AlertDelivery = {
  /**
   * The destination's name.
   */
  destination: string;
  sent: boolean;
  /**
   * The HTTP status the destination answered with, when it answered.
   */
  status?: number;
  /**
   * Why the message was not sent. Never the body of the destination's
   * reply, which may echo its address.
   */
  error?: string;
};
