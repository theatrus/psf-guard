//! Running a Target Scheduler sync between two databases: opening both,
//! syncing under the apply guard, and classifying failures for the routes.

use anyhow::Context as _;
use psf_guard_core::host::require_registry_path;
use psf_guard_core::scheduler_connection::{error_has_sqlite_failure, error_is_sqlite_contention};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use crate::host::{SchedulerSyncHost, SyncCatalog as _};
use crate::scheduler_sync::*;
use psf_guard_api::error::AppError;
use psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags;
use psf_stacking::concurrency::Stop;
use psf_stacking::ids::DatabaseId;

pub async fn execute_scheduler_sync<S: SchedulerSyncHost>(
    state: &Arc<S>,
    db_id: &DatabaseId,
    req: SchedulerSyncRequest,
) -> Result<SchedulerSyncResponse, AppError> {
    execute_scheduler_sync_guarded(state, db_id, req, None, SyncGuardMode::None)
        .await
        .map(|(response, _)| response)
}

pub enum SyncGuardMode {
    None,
    /// A dry run, rolled back. Its stop interrupts the run's SQLite work.
    Preview {
        stop: Stop,
    },
    Apply {
        destination_fingerprint: String,
    },
    /// Activation has a frozen, project-scoped source rather than a whole catalog.
    PlanningPreview {
        stop: Stop,
    },
    PlanningApply {
        destination_fingerprint: String,
    },
}

impl SyncGuardMode {
    /// A preview's stop; `None` for a run that writes.
    fn preview_stop(&self) -> Option<&Stop> {
        match self {
            Self::Preview { stop } | Self::PlanningPreview { stop } => Some(stop),
            _ => None,
        }
    }
}

/// A preview stopped before it finished: a newer preview of the same sync
/// replaced it, or a person stopped it.
#[derive(Debug)]
pub struct PreviewStopped;

impl std::fmt::Display for PreviewStopped {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("sync preview stopped")
    }
}

impl std::error::Error for PreviewStopped {}

#[derive(Debug)]
pub struct StaleSyncPreview;

impl std::fmt::Display for StaleSyncPreview {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("sync preview destination changed")
    }
}

impl std::error::Error for StaleSyncPreview {}

pub async fn execute_scheduler_sync_guarded<S: SchedulerSyncHost>(
    state: &Arc<S>,
    db_id: &DatabaseId,
    req: SchedulerSyncRequest,
    source_override: Option<PathBuf>,
    guard_mode: SyncGuardMode,
) -> Result<(SchedulerSyncResponse, Option<String>), AppError> {
    if *db_id == req.peer_db_id {
        return Err(AppError::BadRequest(
            "Choose two different databases to sync.".into(),
        ));
    }

    let local = state.sync_catalog(db_id).ok_or(AppError::NotFound)?;
    let (source_path, destination_path) = sync_endpoint_paths(&**state, db_id, &req)?;
    // A sync endpoint is a catalog id or a `ts:<slug>` rig file.
    let local_id = local.catalog().id.to_string();
    let (source_id, destination_id) = match req.kind {
        SchedulerSyncKind::Pull => (req.peer_db_id.clone(), local_id),
        _ => (local_id, req.peer_db_id.clone()),
    };
    let source_path = source_override.unwrap_or(source_path);
    execute_scheduler_sync_paths(
        state,
        source_path,
        destination_path,
        source_id,
        destination_id,
        req,
        guard_mode,
    )
    .await
}

/// Cap a change-line list for transport; the tail line names the overflow.
pub fn capped_change_lines(mut lines: Vec<String>) -> Vec<String> {
    const MAX_CHANGE_LINES: usize = 400;
    if lines.len() > MAX_CHANGE_LINES {
        let more = lines.len() - MAX_CHANGE_LINES;
        lines.truncate(MAX_CHANGE_LINES);
        lines.push(format!("… and {more} more"));
    }
    lines
}

pub fn grade_label(status: i32) -> &'static str {
    match status {
        1 => "Accepted",
        2 => "Rejected",
        _ => "Pending",
    }
}

