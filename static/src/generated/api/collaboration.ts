// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

/**
 * A collaboration connection as the browser lists it: its settings, and
 * whether this server can use its credential.
 */
export type CollaborationConnection = {
  binding: CollaborationBinding;
  /**
   * `awaiting_browser` while a browser sign-in is under way.
   */
  status: 'not_connected' | 'registered' | 'disconnected' | 'credential_missing' | 'reauth_required' | 'storage_unavailable' | 'outcome_unknown' | 'awaiting_browser';
};

/**
 * A browser sign-in under way: where to sign in, and for how many seconds
 * that page is good. A poll that finds the sign-in unfinished leaves out
 * both.
 */
export type CollaborationAwaitingBrowser = {
  status: 'awaiting_browser';
  url?: string;
  expires_in?: number;
};

/**
 * Which ways to connect the collaboration server offers.
 */
export type CollaborationCapabilities = {
  signin: boolean;
  pairing: boolean;
};

export type CollaborationCreate = {
  id: string;
  server_url: string;
  name: string;
  allow_loopback_http?: boolean;
};

export type CollaborationActionInput = {
  code?: string | null;
};

export type CollaborationAction = "discover" | "pair" | "signin" | "poll" | "cancel" | "disconnect" | "validate";

export type CollaborationBinding = {
  id: string;
  rig_id: string;
  base_url: string;
  name: string;
  allow_loopback_http: boolean;
  agent_id: string | null;
  state: CollaborationConnectionState;
  settings?: CollaborationSettings | null;
  background?: CollaborationBackgroundPolicy | null;
};

export type CollaborationConnectionState = "new" | "outcome_unknown" | "registered" | "rejected" | "disabled";

/**
 * Explicit permission to refresh these projects on this rig's catalog.
 * It never enrolls an agent, joins a remote project or starts equipment.
 */
export type CollaborationBackgroundPolicy = {
  enabled: boolean;
  catalog_id: string;
  project_ids: Array<string>;
  interval_minutes: number;
  activate: boolean;
  automatic_reports?: boolean;
};

export type CollaborationImportAction = "create" | "update" | "unchanged";

export type CollaborationImportChanges = {
  import_id: string;
  project_id: string;
  rig_id: string;
  action: CollaborationImportAction;
  expected_revision: number;
  review_digest: string;
  /**
   * Imported snapshots and draft intent never activate a rig.
   */
  acquisition_enabled: boolean;
  /**
   * The name of the plan that left this remote project, when importing
   * links that plan to it again rather than creating one. The plan keeps
   * its framing, objectives and recipes.
   */
  rejoins: string | null;
};

export type CollaborationQueuedReport = {
  id: string;
  import_id: string;
  panel_index: number;
  filter: string;
  integration_ms: number;
  /**
   * The report as the collaboration server receives it.
   */
  payload: unknown;
  captures: Array<string>;
  images: Array<string>;
  created_at_ms: number;
  recorded: ContributionRecorded | null;
  acknowledged_at_ms: number | null;
};

/**
 * Whether a connection sends finished frames on its own, and from which
 * catalog.
 */
export type TransferPolicy = {
  connection_id: string;
  catalog_id: string;
  automatic: boolean;
  /**
   * `raw` sends the frames; `psf_guard` sends a PSF Guard stack of them.
   */
  mode: 'raw' | 'psf_guard';
};

export type TransferState = "preparing" | "review" | "queued" | "uploading" | "paused" | "retry" | "needs_review" | "complete" | "cancelled";

export type CollaborationSettings = {
  binning: number;
  colour: boolean;
  hours_per_night: number;
  filters: { [key in string]: CollaborationFilterSetup };
  /**
   * Only current activity; no target names or coordinates are disclosed.
   */
  share_status: boolean;
};

export type CollaborationFilterSetup = {
  exposure_seconds: number;
  bandpass_nm: number | null;
};

