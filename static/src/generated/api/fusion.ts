// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

import type { SkyCover } from './settings';

/**
 *The id of a fused project, which never changes.
 */
export type FusedProjectId = string;

/**
 *The id of a fused project's target, which never changes.
 */
export type FusedTargetId = string;

/**
 *The id of a fused stack, which never changes.
 */
export type FusedStackId = string;

/**
 * A project of one rig's catalog. Its GUID identifies it; the names are
 * what they were when it joined, so that it can still be described after
 * its catalog is removed.
 */
export type FusedProjectMember = {
  /**
   * The catalog's id in the registry.
   */
  catalog: string;
  catalog_name: string;
  /**
   * The project's GUID in that catalog.
   */
  project: string;
  project_name: string;
};

/**
 * A target of one member project.
 */
export type FusedTargetMember = {
  catalog: string;
  /**
   * The target's GUID in that catalog.
   */
  target: string;
};

/**
 * One patch of sky the members' targets share.
 */
export type FusedTarget = {
  id: FusedTargetId;
  /**
   * Its row in the catalog of fused projects, whose stacks and pictures
   * are kept as a rig's catalog keeps its own. Never used again.
   */
  number: number;
  name: string;
  /**
   * The panel, in a mosaic.
   */
  panel?: number;
  members: Array<FusedTargetMember>;
};

/**
 * Projects of several catalogs whose stacks are fused.
 */
export type FusedProject = {
  id: FusedProjectId;
  /**
   * Its row in the catalog of fused projects. Never used again.
   */
  number: number;
  name: string;
  /**
   * How much of the sky its stacks cover.
   */
  cover: SkyCover;
  /**
   * Whether its targets are the panels of one mosaic, fused into one
   * stack for each filter.
   */
  mosaic: boolean;
  members: Array<FusedProjectMember>;
  targets: Array<FusedTarget>;
  /**
   * Goes up with every change, so that a page cannot save over a change
   * it has not read.
   */
  revision: number;
};

/**
 * A target of a [`FusedProjectDraft`].
 */
export type FusedTargetDraft = {
  /**
   * The target this changes. Absent for a new one.
   */
  id?: FusedTargetId;
  name: string;
  panel?: number;
  members: Array<FusedTargetMember>;
};

/**
 * A fused project as a person describes it, before it is saved.
 */
export type FusedProjectDraft = {
  name: string;
  cover: SkyCover;
  mosaic: boolean;
  members: Array<FusedProjectMember>;
  targets: Array<FusedTargetDraft>;
};

/**
 * A project that could be fused with another.
 */
export type FusionCandidate = {
  catalog: string;
  catalog_name: string;
  project_id: number;
  /**
   * The project's GUID. A project without one cannot be fused until its
   * database's GUIDs are filled in.
   */
  project?: string;
  project_name: string;
  /**
   * Whether it is the same project as the one asked about, copied to
   * another database.
   */
  same_project: boolean;
  /**
   * How far its nearest target is from one of the project's, in degrees.
   */
  apart_degrees?: number;
  frames: number;
  /**
   * How many of them the project asked about has too. Copies of frames
   * add nothing, so a project with any cannot be fused with it.
   */
  shared_frames: number;
};

/**
 * A project of one catalog, by its row.
 */
export type ProjectChoice = {
  catalog: string;
  project_id: number;
};

/**
 * The projects to fuse, the first of which names the fused project.
 */
export type MatchProjectsRequest = {
  projects: Array<ProjectChoice>;
  /**
   * Their targets are the panels of one mosaic, even if no project is
   * marked as one: a rig that shoots a single panel has no mark.
   */
  mosaic?: boolean;
};

/**
 * A change to a fused project that was read at `revision`.
 */
export type UpdateFusedProjectRequest = {
  revision: number;
  draft: FusedProjectDraft;
};

/**
 * A project's work, under way or waiting its turn.
 */
export type FusionJob = {
  /**
   * Waits for another fused project to finish.
   */
  queued: boolean;
  /**
   * Started by a change to the rigs' stacks, not by a person.
   */
  automatic: boolean;
  doing: string;
  waiting_for?: string;
  stopping: boolean;
};

/**
 * A fused project in a list.
 */
export type FusedProjectSummary = {
  project: FusedProject;
  /**
   * The filters that have a fused stack.
   */
  filters: Array<string>;
  /**
   * The total exposure of every filter's stacks.
   */
  exposure_seconds: number;
  /**
   * A stack to show for it: the newest.
   */
  shown?: FusedStackId;
  /**
   * Whether any filter has new stacks to fuse.
   */
  out_of_date: boolean;
  job?: FusionJob;
};

export type FusedMemberTarget = {
  /**
   * The target's GUID.
   */
  target: string;
  name: string;
};

/**
 * A member project, with its row for links while its catalog is there.
 */
