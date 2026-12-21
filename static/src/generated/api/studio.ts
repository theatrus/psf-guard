// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

import type { GenerationState } from './common';

/**
 * What a batch item's request names that the server does not have.
 */
export type Missing = "draft" | "document";

/**
 * Where one picture of a batch stands.
 */
export type StudioRenderBatchStatus = {
  state: GenerationState;
  error?: string;
  stage?: string;
  detail?: string;
  percent?: number;
  /**
   * The HTTP status the status route answers this request with, when it
   * refuses it: 404 for a draft or a document that is not there, 409
   * for a picture whose stacks the server lacks.
   */
  refused?: number;
  missing?: Missing;
};

/**
 * How large a preview is: the most pixels on its long side.
 */
export type StudioRenderSize = "screen" | "large" | "full";

/**
 * One edit of a document that needs no canvas tool.
 */
export type StudioEditCommand =
  | { "command": "set_step_setting", step: string, path: string, value: number | string | boolean, }
  | { "command": "set_step_enabled", step: string, enabled: boolean, }
  | { "command": "set_step_opacity", step: string, opacity: number, }
  | { "command": "set_layer_enabled", layer: string, enabled: boolean, }
  | { "command": "set_layer_opacity", layer: string, opacity: number, }
  | { "command": "set_layer_blend", layer: string, blend: string, }
  | { "command": "add_picture_step", operation: string, step?: string, layer?: string, }
  | { "command": "remove_picture_step", step: string, }
  | { "command": "set_hdr", on: boolean, }
  | { "command": "set_headroom", stops: number, }
  | { "command": "set_knee", knee: number, }
  | { "command": "choose_recipe", name: string, }
  | { "command": "choose_palette", name: string, }
  | { "command": "set_range_mask", of: string, from?: number, to?: number, softness?: number, }
  | { "command": "use_pixel_math_template", step: string, name: string, };

/**
 * What a canvas pane shows: the result up to and including a row.
 */
export type StudioPlace =
  | { "input": { channel: string, after: string | null, } }
  | { "layer": { layer: string, alone: boolean, } }
  | { "layer_edit": { layer: string, after: string | null, } }
  | { "input_result": string }
  | { "mask": string }
  | { "layer_mask": string }
  | "combined"
  | "final";

/**
 * A row of the tree: what a person selects and edits.
 */
export type StudioRow =
  | { "input": string }
  | { "input_stack": string }
  | { "input_step": { channel: string, step: string, } }
  | { "input_group": { band: string, first: string, } }
  | { "layer": string }
  | { "layer_step": { layer: string, step: string, } }
  | { "mask": string }
  | { "layer_mask": string }
  | "combined"
  | "final";

/**
 * Where a request stands, for the status route.
 */
export type StudioRenderStatus = {
  state: GenerationState;
  error?: string;
  /**
   * What the document asks for that the rendered picture does not have,
   * by name. Empty while the picture is not rendered.
   */
  not_drawn: Array<string>;
  /**
   * The tools the server cannot run, each with the reason.
   */
  tools_unavailable: Array<string>;
  /**
   * What the server is doing for the request: `queued`,
   * `waiting_for_channels`, `preparing`, `running_tools` or `rendering`.
   */
  stage?: 'queued' | 'waiting_for_channels' | 'preparing' | 'running_tools' | 'rendering';
  detail?: string;
  percent?: number;
  /**
   * The revision the request renders; none for a draft.
   */
  revision?: number;
  /**
   * The rendered file's key, once it is rendered.
   */
  key?: string;
  width?: number;
  height?: number;
};

/**
 * The file formats the server writes an export in.
 */
export type StudioExportFormat = "tiff" | "tiff32" | "png" | "fits" | "xisf" | "avif" | "jpeg";

/**
 * Where an export stands.
 */