/// One side of a sync: a registered catalog's reader or writer, or a file
/// the sync opened itself, such as Target Scheduler's own file or a peer's
/// snapshot. A catalog is never opened a second time, so its writer stays
/// the only one.
pub enum SyncSide<'a> {
    Read(psf_guard_core::catalog::CatalogReader<'a>),
    Write(psf_guard_core::catalog::CatalogWriter<'a>),
    File(rusqlite::Connection),
}

impl std::ops::Deref for SyncSide<'_> {
    type Target = rusqlite::Connection;
    fn deref(&self) -> &rusqlite::Connection {
        match self {
            Self::Read(reader) => reader,
            Self::Write(writer) => writer,
            Self::File(connection) => connection,
        }
    }
}

impl std::ops::DerefMut for SyncSide<'_> {
    fn deref_mut(&mut self) -> &mut rusqlite::Connection {
        match self {
            Self::Read(reader) => reader,
            Self::Write(writer) => writer,
            Self::File(connection) => connection,
        }
    }
}

/// The registered catalog whose file is `path`, if `id` names one.
fn catalog_at<S: SchedulerSyncHost>(
    state: &S,
    id: &str,
    path: &FsPath,
) -> Option<psf_guard_core::catalog::Catalog> {
    let catalog = state.sync_catalog(&DatabaseId::from(id))?.catalog().clone();
    let canonical = |path: &FsPath| std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
    (canonical(FsPath::new(&catalog.database_path)) == canonical(path)).then_some(catalog)
}

