//! A light frame's plate solve and its predicted satellites.

use crate::host::CatalogHost;
use axum::{
    extract::{Path, State},
    Json,
};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_stack_preview::catalog::resolve_astrometry_input;
use psf_guard_stack_preview::catalog::RouteCatalog;
use std::sync::Arc;

/// Header-only catalog association and embedded-WCS overlay geometry for one
/// image. This stays separate from image metadata so provenance, partial
/// capability, and later plate-solve results retain a typed contract.
pub async fn get_image_astrometry<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Path((_db_id, image_id)): Path<(String, i32)>,
) -> Result<Json<ApiResponse<psf_guard_quality::astrometry::AstrometryAnalysis>>, AppError> {
    let (fits_path, expected_target) = resolve_astrometry_input(&ctx.0, psf_stacking::ids::ImageId(image_id)).await?;
    let cache_dir = ctx.catalog().cache_dir_path.clone();
    let astrometry = Arc::clone(state.astrometry());
    let guard = state.begin_named_interactive_job("a plate solve");
    let analysis = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        astrometry
            .analyze_image(psf_stacking::ids::ImageId(image_id), &fits_path, expected_target)
            .map(|analysis| astrometry.with_cached_solution(&cache_dir, analysis))
            .map(
                |analysis| psf_guard_quality::astrometry::AstrometryAnalysis {
                    // Empty when the file names no camera: asked, and none found.
                    camera: Some(
                        psf_guard_quality::image_analysis::FitsImage::extract_camera_model(
                            &fits_path,
                        )
                        .unwrap_or_default(),
                    ),
                    ..analysis
                },
            )
    })
    .await
    .map_err(|error| AppError::InternalError(format!("Image astrometry task failed: {error}")))?
    .map_err(AppError::BadRequest)?;
    Ok(Json(ApiResponse::success(analysis)))
}

/// Decode pixels and run Seiza's hinted solver with a blind fallback. The
/// successful WCS is persisted in the per-database cache and immediately
/// returned in the same contract consumed by the shared overlay component.
pub async fn solve_image_astrometry<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Path((_db_id, image_id)): Path<(String, i32)>,
) -> Result<Json<ApiResponse<psf_guard_quality::astrometry::AstrometryAnalysis>>, AppError> {
    let _solve_guard = ctx.astrometry_solve_mutex().lock().await;
    let (fits_path, expected_target) = resolve_astrometry_input(&ctx.0, psf_stacking::ids::ImageId(image_id)).await?;
    let cache_dir = ctx.catalog().cache_dir_path.clone();
    let astrometry = Arc::clone(state.astrometry());
    let guard = state.begin_named_interactive_job("a plate solve");
    let analysis = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let fresh = astrometry.analyze_image(psf_stacking::ids::ImageId(image_id), &fits_path, expected_target)?;
        let cached = astrometry.with_cached_solution(&cache_dir, fresh);
        let (analysis, newly_solved) = if cached.solution.is_some() {
            (cached, false)
        } else {
            (
                astrometry.solve_image(psf_stacking::ids::ImageId(image_id), &fits_path, expected_target)?,
                true,
            )
        };
        if newly_solved
            && analysis
                .solve_attempt
                .as_ref()
                .is_some_and(|attempt| attempt.cacheable)
        {
            psf_guard_quality::astrometry::persist_pixel_analysis(&cache_dir, &analysis)?;
        }
        Ok::<_, String>(psf_guard_quality::astrometry::AstrometryAnalysis {
            // Empty when the file names no camera: asked, and none found.
            camera: Some(
                psf_guard_quality::image_analysis::FitsImage::extract_camera_model(&fits_path)
                    .unwrap_or_default(),
            ),
            ..analysis
        })
    })
    .await
    .map_err(|error| AppError::InternalError(format!("Plate solve task failed: {error}")))?
    .map_err(AppError::BadRequest)?;
    Ok(Json(ApiResponse::success(analysis)))
}

