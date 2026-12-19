//! Per-database state and operations.
//!
//! Each configured database has exactly one `DatabaseContext`. It owns the
//! SQLite connection, the directory tree cache for that database's image
//! directories, the file-existence cache, and the refresh coordination
//! primitives. `AppState` holds a map of these keyed by slug.
//!
//! Methods on `DatabaseContext` are the canonical implementations for what
//! used to be on `AppState`; `AppState` keeps thin compatibility shims for
//! handlers until B2 nests them under `/api/db/{slug}/...`.

use anyhow::Result;
use psf_guard_catalog::files::{
    publish_directory_tree_cache, publish_file_check_cache, CatalogFiles, RefreshStage,
    RefreshStatus,
};
use psf_stacking::directory_tree::DirectoryTree;
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::Mutex as TokioMutex;

// How the server opens its catalogs; see the module.
use psf_guard_core::scheduler_connection::open_scheduler_connection;

/// How long the index build waits for the catalog's write lock before giving
/// up for now. Deliberately short: a Sync apply or an upload may be saving
/// frames into this file, and a query that scans is far better than a
/// capture that waits.
pub(crate) const INDEX_BUILD_BUSY_TIMEOUT: Duration = Duration::from_secs(2);

use psf_guard_core::catalog::lock_recover;

/// A weak link from a database context to the server that serves it, so
/// work the context finishes on its own, such as a directory refresh, can
/// reach that server's jobs without keeping the server alive.
#[derive(Clone, Default)]
pub struct ServerLink(Arc<std::sync::Mutex<std::sync::Weak<crate::server::state::AppState>>>);

impl ServerLink {
    /// Link the context to `state`, replacing any earlier server.
    pub fn attach(&self, state: &Arc<crate::server::state::AppState>) {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Arc::downgrade(state);
    }

    /// The linked server, while it is running.
    pub fn server(&self) -> Option<Arc<crate::server::state::AppState>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .upgrade()
    }
}

/// All per-database state for the running server.
pub struct DatabaseContext {
    /// The slug, name and file, the folders, and the connection. The
    /// context dereferences to it, so `ctx.id` and `ctx.db()` read it.
    pub catalog: psf_guard_core::catalog::Catalog,
    /// The catalog's settings from the registry and Settings.
    pub settings: CatalogSettings,
    /// The server whose jobs work for this catalog, once one has started
    /// work for it. A finished directory refresh tells those jobs.
    pub server: ServerLink,
    pub(crate) exposure_groups_cache:
        Arc<Mutex<psf_guard_core::exposure_groups::ProjectExposureGroupsCache>>,
    /// Frame sizes by camera setup, for the grid's thumbnails. A setup's
    /// size does not change with the catalog, so a reopen keeps them.
    pub(crate) frame_shapes: Arc<Mutex<psf_guard_catalog::frame_shapes::FrameShapes>>,
    pub(crate) organization_mutex: Arc<Mutex<()>>,
    /// What the catalog knows about its files: the folder index, file
    /// checks, and remote-upload verifications.
    pub files: CatalogFiles,
    /// Serializes memory-heavy on-demand plate solves within one database.
    /// A waiting duplicate re-checks the persistent cache before decoding
    /// pixels, so rapid clicks share the first completed solution.
    pub astrometry_solve_mutex: Arc<TokioMutex<()>>,
    /// In-memory view of the persisted astrometry evidence, so sequence
    /// requests do not re-read and re-parse one JSON per frame per request.
    pub astrometry_evidence: Arc<psf_guard_quality::astrometry::AstrometryEvidenceCache>,
    /// Per-DB spatial (occlusion) metrics store + scan progress; persisted
    /// under `cache_dir` as spatial_metrics.json.
    pub spatial_metrics: psf_guard_quality::spatial_scan::SharedSpatialStore,
    /// The catalog's import, export, outside stacking run and quality
    /// analysis, each with the record its page polls.
    pub jobs: CatalogJobRecords,
}

/// One catalog's settings, from its registry entry and the Settings page.
/// Clones share the live settings.
#[derive(Clone)]
pub struct CatalogSettings {
    pub ts_sync: Option<psf_guard_core::ts_sync_settings::Settings>,
    pub remote_image_upload: Option<psf_guard_core::db_registry::RemoteImageUploadConfig>,
    pub remote_image_upload_dir: Option<PathBuf>,
    /// Operator-configured destination for UI-triggered exports. Consent to
    /// write here was given when the directory was configured, so the export
    /// job runs without the database-management grant.
    pub export_dir: Option<PathBuf>,
    /// Where this rig's finished work lives; a WBPP run's masters are saved
    /// below it on request. Consent to write there was given when it was
    /// configured.
    pub process_dir: Option<PathBuf>,
    /// Automatic import of new frames, when the operator turned it on.
    pub autoimport: Option<psf_guard_core::db_registry::AutoImportSettings>,
    /// What every import from the image folders leaves out.
    pub scan_rules: psf_guard_core::scan_rules::ScanRules,
    /// Scan frames that arrive by sync, upload or auto-import for quality.
    /// Settings changes it on the live context.
    pub analyze_new_frames: psf_stacking::concurrency::LiveSetting,
    /// Pair calibrated and registered copies with their lights, on import
    /// and in the background pass. Settings changes it on the live context.
    pub pair_calibrated_copies: psf_stacking::concurrency::LiveSetting,
    /// Measure quality on calibrated copies instead of raw files.
    pub scan_calibrated_copies: psf_stacking::concurrency::LiveSetting,
}

/// One catalog's jobs, each with the record its page polls. Clones share
/// the records.
#[derive(Clone, Default)]
pub struct CatalogJobRecords {
    /// The newest import or import preview (see `server::import_job`).
    pub import_job: crate::server::import_job::SharedImportJob,
    /// The newest export (see `server::export_job`).
    pub export_job: crate::server::export_job::SharedExportJob,
    /// The newest outside stacking run (see `server::wbpp_run`).
    pub wbpp_run: psf_guard_stack_preview::wbpp_run::SharedWbppRun,
    /// The database-wide quality analysis.
    pub quality_backfill: crate::server::quality_backfill::SharedQualityBackfill,
    /// Held while a remotely posted image is published or imported, so
    /// file name checks and inserts in one database do not interleave.
    pub image_import_mutex: Arc<TokioMutex<()>>,
}

/// A database's own folders, as its registry entry gives them.
#[derive(Debug, Clone, Default)]
pub struct DatabaseFolders {
    /// The folders its frames are in; at least one.
    pub image_dirs: Vec<String>,
    /// Where uploaded frames go, when it takes them.
    pub remote_image_upload: Option<psf_guard_core::db_registry::RemoteImageUploadConfig>,
    pub export_dir: Option<String>,
    pub process_dir: Option<String>,
}

impl DatabaseFolders {
    /// Image folders alone: no uploads, export or process folder.
    pub fn images(image_dirs: Vec<String>) -> Self {
        Self {
            image_dirs,
            ..Self::default()
        }
    }
}

