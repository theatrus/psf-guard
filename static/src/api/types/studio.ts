// Types for PSF Studio pictures stored on the server and the Studio home folder.

import type { GenerationProgress } from './common';
import type { GenerationState } from '../../generated/api/common';

/** Where the server's render of a PSF Studio picture stands. */
export interface StudioRenderStatus extends GenerationProgress {
  state: GenerationState;
  error?: string;
  /** What the document asks for that the rendered picture does not have,
   *  by name, such as "Noise reduction (not run)". */
  not_drawn: string[];
  /** The tools the server cannot run, each with the reason. */
  tools_unavailable: string[];
  revision?: number;
  width?: number;
  height?: number;
}

/** A place of a picture's tree, as the render route reads it. */
export type StudioPlace = string | Record<string, unknown>;

/** A control a row has on the web, by its id in the control schema
 *  (`src/api/stepControls.ts`), with the value it shows. */
export interface StudioControlValue {
  id: string;
  value: number | string | boolean | null;
  /** For a choice that offers this row only some of its values: the
   *  values offered. Left out when the row is offered all of them. */
  choices?: string[];
}

/** The numbers of a mask by brightness, and what it limits. */
export interface StudioRangeMask {
  of: string;
  from: number;
  /** Null selects up to the brightest. */
  to: number | null;
  softness: number;
  /** The brightest value From and To take: 1 for an SDR picture, above 1 for an HDR one. */
  peak: number;
}

/** What a person can set on a row of a picture's tree on the web. */
export interface StudioRowEdit {
  step?: string;
  layer?: string;
  /** The step's operation: the key of its controls in the schema. */
  operation?: string;
  controls: StudioControlValue[];
  opacity?: number;
  blend?: string;
  range_mask?: StudioRangeMask;
  picture?: { hdr: boolean; headroom: number; hdr_knee: number };
  removable: boolean;
  /** A tone curve's points, shown and not edited here. */
  curve_points?: [number, number][];
  /** The canned expressions a Pixel math step can start from, for the
   *  inputs the picture has. */
  pixel_math_templates?: StudioPixelMathTemplate[];
  /** What of the row is edited in PSF Studio, in sentences. */
  in_studio: string[];
}

/** One canned Pixel math step: its name, and what it does in a few words. */
export interface StudioPixelMathTemplate {
  name: string;
  does: string;
}

export type StudioTreeSection = 'picture' | 'layers' | 'masks' | 'inputs' | 'stars';

/** One row of a picture's tree, as the server lists it. */
export interface StudioTreeRow {
  key: string;
  section: StudioTreeSection;
  row: StudioPlace;
  place: StudioPlace;
  name: string;
  words: string;
  depth: number;
  /** The input whose group the row is in. */
  input?: string;
  /** Whether the row's step is on or its layer shown; absent for a row
   *  with no switch. */
  on?: boolean;
  edit: StudioRowEdit;
  notes: string[];
}

export interface StudioOffered {
  name: string;
  help?: string;
  /** What choosing a recipe changes besides the layers, when it changes steps. */
  changes?: string;
  chosen: boolean;
}

/** One change a partial recipe makes to a picture, as a sentence. */
export interface StudioRecipeChange {
  text: string;
  /** Whether the change removes or replaces something the picture has. */
  replaces: boolean;
}

/** A partial recipe: one thing added to the picture as it is, or some of
 *  its steps changed. */
export interface StudioOfferedPartial {
  name: string;
  help: string;
  /** What choosing it changes in this picture, in order. Empty when the
   *  picture already has what it adds. */
  changes: StudioRecipeChange[];
}

/** Which document a tree is of. */
export type StudioPictureSource = { revision: number } | { draft: string };

