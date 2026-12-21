//! Syncing one database into another on this server: preview, apply and
//! their routes. Running a sync is in [`crate::scheduler_sync_run`].

use std::sync::Arc;

use axum::{
    extract::{Path, State},
    Json,
};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::job_line::latest::{LatestRequests, LatestRun};
use psf_stacking::concurrency::Stop;
use psf_stacking::ids::DatabaseId;
use serde::Serialize;

use crate::host::{RemoteSyncHost, SchedulerSyncHost, SyncCatalog};
use crate::scheduler_sync::{SchedulerSyncKind, SchedulerSyncRequest, SchedulerSyncResponse};
use crate::scheduler_sync_run::{
    classify_sync_snapshot_failure, execute_scheduler_sync, execute_scheduler_sync_guarded,
    sync_endpoint_paths, SyncGuardMode,
};

/// The server that syncs its databases with one another.
pub trait DatabaseSyncHost:
    RemoteSyncHost + psf_guard_core::host::InteractiveWork + psf_guard_core::host::ServerRuntime
{
    /// The previews of syncs between this server's databases, by the local
    /// database: a newer one stops the last.
    fn database_sync_previews(&self) -> &LatestRequests<String>;
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct SchedulerSyncPreviewResponse {
    pub preview_id: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub result: SchedulerSyncResponse,
}

/// One entry of `GET /api/databases/{db_id}/sync/previews`: every unexpired
/// staged transfer for that catalog, wherever it was created — the UI's own
/// preview flow or a remote client's push.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct SchedulerSyncPreviewListEntry {
    pub preview_id: String,
    /// Operation kind label: "pull", "push_planning", or "push_grades".
    pub kind: String,
    /// The peer that produced the staged rows — a configured peer database
    /// id for UI transfers, or the remote catalog id a plugin sent.
    pub source: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub result: SchedulerSyncResponse,
}

/// `POST /api/databases/{db_id}/sync` — preview or run one safe scheduler
/// database sync. The path database is the local working copy. A pull reads
/// the peer and fills the local copy; a planning push reads the local copy and
/// updates planning settings in the peer.
pub async fn sync_database_route<H: DatabaseSyncHost>(
    State(state): State<Arc<H>>,
    Path(db_id): Path<DatabaseId>,
    Json(req): Json<SchedulerSyncRequest>,
) -> Result<Json<ApiResponse<SchedulerSyncResponse>>, AppError> {
    let _apply_guard = if req.dry_run {
        None
    } else {
        Some(state.transfer_apply_lock().lock().await)
    };
    let response = execute_scheduler_sync(&state, &db_id, req).await?;
    Ok(Json(ApiResponse::success(response)))
}

/// What a sync preview does, for the jobs route: `Previewing a pull from
/// Rig`.
fn sync_preview_label<H: SchedulerSyncHost>(state: &H, request: &SchedulerSyncRequest) -> String {
    let peer = state
        .sync_catalog(&DatabaseId::from(request.peer_db_id.as_str()))
        .map(|peer| peer.catalog().name.clone())
        .unwrap_or_else(|| request.peer_db_id.clone());
    match request.kind {
        SchedulerSyncKind::Pull => format!("Previewing a pull from {peer}"),
        SchedulerSyncKind::PushPlanning => format!("Previewing planning sent to {peer}"),
        SchedulerSyncKind::PushGrades => format!("Previewing grades sent to {peer}"),
    }
}