impl DatabaseContext {
    /// The image folders that exist now, in their configured order, and the
    /// ones that do not. A missing folder is skipped by an import of the
    /// database's folders rather than failing it.
    pub fn split_image_dirs(&self) -> (Vec<String>, Vec<String>) {
        self.image_dirs
            .iter()
            .cloned()
            .partition(|dir| std::path::Path::new(dir).is_dir())
    }

    /// Open the database a registry entry describes. Every place that turns
    /// an entry into a live context goes through here, so a setting added to
    /// the entry reaches the context in one place.
    pub fn from_entry(
        entry: &psf_guard_core::db_registry::DbEntry,
        roots: impl Into<psf_guard_core::config::StorageRoots>,
    ) -> Result<Self> {
        let mut context = Self::new(
            entry.id.clone(),
            entry.name.clone(),
            entry.db_path.clone(),
            DatabaseFolders {
                image_dirs: entry.image_dirs.clone(),
                remote_image_upload: entry.remote_image_upload.clone(),
                export_dir: entry.export_dir.clone(),
                process_dir: entry.process_dir.clone(),
            },
            roots,
        )?;
        // Not validated here: a hand-edited block must not keep the whole
        // database from opening. The update route validates what it saves,
        // and the scheduler does nothing with a block that names no trigger.
        context.settings.autoimport = entry.autoimport.clone();
        // Not checked here: a folder on a drive that is not mounted must
        // not keep the database from opening. Each Studio document route
        // answers 503 while the folder is missing, and `GET /studio-home`
        // gives the reason as `folder_error`
        // (`psf_guard_studio_pictures::folder_routes::unavailable_folder`).
        context.studio_home.set(
            entry
                .studio_dir
                .as_deref()
                .filter(|folder| !folder.trim().is_empty())
                .map(PathBuf::from),
        );
        context.settings.ts_sync = entry.ts_sync.clone();
        // Not validated here either: a bad pattern fails the import that
        // uses it, with the pattern in the error, rather than the open.
        context.settings.scan_rules = entry.scan_rules.clone().unwrap_or_default();
        context
            .settings
            .analyze_new_frames
            .set(entry.analyze_new_frames);
        context
            .settings
            .pair_calibrated_copies
            .set(entry.pair_calibrated_copies);
        context
            .settings
            .scan_calibrated_copies
            .set(entry.scan_calibrated_copies);
        Ok(context)
    }

    /// `roots` are the server's shared folders; this constructor appends the
    /// slug to each and creates the per-database folders on disk.
    pub fn new(
        id: String,
        name: String,
        db_path: String,
        folders: DatabaseFolders,
        roots: impl Into<psf_guard_core::config::StorageRoots>,
    ) -> Result<Self> {
        use std::path::Path;
        let DatabaseFolders {
            image_dirs,
            remote_image_upload,
            export_dir,
            process_dir,
        } = folders;

        if !Path::new(&db_path).exists() {
            return Err(anyhow::anyhow!("Database file not found: {}", db_path));
        }

        // A folder that is missing (a drive not mounted, a folder moved) does
        // not keep the database from opening: its frames show as not found,
        // and Settings can change the folders. Scans and imports skip it.
        let mut image_dir_paths = Vec::new();
        for dir in &image_dirs {
            if !Path::new(dir).is_dir() {
                tracing::warn!(db = %id, "Image directory not found, skipping it: {dir}");
            }
            image_dir_paths.push(PathBuf::from(dir));
        }

        if image_dirs.is_empty() {
            return Err(anyhow::anyhow!(
                "At least one image directory must be specified"
            ));
        }

        // An upload folder that cannot be used refuses uploads rather than
        // the database. The update route validates what it saves.
        let remote_image_upload_dir = remote_image_upload
            .as_ref()
            .filter(|config| config.enabled)
            .and_then(|config| match config.validated_image_dir(&image_dirs) {
                Ok(dir) => Some(dir),
                Err(error) => {
                    tracing::warn!(db = %id, "Remote image upload is unavailable: {error:#}");
                    None
                }
            });

        // The directory itself may not exist yet (an operator can configure
        // it before mounting the drive); the export job creates it and
        // reports failures per run. Only an obviously unusable value —
        // empty or relative — is refused here.
        let export_dir = export_dir
            .filter(|dir| !dir.trim().is_empty())
            .map(|dir| {
                let path = PathBuf::from(&dir);
                if path.is_relative() {
                    Err(anyhow::anyhow!(
                        "Export directory must be an absolute path: {dir}"
                    ))
                } else {
                    Ok(path)
                }
            })
            .transpose()?;
        let process_dir = process_dir
            .filter(|dir| !dir.trim().is_empty())
            .map(|dir| {
                let path = PathBuf::from(&dir);
                if path.is_relative() {
                    Err(anyhow::anyhow!(
                        "Process directory must be an absolute path: {dir}"
                    ))
                } else {
                    Ok(path)
                }
            })
            .transpose()?;

        let roots = roots.into();
        let cache_dir_path = roots.cache.join(&id);
        let stack_root = roots.stacks.join(&id);
        let calibration_root = roots.calibration.join(&id);
        for (kind, directory) in [
            ("cache", &cache_dir_path),
            ("stack", &stack_root),
            ("calibration", &calibration_root),
        ] {
            std::fs::create_dir_all(directory).map_err(|e| {
                anyhow::anyhow!("Creating {kind} directory {}: {e}", directory.display())
            })?;
        }

        let conn = open_scheduler_connection(&db_path)?;
        // Write-ahead logging on a local disk, the rollback journal on a
        // network share; only PSF Guard opens its catalogs.
        psf_guard_core::catalog_journal::choose(&conn, Path::new(&db_path));
        // Master builds find a catalog's measured flat responses by its path.
        psf_stacking::calibration::flat_groups::register_response_dir(
            Path::new(&db_path),
            cache_dir_path.join(psf_stacking::calibration::flat_groups::CACHE_CATEGORY),
        );

        let connection = psf_guard_core::catalog::CatalogConnection::new(conn, &db_path);
        Ok(Self {
            catalog: psf_guard_core::catalog::Catalog {
                id,
                name,
                database_path: db_path,
                image_dirs,
                image_dir_paths,
                cache_dir_path,
                stack_root,
                calibration_root,
                studio_home: Default::default(),
                connection,
            },
            settings: CatalogSettings {
                ts_sync: None,
                remote_image_upload,
                remote_image_upload_dir,
                export_dir,
                process_dir,
                autoimport: None,
                scan_rules: Default::default(),
                analyze_new_frames: psf_stacking::concurrency::LiveSetting::new(false),
                pair_calibrated_copies: psf_stacking::concurrency::LiveSetting::new(true),
                scan_calibrated_copies: psf_stacking::concurrency::LiveSetting::new(false),
            },
            server: ServerLink::default(),
            exposure_groups_cache: Arc::new(Mutex::new(Default::default())),
            frame_shapes: Arc::new(Mutex::new(Default::default())),
            organization_mutex: Arc::new(Mutex::new(())),
            files: CatalogFiles::new(),
            astrometry_solve_mutex: Arc::new(TokioMutex::new(())),
            astrometry_evidence: Arc::new(
                psf_guard_quality::astrometry::AstrometryEvidenceCache::new(),
            ),
            spatial_metrics: Arc::new(RwLock::new(Default::default())),
            jobs: CatalogJobRecords::default(),
        }
        .clearing_caches_on_reopen())
    }