/// The source to read and the destination to write: a registered catalog
/// through its store, any other file opened here.
pub fn open_sync_sides<'a>(
    source: (&FsPath, Option<&'a psf_guard_core::catalog::Catalog>),
    destination: (&FsPath, Option<&'a psf_guard_core::catalog::Catalog>),
) -> anyhow::Result<(SyncSide<'a>, SyncSide<'a>)> {
    use rusqlite::OpenFlags;

    let (source_path, source_catalog) = source;
    let source = match source_catalog {
        Some(catalog) => SyncSide::Read(catalog.reader()),
        None => SyncSide::File(
            open_scheduler_connection_with_flags(source_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .with_context(|| {
                    format!(
                        "opening source scheduler database {}",
                        source_path.display()
                    )
                })?,
        ),
    };
    let (destination_path, destination_catalog) = destination;
    let destination = match destination_catalog {
        Some(catalog) => SyncSide::Write(catalog.writer()),
        None => SyncSide::File(
            open_scheduler_connection_with_flags(
                destination_path,
                OpenFlags::SQLITE_OPEN_READ_WRITE,
            )
            .with_context(|| {
                format!(
                    "opening destination scheduler database {}",
                    destination_path.display()
                )
            })?,
        ),
    };
    Ok((source, destination))
}

pub fn classify_scheduler_sync_failure(
    error: &anyhow::Error,
    source_path: &str,
    destination_path: &str,
) -> AppError {
    if error.downcast_ref::<PreviewStopped>().is_some() {
        return AppError::Conflict("This sync preview was stopped before it finished.".into());
    }
    if error.downcast_ref::<StaleSyncPreview>().is_some() {
        return AppError::Conflict(
            "This preview is stale because the destination database changed. Preview again.".into(),
        );
    }

    let message = format!(
        "syncing source scheduler database {source_path} into destination scheduler database {destination_path}: {error:#}"
    );
    if error_is_sqlite_contention(error) {
        AppError::DatabaseError(format!(
            "{message}; a scheduler database remained busy or locked after the lock wait expired"
        ))
    } else if error_has_sqlite_failure(error) {
        AppError::DatabaseError(message)
    } else {
        AppError::BadRequest(message)
    }
}

pub fn classify_sync_snapshot_failure(error: anyhow::Error, source_path: &str) -> AppError {
    let message =
        format!("creating a scheduler sync snapshot from source database {source_path}: {error:#}");
    let contention = if error_is_sqlite_contention(&error)
        || crate::previews::error_is_sync_snapshot_contention(&error)
    {
        "; the source scheduler database remained busy or locked after the lock wait expired"
    } else {
        ""
    };
    // The peer path comes from the server's registry and the snapshot path is
    // server-owned. Open, backup, mkdir, and rename failures are operational;
    // none are malformed request data.
    AppError::DatabaseError(format!("{message}{contention}"))
}

#[cfg(test)]
mod scheduler_sync_error_tests;

/// What one scheduler sync produced, for the work the server does after it.
struct SyncRun {
    response: SchedulerSyncResponse,
    /// The destination fingerprint a preview recorded.
    fingerprint: Option<String>,
    /// Frames the sync inserted or updated, whose files may arrive later.
    changed_images: Vec<crate::commands::sync::ChangedAcquiredImage>,
    /// GUIDs of the destination projects the sync deleted because the
    /// source catalog deleted them.
    deleted_projects: Vec<String>,
}

pub async fn execute_scheduler_sync_paths<S: SchedulerSyncHost>(
    state: &Arc<S>,
    source_path: PathBuf,
    destination_path: PathBuf,
    source_id: String,
    destination_id: String,
    req: SchedulerSyncRequest,
    guard_mode: SyncGuardMode,
) -> Result<(SchedulerSyncResponse, Option<String>), AppError> {
    use crate::commands::sync::{
        parse_status, sync_grades, sync_grades_in_transaction, sync_planning,
        sync_planning_in_transaction, sync_pull, sync_pull_in_transaction, PlanningOptions,
        PullOptions, SyncGradesOptions,
    };
    use rusqlite::{Connection, Transaction, TransactionBehavior};

    let scoped_planning = matches!(
        &guard_mode,
        SyncGuardMode::PlanningPreview { .. } | SyncGuardMode::PlanningApply { .. }
    );
    if scoped_planning && !matches!(req.kind, SchedulerSyncKind::PushPlanning) {
        return Err(AppError::BadRequest(
            "A planning guard requires a planning transfer.".into(),
        ));
    }
    let fingerprint_queries = crate::scheduler_sync::fingerprint_queries(&req);
    // A planning push into a registered catalog writes a PSF Guard catalog,
    // which records a project it deletes as a tombstone. A push into a
    // Target Scheduler file (a `ts:` connection, Director file delivery)
    // writes no PSF Guard table there.
    let destination_catalog = DatabaseId::from(destination_id.as_str());
    let destination_is_catalog = state.sync_catalog(&destination_catalog).is_some();
    let planning_destination = if destination_is_catalog && !scoped_planning {
        crate::commands::sync::SyncDestination::Catalog
    } else {
        crate::commands::sync::SyncDestination::Scheduler
    };
    // What keeps the sync from deleting a project its source deleted. A
    // grade push deletes nothing.
    let deletions = if matches!(req.kind, SchedulerSyncKind::PushGrades) {
        crate::commands::sync::SourceDeletionRules::default()
    } else {
        // A `ts:<slug>` connection is the rig file of catalog `<slug>`,
        // whose projects Planning links: its collaborations protect them.
        let planning_slug = if destination_is_catalog {
            Some(destination_catalog.clone())
        } else {
            destination_id.strip_prefix("ts:").map(DatabaseId::from)
        };
        state.deletion_rules(planning_slug.as_ref()).await?
    };
    let kind = req.kind;
    let dry_run = req.dry_run;
    let project = req.project;
    let target = req.target;
    let status_filter = if matches!(kind, SchedulerSyncKind::PushGrades) {
        req.status
            .as_deref()
            .map(parse_status)
            .transpose()
            .map_err(|error| AppError::BadRequest(error.to_string()))?
    } else {
        None
    };
    let reviewed_only = req.reviewed_only;
    let with_image_data = req.with_image_data.unwrap_or(true);
    let destination_id_for_cache = destination_catalog.clone();
    let source_path_for_error = source_path.display().to_string();
    let destination_path_for_error = destination_path.display().to_string();
    // The calibration frames before a pull, so flat measuring is asked only
    // for the rigs it touched.
    let flats_before = if !dry_run && matches!(kind, SchedulerSyncKind::Pull) {
        let path = destination_path.display().to_string();
        let host = Arc::clone(state);
        tokio::task::spawn_blocking(move || {
            host.rig_state_at(&psf_guard_core::catalog::CatalogKey::of(&path))
        })
        .await
        .ok()
        .flatten()
    } else {
        None
    };

    let source_catalog = catalog_at(state.as_ref(), &source_id, &source_path);
    let destination_catalog_store = catalog_at(state.as_ref(), &destination_id, &destination_path);
    let response = tokio::task::spawn_blocking(move || -> anyhow::Result<SyncRun> {
        let source_canon =
            std::fs::canonicalize(&source_path).unwrap_or_else(|_| source_path.clone());
        let destination_canon =
            std::fs::canonicalize(&destination_path).unwrap_or_else(|_| destination_path.clone());
        anyhow::ensure!(
            source_canon != destination_canon,
            "The two configured entries point to the same database file."
        );

        let (mut source, mut destination) = open_sync_sides(
            (&source_path, source_catalog.as_ref()),
            (&destination_path, destination_catalog_store.as_ref()),
        )?;
        let preview_stop = guard_mode.preview_stop().cloned();
        if let Some(stop) = &preview_stop {
            stop.interrupts(&mut source);
            stop.interrupts(&mut destination);
        }
        // An interrupted statement fails with SQLite's interrupt error;
        // a preview reports that it stopped instead.
        let stopped = |error: anyhow::Error| match &preview_stop {
            Some(stop) if stop.requested() => anyhow::Error::new(PreviewStopped),
            _ => error,
        };

        let run = |transaction: Option<&Transaction<'_>>| -> anyhow::Result<(
            SchedulerSyncResponse,
            Vec<crate::commands::sync::ChangedAcquiredImage>,
            Vec<String>,
        )> {
            let (response, changed_image_ids, deleted_projects) = match kind {
                SchedulerSyncKind::Pull => {
                    let options = PullOptions {
                        dry_run,
                        with_image_data,
                        project_filter: project.clone(),
                        deletions: deletions.clone(),
                    };
                    let mut summary = match transaction {
                        Some(transaction) => {
                            sync_pull_in_transaction(&source, transaction, &options)?
                        }
                        None => sync_pull(&source, &destination, &options)?,
                    };
                    let changed_images = std::mem::take(&mut summary.changed_acquiredimages);
                    let deleted_projects = std::mem::take(&mut summary.deleted_project_guids);
                    (
                        SchedulerSyncResponse {
                            kind,
                            dry_run,
                            source_db_id: source_id,
                            destination_db_id: destination_id,
                            exposuretemplate: (&summary.exposuretemplate).into(),
                            project: (&summary.project).into(),
                            ruleweight: (&summary.ruleweight).into(),
                            target: (&summary.target).into(),
                            exposureplan: (&summary.exposureplan).into(),
                            acquiredimage: Some((&summary.acquiredimage).into()),
                            imagedata: summary
                                .imagedata_synced
                                .then(|| (&summary.imagedata).into()),
                            grades: None,
                            calibration: Some(SchedulerSyncCalibrationCounts {
                                frames: (&summary.calibration_frames).into(),
                                grades: (&summary.calibration_grades).into(),
                                kept_out: summary.calibration_choices.kept_out,
                                used_anyway: summary.calibration_choices.used_anyway,
                                cleared: summary.calibration_choices.cleared,
                                flat_groups: summary.calibration_choices.flat_groups,
                                flat_lights: summary.calibration_choices.flat_lights,
                            }),
                            grade_filled: summary.grade_filled,
                            grade_preserved: summary.grade_preserved,
                            adopted: summary.adopted,
                            imagedata_bytes: summary.imagedata_bytes,
                            total_inserted: summary.total_inserted(),
                            total_updated: summary.total_updated(),
                            changes: capped_change_lines(summary.changes),
                        },
                        changed_images,
                        deleted_projects,
                    )
                }
                SchedulerSyncKind::PushPlanning => {
                    let options = PlanningOptions {
                        dry_run,
                        project_filter: project.clone(),
                        destination: planning_destination,
                        deletions: deletions.clone(),
                    };
                    let mut summary = match transaction {
                        Some(transaction) => {
                            sync_planning_in_transaction(&source, transaction, &options)?
                        }
                        None => sync_planning(&source, &destination, &options)?,
                    };
                    let deleted_projects = std::mem::take(&mut summary.deleted_project_guids);
                    (
                        SchedulerSyncResponse {
                            kind,
                            dry_run,
                            source_db_id: source_id,
                            destination_db_id: destination_id,
                            exposuretemplate: (&summary.exposuretemplate).into(),
                            project: (&summary.project).into(),
                            ruleweight: (&summary.ruleweight).into(),
                            target: (&summary.target).into(),
                            exposureplan: (&summary.exposureplan).into(),
                            acquiredimage: None,
                            imagedata: None,
                            grades: None,
                            calibration: None,
                            grade_filled: 0,
                            grade_preserved: 0,
                            adopted: 0,
                            imagedata_bytes: 0,
                            total_inserted: summary.total_inserted(),
                            total_updated: summary.total_updated(),
                            changes: capped_change_lines(summary.changes),
                        },
                        Vec::new(),
                        deleted_projects,
                    )
                }
                SchedulerSyncKind::PushGrades => {
                    let options = SyncGradesOptions {
                        status_filter,
                        reviewed_only,
                        project_filter: project.clone(),
                        target_filter: target.clone(),
                        dry_run,
                    };
                    let summary = match transaction {
                        Some(transaction) => {
                            sync_grades_in_transaction(&source, transaction, &options)?
                        }
                        None => sync_grades(&source, &destination, &options)?,
                    };
                    (
                        SchedulerSyncResponse {
                            kind,
                            dry_run,
                            source_db_id: source_id,
                            destination_db_id: destination_id,
                            exposuretemplate: SchedulerSyncTableCounts::default(),
                            project: SchedulerSyncTableCounts::default(),
                            ruleweight: SchedulerSyncTableCounts::default(),
                            target: SchedulerSyncTableCounts::default(),
                            exposureplan: SchedulerSyncTableCounts::default(),
                            acquiredimage: None,
                            imagedata: None,
                            grades: Some(SchedulerSyncGradeCounts {
                                source_considered: summary.source_considered,
                                source_no_guid: summary.source_no_guid,
                                matched: summary.matched,
                                changed: summary.changed,
                                unchanged: summary.unchanged,
                                unmatched_source: summary.unmatched_source,
                                destination_only: summary.dest_only,
                                duplicate_guids: summary.duplicate_guids,
                                transitions: summary.transitions,
                            }),
                            calibration: None,
                            grade_filled: 0,
                            grade_preserved: 0,
                            adopted: 0,
                            imagedata_bytes: 0,
                            total_inserted: 0,
                            total_updated: summary.changed,
                            changes: capped_change_lines(
                                summary
                                    .changes
                                    .iter()
                                    .map(|change| {
                                        let reason = change
                                            .reason
                                            .as_deref()
                                            .map(|reason| format!(" ({reason})"))
                                            .unwrap_or_default();
                                        format!(
                                            "grade {}: {} → {}{}",
                                            change.guid,
                                            grade_label(change.from),
                                            grade_label(change.to),
                                            reason,
                                        )
                                    })
                                    .collect(),
                            ),
                        },
                        Vec::new(),
                        Vec::new(),
                    )
                }
            };
            Ok((response, changed_image_ids, deleted_projects))
        };

        let fingerprint = |destination: &Connection| {
            if scoped_planning {
                crate::scheduler_sync::planning_destination_fingerprint(&source, destination)
            } else {
                crate::scheduler_sync::connection_fingerprint(destination, &fingerprint_queries)
            }
        };
        match guard_mode {
            SyncGuardMode::None => {
                let (response, changed_images, deleted_projects) = run(None)?;
                Ok(SyncRun {
                    response,
                    fingerprint: None,
                    changed_images,
                    deleted_projects,
                })
            }
            SyncGuardMode::Preview { .. } | SyncGuardMode::PlanningPreview { .. } => {
                // A pull or planning preview writes, then rolls back; a
                // grade preview only reads.
                let behavior = if matches!(kind, SchedulerSyncKind::PushGrades) {
                    TransactionBehavior::Deferred
                } else {
                    TransactionBehavior::Immediate
                };
                let transaction = Transaction::new_unchecked(&destination, behavior)
                    .map_err(|error| stopped(error.into()))?;
                let fingerprint = fingerprint(&transaction).map_err(stopped)?;
                // Dropping the transaction rolls it back, stopped or not.
                let (response, _, _) = run(Some(&transaction)).map_err(stopped)?;
                transaction.rollback()?;
                Ok(SyncRun {
                    response,
                    fingerprint: Some(fingerprint),
                    changed_images: Vec::new(),
                    deleted_projects: Vec::new(),
                })
            }
            SyncGuardMode::Apply {
                destination_fingerprint,
            }
            | SyncGuardMode::PlanningApply {
                destination_fingerprint,
            } => {
                let transaction =
                    Transaction::new_unchecked(&destination, TransactionBehavior::Immediate)?;
                let fingerprint = fingerprint(&transaction)?;
                if fingerprint != destination_fingerprint {
                    return Err(StaleSyncPreview.into());
                }
                let (response, changed_images, deleted_projects) = run(Some(&transaction))?;
                transaction.commit()?;
                Ok(SyncRun {
                    response,
                    fingerprint: None,
                    changed_images,
                    deleted_projects,
                })
            }
        }
    })
    .await
    .map_err(|error| AppError::InternalError(format!("scheduler sync task failed: {error}")))?
    .map_err(|error| {
        classify_scheduler_sync_failure(&error, &source_path_for_error, &destination_path_for_error)
    })?;

    let SyncRun {
        response,
        fingerprint,
        changed_images,
        deleted_projects,
    } = response;
    let new_lights = !changed_images.is_empty();
    if !dry_run
        && let Some(destination_ctx) = state.sync_catalog(&destination_id_for_cache)
        && let Err(error) = tokio::task::spawn_blocking(move || {
            destination_ctx.register_remote_image_arrivals(&changed_images);
            destination_ctx.ensure_cache_available();
        })
        .await
    {
        // The database transaction already committed. A cache bookkeeping
        // panic must not report the apply as failed and invite a duplicate
        // retry; the ordinary refresh remains the fallback.
        tracing::error!(
            "scheduler cache update panicked for db={}: {}",
            destination_id_for_cache,
            error
        );
    }
    if !dry_run && destination_is_catalog && !deleted_projects.is_empty() {
        // Planning forgets each project the sync deleted, after the commit,
        // as it does after Delete project in the Library.
        state
            .forget_synced_deletions(&destination_id_for_cache, &deleted_projects)
            .await;
    }
    if !dry_run {
        state.refresh_stacks_after_sync(&destination_id_for_cache);
        state.note_synced_arrival(&destination_id_for_cache);
        // Synced calibration frames are graded, and then every project's
        // calibration health is judged again.
        if let Some(destination) = state.sync_catalog(&destination_id_for_cache) {
            state.grade_synced_calibration(&destination.catalog().key());
            if matches!(kind, SchedulerSyncKind::Pull) {
                let (state, path) = (
                    Arc::clone(state),
                    destination.catalog().database_path.clone(),
                );
                let _ = tokio::task::spawn_blocking(move || {
                    state.queue_synced_flat_measuring(
                        &psf_guard_core::catalog::CatalogKey::of(&path),
                        flats_before.as_ref(),
                        new_lights,
                    )
                })
                .await;
            }
        }
    }
    Ok((response, fingerprint))
}

pub fn sync_endpoint_paths<S: SchedulerSyncHost>(
    state: &S,
    local_db_id: &DatabaseId,
    request: &SchedulerSyncRequest,
) -> Result<(PathBuf, PathBuf), AppError> {
    if *local_db_id == request.peer_db_id {
        return Err(AppError::BadRequest(
            "Choose two different databases to sync.".into(),
        ));
    }
    let local = state.sync_catalog(local_db_id).ok_or(AppError::NotFound)?;
    let peer_path = if let Some(owner) = request.peer_db_id.strip_prefix("ts:") {
        let registry =
            psf_guard_core::db_registry::DbRegistry::load_or_init(&require_registry_path(state)?)
                .map_err(|e| AppError::InternalError(e.to_string()))?;
        let settings = registry
            .find(owner)
            .and_then(|e| e.ts_sync.as_ref())
            .ok_or(AppError::NotFound)?;
        PathBuf::from(&settings.source_path)
    } else {
        PathBuf::from(
            &state
                .sync_catalog(&DatabaseId::from(request.peer_db_id.as_str()))
                .ok_or(AppError::NotFound)?
                .catalog()
                .database_path,
        )
    };
    let local_path = PathBuf::from(&local.catalog().database_path);
    Ok(match request.kind {
        SchedulerSyncKind::Pull => (peer_path, local_path),
        _ => (local_path, peer_path),
    })
}