export type CollaborationNight = {
  night: string;
  moon: number;
  moon_up: number;
};

export type RemoteSource = {
  base_url: string;
  agent_id: string;
};

/**
 * A proposed visit, not a Program, Allocation, reservation or dispatch permit.
 */
export type RemoteShare = {
  task_id: string;
  project_id: string;
  name: string | null;
  version: number;
  state: RemoteShareState;
  kind: RemoteProjectKind;
  region: RemoteRegion;
  cells: Array<RemoteCell>;
  geometry_digest: string;
  panel_order: Array<number>;
  assigned_night: string | null;
  requirements: RemoteRequirements | null;
  review_reasons: Array<RemoteReviewReason>;
  /**
   * Empty until accepted, current-night work has complete requirements.
   */
  demands: Array<RemotePanelDemand>;
};

export type RemoteProject = {
  project_id: string;
  name: string;
  kind: RemoteProjectKind;
  region: RemoteRegion;
  requirements: RemoteRequirements;
  goals_hours: { [key in string]: number | null };
  collected_hours: { [key in string]: number | null };
  joined: boolean;
  compatible: boolean | null;
  compatibility_certain: boolean | null;
};

export type RemoteRequirements = {
  min_focal_length_mm: number | null;
  max_focal_length_mm: number | null;
  min_scale_arcsec: number | null;
  max_scale_arcsec: number | null;
  accept_colour: boolean;
  accept_osc_rgb: boolean;
  accept_osc_narrowband: boolean;
  max_bortle: number | null;
  colour_max_moon: number | null;
  max_hfr_arcsec: number | null;
  max_guide_rms_arcsec: number | null;
  min_exposure_ms: number | null;
  max_exposure_ms: number | null;
  filters_nm: { [key in string]: number | null };
  max_moon_illumination: number | null;
  min_moon_separation_degrees: number | null;
  min_altitude_degrees: number | null;
  require_calibrated: boolean;
  min_frames_per_visit: number | null;
  /**
   * Explicit unreadable limits cannot silently become unrestricted work.
   */
  unresolved_fields: Array<string>;
};

export type RemoteRegion = {
  icrs_ra_mas: number;
  icrs_dec_mas: number;
  width_mas: number;
  height_mas: number;
  position_angle_mas: number;
};

export type RemoteCell = {
  index: number;
  row: number;
  column: number;
  region: RemoteRegion;
};

export type RemoteProjectKind = "single" | "mosaic" | {
  "unknown": string;
};

export type RemoteShareState = "offered" | "accepted" | "declined" | "complete" | "superseded" | {
  "unknown": string;
};

export type RemoteReviewReason = "not_accepted" | "unknown_kind" | "wrong_night" | "missing_requirements" | "unresolved_requirements" | "empty_share" | "missing_visit" | "below_minimum_visit" | "exposure_outside_requirements" | "filter_outside_requirements";

export type RemotePanelDemand = {
  panel_index: number;
  filter: string;
  exposure_ms: number;
  requested_frames: number;
  /**
   * The collaboration server's data bands delivered through the physical
   * `filter`. Left out when there are none.
   */
  channels?: Array<string>;
};

export type CollaborationPreparedImport = {
  source: RemoteSource;
  night: string;
  share: RemoteShare;
  import_id: string;
  project_id: string;
  digest: string;
};

export type ContributionReport = {
  project: string;
  task: string;
  night: string;
  filterName: string;
  channels?: Array<string>;
  panel: string;
  frames: number;
  seconds: number;
  exposure: number;
  footprint: MeasuredFootprint;
  scale: number | null;
  focalLength: number | null;
  hfr: number | null;
  guideRms: number | null;
  moonIllumination: number | null;
  moonSeparation: number | null;
  calibrated: boolean;
  bandpass: number | null;
  colour: boolean;
};

export type MeasuredFootprint = {
  ra: number;
  dec: number;
  width: number;
  height: number;
  rotation: number;
};