    /// Clear what the old file held each time the catalog's connection
    /// opens the file again: the exposure groups and the remote arrivals'
    /// checks.
    fn clearing_caches_on_reopen(self) -> Self {
        let exposure_groups = Arc::clone(&self.exposure_groups_cache);
        let remote_verifications = self.files.remote_verification_reset();
        self.catalog.connection.on_reopen(move || {
            lock_recover(&exposure_groups).clear();
            remote_verifications();
        });
        self
    }

    pub fn get_image_path(&self, relative_path: &str) -> PathBuf {
        // First image dir for compatibility; real file lookup goes through the
        // directory tree cache for multi-directory support.
        self.image_dir_paths[0].join(relative_path)
    }

    /// Get the directory tree for file lookups. Never lets the request path
    /// pay for a full filesystem scan when *any* tree exists: a fresh tree is
    /// served as-is, a stale one is served immediately while the database's
    /// refresh runner revalidates it (on a slow network mount a scan can take a minute —
    /// blocking requests on it starves the UI). Only a cold cache (no tree at
    /// all) blocks, and then all concurrent callers share a single scan.
    pub fn get_directory_tree(&self) -> Result<Arc<DirectoryTree>> {
        {
            let cache = self.files.directory_tree_cache.read().unwrap();
            if let Some(ref tree) = *cache {
                let stale = tree.is_older_than(Duration::from_secs(300));
                let tree = Arc::clone(tree);
                if stale {
                    self.spawn_directory_tree_rebuild();
                }
                return Ok(tree);
            }
        }

        // Cold cache: one caller scans; the rest wait here and reuse the result.
        let _guard = lock_recover(&self.files.tree_build_lock);
        {
            let cache = self.files.directory_tree_cache.read().unwrap();
            if let Some(ref tree) = *cache {
                return Ok(Arc::clone(tree));
            }
        }
        self.rebuild_directory_tree_internal()
    }

    /// Ask for a background rebuild of the directory tree, on the
    /// database's refresh runner. A request while one is queued or running
    /// adds nothing.
    fn spawn_directory_tree_rebuild(&self) {
        if let Some(state) = self.server.server() {
            crate::server::catalog_refresh::request(
                &state,
                self,
                crate::server::catalog_refresh::Refresh::Tree,
            );
            return;
        }
        // A context no server works for, such as in a unit test: a thread
        // of its own.
        let ctx = self.clone();
        std::thread::spawn(move || ctx.revalidate_directory_tree());
    }

    /// Rebuild a stale directory tree, unless another scan is under way or
    /// refreshed it meanwhile.
    pub(crate) fn revalidate_directory_tree(&self) {
        let Some(inflight) = self.files.try_mark_directory_tree_rebuild() else {
            return;
        };
        let _build_guard = lock_recover(self.files.tree_build_lock.as_ref());
        // Drop the in-flight marker before releasing the build lock. A
        // waiter that acquires the lock next can then own the marker for its
        // actual scan instead of observing the prior scanner's flag.
        let _inflight = inflight;
        {
            let cache = self.files.directory_tree_cache.read().unwrap();
            if let Some(ref tree) = *cache
                && !tree.is_older_than(Duration::from_secs(300))
            {
                tracing::debug!(
                    "Background directory tree rebuild skipped for db={}; another scan refreshed it",
                    self.id
                );
                return;
            }
        }

        if let Err(e) = self.rebuild_directory_tree_internal() {
            tracing::warn!(
                "Background directory tree rebuild failed for db={}: {}",
                self.id,
                e
            );
        }
    }

    fn rebuild_directory_tree_internal(&self) -> Result<Arc<DirectoryTree>> {
        tracing::debug!(
            "Building directory tree cache for db={} ({} directories, sync)",
            self.id,
            self.image_dirs.len()
        );
        let roots: Vec<&std::path::Path> =
            self.image_dir_paths.iter().map(|p| p.as_path()).collect();
        let tree = DirectoryTree::build_multiple(&roots)?;
        let tree = publish_directory_tree_cache(
            self.files.directory_tree_cache.as_ref(),
            self.files.directory_tree_additions.as_ref(),
            tree,
        );
        let stats = tree.stats();

        tracing::debug!(
            "Directory tree built for db={}: {} files, {} directories across {} roots (age: {})",
            self.id,
            stats.total_files,
            stats.total_directories,
            stats.roots.len(),
            stats.format_age()
        );

        if let Some(state) = self.server.server() {
            crate::server::catalog_upkeep::tree_published(
                &state,
                &self.key(),
                Arc::clone(&tree),
                self.settings.pair_calibrated_copies.clone(),
                Arc::clone(&self.jobs.image_import_mutex),
            );
            psf_guard_calibration::health::tree_published(&state, &self.key());
        }
        Ok(tree)
    }

    pub fn refresh_directory_tree_if_needed(&self) -> Result<Arc<DirectoryTree>> {
        {
            let cache = self.files.directory_tree_cache.read().unwrap();
            if let Some(ref tree) = *cache {
                if !tree.is_older_than(Duration::from_secs(300)) {
                    tracing::debug!(
                        "Directory tree cache is fresh for db={}, skipping rebuild",
                        self.id
                    );
                    return Ok(Arc::clone(tree));
                } else {
                    tracing::debug!(
                        "Directory tree cache is stale (>5min) for db={}, rebuilding",
                        self.id
                    );
                }
            } else {
                tracing::debug!("Directory tree cache is empty for db={}, building", self.id);
            }
        }
        let _guard = lock_recover(self.files.tree_build_lock.as_ref());
        {
            let cache = self.files.directory_tree_cache.read().unwrap();
            if let Some(ref tree) = *cache
                && !tree.is_older_than(Duration::from_secs(300))
            {
                return Ok(Arc::clone(tree));
            }
        }
        self.rebuild_directory_tree_internal()
    }

    pub fn ensure_cache_available(&self) -> RefreshStatus {
        let status = {
            let cache = self.files.file_check_cache.read().unwrap();
            cache.get_refresh_status()
        };

        match status {
            RefreshStatus::NeedsRefresh => self.spawn_background_refresh(),
            _ => status,
        }
    }