export type StudioExportStatus = {
  format: StudioExportFormat;
  state: GenerationState;
  error?: string;
  /**
   * What the document asks for that the rendered picture does not have,
   * by name. Empty while the picture is not rendered.
   */
  not_drawn: Array<string>;
  /**
   * The tools the server cannot run, each with the reason.
   */
  tools_unavailable: Array<string>;
  /**
   * What the server is doing for the request: `queued`,
   * `waiting_for_channels`, `preparing`, `running_tools` or `rendering`.
   */
  stage?: 'queued' | 'waiting_for_channels' | 'preparing' | 'running_tools' | 'rendering';
  detail?: string;
  percent?: number;
  /**
   * The revision the request renders; none for a draft.
   */
  revision?: number;
  /**
   * The rendered file's key, once it is rendered.
   */
  key?: string;
  width?: number;
  height?: number;
};

/**
 * A file a revision uses, by what it is for.
 */
export type StudioFileUse = {
  /**
   * What the file is for, as PSF Studio words it: `edited` for the file
   * an external editor saved at the Finish junction, and a role of
   * Studio's choosing for a file a layer shows. Any role is kept.
   */
  role: string;
  sha256: string;
  /**
   * The file's name, for a person.
   */
  name?: string;
};

/**
 * A channel stack a document was made from, as the color stack list
 * identifies it.
 */
export type StudioStackFingerprint = {
  filter_name: string;
  /**
   * Whether the stack was made on a comet. The server lists such a
   * stack apart from the target's other stacks of its filter.
   */
  comet?: boolean;
  job_id: string;
  group_index: number;
  artifact_revision: string;
  /**
   * The frame the stack was registered to. Masks, heals and the crop
   * are in its pixels.
   */
  reference_image_id?: number;
  width?: number;
  height?: number;
};

export type StudioRevisionEntry = {
  revision: number;
  saved_at: number;
  saved_by: string;
  /**
   * The computer the revision was saved from, as PSF Studio gives its
   * name.
   */
  saved_from?: string;
  files: Array<StudioFileUse>;
  /**
   * A small image of the picture, when one was saved with it.
   */
  preview?: string;
  /**
   * The SHA-256 of the revision's document text, as the store wrote it.
   * A save or create sent again after its reply was lost is recognized
   * by it. Revisions saved before this was kept have none.
   */
  text_sha256?: string;
};

/**
 * An export saved to the project.
 */
export type StudioDocumentExport = {
  sha256: string;
  /**
   * The revision the export was made from.
   */
  revision: number;
  name: string;
  format: string;
  size: number;
  saved_at: number;
  saved_by: string;
};

/**
 * A document's record.
 */
export type StudioDocumentRecord = {
  id: string;
  name: string;
  project_id: number;
  target_id?: number;
  /**
   * The channel stacks the document was made from.
   */
  stacks: Array<StudioStackFingerprint>;
  /**
   * The color card the document started from, as PSF Guard records it.
   */
  card?: unknown;
  created_at: number;
  created_by: string;
  /**
   * Oldest first. Never empty.
   */
  revisions: Array<StudioRevisionEntry>;
  exports: Array<StudioDocumentExport>;
};

/**
 * A document as a list shows it.
 */
export type StudioDocumentSummary = {
  id: string;
  name: string;
  project_id: number;
  target_id?: number;
  revision: number;
  saved_at: number;
  saved_by: string;
  saved_from?: string;
  preview?: string;
  /**
   * Exports saved to the project, newest first.
   */
  exports: Array<StudioDocumentExport>;
};

/**
 * How much a database's Studio folder holds.
 */
export type StudioHomeUsage = {
  pictures: number;
  /**
   * The revisions kept, over every picture.
   */
  revisions: number;
  exports: number;
  /**
   * The files stored by content: editor files, layer files, exports
   * and previews.
   */
  files: number;
  /**
   * Every file the store keeps in the folder, documents and revisions
   * included. Other files a person keeps in the folder are not counted.
   */
  bytes: number;
};

/**
 * What a running move is doing.
 */
export type StudioHomeMoveStage = "copying" | "removing_old";

/**
 * A move as Settings shows it.
 */
