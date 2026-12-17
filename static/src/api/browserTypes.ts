// Shapes the browser keeps for itself, and types it builds from the
// generated ones. Every type the server sends or reads is generated from its
// Rust types; see `src/generated/api/`.

import type { CalibrationFrameSize, CalibrationFrameStretch, CalibrationFrameView } from '../generated/api/calibrations';
import type { GenerationStatus } from '../generated/api/images';
import type { ProcessingSetupsDocument } from '../generated/api/settings';
import type { StackColorRole, StackColorSourceReference } from '../generated/api/stackPreviews';
import type { ExportLayout } from '../generated/api/stacking';
import type { StudioRenderBatchStatus, StudioRenderSize } from '../generated/api/studio';
import type { ExportPlacement, WbppOptions } from '../generated/api/transfer';
import type { DirectorActivationChange, DirectorConnectivity, DirectorRigStatusView } from '../generated/api/planner';
import type {
  CollaborationAwaitingBrowser,
  CollaborationBackgroundReply,
  CollaborationCandidateImages,
  CollaborationCapabilities,
  CollaborationCheckedIn,
  CollaborationConfigured,
  CollaborationImportPreview,
  CollaborationReportInputs,
  CollaborationReportQueued,
  CollaborationReportReview,
  CollaborationTonight,
  CollaborationWorkInput,
  RemoteProjects,
  TransferChanged,
  TransferManifestReply,
  TransferOutputs,
} from '../generated/api/collaboration';

/** What the server is doing for a PSF Studio picture that is not rendered
 *  yet. */
export type GenerationProgress = Pick<StudioRenderBatchStatus, 'stage' | 'detail' | 'percent'>;

/** One preview's status as the poller reads it: the server's status, the
 *  HTTP status a Studio render request is refused with, and how far the
 *  render has got. */
export type PreviewStatus = GenerationStatus & {
  refused?: number;
  progress?: GenerationProgress;
};

/** Where a master comes from: one stack's record, or the library's. */
export type CalibrationMasterSource =
  | { kind: 'mono'; jobId: string; groupIndex: number; artifactRevision: string }
  | { kind: 'color'; jobId: string; artifactRevision: string }
  | { kind: 'library' };

/** A master recorded by one stack. */
export type StackMasterSource = Exclude<CalibrationMasterSource, { kind: 'library' }>;

// Identifies one artifact for the batch generation-status poll. Mirrors the
// query params of getPreviewUrl / getAnnotatedUrl.
export interface ImagePreviewDescriptor {
  imageId: number;
  kind: 'preview' | 'annotated';
  size: 'screen' | 'large' | 'original';
  stretch?: boolean;
  midtone?: number;
  shadow?: number;
  maxStars?: number;
  /**
   * Must match the flag the `<img>` requested. The server keys colour and
   * greyscale renditions separately, so polling without it would report on
   * the wrong artifact.
   */
  color?: boolean;
  /** The copy the `<img>` requested, if any; keyed separately like colour. */
  copy?: string;
}

export interface CalibrationMasterPreviewDescriptor {
  kind: 'calibration_master';
  source: CalibrationMasterSource;
  masterId: string;
  size: 'screen' | 'original';
  midtone?: number;
  shadow?: number;
}

export interface CalibrationFramePreviewDescriptor {
  kind: 'calibration_frame';
  frameUuid: string;
  view: CalibrationFrameView;
  size: CalibrationFrameSize;
  stretch: CalibrationFrameStretch;
}

/** The ratio picture of two flat sessions, later ÷ earlier. */
export interface FlatRatioPreviewDescriptor {
  kind: 'flat_ratio';
  earlier: string;
  later: string;
  stretch: CalibrationFrameStretch;
}

/** A PSF Studio picture rendered on the server: one revision of a document,
 *  or a draft an edit on the web made, at one place of its tree. */
export interface StudioRenderPreviewDescriptor {
  kind: 'studio_render';
  documentId: string;
  /** The revision rendered. Left out for a draft. */
  revision?: number;
  /** The draft rendered, by its hash. */
  draft?: string;
  /** The place rendered, as the server's tree gives it: JSON text. The
   *  final picture when left out. */
  place?: string;
  size: StudioRenderSize;
}

