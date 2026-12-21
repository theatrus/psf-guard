//! Importing frames into a database: the folders to choose from, the
//! import job and its progress, and automatic import.

use super::*;
use psf_guard_core::host::ServerSettings;

/// Whether every requested directory sits at or below one of the
/// database's configured image roots, after resolving symlinks on both
/// sides. Paths that fail to resolve are NOT within the roots.
pub(super) fn dirs_within_roots(requested: &[String], roots: &[String]) -> bool {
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

pub(super) fn list_subfolders(dir: &std::path::Path, depth: usize) -> Vec<ImportFolder> {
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
    ctx: DbContext,
) -> Result<Json<ApiResponse<Vec<ImportFolder>>>, AppError> {
    let roots = ctx.image_dirs.clone();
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
pub async fn start_import_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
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
            if !dirs_within_roots(&dirs, &ctx.image_dirs) {
                state.require_database_management()?;
            }
            dirs
        }
        // The database's own folders: a missing one is skipped, as the
        // automatic import skips it. One named in the request is not.
        _ => {
            let (dirs, missing) = ctx.split_image_dirs();
            if dirs.is_empty() && !missing.is_empty() {
                return Err(AppError::BadRequest(format!(
                    "image directory does not exist: {}",
                    missing.join(", ")
                )));
            }
            if !missing.is_empty() {
                tracing::warn!(
                    db = %ctx.id,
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
        ctx.0.clone(),
        dirs,
        options,
        req.backfill.unwrap_or(false),
        req.fill_metadata.unwrap_or(true),
    );
    Ok(Json(ApiResponse::success(ImportStatusResponse {
        started,
        progress: psf_guard_catalog::import_job::progress_snapshot(&ctx.jobs.import_job),
    })))
}

/// `GET /api/db/{db_id}/autoimport` — the automatic import's settings,
/// schedule, and last run.
pub async fn get_autoimport_status(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
) -> Result<Json<ApiResponse<psf_guard_catalog::autoimport::AutoImportStatus>>, AppError> {
    Ok(Json(ApiResponse::success(
        state.jobs.catalogs.imports.autoimport.status(&*ctx.0),
    )))
}

/// `POST /api/db/{db_id}/autoimport/run` — run the automatic import now,
/// with its configured scope, from the configured folders. Works whether or
/// not a schedule is set; the settings still decide what a run takes.
pub async fn run_autoimport_now(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
) -> Result<Json<ApiResponse<ImportStatusResponse>>, AppError> {
    let settings = ctx.settings.autoimport.clone().unwrap_or_default();
    let started = psf_guard_catalog::autoimport::start(
        &state,
        ctx.0.clone(),
        &settings,
        psf_guard_catalog::autoimport::Reason::Manual,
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
        progress: psf_guard_catalog::import_job::progress_snapshot(&ctx.jobs.import_job),
    })))
}

/// `POST /api/db/{db_id}/import/stop` — stop the database's import or
/// import preview. An import that is writing rolls back. Replies whether
/// one was running.
pub async fn stop_import_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
) -> Json<ApiResponse<bool>> {
    Json(ApiResponse::success(psf_guard_catalog::import_job::stop(
        &*state, &*ctx.0,
    )))
}

/// `GET /api/db/{db_id}/import` — import job progress (1s poll).
pub async fn get_import_progress(
    ctx: DbContext,
) -> Result<Json<ApiResponse<ImportStatusResponse>>, AppError> {
    let progress = psf_guard_catalog::import_job::progress_snapshot(&ctx.jobs.import_job);
    Ok(Json(ApiResponse::success(ImportStatusResponse {
        started: progress.running,
        progress,
    })))
}

/// Filesystem-safe stem for a managed database file, derived from the
/// user-facing name (`My Rig!` → `my-rig`).
pub(super) fn sanitize_file_stem(name: &str) -> String {
    let mut stem: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while stem.contains("--") {
        stem = stem.replace("--", "-");
    }
    let stem = stem.trim_matches('-').to_string();
    if stem.is_empty() {
        "database".to_string()
    } else {
        stem
    }
}

/// First non-existing `<base>/<stem>[-N].sqlite`.
pub(super) fn unique_db_file(base: &std::path::Path, stem: &str) -> std::path::PathBuf {
    let candidate = base.join(format!("{stem}.sqlite"));
    if !candidate.exists() {
        return candidate;
    }
    for n in 2.. {
        let candidate = base.join(format!("{stem}-{n}.sqlite"));
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!()
}

#[cfg(test)]
mod renamed_file_tests {
    use super::*;
    use std::io::Write;
    use std::path::Path;

    fn card(output: &mut Vec<u8>, text: &str) {
        let mut bytes = text.as_bytes().to_vec();
        bytes.resize(80, b' ');
        output.extend_from_slice(&bytes);
    }

    fn write_light(path: &Path) {
        let mut header = Vec::new();
        for text in [
            "SIMPLE  =                    T",
            "BITPIX  =                   16",
            "NAXIS   =                    2",
            "NAXIS1  =                   10",
            "NAXIS2  =                   10",
            "IMAGETYP= 'LIGHT'",
            "OBJECT  = 'Jellyfish Nebula SHO'",
            "FILTER  = 'SII'",
            "DATE-OBS= '2026-10-27T23:06:46'",
            "EXPTIME =                300.0",
            "END",
        ] {
            card(&mut header, text);
        }
        header.resize(header.len().div_ceil(2880) * 2880, b' ');
        let mut file = std::fs::File::create(path).unwrap();
        file.write_all(&header).unwrap();
        file.write_all(&[0u8; 2880]).unwrap();
    }

    /// #1020: the automatic import walks every image folder, so a file
    /// renamed after it was imported keeps its light instead of making a
    /// second one.
    #[test]
    fn an_automatic_import_gives_a_renamed_file_its_light() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        psf_stacking::ts_schema::create_fresh_db(&database).unwrap();
        let images = temp.path().join("images");
        std::fs::create_dir_all(&images).unwrap();
        let ctx = DatabaseContext::new(
            "test".into(),
            "Test".into(),
            database.to_string_lossy().into_owned(),
            crate::databases::database_context::DatabaseFolders::images(vec![images
                .to_string_lossy()
                .into_owned()]),
            temp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let options = psf_guard_import::commands::import::ImportOptions {
            only_new: true,
            ..Default::default()
        };
        let scheduler = psf_guard_catalog::autoimport::AutoImportScheduler::default();
        let run = || {
            let claim = psf_guard_catalog::import_job::try_begin(
                &ctx.jobs.import_job,
                ctx.image_dirs.clone(),
                false,
            )
            .unwrap();
            let outcome = run_import_blocking(
                &scheduler,
                &ctx,
                &ctx.image_dir_paths,
                &options,
                claim,
                &psf_stacking::concurrency::Stop::new(),
                &|| false,
            )
            .unwrap();
            psf_guard_catalog::import_job::finish(&ctx.jobs.import_job, claim, None);
            outcome
        };
        let old = images.join("Jellyfish_Session_2026-10-27_0051.fits");
        let new = images.join("Jellyfish_Session_2026-10-27A_0051.fits");
        write_light(&old);
        assert_eq!(run().imported, 1);

        std::fs::rename(&old, &new).unwrap();
        let outcome = run();

        assert_eq!((outcome.renamed, outcome.imported), (1, 0));
        let conn = rusqlite::Connection::open(&database).unwrap();
        let names: Vec<String> = conn
            .prepare("SELECT json_extract(metadata, '$.FileName') FROM acquiredimage")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(names, vec![new.to_string_lossy().into_owned()]);
    }
}
