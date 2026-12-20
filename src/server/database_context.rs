//! Per-database state and operations.
//!
//! Each configured database has exactly one `DatabaseContext`. It holds
//! the catalog and its connection, the catalog's file caches
//! (`psf_guard_catalog::files`), its settings, and its jobs' records.
//! `AppState` holds a map of these keyed by slug. The catalog crate
//! refreshes the directory tree and file caches
//! (`psf_guard_catalog::refresh`); the server runs those refreshes for
//! each context it serves.

use anyhow::Result;
use psf_guard_catalog::files::CatalogFiles;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::Mutex as TokioMutex;

// How the server opens its catalogs; see the module.
use psf_guard_core::scheduler_connection::open_scheduler_connection;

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
    /// The newest import or import preview (see `psf_guard_catalog::import_job`).
    pub import_job: psf_guard_catalog::import_job::SharedImportJob,
    /// The newest export (see `server::export_job`).
    pub export_job: crate::server::export_job::SharedExportJob,
    /// The newest outside stacking run (see `server::wbpp_run`).
    pub wbpp_run: psf_guard_stack_preview::wbpp_run::SharedWbppRun,
    /// The database-wide quality analysis.
    pub quality_backfill: psf_guard_catalog::quality_backfill::SharedQualityBackfill,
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
    use psf_guard_catalog::files::{publish_file_check_cache, RefreshStatus};
    use psf_guard_core::scheduler_connection::{
        db_open_flags, open_scheduler_connection_with_flags,
    };
    use rusqlite::Connection;
    use std::collections::HashMap;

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
                psf_stacking::ids::ProjectId(1),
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
                psf_stacking::ids::ProjectId(1),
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

        let counts = psf_guard_catalog::refresh::refresh_file_caches(&ctx)
            .await
            .unwrap();

        assert_eq!((counts.checked, counts.found, counts.missing), (4, 2, 2));
        let cache = ctx.files.file_check_cache.read().unwrap();
        assert_eq!(
            cache
                .projects_with_files
                .get(&psf_stacking::ids::ProjectId(1)),
            Some(&true)
        );
        assert_eq!(
            cache
                .project_latest_image_dates
                .get(&psf_stacking::ids::ProjectId(1)),
            Some(&3000)
        );
        assert_eq!(cache.targets_with_files.len(), 3);
        assert_eq!(
            cache
                .targets_with_files
                .get(&psf_stacking::ids::TargetId(10)),
            Some(&true)
        );
        assert_eq!(
            cache
                .targets_with_files
                .get(&psf_stacking::ids::TargetId(20)),
            Some(&false)
        );
        assert_eq!(
            cache
                .targets_with_files
                .get(&psf_stacking::ids::TargetId(30)),
            Some(&false)
        );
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
            psf_guard_catalog::image_previews::PregenerationConfig::default(),
        )
        .expect("the server starts");
        let ctx = state.get_database("moved").expect("the database is open");

        assert_eq!(ctx.image_dirs, dirs);
        assert_eq!(
            ctx.split_image_dirs(),
            (vec![dirs[1].clone()], vec![dirs[0].clone()])
        );
        assert!(ctx.settings.remote_image_upload_dir.is_none());
        let counts = psf_guard_catalog::refresh::refresh_file_caches(&ctx)
            .await
            .unwrap();
        assert_eq!((counts.checked, counts.found, counts.missing), (4, 2, 2));
    }

    #[test]
    fn cold_remote_arrival_seeds_navigation_without_suppressing_refresh() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("sched.sqlite");
        make_file_refresh_db(&db_path);
        let ctx = build_ctx(tmp.path(), &db_path);
        let changed = [psf_guard_catalog::files::RemoteArrival {
            id: psf_stacking::ids::ImageId(500),
            project_id: psf_stacking::ids::ProjectId(42),
            target_id: psf_stacking::ids::TargetId(84),
            acquired_date: Some(12_345),
        }];

        ctx.files.register_remote_image_arrivals(&changed);

        {
            let cache = ctx.files.file_check_cache.read().unwrap();
            assert!(!cache.has_initial_data);
            assert_eq!(
                cache
                    .projects_with_files
                    .get(&psf_stacking::ids::ProjectId(42)),
                Some(&false)
            );
            assert_eq!(
                cache
                    .targets_with_files
                    .get(&psf_stacking::ids::TargetId(84)),
                Some(&false)
            );
            assert_eq!(
                cache
                    .project_latest_image_dates
                    .get(&psf_stacking::ids::ProjectId(42)),
                Some(&12_345)
            );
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
        assert_eq!(
            cache
                .projects_with_files
                .get(&psf_stacking::ids::ProjectId(42)),
            Some(&false)
        );
        assert_eq!(
            cache
                .targets_with_files
                .get(&psf_stacking::ids::TargetId(84)),
            Some(&false)
        );
        assert_eq!(
            cache
                .project_latest_image_dates
                .get(&psf_stacking::ids::ProjectId(42)),
            Some(&12_345)
        );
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
        psf_guard_catalog::refresh::ensure_cache_available(&expired);
        let progress = expired.files.get_cache_refresh_progress().unwrap();
        assert!(!progress.requested);

        // Refresh, as the route and the reject archive ask for it.
        let forced = build_ctx(&tmp.path().join("forced"), &db_path);
        psf_guard_catalog::refresh::force_directory_tree_refresh(&forced);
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
        psf_guard_catalog::refresh::request_cache_refresh(&expired);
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
