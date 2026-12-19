//! Commands that move, restore and remove rejected frames.

use super::*;
use crate::cli::{
    FilterRejectedArgs, MoveRejectsArgs, RemoveRejectsArgs, RestoreRejectsArgs, RestoreRemovedArgs,
};

/// Runs `psf-guard move-rejects`.
pub(super) fn run_move_rejects(args: MoveRejectsArgs) -> Result<()> {
    let MoveRejectsArgs {
        db,
        dry_run,
        reject_segment,
        reject_depth,
        sidecar_exts,
        registry,
        project,
        target,
        verbose,
        calibration,
    } = args;
    use psf_guard_core::db_registry::DbRegistry;
    use psf_guard_frames::commands::reject_archive::{
        ensure_archive_schema, move_rejects, require_target_scheduler_guid, resolve_config,
        MoveRejectsOptions,
    };
    use std::path::PathBuf;

    let registry_path = match registry {
        Some(p) => PathBuf::from(p),
        None => DbRegistry::default_path().context("resolving default registry path")?,
    };
    let db_registry = DbRegistry::load_or_init(&registry_path)
        .with_context(|| format!("loading registry at {}", registry_path.display()))?;
    let entry = db_registry
                .find(&db)
                .ok_or_else(|| anyhow::anyhow!(
                    "No database with slug '{}' in {} (use `psf-guard server` once to register, or hand-edit the file).",
                    db,
                    registry_path.display(),
                ))?;
    if entry.image_dirs.is_empty() {
        return Err(anyhow::anyhow!(
            "Database '{}' has no image_dirs configured in the registry; \
                     archiving needs to know where to search for files.",
            db
        ));
    }

    let conn = Connection::open(&entry.db_path)
        .with_context(|| format!("opening database at {}", entry.db_path))?;
    if calibration {
        use psf_guard_frames::commands::calibration_archive::{
            ensure_schema, move_kept_out, MoveOptions,
        };
        if !dry_run {
            ensure_schema(&conn)?;
        }
        let options = MoveOptions {
            config: resolve_config(
                entry.reject_archive.as_ref(),
                reject_segment.as_deref(),
                reject_depth,
                sidecar_exts.as_deref(),
            )?,
            dry_run,
            source_db_slug: entry.id.clone(),
            verbose,
        };
        let summary = move_kept_out(&conn, &entry.image_dirs, &options)?;
        println!(
            "\nCalibration archive {}: planned={}, archived={}, already_archived={}, not_found={}, outside_folders={}, occupied={}, errors={}",
            if dry_run { "(dry-run)" } else { "(live)" },
            summary.planned,
            summary.archived,
            summary.already_archived,
            summary.not_found_on_disk,
            summary.outside_folders,
            summary.occupied,
            summary.errors,
        );
        return Ok(());
    }
    require_target_scheduler_guid(&conn)?;
    // Dry-run must not write to the DB — defer table creation to live
    // runs. move_rejects tolerates a missing table in dry-run mode.
    if !dry_run {
        ensure_archive_schema(&conn)?;
    }

    let resolved = resolve_config(
        entry.reject_archive.as_ref(),
        reject_segment.as_deref(),
        reject_depth,
        sidecar_exts.as_deref(),
    )?;

    let options = MoveRejectsOptions {
        config: resolved,
        project_filter: project,
        target_filter: target,
        dry_run,
        source_db_slug: entry.id.clone(),
        verbose,
    };

    let summary = move_rejects(&conn, &entry.image_dirs, &options)?;
    println!(
                "\nReject archive {}: planned={}, archived={}, already_archived={}, missing_archive={}, not_found={}, errors={}, copies_moved={}, copies_left={}",
                if dry_run { "(dry-run)" } else { "(live)" },
                summary.planned,
                summary.archived,
                summary.already_archived,
                summary.missing_archive,
                summary.not_found_on_disk,
                summary.errors,
                summary.copies_moved,
                summary.copies_left,
            );
    Ok(())
}