export type FusedMemberView = {
  member: FusedProjectMember;
  project_id?: number;
  /**
   * Why it cannot be read now.
   */
  problem?: string;
  /**
   * Its targets that have frames, for editing the matches.
   */
  targets: Array<FusedMemberTarget>;
};

/**
 * A fused project of chosen projects, with their targets matched.
 */
export type FusionProposal = {
  draft: FusedProjectDraft;
  /**
   * The chosen projects with the targets to choose from.
   */
  members: Array<FusedMemberView>;
};

/**
 * Where a filter's fused stack stands.
 */
export type FusedChannelState = "new" | "current" | "out_of_date" | "kept";

/**
 * What one rig's stack is in a fused stack.
 */
export type FusedSourcePart = {
  camera?: string;
  focal_length_mm?: number;
  scale_arcsec: number;
  nights: Array<string>;
  masters: number;
  /**
   * How much of the fused stack is this stack's, 0 to 1.
   */
  share: number;
  star_width_arcsec?: number;
  /**
   * The part of the fused stack it does not cover, 0 to 1.
   */
  missing: number;
};

/**
 * A rig's stack: one that would be fused now, or one that was.
 */
export type FusedSourceView = {
  catalog: string;
  /**
   * The rig's name now, or when the stack was fused if it is gone.
   */
  catalog_name: string;
  project_name: string;
  target_name: string;
  /**
   * The rows its links open. Absent when the rig, the project or the
   * target is gone, or for a stack of a whole mosaic.
   */
  project_id?: number;
  target_id?: number;
  panel?: number;
  /**
   * The filter's name on that rig.
   */
  filter: string;
  frames: number;
  exposure_seconds: number;
  telescope?: string;
  /**
   * What only a finished fused stack has.
   */
  part?: FusedSourcePart;
};

/**
 * A finished fused stack and what it was made from.
 */
export type FusedStackView = {
  id: FusedStackId;
  created_unix_seconds: number;
  summary: string;
  notes: Array<string>;
  frames: number;
  exposure_seconds: number;
  sources: Array<FusedSourceView>;
};

/**
 * One filter of a target, or of the mosaic.
 */
export type FusedChannelView = {
  target?: FusedTargetId;
  target_name: string;
  filter: string;
  state: FusedChannelState;
  /**
   * What changed since the stack was fused, as sentences.
   */
  changes: Array<string>;
  /**
   * Why the last try failed.
   */
  error?: string;
  stack?: FusedStackView;
  /**
   * The rigs' stacks that would be fused now.
   */
  sources: Array<FusedSourceView>;
};

/**
 * A fused project's page.
 */
export type FusedProjectView = {
  project: FusedProject;
  members: Array<FusedMemberView>;
  channels: Array<FusedChannelView>;
  job?: FusionJob;
  /**
   * Why nothing is fused now: a rig is missing, or the last run stopped
   * before it fused anything.
   */
  error?: string;
};

export type FusedStackUse = {
  id: FusedStackId;
  target_name: string;
  filter: string;
};

/**
 * A fused project that a project's stacks are used in.
 */
export type FusionUse = {
  project: FusedProjectId;
  name: string;
  /**
   * The other rigs in it.
   */
  with: Array<string>;
  out_of_date: boolean;
  /**
   * Its stacks that use the project's, or the frame asked about.
   */
  stacks: Array<FusedStackUse>;
};

/**
 * A project or a target of a catalog that a fused project does not have.
 */
export type LeftOutSource = {
  catalog: string;
  /**
   * The GUID of the project or target in that catalog.
   */
  guid: string;
};

/**
 * The projects and targets that a person leaves out of a fused project on
 * purpose.
 */
export type DismissLeftOutRequest = {
  sources: Array<LeftOutSource>;
};

/**
 * A project that no fused project uses.
 */
export type LeftOutProject = {
  catalog: string;
  catalog_name: string;
  project_id: number;
  /**
   * The project's GUID in that catalog.
   */
  guid: string;
  /**
   * Whether a person left it out of the first fused project on purpose.
   */
  dismissed: boolean;
};

/**
 * A target that a fused project does not have from some of its rigs.
 */
export type LeftOutTarget = {
  name: string;
  /**
   * The rigs it would come from.
   */
  rigs: Array<string>;
  /**
   * The target on each of those rigs.
   */
  sources: Array<LeftOutSource>;
  /**
   * Whether a person left it out on purpose, from each of those rigs.
   */
  dismissed: boolean;
};

/**
 * Projects that belong together, and the fused projects that use them.
 */
export type ProjectsTogether = {
  /**
   * The fused projects that use any of the projects, the one that uses
   * the most of them first.
   */
  fused: Array<FusedProjectSummary>;
  /**
   * The projects with frames that no fused project uses. When there is no
   * fused project, these are the ones to fuse, and there are at least
   * two.
   */
  left_out: Array<LeftOutProject>;
  /**
   * The targets with frames that the first fused project could take from
   * its rigs, and that no fused project here has.
   */
  left_out_targets: Array<LeftOutTarget>;
};
