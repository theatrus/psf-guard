//! Listing images and one image's details, and grading them.

use crate::api::*;
use crate::files::FileCatalog;
use crate::frame_files::*;
use crate::frame_query::{Evidence, Light, Selection, FIELDS};
use crate::image_artifacts::*;
use crate::organized::{OrganizedCatalog, RouteCatalog};
use crate::routes::{display_project_name, nights_view};
use axum::response::{IntoResponse, Response};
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

pub async fn query_fields(_ctx: RouteCatalog) -> impl IntoResponse {
    Json(ApiResponse::success(FIELDS))
}

pub async fn get_images<H: GradingHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Query(params): Query<ImageQuery>,
) -> Response {
    list(state, ctx, params).await.into_response()
}
pub async fn post_images<H: GradingHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Json(params): Json<ImageQuery>,
) -> Response {
    list(state, ctx, params).await.into_response()
}

/// Views already have thumbnails and metadata for their menus. Send only
/// the matching IDs, once for the entire selection, without paging it.
pub async fn matching_ids<H: GradingHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Json(params): Json<ImageQuery>,
) -> Response {
    let selection = match parse(&params) {
        Ok(selection) => selection,
        Err(error) => return invalid(error),
    };
    match select(
        &state,
        &ctx,
        &params,
        selection,
        |selection, lights, nights, evidence| {
            selection
                .indices(&lights, nights, evidence)
                .into_iter()
                .map(|i| lights[i].0.id)
                .collect::<Vec<_>>()
        },
    )
    .await
    {
        Err(e) => e.into_response(),
        Ok(ids) => Json(ApiResponse::success(ids)).into_response(),
    }
}

fn parse(params: &ImageQuery) -> Result<Selection, frame_query::Error> {
    Selection::parse(
        params.scope.as_deref().unwrap_or_default(),
        params.expression.as_deref().unwrap_or_default(),
        params.sort.as_deref().unwrap_or_default(),
    )
}

fn invalid(e: frame_query::Error) -> Response {
    (
        axum::http::StatusCode::BAD_REQUEST,
        Json(serde_json::json!({
            "error": {
                "code": "invalid_expression",
                "message": e.message,
                "position": e.position,
                "input": e.input,
            }
        })),
    )
        .into_response()
}

/// A view needs just IDs. API clients can ask for query fields or a
/// page of full image records. All three read the same evidence and rows.
async fn select<H: GradingHost, T: Send + 'static>(
    state: &Arc<H>,
    ctx: &RouteCatalog,
    params: &ImageQuery,
    selection: Selection,
    collect: impl FnOnce(Selection, Vec<Light>, &psf_stacking::calibration::LightNights, &Evidence) -> T
        + Send
        + 'static,
) -> Result<T, AppError> {
    let project = params.project_id;
    let target = params.target_id;
    let mut evidence = Evidence::default();
    if selection.needs_analysis() {
        let overrides = params.scoring.clone().unwrap_or_default();
        let (analysis, metrics) = crate::routes::sequence::analyze(
            RouteCatalog(ctx.0.clone()),
            SequenceAnalysisQuery {
                project_id: project.filter(|_| target.is_none()),
                target_id: target,
                all_projects: project.is_none() && target.is_none(),
                penalty_satellite: overrides.penalty_satellite,
                penalty_pointing: overrides.penalty_pointing,
                penalty_temporal: overrides.penalty_temporal,
                penalty_hfr_rise: overrides.penalty_hfr_rise,
                penalty_star_loss: overrides.penalty_star_loss,
                hfr_reject_above: overrides.hfr_reject_above,
                star_count_reject_below: overrides.star_count_reject_below,
                star_source: overrides.star_source,
                ..Default::default()
            },
            true,
        )
        .await?;
        evidence.metrics = metrics;
        evidence.scores = analysis
            .sequences
            .into_iter()
            .flat_map(|s| s.images)
            .map(|s| (s.image_id, s))
            .collect();
    }
    let stack = || {
        state
            .catalog(&ctx.catalog().id)
            .map(psf_guard_stack_preview::catalog::RouteCatalog)
            .ok_or(AppError::NotFound)
    };
    if selection.needs("calibration") {
        use psf_guard_calibration::health::{get_light_marks, LightMarksQuery};
        if let Some(health) = get_light_marks(
            State(state.clone()),
            stack()?,
            Query(LightMarksQuery {
                project_id: project,
            }),
        )
        .await?
        .0
        .data
        {
            for mark in health.lights {
                let level = serde_json::to_value(mark.level).unwrap_or_default();
                let codes = serde_json::to_value(mark.codes).unwrap_or_default();
                let codes = codes
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(",");
                evidence.marks.insert(
                    mark.image_id,
                    (
                        level.as_str().unwrap_or_default().into(),
                        format!(",{codes},"),
                    ),
                );
            }
        }
    }
    if selection.needs("flat") {
        use psf_guard_calibration::flat_group_use::{get_flat_group_use, UseQuery};
        // The group key can also identify a session in a merged group.
        let Some(key) = params.group.as_deref() else {
            return Err(AppError::BadRequest(
                "Choose a flat group to query its lights".into(),
            ));
        };
        if let Some(view) = get_flat_group_use(
            State(state.clone()),
            stack()?,
            Query(UseQuery {
                group: Some(key.into()),
            }),
        )
        .await?
        .0
        .data
        {
            if !view.computed || (view.refreshing && view.group_found.is_none()) {
                return Err(AppError::Busy("Finding the flat group's lights".into()));
            }
            for group in view.groups {
                for project in group.projects {
                    let flagged: std::collections::HashSet<_> =
                        project.flagged_ids.into_iter().collect();
                    for id in project.image_ids {
                        evidence
                            .groups
                            .insert(id, (key.into(), flagged.contains(&id)));
                    }
                }
            }
        }
    }
    let status = params
        .status
        .as_deref()
        .filter(|s| *s != "all")
        .map(parse_grading_status)
        .transpose()?;
    let view = nights_view(params.nights.as_deref());
    let filter = params.filter_name.clone();
    let (mut lights, nights) = ctx
        .read(move |ctx, conn| {
            let lights = psf_stacking::db::images::query_scoped(
                &Database::new(conn),
                status,
                project,
                target,
                None,
                0,
            )
            .map_err(AppError::db)?;
            let nights = psf_guard_core::exposure_groups::cached_light_nights(
                ctx.stack_catalog().exposure_groups_cache(),
                conn,
                view,
            )?;
            Ok::<_, AppError>((lights, nights))
        })
        .await?;
    // Release the catalog reader before parsing metadata or reducing columns.
    tokio::task::spawn_blocking(move || {
        if let Some(wanted) = filter.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            lights.retain(|(l, _, _)| l.filter_name.eq_ignore_ascii_case(wanted));
        }
        collect(selection, lights, &nights, &evidence)
    })
    .await
    .map_err(|e| AppError::InternalError(e.to_string()))
}

