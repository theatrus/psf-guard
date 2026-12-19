//! The work of a quality scan: which source each frame is measured from,
//! merging spatial, photometric and astrometry results into the stores, and
//! the scan of one target that the quality scan runner runs.

use psf_guard_quality::quality_merge::*;
use std::path::PathBuf;
use std::sync::Arc;

use crate::frame_files::find_fits_file;
use crate::host::CatalogHost;
use crate::image_artifacts::{rendered_artifact_mapping_revision, resolve_copy, ResolvedCopy};
use crate::quality_catalog::QualityCatalog;
use crate::quality_scans::SpatialScanRequest;
use psf_guard_api::error::AppError;
use psf_guard_core::image_artifacts::source_file_cache_token;
use psf_guard_quality::nina_metadata::filename_from_metadata;
use psf_stacking::db::Database;

/// One frame of a quality scan: the work item, the expected target position,
/// and whether it needs the spatial, astrometry and satellite stages.
pub type QualityScanItem = (
    psf_guard_quality::spatial_scan::ScanWorkItem,
    Option<(f64, f64)>,
    bool,
    bool,
    bool,
);

/// Give every scanned frame that wants one a photometric zero point, from
/// its aperture-measured stars and its fresh plate solve (just persisted or
/// cached).
///
/// Only a Gaia catalog is used: its single G band keeps the zero point from
/// drifting with star color, which Tycho's mixed VT and BT would not.
pub fn record_frame_zero_points(
    ctx: &dyn QualityCatalog,
    astrometry: &psf_guard_quality::astrometry::AstrometryContext,
    items: &[QualityScanItem],
) {
    let Some(catalog) = astrometry
        .star_catalog()
        .ok()
        .filter(|catalog| catalog.attribution().contains("Gaia"))
    else {
        return;
    };
    let mut attempts = Vec::new();
    for (item, expected, ..) in items {
        let entry = {
            let store = ctx.spatial_metrics().read().unwrap();
            match store.metrics.get(&item.image_id) {
                Some(entry) if entry.filename == item.filename && entry.wants_zero_point() => {
                    entry.clone()
                }
                _ => continue,
            }
        };
        let Some(solution) = astrometry
            .validated_persisted_pixel_analysis(
                &ctx.catalog().cache_dir_path,
                item.image_id,
                *expected,
            )
            .and_then(|analysis| analysis.solution)
        else {
            continue;
        };
        let zero_point = entry.exposure_s.and_then(|exposure_s| {
            psf_guard_quality::zero_point::measure(
                &psf_guard_quality::astrometry::wcs_from_response(&solution.wcs),
                solution.image_width as usize,
                solution.image_height as usize,
                &entry.measured_stars(),
                exposure_s,
                catalog.as_ref(),
            )
        });
        attempts.push((item.image_id, zero_point));
    }
    psf_guard_quality::spatial_scan::record_zero_points(
        ctx.spatial_metrics(),
        &ctx.catalog().cache_dir_path,
        &attempts,
    );
}

/// The file a quality scan measures for this light and the revision it
/// records. A light whose own file is a calibrated copy (no raw frame yet)
/// records `calibrated:<fingerprint>` for that file. With the database's
/// option on, a light with a calibrated copy is measured from it, under the
/// same prefix; otherwise, or when no copy is on disk, from its own file.
/// The prefix is what keeps calibrated measurements out of a raw cohort. A registered copy is never measured:
/// resampling changes the stars, the HFR and the pointing.
pub fn quality_scan_source(
    ctx: &dyn QualityCatalog,
    image: &psf_stacking::models::AcquiredImage,
    target_name: &str,
    file_only: &str,
) -> Result<(PathBuf, Option<String>), AppError> {
    if let Some(revision) = rendered_artifact_mapping_revision(ctx, image)? {
        let path = find_fits_file(ctx, image, target_name, file_only)?;
        return Ok((path, Some(format!("mapping:{revision}"))));
    }
    let calibrated = |token: String| {
        format!(
            "{}{token}",
            psf_guard_quality::spatial_scan::CALIBRATED_SOURCE_PREFIX
        )
    };
    if own_file_is_calibrated(ctx, image) {
        let path = find_fits_file(ctx, image, target_name, file_only)?;
        let revision = source_file_cache_token(&path).map(calibrated);
        return Ok((path, revision));
    }
    if ctx.scan_calibrated_copies().is_on()
        && let Some(copy) = calibrated_copy_for_scan(ctx, image)
    {
        let revision = format!(
            "{}{}",
            psf_guard_quality::spatial_scan::CALIBRATED_SOURCE_PREFIX,
            copy.token
        );
        return Ok((copy.path, Some(revision)));
    }
    let path = find_fits_file(ctx, image, target_name, file_only)?;
    let revision = source_file_cache_token(&path).map(|revision| format!("file:{revision}"));
    Ok((path, revision))
}