/// Return a source- and WCS-validated cached satellite prediction without
/// refreshing orbital elements or performing propagation.
pub async fn get_image_satellites<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Path((_db_id, image_id)): Path<(String, i32)>,
) -> Result<Json<ApiResponse<psf_guard_quality::satellites::SatelliteAnalysisStatus>>, AppError> {
    let (fits_path, expected_target) = resolve_astrometry_input(&ctx.0, psf_stacking::ids::ImageId(image_id)).await?;
    let cache_dir = ctx.catalog().cache_dir_path.clone();
    let astrometry = Arc::clone(state.astrometry());
    let guard = state.begin_named_interactive_job("a satellite prediction");
    let analysis = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        astrometry
            .analyze_image(psf_stacking::ids::ImageId(image_id), &fits_path, expected_target)
            .map(|analysis| astrometry.with_cached_solution(&cache_dir, analysis))
            .map(|astrometry| {
                psf_guard_quality::satellites::persisted_analysis(&cache_dir, psf_stacking::ids::ImageId(image_id), &astrometry)
            })
    })
    .await
    .map_err(|error| {
        AppError::InternalError(format!("Satellite cache validation task failed: {error}"))
    })?
    .map_err(AppError::BadRequest)?;
    Ok(Json(ApiResponse::success(
        psf_guard_quality::satellites::SatelliteAnalysisStatus {
            analysis,
            orbital_elements_cached: state.satellites().has_cached_elements(),
        },
    )))
}

/// Ensure a pixel WCS, explicitly refresh/load orbital elements, predict all
/// clipped tracks during this single exposure, and persist the result for
/// later sequence grading. Orbital prediction and bounded pixel alignment are
/// returned as separate evidence.
pub async fn predict_image_satellites<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Path((_db_id, image_id)): Path<(String, i32)>,
) -> Result<Json<ApiResponse<psf_guard_quality::satellites::SatelliteAnalysis>>, AppError> {
    let (fits_path, expected_target) = resolve_astrometry_input(&ctx.0, psf_stacking::ids::ImageId(image_id)).await?;
    let cache_dir = ctx.catalog().cache_dir_path.clone();
    let astrometry = Arc::clone(state.astrometry());
    let guard = state.begin_named_interactive_job("a satellite prediction");
    let validation_path = fits_path.clone();
    tokio::task::spawn_blocking(move || {
        psf_guard_quality::satellites::validate_exposure(&validation_path)
    })
    .await
    .map_err(|error| {
        AppError::InternalError(format!("Satellite exposure validation failed: {error}"))
    })?
    .map_err(AppError::BadRequest)?;
    let astrometry_analysis = {
        let _solve_guard = ctx.astrometry_solve_mutex().lock().await;
        let solve_path = fits_path.clone();
        let solve_cache = cache_dir.clone();
        tokio::task::spawn_blocking(move || {
            let fresh = astrometry.analyze_image(psf_stacking::ids::ImageId(image_id), &solve_path, expected_target)?;
            let cached = astrometry.with_cached_solution(&solve_cache, fresh);
            let (analysis, newly_solved) = if cached.solution.is_some() {
                (cached, false)
            } else {
                (
                    astrometry.solve_image(psf_stacking::ids::ImageId(image_id), &solve_path, expected_target)?,
                    true,
                )
            };
            if newly_solved
                && analysis
                    .solve_attempt
                    .as_ref()
                    .is_some_and(|attempt| attempt.cacheable)
            {
                psf_guard_quality::astrometry::persist_pixel_analysis(&solve_cache, &analysis)?;
            }
            Ok::<_, String>(analysis)
        })
        .await
        .map_err(|error| {
            AppError::InternalError(format!("Satellite plate solve task failed: {error}"))
        })?
        .map_err(AppError::BadRequest)?
    };

    state
        .satellites()
        .load_for_exposure(&fits_path)
        .await
        .map_err(AppError::BadRequest)?;
    let satellite_context = Arc::clone(state.satellites());
    let prediction_path = fits_path;
    let prediction_cache = cache_dir;
    let prediction = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let snapshot = satellite_context
            .cached_for_exposure(&prediction_path)?
            .ok_or_else(|| "no cached satellite elements are available".to_string())?;
        let analysis = psf_guard_quality::satellites::predict_tracks(
            psf_stacking::ids::ImageId(image_id),
            &prediction_path,
            &astrometry_analysis,
            &snapshot,
        )?;
        psf_guard_quality::satellites::persist_analysis(&prediction_cache, &analysis)?;
        Ok::<_, String>(analysis)
    })
    .await
    .map_err(|error| AppError::InternalError(format!("Satellite prediction task failed: {error}")))?
    .map_err(AppError::BadRequest)?;
    Ok(Json(ApiResponse::success(prediction)))
}