async fn list<H: GradingHost>(
    state: Arc<H>,
    ctx: RouteCatalog,
    params: ImageQuery,
) -> Result<Response, Response> {
    let mut selection = parse(&params).map_err(invalid)?;
    let offset = params.offset.unwrap_or_default().max(0) as usize;
    let limit = params.limit.unwrap_or(100).max(0) as usize;
    if let Some(fields) = &params.fields {
        selection.project(fields).map_err(invalid)?;
        let records = select(
            &state,
            &ctx,
            &params,
            selection,
            move |selection, lights, nights, evidence| {
                selection.projected(&lights, nights, evidence, offset, limit)
            },
        )
        .await
        .map_err(IntoResponse::into_response)?;
        return Ok(Json(ApiResponse::success(records)).into_response());
    }
    let page = if selection.active() || params.filter_name.is_some() {
        Some(
            select(
                &state,
                &ctx,
                &params,
                selection,
                move |selection, lights, nights, evidence| {
                    let indices = selection.indices(&lights, nights, evidence);
                    indices
                        .into_iter()
                        .skip(offset)
                        .take(limit)
                        .map(|i| lights[i].clone())
                        .collect()
                },
            )
            .await
            .map_err(IntoResponse::into_response)?,
        )
    } else {
        None
    };
    render(ctx, params, page)
        .await
        .map(IntoResponse::into_response)
        .map_err(IntoResponse::into_response)
}

async fn render(
    ctx: RouteCatalog,
    params: ImageQuery,
    page: Option<Vec<crate::frame_query::Light>>,
) -> Result<Json<ApiResponse<Vec<ImageResponse>>>, AppError> {
    use crate::frame_shapes::{Candidate, SetupKey};

    // Read the catalog first, then read the files for the frames' sizes
    // once the read has finished.
    let (mut response, setups, candidates) = ctx
        .read(move |ctx, conn| {
            let db = Database::new(conn);

            let ambiguous_names =
                psf_stacking::db::projects::ambiguous_names(&db).map_err(AppError::db)?;

            let images = match &page {
                Some(rows) => rows.clone(),
                None => psf_stacking::db::images::query_scoped(
                    &db,
                    params
                        .status
                        .as_deref()
                        .filter(|s| *s != "all")
                        .map(parse_grading_status)
                        .transpose()?,
                    params.project_id,
                    params.target_id,
                    Some(params.limit.unwrap_or(100).max(0) as usize),
                    params.offset.unwrap_or_default().max(0) as usize,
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