/// Create a server-owned dry preview. Apply is a separate endpoint keyed by
/// the returned opaque preview ID.
pub async fn preview_sync_database_route<H: DatabaseSyncHost>(
    State(state): State<Arc<H>>,
    Path(db_id): Path<DatabaseId>,
    Json(mut request): Json<SchedulerSyncRequest>,
) -> Result<Json<ApiResponse<SchedulerSyncPreviewResponse>>, AppError> {
    request.dry_run = true;
    let (source_path, _destination_path) = sync_endpoint_paths(&*state, &db_id, &request)?;
    // A newer preview from this database's page stops this one.
    let run = state.database_sync_previews().start(
        state.as_ref(),
        db_id.to_string(),
        sync_preview_label(&*state, &request),
    );
    let replaced = |run: &LatestRun<String>| {
        (!run.is_latest())
            .then(|| AppError::Conflict("A newer preview of this sync replaced this one.".into()))
    };
    let source_path_for_error = source_path.display().to_string();
    let snapshot_state = state.clone();
    let snapshot_stop = run.stop().clone();
    let source_snapshot_file = tokio::task::spawn_blocking(move || {
        snapshot_state
            .transfer_previews()
            .create_source_snapshot(&source_path, &snapshot_stop)
    })
    .await
    .map_err(|error| AppError::InternalError(format!("sync snapshot task failed: {error}")))?
    .map_err(|error| {
        if error
            .downcast_ref::<crate::previews::SnapshotStopped>()
            .is_some()
        {
            replaced(&run).unwrap_or_else(|| {
                AppError::Conflict("This sync preview was stopped before it finished.".into())
            })
        } else {
            classify_sync_snapshot_failure(error, &source_path_for_error)
        }
    })?;
    let source_snapshot_path = state
        .transfer_previews()
        .source_snapshot_path_for_file(&source_snapshot_file)
        .map_err(|error| AppError::InternalError(format!("{error:#}")))?;
    let preview = execute_scheduler_sync_guarded(
        &state,
        &db_id,
        request.clone(),
        Some(source_snapshot_path),
        SyncGuardMode::Preview {
            stop: run.stop().clone(),
        },
    )
    .await;
    // A replaced preview keeps nothing: the newer one's result is the one
    // the page shows.
    let preview = match replaced(&run) {
        Some(error) => Err(error),
        None => preview,
    };
    let (result, destination_fingerprint) = match preview {
        Ok((result, Some(fingerprint))) => (result, fingerprint),
        Ok(_) => unreachable!("preview execution always returns a fingerprint"),
        Err(error) => {
            state
                .transfer_previews()
                .remove_source_snapshot(&source_snapshot_file);
            return Err(error);
        }
    };

    let record = state
        .transfer_previews()
        .store(
            db_id,
            request,
            source_snapshot_file.clone(),
            destination_fingerprint,
            result.clone(),
        )
        .map_err(|error| {
            state
                .transfer_previews()
                .remove_source_snapshot(&source_snapshot_file);
            AppError::InternalError(format!("saving scheduler sync preview: {error}"))
        })?;
    Ok(Json(ApiResponse::success(SchedulerSyncPreviewResponse {
        preview_id: record.id,
        created_at: record.created_at,
        expires_at: record.expires_at,
        result,
    })))
}

pub async fn get_sync_database_preview_route<H: DatabaseSyncHost>(
    State(state): State<Arc<H>>,
    Path((db_id, preview_id)): Path<(DatabaseId, String)>,
) -> Result<Json<ApiResponse<SchedulerSyncPreviewResponse>>, AppError> {
    let record = state
        .transfer_previews()
        .get(&preview_id)
        .map_err(|error| AppError::InternalError(format!("loading sync preview: {error}")))?
        .filter(|record| record.local_db_id == db_id && !record.activation)
        .ok_or(AppError::NotFound)?;
    Ok(Json(ApiResponse::success(SchedulerSyncPreviewResponse {
        preview_id: record.id,
        created_at: record.created_at,
        expires_at: record.expires_at,
        result: record.result,
    })))
}

pub async fn delete_sync_database_preview_route<H: DatabaseSyncHost>(
    State(state): State<Arc<H>>,
    Path((db_id, preview_id)): Path<(DatabaseId, String)>,
) -> Result<Json<ApiResponse<bool>>, AppError> {
    let deleted = state
        .transfer_previews()
        .discard(&preview_id, &db_id)
        .map_err(|error| AppError::InternalError(format!("deleting sync preview: {error}")))?;
    Ok(Json(ApiResponse::success(deleted)))
}

