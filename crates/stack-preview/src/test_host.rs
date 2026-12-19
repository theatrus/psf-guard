//! A server and a catalog for this crate's tests: [`TestHost`] implements
//! [`StackHost`] and [`TestCatalog`] implements [`StackCatalog`] with
//! in-memory state, so the tests run stack previews without the server.
//! Their members are named like the server's, `jobs.stack_previews` and
//! `databases` among them.

use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use psf_guard_api::error::AppError;
use psf_guard_core::catalog::{Catalog, CatalogConnection, StudioHome};
use psf_guard_core::compute::{Compute, InteractiveJobGuard};
use psf_guard_core::exposure_groups::{ProjectExposureGroups, ProjectExposureGroupsCache};
use psf_guard_core::host::{
    ComputeBudget, InteractiveWork, PreviewQueue, ServerRuntime, ServerSettings,
};
use psf_guard_core::preview_generation::MasterPreview;
use psf_guard_core::shutdown::Shutdown;
use psf_guard_quality::astrometry::{AstrometryContext, AstrometryEvidenceCache};
use psf_stacking::concurrency::{Priority, WorkerLease, WorkerPolicy};
use psf_stacking::directory_tree::DirectoryTree;
use psf_stacking::models::AcquiredImage;
use rusqlite::Connection;

use crate::automatic::AutomaticStackRefresh;
use crate::catalog::StackCatalog;
use crate::host::{StackCatalogs, StackHost, StackUpkeep};
use crate::StackPreviewManager;
use psf_guard_studio_pictures::host::StudioHost;

/// The jobs a test server keeps.
#[derive(Default)]
pub struct TestJobs {
    pub stack_previews: StackPreviewManager<TestHost>,
    pub auto_stacks: AutomaticStackRefresh,
    pub workers: psf_guard_workers::workers::Workers,
    pub wbpp_queue: crate::wbpp_queue::WbppQueue<TestHost>,
    pub wbpp_storage: crate::wbpp_storage::Manager,
    pub wbpp_cleanup:
        psf_guard_core::job_line::catalog::CatalogJobs<crate::wbpp_storage::Cleanup<TestHost>>,
    pub cache_budget: crate::cache_budget::CacheBudget,
}

/// Where the test server's database registry is, when a test gives one.
#[derive(Default)]
pub struct TestRegistry {
    pub path: RwLock<Option<PathBuf>>,
    pub write: psf_guard_core::db_registry::RegistryLock,
}

impl TestRegistry {
    pub fn set_path(&self, path: Option<PathBuf>) {
        *self.path.write().unwrap() = path;
    }
}

pub struct TestHost {
    pub databases: RwLock<HashMap<String, Arc<TestCatalog>>>,
    pub jobs: TestJobs,
    pub work: Compute,
    pub shutdown: Arc<Shutdown>,
    pub astrometry: Arc<AstrometryContext>,
    pub registry: TestRegistry,
    /// Whether quality analysis is paused in every catalog.
    pub quality_paused: AtomicBool,
    /// Whether the server lets callers manage databases; on unless a test
    /// turns it off.
    database_management: AtomicBool,
    /// The master previews stack previews queued, in order, each drawn
    /// when it was queued, with how the drawing went.
    pub master_previews: Mutex<
        Vec<(
            MasterPreview,
            psf_guard_core::preview_generation::GenerationStatus,
        )>,
    >,
    studio_documents: Mutex<()>,
}

impl TestHost {
    /// A server with one in-memory catalog, `test`, on `conn`.
    pub fn new_for_test(conn: Connection) -> Self {
        let catalog = Arc::new(TestCatalog::new_for_test(conn));
        let databases = HashMap::from([(catalog.id.clone(), catalog)]);
        Self {
            databases: RwLock::new(databases),
            jobs: TestJobs::default(),
            work: Compute::default(),
            shutdown: Arc::default(),
            astrometry: Arc::default(),
            registry: TestRegistry::default(),
            quality_paused: AtomicBool::new(false),
            database_management: AtomicBool::new(true),
            master_previews: Mutex::default(),
            studio_documents: Mutex::new(()),
        }
    }

