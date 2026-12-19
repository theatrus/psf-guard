//! Running an import: a preview or a run that writes, reading frame headers,
//! writing lights and calibration records, and queuing quality work after.

use std::sync::Arc;

use crate::server::database_context::DatabaseContext;
use crate::server::state::AppState;
use psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags;
use psf_stacking::db::Database;

/// Start an import into one database: a preview runs at once, and a run
/// that writes queues on the database's import runner. Optional quality
/// work starts afterwards with the background worker budget and does not
/// delay import completion. Returns false when a run that writes holds the
/// database's import record.
pub(crate) fn spawn_import_job(
    state: &Arc<AppState>,
    ctx: Arc<DatabaseContext>,
    dirs: Vec<String>,
    options: psf_guard_import::commands::import::ImportOptions,
    backfill: bool,
    fill_metadata: bool,
) -> bool {
    spawn_import_job_with_trigger(state, ctx, dirs, options, backfill, fill_metadata, "manual")
}

pub(crate) fn spawn_import_job_with_trigger(
    state: &Arc<AppState>,
    ctx: Arc<DatabaseContext>,
    dirs: Vec<String>,
    options: psf_guard_import::commands::import::ImportOptions,
    backfill: bool,
    fill_metadata: bool,
    trigger: &str,
) -> bool {
    use crate::server::import_job as job;

    if state.shutdown.is_stopping() {
        return false;
    }
    if options.dry_run {
        return start_import_preview(state, ctx, dirs, options);
    }
    let Some(claim) = job::try_begin(&ctx.jobs.import_job, dirs.clone(), false) else {
        return false;
    };
    // The import replaces a preview under way: it was asked for after it.
    state
        .jobs
        .previews
        .stop(crate::server::previews::PreviewKind::Import, &ctx.id);
    job::set_trigger(&ctx.jobs.import_job, claim, trigger);
    tracing::info!(
        "Import queued for db={} ({} director{})",
        ctx.id,
        dirs.len(),
        if dirs.len() == 1 { "y" } else { "ies" }
    );
    let run = job::ImportRun {
        ctx: Arc::clone(&ctx),
        dirs,
        options,
        backfill,
        fill_metadata,
        claim,
        automatic: trigger == "automatic",
    };
    state
        .jobs
        .catalogs
        .imports
        .request(state, &ctx.key(), |queue| queue.pending = Some(run));
    true
}

/// Preview an import at once: read the headers and run the import
/// transaction, then roll it back. A newer preview, or an import, stops it.
fn start_import_preview(
    state: &Arc<AppState>,
    ctx: Arc<DatabaseContext>,
    dirs: Vec<String>,
    options: psf_guard_import::commands::import::ImportOptions,
) -> bool {
    use crate::server::import_job as job;

    let Some(runtime) = state.runtime() else {
        return false;
    };
    let label = format!("Previewing an import into {}", ctx.name);
    let Some((claim, run)) = job::try_begin_preview(&ctx.jobs.import_job, dirs.clone(), || {
        state
            .jobs
            .previews
            .import
            .start(state.as_ref(), ctx.id.clone(), label)
    }) else {
        return false;
    };
    job::set_trigger(&ctx.jobs.import_job, claim, "manual");
    let state = Arc::clone(state);
    runtime.spawn(async move {
        // The rolled-back transaction still takes the catalog's write lock.
        let _import_guard = ctx.jobs.image_import_mutex.lock().await;
        let store = Arc::clone(&ctx.jobs.import_job);
        if !job::is_current(&store, claim) {
            return;
        }
        let stop = run.stop().clone();
        let blocking_state = Arc::clone(&state);
        let blocking_ctx = Arc::clone(&ctx);
        let preview = tokio::task::spawn_blocking(move || {
            let dir_paths: Vec<std::path::PathBuf> =
                dirs.iter().map(std::path::PathBuf::from).collect();
            run_import_blocking(
                &blocking_state.jobs.autoimport,
                &blocking_ctx,
                &dir_paths,
                &options,
                claim,
                &stop,
                &|| blocking_state.shutdown.is_stopping() || stop.requested(),
            )
        })
        .await;
        match preview {
            Ok(Ok(outcome)) => job::complete_import(&store, claim, outcome),
            Ok(Err(error)) => job::finish(&store, claim, Some(format!("{error:#}"))),
            Err(join_error) => job::finish(
                &store,
                claim,
                Some(format!("import preview panicked: {join_error}")),
            ),
        }
        drop(run);
    });
    true
}

