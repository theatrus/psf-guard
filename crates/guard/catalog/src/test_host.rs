//! A server for this crate's tests and other crates' tests: [`TestHost`]
//! implements [`CatalogHost`] with in-memory state and catalogs from the
//! stack-preview crate's test catalog.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use psf_guard_core::compute::{Compute, InteractiveJobGuard};
use psf_guard_core::host::{InteractiveWork, ServerRuntime};
use psf_guard_core::shutdown::Shutdown;
use psf_guard_stack_preview::catalog::StackCatalog;
use psf_guard_stack_preview::host::StackCatalogs;
use psf_guard_stack_preview::test_host::TestCatalog;
use rusqlite::Connection;

use crate::host::{CatalogHost, CatalogJobs};
use psf_stacking::ids::DatabaseId;

/// A test server with catalogs by id.
pub struct TestHost {
    pub databases: RwLock<HashMap<DatabaseId, Arc<TestCatalog>>>,
    pub catalog_jobs: CatalogJobs<TestHost>,
    pub work: Compute,
    pub shutdown: Arc<Shutdown>,
    /// The catalogs asked to report their directory refreshes, in order.
    pub watched: Mutex<Vec<psf_guard_core::catalog::CatalogKey>>,
    pub astrometry: Arc<psf_guard_quality::astrometry::AstrometryContext>,
    pub registry_lock: psf_guard_core::db_registry::RegistryLock,
    /// Whether the server lets callers manage databases; off, as on a new
    /// server, until a test turns it on.
    pub database_management: std::sync::atomic::AtomicBool,
    /// Catalogs with file caches, for the work that reorganizes rows or
    /// measures frames; see [`TestHost::add_file_catalog`].
    pub file_catalogs: RwLock<HashMap<DatabaseId, Arc<TestFileCatalog>>>,
    /// The catalogs whose automatic stacks were asked to refresh, in order.
    pub stack_refreshes: Mutex<Vec<String>>,
    /// The catalogs whose alerts were asked to be checked, in order.
    pub changes: Mutex<Vec<String>>,
    pub satellites: Arc<psf_guard_quality::satellites::SatelliteContext>,
    pub image_previews: crate::image_previews::ImagePreviews,
    pub pregeneration: psf_guard_core::job_line::catalog::CatalogJobs<
        crate::preview_pregeneration::Pregeneration<TestHost>,
    >,
}

impl TestHost {
    /// A server with one in-memory catalog, `test`, on `conn`.
    pub fn new_for_test(conn: Connection) -> Self {
        let catalog = Arc::new(TestCatalog::new_for_test(conn));
        Self {
            databases: RwLock::new(HashMap::from([(catalog.id.clone(), catalog)])),
            catalog_jobs: CatalogJobs::default(),
            work: Compute::default(),
            shutdown: Arc::default(),
            watched: Mutex::default(),
            astrometry: Arc::default(),
            registry_lock: Default::default(),
            database_management: Default::default(),
            file_catalogs: RwLock::default(),
            stack_refreshes: Mutex::default(),
            changes: Mutex::default(),
            satellites: Arc::new(
                psf_guard_quality::satellites::SatelliteContext::new(
                    std::env::temp_dir().join("psf-guard-test-satellites"),
                    None,
                )
                .expect("a satellite cache in the temporary folder"),
            ),
            image_previews: crate::image_previews::ImagePreviews::new(Default::default()),
            pregeneration: Default::default(),
        }
    }

    /// List `catalog` as a catalog with file caches.
    pub fn add_file_catalog(&self, catalog: Arc<TestFileCatalog>) {
        self.file_catalogs
            .write()
            .unwrap()
            .insert(catalog.catalog.id.clone(), catalog);
    }

    /// The catalog with file caches listed as `id`.
    pub fn file_catalog(&self, id: &DatabaseId) -> Option<Arc<TestFileCatalog>> {
        self.file_catalogs.read().unwrap().get(id).cloned()
    }
}

/// A test catalog with file caches, spatial metrics, an organization lock,
/// a quality analysis record and the scan Settings. No server runs its
/// refreshes, so they run on threads of their own.
pub struct TestFileCatalog {
    pub catalog: psf_guard_core::catalog::Catalog,
    pub files: crate::files::CatalogFiles,
    pub organization: Arc<Mutex<()>>,
    pub spatial_metrics: psf_guard_quality::spatial_scan::SharedSpatialStore,
    pub quality_backfill: crate::quality_backfill::SharedQualityBackfill,
    pub analyze_new_frames: psf_stacking::concurrency::LiveSetting,
    pub scan_calibrated_copies: psf_stacking::concurrency::LiveSetting,
    /// The same catalog as the stack-preview crate reads it.
    pub stacks: TestCatalog,
}