export type PreviewDescriptor =
  | ImagePreviewDescriptor
  | CalibrationMasterPreviewDescriptor
  | CalibrationFramePreviewDescriptor
  | FlatRatioPreviewDescriptor
  | StudioRenderPreviewDescriptor;

/** The choices the export dialog collects for one export. */
export interface ExportChoice {
  layout: ExportLayout;
  /** Also export ungraded (Pending) lights; rejects are never exported. */
  include_pending: boolean;
  /** Export the lights without calibration frames, for calibrating with your own masters. */
  exclude_calibration?: boolean;
  /** How the frames land; for a zip download, `reference` means the scripts alone. */
  placement?: ExportPlacement;
  /** For a referenced export: the folder the runner names frames below, as the server sees it. */
  local_root?: string;
  /** For a referenced export: that same folder as the stacking computer sees it. */
  remote_root?: string;
  /** The settings the runner passes to the stacking program, for its layout. */
  wbpp?: WbppOptions;
}

/** A color preview's stack for each color. */
export type StackColorInputSources = Partial<Record<StackColorRole, StackColorSourceReference>>;

/** A processing setups export file: the setups without the server's defaults. */
export type ProcessingSetupsFile = Pick<ProcessingSetupsDocument, 'schema_version' | 'setups'>;

/** What activation does to one row. */
export type DirectorActivationAction = DirectorActivationChange['action'];
/** How recently a rig called, from server receipt times only. */
export type DirectorConnectivityState = DirectorConnectivity['state'];
/** The planner's identity lists, as their route segments. */
export type DirectorCollection = 'projects' | 'sites' | 'rigs';
/** A sky cutout as the browser receives it. */
export type DirectorCutoutResult =
  | { state: 'ready'; blob: Blob }
  | { state: 'generating' }
  | { state: 'failed'; error: string };
/** Tangent-plane degrees from the view center: east positive, view up positive. */
export type DirectorOffset = [number, number];
/** The fields that say what a rig is doing now. */
export type DirectorRigNowFields = Pick<DirectorRigStatusView, 'rig' | 'catalog_slug' | 'catalog_name' | 'status' | 'status_age_ms' | 'status_stale' | 'connectivity' | 'sync'>;

/** What a collaboration action returns when it does not return the
 *  connection: the ways to connect a server offers, or a browser sign-in
 *  under way. */
export type CollaborationReply = CollaborationCapabilities | CollaborationAwaitingBrowser;

/** What the collaboration work route returns for each operation. */
export interface CollaborationWorkReplies {
  background_status: CollaborationBackgroundReply;
  background_configure: CollaborationBackgroundReply;
  background_run: CollaborationBackgroundReply;
  report_inputs: CollaborationReportInputs;
  transfer_outputs: TransferOutputs;
  prepare_transfer: TransferChanged;
  upload_pending: TransferChanged;
  transfer_control: TransferChanged;
  transfer_policy: { saved: boolean };
  transfer_manifest: TransferManifestReply;
  report_candidates: CollaborationCandidateImages;
  configure: CollaborationConfigured;
  browse: RemoteProjects;
  join: CollaborationTonight;
  tonight: CollaborationTonight;
  preview: CollaborationImportPreview;
  apply: CollaborationImportPreview;
  checkin: CollaborationCheckedIn;
  preview_report: CollaborationReportReview;
  queue_report: CollaborationReportQueued;
}

export type CollaborationOperation = CollaborationWorkInput['operation'];

/** The work route's reply to one operation. */
export type CollaborationWorkReply<O extends CollaborationOperation = CollaborationOperation> = CollaborationWorkReplies[O];

/** The background refresh operations of the work route. */
export type CollaborationBackgroundInput = Extract<
  CollaborationWorkInput,
  { operation: 'background_status' | 'background_configure' | 'background_run' }
>;

/** What a person can do to a transfer job. */
export type TransferAction = Extract<CollaborationWorkInput, { operation: 'transfer_control' }>['action'];

/** What a transfer job sends to the collaboration server. */
export type TransferManifest = TransferManifestReply['transfer_manifest'];