    async fn refresh_cache_unified_internal(
        &self,
    ) -> Result<(usize, usize, usize, u128), anyhow::Error> {
        let start_time = std::time::Instant::now();
        let organization_revision = self
            .files
            .file_check_cache
            .read()
            .unwrap()
            .organization_revision;
        tracing::info!("Starting unified cache refresh for db={}", self.id);

        {
            let mut cache = self.files.file_check_cache.write().unwrap();
            cache
                .refresh_progress
                .set_stage(RefreshStage::InitializingDirectoryTree);
            cache
                .refresh_progress
                .set_directories_info(self.image_dir_paths.len());
        }

        if let Err(e) = self.refresh_directory_tree_with_progress().await {
            tracing::warn!("Directory tree cache refresh failed during refresh: {}", e);
        } else {
            tracing::debug!("Directory tree cache ready for unified cache refresh");
        }

        {
            let mut cache = self.files.file_check_cache.write().unwrap();
            cache
                .refresh_progress
                .set_stage(RefreshStage::LoadingProjects);
        }

        // All refresh queries run on a dedicated connection so their (possibly
        // slow — e.g. a network-mounted sqlite where every transaction pays
        // lock round-trips) transactions never hold the shared request
        // connection's mutex. API handlers keep answering while this walks the
        // database; two readers coexist at the SQLite level.
        let refresh_conn = open_scheduler_connection(&self.database_path)
            .map_err(|e| anyhow::anyhow!("Opening refresh connection: {}", e))?;

        let projects = {
            let db = psf_stacking::db::Database::new(&refresh_conn);
            db.get_projects_with_images()
                .map_err(|e| anyhow::anyhow!("Failed to get projects: {}", e))?
        };

        {
            let mut cache = self.files.file_check_cache.write().unwrap();
            cache.refresh_progress.set_projects_info(projects.len());
        }

        tracing::debug!(
            "Checking {} projects and their targets for file existence",
            projects.len()
        );

        let directory_tree = self.get_directory_tree().map_err(|e| {
            tracing::error!("Failed to get directory tree cache: {}", e);
            anyhow::anyhow!("Directory cache error: {}", e)
        })?;

        let mut project_cache_updates = std::collections::HashMap::new();
        let mut project_latest_image_updates = std::collections::HashMap::new();
        let mut target_cache_updates = std::collections::HashMap::new();
        let mut projects_with_files = 0;
        let mut targets_with_files = 0;
        let mut total_targets = 0;

        for project in &projects {
            {
                let mut cache = self.files.file_check_cache.write().unwrap();
                cache.refresh_progress.process_project(&project.name);
            }

            tracing::debug!("Processing project '{}' (ID: {})", project.name, project.id);

            // One query per project; per-target tallies are grouped in memory
            // so the refresh never rescans the whole image table per target.
            let images = {
                let db = psf_stacking::db::Database::new(&refresh_conn);
                db.get_images_by_project_id(project.id).map_err(|e| {
                    anyhow::anyhow!("Failed to get images for project {}: {}", project.id, e)
                })?
            };
            if let Some(latest) = images
                .iter()
                .filter_map(|(image, _, _)| image.acquired_date)
                .max()
            {
                project_latest_image_updates.insert(project.id, latest);
            }

            // target_id -> (files found, files missing)
            let mut per_target: std::collections::HashMap<i32, (usize, usize)> =
                std::collections::HashMap::new();
            for (image, _project_name, _target_name) in &images {
                let entry = per_target.entry(image.target_id).or_insert((0, 0));
                let Ok(metadata) = serde_json::from_str::<serde_json::Value>(&image.metadata)
                else {
                    continue;
                };
                let Some(filename_path) = metadata["FileName"].as_str() else {
                    continue;
                };
                let filename = filename_path
                    .split(&['\\', '/'][..])
                    .next_back()
                    .unwrap_or(filename_path);
                if directory_tree.find_file_first(filename).is_some() {
                    entry.0 += 1;
                } else {
                    entry.1 += 1;
                }
            }

            let project_files_found: usize = per_target.values().map(|(f, _)| f).sum();
            let project_files_missing: usize = per_target.values().map(|(_, m)| m).sum();
            let project_has_files = project_files_found > 0;
            if project_has_files {
                projects_with_files += 1;
            }
            project_cache_updates.insert(project.id, project_has_files);

            {
                let mut cache = self.files.file_check_cache.write().unwrap();
                cache.refresh_progress.set_targets_info(per_target.len());
            }

            total_targets += per_target.len();
            for (target_id, (found, missing)) in per_target {
                let target_has_files = found > 0;
                if target_has_files {
                    targets_with_files += 1;
                }
                target_cache_updates.insert(target_id, target_has_files);

                {
                    let mut cache = self.files.file_check_cache.write().unwrap();
                    cache
                        .refresh_progress
                        .complete_target(target_has_files, found, missing);
                }
            }

            {
                let mut cache = self.files.file_check_cache.write().unwrap();
                cache.refresh_progress.complete_project(
                    project_has_files,
                    project_files_found,
                    project_files_missing,
                );
            }
        }

        {
            let mut cache = self.files.file_check_cache.write().unwrap();
            cache
                .refresh_progress
                .set_stage(RefreshStage::UpdatingCache);
        }

        publish_file_check_cache(
            self.files.file_check_cache.as_ref(),
            self.files.file_check_additions.as_ref(),
            project_cache_updates,
            project_latest_image_updates,
            target_cache_updates,
            organization_revision,
        );

        let duration = start_time.elapsed();
        let total_checked = projects.len() + total_targets;
        let total_found = projects_with_files + targets_with_files;
        let total_missing = total_checked - total_found;

        tracing::info!(
            "Unified cache refresh for db={} completed in {:?} - {}/{} projects have files, {}/{} targets have files",
            self.id,
            duration,
            projects_with_files,
            projects.len(),
            targets_with_files,
            total_targets
        );

        Ok((
            total_checked,
            total_found,
            total_missing,
            duration.as_millis(),
        ))
    }

    fn spawn_background_refresh(&self) -> RefreshStatus {
        let should_start_refresh = {
            let mut cache = self.files.file_check_cache.write().unwrap();
            if cache.refresh_in_progress {
                return if cache.has_initial_data {
                    RefreshStatus::InProgressServeStale
                } else {
                    RefreshStatus::InProgressWait
                };
            }
            cache.mark_refresh_started();
            true
        };

        if should_start_refresh {
            match self.server.server() {
                Some(state) => {
                    crate::server::catalog_refresh::request(
                        &state,
                        self,
                        crate::server::catalog_refresh::Refresh::Files,
                    );
                }
                None => {
                    // A context no server works for, such as in a unit
                    // test: a task of its own.
                    let ctx = self.clone();
                    tokio::spawn(async move { ctx.run_cache_refresh().await });
                }
            }
        }

        let cache = self.files.file_check_cache.read().unwrap();
        if cache.has_initial_data {
            RefreshStatus::InProgressServeStale
        } else {
            RefreshStatus::InProgressWait
        }
    }

    /// Refresh the file caches, then mark the refresh finished. The caller
    /// marked it started.
    pub(crate) async fn run_cache_refresh(&self) {
        tracing::info!("Starting singleton cache refresh for db={}", self.id);

        let refresh_result = self.refresh_cache_unified_internal().await;

        {
            let mut cache = self.files.file_check_cache.write().unwrap();
            cache.mark_refresh_completed();
        }

        match refresh_result {
            Ok((checked, found, missing, duration_ms)) => {
                tracing::info!(
                    "Singleton cache refresh for db={} completed: {} checked, {} found, {} missing in {}ms",
                    self.id, checked, found, missing, duration_ms
                );
            }
            Err(e) => {
                tracing::error!("Cache refresh for db={} failed: {:?}", self.id, e);
            }
        }
    }

