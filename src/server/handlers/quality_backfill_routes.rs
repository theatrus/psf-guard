//! Handlers that start the background quality job and report its progress.

use super::*;

pub async fn start_quality_backfill_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Json(req): Json<QualityBackfillRequest>,
) -> Result<Json<ApiResponse<QualityBackfillStatusResponse>>, AppError> {
    let target_ids = ctx
        .read(|conn| {
            Ok::<_, AppError>(
                psf_stacking::db::targets::with_project_info(&Database::new(conn))
                    .map_err(AppError::db)?
                    .into_iter()
                    .map(|target| target.target.id)
                    .collect::<Vec<_>>(),
            )
        })
        .await?;
    let started = psf_guard_catalog::quality_scans::queue_analysis(
        &state,
        ctx.0.clone(),
        target_ids,
        req.force,
        req.fill_metadata.unwrap_or(true),
    );
    Ok(Json(ApiResponse::success(QualityBackfillStatusResponse {
        started,
        progress: psf_guard_catalog::quality_backfill::snapshot(&ctx.jobs.quality_backfill),
        analyze_new_frames: ctx.settings.analyze_new_frames.is_on(),
        paused: state.jobs.catalogs.paused(
            crate::server::databases::catalog_jobs::PausableJob::Quality,
            &ctx,
        ),
    })))
}

#[derive(Debug, Deserialize)]
pub struct AnalyzeNewFramesRequest {
    pub enabled: bool,
}

/// `PUT /api/db/{db}/analysis/quality-backfill/new-frames` — whether frames
/// arriving by sync, upload or auto-import are analyzed for quality. A
/// database setting, so it sits behind database management like the rest.
pub async fn update_analyze_new_frames(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Json(request): Json<AnalyzeNewFramesRequest>,
) -> Result<Json<ApiResponse<QualityBackfillStatusResponse>>, AppError> {
    crate::server::settings::processing_settings::save(
        &state,
        crate::server::settings::processing_settings::UpdateProcessing {
            database_id: Some(ctx.id.clone()),
            values: [("analyze_new_frames".into(), Some(request.enabled))].into(),
        },
    )
    .await?;
    let current = state.get_database(&ctx.id).unwrap_or(ctx.0);
    get_quality_backfill_progress(State(state), DbContext(current)).await
}

pub async fn get_quality_backfill_progress(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
) -> Result<Json<ApiResponse<QualityBackfillStatusResponse>>, AppError> {
    let progress = psf_guard_catalog::quality_backfill::snapshot(&ctx.jobs.quality_backfill);
    Ok(Json(ApiResponse::success(QualityBackfillStatusResponse {
        started: progress.running,
        progress,
        analyze_new_frames: ctx.settings.analyze_new_frames.is_on(),
        paused: state.jobs.catalogs.paused(
            crate::server::databases::catalog_jobs::PausableJob::Quality,
            &ctx,
        ),
    })))
}