/// The file whose header gives a light's rig and N.I.N.A. release: the
/// scan's source itself, unless that is a calibrated copy, then the
/// catalog's own light. `None` when the light's own file is the copy: its
/// software and rig keys are the calibration's, not the capture's.
pub fn light_header_path(
    ctx: &dyn QualityCatalog,
    image: &psf_stacking::models::AcquiredImage,
    target_name: &str,
    file_only: &str,
    source: &std::path::Path,
    source_revision: Option<&str>,
) -> Option<PathBuf> {
    let calibrated = source_revision.is_some_and(|revision| {
        revision.starts_with(psf_guard_quality::spatial_scan::CALIBRATED_SOURCE_PREFIX)
    });
    if !calibrated {
        return Some(source.to_path_buf());
    }
    if own_file_is_calibrated(ctx, image) {
        return None;
    }
    find_fits_file(ctx, image, target_name, file_only).ok()
}

/// Whether the light's own file is a calibrated copy: the catalog took it
/// from one because it had no raw frame.
pub fn own_file_is_calibrated(
    ctx: &dyn QualityCatalog,
    image: &psf_stacking::models::AcquiredImage,
) -> bool {
    let Some(guid) = image.guid.as_deref() else {
        return false;
    };
    let connection = ctx.catalog().db();
    let Ok(connection) = connection.lock() else {
        return false;
    };
    psf_guard_frames::frame_derivatives::derivatives_for_light(&connection, guid)
        .is_ok_and(|records| records.iter().any(|record| record.primary_source))
}

/// The light's calibrated copy with the most steps that is on disk.
pub fn calibrated_copy_for_scan(
    ctx: &dyn QualityCatalog,
    image: &psf_stacking::models::AcquiredImage,
) -> Option<ResolvedCopy> {
    let guid = image.guid.as_deref()?;
    let mut records = {
        let connection = ctx.catalog().db();
        let connection = connection.lock().ok()?;
        psf_guard_frames::frame_derivatives::derivatives_for_light(&connection, guid).ok()?
    };
    records.retain(|record| {
        record.kind == psf_studio_core::image_io::FrameKind::Calibrated && !record.primary_source
    });
    records.sort_by_key(|record| std::cmp::Reverse(record.steps.count()));
    records
        .iter()
        .find_map(|record| resolve_copy(ctx, image, &record.derivative_uuid).ok())
}

