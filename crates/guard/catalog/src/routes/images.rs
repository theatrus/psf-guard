//! Listing images and one image's details, and grading them.

use crate::api::*;
use crate::files::FileCatalog;
use crate::frame_files::*;
use crate::image_artifacts::*;
use crate::organized::{OrganizedCatalog, RouteCatalog};
use crate::routes::{display_project_name, nights_view};
use axum::{
    extract::{Path, Query, State},
    Json,
};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::image_artifacts::*;
use psf_stacking::db::Database;
use psf_stacking::ids::DatabaseId;
use psf_stacking::ids::{ImageId, ProjectId};
use psf_stacking::models::GradingStatus;
use std::sync::Arc;

/// The server that records grades: a grade changes which lights calibration
/// health judges and which frames the automatic stacks use.
pub trait GradingHost:
    psf_guard_calibration::host::CalibrationHost + psf_guard_stack_preview::host::StackHost
{
}

impl<H> GradingHost for H where
    H: psf_guard_calibration::host::CalibrationHost + psf_guard_stack_preview::host::StackHost
{
}

pub async fn get_images(
    ctx: RouteCatalog,
    Query(params): Query<ImageQuery>,
) -> Result<Json<ApiResponse<Vec<ImageResponse>>>, AppError> {
    use crate::frame_shapes::{Candidate, SetupKey};

    // Read the catalog first, then read the files for the frames' sizes
    // once the read has finished.
    let (mut response, setups, candidates) = ctx
        .read(move |ctx, conn| {
            let db = Database::new(conn);

            let ambiguous_names =
                psf_stacking::db::projects::ambiguous_names(&db).map_err(AppError::db)?;

            // Convert status string to GradingStatus enum
            let status_filter = params.status.as_ref().and_then(|s| match s.as_str() {
                "pending" => Some(GradingStatus::Pending),
                "accepted" => Some(GradingStatus::Accepted),
                "rejected" => Some(GradingStatus::Rejected),
                _ => None,
            });

            let offset = params.offset.unwrap_or(0).max(0) as usize;
            let limit = params.limit.unwrap_or(100).max(0) as usize;
            let filter_name = params
                .filter_name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty());
            let images = match filter_name {
                // The scoped query cannot filter by filter name, so page after it.
                Some(wanted) => psf_stacking::db::images::query_scoped(
                    &db,
                    status_filter,
                    params.project_id,
                    params.target_id,
                    None,
                    0,
                )
                .map_err(AppError::db)?
                .into_iter()
                .filter(|(image, _, _)| image.filter_name.eq_ignore_ascii_case(wanted))
                .skip(offset)
                .take(limit)
                .collect(),
                None => psf_stacking::db::images::query_scoped(
                    &db,
                    status_filter,
                    params.project_id,
                    params.target_id,
                    Some(limit),
                    offset,
                )
                .map_err(AppError::db)?,
            };

            let mut exposure_groups = std::collections::HashMap::new();
            let projects: std::collections::HashSet<_> = images
                .iter()
                .map(|(image, _, _)| image.project_id)
                .collect();
            for project_id in projects {
                exposure_groups.insert(
                    project_id,
                    psf_guard_core::exposure_groups::cached_groups(
                        ctx.stack_catalog().exposure_groups_cache(),
                        conn,
                        project_id,
                        params.mosaic,
                    )?,
                );
            }

            let guids: Vec<&str> = images
                .iter()
                .filter_map(|(image, _, _)| image.guid.as_deref())
                .collect();
            let mut copies = psf_guard_frames::frame_derivatives::derivatives_for_lights(
                conn, &guids,
            )
            .map_err(|error| AppError::InternalError(format!("reading copies: {error:#}")))?;
            // Each light's observing night, split at its rig's local noon, so every
            // view groups and marks nights from this one answer.
            let light_nights = psf_guard_core::exposure_groups::cached_light_nights(
                ctx.stack_catalog().exposure_groups_cache(),
                conn,
                nights_view(params.nights.as_deref()),
            )?;

            // Each frame's camera setup, and a few frames of each to read the size
            // from. A delayed remote upload may still be arriving: not one of them.
            let mut setups = Vec::with_capacity(images.len());
            let mut candidates: std::collections::HashMap<SetupKey, Vec<Candidate>> =
                std::collections::HashMap::new();

            let response: Vec<ImageResponse> = images
                .into_iter()
                .map(|(img, proj_name, target_name)| {
                    let copies = img
                        .guid
                        .as_deref()
                        .and_then(|guid| copies.remove(guid))
                        .unwrap_or_default()
                        .iter()
                        .map(ImageCopy::from)
                        .collect();
                    let metadata: serde_json::Value = serde_json::from_str(&img.metadata)
                        .unwrap_or(serde_json::Value::Object(serde_json::Map::new()));

                    let setup = SetupKey::of(&img, &metadata);
                    let file_name = metadata["FileName"]
                        .as_str()
                        .and_then(|name| name.split(&['\\', '/'][..]).next_back())
                        .filter(|name| !name.is_empty());
                    if let Some(file_name) = file_name
                        && !ctx.files().requires_delayed_file_identity(img.id)
                    {
                        let frames = candidates.entry(setup.clone()).or_default();
                        if frames.len() < 3 {
                            frames.push(Candidate {
                                image: img.clone(),
                                target_name: target_name.clone(),
                                file_name: file_name.to_string(),
                            });
                        }
                    }
                    setups.push(setup);

                    let project_display_name = match img.profile_id.as_ref() {
                        Some(profile_id) => {
                            display_project_name(&proj_name, profile_id, &ambiguous_names)
                        }
                        None => proj_name.clone(),
                    };

                    ImageResponse {
                        id: img.id,
                        exposure_group: exposure_groups
                            .get(&img.project_id)
                            .and_then(|groups| groups.by_image.get(&img.id))
                            .cloned(),
                        project_id: img.project_id,
                        project_name: proj_name,
                        project_display_name,
                        target_id: img.target_id,
                        target_name,
                        night: img
                            .acquired_date
                            .map(|at| light_nights.night_of(img.profile_id.as_deref(), at)),
                        acquired_date: img.acquired_date,
                        filter_name: img.filter_name,
                        grading_status: img.grading_status,
                        reject_reason: img.reject_reason,
                        metadata,
                        filesystem_path: None, // Not calculated for bulk operations for performance
                        copies,
                        frame_size: None,
                    }
                })
                .collect();
            Ok::<_, AppError>((response, setups, candidates))
        })
        .await?;

    // One header per camera setup, kept for the life of the server.
    let resolver_ctx = std::sync::Arc::clone(&ctx.0);
    let sizes = crate::frame_shapes::sizes_for(
        &ctx.files().frame_shapes,
        candidates,
        move |frame: &Candidate| {
            find_fits_file(
                &resolver_ctx,
                &frame.image,
                &frame.target_name,
                &frame.file_name,
            )
            .ok()
        },
    )
    .await;
    for (image, setup) in response.iter_mut().zip(&setups) {
        image.frame_size = sizes
            .get(setup)
            .cloned()
            .map(crate::frame_shapes::FrameSize::for_viewer);
    }

    Ok(Json(ApiResponse::success(response)))
}

