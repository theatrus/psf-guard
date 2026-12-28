//! Handlers for projects, targets and missing GUIDs.

use crate::api::*;
use crate::files::StackedCatalog;
use crate::organized::RouteCatalog;
use crate::routes::display_project_name;
use axum::{
    extract::{Path, Query, State},
    Json,
};
use psf_guard_api::error::AppError;
use psf_guard_api::response::{ApiResponse, Updated};
use psf_stacking::db::Database;
use psf_stacking::ids::DatabaseId;
use psf_stacking::ids::{ProjectId, TargetId};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;

/// `PUT /api/db/{db_id}/projects/{project_id}` — update scheduler fields.
pub async fn update_project_route(
    ctx: RouteCatalog,
    Path((_db_id, project_id)): Path<(DatabaseId, ProjectId)>,
    Json(req): Json<UpdateProjectRequest>,
) -> Result<Json<ApiResponse<Updated>>, AppError> {
    crate::routes::scheduler::update_project(ctx, project_id, req).await?;
    Ok(Json(ApiResponse::success(Updated::YES)))
}

/// What `GET /api/db/{db_id}/guids` reports: each Target Scheduler table's
/// rows without a GUID, and whether this server could fill them.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct GuidReport {
    pub tables: Vec<psf_guard_frames::ts_guids::GuidGap>,
    pub missing: u64,
    pub writable: bool,
}

/// What `POST /api/db/{db_id}/guids/fill` did: rows given a GUID, per
/// table, and the copy taken first (none when nothing was missing).
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct GuidFillReport {
    pub tables: Vec<psf_guard_frames::ts_guids::GuidGap>,
    pub filled: u64,
    pub backup_path: Option<String>,
}

pub(super) fn guid_error(error: anyhow::Error) -> AppError {
    AppError::InternalError(format!("{error:#}"))
}

/// `GET /api/db/{db_id}/guids` — rows Target Scheduler's migration left
/// without a GUID (see `ts_guids`). Read only.
pub async fn missing_guids_route(
    ctx: RouteCatalog,
) -> Result<Json<ApiResponse<GuidReport>>, AppError> {
    let catalog = ctx.catalog().clone();
    let report = tokio::task::spawn_blocking(move || -> anyhow::Result<GuidReport> {
        let tables = catalog.read_blocking(psf_guard_frames::ts_guids::missing_guids)?;
        Ok(GuidReport {
            missing: psf_guard_frames::ts_guids::total_missing(&tables),
            tables,
            writable: !catalog.is_read_only(),
        })
    })
    .await
    .map_err(|error| AppError::InternalError(error.to_string()))?
    .map_err(guid_error)?;
    Ok(Json(ApiResponse::success(report)))
}

/// `POST /api/db/{db_id}/guids/fill` — copy the database beside itself, then
/// give every row without a GUID a new one. An editor's repair of catalog
/// rows; the copy goes beside the configured file. Runs off the request
/// path; the copy reads the file on a connection of its own, so the
/// catalog stays free for the minutes a large copy over the network can
/// take.
pub async fn fill_guids_route(
    ctx: RouteCatalog,
) -> Result<Json<ApiResponse<GuidFillReport>>, AppError> {
    let catalog = ctx.catalog().clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let path = std::path::PathBuf::from(&catalog.database_path);
        psf_guard_frames::ts_guids::fill(&catalog, &path)
    })
    .await
    .map_err(|error| AppError::InternalError(error.to_string()))?
    .map_err(guid_error)?;
    let filled = psf_guard_frames::ts_guids::total_missing(&outcome.filled);
    if let Some(backup) = &outcome.backup {
        tracing::info!(db = %ctx.catalog().id, filled, backup = %backup.display(), "filled missing Target Scheduler GUIDs");
    }
    Ok(Json(ApiResponse::success(GuidFillReport {
        tables: outcome.filled,
        filled,
        backup_path: outcome.backup.map(|backup| backup.display().to_string()),
    })))
}

