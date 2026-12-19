//! The color preview routes: the catalog of what a target can compose, a
//! job's state, and its image, FITS file and plate solution.

use super::super::{
    StackJobState, StackPreviewImageQuery, StackPreviewImageSize, StackPreviewManager,
    MAX_REMEMBERED_JOBS,
};
use super::prepare::validate_request;
use super::sources::{
    availability, collect_sources, color_job_outdated_reason, load_latest_colors,
    load_latest_stacks,
};
use super::storage::{
    color_fits_path, color_manifest_path, color_original_preview_path, color_preview_path,
    persist_latest_color,
};
use super::{emission, StackColorCatalog, StackColorJob, StackColorRequest};
use crate::server::stack_preview::catalog::RouteCatalog;
use crate::server::stack_preview::catalog::StackCatalog;
use crate::server::stack_preview::host::StackHost;
use axum::extract::{Path, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::file_body::file_body;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

impl<S: StackHost> StackPreviewManager<S> {
    /// Whether another queued or running composition than `except` prepares
    /// the inputs `input_id` names.
    pub(super) fn color_inputs_in_flight(&self, input_id: &str, except: &str) -> bool {
        self.color_jobs.lock().unwrap().values().any(|job| {
            job.job_id != except
                && matches!(job.state, StackJobState::Queued | StackJobState::Running)
                && job.linear_input_id.as_deref() == Some(input_id)
        })
    }

    pub(in crate::server::stack_preview) fn get_color(
        &self,
        job_id: &str,
    ) -> Option<StackColorJob> {
        self.color_jobs.lock().unwrap().get(job_id).cloned()
    }

    pub(in crate::server::stack_preview) fn insert_color(&self, job: StackColorJob) -> bool {
        let mut jobs = self.color_jobs.lock().unwrap();
        if jobs.len() >= MAX_REMEMBERED_JOBS && !jobs.contains_key(&job.job_id) {
            let Some(oldest) = jobs
                .values()
                .filter(|entry| {
                    matches!(
                        entry.state,
                        StackJobState::Completed
                            | StackJobState::Failed
                            | StackJobState::Cancelled
                            | StackJobState::Replaced
                    )
                })
                .min_by_key(|entry| entry.created_unix_seconds)
                .map(|entry| entry.job_id.clone())
            else {
                return false;
            };
            jobs.remove(&oldest);
        }
        jobs.insert(job.job_id.clone(), job);
        true
    }

    pub(in crate::server::stack_preview) fn update_color(
        &self,
        job_id: &str,
        update: impl FnOnce(&mut StackColorJob),
    ) {
        if let Some(job) = self.color_jobs.lock().unwrap().get_mut(job_id) {
            update(job);
        }
    }

    pub(super) fn persist_latest_color(
        &self,
        stack_root: &FsPath,
        job: &StackColorJob,
    ) -> Result<(), String> {
        let _guard = self.latest_write.lock().unwrap();
        persist_latest_color(stack_root, job)
    }
}

pub(in crate::server::stack_preview) fn load_persisted_color_job(
    stack_root: &FsPath,
    job_id: &str,
) -> Result<StackColorJob, AppError> {
    let bytes =
        std::fs::read(color_manifest_path(stack_root, job_id)).map_err(|_| AppError::NotFound)?;
    serde_json::from_slice(&bytes)
        .map_err(|error| AppError::InternalError(format!("Invalid color manifest: {error}")))
}

pub async fn get_stack_color_catalog<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db_id, project_id)): Path<(String, i32)>,
) -> Result<Json<ApiResponse<StackColorCatalog>>, AppError> {
    let latest = load_latest_stacks(&ctx, project_id)?;
    let sources = collect_sources(ctx.catalog().stack_root.as_path(), &latest);
    let targets = availability(&sources);
    let mut jobs = load_latest_colors(&ctx, project_id)?.jobs;
    for job in &mut jobs {
        job.outdated_reason = color_job_outdated_reason(&ctx, state.astrometry(), job, &latest)?;
        job.outdated = job.outdated_reason.is_some();
    }
    jobs.sort_by(|left, right| {
        left.target_name
            .cmp(&right.target_name)
            .then_with(|| left.label.cmp(&right.label))
    });
    Ok(Json(ApiResponse::success(StackColorCatalog {
        schema_version: 1,
        database_id: ctx.catalog().id.clone(),
        project_id,
        targets,
        jobs,
    })))
}

/// `POST /api/db/{db}/projects/{project}/stack-previews/color` — a color
/// composition. It joins the line at once, as a composition being prepared:
/// `202` and that composition, which a client follows through `replaced_by`
/// once it is prepared. While the target's channels are still building it
/// waits for them, then composes from their new stacks.
pub async fn start_stack_color<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db_id, project_id)): Path<(String, i32)>,
    Json(request): Json<StackColorRequest>,
) -> Result<(StatusCode, Json<ApiResponse<StackColorJob>>), AppError> {
    validate_request(&request)?;
    let job = super::super::build_set::queue_color_preparation(
        &state,
        &ctx.stack_catalog(),
        project_id,
        request,
    )?;
    Ok((StatusCode::ACCEPTED, Json(ApiResponse::success(job))))
}

