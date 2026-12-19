//! Handlers for astrometry catalogs, a light frame's solve and its predicted satellites.

use super::*;

/// Report which Seiza resources are configured and can be opened. Normal
/// capability checks are bounded header/index opens, not exhaustive scans.
pub async fn get_astrometry_capabilities(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResponse<crate::astrometry::AstrometryCapabilities>>, AppError> {
    let astrometry = Arc::clone(&state.astrometry);
    let capabilities = tokio::task::spawn_blocking(move || astrometry.capabilities())
        .await
        .map_err(|error| {
            AppError::InternalError(format!("Astrometry capability task failed: {error}"))
        })?;
    Ok(Json(ApiResponse::success(capabilities)))
}

/// Exhaustively validate every configured Seiza catalog. This deliberately
/// runs on the blocking pool and participates in the interactive-work gauge.
pub async fn validate_astrometry_catalogs(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResponse<crate::astrometry::AstrometryValidationReport>>, AppError> {
    let guard = state.begin_named_interactive_job("a star catalog check");
    let astrometry = Arc::clone(&state.astrometry);
    let report = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        astrometry.try_validate_all()
    })
    .await
    .map_err(|error| {
        AppError::InternalError(format!("Astrometry validation task failed: {error}"))
    })?
    .map_err(AppError::BadRequest)?;
    Ok(Json(ApiResponse::success(report)))
}

/// Report the current background Seiza catalog installation.
pub async fn get_astrometry_catalog_install(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResponse<crate::server::catalog_install::CatalogInstallStatus>>, AppError> {
    Ok(Json(ApiResponse::success(state.installs.catalogs.status())))
}

/// Download and install one hosted Seiza catalog package. The destination is
/// the server's own configured catalog directory, so it takes no path from
/// the client and an editor may start it. The work continues after the
/// request returns.
pub async fn start_astrometry_catalog_install(
    State(state): State<Arc<AppState>>,
    Json(request): Json<crate::server::catalog_install::CatalogInstallRequest>,
) -> Result<Json<ApiResponse<crate::server::catalog_install::CatalogInstallStatus>>, AppError> {
    use crate::server::catalog_install::{gaia_dr4_cells, CatalogInstallPreset};
    let output_dir = state.astrometry.catalog_install_dir();
    // Checked before the job starts, so a bad request is refused at once.
    let cells = match request.preset {
        CatalogInstallPreset::GaiaDr4 => Some(
            gaia_dr4_cells(&request.gaia_dr4_cells)
                .map_err(AppError::BadRequest)?
                .to_vec(),
        ),
        _ => None,
    };
    let guard = state.begin_named_interactive_job("a star catalog installation");
    let status = match cells {
        Some(cells) => {
            state
                .installs
                .catalogs
                .start_gaia_dr4(cells, output_dir, guard, &state.shutdown)
        }
        None => state.installs.catalogs.start(
            request.preset,
            output_dir,
            state.astrometry.catalog_one_folder(),
            guard,
            &state.shutdown,
        ),
    };
    Ok(Json(ApiResponse::success(status)))
}

/// The Gaia DR4 sky cells a picture touches, as its calibration report
/// lists them.
#[derive(Debug, serde::Deserialize)]
pub struct GaiaDr4OfferRequest {
    pub cells: Vec<u16>,
}

/// How long the check waits for Seiza's inventory.
pub(super) const GAIA_DR4_OFFER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// What Seiza publishes of Gaia DR4 for a picture's sky cells, and what
/// of it the server's catalog directory lacks: the size a preview card
/// shows before it installs anything. It reads Seiza's inventory, a small
/// file, over the network.
pub async fn check_gaia_dr4_offer(
    State(state): State<Arc<AppState>>,
    Json(request): Json<GaiaDr4OfferRequest>,
) -> Result<Json<ApiResponse<crate::server::catalog_install::GaiaDr4Offer>>, AppError> {
    let cells = crate::server::catalog_install::gaia_dr4_cells(&request.cells)
        .map_err(AppError::BadRequest)?;
    let folder = state.astrometry.catalog_install_dir();
    let offer = tokio::time::timeout(
        GAIA_DR4_OFFER_TIMEOUT,
        crate::server::catalog_install::gaia_dr4_offer(cells, &folder),
    )
    .await
    .map_err(|_| {
        AppError::InternalError("Seiza's catalog inventory did not answer in time".into())
    })?
    .map_err(|error| {
        AppError::InternalError(format!(
            "Seiza's catalog inventory could not be read: {error}"
        ))
    })?;
    Ok(Json(ApiResponse::success(offer.into())))
}

/// Stop the star catalog installation under way. Files already installed
/// stay. Replies whether one was running.
pub async fn stop_astrometry_catalog_install(
    State(state): State<Arc<AppState>>,
) -> Json<ApiResponse<bool>> {
    Json(ApiResponse::success(state.installs.catalogs.stop()))
}

/// Header-only catalog association and embedded-WCS overlay geometry for one
/// image. This stays separate from image metadata so provenance, partial
/// capability, and later plate-solve results retain a typed contract.
pub async fn get_image_astrometry(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db_id, image_id)): Path<(String, i32)>,
) -> Result<Json<ApiResponse<crate::astrometry::AstrometryAnalysis>>, AppError> {
    let (fits_path, expected_target) =
        resolve_astrometry_input(&ctx.stack_catalog(), image_id).await?;
    let cache_dir = ctx.cache_dir_path.clone();
    let astrometry = Arc::clone(&state.astrometry);
    let guard = state.begin_named_interactive_job("a plate solve");
    let analysis = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        astrometry
            .analyze_image(image_id, &fits_path, expected_target)
            .map(|analysis| astrometry.with_cached_solution(&cache_dir, analysis))
            .map(|analysis| crate::astrometry::AstrometryAnalysis {
                // Empty when the file names no camera: asked, and none found.
                camera: Some(
                    crate::image_analysis::FitsImage::extract_camera_model(&fits_path)
                        .unwrap_or_default(),
                ),
                ..analysis
            })
    })
    .await
    .map_err(|error| AppError::InternalError(format!("Image astrometry task failed: {error}")))?
    .map_err(AppError::BadRequest)?;
    Ok(Json(ApiResponse::success(analysis)))
}