/// A run that writes, on the database's import runner: read the headers,
/// write one transaction, then queue the work new frames need. A person's
/// import is their work, which automatic work waits for; Stop rolls it
/// back.
pub(crate) fn run_import(
    state: &Arc<AppState>,
    run: crate::server::import_job::ImportRun,
    stop: &psf_stacking::concurrency::Stop,
) {
    use crate::server::import_job as job;

    let crate::server::import_job::ImportRun {
        ctx,
        dirs,
        options,
        backfill,
        fill_metadata,
        claim,
        automatic,
    } = run;
    let job_store = Arc::clone(&ctx.jobs.import_job);
    let _person = (!automatic)
        .then(|| state.begin_named_interactive_job(format!("an import into {}", ctx.name)));
    let _import_guard = ctx.jobs.image_import_mutex.blocking_lock();
    tracing::info!("Import started for db={}", ctx.id);
    // The calibration frames before, so flat measuring is asked only for
    // the rigs this import touched.
    let flats_before = psf_guard_calibration::flat_measure::rig_state_at(&ctx.key());
    let dir_paths: Vec<std::path::PathBuf> = dirs.iter().map(std::path::PathBuf::from).collect();
    let mut outcome = match run_import_blocking(
        &state.jobs.autoimport,
        &ctx,
        &dir_paths,
        &options,
        claim,
        stop,
        &|| state.shutdown.is_stopping() || stop.requested(),
    ) {
        Ok(outcome) => outcome,
        Err(error) => {
            tracing::warn!("Import for db={} failed: {:#}", ctx.id, error);
            job::finish(&job_store, claim, Some(format!("{error:#}")));
            return;
        }
    };

    tracing::info!(
        "Import for db={} done: {} imported, {} projects, {} targets",
        ctx.id,
        outcome.imported,
        outcome.projects_created,
        outcome.targets_created,
    );
    let mut target_ids = outcome.created_target_ids.clone();
    for id in &outcome.attached_target_ids {
        if !target_ids.contains(id) {
            target_ids.push(*id);
        }
    }
    // WBPP master lights the import matched to a target become WBPP stacks
    // of that target, as a run PSF Guard started does.
    if !outcome.dry_run
        && outcome
            .wbpp_masters
            .iter()
            .any(|plan| plan.target_id.is_some())
    {
        job::set_stage(&job_store, claim, "wbpp");
        psf_guard_stack_preview::wbpp_stacks::import_planned(
            psf_guard_stack_preview::wbpp_stacks::StackStore::from(
                &*ctx as &dyn psf_guard_stack_preview::catalog::StackCatalog,
            ),
            &mut outcome.wbpp_masters,
        );
        let added = outcome
            .wbpp_masters
            .iter()
            .filter(|plan| plan.added)
            .count();
        if added > 0 {
            tracing::info!(
                "Import for db={} added {added} WBPP master(s) as stacks",
                ctx.id
            );
        }
    }
    let imported_any = outcome.imported > 0;
    job::complete_import(&job_store, claim, outcome);
    state.jobs.auto_stacks.touch_database(
        &ctx.id,
        psf_guard_stack_preview::automatic::RefreshReason::Arrival,
    );

    // New rows reference files the DB-based file cache hasn't seen; kick
    // the normal background refresh so the UI resolves them promptly.
    let _ = psf_guard_catalog::refresh::ensure_cache_available(&*ctx);

    // New calibration frames are graded before a stack or an export relies
    // on them; with none to measure this regrades the library. The flat
    // sessions it touched are measured once grading is done, and new
    // lights shot during a change are asked which side they are on.
    psf_guard_calibration::quality::request(state, &ctx.key());
    psf_guard_calibration::flat_measure::queue_change(
        state,
        &ctx.key(),
        flats_before.as_ref(),
        imported_any,
    );

    // Quality analysis is a general database maintenance job, not an
    // import stage. An opt-in import only queues the changed targets;
    // otherwise a database that analyzes new frames queues them itself.
    // A backfill already running refuses this one; the arrival queue then
    // picks the frames up once it finishes, if the database asks.
    let queued = backfill
        && !target_ids.is_empty()
        && spawn_quality_backfill(state, ctx.clone(), target_ids, false, fill_metadata);
    if !queued && imported_any {
        crate::server::quality_arrival::note_arrival(state, &ctx.id);
    }
}