/// Scan one target's frames for quality on the calling thread, the quality
/// scan runner's: gather the frames that need spatial, astrometry or
/// satellite work, then measure them. `stop`
/// ends the scan at its next frame; what was measured is still saved.
/// Returns false when no frame needed computing.
pub fn scan_target<H: CatalogHost>(
    state: &Arc<H>,
    ctx: &dyn QualityCatalog,
    req: &SpatialScanRequest,
    priority: psf_stacking::concurrency::Priority,
    include_satellites: bool,
    stop: &psf_stacking::concurrency::Stop,
    runtime: &tokio::runtime::Handle,
) -> Result<bool, AppError> {
    use psf_guard_quality::spatial_scan as scan;

    scan::ensure_loaded(ctx.spatial_metrics(), &ctx.catalog().cache_dir_path);

    // This is an explicit user-triggered background action, so it may seed the
    // durable orbital cache for an exposure. Read-only sequence queries and
    // CLI regrading remain cache-only.
    let satellite_context = Arc::clone(state.satellites());

    // Collect this target's images together with schema-adaptive intended
    // framing. Unsupported coordinate epochs are deliberately omitted from
    // absolute grading, though the solver may still use FITS hints.
    // One target's rows, read on the runner thread; the request that queued
    // the scan does not wait for them.
    let (candidates, mapped_sources) =
        {
            let conn = ctx.catalog().db();
            let conn = conn.lock().map_err(AppError::db)?;
            let db = Database::new(&conn);

            let targets = db
                .get_targets_by_ids(&[req.target_id])
                .map_err(AppError::db)?;
            let target = targets.into_iter().next().ok_or_else(|| {
                AppError::BadRequest(format!("Target {} not found", req.target_id))
            })?;
            let target_name = target.name.clone();

            let all_images = db
                .query_images_scoped(None, None, Some(req.target_id), None, 0)
                .map_err(AppError::db)?;

            let mut resolver = psf_guard_quality::acquisition_context::FramingResolver::new(&conn)
                .map_err(AppError::db)?;
            let mut candidates = Vec::new();
            for (img, _, _) in all_images.into_iter().filter(|(img, _, _)| {
                img.target_id == req.target_id
                    && req.filter_name.as_ref().is_none_or(|f| {
                        psf_stacking::utils::filter_names_match(&img.filter_name, f)
                    })
            }) {
                let expected = resolver
                    .expected_for_grading(&conn, &img)
                    .map_err(AppError::db)?;
                candidates.push((img, target_name.clone(), expected));
            }
            let mapped_sources = psf_guard_frames::remote_mappings::mapped_light_sources(
                &conn,
                &ctx.catalog().image_dir_paths,
                candidates.iter().map(|(image, _, _)| image),
            )?;
            (candidates, mapped_sources)
        };

    // Keep the union of spatial, astrometry, and satellite work. One side may
    // already be cached while another still needs computation.
    let mut work = Vec::new();
    // Frames whose metadata never got star metrics (header-first imports):
    // once the scan has measurements, they are written back to the DB —
    // unless the caller opted out of metadata writes.
    let fill_metadata = req.fill_metadata.unwrap_or(true);
    let mut star_fill: Vec<(i32, String, String, Option<String>)> = Vec::new();
    let mut skipped_cached = 0usize;
    let force_spatial = req.force || req.force_spatial;
    let force_astrometry = req.force || req.force_astrometry;
    let force_satellites = req.force || req.force_satellites;
    // A measurement taken from a file that has changed since — a copy still
    // arriving when it was scanned, a frame replaced — does not describe the
    // pixels there now, so it is measured again. Each check reads the file's
    // metadata, which can wait on a network mount.
    let changed_sources: std::collections::HashSet<i32> = if force_spatial {
        Default::default()
    } else {
        let checks: Vec<_> = candidates
            .iter()
            .filter(|(img, _, _)| {
                mapped_sources
                    .quality_revision(psf_stacking::ids::ImageId(img.id))
                    .is_none()
            })
            .filter_map(|(img, target_name, _)| {
                let file_only = filename_from_metadata(&img.metadata)?;
                let measured_from =
                    scan::valid_entry(ctx.spatial_metrics(), img.id, &file_only)?.source_revision?;
                // Only own-file and calibrated-copy measurements can go stale
                // this way; a mapped upload has its own revision check.
                if !(measured_from.starts_with("file:")
                    || measured_from.starts_with(scan::CALIBRATED_SOURCE_PREFIX))
                {
                    return None;
                }
                Some((img.clone(), target_name.clone(), file_only, measured_from))
            })
            .collect();
        checks
            .into_iter()
            .filter(|(img, target_name, file_only, measured_from)| {
                // A changed file, or the option to measure calibrated
                // copies turned on or off, both mean another source.
                quality_scan_source(ctx, img, target_name, file_only)
                    .ok()
                    .and_then(|(_, revision)| revision)
                    .is_some_and(|now| now != *measured_from)
            })
            .map(|(img, ..)| img.id)
            .collect()
    };
    for (img, target_name, expected) in candidates {
        if stop.requested() {
            break;
        }
        let Some((file_only, fwhm)) = row_facts(&img.metadata) else {
            continue;
        };
        if fill_metadata && psf_guard_quality::spatial_scan::metadata_wants_star_fill(&img.metadata)
        {
            star_fill.push((
                img.id,
                file_only.clone(),
                img.metadata.clone(),
                mapped_sources
                    .quality_revision(psf_stacking::ids::ImageId(img.id))
                    .map(str::to_owned),
            ));
        }
        let spatial_cached = !force_spatial
            && !changed_sources.contains(&img.id)
            && scan::valid_quality_entry_for_source(
                ctx.spatial_metrics(),
                img.id,
                &file_only,
                mapped_sources.quality_revision(psf_stacking::ids::ImageId(img.id)),
                fwhm,
            )
            .is_some();
        if spatial_cached {
            skipped_cached += 1;
        }
        let cached_astrometry = (!force_astrometry)
            .then(|| {
                state.astrometry().validated_persisted_pixel_analysis(
                    &ctx.catalog().cache_dir_path,
                    img.id,
                    expected,
                )
            })
            .flatten()
            .filter(|analysis| {
                !mapped_sources.is_invalid(psf_stacking::ids::ImageId(img.id))
                    && cached_pixel_source_matches(
                        &analysis.source_fingerprint.canonical_path,
                        &file_only,
                        mapped_sources
                            .get(&img.id)
                            .map(|source| source.path.as_path()),
                    )
            });
        let astrometry_cached = cached_astrometry.is_some();
        // A frame measured and solved earlier, but never given a zero point,
        // needs neither stage again, only the cheap catalog match.
        let zero_point_pending = spatial_cached
            && astrometry_cached
            && ctx
                .spatial_metrics()
                .read()
                .unwrap()
                .metrics
                .get(&img.id)
                .is_some_and(
                    psf_guard_quality::spatial_scan::StoredSpatialMetrics::wants_zero_point,
                );
        let satellite_cached = !include_satellites
            || (!force_satellites
                && cached_astrometry.as_ref().is_some_and(|analysis| {
                    psf_guard_quality::satellites::persisted_analysis(
                        &ctx.catalog().cache_dir_path,
                        img.id,
                        analysis,
                    )
                    .is_some()
                }));
        if !spatial_cached || !astrometry_cached || !satellite_cached || zero_point_pending {
            work.push((
                img,
                target_name,
                file_only,
                expected,
                !spatial_cached,
                !astrometry_cached,
                !satellite_cached,
            ));
        }
    }

    if work.is_empty() || stop.requested() {
        // Nothing to compute, but cached measurements may still be missing
        // from imported rows (e.g. a catalog scanned before write-back
        // existed): fill them in without forcing a rescan.
        if !star_fill.is_empty() {
            fill_missing_star_metadata(ctx, &star_fill);
        }
        scan::end_preparing(ctx.spatial_metrics());
        return Ok(false);
    }

    scan::begin_scan(
        ctx.spatial_metrics(),
        req.target_id,
        req.filter_name.clone(),
        work.iter().filter(|item| item.4).count(),
        skipped_cached,
        priority == psf_stacking::concurrency::Priority::Background,
    );

    tracing::info!(
        "Quality scan started for db={} target={} ({} images, {} spatial cached)",
        ctx.catalog().id,
        req.target_id,
        work.len(),
        skipped_cached
    );

    let ctx_arc = ctx;
    let target_id = req.target_id;
    let worker_policy = state.worker_policy();
    let astrometry = Arc::clone(state.astrometry());
    let runtime_handle = runtime.clone();
    // A person's scan is interactive work for its whole run, so background
    // pre-generation yields cores and memory to it. Dropped when the scan
    // returns or panics.
    let _interactive_guard = (priority == psf_stacking::concurrency::Priority::Interactive)
        .then(|| state.begin_named_interactive_job("a quality scan"));
    let scheduling_state = Arc::clone(state);
    {
        // A panic below would leave the scan marked running; it is caught,
        // and the scan is always finalized.
        let scan_body = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // Resolve FITS paths first; unresolvable files count as errors.
            let mut items = Vec::with_capacity(work.len());
            for (
                img,
                target_name,
                file_only,
                expected,
                need_spatial,
                need_astrometry,
                need_satellite,
            ) in &work
            {
                let source_generation = psf_guard_quality::spatial_scan::source_generation(
                    ctx_arc.spatial_metrics(),
                    psf_stacking::ids::ImageId(img.id),
                );
                let resolved = quality_scan_source(ctx_arc, img, target_name, file_only).and_then(
                    |(path, source_revision)| {
                        if source_generation
                            != psf_guard_quality::spatial_scan::source_generation(
                                ctx_arc.spatial_metrics(),
                                psf_stacking::ids::ImageId(img.id),
                            )
                        {
                            return Err(AppError::Conflict(
                                "image source changed while preparing the quality scan".into(),
                            ));
                        }
                        Ok((path, source_revision))
                    },
                );
                match resolved {
                    Ok((path, source_revision)) => items.push((
                        {
                            // The rig and N.I.N.A. release come from the
                            // catalog's own light, never a calibrated copy;
                            // the scan reads its header when it measures.
                            let light_path = if *need_spatial {
                                light_header_path(
                                    ctx_arc,
                                    img,
                                    target_name,
                                    file_only,
                                    &path,
                                    source_revision.as_deref(),
                                )
                            } else {
                                None
                            };
                            psf_guard_quality::spatial_scan::ScanWorkItem::new(
                                img,
                                file_only.clone(),
                                path,
                                light_path,
                                source_generation,
                                source_revision,
                            )
                        },
                        *expected,
                        *need_spatial,
                        *need_astrometry,
                        *need_satellite,
                    )),
                    Err(error) => {
                        let mut s = ctx_arc.spatial_metrics().write().unwrap();
                        // The stage total counts only spatial work; advancing
                        // it for an astrometry-only item would overshoot it.
                        if *need_spatial {
                            s.progress.processed += 1;
                        }
                        s.progress.errors += 1;
                        s.progress.last_error = Some(match error {
                            AppError::Conflict(message) => message,
                            AppError::NotFound => format!("{file_only}: FITS file not found"),
                            other => {
                                tracing::warn!(
                                    "Source resolution failed during quality scan for image {}: {:?}",
                                    img.id,
                                    other
                                );
                                format!("{file_only}: source file could not be resolved")
                            }
                        });
                    }
                }
            }
            let spatial_items = items
                .iter()
                .filter(|item| item.2)
                .map(|item| item.0.clone())
                .collect::<Vec<_>>();
            // Size the worker pool to the machine (configured core ratio) and
            // the sensor (peak memory of one in-flight frame, probed from the
            // first resolvable file). Leaves headroom for request serving.
            let frame_pixels = items
                .first()
                .and_then(|it| psf_stacking::concurrency::probe_frame_pixels(&it.0.fits_path));
            let budget = psf_stacking::concurrency::plan_workers(
                None,
                &worker_policy,
                priority,
                frame_pixels,
            );
            // Workers come out of the budget other jobs of this priority
            // share, and go back when the scan ends.
            let lease =
                scheduling_state.lease_workers(priority, budget.workers.min(items.len().max(1)));
            // False once the server is stopping: the frames left wait for
            // the next start, and what was measured is still saved below.
            // While it waits, the scan's status names what it waits for, so
            // the header lists it as waiting rather than stalled.
            let wait_for_turn = || {
                if stop.requested() {
                    return false;
                }
                if priority != psf_stacking::concurrency::Priority::Background {
                    return !scheduling_state.shutdown().is_stopping();
                }
                scheduling_state.wait_for_interactive_work(
                    std::time::Duration::from_millis(250),
                    |waiting_for| {
                        psf_guard_quality::spatial_scan::set_waiting_for(
                            ctx_arc.spatial_metrics(),
                            waiting_for,
                        )
                    },
                )
            };
            if !spatial_items.is_empty() {
                tracing::info!(
                    "Spatial scan concurrency: {} worker(s) — {}; {}",
                    lease.workers,
                    budget.rationale,
                    lease.summary()
                );
                psf_guard_quality::spatial_scan::run_scan(
                    ctx_arc.spatial_metrics(),
                    &ctx_arc.catalog().cache_dir_path,
                    &spatial_items,
                    lease.workers,
                    &wait_for_turn,
                );
            }

            // The star-detection stage is done (fresh or cached), so imported
            // rows without star metrics can take the measured values now,
            // before the (much slower) astrometry stage.
            fill_missing_star_metadata(ctx_arc, &star_fill);

            let astrometry_items = items
                .iter()
                .filter(|item| item.3 || item.4)
                .collect::<Vec<_>>();
            if !astrometry_items.is_empty() {
                psf_guard_quality::spatial_scan::begin_astrometry_stage(
                    ctx_arc.spatial_metrics(),
                    astrometry_items.len(),
                );
                // Solves run side by side within the same budget as the
                // spatial stage; Seiza's own threads stay inside it too.
                let workers = lease.workers.min(astrometry_items.len());
                tracing::info!(
                    "Astrometry concurrency: {workers} worker(s) — {}; {}",
                    budget.rationale,
                    lease.summary()
                );
                psf_stacking::concurrency::parallel_in_pool(
                    astrometry_items.len(),
                    workers,
                    |index| {
                        let (item, expected, _, need_astrometry, need_satellite) =
                            astrometry_items[index];
                        if !wait_for_turn() {
                            return;
                        }
                        psf_guard_quality::spatial_scan::begin_astrometry_item(
                            ctx_arc.spatial_metrics(),
                            &item.filename,
                        );
                        // No per-database solve lock: the worker budget bounds the
                        // scan's memory, and an on-demand solve is interactive, so
                        // the scan waits for it before its next frame instead.
                        let outcome = if *need_astrometry {
                            astrometry.solve_image_for_quality(
                                item.image_id,
                                &item.fits_path,
                                *expected,
                            )
                        } else {
                            astrometry
                                .validated_persisted_pixel_analysis(
                                    &ctx_arc.catalog().cache_dir_path,
                                    item.image_id,
                                    *expected,
                                )
                                .ok_or_else(|| {
                                    "cached plate solution became unavailable".to_string()
                                })
                        };
                        match outcome {
                            Ok(analysis) => {
                                let attempt = analysis.solve_attempt.as_ref();
                                let solved = attempt.is_some_and(|attempt| {
                                attempt.outcome
                                    == psf_guard_quality::astrometry::AstrometryAttemptOutcome::Solved
                            });
                                let quality_failure = attempt.is_some_and(|attempt| {
                                    attempt.image_quality_evidence && !solved
                                });
                                let operational_error =
                                    if attempt.is_some_and(|attempt| attempt.cacheable) {
                                        psf_guard_quality::astrometry::persist_pixel_analysis(
                                            &ctx_arc.catalog().cache_dir_path,
                                            &analysis,
                                        )
                                        .err()
                                    } else if !solved && !quality_failure {
                                        analysis.error.clone()
                                    } else {
                                        None
                                    };
                                if *need_satellite && solved {
                                    match runtime_handle.block_on(
                                        satellite_context.load_for_exposure(&item.fits_path),
                                    ) {
                                        Ok(snapshot) => {
                                            if let Err(error) =
                                                psf_guard_quality::satellites::predict_tracks(
                                                    item.image_id,
                                                    &item.fits_path,
                                                    &analysis,
                                                    &snapshot,
                                                )
                                                .and_then(|prediction| {
                                                    psf_guard_quality::satellites::persist_analysis(
                                                        &ctx_arc.catalog().cache_dir_path,
                                                        &prediction,
                                                    )
                                                })
                                            {
                                                tracing::warn!(
                                                    "Satellite prediction unavailable for {}: {}",
                                                    item.filename,
                                                    error
                                                );
                                            }
                                        }
                                        Err(error) => tracing::warn!(
                                            "Satellite elements unavailable for {}: {}",
                                            item.filename,
                                            error
                                        ),
                                    }
                                }
                                psf_guard_quality::spatial_scan::record_astrometry_result(
                                    ctx_arc.spatial_metrics(),
                                    &item.filename,
                                    solved,
                                    quality_failure,
                                    operational_error,
                                );
                            }
                            Err(error) => {
                                psf_guard_quality::spatial_scan::record_astrometry_result(
                                    ctx_arc.spatial_metrics(),
                                    &item.filename,
                                    false,
                                    false,
                                    Some(error),
                                )
                            }
                        }
                    },
                );
            }
            record_frame_zero_points(ctx_arc, &astrometry, &items);
            psf_guard_quality::spatial_scan::finalize_scan(ctx_arc.spatial_metrics());
        }));
        if scan_body.is_err() {
            tracing::error!(
                "Spatial scan panicked for db={} target={}; finalizing progress",
                ctx_arc.catalog().id,
                target_id
            );
            psf_guard_quality::spatial_scan::finalize_scan(ctx_arc.spatial_metrics());
        } else {
            tracing::info!(
                "Quality scan finished for db={} target={}",
                ctx_arc.catalog().id,
                target_id
            );
        }
    }
    Ok(true)
}

