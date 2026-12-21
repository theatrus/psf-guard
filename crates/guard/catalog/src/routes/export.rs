//! Exporting a database's frames: an archive, a local folder, or a
//! server-side export with its progress.

use std::sync::Arc;

use axum::{
    extract::{Query, State},
    Json,
};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_stacking::ids::{ProjectId, TargetId};
use serde::{Deserialize, Serialize};

use crate::export_job::{ExportHost, ExportRouteCatalog};

/// Query for `GET /api/db/{db_id}/export` — stream selected lights as a
/// store-mode zip laid out `<target>/LIGHT/<filter>/...` (rejects excluded).
#[derive(Debug, Deserialize, Default)]
pub struct ExportQuery {
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    #[serde(default)]
    pub target_id: Option<TargetId>,
    #[serde(default)]
    pub include_pending: bool,
    /// Export the lights without calibration frames, for someone who
    /// calibrates with their own masters.
    #[serde(default)]
    pub exclude_calibration: bool,
    /// Restrict to one filter name (exact, case-insensitive).
    #[serde(default)]
    pub filter_name: Option<String>,
    /// How the destination tree is arranged.
    #[serde(default)]
    pub layout: psf_stacking::hosted::ExportLayout,
    /// `reference` streams only the WBPP runner scripts, which name the
    /// frames where they are, instead of the frames; anything else streams
    /// the frames. Needs the WBPP layout.
    #[serde(default)]
    pub placement: Option<psf_guard_import::commands::export::Placement>,
    /// For a referenced export: the folder the runner names frames below,
    /// as the server sees it. Absent, the frames' common parent.
    #[serde(default)]
    pub local_root: Option<String>,
    /// For a referenced export: that same folder as the machine that runs
    /// the stacking sees it, when that is not the server.
    #[serde(default)]
    pub remote_root: Option<String>,
    /// The WBPP settings the runner passes, one query parameter each since a
    /// query string carries no nesting. Absent means the defaults.
    #[serde(default)]
    pub wbpp_quality: Option<psf_guard_core::wbpp_options::WbppQuality>,
    #[serde(default)]
    pub wbpp_fast_integration: Option<psf_guard_core::wbpp_options::WbppFastIntegration>,
    #[serde(default)]
    pub wbpp_drizzle: Option<psf_guard_core::wbpp_options::WbppDrizzle>,
    #[serde(default)]
    pub wbpp_autocrop: Option<bool>,
    #[serde(default)]
    pub wbpp_rejection: Option<psf_guard_core::wbpp_options::WbppRejection>,
}

impl ExportQuery {
    pub fn wbpp_options(&self) -> psf_guard_core::wbpp_options::WbppOptions {
        let defaults = psf_guard_core::wbpp_options::WbppOptions::default();
        psf_guard_core::wbpp_options::WbppOptions {
            quality: self.wbpp_quality.unwrap_or(defaults.quality),
            fast_integration: self
                .wbpp_fast_integration
                .unwrap_or(defaults.fast_integration),
            drizzle: self.wbpp_drizzle.unwrap_or(defaults.drizzle),
            autocrop: self.wbpp_autocrop,
            rejection: self.wbpp_rejection,
        }
    }
}