impl TestFileCatalog {
    /// A catalog `test` on the database file at `database_path`, its cache,
    /// stacks and masters in `storage`, and no image folders.
    pub fn open(database_path: &std::path::Path, storage: &std::path::Path) -> Self {
        let conn = Connection::open(database_path).unwrap();
        let path = database_path.to_string_lossy().into_owned();
        let catalog = psf_guard_core::catalog::Catalog {
            id: "test".into(),
            name: "Test".into(),
            database_path: path.clone(),
            image_dirs: vec![],
            image_dir_paths: vec![],
            cache_dir_path: storage.to_path_buf(),
            stack_root: storage.to_path_buf(),
            calibration_root: storage.to_path_buf(),
            studio_home: Default::default(),
            store: psf_guard_core::catalog::CatalogStore::new(conn, &path),
        };
        Self {
            stacks: TestCatalog::with_catalog(catalog.clone()),
            catalog,
            files: crate::files::CatalogFiles::new(),
            organization: Arc::default(),
            spatial_metrics: Arc::default(),
            quality_backfill: Arc::default(),
            analyze_new_frames: psf_stacking::concurrency::LiveSetting::new(false),
            scan_calibrated_copies: psf_stacking::concurrency::LiveSetting::new(false),
        }
    }

    /// The same catalog listed as `id` and shown as `name`.
    pub fn named(mut self, id: &str, name: &str) -> Self {
        for catalog in [&mut self.catalog, &mut self.stacks.catalog] {
            catalog.id = id.into();
            catalog.name = name.into();
        }
        self
    }

    /// The same catalog with its frames below `folders`.
    pub fn with_images(mut self, folders: Vec<std::path::PathBuf>) -> Self {
        let names: Vec<String> = folders
            .iter()
            .map(|folder| folder.to_string_lossy().into_owned())
            .collect();
        for catalog in [&mut self.catalog, &mut self.stacks.catalog] {
            catalog.image_dirs = names.clone();
            catalog.image_dir_paths = folders.clone();
        }
        self
    }
}

impl crate::files::FileCatalog for TestFileCatalog {
    fn catalog(&self) -> &psf_guard_core::catalog::Catalog {
        &self.catalog
    }
    fn files(&self) -> &crate::files::CatalogFiles {
        &self.files
    }
    fn directory_tree(&self) -> anyhow::Result<Arc<psf_stacking::directory_tree::DirectoryTree>> {
        crate::refresh::directory_tree(self)
    }
}

impl crate::files::StackedCatalog for TestFileCatalog {
    fn stack_catalog(&self) -> &dyn StackCatalog {
        &self.stacks
    }
}

impl crate::refresh::CatalogRefresh for TestFileCatalog {
    fn queue_refresh(&self, _: crate::refresh::Refresh) -> bool {
        false
    }
    fn tree_published(
        &self,
        _: &Arc<psf_stacking::directory_tree::DirectoryTree>,
        _: crate::refresh::TreeBuild,
    ) {
    }
}

impl crate::organized::OrganizedCatalog for TestFileCatalog {
    fn organization_lock(&self) -> &Arc<Mutex<()>> {
        &self.organization
    }
    fn spatial_metrics(&self) -> &psf_guard_quality::spatial_scan::SharedSpatialStore {
        &self.spatial_metrics
    }
    fn sync_source(&self) -> Option<String> {
        None
    }
}

impl crate::quality_catalog::QualityCatalog for TestFileCatalog {
    fn quality_backfill(&self) -> &crate::quality_backfill::SharedQualityBackfill {
        &self.quality_backfill
    }
    fn analyze_new_frames(&self) -> &psf_stacking::concurrency::LiveSetting {
        &self.analyze_new_frames
    }
    fn scan_calibrated_copies(&self) -> &psf_stacking::concurrency::LiveSetting {
        &self.scan_calibrated_copies
    }
}