/// A frame's pixel statistics and the camera's header values, which the
/// image detail adds to the frame's metadata, with keys capitalized like
/// the metadata's own.
#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct FrameStatistics {
    min: f64,
    max: f64,
    mean: f64,
    median: f64,
    std_dev: f64,
    mad: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    camera: Option<String>,
}

pub async fn get_image(
    ctx: RouteCatalog,
    Path((_db_id, image_id)): Path<(DatabaseId, ImageId)>,
) -> Result<Json<ApiResponse<ImageResponse>>, AppError> {
    use psf_guard_quality::image_analysis::FitsImage;

    // Get image data from database first (before any async operations)
    let (image, proj_name, target_name, mut metadata, ambiguous_names, exposure_group) = ctx
        .read(move |ctx, conn| {
            let db = Database::new(conn);

            let ambiguous_names =
                psf_stacking::db::projects::ambiguous_names(&db).map_err(AppError::db)?;

            let images =
                psf_stacking::db::images::by_ids(&db, &[image_id]).map_err(AppError::db)?;

            let image = images.into_iter().next().ok_or(AppError::NotFound)?;

            // Get project and target names
            let scoped_images = psf_stacking::db::images::query_scoped(
                &db,
                None,
                Some(image.project_id),
                Some(image.target_id),
                None,
                0,
            )
            .map_err(AppError::db)?;

            let (_, proj_name, target_name) = scoped_images
                .into_iter()
                .find(|(img, _, _)| img.id == image_id)
                .ok_or(AppError::NotFound)?;

            let metadata: serde_json::Value = serde_json::from_str(&image.metadata)
                .unwrap_or(serde_json::Value::Object(serde_json::Map::new()));

            let exposure_group = psf_guard_core::exposure_groups::cached_project_groups(
                ctx.stack_catalog().exposure_groups_cache(),
                conn,
                image.project_id,
            )?
            .by_image
            .get(&image.id)
            .cloned();
            Ok::<_, AppError>((
                image,
                proj_name,
                target_name,
                metadata,
                ambiguous_names,
                exposure_group,
            ))
        })
        .await?;

    // Try to resolve the filesystem path for the FITS file
    let delayed_probe = ctx.files().delayed_file_probe(image.id);
    let resolved_fits_path = if let Some(filename) = metadata["FileName"].as_str() {
        let file_only = filename.split(&['\\', '/'][..]).next_back();
        if delayed_probe == crate::files::DelayedFileProbe::Wait {
            None
        } else if let Some(file_only) = file_only {
            let resolved = if delayed_probe == crate::files::DelayedFileProbe::Probe {
                find_fits_file_cached_async(&ctx.0, &image, &target_name, file_only).await
            } else {
                find_fits_file_async(&ctx.0, &image, &target_name, file_only).await
            };
            // Detail metadata remains usable for a missing or ambiguous
            // source; preview generation-status carries the terminal message.
            resolved.ok().filter(|path| {
                delayed_probe != crate::files::DelayedFileProbe::Probe
                    || ctx.files().delayed_source_is_stable(image.id, path)
            })
        } else {
            None
        }
    } else {
        None
    };

    let filesystem_path_string = resolved_fits_path
        .as_ref()
        .map(|path| path.to_string_lossy().to_string());
    // The detail view draws the optical area of a frame whose rig hides
    // overscan; one header read tells which.
    let frame_size = match resolved_fits_path.clone() {
        Some(path) => tokio::task::spawn_blocking(move || {
            crate::frame_shapes::read_frame_size(&path)
                .map(crate::frame_shapes::FrameSize::for_viewer)
        })
        .await
        .ok()
        .flatten(),
        None => None,
    };

    // Statistics are keyed by both scheduler identity and the resolved source
    // fingerprint. A same-ID remote path update or a copy that resumes after a
    // stable prefix therefore cannot reuse statistics from the old pixels.
    let stats_cache = resolved_fits_path.as_ref().and_then(|fits_path| {
        source_file_cache_token(fits_path).map(|source_token| {
            let filename = format!(
                "stats_v2_{}_{}_{}_{}_{}_{}.json",
                image_id,
                image.project_id,
                image.target_id,
                image.acquired_date.unwrap_or(0),
                image_file_identity_cache_token(&image),
                source_token,
            );
            (
                ctx.catalog().cache_dir_path.join("stats").join(filename),
                source_token,
            )
        })
    });
    if let Some((stats_cache_path, _)) = stats_cache.as_ref()
        && let Some(parent) = stats_cache_path.parent()
    {
        let _ = tokio::fs::create_dir_all(parent).await;
    }

    let cached_fits_stats = if let Some((stats_cache_path, _)) = stats_cache.as_ref() {
        let cached = tokio::fs::read_to_string(stats_cache_path)
            .await
            .ok()
            .and_then(|cached_data| serde_json::from_str::<serde_json::Value>(&cached_data).ok());
        if cached.is_none() && stats_cache_path.is_file() {
            let _ = tokio::fs::remove_file(stats_cache_path).await;
        }
        cached
    } else {
        None
    };
    let fits_stats = if cached_fits_stats.is_some() {
        cached_fits_stats
    } else if let (Some(fits_path), Some((stats_cache_path, source_token))) =
        (resolved_fits_path.as_ref(), stats_cache.as_ref())
    {
        // Calculate statistics from FITS file
        if let Ok(fits) = FitsImage::from_file(fits_path) {
            let stats = fits.calculate_basic_statistics();

            // Extract temperature and camera model from FITS headers
            let temperature = FitsImage::extract_temperature(fits_path);
            let camera_model = FitsImage::extract_camera_model(fits_path);

            let stats_json = serde_json::to_value(FrameStatistics {
                min: stats.min,
                max: stats.max,
                mean: stats.mean,
                median: stats.median,
                std_dev: stats.std_dev,
                mad: stats.mad,
                temperature,
                camera: camera_model,
            })
            .unwrap_or_default();

            // Do not publish statistics if the source changed while it was
            // decoded. The next request will use the new fingerprint key.
            if source_file_cache_token(fits_path).as_ref() != Some(source_token) {
                None
            } else {
                if let Ok(cached_data) = serde_json::to_string(&stats_json) {
                    let _ = write_cache_atomic(stats_cache_path, cached_data.as_bytes()).await;
                }
                Some(stats_json)
            }
        } else {
            None
        }
    } else {
        None
    };

    // Merge statistics into metadata if available
    if let (Some(stats), Some(metadata_obj)) = (fits_stats, metadata.as_object_mut())
        && let Some(stats_obj) = stats.as_object()
    {
        for (key, value) in stats_obj {
            metadata_obj.insert(key.clone(), value.clone());
        }
    }

    let project_display_name = match image.profile_id.as_ref() {
        Some(profile_id) => display_project_name(&proj_name, profile_id, &ambiguous_names),
        None => proj_name.clone(),
    };
    let copies = image_copies_on_disk(&ctx.0, &image).await?;

    let response = ImageResponse {
        exposure_group,
        id: image.id,
        project_id: image.project_id,
        project_name: proj_name,
        project_display_name,
        target_id: image.target_id,
        target_name,
        // The grid's list carries the night; the detail walks its groups.
        night: None,
        acquired_date: image.acquired_date,
        filter_name: image.filter_name,
        grading_status: image.grading_status,
        reject_reason: image.reject_reason,
        metadata,
        filesystem_path: filesystem_path_string,
        copies,
        // The detail draws the frame itself; only the grid needs the hint.
        frame_size,
    };

    Ok(Json(ApiResponse::success(response)))
}