/// Stages 1+2 of the import job, on a blocking thread: collect files, scan
/// headers (with progress), then run the single import transaction on a
/// dedicated connection (never the shared request connection). `stopping`
/// before the transaction leaves the catalog as it was; `stop` during it
/// rolls it back. Progress goes to the import record under `claim`.
pub(crate) fn run_import_blocking(
    autoimport: &crate::server::autoimport::AutoImportScheduler,
    ctx: &DatabaseContext,
    dirs: &[std::path::PathBuf],
    options: &psf_guard_import::commands::import::ImportOptions,
    claim: crate::server::import_job::Claim,
    stop: &psf_stacking::concurrency::Stop,
    stopping: &(dyn Fn() -> bool + Sync),
) -> anyhow::Result<psf_guard_import::commands::import::ImportOutcome> {
    use crate::server::import_job as job;
    use psf_guard_import::commands::import as imp;
    use rayon::prelude::*;

    // The database's scan rules apply to every import from its folders:
    // the patterns here, before any header is read, and the light filters
    // in the import itself.
    let path_filter = ctx
        .settings
        .scan_rules
        .path_filter(&ctx.image_dir_paths)
        .map_err(|error| anyhow::anyhow!("scan rules: {error:#}"))?;
    let collected = imp::collect_image_files(dirs, &path_filter)?;
    // A walk of every image folder sees each file the catalog's lights can
    // have, so the import can tell a renamed file's old light by its file
    // being gone. A walk of fewer folders cannot.
    let walked_everything = {
        let walked: std::collections::HashSet<&std::path::Path> =
            dirs.iter().map(|dir| dir.as_path()).collect();
        !ctx.image_dir_paths.is_empty()
            && ctx
                .image_dir_paths
                .iter()
                .all(|root| root.is_dir() && walked.contains(root.as_path()))
    };
    let walked_names: Option<std::collections::HashSet<String>> = walked_everything.then(|| {
        collected
            .files
            .iter()
            .filter_map(|path| path.file_name())
            .map(|name| name.to_string_lossy().to_lowercase())
            .collect()
    });
    let scan_rule_report = collected.skipped;
    let mut files = collected.files;
    let mut prefiltered = 0usize;
    let light_filter = ctx.settings.scan_rules.light_filter();
    // Lights the filters left out of an earlier run, unchanged since.
    let mut left_out = Vec::new();
    if options.only_new && !files.is_empty() {
        let conn = open_scheduler_connection_with_flags(
            &ctx.database_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|e| anyhow::anyhow!("opening {} for import: {}", ctx.database_path, e))?;
        let known = psf_guard_frames::known_files::known_files(&conn, &files)?;
        prefiltered = known.len();
        files.retain(|path| !known.contains(path));
        left_out = crate::server::autoimport::take_left_out(
            autoimport,
            &ctx.database_path,
            &light_filter,
            dirs,
            &mut files,
        );
        job::set_prefiltered(&ctx.jobs.import_job, claim, prefiltered);
        if files.is_empty() {
            // Nothing new: no header reads, no transaction, no migration.
            job::set_scan_totals(&ctx.jobs.import_job, claim, 0, 0);
            let mut outcome = imp::ImportOutcome {
                scanned: prefiltered,
                skipped_existing: prefiltered,
                dry_run: options.dry_run,
                scan_rules: scan_rule_report,
                new_targets: options.new_targets,
                ..Default::default()
            };
            imp::count_left_out(&mut outcome, &left_out);
            return Ok(outcome);
        }
    }
    job::set_scan_totals(&ctx.jobs.import_job, claim, files.len(), 0);

    let store = ctx.jobs.import_job.clone();
    let frames: Option<Vec<psf_stacking::frame_headers::FrameMeta>> = files
        .par_iter()
        .map(|path| {
            if stopping() {
                return None;
            }
            let meta = psf_stacking::frame_headers::read_frame_meta(path);
            job::count_scanned(&store, claim);
            Some(meta)
        })
        .collect();
    let stopped = || anyhow::anyhow!("The import stopped before it was written.");
    let frames = frames.ok_or_else(stopped)?;
    if stopping() {
        return Err(stopped());
    }

    job::set_stage(&ctx.jobs.import_job, claim, "importing");
    let mut conn = open_scheduler_connection_with_flags(
        &ctx.database_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|e| anyhow::anyhow!("opening {} for import: {}", ctx.database_path, e))?;
    stop.interrupts(&mut conn);
    let mut options = options.clone();
    options.pair_derivatives &= ctx.settings.pair_calibrated_copies.is_on();
    options.light_filter = light_filter;
    options.match_by_position = ctx.settings.scan_rules.match_by_position;
    options.find_files = walked_names.map(|walked| {
        psf_guard_frames::renamed_lights::FileFinder::in_folders(
            ctx.files.directory_tree_cache.read().unwrap().clone(),
            ctx.image_dir_paths.clone(),
            Some(walked),
        )
    });
    let mut outcome = imp::import_frames(&mut conn, frames, &options).map_err(|error| {
        if stop.requested() {
            anyhow::anyhow!("The import stopped; its transaction was rolled back.")
        } else {
            error
        }
    })?;
    if options.only_new {
        crate::server::autoimport::remember_left_out(
            autoimport,
            &ctx.database_path,
            &light_filter,
            &outcome.left_out_files,
        );
    }
    outcome.scanned += prefiltered;
    outcome.skipped_existing += prefiltered;
    outcome.scan_rules = scan_rule_report;
    imp::count_left_out(&mut outcome, &left_out);
    Ok(outcome)
}