/// Every unexpired staged transfer for this catalog, wherever it was
/// created. The UI's own previews live in its session, but a remote
/// client's push also parks a preview here, and without this listing the
/// operator has no way to see or act on it.
pub async fn list_sync_database_previews_route<H: DatabaseSyncHost>(
    State(state): State<Arc<H>>,
    Path(db_id): Path<DatabaseId>,
) -> Result<Json<ApiResponse<Vec<SchedulerSyncPreviewListEntry>>>, AppError> {
    let records = state
        .transfer_previews()
        .list(&db_id)
        .map_err(|error| AppError::InternalError(format!("listing sync previews: {error}")))?;
    let entries = records
        .into_iter()
        .map(|record| SchedulerSyncPreviewListEntry {
            preview_id: record.id,
            kind: crate::remote_sync::kind_label(record.request.kind).to_string(),
            source: record.request.peer_db_id,
            created_at: record.created_at,
            expires_at: record.expires_at,
            result: record.result,
        })
        .collect();
    Ok(Json(ApiResponse::success(entries)))
}

/// Re-run one preview's dry run against the catalog as it stands now, so a
/// preview gone stale (the fingerprint moved) becomes applicable again
/// without the remote client re-uploading its bundle.
pub async fn refresh_sync_database_preview_route<H: DatabaseSyncHost>(
    State(state): State<Arc<H>>,
    Path((db_id, preview_id)): Path<(DatabaseId, String)>,
) -> Result<Json<ApiResponse<SchedulerSyncPreviewResponse>>, AppError> {
    // Refresh rewrites a record an apply may be claiming: same lock as apply.
    let _apply_guard = state.transfer_apply_lock().lock().await;
    let record = state
        .transfer_previews()
        .get(&preview_id)
        .map_err(|error| AppError::InternalError(format!("loading sync preview: {error}")))?
        .filter(|record| record.local_db_id == db_id && !record.activation)
        .ok_or(AppError::NotFound)?;
    let source_snapshot = state
        .transfer_previews()
        .source_snapshot_path(&record)
        .map_err(|error| AppError::InternalError(format!("{error:#}")))?;
    let mut request = record.request.clone();
    request.dry_run = true;
    let (result, fingerprint) = execute_scheduler_sync_guarded(
        &state,
        &db_id,
        request,
        Some(source_snapshot),
        SyncGuardMode::Preview { stop: Stop::new() },
    )
    .await?;
    let fingerprint = fingerprint
        .ok_or_else(|| AppError::InternalError("preview refresh returned no fingerprint".into()))?;
    let refreshed = state
        .transfer_previews()
        .refresh(&record, fingerprint, result)
        .map_err(|error| AppError::InternalError(format!("storing refreshed preview: {error}")))?;
    Ok(Json(ApiResponse::success(SchedulerSyncPreviewResponse {
        preview_id: refreshed.id,
        created_at: refreshed.created_at,
        expires_at: refreshed.expires_at,
        result: refreshed.result,
    })))
}

/// Apply one unexpired preview after proving that neither catalog changed.
pub async fn apply_sync_database_preview_route<H: DatabaseSyncHost>(
    State(state): State<Arc<H>>,
    Path((db_id, preview_id)): Path<(DatabaseId, String)>,
) -> Result<Json<ApiResponse<SchedulerSyncResponse>>, AppError> {
    let _apply_guard = state.transfer_apply_lock().lock().await;
    let record = state
        .transfer_previews()
        .claim(&preview_id, &db_id)
        .map_err(|error| AppError::InternalError(format!("loading sync preview: {error}")))?
        .ok_or(AppError::NotFound)?;

    let source_snapshot = state
        .transfer_previews()
        .source_snapshot_path(&record)
        .map_err(|error| AppError::InternalError(format!("{error:#}")))?;

    let mut request = record.request.clone();
    request.dry_run = false;
    let result = execute_scheduler_sync_guarded(
        &state,
        &db_id,
        request,
        Some(source_snapshot),
        SyncGuardMode::Apply {
            destination_fingerprint: record.destination_fingerprint.clone(),
        },
    )
    .await
    .map(|(result, _)| result);
    let result = match result {
        Ok(result) => result,
        Err(error) => {
            // Nothing was written, so the snapshot still holds exactly the
            // source rows the user reviewed. Put the preview back rather than
            // making them rebuild it to retry.
            if let Err(restore_error) = state.transfer_previews().restore(&record) {
                tracing::warn!("could not restore sync preview {preview_id}: {restore_error:#}");
            }
            return Err(error);
        }
    };
    state
        .transfer_previews()
        .remove_source_snapshot(&record.source_snapshot_file);
    Ok(Json(ApiResponse::success(result)))
}