    pub fn get_database(&self, id: &str) -> Option<Arc<TestCatalog>> {
        self.databases.read().unwrap().get(id).cloned()
    }

    pub fn all_databases(&self) -> Vec<Arc<TestCatalog>> {
        self.databases.read().unwrap().values().cloned().collect()
    }

    pub fn begin_named_interactive_job(&self, name: impl Into<String>) -> InteractiveJobGuard {
        self.work.begin_named_interactive_job(name)
    }

    pub fn begin_interactive_job(&self) -> InteractiveJobGuard {
        self.work.begin_interactive_job()
    }

    /// Turn database management on or off, as the server's
    /// `--allow-database-management` does.
    pub fn set_database_management(&self, allowed: bool) {
        self.database_management.store(allowed, Ordering::Relaxed);
    }

    /// Make the last interactive job look as if it ended `ago`.
    pub fn interactive_ended_ago(&self, ago: Duration) {
        self.work.pretend_interactive_ended_ago(ago);
    }
}

impl InteractiveWork for TestHost {
    type Guard = InteractiveJobGuard;
    fn begin_named_interactive_job(&self, name: impl Into<String>) -> InteractiveJobGuard {
        self.work.begin_named_interactive_job(name)
    }
    fn interactive_job_active(&self) -> bool {
        self.work.interactive_job_active()
    }
    fn interactive_job_name(&self) -> Option<String> {
        self.work.interactive_job_name()
    }
    fn interactive_quiet_for(&self) -> Option<Duration> {
        self.work.interactive_quiet_for()
    }
    fn wait_for_interactive_work(&self, nap: Duration, note: impl FnMut(Option<&str>)) -> bool {
        self.wait_for_interactive_work_unless(nap, || false, note)
    }
    fn wait_for_interactive_work_unless(
        &self,
        nap: Duration,
        stop: impl Fn() -> bool,
        note: impl FnMut(Option<&str>),
    ) -> bool {
        self.work.wait_for_interactive_work_unless(
            nap,
            || self.shutdown.is_stopping() || stop(),
            note,
        );
        !self.shutdown.is_stopping()
    }
}

impl ComputeBudget for TestHost {
    fn worker_policy(&self) -> WorkerPolicy {
        self.work.worker_policy()
    }
    fn lease_workers(&self, priority: Priority, wanted: usize) -> WorkerLease {
        self.work.lease_workers(priority, wanted)
    }
}

impl ServerSettings for TestHost {
    fn astrometry(&self) -> &Arc<AstrometryContext> {
        &self.astrometry
    }
    fn database_management_allowed(&self) -> bool {
        self.database_management.load(Ordering::Relaxed)
    }
    fn require_database_management(&self) -> Result<(), psf_guard_api::error::AppError> {
        if self.database_management_allowed() {
            Ok(())
        } else {
            Err(AppError::Forbidden(
                "database management is disabled".into(),
            ))
        }
    }
    fn registry_path(&self) -> Option<PathBuf> {
        self.registry.path.read().unwrap().clone()
    }
    fn registry_lock(&self) -> &psf_guard_core::db_registry::RegistryLock {
        &self.registry.write
    }
}

impl ServerRuntime for TestHost {
    fn shutdown(&self) -> &Arc<Shutdown> {
        &self.shutdown
    }
    fn runtime(&self) -> Option<tokio::runtime::Handle> {
        tokio::runtime::Handle::try_current().ok()
    }
}

impl StackHost for TestHost {
    fn stack_previews(&self) -> &StackPreviewManager<TestHost> {
        &self.jobs.stack_previews
    }

    fn auto_stacks(&self) -> &AutomaticStackRefresh {
        &self.jobs.auto_stacks
    }