    pub fn force_directory_tree_refresh(&self) -> RefreshStatus {
        {
            let mut dir_cache = self.files.directory_tree_cache.write().unwrap();
            *dir_cache = None;
            tracing::info!(
                "Directory tree cache cleared for db={}, forcing refresh",
                self.id
            );
        }

        {
            let mut file_cache = self.files.file_check_cache.write().unwrap();
            file_cache.clear();
            tracing::info!(
                "File cache cleared for db={}, forcing complete refresh",
                self.id
            );
        }

        self.request_cache_refresh()
    }

    /// [`Self::ensure_cache_available`] for a person who asked for a
    /// refresh: the refresh it starts, or one already under way that the
    /// person now waits on, is listed as their work, not as automatic.
    pub fn request_cache_refresh(&self) -> RefreshStatus {
        {
            let mut cache = self.files.file_check_cache.write().unwrap();
            if cache.refresh_in_progress {
                cache.refresh_progress.requested = true;
            } else {
                cache.refresh_requested = true;
            }
        }
        let status = self.ensure_cache_available();
        if matches!(status, RefreshStatus::NotNeeded) {
            // Nothing started: a later expiry is not this person's.
            self.files
                .file_check_cache
                .write()
                .unwrap()
                .refresh_requested = false;
        }
        status
    }

    /// Rebuild membership-dependent navigation from the catalog and the tree
    /// already in memory. Organizing rows never needs another storage scan.
    pub(crate) fn refresh_organization_navigation(&self, conn: &Connection) -> Result<()> {
        let mut additions = self.files.file_check_additions.write().unwrap();
        let tree = self.files.directory_tree_cache.read().unwrap().clone();
        if tree.is_none() {
            let mut cache = self.files.file_check_cache.write().unwrap();
            cache.organization_revision = cache.organization_revision.wrapping_add(1);
            cache.has_initial_data = false;
            return Ok(());
        }
        let tx = conn.unchecked_transaction()?;
        let mut projects = HashMap::new();
        let mut dates = HashMap::<i32, i64>::new();
        let mut targets = HashMap::new();
        let mut stmt = tx.prepare(
            "SELECT ai.projectId, ai.targetId, ai.acquireddate, ai.metadata
             FROM acquiredimage ai JOIN target t ON t.Id = ai.targetId
             JOIN project p ON p.Id = ai.projectId",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let project_id: i32 = row.get(0)?;
            let target_id: i32 = row.get(1)?;
            let acquired_date: Option<i64> = row.get(2)?;
            let metadata: String = row.get(3)?;
            let found = tree.as_ref().is_some_and(|tree| {
                serde_json::from_str::<serde_json::Value>(&metadata)
                    .ok()
                    .and_then(|metadata| metadata["FileName"].as_str().map(str::to_owned))
                    .and_then(|filename| filename.rsplit(['\\', '/']).next().map(str::to_owned))
                    .is_some_and(|filename| tree.find_file_first(&filename).is_some())
            });
            *projects.entry(project_id).or_insert(false) |= found;
            *targets.entry(target_id).or_insert(false) |= found;
            if let Some(date) = acquired_date {
                dates
                    .entry(project_id)
                    .and_modify(|latest| *latest = (*latest).max(date))
                    .or_insert(date);
            }
        }
        drop(rows);
        drop(stmt);
        tx.commit()?;
        let mut cache = self.files.file_check_cache.write().unwrap();
        cache.projects_with_files = projects;
        cache.project_latest_image_dates = dates;
        cache.targets_with_files = targets;
        cache.organization_revision = cache.organization_revision.wrapping_add(1);
        cache.has_initial_data = true;
        cache.last_updated = std::time::Instant::now();
        additions.clear();
        Ok(())
    }

    async fn refresh_directory_tree_with_progress(&self) -> Result<Arc<DirectoryTree>> {
        {
            let cache = self.files.directory_tree_cache.read().unwrap();
            if let Some(ref tree) = *cache
                && !tree.is_older_than(Duration::from_secs(300))
            {
                tracing::debug!("Directory tree cache is fresh, skipping rebuild");
                return Ok(Arc::clone(tree));
            }
        }

        tracing::info!(
            "Building directory tree cache for db={} ({} directories) with progress tracking",
            self.id,
            self.image_dir_paths.len()
        );

        let (progress_tx, mut progress_rx) =
            tokio::sync::mpsc::unbounded_channel::<(usize, usize, String)>();
        let file_check_cache = Arc::clone(&self.files.file_check_cache);

        let progress_task = tokio::spawn(async move {
            while let Some((dirs_processed, files_processed, current_directory)) =
                progress_rx.recv().await
            {
                let mut cache = file_check_cache.write().unwrap();
                cache.refresh_progress.process_directory(&current_directory);
                cache.refresh_progress.directories_processed = dirs_processed;
                cache.refresh_progress.update_files_scanned(files_processed);
            }
        });

        let image_dir_paths = self.image_dir_paths.clone();
        let directory_tree_cache = Arc::clone(&self.files.directory_tree_cache);
        let directory_tree_additions = Arc::clone(&self.files.directory_tree_additions);
        let tree_build_lock = Arc::clone(&self.files.tree_build_lock);
        let tree_rebuild_inflight = self.files.tree_rebuild_inflight.clone();
        let tree_result =
            tokio::task::spawn_blocking(move || -> Result<(Arc<DirectoryTree>, bool)> {
                let _build_guard = lock_recover(tree_build_lock.as_ref());
                {
                    let cache = directory_tree_cache.read().unwrap();
                    if let Some(ref tree) = *cache
                        && !tree.is_older_than(Duration::from_secs(300))
                    {
                        return Ok((Arc::clone(tree), false));
                    }
                }
                let _inflight = tree_rebuild_inflight.claim();

                let roots: Vec<&std::path::Path> =
                    image_dir_paths.iter().map(|p| p.as_path()).collect();

                let mut progress_callback =
                    |dirs_processed: usize, files_processed: usize, current_directory: &str| {
                        let _ = progress_tx.send((
                            dirs_processed,
                            files_processed,
                            current_directory.to_string(),
                        ));
                    };

                let tree =
                    psf_stacking::directory_tree::DirectoryTree::build_multiple_with_progress(
                        &roots,
                        &mut progress_callback,
                    )?;
                let tree = publish_directory_tree_cache(
                    directory_tree_cache.as_ref(),
                    directory_tree_additions.as_ref(),
                    tree,
                );

                Ok((tree, true))
            })
            .await??;

        let (tree_result, built_tree) = tree_result;

        if built_tree {
            let mut cache = self.files.file_check_cache.write().unwrap();
            cache.refresh_progress.complete_directory();
            drop(cache);
            if let Some(state) = self.server.server() {
                psf_guard_calibration::health::tree_published(&state, &self.key());
            }
        } else {
            tracing::debug!(
                "Directory tree cache became fresh while refresh waited for db={}",
                self.id
            );
        }

        progress_task.abort();

        let stats = tree_result.stats();
        if built_tree {
            tracing::info!(
                "Directory tree built for db={} with progress tracking: {} files, {} directories across {} roots (age: {})",
                self.id,
                stats.total_files,
                stats.total_directories,
                stats.roots.len(),
                stats.format_age()
            );
        } else {
            tracing::debug!(
                "Reusing directory tree for db={}: {} files, {} directories across {} roots (age: {})",
                self.id,
                stats.total_files,
                stats.total_directories,
                stats.roots.len(),
                stats.format_age()
            );
        }

        Ok(tree_result)
    }

