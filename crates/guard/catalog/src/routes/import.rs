//! Importing frames into a database: the folders to choose from, the
//! import job and its progress, and automatic import.

use std::sync::Arc;

use axum::{extract::State, Json};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;

use crate::api::{ImportRequest, ImportStatusResponse};
use crate::import_host::{ImportHost, ImportRouteCatalog};
use crate::import_run::spawn_import_job;

/// Whether every requested directory sits at or below one of the
/// database's configured image roots, after resolving symlinks on both
/// sides. Paths that fail to resolve are NOT within the roots.
fn dirs_within_roots(requested: &[String], roots: &[String]) -> bool {
    let resolved_roots: Vec<std::path::PathBuf> = roots
        .iter()
        .filter_map(|root| dunce::canonicalize(root).ok())
        .collect();
    if resolved_roots.is_empty() {
        return false;
    }
    requested.iter().all(|dir| {
        dunce::canonicalize(dir)
            .is_ok_and(|resolved| resolved_roots.iter().any(|root| resolved.starts_with(root)))
    })
}

/// One directory in the import folder listing.
#[derive(Debug, serde::Serialize, ts_rs::TS)]
pub struct ImportFolder {
    pub path: String,
    pub name: String,
    pub children: Vec<ImportFolder>,
}

fn list_subfolders(dir: &std::path::Path, depth: usize) -> Vec<ImportFolder> {
    if depth == 0 {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut folders: Vec<ImportFolder> = entries
        .flatten()
        .filter(|entry| entry.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let path = entry.path();
            Some(ImportFolder {
                name,
                children: list_subfolders(&path, depth - 1),
                path: path.to_string_lossy().into_owned(),
            })
        })
        .collect();
    folders.sort_by(|a, b| a.name.cmp(&b.name));
    folders
}