/// A light's copies, each checked against the image folders.
pub(super) async fn image_copies_on_disk(
    ctx: &Arc<dyn OrganizedCatalog>,
    image: &psf_stacking::models::AcquiredImage,
) -> Result<Vec<ImageCopy>, AppError> {
    let Some(guid) = image.guid.clone() else {
        return Ok(Vec::new());
    };
    let ctx = Arc::clone(ctx);
    tokio::task::spawn_blocking(move || {
        let records = ctx.catalog().read_blocking(|conn| {
            psf_guard_frames::frame_derivatives::derivatives_for_light(conn, &guid)
                .map_err(|error| AppError::InternalError(format!("reading copies: {error:#}")))
        })?;
        if records.is_empty() {
            return Ok(Vec::new());
        }
        let tree = crate::refresh::directory_tree(&*ctx).map_err(|error| {
            AppError::InternalError(format!("listing image folders: {error:#}"))
        })?;
        Ok(records
            .iter()
            .map(|record| ImageCopy {
                available: Some(
                    tree.find_file(&record.file_name)
                        .and_then(|candidates| {
                            psf_guard_frames::frame_derivatives::resolve_record_path(
                                record, candidates,
                            )
                        })
                        .is_some(),
                ),
                ..ImageCopy::from(record)
            })
            .collect())
    })
    .await
    .map_err(|error| AppError::InternalError(format!("copy lookup failed: {error}")))?
}