    /// Point the cache, stacks and calibration masters all at one folder,
    /// for tests.
    #[doc(hidden)]
    pub fn use_storage_for_test(&mut self, directory: &Path) {
        psf_stacking::calibration::flat_groups::register_response_dir(
            Path::new(&self.database_path),
            directory.join(psf_stacking::calibration::flat_groups::CACHE_CATEGORY),
        );
        self.cache_dir_path = directory.to_path_buf();
        self.stack_root = directory.to_path_buf();
        self.calibration_root = directory.to_path_buf();
    }

    /// Construct a DatabaseContext for integration testing with a pre-opened
    /// connection. Skips filesystem validation.
    #[doc(hidden)]
    pub fn new_for_test(conn: Connection) -> Self {
        Self {
            catalog: psf_guard_core::catalog::Catalog {
                id: "test".to_string(),
                name: "Test".to_string(),
                database_path: ":memory:".to_string(),
                image_dirs: vec![],
                image_dir_paths: vec![],
                cache_dir_path: PathBuf::from("/tmp/psf-guard-test"),
                stack_root: PathBuf::from("/tmp/psf-guard-test"),
                calibration_root: PathBuf::from("/tmp/psf-guard-test"),
                studio_home: Default::default(),
                connection: psf_guard_core::catalog::CatalogConnection::new(conn, ":memory:"),
            },
            settings: CatalogSettings {
                ts_sync: None,
                remote_image_upload: None,
                remote_image_upload_dir: None,
                export_dir: None,
                process_dir: None,
                autoimport: None,
                scan_rules: Default::default(),
                analyze_new_frames: psf_stacking::concurrency::LiveSetting::new(false),
                pair_calibrated_copies: psf_stacking::concurrency::LiveSetting::new(true),
                scan_calibrated_copies: psf_stacking::concurrency::LiveSetting::new(false),
            },
            server: ServerLink::default(),
            exposure_groups_cache: Arc::new(Mutex::new(Default::default())),
            frame_shapes: Arc::new(Mutex::new(Default::default())),
            organization_mutex: Arc::new(Mutex::new(())),
            files: CatalogFiles::new(),
            astrometry_solve_mutex: Arc::new(TokioMutex::new(())),
            astrometry_evidence: Arc::new(
                psf_guard_quality::astrometry::AstrometryEvidenceCache::new(),
            ),
            spatial_metrics: Arc::new(RwLock::new(Default::default())),
            jobs: CatalogJobRecords::default(),
        }
        .clearing_caches_on_reopen()
    }
}

impl Clone for DatabaseContext {
    fn clone(&self) -> Self {
        Self {
            catalog: self.catalog.clone(),
            settings: self.settings.clone(),
            server: self.server.clone(),
            exposure_groups_cache: self.exposure_groups_cache.clone(),
            frame_shapes: self.frame_shapes.clone(),
            organization_mutex: self.organization_mutex.clone(),
            files: self.files.clone(),
            astrometry_solve_mutex: self.astrometry_solve_mutex.clone(),
            astrometry_evidence: self.astrometry_evidence.clone(),
            spatial_metrics: self.spatial_metrics.clone(),
            jobs: self.jobs.clone(),
        }
    }
}

impl std::ops::Deref for DatabaseContext {
    type Target = psf_guard_core::catalog::Catalog;

    fn deref(&self) -> &psf_guard_core::catalog::Catalog {
        &self.catalog
    }
}

impl std::ops::DerefMut for DatabaseContext {
    fn deref_mut(&mut self) -> &mut psf_guard_core::catalog::Catalog {
        &mut self.catalog
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_guard_core::scheduler_connection::{
        db_open_flags, open_scheduler_connection_with_flags,
    };
    use rusqlite::Connection;

    #[test]
    fn connection_reopen_invalidates_shared_project_exposure_cache() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalog.sqlite");
        make_db(&path, "Project");
        let mut ctx = DatabaseContext::new_for_test(Connection::open(&path).unwrap());
        ctx.database_path = path.to_string_lossy().into_owned();
        let before = {
            let db = ctx.db();
            let conn = db.lock().unwrap();
            psf_guard_core::exposure_groups::cached_project_groups(
                &ctx.exposure_groups_cache,
                &conn,
                1,
            )
            .unwrap()
        };
        let shared = ctx.clone();
        ctx.reopen();
        let after = {
            let db = shared.db();
            let conn = db.lock().unwrap();
            psf_guard_core::exposure_groups::cached_project_groups(
                &shared.exposure_groups_cache,
                &conn,
                1,
            )
            .unwrap()
        };
        assert!(!Arc::ptr_eq(&before, &after));
    }