pub async fn get_stack_color_job<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db_id, project_id, job_id)): Path<(String, i32, String)>,
) -> Result<Json<ApiResponse<StackColorJob>>, AppError> {
    super::super::validate_job_id(&job_id)?;
    if let Some(job) = state.stack_previews().get_color(&job_id) {
        if job.database_id != ctx.catalog().id.as_str() || job.project_id != project_id {
            return Err(AppError::NotFound);
        }
        return Ok(Json(ApiResponse::success(job)));
    }
    let bytes = std::fs::read(color_manifest_path(
        ctx.catalog().stack_root.as_path(),
        &job_id,
    ))
    .map_err(|_| AppError::NotFound)?;
    let job: StackColorJob = serde_json::from_slice(&bytes)
        .map_err(|error| AppError::InternalError(format!("Invalid color manifest: {error}")))?;
    if job.database_id != ctx.catalog().id.as_str() || job.project_id != project_id {
        return Err(AppError::NotFound);
    }
    let _ = state.stack_previews().insert_color(job.clone());
    Ok(Json(ApiResponse::success(job)))
}

pub async fn get_stack_color_image(
    ctx: RouteCatalog,
    Path((_db_id, job_id)): Path<(String, String)>,
    Query(query): Query<StackPreviewImageQuery>,
) -> Result<Response, AppError> {
    super::super::validate_job_id(&job_id)?;
    let path = match query.size {
        StackPreviewImageSize::Screen => {
            color_preview_path(ctx.catalog().stack_root.as_path(), &job_id)
        }
        StackPreviewImageSize::Original => {
            color_original_preview_path(ctx.catalog().stack_root.as_path(), &job_id)
        }
    };
    stream_artifact(path, "image/png", None).await
}

pub async fn get_stack_color_continuum_artifact<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db, job, role, kind)): Path<(String, String, String, String)>,
) -> Result<Response, AppError> {
    emission::artifact(&state, ctx, job, role, kind).await
}

pub async fn download_stack_color_fits(
    ctx: RouteCatalog,
    Path((_db_id, job_id)): Path<(String, String)>,
) -> Result<Response, AppError> {
    super::super::validate_job_id(&job_id)?;
    let manifest = std::fs::read(color_manifest_path(
        ctx.catalog().stack_root.as_path(),
        &job_id,
    ))
    .ok()
    .and_then(|bytes| serde_json::from_slice::<StackColorJob>(&bytes).ok());
    let label = manifest
        .as_ref()
        .map(|job| job.label.to_ascii_lowercase().replace('-', "_"))
        .unwrap_or_else(|| "color".into());
    let filename = format!("psf-guard-{label}-{}.fits", &job_id[..12]);
    stream_artifact(
        color_fits_path(ctx.catalog().stack_root.as_path(), &job_id),
        "application/fits",
        Some(filename),
    )
    .await
}

/// GET …/stack-previews/color/{job}/solution: the plate solution of the
/// colour stack's grid, for the inspector's RA/Dec and sky overlay, or null
/// when no channel has a solved frame.
pub async fn get_stack_color_solution(
    ctx: RouteCatalog,
    Path((_db_id, job_id)): Path<(String, String)>,
) -> Result<Json<ApiResponse<Option<crate::server::stack_preview::sky::StackSolution>>>, AppError> {
    super::super::validate_job_id(&job_id)?;
    let context = Arc::clone(&ctx.stack_catalog());
    let solution = tokio::task::spawn_blocking(move || {
        let job = std::fs::read(color_manifest_path(
            context.catalog().stack_root.as_path(),
            &job_id,
        ))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<StackColorJob>(&bytes).ok())
        .filter(|job| job.state == StackJobState::Completed)
        .ok_or(AppError::NotFound)?;
        Ok::<_, AppError>(crate::server::stack_preview::sky::colour_stack_solution(
            &context, &job,
        ))
    })
    .await
    .map_err(|_| AppError::InternalError("The stack's plate solution lookup stopped".into()))??;
    Ok(Json(ApiResponse::success(solution)))
}

/// GET …/stack-previews/color/{job}/fits/window: a rectangle of the colour
/// FITS, for the inspector's pointer readout.
pub async fn read_stack_color_window(
    ctx: RouteCatalog,
    Path((_db_id, job_id)): Path<(String, String)>,
    Query(window): Query<psf_guard_core::pixel_window::WindowQuery>,
) -> Result<Json<ApiResponse<psf_guard_core::pixel_window::PixelWindowResponse>>, AppError> {
    super::super::validate_job_id(&job_id)?;
    psf_guard_core::pixel_window::read(
        color_fits_path(ctx.catalog().stack_root.as_path(), &job_id),
        window,
    )
    .await
}

pub(in crate::server::stack_preview) async fn stream_artifact(
    path: PathBuf,
    content_type: &'static str,
    filename: Option<String>,
) -> Result<Response, AppError> {
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|_| AppError::NotFound)?;
    let length = file
        .metadata()
        .await
        .map_err(|error| {
            AppError::InternalError(format!("Failed to stat color artifact: {error}"))
        })?
        .len();
    let mut response = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, content_type)
        .header(CONTENT_LENGTH, length)
        .header(CACHE_CONTROL, "private, max-age=31536000, immutable");
    if let Some(filename) = filename {
        response = response.header(
            CONTENT_DISPOSITION,
            format!("attachment; filename=\"{filename}\""),
        );
    }
    response.body(file_body(file)).map_err(|error| {
        AppError::InternalError(format!("Failed to stream color artifact: {error}"))
    })
}