pub async fn update_image_grade<H: GradingHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Path((_db_id, image_id)): Path<(DatabaseId, ImageId)>,
    Json(request): Json<UpdateGradeRequest>,
) -> Result<Json<ApiResponse<()>>, AppError> {
    ctx.write(move |ctx, conn| {
        let db = Database::new(conn);

        let status = match request.status.as_str() {
            "pending" => GradingStatus::Pending,
            "accepted" => GradingStatus::Accepted,
            "rejected" => GradingStatus::Rejected,
            _ => return Err(AppError::BadRequest("Invalid status".to_string())),
        };

        psf_stacking::db::grades::set(&db, image_id, status, request.reason.as_deref())
            .map_err(AppError::db)?;
        note_grade_changes(&state, ctx, &db, &[image_id]);

        Ok(Json(ApiResponse::success(())))
    })
    .await
}

/// A grade change queues a refresh of the project's remembered stack
/// previews, after the grading delay so an interactive pass settles first,
/// and a calibration health pass.
fn note_grade_changes<H: GradingHost>(
    state: &Arc<H>,
    ctx: &dyn OrganizedCatalog,
    db: &Database,
    image_ids: &[ImageId],
) {
    // A rejected light leaves the lights calibration health judges. The
    // pass works out only the projects whose key changed, and accepting a
    // light changes none.
    psf_guard_calibration::health::request(state, &ctx.catalog().key());
    let projects: std::collections::HashSet<ProjectId> =
        match psf_stacking::db::images::by_ids(db, image_ids) {
            Ok(images) => images.into_iter().map(|image| image.project_id).collect(),
            Err(error) => {
                tracing::warn!("could not find the projects of regraded images: {error}");
                return;
            }
        };
    state.auto_stacks().touch_projects(
        &ctx.catalog().id,
        projects,
        psf_guard_stack_preview::automatic::RefreshReason::Grade,
    );
}