/// `PUT /api/db/{db_id}/targets/{target_id}` — rename a target, change its
/// scheduler fields, and/or move it to another project. A move follows the
/// rules of the Library's previewed move (see `organization::MoveTarget`):
/// frames, exposure plans and stack previews go with the target, and a
/// target with frames stays within its profile.
pub async fn update_target_route<H: crate::host::CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Path((_db_id, target_id)): Path<(DatabaseId, TargetId)>,
    Json(req): Json<UpdateTargetRequest>,
) -> Result<Json<ApiResponse<TargetUpdated>>, AppError> {
    if req.name.is_none()
        && req.project_id.is_none()
        && req.active.is_none()
        && req.ra_hours.is_none()
        && req.dec_degrees.is_none()
        && req.epoch_code.is_none()
        && req.rotation.is_none()
        && req.roi.is_none()
    {
        return Err(AppError::BadRequest(
            "nothing to update: pass name and/or project_id".into(),
        ));
    }

    use rusqlite::OptionalExtension;
    let requested_project = req.project_id;
    let name = match &req.name {
        Some(name) if name.trim().is_empty() => {
            return Err(AppError::BadRequest("name must not be empty".into()));
        }
        Some(name) => Some(name.trim().to_string()),
        None => None,
    };
    // The request's own changes: a new name and the scheduler fields.
    let edit = move |conn: &rusqlite::Connection| -> Result<(), AppError> {
        let db = Database::new(conn);
        if let Some(name) = &name
            && !psf_stacking::db::targets::rename(&db, target_id, name).map_err(AppError::db)?
        {
            return Err(AppError::BadRequest(format!(
                "target {} not found",
                target_id
            )));
        }
        crate::routes::scheduler::update_target_fields(&db, target_id, &req)
    };

    let current_project = ctx
        .catalog()
        .read(move |conn| {
            conn.query_row(
                "SELECT projectid FROM target WHERE Id = ?",
                [target_id],
                |row| row.get::<_, ProjectId>(0),
            )
            .optional()
            .map_err(AppError::db)
        })
        .await?;
    let Some(current_project) = current_project else {
        return Err(AppError::BadRequest(format!(
            "target {} not found",
            target_id
        )));
    };

    // Naming the target's own project leaves it where it is, as before.
    let Some(project_id) = requested_project.filter(|project| *project != current_project) else {
        // One transaction, so a refused field change also leaves the name.
        ctx.catalog()
            .write(move |conn| {
                let tx = conn
                    .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                    .map_err(AppError::db)?;
                edit(&tx)?;
                tx.commit().map_err(AppError::db)
            })
            .await?;
        return Ok(Json(ApiResponse::success(TargetUpdated {
            updated: true,
            images_moved: 0,
        })));
    };
    // A move runs the edit, the move's checks and the move in one
    // transaction, so a refused move leaves the name and fields unchanged.
    let context = ctx.0.clone();
    let moved = tokio::task::spawn_blocking(move || {
        crate::organization::move_target_to_project(&*context, target_id, project_id, edit)
    })
    .await
    .map_err(|error| AppError::InternalError(format!("target move: {error}")))??;
    state.refresh_automatic_stacks(
        &ctx.catalog().id,
        psf_guard_stack_preview::automatic::RefreshReason::Sync,
    );
    Ok(Json(ApiResponse::success(TargetUpdated {
        updated: true,
        images_moved: moved.images_moved,
    })))
}

/// What `PUT /api/db/{db_id}/targets/{target_id}` returns: the change was
/// saved, and how many frames moved with the target to another project.
#[derive(Debug, Serialize)]
pub struct TargetUpdated {
    pub updated: bool,
    pub images_moved: usize,
}

/// `POST /api/db/{db_id}/projects/{project_id}/merge` — merge this project's
/// targets and images into another project, then delete it.
pub async fn merge_project_route<H: crate::host::CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Path((_db_id, project_id)): Path<(DatabaseId, ProjectId)>,
    Json(req): Json<MergeProjectRequest>,
) -> Result<Json<ApiResponse<MergeProjectResponse>>, AppError> {
    // The merged project's GUID is gone with its row.
    let looked = ctx.0.clone();
    let guids = tokio::task::spawn_blocking(move || {
        let guid = |project| {
            psf_guard_stack_preview::catalog::project_guid(looked.stack_catalog(), project)
                .ok()
                .flatten()
        };
        guid(project_id).zip(guid(req.into_project_id))
    })
    .await
    .unwrap_or_default();
    let (targets_moved, images_moved) = ctx
        .catalog()
        .write(move |conn| {
            psf_stacking::db::projects::merge(&Database::new(conn), project_id, req.into_project_id)
                .map_err(|e| AppError::BadRequest(e.to_string()))
        })
        .await?;
    // The merged project's stacks follow it, or the stack sweep would take
    // them as a gone project's.
    let stack_ctx = ctx.0.clone();
    let into = req.into_project_id;
    let host = Arc::clone(&state);
    let _ = tokio::task::spawn_blocking(move || {
        if let Some((from, into)) = guids {
            host.project_merged(&stack_ctx.catalog().id, &from, &into);
        }
        psf_guard_stack_preview::move_project_stacks(stack_ctx.stack_catalog(), project_id, into)
    })
    .await;
    // Targets and frames changed projects: the cards of both are out of date.
    state.refresh_automatic_stacks(
        &ctx.catalog().id,
        psf_guard_stack_preview::automatic::RefreshReason::Sync,
    );
    Ok(Json(ApiResponse::success(MergeProjectResponse {
        targets_moved,
        images_moved,
    })))
}