    fn workers(&self) -> &psf_guard_workers::workers::Workers {
        &self.jobs.workers
    }

    fn wbpp_queue(&self) -> &crate::wbpp_queue::WbppQueue<TestHost> {
        &self.jobs.wbpp_queue
    }

    fn wbpp_storage(&self) -> &crate::wbpp_storage::Manager {
        &self.jobs.wbpp_storage
    }

    fn wbpp_cleanup_jobs(
        &self,
    ) -> &psf_guard_core::job_line::catalog::CatalogJobs<crate::wbpp_storage::Cleanup<TestHost>>
    {
        &self.jobs.wbpp_cleanup
    }

    fn cache_budget(&self) -> &crate::cache_budget::CacheBudget {
        &self.jobs.cache_budget
    }

    fn volume_limit(&self, _path: &Path) -> Option<u8> {
        None
    }
}

impl PreviewQueue for TestHost {
    fn preview_encoding(&self) -> psf_guard_core::preview_format::PreviewEncoding {
        Default::default()
    }

    fn preview_status(
        &self,
        cache_path: &Path,
        source_path: &Path,
    ) -> Option<psf_guard_core::preview_generation::GenerationStatus> {
        self.master_previews
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(preview, _)| {
                preview.cache_path == cache_path && preview.fits_path == source_path
            })
            .map(|(_, status)| status.clone())
    }

    fn queue_master_preview(self: &Arc<Self>, preview: MasterPreview) {
        use psf_guard_core::preview_generation::GenerationStatus;
        let drawn = preview.cache_path.with_extension("drawing.png");
        let status = crate::calibration_masters::draw_master_preview(
            &preview.fits_path,
            &drawn,
            preview.midtone,
            preview.shadow,
            preview.max_dimensions,
        )
        .and_then(|()| Ok(std::fs::rename(&drawn, &preview.cache_path)?))
        .map_or_else(
            // As the server's queue does, the status keeps no path.
            |_| GenerationStatus::error("preview generation failed".to_string()),
            |()| GenerationStatus::ready(),
        );
        self.master_previews.lock().unwrap().push((preview, status));
    }
}

impl StudioHost for TestHost {
    fn lock_studio_documents(&self) -> std::sync::MutexGuard<'_, ()> {
        self.studio_documents
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn refuse_studio_write_during_move(&self, _database: &str) -> Result<(), AppError> {
        Ok(())
    }

    fn studio_folder(&self, database: &str, home: &StudioHome) -> Result<PathBuf, AppError> {
        if let Some(folder) = home.chosen()
            && !folder.is_dir()
        {
            return Err(AppError::Busy(format!(
                "The PSF Studio folder {} was not found.",
                folder.display()
            )));
        }
        let registry = self
            .registry_path()
            .ok_or_else(|| AppError::BadRequest("no database registry".into()))?;
        psf_guard_studio_pictures::studio_home::folder_in_use(
            &registry,
            database,
            home.chosen().as_deref(),
        )
        .map_err(|error| AppError::BadRequest(error.to_string()))
    }

    fn studio_home(&self, database: &str) -> Option<StudioHome> {
        self.get_database(database)
            .map(|ctx| ctx.studio_home.clone())
    }

    fn forget_studio_renders(&self, database: &str, document_id: &str) {
        if let Some(ctx) = self.get_database(database) {
            crate::studio_render::sweep::forget(&ctx.cache_dir_path, document_id);
        }
    }
}

impl StackCatalogs for TestHost {
    fn all_databases(&self) -> Vec<Arc<dyn StackCatalog>> {
        TestHost::all_databases(self)
            .into_iter()
            .map(|catalog| catalog as Arc<dyn StackCatalog>)
            .collect()
    }

    fn catalog(&self, id: &str) -> Option<Arc<dyn StackCatalog>> {
        self.get_database(id)
            .map(|catalog| catalog as Arc<dyn StackCatalog>)
    }
}

