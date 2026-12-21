// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

export type OrganizationDestination = {
  target_id?: number;
  project_id?: number;
  new_project_name?: string;
  new_target_name?: string;
};

/**
 * Where a moved target goes: an existing project of any profile, or a new
 * project in the target's own profile. Exactly one field is set.
 */
export type TargetMoveDestination = {
  project_id?: number;
  new_project_name?: string;
};

export type OrganizationOperation =
  | { "kind": "merge_targets", source_target_id: number, destination_target_id: number, }
  | { "kind": "move_images", image_ids: Array<number>, destination: OrganizationDestination, }
  | { "kind": "move_target", target_id: number, destination: TargetMoveDestination, };

export type OrganizationProfileChange = {
  from_profile_id: string;
  to_profile_id: string;
};

export type OrganizationTemplateChange = {
  source_template_name: string;
  destination_template_name: string;
  /**
   * True when the destination profile already has a matching template;
   * false when the move copies the source template there.
   */
  reused: boolean;
};

export type OrganizationPreview = {
  fingerprint: string;
  source_project_id: number;
  source_project_name: string;
  source_target_id: number;
  source_target_name: string;
  destination_project_id: number | null;
  destination_project_name: string;
  destination_target_id: number | null;
  destination_target_name: string;
  images_moved: number;
  exposure_plans_moved: number;
  exposure_plans_created: number;
  warnings: Array<string>;
  /**
   * Set when a moved target changes Target Scheduler profile.
   */
  profile_change?: OrganizationProfileChange;
  /**
   * Exposure templates of the destination profile that a moved target's
   * exposure plans will use as they are.
   */
  exposure_templates_reused: number;
  /**
   * Exposure templates copied into the destination profile for a moved
   * target's exposure plans.
   */
  exposure_templates_copied: number;
  /**
   * For a target that changes profile: each exposure template its plans
   * use, and the destination profile's template they will use instead.
   */
  exposure_template_changes?: Array<OrganizationTemplateChange>;
  /**
   * The Planning panel a moved target was activated as, when a plan
   * manages it. The move ends that management.
   */
  planning_panel_id?: string;
};

export type OrganizationResult = {
  /**
   * The project the source target was in before the change.
   */
  source_project_id: number;
  project_id: number;
  target_id: number;
  images_moved: number;
};

export type OrganizationProject = {
  id: number;
  name: string;
  profile_id: string;
  /**
   * Target Scheduler state: 0 Draft, 1 Active, 2 Inactive, 3 Closed.
   */
  state: number | null;
};

export type OrganizationTarget = {
  id: number;
  project_id: number;
  name: string;
};

export type OrganizationDestinations = {
  projects: Array<OrganizationProject>;
  targets: Array<OrganizationTarget>;
};

export type FileCheckResponse = {
  images_checked: number;
  files_found: number;
  files_missing: number;
  check_time_ms: number;
};

export type DirectoryTreeResponse = {
  total_files: number;
  unique_filenames: number;
  total_directories: number;
  age_seconds: number;
  build_time_ms: number;
  root_directory: string;
};

export type CacheRefreshProgress = {
  is_refreshing: boolean;
  stage: string;
  progress_percentage: number;
  elapsed_seconds: number | null;
  directories_total: number;
  directories_processed: number;
  current_directory_name: string | null;
  files_scanned: number;
  projects_total: number;
  projects_processed: number;
  current_project_name: string | null;
  targets_total: number;
  targets_processed: number;
  files_found: number;
  files_missing: number;
  /**
   * Started on its own (the cache expired, or the server started), not
   * by a person's Refresh. False while idle.
   */
  automatic: boolean;
};

/**
 * One table's rows without a GUID, out of all its rows.
 */
export type GuidGap = {
  table: string;
  missing: number;
  total: number;
};

/**
 * What `GET /api/db/{db_id}/guids` reports: each Target Scheduler table's
 * rows without a GUID, and whether this server could fill them.
 */
export type GuidReport = {
  tables: Array<GuidGap>;
  missing: number;
  writable: boolean;
};

/**
 * What `POST /api/db/{db_id}/guids/fill` did: rows given a GUID, per
 * table, and the copy taken first (none when nothing was missing).
 */
export type GuidFillReport = {
  tables: Array<GuidGap>;
  filled: number;
  backup_path: string | null;
};