pub async fn list_projects(
    ctx: RouteCatalog,
    Query(query): Query<crate::api::ProjectListQuery>,
) -> Result<Json<ApiResponse<Vec<ProjectResponse>>>, AppError> {
    tracing::debug!("Listing projects");

    // Ensure cache is available (start refresh if needed)
    let refresh_status = crate::refresh::ensure_cache_available(&*ctx);

    match refresh_status {
        crate::files::RefreshStatus::InProgressWait => {
            // No initial data available, return loading status
            tracing::debug!("Cache empty, returning loading status");
            return Ok(Json(psf_guard_api::response::ApiResponse::loading()));
        }
        crate::files::RefreshStatus::InProgressServeStale => {
            tracing::debug!("Serving stale data while refresh in progress");
        }
        crate::files::RefreshStatus::NotNeeded => {
            tracing::debug!("Cache is fresh");
        }
        crate::files::RefreshStatus::NeedsRefresh => {
            // This shouldn't happen since ensure_cache_available should have started refresh
            tracing::warn!("Unexpected NeedsRefresh status after ensure_cache_available");
        }
    }

    // Get file existence info from cache (may be stale, but that's okay)
    let (file_existence_map, latest_image_dates) = {
        let cache = ctx.files().file_check_cache.read().unwrap();
        (
            cache.projects_with_files.clone(),
            cache.project_latest_image_dates.clone(),
        )
    };

    // Keep this request on the small project table. The background file scan
    // already walks the images and supplies the latest capture date above.
    let (projects, ambiguous_names) = ctx
        .catalog()
        .read(move |conn| {
            let db = Database::new(conn);
            Ok::<_, AppError>((
                psf_stacking::db::projects::for_navigation(&db).map_err(AppError::db)?,
                psf_stacking::db::projects::ambiguous_names(&db).map_err(AppError::db)?,
            ))
        })
        .await?;
    let projects = projects
        .into_iter()
        .filter(|(project, _)| {
            listed_project(query.with_frames, &file_existence_map, project.project.id)
        })
        .collect::<Vec<_>>();
    let response: Vec<ProjectResponse> = projects
        .into_iter()
        .map(|(project_with_profile, state)| {
            let project = &project_with_profile.project;
            let display_name =
                display_project_name(&project.name, &project.profile_id, &ambiguous_names);

            ProjectResponse {
                id: project.id,
                profile_id: project.profile_id.clone(),
                profile_name: project_with_profile.profile_name.clone(),
                name: project.name.clone(),
                display_name,
                description: project.description.clone(),
                has_files: file_existence_map
                    .get(&project.id)
                    .copied()
                    .unwrap_or(false),
                state,
                latest_image_date: latest_image_dates.get(&project.id).copied(),
                guid: project.guid.clone(),
            }
        })
        .collect();

    tracing::debug!("Returning {} projects", response.len());

    // Get current status for response
    let api_status = {
        let cache = ctx.files().file_check_cache.read().unwrap();
        psf_guard_api::response::ApiRefreshStatus::from(cache.get_refresh_status())
    };

    Ok(Json(ApiResponse::success_with_status(response, api_status)))
}

