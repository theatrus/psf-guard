//! A person's quality scan of a target. The scan itself is in
//! `crate::quality_scan_work`.

use crate::api::*;
use crate::host::CatalogHost;
use crate::organized::RouteCatalog;
use crate::quality_catalog::QualityCatalog;
use axum::{
    extract::{Query, State},
    Json,
};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_quality::quality_merge::row_facts;
use psf_stacking::db::Database;
use std::sync::Arc;

/// The route's catalog with its quality work, or 404 when it closed while
/// the request ran.
fn quality_catalog<H: CatalogHost>(
    state: &H,
    ctx: &RouteCatalog,
) -> Result<Arc<dyn QualityCatalog>, AppError> {
    state
        .quality_catalog(&ctx.catalog().id)
        .ok_or(AppError::NotFound)
}

/// POST /api/db/{db_id}/analysis/spatial-scan
///
/// Queue a person's quality scan of a target's frames on the database's
/// quality scan runner, and return at once. Scans a person requested run
/// before the database-wide analysis. `started` is false only while the
/// server shuts down. The progress shows the scan as preparing until the
/// runner has found the frames that need computing; a scan that finds none
/// finishes without measuring. Poll GET on the same path for progress.
pub async fn start_spatial_scan<H: CatalogHost>(
    State(state): State<Arc<H>>,
    route: RouteCatalog,
    Json(req): Json<crate::quality_scans::SpatialScanRequest>,
) -> Result<Json<ApiResponse<SpatialScanStatusResponse>>, AppError> {
    let ctx = quality_catalog(&*state, &route)?;
    // One indexed lookup, so a request for a target that is not there fails
    // at once; the runner reads the target's frames later.
    {
        let target_id = req.target_id;
        let found = ctx
            .catalog()
            .read(move |conn| {
                psf_stacking::db::targets::by_ids(&Database::new(conn), &[target_id])
                    .map_err(AppError::db)
            })
            .await?;
        if found.is_empty() {
            return Err(AppError::BadRequest(format!(
                "Target {} not found",
                req.target_id
            )));
        }
    }
    let started = crate::quality_scans::queue_scan(&state, Arc::clone(&ctx), req);
    let (progress, cached_count) =
        psf_guard_quality::spatial_scan::progress_snapshot(ctx.spatial_metrics());
    Ok(Json(ApiResponse::success(SpatialScanStatusResponse {
        started,
        progress,
        cached_count,
        scope: None,
    })))
}

/// GET /api/db/{db_id}/analysis/spatial-scan — progress + store size.
pub async fn get_spatial_scan_progress<H: CatalogHost>(
    State(state): State<Arc<H>>,
    route: RouteCatalog,
    Query(query): Query<SpatialScanStatusQuery>,
) -> Result<Json<ApiResponse<SpatialScanStatusResponse>>, AppError> {
    let ctx = quality_catalog(&*state, &route)?;
    use psf_guard_quality::spatial_scan as scan;

    scan::ensure_loaded(ctx.spatial_metrics(), &ctx.catalog().cache_dir_path);
    let scope = if let Some(target_id) = query.target_id {
        let images = ctx
            .catalog()
            .read(move |conn| {
                psf_stacking::db::images::query_scoped(
                    &Database::new(conn),
                    None,
                    None,
                    Some(target_id),
                    None,
                    0,
                )
                .map_err(AppError::db)
            })
            .await?;
        let mut total_frames = 0usize;
        let mut new_frames = 0usize;
        let mut outdated_frames = 0usize;
        let store = ctx.spatial_metrics().read().unwrap();
        for (image, _, _) in images.into_iter().filter(|(image, _, _)| {
            query.filter_name.as_ref().is_none_or(|filter| {
                psf_stacking::utils::filter_names_match(&image.filter_name, filter)
            })
        }) {
            let Some((filename, fwhm)) = row_facts(&image.metadata) else {
                continue;
            };
            total_frames += 1;
            match store.metrics.get(&image.id) {
                Some(entry) if scan::quality_entry_is_current(entry, &filename, fwhm) => {}
                Some(entry) if entry.filename == filename => outdated_frames += 1,
                _ => new_frames += 1,
            }
        }
        drop(store);
        let pending_frames = new_frames + outdated_frames;
        Some(QualityScanScopeStatus {
            target_id,
            filter_name: query.filter_name,
            total_frames,
            pending_frames,
            new_frames,
            outdated_frames,
            needs_analysis: pending_frames > 0,
        })
    } else {
        None
    };
    let (mut progress, cached_count) = scan::progress_snapshot(ctx.spatial_metrics());
    // Between one scan's end and the next's start, a queued scan still runs
    // as far as a page following it is concerned.
    if !progress.running && crate::quality_scans::scan_queued(&*state, &*ctx) {
        progress.running = true;
    }
    Ok(Json(ApiResponse::success(SpatialScanStatusResponse {
        started: progress.running,
        progress,
        cached_count,
        scope,
    })))
}