/// Write scan-measured star count and HFR into `acquiredimage.metadata` for
/// frames that imported without them, so an imported catalog carries the same
/// star metadata a N.I.N.A. catalog does. `pending` is `(image id, filename,
/// metadata JSON as read, mapped source revision)`. The patch fills only missing keys — a measured
/// N.I.N.A. value is never overwritten — and a row that changed since it was
/// read is left alone.
pub fn fill_missing_star_metadata(
    ctx: &dyn QualityCatalog,
    pending: &[(i32, String, String, Option<String>)],
) -> usize {
    use psf_guard_quality::spatial_scan as scan;

    let patches: Vec<(i32, &String, String, Option<String>)> = pending
        .iter()
        .filter_map(|(image_id, filename, metadata, mapped_source_revision)| {
            let entry = scan::valid_quality_entry_for_source(
                ctx.spatial_metrics(),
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
    let mut conn = match psf_guard_core::scheduler_connection::open_scheduler_connection(
        &ctx.catalog().database_path,
    ) {
        Ok(conn) => conn,
        Err(e) => {
            tracing::warn!(
                "Star-metadata fill skipped for db={}: {}",
                ctx.catalog().id,
                e
            );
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
            tracing::warn!(
                "Star-metadata fill skipped for db={}: {}",
                ctx.catalog().id,
                e
            );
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
            tracing::warn!(
                "Star-metadata fill skipped for db={}: {}",
                ctx.catalog().id,
                e
            );
            return 0;
        }
    };
    let mapped_sources = match psf_guard_frames::remote_mappings::mapped_light_sources(
        &transaction,
        &ctx.catalog().image_dir_paths,
        images.iter(),
    ) {
        Ok(sources) => sources,
        Err(e) => {
            tracing::warn!(
                "Star-metadata provenance check skipped for db={}: {:?}",
                ctx.catalog().id,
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
        tracing::warn!(
            "Star-metadata fill commit failed for db={}: {}",
            ctx.catalog().id,
            e
        );
        return 0;
    }
    if filled > 0 {
        tracing::info!(
            "Filled measured star metrics into {} imported image(s) (db={})",
            filled,
            ctx.catalog().id
        );
    }
    filled
}
