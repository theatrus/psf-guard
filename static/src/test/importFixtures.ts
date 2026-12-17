// Import results for tests, with every field the server sends.

import type { CalibrationImportOutcome, ImportJobProgress, ImportOutcome } from '../api/types';

/** A calibration count of nothing, with `overrides` applied. */
export function calibrationOutcome(
  overrides: Partial<CalibrationImportOutcome> = {},
): CalibrationImportOutcome {
  return {
    imported: 0,
    updated: 0,
    skipped_existing: 0,
    twins: 0,
    bias: 0,
    dark: 0,
    dark_flat: 0,
    flat: 0,
    ...overrides,
  };
}

/** An import that found nothing, with `overrides` applied. */
export function importOutcome(overrides: Partial<ImportOutcome> = {}): ImportOutcome {
  return {
    scanned: 0,
    unreadable: 0,
    non_light: 0,
    skipped_processed: 0,
    skipped_stacks: 0,
    wbpp_masters: [],
    wbpp_other_versions: 0,
    derivatives: {
      paired: 0,
      already_recorded: 0,
      superseded: 0,
      ambiguous: 0,
      unmatched: 0,
      ambiguous_examples: [],
    },
    calibrated_lights: 0,
    raw_adopted: 0,
    renamed: 0,
    skipped_out_of_scope: 0,
    calibration: calibrationOutcome(),
    skipped_existing: 0,
    skipped_other_rig: 0,
    other_rigs: [],
    scan_rules: { files_skipped: 0, folders_skipped: 0, ignored_folders: 0 },
    skipped_by_filter: 0,
    left_out: [],
    new_targets: 'ask',
    skipped_unmatched: 0,
    unmatched: [],
    skipped_unplanned: 0,
    unplanned: [],
    plans_raised: 0,
    imported: 0,
    attached: 0,
    projects_created: 0,
    targets_created: 0,
    templates_created: 0,
    templates_reused: 0,
    plans_created: 0,
    profile_id: '',
    dry_run: false,
    project_summaries: [],
    attach_summaries: [],
    created_target_ids: [],
    attached_target_ids: [],
    ...overrides,
  };
}

/** An import job that has not run, with `overrides` applied. */
export function importJob(overrides: Partial<ImportJobProgress> = {}): ImportJobProgress {
  return {
    running: false,
    preview: false,
    stage: '',
    image_dirs: [],
    total_files: 0,
    scanned_files: 0,
    outcome: null,
    started_at: null,
    finished_at: null,
    error: null,
    trigger: '',
    prefiltered: 0,
    ...overrides,
  };
}