export type ContributionRecorded = {
  id: string;
  accepted: boolean;
  duplicate: boolean;
  verdict: ContributionVerdict;
};

export type ContributionVerdict = {
  accepted: boolean;
  reasons: Array<string>;
  unverified: Array<string>;
  summary: string | null;
  overriddenBy: string | null;
  overrideReason: string | null;
};

export type CollaborationWorkInput =
  | { "operation": "background_status", }
  | { "operation": "background_configure", expected: CollaborationBackgroundPolicy | null, policy: CollaborationBackgroundPolicy | null, }
  | { "operation": "background_run", }
  | { "operation": "report_inputs", }
  | { "operation": "transfer_outputs", selection: ContributionSelection, }
  | { "operation": "prepare_transfer", request: TransferRequest, }
  | { "operation": "upload_pending", request: TransferRequest, }
  | { "operation": "transfer_control", id: string, revision: number, action: 'approve' | 'pause' | 'resume' | 'retry' | 'cancel', }
  | { "operation": "transfer_policy", automatic: boolean, mode: 'raw' | 'psf_guard', }
  | { "operation": "transfer_manifest", id: string, revision: number, }
  | { "operation": "report_candidates", import_id: string, catalog: string, observing_night?: string | null, }
  | { "operation": "configure", settings: CollaborationSettings, }
  | { "operation": "browse", }
  | { "operation": "join", project: string, night?: CollaborationNight | null, observing_date?: string | null, }
  | { "operation": "tonight", night?: CollaborationNight | null, observing_date?: string | null, }
  | { "operation": "preview", task: string, night: CollaborationNight, }
  | { "operation": "apply", task: string, night: CollaborationNight, review_digest: string, }
  | { "operation": "checkin", }
  | { "operation": "preview_report", selection: ContributionSelection, }
  | { "operation": "queue_report", selection: ContributionSelection, review_digest: string, };

/**
 * `{"binding": …}`: the connection with the settings just saved.
 */
export type CollaborationConfigured = {
  binding: CollaborationBinding;
};

/**
 * Tonight's shares from a collaboration server. `night` is the night as
 * the browser sent it, in place of the date the server sent back.
 */
export type CollaborationTonight = {
  schema_version: number;
  source: RemoteSource;
  shares: Array<RemoteShare>;
  night: CollaborationNight;
};

/**
 * What importing a share would change, and the share itself.
 */
export type CollaborationImportPreview = {
  preview: CollaborationImportChanges;
  plan: CollaborationPreparedImport;
};

/**
 * What a check-in delivered. `receipts` is left out when there was
 * nothing to deliver.
 */
export type CollaborationCheckedIn = {
  delivered: number;
  accepted: number;
  rejected: number;
  receipts: Array<CollaborationQueuedReport> | null;
};

export type RemoteProjects = {
  schema_version: number;
  source: RemoteSource;
  projects: Array<RemoteProject>;
};

/**
 * Where the browser chooses what a contribution report covers.
 */
export type CollaborationReportInputs = {
  catalogs: Array<CollaborationReportCatalog>;
  imports: Array<CollaborationReportImport>;
};

/**
 * A catalog a contribution report can draw its frames from.
 */
export type CollaborationReportCatalog = {
  id: string;
  name: string;
};

/**
 * An imported share a contribution report can answer.
 */
export type CollaborationReportImport = {
  id: string;
  name: string | null;
  night: string;
  panels: Array<number>;
};

export type CollaborationCandidateImages = {
  images: Array<CollaborationCandidateImage>;
};

/**
 * An accepted frame of the night that a contribution report could
 * include, with the panel of the share it matches.
 */
export type CollaborationCandidateImage = {
  guid: string;
  filter: string;
  captured_at: number;
  target: string;
  file: string;
  panel: number | null;
  source_digest: string | null;
};