/// Runs `psf-guard restore-rejects`.
pub(super) fn run_restore_rejects(args: RestoreRejectsArgs) -> Result<()> {
    let RestoreRejectsArgs {
        db,
        all,
        image_id,
        guid,
        dry_run,
        registry,
        verbose,
        calibration,
    } = args;
    use psf_guard_core::db_registry::DbRegistry;
    use psf_guard_frames::commands::reject_archive::{
        require_target_scheduler_guid, restore_rejects, RestoreRejectsOptions,
    };
    use std::path::PathBuf;

    let registry_path = match registry {
        Some(p) => PathBuf::from(p),
        None => DbRegistry::default_path().context("resolving default registry path")?,
    };
    let db_registry = DbRegistry::load_or_init(&registry_path)
        .with_context(|| format!("loading registry at {}", registry_path.display()))?;
    let entry = db_registry
                .find(&db)
                .ok_or_else(|| anyhow::anyhow!(
                    "No database with slug '{}' in {} (use `psf-guard server` once to register, or hand-edit the file).",
                    db,
                    registry_path.display(),
                ))?;

    let conn = Connection::open(&entry.db_path)
        .with_context(|| format!("opening database at {}", entry.db_path))?;
    if calibration {
        use psf_guard_frames::commands::calibration_archive::{restore, RestoreOptions};
        let summary = restore(
            &conn,
            &RestoreOptions {
                restore_all: all,
                dry_run,
            },
        )?;
        println!(
            "\nRestore calibration {}: planned={}, restored={} (with_suffix={}), skipped_still_kept_out={}, missing_archive={}, errors={}",
            if dry_run { "(dry-run)" } else { "(live)" },
            summary.planned,
            summary.restored,
            summary.restored_with_suffix,
            summary.skipped_still_kept_out,
            summary.missing_archive,
            summary.errors,
        );
        return Ok(());
    }
    require_target_scheduler_guid(&conn)?;

    let options = RestoreRejectsOptions {
        restore_all: all,
        image_id_filter: image_id,
        guid_filter: guid,
        dry_run,
        verbose,
    };

    let summary = restore_rejects(&conn, &options)?;
    println!(
                "\nRestore rejects {}: planned={}, restored={} (with_suffix={}), skipped_still_rejected={}, missing_archive={}, errors={}, copies_restored={}",
                if dry_run { "(dry-run)" } else { "(live)" },
                summary.planned,
                summary.restored,
                summary.restored_with_suffix,
                summary.skipped_still_rejected,
                summary.missing_archive,
                summary.errors,
                summary.copies_restored,
            );
    Ok(())
}

/// Runs `psf-guard remove-rejects`.
pub(super) fn run_remove_rejects(args: RemoveRejectsArgs) -> Result<()> {
    let RemoveRejectsArgs {
        db,
        days,
        retention_days,
        project_id,
        target_id,
        apply,
        cache_dir,
        registry,
    } = args;
    use psf_guard_frames::commands::reject_removal::{self, PlanOptions, Scope};
    let (registry_path, entry) = removal_entry(registry, &db)?;
    let conn = Connection::open(&entry.db_path)
        .with_context(|| format!("opening database at {}", entry.db_path))?;
    let protected = reported_image_guids(&registry_path)?;
    let now = chrono::Utc::now().timestamp();
    let options = PlanOptions {
        scope: Scope {
            project_id,
            target_id,
        },
        min_age_days: days,
        now,
        protected_guids: &protected,
    };
    let plan = reject_removal::plan(&conn, &entry.image_dirs, &options)?;
    for frame in &plan.frames {
        println!(
            "REMOVE  #{} {} {}",
            frame.image_id,
            frame.target_name,
            frame.file_name.as_deref().unwrap_or("(no file name)")
        );
        for file in &frame.files {
            println!("        {:?} {}", file.kind, file.path.display());
        }
    }
    for skipped in &plan.skipped {
        println!(
            "KEEP    #{} {} {}: {}",
            skipped.image_id,
            skipped.target_name,
            skipped.file_name.as_deref().unwrap_or(""),
            skipped.reason
        );
    }
    println!(
                "\n{} frame(s) to remove ({:.1} MB, {} without files), {} kept, {} rejected less than {} day(s) ago",
                plan.frames.len(),
                plan.bytes as f64 / 1_048_576.0,
                plan.without_files,
                plan.skipped.len(),
                plan.waiting,
                days
            );
    if !apply {
        println!("Preview only; run again with --apply to remove them.");
        return Ok(());
    }
    let report = reject_removal::apply(
        &conn,
        &entry.image_dirs,
        &options,
        &plan.digest,
        retention_days,
    )?;
    for failed in &report.failed {
        println!(
            "FAILED  #{} {}: {}",
            failed.image_id, failed.target_name, failed.reason
        );
    }
    let caches = std::path::Path::new(&cache_dir).join(&entry.id);
    let forgotten = reject_removal::forget_image_caches(&caches, &report.removed);
    if forgotten > 0 {
        println!(
            "Deleted {forgotten} cache file(s) under {}.",
            caches.display()
        );
    }
    println!(
        "Removed {} frame(s) in batch {}; {} file(s), {:.1} MB in the trash until {}.",
        report.removed.len(),
        report.batch_id,
        report.files_moved,
        report.bytes as f64 / 1_048_576.0,
        chrono::DateTime::from_timestamp(report.trash_until, 0)
            .map(|at| at.format("%Y-%m-%d").to_string())
            .unwrap_or_default()
    );
    Ok(())
}