impl StackUpkeep for TestHost {
    fn quality_paused(&self, _ctx: &dyn StackCatalog) -> bool {
        self.quality_paused.load(Ordering::Relaxed)
    }

    fn noise_model_install(&self) -> psf_guard_workers::seiza_install::SeizaInstall {
        psf_guard_workers::seiza_install::SeizaInstall {
            installed: Default::default(),
            onnxruntime: None,
            runtime_download: None,
            runtime_in_app: false,
            both_engines: false,
            download: Default::default(),
        }
    }
}

/// A catalog for tests: its frames are found below its image folders by
/// the capture-date layout, by file name, or anywhere below them.
pub struct TestCatalog {
    pub catalog: Catalog,
    pub astrometry_evidence: Arc<AstrometryEvidenceCache>,
    pub astrometry_solve_mutex: Arc<tokio::sync::Mutex<()>>,
    pub exposure_groups_cache: Arc<Mutex<ProjectExposureGroupsCache>>,
    pub spatial_metrics: psf_guard_quality::spatial_scan::SharedSpatialStore,
    pub quality_analysis_running: AtomicBool,
    pub wbpp_run: crate::wbpp_run::SharedWbppRun,
    pub export_dir: Option<PathBuf>,
    pub process_dir: Option<PathBuf>,
}

impl TestCatalog {
    /// A test catalog on `catalog`, which shares its connection with any
    /// clone of it.
    pub fn with_catalog(catalog: Catalog) -> Self {
        Self {
            catalog,
            astrometry_evidence: Arc::new(AstrometryEvidenceCache::new()),
            astrometry_solve_mutex: Arc::default(),
            exposure_groups_cache: Arc::default(),
            spatial_metrics: Arc::default(),
            quality_analysis_running: AtomicBool::new(false),
            wbpp_run: Arc::default(),
            export_dir: None,
            process_dir: None,
        }
    }

    /// The catalog `test` on `conn`, with no image folders.
    pub fn new_for_test(conn: Connection) -> Self {
        let root = PathBuf::from("/tmp/psf-guard-test");
        Self::with_catalog(Catalog {
            id: "test".to_string(),
            name: "Test".to_string(),
            database_path: ":memory:".to_string(),
            image_dirs: vec![],
            image_dir_paths: vec![],
            cache_dir_path: root.clone(),
            stack_root: root.clone(),
            calibration_root: root,
            studio_home: Default::default(),
            connection: CatalogConnection::new(conn, ":memory:"),
        })
    }

    /// The catalog `id` on the database file at `database_path`, finding
    /// frames below `image_dirs` and keeping its cache, stacks and masters
    /// in a folder named `id` below `storage`.
    pub fn new(
        id: String,
        name: String,
        database_path: String,
        image_dirs: Vec<String>,
        storage: impl Into<PathBuf>,
    ) -> anyhow::Result<Self> {
        let root = storage.into().join(&id);
        std::fs::create_dir_all(&root)?;
        let conn = Connection::open(&database_path)?;
        psf_stacking::calibration::flat_groups::register_response_dir(
            Path::new(&database_path),
            root.join(psf_stacking::calibration::flat_groups::CACHE_CATEGORY),
        );
        Ok(Self::with_catalog(Catalog {
            id,
            name,
            image_dir_paths: image_dirs.iter().map(PathBuf::from).collect(),
            image_dirs,
            cache_dir_path: root.clone(),
            stack_root: root.clone(),
            calibration_root: root,
            studio_home: Default::default(),
            connection: CatalogConnection::new(conn, &database_path),
            database_path,
        }))
    }