export type CollaborationAutomaticReports = {
  queued: number;
  delivered: number;
  accepted: number;
  rejected: number;
  held: number;
  deferred: boolean;
};

/**
 * A contribution report and the frames it covers, for review.
 */
export type CollaborationReportReview = {
  report: ContributionReport;
  image_guids: Array<string>;
  review_digest: string;
};

/**
 * A reviewed contribution report, queued for the next check-in.
 */
export type CollaborationReportQueued = {
  queued: CollaborationQueuedReport;
  report: ContributionReport;
  review_digest: string;
};

export type ContributionSelection = {
  import_id: string;
  catalog: string;
  panel: number;
  image_guids: Array<string>;
  source_digest?: string | null;
  observing_night?: string | null;
};

export type TransferRequest = {
  selection: ContributionSelection;
  output?: TransferOutputKey | null;
  confirm_wbpp_membership?: boolean;
  automatic?: boolean;
  upload_pending?: boolean;
  attempt?: string | null;
  source_versions?: { [key in string]: string };
};

export type TransferOutputKey = {
  job_id: string;
  group_index: number;
  revision: string;
};

/**
 * `{"outputs": …}`: the stacks a transfer of a selection can send.
 */
export type TransferOutputs = {
  outputs: Array<TransferOutput>;
};

/**
 * A stack of the selection's target and filter that a transfer can send
 * in place of the raw frames.
 */
export type TransferOutput = {
  job_id: string;
  group_index: number;
  revision: string;
  label: string;
  /**
   * Made by the external stacking program, which records no list of the
   * frames it integrated.
   */
  wbpp: boolean;
  /**
   * Integrates exactly the selected frames that were accepted.
   */
  matches_selection: boolean;
};

/**
 * A transfer job as the browser shows it, with its progress.
 */
export type TransferJob = {
  id: string;
  connection_id: string;
  revision: number;
  state: TransferState;
  /**
   * The catalog the request selected frames from.
   */
  catalog: string;
  label: string;
  total_files: number;
  completed_files: number;
  total_bytes: number;
  completed_bytes: number;
  current_file: string;
  sent_bytes: number;
  error: string | null;
  next_attempt_ms: number;
  warnings: Array<string> | null;
  /**
   * Always empty here: the manifest has a route of its own.
   */
  manifest: null | null;
  automatic: boolean;
};

/**
 * The transfer jobs and each connection's transfer policy. A server that
 * runs no Director service lists no jobs and leaves out the policies.
 *
 * The jobs are the summaries the meta store keeps, which have the fields of
 * [`TransferView`].
 */
export type TransferActivity = {
  jobs: Array<TransferJob>;
  policies?: Array<TransferPolicy>;
};

/**
 * `{"transfer": …}`: the job a start or a control changed.
 */
export type TransferChanged = {
  transfer: TransferJob;
};

/**
 * `{"transfer_manifest": …}`: what a transfer job sends.
 *
 * The manifest is what the collaboration server receives. The browser
 * shows its files; the rest is listed as `unknown`.
 */
export type TransferManifestReply = {
  transfer_manifest: { version: number; task: string; night: string | null; panel: number; files: Array<{ kind: string; source: { path: string; bytes: number } }>; [key: string]: unknown };
};

/**
 * A connection's background work as the browser shows it.
 */
export type CollaborationBackgroundReply = {
  policy: CollaborationBackgroundPolicy | null;
  status: CollaborationBackgroundStatus;
  catalogs: Array<CollaborationBackgroundCatalog>;
  projects: Array<CollaborationBackgroundProject>;
  connection_status: 'not_connected' | 'registered' | 'disconnected' | 'credential_missing' | 'reauth_required' | 'storage_unavailable' | 'outcome_unknown';
};