pub(super) fn parse_grading_status(status: &str) -> Result<GradingStatus, AppError> {
    match status {
        "pending" => Ok(GradingStatus::Pending),
        "accepted" => Ok(GradingStatus::Accepted),
        "rejected" => Ok(GradingStatus::Rejected),
        _ => Err(AppError::BadRequest(format!("Invalid status: {status}"))),
    }
}

pub(super) fn grading_status_label(status: i32) -> &'static str {
    match status {
        1 => "accepted",
        2 => "rejected",
        _ => "pending",
    }
}

/// Grade many images in one request and one database transaction. A grid
/// selection of thousands of frames was previously one HTTP round trip and
/// one SQLite write transaction per image. Returns the grades it replaced
/// so the client records undo state without fetching every image first.
pub async fn batch_update_image_grades<H: GradingHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Json(request): Json<BatchGradeRequest>,
) -> Result<Json<ApiResponse<BatchGradeResponse>>, AppError> {
    const MAX_BATCH: usize = 20_000;
    if request.updates.is_empty() {
        return Err(AppError::BadRequest("No updates in batch".to_string()));
    }
    if request.updates.len() > MAX_BATCH {
        return Err(AppError::BadRequest(format!(
            "Batch exceeds {MAX_BATCH} images; split the request"
        )));
    }
    let mut updates = Vec::with_capacity(request.updates.len());
    for entry in &request.updates {
        updates.push((
            entry.image_id,
            parse_grading_status(&entry.status)?,
            entry.reason.clone(),
        ));
    }

    Ok(Json(ApiResponse::success(
        apply_grades(&state, &ctx, updates).await?,
    )))
}

/// Write grades and return what they replaced, for undo; then refresh what
/// depends on grades.
pub async fn apply_grades<H: GradingHost>(
    state: &Arc<H>,
    ctx: &RouteCatalog,
    updates: Vec<(ImageId, GradingStatus, Option<String>)>,
) -> Result<BatchGradeResponse, AppError> {
    if updates.is_empty() {
        return Ok(BatchGradeResponse {
            updated: 0,
            previous: Vec::new(),
        });
    }
    let state = Arc::clone(state);
    ctx.write(move |ctx, conn| write_grades(&state, ctx, conn, &updates))
        .await
}

/// [`apply_grades`] on the writer connection.
fn write_grades<H: GradingHost>(
    state: &Arc<H>,
    ctx: &dyn OrganizedCatalog,
    conn: &rusqlite::Connection,
    updates: &[(ImageId, GradingStatus, Option<String>)],
) -> Result<BatchGradeResponse, AppError> {
    let db = Database::new(conn);

    // Record what the batch replaces before writing. Chunk the reads to
    // stay far below SQLite's bound-variable limit.
    let ids: Vec<ImageId> = updates.iter().map(|(id, _, _)| *id).collect();
    let mut previous = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(500) {
        for image in psf_stacking::db::images::by_ids(&db, chunk).map_err(AppError::db)? {
            previous.push(BatchGradeEntry {
                image_id: image.id,
                status: grading_status_label(image.grading_status).to_string(),
                reason: image.reject_reason.clone(),
            });
        }
    }

    psf_stacking::db::grades::set_many(&db, updates).map_err(AppError::db)?;
    let changed: Vec<ImageId> = previous.iter().map(|entry| entry.image_id).collect();
    note_grade_changes(state, ctx, &db, &changed);

    Ok(BatchGradeResponse {
        updated: updates.len(),
        previous,
    })
}
