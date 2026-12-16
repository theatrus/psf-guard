// Types for a catalog's caches, paused jobs, GUIDs, duplicate rows and file organization.

export type OrganizationOperation =
  | { kind: 'merge_targets'; source_target_id: number; destination_target_id: number }
  | {
      kind: 'move_images';
      image_ids: number[];
      destination:
        | { target_id: number }
        | { project_id: number; new_target_name: string }
        | { new_project_name: string; new_target_name: string };
    }
  | {
      kind: 'move_target';
      target_id: number;
      destination: { project_id: number } | { new_project_name: string };
    };

export interface OrganizationPreview {
  fingerprint: string;
  source_project_id: number;
  source_project_name: string;
  source_target_id: number;
  source_target_name: string;
  destination_project_id?: number | null;
  destination_project_name: string;
  destination_target_id?: number | null;
  destination_target_name: string;
  images_moved: number;
  exposure_plans_moved: number;
  exposure_plans_created: number;
  warnings: string[];
  /** Set when a moved target changes Target Scheduler profile. */
  profile_change?: { from_profile_id: string; to_profile_id: string } | null;
  exposure_templates_reused?: number;
  exposure_templates_copied?: number;
  /** Each exposure template of a target that changes profile, and the template its plans use there. */
  exposure_template_changes?: {
    source_template_name: string;
    destination_template_name: string;
    reused: boolean;
  }[];
  /** Set when a Planning plan manages the moved target; the move ends that. */
  planning_panel_id?: string | null;
}

export interface OrganizationResult {
  source_project_id?: number;
  project_id: number;
  target_id: number;
  images_moved: number;
}

export interface OrganizationDestinations {
  /** `state` is the Target Scheduler state: 0 Draft, 1 Active, 2 Inactive, 3 Closed. */
  projects: { id: number; name: string; profile_id: string; state?: number | null }[];
  targets: { id: number; name: string; project_id: number }[];
}

export interface FileCheckResponse {
  images_checked: number;
  files_found: number;
  files_missing: number;
  check_time_ms: number;
}

export interface DirectoryTreeResponse {
  total_files: number;
  unique_filenames: number;
  total_directories: number;
  age_seconds: number;
  build_time_ms: number;
  root_directory: string;
}

export interface CacheRefreshProgress {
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
  /** Started on its own (the cache expired, or the server started), not
   *  by Refresh. */
  automatic?: boolean;
}

/** One Target Scheduler table's rows without a GUID. */
export interface GuidGap { table: string; missing: number; total: number }

/** Rows Target Scheduler's migration left without a GUID, and whether this server can fill them. */
export interface GuidReport { tables: GuidGap[]; missing: number; writable: boolean }

/** What a fill did: rows given a GUID, and the copy taken first (none when nothing was missing). */
export interface GuidFillReport { tables: GuidGap[]; filled: number; backup_path: string | null }

/** A catalogued light, as a renamed-light pair shows it. */
export interface RenamedLight {
  id: number;
  guid: string;
  file_name: string;
  target: string | null;
  /** 0 pending, 1 accepted, 2 rejected. */
  grade: number;
  reject_reason: string | null;
}

/** A light whose file is gone, and the second light an import made of its renamed file. */
/** `copies` are other lights under the kept light's name, whose file is gone
 *  too; `twin_copies` are other lights of the renamed file. A merge removes
 *  them with the twin. */
export interface RenamedPair { kept: RenamedLight; twin: RenamedLight; copies: RenamedLight[]; twin_copies: RenamedLight[]; takes_grade: boolean }

/** A pair the merge leaves alone, and why. */
export interface HeldRenamedPair { kept: RenamedLight; twin: RenamedLight; reason: string }

/** Lights catalogued twice because their file was renamed after it was imported. */
export interface RenamedLightsReport {
  pairs: RenamedPair[];
  held: HeldRenamedPair[];
  writable: boolean;
  /** Image folders missing now; nothing is checked until they are back. */
  missing_folders: string[];
}

/** What a merge did, and the copy taken first (none when there was nothing to merge). */
export interface RenamedLightsMerged { merged: RenamedPair[]; held: HeldRenamedPair[]; backup_path: string | null }

/** One exposure catalogued twice: the light Target Scheduler recorded, which stays,
 *  and the lights an import made of the same file, which a merge removes. */
export interface ImportedCopies { kept: RenamedLight; copies: RenamedLight[]; takes_grade: boolean }

/** A group the merge leaves alone, and why. */
export interface HeldImportedCopies { kept: RenamedLight; copies: RenamedLight[]; reason: string }

/** A project an import created that a merge leaves with no lights; the merge deletes it. */
export interface EmptyImportedProject { id: number; name: string; targets: string[]; exposure_plans: number }

/** An imported project left with no lights that the merge keeps, and why. */
export interface KeptImportedProject { id: number; name: string; reason: string }

/** What merging imported copies would change. `digest` goes back with the merge. */
export interface ImportedCopiesPlan {
  groups: ImportedCopies[];
  held: HeldImportedCopies[];
  projects: EmptyImportedProject[];
  kept_projects: KeptImportedProject[];
  digest: string;
}

export interface ImportedCopiesReport extends ImportedCopiesPlan { writable: boolean }

/** A merge's result, or a new preview when the database changed since the last one. */
export type ImportedCopiesMerge =
  | (ImportedCopiesPlan & { state: 'merged'; backup_path: string | null })
  | { state: 'changed'; preview: ImportedCopiesReport };