export type CollaborationBackgroundStatus = {
  running: boolean;
  last_started_ms: number | null;
  last_success_ms: number | null;
  next_run_ms: number | null;
  last_error: string | null;
  result: CollaborationPullResult | null;
  reports: CollaborationAutomaticReports | null;
  report_error: string | null;
  rejected_reports: Array<CollaborationRejectedReport>;
};

export type CollaborationPullResult = {
  night: string;
  imported: number;
  unchanged: number;
  activated: number;
  held: Array<string>;
};

export type CollaborationRejectedReport = {
  id: string;
  night: string;
  panel: number;
  filter: string;
  reasons: Array<string>;
  summary: string | null;
};

/**
 * A catalog of the connection's rig.
 */
export type CollaborationBackgroundCatalog = {
  id: string;
  slug: string;
  name: string;
};

/**
 * A collaboration project and the Director project it imports into.
 */
export type CollaborationBackgroundProject = {
  id: string;
  name: string;
  project_id: string;
};

export type CollaborationVisit = {
  import_id: string;
  source_digest: string;
};

/**
 * `{"imports": …}`: the shares imported into a Director project.
 */
export type CollaborationActivationContext = {
  imports: Array<CollaborationProjectImport>;
};

/**
 * A share imported into a Director project, as the project's page lists
 * it.
 */
export type CollaborationProjectImport = {
  import_id: string;
  rig_id: string;
  rig_name: string | null;
  source_digest: string;
  night: string;
  task_id: string;
  version: number;
  demands: Array<RemotePanelDemand>;
};

export type DirectorCollaborationLeft = {
  "state": "left";
  name: string;
  collaboration: DirectorPlanCollaboration;
  /**
   * Open assignments ended in the rig databases.
   */
  assignments_ended: number;
  /**
   * Linked databases whose assignments could not be ended.
   */
  warnings: Array<string>;
  coordinator: DirectorCoordinatorOutcome;
};

export type DirectorCollaborationLeave = {
  name: string;
  /**
   * `None` for a plan of its own.
   */
  collaboration: DirectorPlanCollaboration | null;
  /**
   * Linked databases leaving cannot reach: their assignments stay open.
   */
  warnings: Array<string>;
  /**
   * Why the plan cannot leave, or `None` when it can.
   */
  refusal: string | null;
};

/**
 * The collaboration a plan came from, as the leave and delete dialogs
 * show it.
 */
export type DirectorPlanCollaboration = {
  /**
   * The collaboration server's host, such as `collab.example.com`.
   */
  host: string;
  base_url: string;
  remote_project_id: string;
  remote_project_name: string | null;
  /**
   * Nightly assignments imported for the plan.
   */
  imports: number;
  /**
   * Reports not yet acknowledged by the coordinator.
   */
  unsent_reports: number;
  /**
   * Reports the coordinator acknowledged.
   */
  sent_reports: number;
  /**
   * Frames queued for or sent in a report.
   */
  reported_frames: number;
  /**
   * File transfers for the imports that have not finished.
   */
  transfers: number;
  /**
   * Connections whose nightly intake lists the remote project.
   */
  nightly_intake: Array<string>;
  /**
   * Assignments still open in the rig databases.
   */
  open_assignments: number;
  /**
   * Every task's rig has a registered connection with a saved sign-in,
   * so leaving can decline the tasks at the coordinator.
   */
  coordinator_reachable: boolean;
  /**
   * Rigs signed in to the coordinator, whose tasks leaving declines.
   */
  signed_in: Array<string>;
  /**
   * Rigs that are not, whose tasks the person must decline there.
   */
  not_signed_in: Array<string>;
};

/**
 * What telling the coordinator did.
 */
export type DirectorCoordinatorOutcome = {
  /**
   * The collaboration server's host.
   */
  host: string;
  /**
   * Tasks there were to decline.
   */
  tasks: number;
  /**
   * Tasks the coordinator declined.
   */
  declined: Array<string>;
  /**
   * Why a task could not be declined, one sentence each.
   */
  problems: Array<string>;
};