/// Body of `POST /api/db/{db_id}/export/local` — place the selected lights
/// into a folder on the SERVER's filesystem (desktop/Tauri mode, where the
/// server is the user's own machine). Management-gated: on a remote server
/// this writes to arbitrary paths.
#[derive(Debug, Deserialize)]
pub struct LocalExportRequest {
    /// Destination folder (absolute path on the server machine).
    pub dest: String,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    #[serde(default)]
    pub target_id: Option<TargetId>,
    #[serde(default)]
    pub include_pending: bool,
    /// Export the lights without calibration frames, for someone who
    /// calibrates with their own masters.
    #[serde(default)]
    pub exclude_calibration: bool,
    #[serde(default)]
    pub filter_name: Option<String>,
    /// How the destination tree is arranged.
    #[serde(default)]
    pub layout: psf_stacking::hosted::ExportLayout,
    /// Hardlink instead of copy (instant, no extra disk on the same
    /// filesystem; automatically falls back to copy). Default true. Older
    /// spelling of `placement`, which wins when both are given.
    #[serde(default)]
    pub link: Option<bool>,
    /// How the frames land: copy, hardlink, reflink, symlink, or reference
    /// (place nothing; the WBPP runner names the originals).
    #[serde(default)]
    pub placement: Option<psf_guard_import::commands::export::Placement>,
    /// The WBPP settings the runner passes. Absent means the defaults.
    #[serde(default)]
    pub wbpp: Option<psf_guard_core::wbpp_options::WbppOptions>,
    /// For a referenced export: the folder the runner names frames below,
    /// as this machine sees it. Absent, the frames' common parent.
    #[serde(default)]
    pub local_root: Option<String>,
    /// For a referenced export: that same folder as the machine that runs
    /// the stacking sees it, when that is not this machine.
    #[serde(default)]
    pub remote_root: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

/// Body of `POST /api/db/{db_id}/export/server` — run the export into the
/// operator-configured export directory as a background job. There is no
/// destination field: consent to write was given when the directory was
/// configured, which is what lets this route skip the management grant.
#[derive(Debug, Deserialize)]
pub struct ServerExportRequest {
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    #[serde(default)]
    pub target_id: Option<TargetId>,
    #[serde(default)]
    pub include_pending: bool,
    /// Export the lights without calibration frames, for someone who
    /// calibrates with their own masters.
    #[serde(default)]
    pub exclude_calibration: bool,
    #[serde(default)]
    pub filter_name: Option<String>,
    #[serde(default)]
    pub layout: psf_stacking::hosted::ExportLayout,
    /// Folder created below the configured directory, so repeated exports
    /// of different scopes do not interleave. Sanitized to one path
    /// component; empty or absent exports into the directory itself.
    #[serde(default)]
    pub subdirectory: Option<String>,
    /// Display label for the progress line ("project Bubble").
    #[serde(default)]
    pub scope_label: Option<String>,
    /// How the frames land. Default reflink: a clone where the filesystem
    /// can, a copy elsewhere. Symlink points the tree at the originals;
    /// reference places nothing and names them in the WBPP runner.
    #[serde(default)]
    pub placement: Option<psf_guard_import::commands::export::Placement>,
    /// For a referenced export: the folder the runner names frames below,
    /// as the server sees it. Absent, the frames' common parent.
    #[serde(default)]
    pub local_root: Option<String>,
    /// For a referenced export: that same folder as the machine that runs
    /// the stacking sees it, when that is not the server.
    #[serde(default)]
    pub remote_root: Option<String>,
    /// The WBPP settings the runner passes. Absent means the defaults.
    #[serde(default)]
    pub wbpp: Option<psf_guard_core::wbpp_options::WbppOptions>,
}

/// Response of both methods on `/api/db/{db_id}/export/server`. On POST,
/// `started` says whether THIS request began the job; on GET it mirrors
/// `progress.running`.
#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "ExportStatus")]
pub struct ExportStatusResponse {
    pub started: bool,
    pub progress: crate::export_job::ExportJobProgress,
}

/// `GET /api/db/{db_id}/export` — stream selected non-rejected lights and
/// safely matched raw calibration frames as an uncompressed (store-mode) zip,
/// laid out exactly like the CLI export. FITS doesn't compress, so store mode
/// streams at wire speed with no server-side staging. Read-only, so it is not
/// management-gated.
pub async fn export_archive_route(
    ExportRouteCatalog(ctx): ExportRouteCatalog,
    Query(query): Query<ExportQuery>,
) -> Result<axum::response::Response, AppError> {
    use axum::body::Body;
    use axum::http::header;
    use psf_guard_import::commands::export::{plan_export_in, ExportOptions};

    let options = ExportOptions {
        include_pending: query.include_pending,
        exclude_calibration: query.exclude_calibration,
        project_id: query.project_id,
        target_id: query.target_id,
        filter_name: query.filter_name.clone(),
        layout: query.layout,
        exclude_uncalibrated: psf_stacking::calibration::exclude_uncalibrated_enabled(),
        ..Default::default()
    };
    // A referenced download is the runner scripts alone: nothing is copied,
    // the scripts name the frames where they are.
    let placement = query
        .placement
        .unwrap_or(psf_guard_import::commands::export::Placement::Copy);
    let files = wbpp_files(
        placement,
        query.local_root.clone(),
        query.remote_root.clone(),
        options.layout,
    )?;
    let wbpp_options = query.wbpp_options();

    // Plan on a blocking thread: it queries the catalog and reads each
    // light's header, which takes seconds on network storage. Files resolve
    // through the cached directory tree, not a fresh walk, and the planner
    // holds no reader across the header reads.
    let plan_ctx = Arc::clone(&ctx);
    let plan = tokio::task::spawn_blocking(move || {
        let tree = crate::refresh::directory_tree(&*plan_ctx)?;
        plan_export_in(plan_ctx.catalog(), &tree, &options)
    })
    .await
    .map_err(|e| AppError::InternalError(format!("export planning task: {e}")))?
    .map_err(|e| AppError::InternalError(format!("planning export: {e}")))?;

    if plan.items.is_empty() {
        return Err(AppError::BadRequest(format!(
            "nothing to export ({} matching rows had missing files, {} lights can't be \
             calibrated)",
            plan.missing.len(),
            plan.uncalibrated.len()
        )));
    }

    let layout = query.layout;
    let scripts_only = !placement.places_files();
    let filename = format!(
        "psf-guard-{}-{}{}.zip",
        if scripts_only {
            "wbpp-scripts"
        } else {
            "export"
        },
        ctx.catalog().id,
        query
            .target_id
            .map(|t| format!("-target{}", t))
            .unwrap_or_default()
    );
    let total_files = if scripts_only { 0 } else { plan.items.len() };
    let db_id = ctx.catalog().id.clone();

    // Zip writer feeds one end of a duplex pipe; the response body streams
    // the other. A mid-stream file error truncates the download (logged) —
    // the client sees a corrupt archive rather than a silent partial success.
    let (writer, reader) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        use async_zip::tokio::write::ZipFileWriter;
        use async_zip::{Compression, ZipEntryBuilder};

        let mut zip = ZipFileWriter::with_tokio(writer);
        for item in plan.items.iter().filter(|_| !scripts_only) {
            let entry_name = item.relative_dest.to_string_lossy().replace('\\', "/");
            let bytes = match tokio::fs::read(&item.source).await {
                Ok(bytes) => bytes,
                Err(e) => {
                    tracing::warn!(
                        "export db={}: aborting stream, {} unreadable: {}",
                        db_id,
                        item.source.display(),
                        e
                    );
                    return;
                }
            };
            let entry = ZipEntryBuilder::new(entry_name.into(), Compression::Stored);
            if let Err(e) = zip.write_entry_whole(entry, &bytes).await {
                tracing::warn!("export db={}: zip write failed: {}", db_id, e);
                return;
            }
        }
        // A download has no summary to read, so the lights left out because
        // they can't be calibrated, and the lights that go out with no flats,
        // are listed in notes beside the frames.
        if let Some(note) = plan.uncalibrated_note() {
            let entry = ZipEntryBuilder::new(
                psf_guard_import::commands::export::UNCALIBRATED_NOTE
                    .to_string()
                    .into(),
                Compression::Stored,
            );
            if let Err(e) = zip.write_entry_whole(entry, note.as_bytes()).await {
                tracing::warn!("export db={}: zip write failed: {}", db_id, e);
                return;
            }
        }
        if let Some(note) = plan.missing_calibration_note() {
            let entry = ZipEntryBuilder::new(
                psf_guard_import::commands::export::MISSING_CALIBRATION_NOTE
                    .to_string()
                    .into(),
                Compression::Stored,
            );
            if let Err(e) = zip.write_entry_whole(entry, note.as_bytes()).await {
                tracing::warn!("export db={}: zip write failed: {}", db_id, e);
                return;
            }
        }
        if let Some(note) = plan.flat_note() {
            let entry = ZipEntryBuilder::new(
                psf_guard_import::commands::export::FLATS_NOTE
                    .to_string()
                    .into(),
                Compression::Stored,
            );
            if let Err(e) = zip.write_entry_whole(entry, note.as_bytes()).await {
                tracing::warn!("export db={}: zip write failed: {}", db_id, e);
                return;
            }
        }
        // The runner scripts ride along in the zip, so an export unpacked on
        // the machine PixInsight runs on already knows how to hand itself to
        // WBPP. A zip has no destination path, so nothing here can be
        // inexpressible the way a comma in a local path can be.
        if layout == psf_stacking::hosted::ExportLayout::Wbpp {
            use psf_guard_import::commands::export::wbpp;
            let spec = wbpp::WbppScriptSpec {
                run: psf_guard_core::wbpp_options::WbppRun::default(),
                files,
                options: wbpp_options,
                bpp_main: None,
                stale_frames: Vec::new(),
            };
            let scripts = [
                ("run-wbpp.sh", wbpp::shell_script(&plan, &spec)),
                ("run-wbpp.cmd", wbpp::batch_script(&plan, &spec)),
                (wbpp::JS_RUNNER, wbpp::js_runner(&plan, &spec)),
            ];
            for (name, body) in scripts {
                let entry =
                    ZipEntryBuilder::new(name.into(), Compression::Stored).unix_permissions(0o755);
                if let Err(e) = zip.write_entry_whole(entry, body.as_bytes()).await {
                    tracing::warn!("export db={}: zip write failed: {}", db_id, e);
                    return;
                }
            }
        }
        if let Err(e) = zip.close().await {
            tracing::warn!("export db={}: zip finalize failed: {}", db_id, e);
        } else {
            tracing::info!(
                "export db={}: streamed {} file(s){}",
                db_id,
                total_files,
                if scripts_only {
                    " (runner scripts only)"
                } else {
                    ""
                }
            );
        }
    });

    let body = Body::from_stream(tokio_util::io::ReaderStream::new(reader));
    axum::response::Response::builder()
        .header(header::CONTENT_TYPE, "application/zip")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{}\"", filename),
        )
        .body(body)
        .map_err(|e| AppError::InternalError(format!("building response: {e}")))
}