    /// Write a tiny standalone SQLite DB holding one project row.
    fn make_db(path: &std::path::Path, project_name: &str) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch("CREATE TABLE project (Id INTEGER PRIMARY KEY, name TEXT NOT NULL);")
            .unwrap();
        conn.execute(
            "INSERT INTO project (Id, name) VALUES (1, ?1)",
            [project_name],
        )
        .unwrap();
    }

    fn make_file_refresh_db(path: &std::path::Path) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE project (
                Id INTEGER PRIMARY KEY,
                profileId TEXT,
                name TEXT NOT NULL,
                description TEXT
            );
            CREATE TABLE target (
                Id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                active INTEGER,
                ra REAL,
                dec REAL,
                projectid INTEGER
            );
            CREATE TABLE acquiredimage (
                Id INTEGER PRIMARY KEY,
                projectId INTEGER,
                targetId INTEGER,
                acquireddate INTEGER,
                filtername TEXT,
                gradingStatus INTEGER,
                metadata TEXT,
                rejectreason TEXT,
                profileId TEXT
            );
            INSERT INTO project (Id, profileId, name, description)
                VALUES (1, 'default', 'Project', NULL);
            INSERT INTO target (Id, name, active, ra, dec, projectid)
                VALUES
                    (10, 'Has File', 1, NULL, NULL, 1),
                    (20, 'No Filename', 1, NULL, NULL, 1),
                    (30, 'Bad Metadata', 1, NULL, NULL, 1);
            INSERT INTO acquiredimage
                (Id, projectId, targetId, acquireddate, filtername, gradingStatus, metadata, rejectreason, profileId)
                VALUES
                    (100, 1, 10, 1000, 'L', 0, '{\"FileName\":\"/remote/present.fit\"}', NULL, 'default'),
                    (200, 1, 20, 2000, 'L', 0, '{}', NULL, 'default'),
                    (300, 1, 30, 3000, 'L', 0, 'not json', NULL, 'default');",
        )
        .unwrap();
    }

    #[test]
    fn scheduler_connection_with_flags_uses_busy_timeout() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("scheduler.sqlite");
        drop(Connection::open(&path).unwrap());

        for flags in [
            psf_guard_core::scheduler_connection::db_read_only_flags(),
            db_open_flags(),
        ] {
            let connection = open_scheduler_connection_with_flags(&path, flags).unwrap();
            let timeout_ms: i64 = connection
                .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
                .unwrap();
            assert_eq!(timeout_ms, 60_000);
        }
    }

    #[test]
    fn scheduler_connection_upgrades_calibration_schema_on_open() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("version-one.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE psf_guard_calibration_schema (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                version INTEGER NOT NULL
             );
             INSERT INTO psf_guard_calibration_schema (singleton, version) VALUES (1, 1);
             CREATE TABLE psf_guard_calibration_frame (
                id INTEGER PRIMARY KEY,
                frame_uuid TEXT NOT NULL UNIQUE
             );",
        )
        .unwrap();
        drop(conn);

        let conn = open_scheduler_connection(path.to_str().unwrap()).unwrap();
        let version: i64 = conn
            .query_row(
                "SELECT version FROM psf_guard_calibration_schema WHERE singleton = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            version,
            psf_stacking::calibration::CALIBRATION_SCHEMA_VERSION
        );
        let has_rotation = conn
            .prepare("PRAGMA table_info('psf_guard_calibration_frame')")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
            .iter()
            .any(|column| column == "rotation");
        assert!(has_rotation, "opening the catalog must run its migration");
    }

    #[test]
    fn scheduler_connection_falls_back_to_read_only_access() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("read-only.sqlite");
        make_db(&path, "Readable");

        let original_permissions = std::fs::metadata(&path).unwrap().permissions();
        let mut read_only_permissions = original_permissions.clone();
        read_only_permissions.set_readonly(true);
        std::fs::set_permissions(&path, read_only_permissions).unwrap();

        let opened = open_scheduler_connection(path.to_str().unwrap());

        // Restore the file before any assertion can panic so TempDir can
        // remove it on Windows as well as Unix.
        std::fs::set_permissions(&path, original_permissions).unwrap();
        let conn = opened.expect("a readable catalog should still open");
        let project: String = conn
            .query_row("SELECT name FROM project WHERE Id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(project, "Readable");
        assert!(
            conn.execute("INSERT INTO project (Id, name) VALUES (2, 'No')", [])
                .is_err(),
            "the fallback connection must remain read-only"
        );
    }

    // Only used by the unix-only replace-by-rename test below; gated to match so
    // Windows (`-D warnings`) doesn't see it as dead code.
    #[cfg(unix)]
    fn read_project(ctx: &DatabaseContext) -> String {
        let conn = ctx.db();
        let guard = lock_recover(&conn);
        guard
            .query_row("SELECT name FROM project WHERE Id = 1", [], |r| r.get(0))
            .unwrap()
    }

    /// Plant a connection-local TEMP table on the currently open connection.
    /// TEMP tables live only for the life of one connection, so `probe_survives`
    /// returning false is a precise, deterministic signal that the connection
    /// was reopened.
    fn plant_probe(ctx: &DatabaseContext) {
        let conn = ctx.db();
        let guard = lock_recover(&conn);
        guard
            .execute_batch("CREATE TEMP TABLE _reopen_probe(x)")
            .unwrap();
    }

    fn probe_survives(ctx: &DatabaseContext) -> bool {
        let conn = ctx.db();
        let guard = lock_recover(&conn);
        let n: i64 = guard
            .query_row(
                "SELECT count(*) FROM sqlite_temp_master WHERE type='table' AND name='_reopen_probe'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        n == 1
    }

    fn build_ctx(dir: &std::path::Path, db_path: &std::path::Path) -> DatabaseContext {
        let img_dir = dir.join("images");
        std::fs::create_dir_all(&img_dir).unwrap();
        DatabaseContext::new(
            "test".into(),
            "Test".into(),
            db_path.to_string_lossy().into_owned(),
            DatabaseFolders::images(vec![img_dir.to_string_lossy().into_owned()]),
            dir.join("cache").to_string_lossy().into_owned(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn refresh_cache_records_targets_without_usable_filename_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("sched.sqlite");
        make_file_refresh_db(&db_path);
        let image_dir = tmp.path().join("images");
        std::fs::create_dir_all(&image_dir).unwrap();
        std::fs::write(image_dir.join("present.fit"), b"fits").unwrap();
        let ctx = build_ctx(tmp.path(), &db_path);

        let (checked, found, missing, _) = ctx.refresh_cache_unified_internal().await.unwrap();

        assert_eq!((checked, found, missing), (4, 2, 2));
        let cache = ctx.files.file_check_cache.read().unwrap();
        assert_eq!(cache.projects_with_files.get(&1), Some(&true));
        assert_eq!(cache.project_latest_image_dates.get(&1), Some(&3000));
        assert_eq!(cache.targets_with_files.len(), 3);
        assert_eq!(cache.targets_with_files.get(&10), Some(&true));
        assert_eq!(cache.targets_with_files.get(&20), Some(&false));
        assert_eq!(cache.targets_with_files.get(&30), Some(&false));
    }

    /// #1019: a folder that was moved, or a drive that is not mounted, does
    /// not keep the database, or the server, from opening. Its frames show
    /// as not found; the folders that are there are still searched.
    #[tokio::test]
    async fn a_missing_image_folder_does_not_keep_the_database_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("sched.sqlite");
        make_file_refresh_db(&db_path);
        let present = tmp.path().join("images");
        std::fs::create_dir_all(&present).unwrap();
        std::fs::write(present.join("present.fit"), b"fits").unwrap();
        let moved = tmp.path().join("moved");
        let dirs = vec![
            moved.to_string_lossy().into_owned(),
            present.to_string_lossy().into_owned(),
        ];
        // An upload folder that went with it refuses uploads, not the open.
        let mut upload = psf_guard_core::db_registry::RemoteImageUploadConfig {
            enabled: true,
            image_dir: moved.to_string_lossy().into_owned(),
            ..Default::default()
        };
        upload.set_token("a-token-long-enough-to-be-valid").unwrap();

        let state = crate::server::state::AppState::from_databases(
            vec![psf_guard_core::db_registry::DbEntry {
                ts_sync: None,
                id: "moved".into(),
                name: "Moved".into(),
                db_path: db_path.to_string_lossy().into_owned(),
                image_dirs: dirs.clone(),
                reject_archive: None,
                remote_image_upload: Some(upload),
                export_dir: None,
                process_dir: None,
                studio_dir: None,
                autoimport: None,
                scan_rules: None,
                analyze_new_frames: false,
                pair_calibrated_copies: true,
                scan_calibrated_copies: false,
                processing_overrides: None,
            }],
            tmp.path().join("cache").to_string_lossy().into_owned(),
            crate::cli::PregenerationConfig::default(),
        )
        .expect("the server starts");
        let ctx = state.get_database("moved").expect("the database is open");

        assert_eq!(ctx.image_dirs, dirs);
        assert_eq!(
            ctx.split_image_dirs(),
            (vec![dirs[1].clone()], vec![dirs[0].clone()])
        );
        assert!(ctx.settings.remote_image_upload_dir.is_none());
        let (checked, found, missing, _) = ctx.refresh_cache_unified_internal().await.unwrap();
        assert_eq!((checked, found, missing), (4, 2, 2));
    }

    #[test]
    fn cold_remote_arrival_seeds_navigation_without_suppressing_refresh() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("sched.sqlite");
        make_file_refresh_db(&db_path);
        let ctx = build_ctx(tmp.path(), &db_path);
        let changed = [psf_guard_catalog::files::RemoteArrival {
            id: 500,
            project_id: 42,
            target_id: 84,
            acquired_date: Some(12_345),
        }];

        ctx.files.register_remote_image_arrivals(&changed);

        {
            let cache = ctx.files.file_check_cache.read().unwrap();
            assert!(!cache.has_initial_data);
            assert_eq!(cache.projects_with_files.get(&42), Some(&false));
            assert_eq!(cache.targets_with_files.get(&84), Some(&false));
            assert_eq!(cache.project_latest_image_dates.get(&42), Some(&12_345));
            assert_eq!(cache.get_refresh_status(), RefreshStatus::NeedsRefresh);
        }

        publish_file_check_cache(
            ctx.files.file_check_cache.as_ref(),
            ctx.files.file_check_additions.as_ref(),
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
            0,
        );
        let cache = ctx.files.file_check_cache.read().unwrap();
        assert_eq!(cache.projects_with_files.get(&42), Some(&false));
        assert_eq!(cache.targets_with_files.get(&84), Some(&false));
        assert_eq!(cache.project_latest_image_dates.get(&42), Some(&12_345));
    }

    /// The refresh's task is spawned on this single-threaded runtime and
    /// does not run before the test yields, so each start can be read.
    #[tokio::test]
    async fn a_refresh_a_person_asked_for_is_not_automatic() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("sched.sqlite");
        make_file_refresh_db(&db_path);

        // Started because the cache had nothing yet: automatic.
        let expired = build_ctx(&tmp.path().join("expired"), &db_path);
        expired.ensure_cache_available();
        let progress = expired.files.get_cache_refresh_progress().unwrap();
        assert!(!progress.requested);

        // Refresh, as the route and the reject archive ask for it.
        let forced = build_ctx(&tmp.path().join("forced"), &db_path);
        forced.force_directory_tree_refresh();
        assert!(forced.files.get_cache_refresh_progress().unwrap().requested);
        // The ask is spent on that refresh, not kept for the next expiry.
        assert!(
            !forced
                .files
                .file_check_cache
                .read()
                .unwrap()
                .refresh_requested
        );

        // A person who asks while an automatic refresh runs waits on it:
        // it is theirs from then on.
        expired.request_cache_refresh();
        assert!(
            expired
                .files
                .get_cache_refresh_progress()
                .unwrap()
                .requested
        );
    }

    // Unix-only: the proactive reopen this exercises is itself `#[cfg(unix)]`
    // (identity fingerprint needs a stable dev/ino; `fingerprint_path` returns
    // `None` elsewhere), and the setup — renaming a fresh file over one an open
    // SQLite connection still holds — is a POSIX behavior. On Windows that
    // rename fails with ERROR_ACCESS_DENIED (the default SQLite VFS opens
    // without FILE_SHARE_DELETE), so there is nothing to test there; Windows
    // relies on the reactive reopen-on-corruption path instead.
    #[cfg(unix)]
    #[test]
    fn reopens_when_db_file_is_replaced_by_rename() {
        // Simulates an external process atomically replacing the scheduler DB
        // (a sync, restore, or `mv new.sqlite sched.sqlite`): the inode changes.
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("sched.sqlite");
        make_db(&db_path, "ALPHA");
        let ctx = build_ctx(tmp.path(), &db_path);

        plant_probe(&ctx);
        assert_eq!(read_project(&ctx), "ALPHA");
        assert!(probe_survives(&ctx), "no reopen should have happened yet");

        let replacement = tmp.path().join("replacement.sqlite");
        make_db(&replacement, "BRAVO");
        std::fs::rename(&replacement, &db_path).unwrap();

        // Without the reopen the old inode is still open and would keep
        // returning "ALPHA" forever; the fix must surface the new content and,
        // as proof it actually reopened, drop the connection-local probe.
        assert_eq!(read_project(&ctx), "BRAVO");
        assert!(
            !probe_survives(&ctx),
            "external replace must reopen the connection"
        );
    }

    #[test]
    fn our_own_writes_do_not_trigger_a_reopen() {
        // Regression guard: committing through our own connection rewrites the
        // file's bytes and mtime but keeps the inode, so it must NOT be mistaken
        // for an external replace. A content-based fingerprint (mtime/size)
        // would reopen after every grade write, wiping caches and spamming
        // "database was replaced" — the bug this fingerprint design avoids.
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("sched.sqlite");
        make_db(&db_path, "ALPHA");
        let ctx = build_ctx(tmp.path(), &db_path);

        plant_probe(&ctx);

        // A real write through our connection (as a grade update would do).
        {
            let conn = ctx.db();
            let guard = lock_recover(&conn);
            guard
                .execute("INSERT INTO project (Id, name) VALUES (2, 'WRITTEN')", [])
                .unwrap();
        }

        // The connection-local probe must still be there: no spurious reopen.
        assert!(
            probe_survives(&ctx),
            "our own write must not reopen the connection"
        );
        // And the write is visible, i.e. we're still on the same live DB.
        let count: i64 = {
            let conn = ctx.db();
            let guard = lock_recover(&conn);
            guard
                .query_row("SELECT count(*) FROM project", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(count, 2);
    }

    #[test]
    fn corruption_errors_are_classified() {
        use psf_guard_core::catalog::{error_is_corruption, is_corruption_error};
        use rusqlite::ffi::{
            Error as FfiError, SQLITE_BUSY, SQLITE_CORRUPT, SQLITE_IOERR, SQLITE_LOCKED,
            SQLITE_NOTADB, SQLITE_SCHEMA,
        };

        let corrupt = rusqlite::Error::SqliteFailure(
            FfiError::new(SQLITE_CORRUPT),
            Some("database disk image is malformed".to_string()),
        );
        assert!(is_corruption_error(&corrupt));

        let not_a_db = rusqlite::Error::SqliteFailure(
            FfiError::new(SQLITE_NOTADB),
            Some("file is not a database".to_string()),
        );
        assert!(is_corruption_error(&not_a_db));

        // Transient / benign codes must NOT be treated as a file swap, or a
        // passing hiccup would needlessly reopen the connection.
        for transient in [SQLITE_BUSY, SQLITE_LOCKED, SQLITE_IOERR, SQLITE_SCHEMA] {
            let e = rusqlite::Error::SqliteFailure(FfiError::new(transient), None);
            assert!(
                !is_corruption_error(&e),
                "transient code {transient} must not be classified as corruption"
            );
        }

        // And detection survives being wrapped in an anyhow context chain.
        let wrapped = anyhow::Error::new(corrupt).context("querying images");
        assert!(error_is_corruption(&wrapped));
        assert!(!error_is_corruption(&anyhow::anyhow!(
            "some unrelated failure"
        )));
    }
}
