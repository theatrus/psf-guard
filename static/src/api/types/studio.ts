// The Studio types the server's Rust types cannot describe: a place in a
// picture's tree and the edits the web page sends. The other Studio types
// are generated; see `src/generated/api/studio.ts`.

/** A place of a picture's tree, as the render route reads it. */
export type StudioPlace = string | Record<string, unknown>;

/** One edit of a picture the web page makes. The server refuses any other. */
export type StudioEditCommand =
  | { command: 'set_step_setting'; step: string; path: string; value: number | string | boolean }
  | { command: 'set_step_enabled'; step: string; enabled: boolean }
  | { command: 'set_step_opacity'; step: string; opacity: number }
  | { command: 'set_layer_enabled'; layer: string; enabled: boolean }
  | { command: 'set_layer_opacity'; layer: string; opacity: number }
  | { command: 'set_layer_blend'; layer: string; blend: string }
  | { command: 'add_picture_step'; operation: string; step?: string; layer?: string }
  | { command: 'remove_picture_step'; step: string }
  | { command: 'set_hdr'; on: boolean }
  | { command: 'set_headroom'; stops: number }
  | { command: 'set_knee'; knee: number }
  | { command: 'choose_recipe'; name: string }
  | { command: 'choose_palette'; name: string }
  | { command: 'set_range_mask'; of: string; from?: number; to?: number; softness?: number }
  | { command: 'use_pixel_math_template'; step: string; name: string };
