//! Handlers that refresh a database's file and folder caches and report their progress.

use super::*;

pub async fn refresh_file_cache(
    ctx: DbContext,
) -> Result<Json<ApiResponse<FileCheckResponse>>, AppError> {
    tracing::info!("Manual cache refresh requested");

    // Check current refresh status; the refresh is this person's.
    let refresh_status = psf_guard_catalog::refresh::request_cache_refresh(&*ctx);

    match refresh_status {
        psf_guard_catalog::files::RefreshStatus::InProgressWait
        | psf_guard_catalog::files::RefreshStatus::InProgressServeStale => {
            // A refresh is already in progress - wait for it to complete
            tracing::info!("Cache refresh already in progress, waiting for completion...");

            // Wait for the current refresh to complete by polling
            loop {
                tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
                let cache = ctx.files.file_check_cache.read().unwrap();
                if !cache.refresh_in_progress {
                    break;
                }
            }
        }
        psf_guard_catalog::files::RefreshStatus::NeedsRefresh => {
            // A refresh was needed and should have been started by ensure_cache_available
            tracing::info!("New cache refresh started, waiting for completion...");

            // Wait for completion
            loop {
                tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
                let cache = ctx.files.file_check_cache.read().unwrap();
                if !cache.refresh_in_progress {
                    break;
                }
            }
        }
        psf_guard_catalog::files::RefreshStatus::NotNeeded => {
            // Cache is fresh, but user requested refresh - force a new one
            tracing::info!("Cache is fresh but forced refresh requested");

            // Force a refresh by clearing cache and then starting refresh
            {
                let mut cache = ctx.files.file_check_cache.write().unwrap();
                cache.clear();
            }

            // Now start refresh, as this person's
            let refresh_status = psf_guard_catalog::refresh::request_cache_refresh(&*ctx);
            if matches!(
                refresh_status,
                psf_guard_catalog::files::RefreshStatus::InProgressWait
                    | psf_guard_catalog::files::RefreshStatus::InProgressServeStale
            ) {
                // Wait for completion
                loop {
                    tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
                    let cache = ctx.files.file_check_cache.read().unwrap();
                    if !cache.refresh_in_progress {
                        break;
                    }
                }
            }
        }
    }

    // Get final statistics after refresh completion
    let cache = ctx.files.file_check_cache.read().unwrap();
    let projects_with_files = cache
        .projects_with_files
        .values()
        .filter(|&&has_files| has_files)
        .count();
    let targets_with_files = cache
        .targets_with_files
        .values()
        .filter(|&&has_files| has_files)
        .count();
    let total_checked = cache.projects_with_files.len() + cache.targets_with_files.len();
    let total_found = projects_with_files + targets_with_files;
    let total_missing = total_checked - total_found;

    let response = FileCheckResponse {
        images_checked: total_checked,
        files_found: total_found,
        files_missing: total_missing,
        check_time_ms: 0, // We don't track the wait time here
    };

    tracing::info!(
        "Cache refresh completed - {} items checked, {} with files, {} missing",
        total_checked,
        total_found,
        total_missing
    );

    Ok(Json(ApiResponse::success(response)))
}

pub async fn get_cache_refresh_progress(
    ctx: DbContext,
) -> Result<Json<ApiResponse<CacheRefreshProgressResponse>>, AppError> {
    let progress_info = ctx.files.get_cache_refresh_progress();

    let response = match progress_info {
        Some(progress) => {
            let stage_name = match progress.stage {
                psf_guard_catalog::files::RefreshStage::Idle => "idle",
                psf_guard_catalog::files::RefreshStage::InitializingDirectoryTree => {
                    "initializing_directory_tree"
                }
                psf_guard_catalog::files::RefreshStage::LoadingProjects => "loading_projects",
                psf_guard_catalog::files::RefreshStage::ProcessingProjects => "processing_projects",
                psf_guard_catalog::files::RefreshStage::ProcessingTargets => "processing_targets",
                psf_guard_catalog::files::RefreshStage::UpdatingCache => "updating_cache",
                psf_guard_catalog::files::RefreshStage::Completed => "completed",
            };

            CacheRefreshProgressResponse {
                is_refreshing: true,
                stage: stage_name.to_string(),
                progress_percentage: progress.get_progress_percentage(),
                elapsed_seconds: progress.get_elapsed_time().map(|d| d.as_secs()),
                directories_total: progress.directories_total,
                directories_processed: progress.directories_processed,
                current_directory_name: progress.current_directory_name.clone(),
                files_scanned: progress.files_scanned,
                projects_total: progress.projects_total,
                projects_processed: progress.projects_processed,
                current_project_name: progress.current_project_name.clone(),
                targets_total: progress.targets_total,
                targets_processed: progress.targets_processed,
                files_found: progress.files_found,
                files_missing: progress.files_missing,
                automatic: !progress.requested,
            }
        }
        None => {
            // No refresh in progress
            CacheRefreshProgressResponse {
                is_refreshing: false,
                stage: "idle".to_string(),
                progress_percentage: 0.0,
                elapsed_seconds: None,
                directories_total: 0,
                directories_processed: 0,
                current_directory_name: None,
                files_scanned: 0,
                projects_total: 0,
                projects_processed: 0,
                current_project_name: None,
                targets_total: 0,
                targets_processed: 0,
                files_found: 0,
                files_missing: 0,
                automatic: false,
            }
        }
    };

    Ok(Json(ApiResponse::success(response)))
}

pub async fn refresh_directory_tree_cache(
    ctx: DbContext,
) -> Result<Json<ApiResponse<DirectoryTreeResponse>>, AppError> {
    tracing::info!("Directory tree cache refresh requested via singleton system");

    // Force directory tree refresh via singleton system (non-blocking)
    let refresh_status = psf_guard_catalog::refresh::force_directory_tree_refresh(&*ctx);

    match refresh_status {
        psf_guard_catalog::files::RefreshStatus::InProgressWait
        | psf_guard_catalog::files::RefreshStatus::InProgressServeStale => {
            tracing::info!("Directory tree refresh started via singleton system");
        }
        psf_guard_catalog::files::RefreshStatus::NeedsRefresh => {
            tracing::info!("Directory tree refresh was needed and started");
        }
        psf_guard_catalog::files::RefreshStatus::NotNeeded => {
            // This shouldn't happen since we cleared the cache, but handle it
            tracing::info!("Directory tree refresh not needed (unexpected)");
        }
    }

    // Return immediate response with basic info since this is now non-blocking
    // The actual directory tree will be built in the background with progress tracking
    let response = DirectoryTreeResponse {
        total_files: 0, // Will be updated when refresh completes
        unique_filenames: 0,
        total_directories: 0,
        age_seconds: 0,
        build_time_ms: 0, // Non-blocking, so no build time to report
        root_directory: ctx.image_dirs.join(", "),
    };

    tracing::info!(
        "Directory tree cache refresh initiated (non-blocking) - check progress via /api/cache-progress"
    );

    Ok(Json(ApiResponse::success(response)))
}