/// Runs `psf-guard restore-removed`.
pub(super) fn run_restore_removed(args: RestoreRemovedArgs) -> Result<()> {
    let RestoreRemovedArgs {
        db,
        batch,
        guid,
        cache_dir,
        registry,
    } = args;
    use psf_guard_frames::commands::reject_removal::{self, RestoreSelection};
    if batch.is_none() && guid.is_empty() {
        anyhow::bail!("Give a --batch or at least one --guid to restore.");
    }
    let (_, entry) = removal_entry(registry, &db)?;
    let conn = Connection::open(&entry.db_path)
        .with_context(|| format!("opening database at {}", entry.db_path))?;
    let report = reject_removal::restore(
        &conn,
        &RestoreSelection {
            batch_id: batch,
            guids: guid,
        },
    )?;
    for failed in &report.failed {
        println!(
            "KEPT    {}: {}",
            failed.guid.as_deref().unwrap_or(""),
            failed.reason
        );
    }
    for renamed in &report.renamed {
        println!("RENAMED {renamed}");
    }
    let restored: Vec<reject_removal::RemovedFrame> = report
        .restored
        .iter()
        .map(|frame| reject_removal::RemovedFrame {
            image_id: frame.image_id,
            guid: frame.guid.clone(),
            project_id: frame.project_id,
            target_id: frame.target_id,
        })
        .collect();
    reject_removal::forget_image_caches(
        &std::path::Path::new(&cache_dir).join(&entry.id),
        &restored,
    );
    println!(
        "Restored {} frame(s); {} could not be restored.",
        report.restored.len(),
        report.failed.len()
    );
    Ok(())
}

/// Runs `psf-guard list-removed`.
pub(super) fn run_list_removed(db: String, registry: Option<String>) -> Result<()> {
    let (_, entry) = removal_entry(registry, &db)?;
    let conn = Connection::open(&entry.db_path)
        .with_context(|| format!("opening database at {}", entry.db_path))?;
    let day = |at: i64| {
        chrono::DateTime::from_timestamp(at, 0)
            .map(|at| at.format("%Y-%m-%d").to_string())
            .unwrap_or_default()
    };
    let batches = psf_guard_frames::commands::reject_removal::batches(&conn)?;
    if batches.is_empty() {
        println!("Nothing has been removed from {db}.");
    }
    for batch in batches {
        println!(
            "{}  removed {}  {} frame(s)  {:.1} MB  {}",
            batch.batch_id,
            day(batch.removed_at),
            batch.frames,
            batch.bytes as f64 / 1_048_576.0,
            if batch.purged == batch.frames {
                "purged".to_string()
            } else if batch.files_deleted == batch.frames {
                "files deleted".to_string()
            } else {
                format!("in the trash until {}", day(batch.trash_until))
            }
        );
    }
    Ok(())
}

/// Runs `psf-guard purge-removed`.
pub(super) fn run_purge_removed(
    db: String,
    batch: Option<String>,
    registry: Option<String>,
) -> Result<()> {
    let (_, entry) = removal_entry(registry, &db)?;
    let conn = Connection::open(&entry.db_path)
        .with_context(|| format!("opening database at {}", entry.db_path))?;
    let report = psf_guard_frames::commands::reject_removal::purge(
        &conn,
        batch.as_deref(),
        chrono::Utc::now().timestamp(),
    )?;
    println!(
        "Purged the saved rows of {} removed frame(s), {:.1} MB.",
        report.frames,
        report.bytes as f64 / 1_048_576.0
    );
    Ok(())
}