/// Write scan-measured star count and HFR into `acquiredimage.metadata` for
/// frames that imported without them, so an imported catalog carries the same
/// star metadata a N.I.N.A. catalog does. `pending` is `(image id, filename,
/// metadata JSON as read, mapped source revision)`. The patch fills only missing keys — a measured
/// N.I.N.A. value is never overwritten — and a row that changed since it was
/// read is left alone.
pub(crate) fn fill_missing_star_metadata(
    ctx: &DatabaseContext,
    pending: &[(i32, String, String, Option<String>)],
) -> usize {
    use psf_guard_quality::spatial_scan as scan;

    let patches: Vec<(i32, &String, String, Option<String>)> = pending
        .iter()
        .filter_map(|(image_id, filename, metadata, mapped_source_revision)| {
            let entry = scan::valid_quality_entry_for_source(
                &ctx.spatial_metrics,
                *image_id,
                filename,
                mapped_source_revision.as_deref(),
                psf_guard_quality::star_detection::FwhmEvidence::of_metadata(metadata),
            )
            // HocusFocus's stand-in values stay in the scan cache: written
            // into the catalog they would read as N.I.N.A.'s own scale.
            // Hocus Focus as the rig's own detector is the scale its
            // N.I.N.A. records, so its values are written.
            .filter(|entry| {
                entry.detector == psf_guard_quality::frame_stars::QUALITY_DETECTOR
                    || entry.detector
                        == psf_guard_quality::frame_stars::PRIMARY_HOCUS_FOCUS_DETECTOR
            })?;
            scan::star_metrics_metadata_patch(
                metadata,
                entry.star_count,
                entry.avg_hfr,
                entry.source_revision.as_deref(),
            )
            .map(|updated| (*image_id, metadata, updated, mapped_source_revision.clone()))
        })
        .collect();
    if patches.is_empty() {
        return 0;
    }

    // A dedicated connection: this runs on a blocking scan thread and must
    // not tie up the shared request connection.
    let mut conn =
        match psf_guard_core::scheduler_connection::open_scheduler_connection(&ctx.database_path) {
            Ok(conn) => conn,
            Err(e) => {
                tracing::warn!("Star-metadata fill skipped for db={}: {}", ctx.id, e);
                return 0;
            }
        };
    // Reserve the writer before re-reading upload provenance. This makes the
    // source check and metadata CAS one serializable operation with a remote
    // upload's mapping update and stale-metadata cleanup.
    let transaction = match conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
    {
        Ok(transaction) => transaction,
        Err(e) => {
            tracing::warn!("Star-metadata fill skipped for db={}: {}", ctx.id, e);
            return 0;
        }
    };
    let image_ids = patches
        .iter()
        .map(|(image_id, _, _, _)| *image_id)
        .collect::<Vec<_>>();
    let images = match Database::new(&transaction).get_images_by_ids(&image_ids) {
        Ok(images) => images,
        Err(e) => {
            tracing::warn!("Star-metadata fill skipped for db={}: {}", ctx.id, e);
            return 0;
        }
    };
    let mapped_sources = match psf_guard_frames::remote_mappings::mapped_light_sources(
        &transaction,
        &ctx.image_dir_paths,
        images.iter(),
    ) {
        Ok(sources) => sources,
        Err(e) => {
            tracing::warn!(
                "Star-metadata provenance check skipped for db={}: {:?}",
                ctx.id,
                e
            );
            return 0;
        }
    };
    let filled = {
        let db = Database::new(&transaction);
        let mut filled = 0usize;
        for (image_id, expected, updated, expected_mapped_source) in &patches {
            if mapped_sources.quality_revision(psf_stacking::ids::ImageId(*image_id))
                != expected_mapped_source.as_deref()
            {
                continue;
            }
            match db.update_image_metadata_if_unchanged(*image_id, expected, updated) {
                Ok(true) => filled += 1,
                Ok(false) => {} // concurrent writer wins; skip quietly
                Err(e) => {
                    tracing::warn!("Star-metadata fill failed for image {}: {}", image_id, e)
                }
            }
        }
        filled
    };
    if let Err(e) = transaction.commit() {
        tracing::warn!("Star-metadata fill commit failed for db={}: {}", ctx.id, e);
        return 0;
    }
    if filled > 0 {
        tracing::info!(
            "Filled measured star metrics into {} imported image(s) (db={})",
            filled,
            ctx.id
        );
    }
    filled
}

/// Queue the database-wide quality analysis of `target_ids`. False when an
/// analysis is already queued or running, or the server is shutting down.
pub(crate) fn spawn_quality_backfill(
    state: &Arc<AppState>,
    ctx: Arc<DatabaseContext>,
    target_ids: Vec<i32>,
    force: bool,
    fill_metadata: bool,
) -> bool {
    crate::server::quality_scans::queue_analysis(state, &ctx, target_ids, force, fill_metadata)
}