    /// Point the cache, stacks and calibration masters all at one folder.
    pub fn use_storage_for_test(&mut self, directory: &Path) {
        psf_stacking::calibration::flat_groups::register_response_dir(
            Path::new(&self.database_path),
            directory.join(psf_stacking::calibration::flat_groups::CACHE_CATEGORY),
        );
        self.cache_dir_path = directory.to_path_buf();
        self.stack_root = directory.to_path_buf();
        self.calibration_root = directory.to_path_buf();
    }

    pub fn stack_catalog(self: &Arc<Self>) -> Arc<dyn StackCatalog> {
        Arc::clone(self) as Arc<dyn StackCatalog>
    }

    fn frame_candidates(&self, image: &AcquiredImage, target: &str, file: &str) -> Vec<PathBuf> {
        let mut candidates = Vec::new();
        if let Some(date) = image
            .acquired_date
            .and_then(|timestamp| chrono::DateTime::from_timestamp(timestamp, 0))
        {
            let date = date.format("%Y-%m-%d").to_string();
            for root in &self.image_dirs {
                candidates.extend(
                    psf_guard_frames::commands::filter_rejected::get_possible_paths(
                        root, &date, target, file,
                    ),
                );
            }
        }
        candidates.extend(self.image_dir_paths.iter().map(|root| root.join(file)));
        candidates
    }
}

impl Deref for TestCatalog {
    type Target = Catalog;
    fn deref(&self) -> &Catalog {
        &self.catalog
    }
}

impl DerefMut for TestCatalog {
    fn deref_mut(&mut self) -> &mut Catalog {
        &mut self.catalog
    }
}

impl StackCatalog for TestCatalog {
    fn catalog(&self) -> &Catalog {
        &self.catalog
    }
    fn astrometry_evidence(&self) -> &Arc<AstrometryEvidenceCache> {
        &self.astrometry_evidence
    }
    fn astrometry_solve_mutex(&self) -> &Arc<tokio::sync::Mutex<()>> {
        &self.astrometry_solve_mutex
    }
    fn quality_analysis_running(&self) -> bool {
        self.quality_analysis_running.load(Ordering::Relaxed)
    }
    fn find_frame_file(
        &self,
        image: &AcquiredImage,
        target_name: &str,
        filename: &str,
    ) -> Result<PathBuf, AppError> {
        if let Some(found) = self
            .frame_candidates(image, target_name, filename)
            .into_iter()
            .find(|path| path.is_file())
        {
            return Ok(found);
        }
        self.directory_tree()
            .ok()
            .and_then(|tree| tree.find_file_first(filename).cloned())
            .ok_or(AppError::NotFound)
    }
    fn directory_tree(&self) -> anyhow::Result<Arc<DirectoryTree>> {
        let roots = self
            .image_dir_paths
            .iter()
            .map(PathBuf::as_path)
            .collect::<Vec<_>>();
        Ok(Arc::new(DirectoryTree::build_multiple(&roots)?))
    }
    fn exposure_groups(
        &self,
        conn: &Connection,
        project_id: i32,
        mosaic: bool,
    ) -> Result<Arc<ProjectExposureGroups>, AppError> {
        psf_guard_core::exposure_groups::cached_groups(
            &self.exposure_groups_cache,
            conn,
            project_id,
            mosaic,
        )
    }
    fn project_exposure_groups(
        &self,
        conn: &Connection,
        project_id: i32,
    ) -> Result<Arc<ProjectExposureGroups>, AppError> {
        psf_guard_core::exposure_groups::cached_project_groups(
            &self.exposure_groups_cache,
            conn,
            project_id,
        )
    }
    fn spatial_metrics(&self) -> &psf_guard_quality::spatial_scan::SharedSpatialStore {
        &self.spatial_metrics
    }
    fn wbpp_run(&self) -> &crate::wbpp_run::SharedWbppRun {
        &self.wbpp_run
    }
    fn export_dir(&self) -> Option<&Path> {
        self.export_dir.as_deref()
    }
    fn process_dir(&self) -> Option<&Path> {
        self.process_dir.as_deref()
    }
}