/// Runs `psf-guard empty-reject-trash`.
pub(super) fn run_empty_reject_trash(db: String, registry: Option<String>) -> Result<()> {
    let (_, entry) = removal_entry(registry, &db)?;
    let conn = Connection::open(&entry.db_path)
        .with_context(|| format!("opening database at {}", entry.db_path))?;
    let report = psf_guard_frames::commands::reject_removal::empty_trash(
        &conn,
        chrono::Utc::now().timestamp(),
    )?;
    for problem in &report.problems {
        println!("KEPT    {problem}");
    }
    println!(
        "Deleted {} file(s), {:.1} MB, of {} removed frame(s).",
        report.files_deleted,
        report.bytes as f64 / 1_048_576.0,
        report.frames
    );
    Ok(())
}

/// Runs `psf-guard filter-rejected`.
pub(super) fn run_filter_rejected(args: FilterRejectedArgs) -> Result<()> {
    let FilterRejectedArgs {
        database,
        base_dir,
        dry_run,
        project,
        target,
        verbose,
        stat_options,
    } = args;
    eprintln!(
        "⚠️  `filter-rejected` is deprecated. It renames `LIGHT/` → \
                 `LIGHT_REJECT/` as a sibling under the same project root, \
                 which PixInsight's bulk-load workflows still pick up.\n   \
                 For an out-of-tree archive with idempotency, sidecar moves, \
                 and recorded restore paths, register the DB in the registry \
                 (run `psf-guard server <db> <dirs>` once) and use:\n     \
                 psf-guard move-rejects --db <slug>\n   See \
                 docs/design/reject-archive.md for the full design. `filter-rejected` \
                 still works for now and retains its statistical-analysis \
                 flags that the new command does not duplicate.\n"
    );
    let conn = Connection::open(&database)
        .with_context(|| format!("Failed to open database: {}", database))?;

    let stat_config = stat_options.to_grading_config();
    filter_rejected_files(
        &conn,
        &base_dir,
        dry_run,
        project,
        target,
        stat_config,
        verbose,
    )?;
    Ok(())
}

/// The registry and the entry a reject-removal command names.
pub(super) fn removal_entry(
    registry: Option<String>,
    db: &str,
) -> Result<(std::path::PathBuf, psf_guard_core::db_registry::DbEntry)> {
    use psf_guard_core::db_registry::DbRegistry;
    let registry_path = match registry {
        Some(path) => std::path::PathBuf::from(path),
        None => DbRegistry::default_path().context("resolving default registry path")?,
    };
    let db_registry = DbRegistry::load_or_init(&registry_path)
        .with_context(|| format!("loading registry at {}", registry_path.display()))?;
    let entry = db_registry.find(db).cloned().ok_or_else(|| {
        anyhow::anyhow!(
            "No database with slug '{}' in {}.",
            db,
            registry_path.display()
        )
    })?;
    Ok((registry_path, entry))
}

/// GUIDs of the projects a Director plan links, lower case, from the
/// Director store beside the registry; none when there is no store.
pub(super) fn planned_project_guids(
    registry: &std::path::Path,
) -> Result<std::collections::BTreeSet<String>> {
    let path = psf_guard_director::default_meta_path(registry);
    if !path.exists() {
        return Ok(Default::default());
    }
    let store = psf_guard_director_meta::MetaStore::open_reader(&path)
        .with_context(|| format!("reading the Director store at {}", path.display()))?;
    store
        .linked_source_project_guids()
        .with_context(|| format!("reading Director plans from {}", path.display()))
}

/// Frames a collaboration capture or report names, from the Director store
/// beside the registry; none when there is no store.
pub(super) fn reported_image_guids(
    registry: &std::path::Path,
) -> Result<std::collections::BTreeSet<String>> {
    let path = psf_guard_director::default_meta_path(registry);
    if !path.exists() {
        return Ok(Default::default());
    }
    let store = psf_guard_director_meta::MetaStore::open_reader(&path)
        .with_context(|| format!("reading the Director store at {}", path.display()))?;
    store
        .reported_image_guids()
        .with_context(|| format!("reading collaboration reports from {}", path.display()))
}