/**
 * One catalogued light, as a pair shows it.
 */
export type RenamedLight = {
  id: number;
  guid: string;
  file_name: string;
  target: string | null;
  /**
   * `gradingStatus`: 0 pending, 1 accepted, 2 rejected.
   */
  grade: number;
  reject_reason: string | null;
};

/**
 * A light whose file is gone, and the twin an import made of its renamed
 * file.
 */
export type RenamedPair = {
  /**
   * The first light. It keeps its id and guid and takes the twin's file.
   */
  kept: RenamedLight;
  /**
   * The second light, which is removed.
   */
  twin: RenamedLight;
  /**
   * Other copies of the first light: the same file name, their file gone
   * too. A merge of two catalogs that hold the same frames under
   * different guids leaves them, and so does an import of the folder
   * Target Scheduler recorded the frames from. They are removed as well.
   */
  copies: Array<RenamedLight>;
  /**
   * Other copies of the twin, under the renamed file's name, removed too.
   */
  twin_copies: Array<RenamedLight>;
  /**
   * Whether the kept light takes a grade: it had none, and the twin or a
   * copy has one.
   */
  takes_grade: boolean;
};

/**
 * Twins left alone, and why.
 */
export type HeldRenamedPair = {
  kept: RenamedLight;
  twin: RenamedLight;
  reason: string;
};

/**
 * What the check found.
 */
export type RenamedLightsReport = {
  pairs: Array<RenamedPair>;
  held: Array<HeldRenamedPair>;
  /**
   * Whether this server can write the database file.
   */
  writable: boolean;
  /**
   * Image folders that are missing now. A light whose file is in one
   * would look renamed, so nothing is checked until they are back.
   */
  missing_folders: Array<string>;
};

/**
 * What a merge did, and the copy it took first.
 */
export type RenamedLightsMerged = {
  merged: Array<RenamedPair>;
  held: Array<HeldRenamedPair>;
  backup_path: string | null;
};

/**
 * One exposure catalogued more than once: the light Target Scheduler
 * recorded, and the copies an import made of its file.
 */
export type ImportedCopies = {
  /**
   * The light Target Scheduler recorded. It stays as it is.
   */
  kept: RenamedLight;
  /**
   * The lights PSF Guard catalogued from the same file. They are removed.
   */
  copies: Array<RenamedLight>;
  /**
   * Whether the kept light takes a copy's grade: it had none, and a copy
   * has one.
   */
  takes_grade: boolean;
};

/**
 * A group left alone, and why.
 */
export type HeldImportedCopies = {
  kept: RenamedLight;
  copies: Array<RenamedLight>;
  reason: string;
};

/**
 * A project an import created that has no lights left. It is deleted with
 * its targets and their exposure plans.
 */
export type EmptyImportedProject = {
  id: number;
  name: string;
  targets: Array<string>;
  exposure_plans: number;
};

/**
 * A project an import created that has no lights left, kept, and why.
 */
export type KeptImportedProject = {
  id: number;
  name: string;
  reason: string;
};

/**
 * What [`fold`] would do.
 */
export type ImportedCopiesPlan = {
  groups: Array<ImportedCopies>;
  held: Array<HeldImportedCopies>;
  projects: Array<EmptyImportedProject>;
  kept_projects: Array<KeptImportedProject>;
  /**
   * Changes when anything the fold would touch does.
   */
  digest: string;
};

/**
 * What the check found.
 */
export type ImportedCopiesReport = {
  /**
   * Whether this server can write the database file.
   */
  writable: boolean;
  groups: Array<ImportedCopies>;
  held: Array<HeldImportedCopies>;
  projects: Array<EmptyImportedProject>;
  kept_projects: Array<KeptImportedProject>;
  /**
   * Changes when anything the fold would touch does.
   */
  digest: string;
};

/**
 * How a merge ended.
 */
export type ImportedCopiesMerge =
  | { "state": "merged", backup_path: string | null, groups: Array<ImportedCopies>, held: Array<HeldImportedCopies>, projects: Array<EmptyImportedProject>, kept_projects: Array<KeptImportedProject>,
    /**
     * Changes when anything the fold would touch does.
     */
    digest: string, }
  | { "state": "changed", preview: ImportedCopiesReport, };