/// `GET /api/db/{db_id}/import/folders` — the configured image roots and
/// two levels of their subdirectories, for choosing what an import scans.
pub async fn get_import_folders(
    ImportRouteCatalog(ctx): ImportRouteCatalog,
) -> Result<Json<ApiResponse<Vec<ImportFolder>>>, AppError> {
    let roots = ctx.catalog().image_dirs.clone();
    let listing = tokio::task::spawn_blocking(move || {
        roots
            .iter()
            .map(|root| {
                let path = std::path::Path::new(root);
                ImportFolder {
                    name: path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| root.clone()),
                    path: root.clone(),
                    children: list_subfolders(path, 2),
                }
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| AppError::InternalError(format!("folder listing: {e}")))?;
    Ok(Json(ApiResponse::success(listing)))
}

/// `POST /api/db/{db_id}/import` — start a background FITS import into an
/// existing database. One import runs per database at a time.
pub async fn start_import_route<H: ImportHost>(
    State(state): State<Arc<H>>,
    ImportRouteCatalog(ctx): ImportRouteCatalog,
    Json(req): Json<ImportRequest>,
) -> Result<Json<ApiResponse<ImportStatusResponse>>, AppError> {
    // Importing into a configured database is ordinary work. Naming the
    // directories to read is not: that is a caller-chosen server path, so it
    // needs the same consent as registry CRUD. Without the flag we import
    // only from directories the operator already configured.
    let dirs = match req.image_dirs {
        Some(dirs) if !dirs.is_empty() => {
            // A folder inside an already-configured root was consented to
            // when the root was; only a NEW server path needs the
            // management grant.
            if !dirs_within_roots(&dirs, &ctx.catalog().image_dirs) {
                state.require_database_management()?;
            }
            dirs
        }
        // The database's own folders: a missing one is skipped, as the
        // automatic import skips it. One named in the request is not.
        _ => {
            let (dirs, missing) = ctx.catalog().split_image_dirs();
            if dirs.is_empty() && !missing.is_empty() {
                return Err(AppError::BadRequest(format!(
                    "image directory does not exist: {}",
                    missing.join(", ")
                )));
            }
            if !missing.is_empty() {
                tracing::warn!(
                    db = %ctx.catalog().id,
                    "Import skips missing image directories: {}",
                    missing.join(", ")
                );
            }
            dirs
        }
    };
    if dirs.is_empty() {
        return Err(AppError::BadRequest(
            "no image directories: pass image_dirs or configure them on the database".into(),
        ));
    }
    for dir in &dirs {
        if !std::path::Path::new(dir).is_dir() {
            return Err(AppError::BadRequest(format!(
                "image directory does not exist: {}",
                dir
            )));
        }
    }

    let options = psf_guard_import::commands::import::ImportOptions {
        time_gap_days: req
            .time_gap_days
            .unwrap_or(psf_guard_import::commands::import::grouping::DEFAULT_TIME_GAP_DAYS),
        profile_id: req.profile_id,
        dry_run: req.dry_run,
        attach_existing: req.attach_existing.unwrap_or(true),
        match_radius_deg: req
            .match_radius_deg
            .unwrap_or(psf_guard_import::commands::import::DEFAULT_MATCH_RADIUS_DEG),
        // The import job applies the database's setting.
        match_by_position: true,
        scope: req.scope.unwrap_or_default(),
        skip_processed: req.skip_processed.unwrap_or(false),
        // The database's setting decides; the import job applies it.
        pair_derivatives: true,
        accept_other_rigs: req.accept_other_rigs.unwrap_or(false),
        only_new: false,
        // The import job applies the database's light filters.
        light_filter: Default::default(),
        // A person asked for this import, and previews it first.
        new_targets: psf_guard_core::import_settings::NewTargets::Create,
        admit_removed_names: false,
        // The import job sets it when it walks every image folder.
        find_files: None,
    };
    let started = spawn_import_job(
        &state,
        Arc::clone(&ctx),
        dirs,
        options,
        req.backfill.unwrap_or(false),
        req.fill_metadata.unwrap_or(true),
    );
    Ok(Json(ApiResponse::success(ImportStatusResponse {
        started,
        progress: crate::import_job::progress_snapshot(ctx.import_job()),
    })))
}

/// `GET /api/db/{db_id}/autoimport` — the automatic import's settings,
/// schedule, and last run.
pub async fn get_autoimport_status<H: ImportHost>(
    State(state): State<Arc<H>>,
    ImportRouteCatalog(ctx): ImportRouteCatalog,
) -> Result<Json<ApiResponse<crate::autoimport::AutoImportStatus>>, AppError> {
    Ok(Json(ApiResponse::success(
        state.import_jobs().autoimport.status(&*ctx),
    )))
}

/// `POST /api/db/{db_id}/autoimport/run` — run the automatic import now,
/// with its configured scope, from the configured folders. Works whether or
/// not a schedule is set; the settings still decide what a run takes.
pub async fn run_autoimport_now<H: ImportHost>(
    State(state): State<Arc<H>>,
    ImportRouteCatalog(ctx): ImportRouteCatalog,
) -> Result<Json<ApiResponse<ImportStatusResponse>>, AppError> {
    let settings = ctx.autoimport_settings().cloned().unwrap_or_default();
    let started = crate::autoimport::start(
        &state,
        Arc::clone(&ctx),
        &settings,
        crate::autoimport::Reason::Manual,
        std::time::Instant::now(),
    )
    .map_err(|error| AppError::BadRequest(error.to_string()))?;
    if !started {
        return Err(AppError::Conflict(
            "an import is already running for this database".into(),
        ));
    }
    Ok(Json(ApiResponse::success(ImportStatusResponse {
        started,
        progress: crate::import_job::progress_snapshot(ctx.import_job()),
    })))
}

/// `POST /api/db/{db_id}/import/stop` — stop the database's import or
/// import preview. An import that is writing rolls back. Replies whether
/// one was running.
pub async fn stop_import_route<H: ImportHost>(
    State(state): State<Arc<H>>,
    ImportRouteCatalog(ctx): ImportRouteCatalog,
) -> Json<ApiResponse<bool>> {
    Json(ApiResponse::success(crate::import_job::stop(
        &*state, &*ctx,
    )))
}

/// `GET /api/db/{db_id}/import` — import job progress (1s poll).
pub async fn get_import_progress(
    ImportRouteCatalog(ctx): ImportRouteCatalog,
) -> Result<Json<ApiResponse<ImportStatusResponse>>, AppError> {
    let progress = crate::import_job::progress_snapshot(ctx.import_job());
    Ok(Json(ApiResponse::success(ImportStatusResponse {
        started: progress.running,
        progress,
    })))
}