/// How the WBPP runner of an export finds its frames, from the placement
/// asked for. A referenced export places nothing, so it is only the runner:
/// that needs the WBPP layout, and the request is refused without it.
fn wbpp_files(
    placement: psf_guard_import::commands::export::Placement,
    local_root: Option<String>,
    remote_root: Option<String>,
    layout: psf_stacking::hosted::ExportLayout,
) -> Result<psf_guard_core::wbpp_options::WbppFiles, AppError> {
    use psf_guard_core::wbpp_options::WbppFiles;
    use psf_guard_import::commands::export::{ExportLayout, Placement};
    if placement != Placement::Reference {
        return Ok(WbppFiles::Placed);
    }
    if layout != ExportLayout::Wbpp {
        return Err(AppError::BadRequest(
            "Referencing frames in place only produces the WBPP runner, so it needs the \
             WBPP layout."
                .into(),
        ));
    }
    let given = |root: Option<String>| {
        root.map(|root| root.trim().to_string())
            .filter(|root| !root.is_empty())
    };
    Ok(WbppFiles::Referenced {
        local_root: given(local_root).map(std::path::PathBuf::from),
        remote_root: given(remote_root),
    })
}

/// `POST /api/db/{db_id}/export/local` — run the folder export on the
/// server's own filesystem (copy or hardlink), for desktop/Tauri mode where
/// server and user share a machine. Same selection and layout as the CLI
/// `export` command and the zip stream. Management-gated: a remote client
/// could otherwise write files to arbitrary server paths.
pub async fn export_local_route<H: ExportHost>(
    State(state): State<Arc<H>>,
    ExportRouteCatalog(ctx): ExportRouteCatalog,
    Json(req): Json<LocalExportRequest>,
) -> Result<Json<ApiResponse<psf_guard_import::commands::export::ExportSummary>>, AppError> {
    use psf_guard_import::commands::export::{
        execute_plan_with, plan_export_in, ExportOptions, Placement,
    };

    state.require_database_management()?;
    let dest = req.dest.trim().to_string();
    if dest.is_empty() {
        return Err(AppError::BadRequest("dest must not be empty".into()));
    }

    let options = ExportOptions {
        include_pending: req.include_pending,
        exclude_calibration: req.exclude_calibration,
        project_id: req.project_id,
        target_id: req.target_id,
        filter_name: req.filter_name.clone(),
        layout: req.layout,
        exclude_uncalibrated: psf_stacking::calibration::exclude_uncalibrated_enabled(),
        ..Default::default()
    };
    // `placement` supersedes the older `link` flag, whose default was to
    // hardlink.
    let placement = req.placement.unwrap_or(if req.link.unwrap_or(true) {
        Placement::Hardlink
    } else {
        Placement::Copy
    });
    let files = wbpp_files(
        placement,
        req.local_root.clone(),
        req.remote_root.clone(),
        options.layout,
    )?;
    let dry_run = req.dry_run;

    // Plan and place on a blocking thread, as the zip stream does.
    let plan_ctx = Arc::clone(&ctx);
    let summary = tokio::task::spawn_blocking(move || {
        let tree = crate::refresh::directory_tree(&*plan_ctx)?;
        let plan = plan_export_in(plan_ctx.catalog(), &tree, &options)?;
        let summary = execute_plan_with(
            &plan,
            std::path::Path::new(&dest),
            placement,
            dry_run,
            &mut |_, _| {},
        );
        if options.layout == psf_stacking::hosted::ExportLayout::Wbpp && !dry_run {
            use psf_guard_import::commands::export::{wbpp, write_wbpp_scripts};
            // With frames placed, a runner that cannot be written is worth
            // logging but never worth failing the export over. A referenced
            // export IS the runner, so there it is the failure.
            let spec = wbpp::WbppScriptSpec {
                run: psf_guard_core::wbpp_options::WbppRun::default(),
                files: files.clone(),
                options: req.wbpp.clone().unwrap_or_default(),
                bpp_main: None,
                stale_frames: Vec::new(),
            };
            if let Err(error) = write_wbpp_scripts(&plan, std::path::Path::new(&dest), &spec) {
                if !placement.places_files() {
                    return Err(error);
                }
                tracing::warn!("No WBPP runner script: {error}");
            }
        }
        Ok::<_, anyhow::Error>(summary)
    })
    .await
    .map_err(|e| AppError::InternalError(format!("export task: {e}")))?
    .map_err(|e| AppError::InternalError(format!("export: {e}")))?;

    tracing::info!(
        "Local export db={}: planned={} copied={} linked={} symlinked={} referenced={} skipped={} missing={} uncalibrated={} without_flats={} errors={}{}",
        ctx.catalog().id,
        summary.planned,
        summary.copied,
        summary.linked,
        summary.symlinked,
        summary.referenced,
        summary.skipped_existing,
        summary.missing,
        summary.uncalibrated,
            summary.without_flats,
        summary.errors,
        if dry_run { " (dry-run)" } else { "" }
    );
    Ok(Json(ApiResponse::success(summary)))
}

