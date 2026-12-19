//! Image previews, a frame's pixels for the reviewer's readout, and its
//! detected stars. Finding the frame's file is in `server::frame_files`.

use crate::api::*;
use crate::frame_files::*;
use crate::image_artifacts::*;
use crate::image_previews::PreviewHost;
use crate::organized::RouteCatalog;
use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::Response,
    Json,
};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::image_artifacts::*;
use psf_stacking::db::Database;
use std::sync::Arc;

// Image preview endpoint. Cache hit → 200 PNG; miss → enqueue on the bounded
// interactive queue and return 202 (never generates inside the request).
pub async fn get_image_preview<H: PreviewHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Path((_db_id, image_id)): Path<(String, i32)>,
    Query(options): Query<PreviewOptions>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let size = options.size.as_deref().unwrap_or("screen");
    let stretch = options.stretch.unwrap_or(true);
    let midtone = options.midtone.unwrap_or(0.2);
    let shadow = options.shadow.unwrap_or(-2.8);
    let color = options
        .color
        .unwrap_or_else(|| state.image_previews().color_default());

    let (image, file_only, target_name) = resolve_image_meta(ctx.catalog(), psf_stacking::ids::ImageId(image_id))?;
    let mapping_revision = rendered_artifact_mapping_revision(&*ctx.0, &image)?;
    let copy = resolve_copy_async(&ctx.0, &image, options.copy.as_deref()).await?;
    let cache_key = with_copy(
        preview_cache_key(
            &image,
            &file_only,
            PreviewLook {
                size,
                stretch,
                midtone,
                shadow,
                color,
            },
            mapping_revision.as_deref(),
        ),
        copy.as_ref(),
    );
    let cache_path = artifact_cache_path(
        ctx.catalog(),
        "previews",
        &cache_key,
        state.image_previews().encoding(),
    )?;
    if let Some(copy) = copy {
        if cache_path.exists() {
            return serve_cached_png(&cache_path, &headers).await;
        }
        state.image_previews().queue.enqueue(
            &state,
            crate::preview_queue::GenJob {
                fits_path: copy.path,
                cache_path,
                kind: crate::preview_queue::GenKind::Preview {
                    midtone,
                    shadow,
                    max_dimensions: psf_guard_core::preview_generation::max_dimensions_for_size(
                        size,
                    ),
                    color,
                },
                encoding: state.image_previews().encoding(),
            },
        );
        return Ok(generating_response());
    }

    let delayed_probe = ctx.files().delayed_file_probe(image.id);
    if delayed_probe == crate::files::DelayedFileProbe::NotPending && cache_path.exists() {
        return serve_cached_png(&cache_path, &headers).await;
    }

    // Miss: resolve the source (404 if truly missing), hand generation to the
    // bounded interactive queue, and tell the client to poll.
    if delayed_probe == crate::files::DelayedFileProbe::Wait {
        return Ok(generating_response());
    }
    let source = if delayed_probe == crate::files::DelayedFileProbe::Probe {
        find_fits_file_cached_async(&ctx.0, &image, &target_name, &file_only).await
    } else {
        find_fits_file_async(&ctx.0, &image, &target_name, &file_only).await
    };
    let fits_path = match source {
        Ok(path) => path,
        Err(AppError::NotFound) if delayed_probe == crate::files::DelayedFileProbe::Probe => {
            return Ok(generating_response());
        }
        Err(error) => return Err(error),
    };
    if !ctx
        .files()
        .delayed_source_is_stable(image.id, &fits_path)
    {
        return Ok(generating_response());
    }
    if delayed_probe == crate::files::DelayedFileProbe::Probe
        && state
            .image_previews()
            .queue
            .tracked_cache_matches_source(&cache_path, &fits_path)?
    {
        if ctx
            .files()
            .complete_delayed_file_probe(image.id, &fits_path)
        {
            return serve_cached_png(&cache_path, &headers).await;
        }
        return Ok(generating_response());
    }
    state.image_previews().queue.enqueue(
        &state,
        crate::preview_queue::GenJob {
            fits_path,
            cache_path,
            kind: crate::preview_queue::GenKind::Preview {
                midtone,
                shadow,
                max_dimensions: psf_guard_core::preview_generation::max_dimensions_for_size(size),
                color,
            },
            encoding: state.image_previews().encoding(),
        },
    );
    Ok(generating_response())
}