/** A picture's tree: its rows in the order PSF Studio lists them. */
export interface StudioPictureTree {
  id: string;
  name: string;
  project_id: number;
  target_id?: number;
  /** The newest saved revision. */
  revision: number;
  saved_at: number;
  saved_by: string;
  saved_from?: string;
  source: StudioPictureSource;
  rows: StudioTreeRow[];
  recipes: StudioOffered[];
  partial_recipes: StudioOfferedPartial[];
  palettes: StudioOffered[];
  stacks_note?: string;
}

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

/** What an edit answers: the draft it made and the draft's tree. */
export interface StudioEditAnswer {
  draft: string;
  /** The commands as applied, with the ids a new step was given. */
  commands: StudioEditCommand[];
  tree: StudioPictureTree;
  changed: string[];
}

/** One saved revision of a picture. */
export interface StudioRevisionEntry {
  revision: number;
  saved_at: number;
  saved_by: string;
  saved_from?: string;
}

/** A picture's record, as a save answers it. */
export interface StudioDocumentRecord {
  id: string;
  name: string;
  project_id: number;
  target_id?: number;
  revisions: StudioRevisionEntry[];
}

/** The file formats the server exports a picture in. */
export type StudioExportFormat =
  | 'tiff'
  | 'tiff32'
  | 'png'
  | 'jpeg'
  | 'fits'
  | 'xisf'
  | 'avif';

/** Where an export stands. */
export interface StudioExportStatus extends StudioRenderStatus {
  format: StudioExportFormat;
}

/** An export saved from a PSF Studio document to its project. */
export interface StudioDocumentExport {
  sha256: string;
  /** The document revision the export was made from. */
  revision: number;
  name: string;
  format: string;
  /** Bytes. */
  size: number;
  /** Unix seconds. */
  saved_at: number;
  saved_by: string;
}

/** A PSF Studio document saved to a project, as the list shows it. */
/** How much a database's PSF Studio folder holds. Mirrors `Usage` in
 *  `src/studio_documents.rs`. */
export interface StudioHomeUsage {
  pictures: number;
  revisions: number;
  exports: number;
  /** Files stored by content: editor files, layer files, exports, previews. */
  files: number;
  bytes: number;
}

/** A move of a database's PSF Studio files, running or stopped. */
export interface StudioHomeMove {
  /** `stopped`: before the database was switched, so it can be finished or
   *  undone. `switched`: the database uses the new folder and old copies
   *  remain to remove. */
  state: 'running' | 'stopped' | 'switched';
  stage?: 'copying' | 'removing_old';
  from: string;
  to: string;
  done_files: number;
  total_files: number;
  done_bytes: number;
  total_bytes: number;
  stop_requested: boolean;
  can_undo: boolean;
}

/** `GET /api/db/{db}/studio-home`. */
export interface StudioHome {
  /** The folder in use. */
  folder: string;
  default_folder: string;
  is_default: boolean;
  usage: StudioHomeUsage;
  /** Why the folder could not be read, when it could not. */
  folder_error?: string;
  /** Whether this server allows choosing another folder. */
  can_change: boolean;
  move?: StudioHomeMove;
  last_note?: string;
  last_error?: string;
}

/** `POST /api/db/{db}/studio-home/preview`: what a move would do. */
export interface StudioHomeMovePreview {
  from: string;
  to: string;
  pictures: number;
  /** The files the move would copy, and their size. */
  files: number;
  bytes: number;
  /** Files the new folder already holds with the same contents. */
  already_there: number;
  /** Files the new folder holds with other contents. A move does not start
   *  while there is one. */
  conflicts: number;
  conflicting_files: string[];
  free_bytes: number | null;
  enough_space: boolean;
}

export interface StudioDocumentSummary {
  id: string;
  name: string;
  project_id: number;
  target_id?: number;
  revision: number;
  /** Unix seconds. */
  saved_at: number;
  saved_by: string;
  /** The computer PSF Studio saved the revision from, when it gave one. */
  saved_from?: string;
  /** SHA-256 of a small image of the picture, when one was saved. */
  preview?: string;
  /** Newest first. */
  exports: StudioDocumentExport[];
}