export type StudioHomeMove = {
  /**
   * `running`, `stopped` when a move stopped before the database was
   * switched, or `switched` when the database uses the new folder and
   * old copies remain to remove.
   */
  state: 'running' | 'stopped' | 'switched';
  stage?: StudioHomeMoveStage;
  from: string;
  to: string;
  done_files: number;
  total_files: number;
  done_bytes: number;
  total_bytes: number;
  stop_requested: boolean;
  /**
   * Whether the move can be undone: only before the switch.
   */
  can_undo: boolean;
};

export type StudioHome = {
  /**
   * The folder in use.
   */
  folder: string;
  /**
   * Where the files are when no folder is chosen.
   */
  default_folder: string;
  is_default: boolean;
  usage: StudioHomeUsage;
  /**
   * Why the folder could not be read, when it could not.
   */
  folder_error?: string;
  /**
   * Whether this server lets a person choose another folder.
   */
  can_change: boolean;
  move?: StudioHomeMove;
  /**
   * How the last move ended.
   */
  last_note?: string;
  last_error?: string;
};

/**
 * What a move would do, with whether it can start.
 */
export type StudioHomeMovePreview = {
  /**
   * Whether the new folder's volume has room for the files to copy.
   * `true` when the server cannot read the free space.
   */
  enough_space: boolean;
  from: string;
  to: string;
  /**
   * The pictures in the folder in use.
   */
  pictures: number;
  /**
   * The files the move would copy, and their size.
   */
  files: number;
  bytes: number;
  /**
   * Files the new folder already holds with the same contents, which
   * the move leaves as they are.
   */
  already_there: number;
  /**
   * Files the new folder holds with other contents. The move never
   * overwrites a file, so it does not start while there is one.
   */
  conflicts: number;
  /**
   * The first conflicting files, as paths below the new folder.
   */
  conflicting_files: Array<string>;
  /**
   * The space free where the new folder is, when the server can read it.
   */
  free_bytes: number | null;
};

/**
 * A part of the tree. The parts are on screen in this order, top first.
 */
export type StudioTreeSection = "picture" | "layers" | "masks" | "stars" | "inputs";

/**
 * A control a row has here, by its id in the control schema, with the
 * value it shows.
 */
export type StudioControlValue = {
  id: string;
  value: number | string | boolean | null;
  /**
   * For a choice that offers this row only some of its values, such as
   * a Linear fit's **Fit to**, which offers the inputs of the step's
   * group: the values offered, in the control's order.
   */
  choices?: Array<string>;
};

/**
 * The numbers of a mask by brightness, and what it limits.
 */
export type StudioRangeMask = {
  /**
   * The layer or the step the mask limits: `of` in `set_range_mask`.
   */
  of: string;
  from: number;
  /**
   * `None` selects up to the brightest.
   */
  to: number | null;
  softness: number;
  /**
   * The brightest value From and To take: 1 for an SDR picture, and
   * the picture's peak above white for an HDR one.
   */
  peak: number;
};

/**
 * The picture's own settings.
 */
export type StudioPictureSettings = {
  hdr: boolean;
  /**
   * The headroom in stops; the one HDR starts with while it is off.
   */
  headroom: number;
  hdr_knee: number;
};

/**
 * One canned Pixel math step: its name, and what it does in a few words.
 */
export type StudioPixelMathTemplate = {
  name: string;
  does: string;
};

/**
 * What a person can set on a row here.
 */