/// Decode pixels and run Seiza's hinted solver with a blind fallback. The
/// successful WCS is persisted in the per-database cache and immediately
/// returned in the same contract consumed by the shared overlay component.
pub async fn solve_image_astrometry(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db_id, image_id)): Path<(String, i32)>,
) -> Result<Json<ApiResponse<crate::astrometry::AstrometryAnalysis>>, AppError> {
    let _solve_guard = ctx.astrometry_solve_mutex.lock().await;
    let (fits_path, expected_target) =
        resolve_astrometry_input(&ctx.stack_catalog(), image_id).await?;
    let cache_dir = ctx.cache_dir_path.clone();
    let astrometry = Arc::clone(&state.astrometry);
    let guard = state.begin_named_interactive_job("a plate solve");
    let analysis = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let fresh = astrometry.analyze_image(image_id, &fits_path, expected_target)?;
        let cached = astrometry.with_cached_solution(&cache_dir, fresh);
        let (analysis, newly_solved) = if cached.solution.is_some() {
            (cached, false)
        } else {
            (
                astrometry.solve_image(image_id, &fits_path, expected_target)?,
                true,
            )
        };
        if newly_solved
            && analysis
                .solve_attempt
                .as_ref()
                .is_some_and(|attempt| attempt.cacheable)
        {
            crate::astrometry::persist_pixel_analysis(&cache_dir, &analysis)?;
        }
        Ok::<_, String>(crate::astrometry::AstrometryAnalysis {
            // Empty when the file names no camera: asked, and none found.
            camera: Some(
                crate::image_analysis::FitsImage::extract_camera_model(&fits_path)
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
pub async fn get_image_satellites(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db_id, image_id)): Path<(String, i32)>,
) -> Result<Json<ApiResponse<crate::satellites::SatelliteAnalysisStatus>>, AppError> {
    let (fits_path, expected_target) =
        resolve_astrometry_input(&ctx.stack_catalog(), image_id).await?;
    let cache_dir = ctx.cache_dir_path.clone();
    let astrometry = Arc::clone(&state.astrometry);
    let guard = state.begin_named_interactive_job("a satellite prediction");
    let analysis = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        astrometry
            .analyze_image(image_id, &fits_path, expected_target)
            .map(|analysis| astrometry.with_cached_solution(&cache_dir, analysis))
            .map(|astrometry| {
                crate::satellites::persisted_analysis(&cache_dir, image_id, &astrometry)
            })
    })
    .await
    .map_err(|error| {
        AppError::InternalError(format!("Satellite cache validation task failed: {error}"))
    })?
    .map_err(AppError::BadRequest)?;
    Ok(Json(ApiResponse::success(
        crate::satellites::SatelliteAnalysisStatus {
            analysis,
            orbital_elements_cached: state.satellites.has_cached_elements(),
        },
    )))
}