/// GET …/images/{id}/window: a rectangle of the frame's file, or of one of
/// its copies, for the image reviewer's pointer readout.
pub async fn get_image_window(
    ctx: RouteCatalog,
    Path((_db_id, image_id)): Path<(String, i32)>,
    Query(copy_query): Query<CopyQuery>,
    Query(window): Query<psf_guard_core::pixel_window::WindowQuery>,
) -> Result<Json<ApiResponse<psf_guard_core::pixel_window::PixelWindowResponse>>, AppError> {
    let (image, file_only, target_name) = resolve_image_meta(ctx.catalog(), psf_stacking::ids::ImageId(image_id))?;
    let path = match resolve_copy_async(&ctx.0, &image, copy_query.copy.as_deref()).await? {
        Some(copy) => copy.path,
        None => find_fits_file_async(&ctx.0, &image, &target_name, &file_only).await?,
    };
    psf_guard_core::pixel_window::read(path, window).await
}

pub async fn get_image_stars(
    ctx: RouteCatalog,
    Path((_db_id, image_id)): Path<(String, i32)>,
    Query(copy_query): Query<CopyQuery>,
) -> Result<Json<ApiResponse<StarDetectionResponse>>, AppError> {
    use psf_guard_quality::image_analysis::FitsImage;
    use seiza_stars::hocus_focus_star_detection::detect_stars_hocus_focus;
    use seiza_stars::psf_fitting::PSFType;

    // Get image metadata from database
    let (image, file_only, target_name) = {
        let conn = ctx.catalog().db();
        let conn = conn.lock().map_err(AppError::db)?;
        let db = Database::new(&conn);

        let images = db.get_images_by_ids(&[psf_stacking::ids::ImageId(image_id)]).map_err(AppError::db)?;

        let image = images.into_iter().next().ok_or(AppError::NotFound)?;

        // Get target name
        let targets = db
            .get_targets_by_ids(&[image.target_id])
            .map_err(AppError::db)?;

        let target = targets.into_iter().next().ok_or(AppError::NotFound)?;
        let target_name = target.name.clone();

        let metadata: serde_json::Value = serde_json::from_str(&image.metadata)
            .map_err(|_| AppError::BadRequest("Invalid metadata".to_string()))?;

        let filename = metadata["FileName"]
            .as_str()
            .ok_or_else(|| AppError::BadRequest("No filename in metadata".to_string()))?;

        let file_only = filename
            .split(&['\\', '/'][..])
            .next_back()
            .ok_or_else(|| AppError::BadRequest("Invalid filename format".to_string()))?
            .to_string();

        (image, file_only, target_name)
    };

    let (fits_path, source_token) =
        match resolve_copy_async(&ctx.0, &image, copy_query.copy.as_deref()).await? {
            // A copy's results sit beside the light's under its own token.
            Some(copy) => (
                copy.path,
                format!("{}_copy_{}", copy.token, copy.record.derivative_uuid),
            ),
            None => {
                let fits_path =
                    find_fits_file_async(&ctx.0, &image, &target_name, &file_only).await?;
                let source_token = source_file_cache_token(&fits_path)
                    .ok_or_else(|| AppError::Conflict("Source file is not ready".to_string()))?;
                (fits_path, source_token)
            }
        };

    // Create comprehensive cache key for star detection results. v2: the
    // detector picks a telescope-class preset from the frame's headers, so
    // v1 entries (fixed defaults) are stale for wide/long rigs.
    let cache_key = star_detection_cache_key(&image, &file_only, &source_token);
    let cache_manager = ctx.catalog().cache();
    cache_manager
        .ensure_category_dir("stars")
        .map_err(|e| AppError::InternalError(format!("Failed to create cache directory: {}", e)))?;
    let cache_path = cache_manager.get_cached_path("stars", &cache_key, "json");

    // Check if cached version exists
    if cache_manager.is_cached(&cache_path) {
        if let Ok(cached_data) = tokio::fs::read_to_string(&cache_path).await
            && let Ok(mut response) = serde_json::from_str::<StarDetectionResponse>(&cached_data)
        {
            psf_guard_core::cache::note_served_soon(&cache_path);
            // The tilt analysis is derived, cheap, and versionless: compute
            // it on serve rather than trusting what an older build cached.
            if let (Some(width), Some(height)) = (response.width, response.height) {
                let (cells, tilt) = crate::api::tilt_analysis(&response.stars, width, height);
                response.cells = cells;
                response.tilt = Some(tilt);
            }
            return Ok(Json(ApiResponse::success(response)));
        }
        let _ = tokio::fs::remove_file(&cache_path).await;
    }

    // Move expensive operations to spawn_blocking
    let fits_path_str = fits_path.to_string_lossy().to_string();
    let (stars, detected_count, average_hfr, average_fwhm, frame_width, frame_height) =
        tokio::task::spawn_blocking(move || {
            // Load FITS file
            let fits = FitsImage::from_file(std::path::Path::new(&fits_path_str))?;

            // Telescope-class preset from the frame's headers, with the
            // endpoint's PSF fitting on top.
            let (mut params, _class) = psf_guard_quality::star_detection::params_for_frame_path(
                std::path::Path::new(&fits_path_str),
            );
            params.psf_type = PSFType::Moffat4;

            let detection_result =
                detect_stars_hocus_focus(&fits.data, fits.width, fits.height, &params);

            // Convert to API response format
            let stars: Vec<StarInfo> = detection_result
                .stars
                .iter()
                .map(|star| {
                    // Major-axis direction in [0, π): the fit may express
                    // the same ellipse as either sigma being larger, and
                    // clients averaging directions must not see the two
                    // forms 90° apart. The rule this handler used to spell
                    // out now lives on the model itself.
                    let (eccentricity, theta) = match &star.psf_model {
                        Some(psf) => (psf.eccentricity, Some(psf.major_axis_theta())),
                        None => (0.0, None),
                    };

                    StarInfo {
                        x: star.position.0,
                        y: star.position.1,
                        hfr: star.hfr,
                        fwhm: star.fwhm,
                        brightness: star.brightness,
                        eccentricity,
                        theta,
                    }
                })
                .collect();

            Ok::<(Vec<StarInfo>, usize, f64, f64, usize, usize), anyhow::Error>((
                stars,
                detection_result.stars.len(),
                detection_result.average_hfr,
                detection_result.average_fwhm,
                fits.width,
                fits.height,
            ))
        })
        .await
        .map_err(|e| AppError::InternalError(format!("Star detection task panicked: {}", e)))?
        .map_err(|e| AppError::InternalError(format!("Failed to detect stars: {}", e)))?;

    let (cells, tilt) = crate::api::tilt_analysis(&stars, frame_width, frame_height);
    let response = StarDetectionResponse {
        detected_stars: detected_count,
        average_hfr,
        average_fwhm,
        width: Some(frame_width),
        height: Some(frame_height),
        stars,
        cells,
        tilt: Some(tilt),
    };

    // Save to cache
    let cached_data = serde_json::to_string(&response)
        .map_err(|_| AppError::InternalError("Failed to serialize response".to_string()))?;

    if source_file_cache_token(&fits_path).as_deref() != Some(source_token.as_str()) {
        return Err(AppError::Conflict(
            "Source file changed during star detection; retry shortly".to_string(),
        ));
    }
    write_cache_atomic(&cache_path, cached_data.as_bytes())
        .await
        .map_err(|_| AppError::InternalError("Failed to write cache".to_string()))?;

    Ok(Json(ApiResponse::success(response)))
}