/// `POST /api/db/{db_id}/export/server` — run the export into the
/// operator-configured export directory as a background job. Unlike
/// `/export/local`, the caller never names a path: the operator consented
/// to writes here when configuring the directory, so no management grant
/// is needed. Reflinks where the filesystem supports it, copies elsewhere.
pub async fn start_server_export_route<H: ExportHost>(
    State(state): State<Arc<H>>,
    ExportRouteCatalog(ctx): ExportRouteCatalog,
    Json(req): Json<ServerExportRequest>,
) -> Result<Json<ApiResponse<ExportStatusResponse>>, AppError> {
    use crate::export_job;
    use psf_guard_import::commands::export::{sanitize_component, ExportOptions, Placement};

    let Some(export_root) = ctx.export_dir().map(std::path::Path::to_path_buf) else {
        return Err(AppError::BadRequest(
            "No export directory is configured for this database. Set one in Settings, \
             or edit the registry's export_dir."
                .into(),
        ));
    };
    let dest = match req.subdirectory.as_deref().map(str::trim) {
        Some(subdirectory) if !subdirectory.is_empty() => {
            export_root.join(sanitize_component(subdirectory))
        }
        _ => export_root,
    };
    let scope = req
        .scope_label
        .clone()
        .filter(|label| !label.trim().is_empty())
        .unwrap_or_else(|| "selection".into());

    let options = ExportOptions {
        include_pending: req.include_pending,
        exclude_calibration: req.exclude_calibration,
        project_id: req.project_id,
        target_id: req.target_id,
        filter_name: req.filter_name.clone(),
        layout: req.layout,
        exclude_uncalibrated: psf_stacking::calibration::exclude_uncalibrated_enabled(),
        ..Default::default()
    };
    let placement = req.placement.unwrap_or(Placement::Reflink);
    let files = wbpp_files(
        placement,
        req.local_root.clone(),
        req.remote_root.clone(),
        options.layout,
    )?;

    let wbpp_options = req.wbpp.clone().unwrap_or_default();
    let store = Arc::clone(ctx.export_job());
    if !export_job::try_begin(&store, dest.display().to_string(), scope) {
        return Ok(Json(ApiResponse::success(ExportStatusResponse {
            started: false,
            progress: export_job::progress_snapshot(&store),
        })));
    }

    let run = export_job::ExportRun {
        ctx: Arc::clone(&ctx),
        dest,
        options,
        placement,
        files,
        wbpp_options,
    };
    state
        .exports()
        .request(&state, &ctx.catalog().key(), |queue| {
            queue.pending = Some(run)
        });

    Ok(Json(ApiResponse::success(ExportStatusResponse {
        started: true,
        progress: export_job::progress_snapshot(&store),
    })))
}

/// `POST /api/db/{db_id}/export/server/stop` — stop the database's export
/// before its next file. Replies whether one was running.
pub async fn stop_server_export_route<H: ExportHost>(
    State(state): State<Arc<H>>,
    ExportRouteCatalog(ctx): ExportRouteCatalog,
) -> Json<ApiResponse<bool>> {
    Json(ApiResponse::success(crate::export_job::stop(
        &*state, &*ctx,
    )))
}

/// `GET /api/db/{db_id}/export/server` — progress of the export job.
pub async fn get_server_export_progress(
    ExportRouteCatalog(ctx): ExportRouteCatalog,
) -> Result<Json<ApiResponse<ExportStatusResponse>>, AppError> {
    let progress = crate::export_job::progress_snapshot(ctx.export_job());
    Ok(Json(ApiResponse::success(ExportStatusResponse {
        started: progress.running,
        progress,
    })))
}