export type StudioRowEdit = {
  /**
   * The step the row's controls set.
   */
  step?: string;
  /**
   * The layer the row's opacity and blend set.
   */
  layer?: string;
  /**
   * The step's operation: the key of its controls in the schema.
   */
  operation?: string;
  /**
   * The step's controls that are shown, in order.
   */
  controls: Array<StudioControlValue>;
  /**
   * The opacity of the layer, or of a step that has one.
   */
  opacity?: number;
  /**
   * How the layer blends.
   */
  blend?: string;
  range_mask?: StudioRangeMask;
  /**
   * The picture's settings, on the final picture's row.
   */
  picture?: StudioPictureSettings;
  /**
   * Whether the row's step can be removed here.
   */
  removable: boolean;
  /**
   * The points of a tone curve, each an input and the value it maps
   * to: shown, and edited in PSF Studio.
   */
  curve_points?: Array<[number, number]>;
  /**
   * The canned expressions a Pixel math step can start from, for the
   * inputs the picture has: `name` in `use_pixel_math_template`.
   */
  pixel_math_templates?: Array<StudioPixelMathTemplate>;
  /**
   * What of the row is edited in PSF Studio and not here, in sentences.
   */
  in_studio: Array<string>;
};

/**
 * One row of a picture's tree.
 */
export type StudioTreeRow = {
  /**
   * The row as JSON text: its name among the rows.
   */
  key: string;
  section: StudioTreeSection;
  row: StudioRow;
  /**
   * What the render route's `place` takes to show the row.
   */
  place: StudioPlace;
  name: string;
  words: string;
  /**
   * How far the row is indented under the row it belongs to.
   */
  depth: number;
  /**
   * The input whose group the row is in.
   */
  input?: string;
  /**
   * Whether the row is on: a step that is on, or a layer that is
   * shown. `None` for a row with no switch.
   */
  on?: boolean;
  edit: StudioRowEdit;
  /**
   * What a person should know of the row on this server, such as a
   * tool the server cannot run.
   */
  notes: Array<string>;
};

/**
 * A recipe or a palette the picture's inputs can fill.
 */
export type StudioOffered = {
  name: string;
  help?: string;
  /**
   * What choosing it changes besides the layers, for a recipe that
   * changes steps.
   */
  changes?: string;
  /**
   * Whether the picture uses it now.
   */
  chosen: boolean;
};

/**
 * One change a partial recipe makes, as a sentence.
 */
export type StudioRecipeChange = {
  text: string;
  /**
   * Whether the change removes or replaces something the picture has.
   */
  replaces: boolean;
};

/**
 * A partial recipe the picture can take on this page: one thing added to
 * the picture as it is, or some of its steps changed.
 */
export type StudioOfferedPartial = {
  name: string;
  help: string;
  /**
   * What choosing it changes in this picture, in the order the changes
   * are made. Empty when the picture already has what it adds.
   */
  changes: Array<StudioRecipeChange>;
};

/**
 * Which document a tree is of.
 */
export type StudioPictureSource =
  | { "revision": number }
  | { "draft": string };

/**
 * A picture's tree.
 */
export type StudioPictureTree = {
  id: string;
  name: string;
  project_id: number;
  target_id?: number;
  /**
   * The picture's newest saved revision, who saved it and from where.
   */
  revision: number;
  saved_at: number;
  saved_by: string;
  saved_from?: string;
  /**
   * The document the rows are of.
   */
  source: StudioPictureSource;
  rows: Array<StudioTreeRow>;
  recipes: Array<StudioOffered>;
  /**
   * The partial recipes the picture can take. One that shows stars no
   * tool has taken out yet is left out: PSF Studio adds the tool and
   * runs it, and this page cannot.
   */
  partial_recipes: Array<StudioOfferedPartial>;
  palettes: Array<StudioOffered>;
  /**
   * Why the rows have no notes on the tools, when the server could not
   * look at the picture's stacks.
   */
  stacks_note?: string;
};

/**
 * What `POST /studio-documents/{id}/edit` answers.
 */
export type StudioEditAnswer = {
  /**
   * The draft the commands made: `draft` in the render, tree and save
   * routes.
   */
  draft: string;
  /**
   * The commands as applied: a command that adds a step has the ids it
   * made, so the same commands applied to the same base make this draft
   * again.
   */
  commands: Array<StudioEditCommand>;
  tree: StudioPictureTree;
  /**
   * The keys of the rows that are new or differ from the base's.
   */
  changed: Array<string>;
};