pub async fn list_targets(
    ctx: RouteCatalog,
    Path((_db_id, project_id)): Path<(DatabaseId, ProjectId)>,
) -> Result<Json<ApiResponse<Vec<TargetResponse>>>, AppError> {
    tracing::debug!("Listing targets for project {}", project_id);

    // Ensure cache is available (start refresh if needed)
    let refresh_status = crate::refresh::ensure_cache_available(&*ctx);

    match refresh_status {
        crate::files::RefreshStatus::InProgressWait => {
            // No initial data available, return loading status
            tracing::debug!("Target cache empty, returning loading status");
            return Ok(Json(psf_guard_api::response::ApiResponse::loading()));
        }
        crate::files::RefreshStatus::InProgressServeStale => {
            tracing::debug!("Serving stale target data while refresh in progress");
        }
        crate::files::RefreshStatus::NotNeeded => {
            tracing::debug!("Target cache is fresh");
        }
        crate::files::RefreshStatus::NeedsRefresh => {
            // This shouldn't happen since ensure_cache_available should have started refresh
            tracing::warn!("Unexpected NeedsRefresh status after ensure_cache_available");
        }
    }

    // Get file existence info from cache (may be stale, but that's okay)
    let file_existence_map: HashMap<TargetId, bool> = {
        let cache = ctx.files().file_check_cache.read().unwrap();
        cache.targets_with_files.clone()
    };

    // Get ALL targets from database (not just those with files)
    let targets = ctx
        .catalog()
        .read(move |conn| {
            let db = Database::new(conn);

            psf_stacking::db::targets::with_images(&db, project_id).map_err(AppError::db)
        })
        .await?;

    let response: Vec<TargetResponse> = targets
        .into_iter()
        .map(|(target, img_count, accepted, rejected)| TargetResponse {
            id: target.id,
            name: target.name,
            ra: target.ra,
            dec: target.dec,
            active: target.active,
            image_count: img_count,
            accepted_count: accepted,
            rejected_count: rejected,
            has_files: file_existence_map.get(&target.id).copied().unwrap_or(false),
        })
        .collect();

    tracing::debug!(
        "Returning {} targets for project {}",
        response.len(),
        project_id
    );

    // Get current status for response
    let api_status = {
        let cache = ctx.files().file_check_cache.read().unwrap();
        psf_guard_api::response::ApiRefreshStatus::from(cache.get_refresh_status())
    };

    Ok(Json(ApiResponse::success_with_status(response, api_status)))
}

pub async fn list_all_targets(
    ctx: RouteCatalog,
) -> Result<Json<ApiResponse<Vec<TargetNavigationResponse>>>, AppError> {
    tracing::debug!("Listing targets across all projects");

    // Start a cache refresh if needed, but do not hide the target rows while
    // the first file scan runs. Navigation itself needs only the target table.
    crate::refresh::ensure_cache_available(&*ctx);

    let (file_existence_map, cache_ready): (HashMap<TargetId, bool>, bool) = {
        let cache = ctx.files().file_check_cache.read().unwrap();
        (cache.targets_with_files.clone(), cache.has_initial_data)
    };

    let targets = ctx
        .catalog()
        .read(move |conn| {
            let db = Database::new(conn);
            psf_stacking::db::targets::navigation(&db).map_err(AppError::db)
        })
        .await?;

    let response = targets
        .into_iter()
        .filter(|target| !cache_ready || file_existence_map.contains_key(&target.id))
        .map(|target| TargetNavigationResponse {
            id: target.id,
            project_id: target.project_id,
            name: target.name,
            active: target.active,
            has_files: file_existence_map.get(&target.id).copied().unwrap_or(false),
        })
        .collect();

    let api_status = {
        let cache = ctx.files().file_check_cache.read().unwrap();
        psf_guard_api::response::ApiRefreshStatus::from(cache.get_refresh_status())
    };

    Ok(Json(ApiResponse::success_with_status(response, api_status)))
}

/// Whether `GET /projects` lists the project `id`: every project, or with
/// `with_frames` only those the file scan found frames for. A scheduler pull
/// adds a project it changed to `scanned` as known but without files, so it
/// stays in that list.
fn listed_project(with_frames: bool, scanned: &HashMap<ProjectId, bool>, id: ProjectId) -> bool {
    !with_frames || scanned.contains_key(&id)
}

#[cfg(test)]
mod listed_project_tests {
    use super::*;

    #[test]
    fn every_project_is_listed_unless_frames_are_asked_for() {
        let scanned = HashMap::from([(ProjectId(1), true), (ProjectId(2), false)]);
        for id in [1, 2, 3].map(ProjectId) {
            assert!(listed_project(false, &scanned, id));
        }
        assert!(listed_project(true, &scanned, ProjectId(1)));
        // Known to a scheduler pull, though its files are not found yet.
        assert!(listed_project(true, &scanned, ProjectId(2)));
        assert!(!listed_project(true, &scanned, ProjectId(3)));
    }
}