/// Ensure a pixel WCS, explicitly refresh/load orbital elements, predict all
/// clipped tracks during this single exposure, and persist the result for
/// later sequence grading. Orbital prediction and bounded pixel alignment are
/// returned as separate evidence.
pub async fn predict_image_satellites(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db_id, image_id)): Path<(String, i32)>,
) -> Result<Json<ApiResponse<crate::satellites::SatelliteAnalysis>>, AppError> {
    let (fits_path, expected_target) =
        resolve_astrometry_input(&ctx.stack_catalog(), image_id).await?;
    let cache_dir = ctx.cache_dir_path.clone();
    let astrometry = Arc::clone(&state.astrometry);
    let guard = state.begin_named_interactive_job("a satellite prediction");
    let validation_path = fits_path.clone();
    tokio::task::spawn_blocking(move || crate::satellites::validate_exposure(&validation_path))
        .await
        .map_err(|error| {
            AppError::InternalError(format!("Satellite exposure validation failed: {error}"))
        })?
        .map_err(AppError::BadRequest)?;
    let astrometry_analysis = {
        let _solve_guard = ctx.astrometry_solve_mutex.lock().await;
        let solve_path = fits_path.clone();
        let solve_cache = cache_dir.clone();
        tokio::task::spawn_blocking(move || {
            let fresh = astrometry.analyze_image(image_id, &solve_path, expected_target)?;
            let cached = astrometry.with_cached_solution(&solve_cache, fresh);
            let (analysis, newly_solved) = if cached.solution.is_some() {
                (cached, false)
            } else {
                (
                    astrometry.solve_image(image_id, &solve_path, expected_target)?,
                    true,
                )
            };
            if newly_solved
                && analysis
                    .solve_attempt
                    .as_ref()
                    .is_some_and(|attempt| attempt.cacheable)
            {
                crate::astrometry::persist_pixel_analysis(&solve_cache, &analysis)?;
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
        .satellites
        .load_for_exposure(&fits_path)
        .await
        .map_err(AppError::BadRequest)?;
    let satellite_context = Arc::clone(&state.satellites);
    let prediction_path = fits_path;
    let prediction_cache = cache_dir;
    let prediction = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let snapshot = satellite_context
            .cached_for_exposure(&prediction_path)?
            .ok_or_else(|| "no cached satellite elements are available".to_string())?;
        let analysis = crate::satellites::predict_tracks(
            image_id,
            &prediction_path,
            &astrometry_analysis,
            &snapshot,
        )?;
        crate::satellites::persist_analysis(&prediction_cache, &analysis)?;
        Ok::<_, String>(analysis)
    })
    .await
    .map_err(|error| AppError::InternalError(format!("Satellite prediction task failed: {error}")))?
    .map_err(AppError::BadRequest)?;
    Ok(Json(ApiResponse::success(prediction)))
}

pub(crate) async fn resolve_astrometry_input(
    ctx: &Arc<dyn crate::server::stack_preview::catalog::StackCatalog>,
    image_id: i32,
) -> Result<(PathBuf, Option<(f64, f64)>), AppError> {
    let (image, file_only, target_name) = resolve_image_meta(&**ctx, image_id)?;
    let expected_target = {
        let conn = ctx.catalog().db();
        let conn = conn.lock().map_err(AppError::db)?;
        crate::acquisition_context::load(&conn, &image)
            .map_err(AppError::db)?
            .expected_for_grading()
    };
    let catalog = Arc::clone(ctx);
    let fits_path = tokio::task::spawn_blocking(move || {
        catalog.find_frame_file(&image, &target_name, &file_only)
    })
    .await
    .map_err(|error| {
        AppError::InternalError(format!("FITS source resolution task failed: {error}"))
    })??;
    Ok((fits_path, expected_target))
}