impl psf_guard_core::host::ComputeBudget for TestHost {
    fn worker_policy(&self) -> psf_stacking::concurrency::WorkerPolicy {
        self.work.worker_policy()
    }
    fn lease_workers(
        &self,
        priority: psf_stacking::concurrency::Priority,
        wanted: usize,
    ) -> psf_stacking::concurrency::WorkerLease {
        self.work.lease_workers(priority, wanted)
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

impl ServerRuntime for TestHost {
    fn shutdown(&self) -> &Arc<Shutdown> {
        &self.shutdown
    }
    fn runtime(&self) -> Option<tokio::runtime::Handle> {
        tokio::runtime::Handle::try_current().ok()
    }
}

impl StackCatalogs for TestHost {
    fn all_databases(&self) -> Vec<Arc<dyn StackCatalog>> {
        self.databases
            .read()
            .unwrap()
            .values()
            .map(|catalog| Arc::clone(catalog) as Arc<dyn StackCatalog>)
            .collect()
    }

    fn catalog(&self, id: &DatabaseId) -> Option<Arc<dyn StackCatalog>> {
        self.databases
            .read()
            .unwrap()
            .get(id)
            .map(|catalog| Arc::clone(catalog) as Arc<dyn StackCatalog>)
    }
}

impl psf_guard_core::host::CatalogWatch for TestHost {
    fn watch_catalog(self: &Arc<Self>, key: &psf_guard_core::catalog::CatalogKey) {
        self.watched.lock().unwrap().push(key.clone());
    }
}

impl crate::planning::PlanningLinks for TestHost {
    async fn reported_image_guids(&self) -> Result<std::collections::BTreeSet<String>, String> {
        Ok(Default::default())
    }
    async fn planned_project_guids(&self) -> Result<std::collections::BTreeSet<String>, String> {
        Ok(Default::default())
    }
    async fn linked_plan(
        &self,
        _: &DatabaseId,
        _: uuid::Uuid,
    ) -> Result<Option<psf_guard_director_meta::merge::SourcePlan>, String> {
        Ok(None)
    }
    async fn forget_project(&self, _: &DatabaseId, _: uuid::Uuid) -> Result<bool, String> {
        Ok(false)
    }
}

impl psf_guard_core::host::ServerSettings for TestHost {
    fn astrometry(&self) -> &Arc<psf_guard_quality::astrometry::AstrometryContext> {
        &self.astrometry
    }
    fn database_management_allowed(&self) -> bool {
        self.database_management
            .load(std::sync::atomic::Ordering::Relaxed)
    }
    fn require_database_management(&self) -> Result<(), psf_guard_api::error::AppError> {
        if self.database_management_allowed() {
            Ok(())
        } else {
            Err(psf_guard_api::error::AppError::Forbidden(
                "database management is disabled".into(),
            ))
        }
    }
    fn registry_path(&self) -> Option<std::path::PathBuf> {
        None
    }
    fn registry_lock(&self) -> &psf_guard_core::db_registry::RegistryLock {
        &self.registry_lock
    }
}

impl CatalogHost for TestHost {
    fn catalog_jobs(&self) -> &CatalogJobs<Self> {
        &self.catalog_jobs
    }

    fn organized_catalog(
        &self,
        id: &DatabaseId,
    ) -> Option<Arc<dyn crate::organized::OrganizedCatalog>> {
        self.file_catalog(id)
            .map(|catalog| catalog as Arc<dyn crate::organized::OrganizedCatalog>)
    }

    fn refresh_automatic_stacks(
        &self,
        id: &DatabaseId,
        _: psf_guard_stack_preview::automatic::RefreshReason,
    ) {
        self.stack_refreshes.lock().unwrap().push(id.to_string());
    }

    fn quality_catalog(
        &self,
        id: &DatabaseId,
    ) -> Option<Arc<dyn crate::quality_catalog::QualityCatalog>> {
        self.file_catalog(id)
            .map(|catalog| catalog as Arc<dyn crate::quality_catalog::QualityCatalog>)
    }

    fn quality_catalogs(&self) -> Vec<Arc<dyn crate::quality_catalog::QualityCatalog>> {
        self.file_catalogs
            .read()
            .unwrap()
            .values()
            .map(|catalog| Arc::clone(catalog) as Arc<dyn crate::quality_catalog::QualityCatalog>)
            .collect()
    }

    fn satellites(&self) -> &Arc<psf_guard_quality::satellites::SatelliteContext> {
        &self.satellites
    }

    fn note_catalog_change(self: &Arc<Self>, id: &DatabaseId) {
        self.changes.lock().unwrap().push(id.to_string());
    }
}

impl crate::image_previews::PreviewHost for TestHost {
    fn image_previews(&self) -> &crate::image_previews::ImagePreviews {
        &self.image_previews
    }
}

impl crate::preview_pregeneration::PregenerationHost for TestHost {
    fn pregeneration_jobs(
        &self,
    ) -> &psf_guard_core::job_line::catalog::CatalogJobs<
        crate::preview_pregeneration::Pregeneration<Self>,
    > {
        &self.pregeneration
    }

    /// Tests run on disks of any fullness, so previews always have room.
    fn room_for_previews(&self, _: &std::path::Path) -> bool {
        true
    }
}
