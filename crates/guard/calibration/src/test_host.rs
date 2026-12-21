//! A server for this crate's tests and other crates' tests:
//! [`TestHost`] implements [`CalibrationHost`] with in-memory state and
//! catalogs from the stack-preview crate's test catalog.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use psf_guard_core::catalog::CatalogKey;
use psf_guard_core::compute::{Compute, InteractiveJobGuard};
use psf_guard_core::host::{
    ComputeBudget, InteractiveWork, PreviewQueue, ServerRuntime, ServerSettings,
};
use psf_guard_core::preview_generation::MasterPreview;
use psf_guard_core::shutdown::Shutdown;
use psf_guard_stack_preview::catalog::StackCatalog;
use psf_guard_stack_preview::host::StackCatalogs;
use psf_guard_stack_preview::test_host::TestCatalog;
use psf_stacking::concurrency::{Priority, WorkerLease, WorkerPolicy};
use rusqlite::Connection;

use crate::host::{CalibrationHost, CalibrationJobs};
use crate::preview::CalibrationPreview;
use psf_guard_core::preview_generation::{GenerationState, GenerationStatus};
use psf_stacking::ids::DatabaseId;

/// A test server with catalogs by id.
pub struct TestHost {
    pub databases: RwLock<HashMap<DatabaseId, Arc<TestCatalog>>>,
    pub calibration: CalibrationJobs<TestHost>,
    pub work: Compute,
    pub shutdown: Arc<Shutdown>,
    /// The catalogs asked to report their directory refreshes, in order.
    pub watched: Mutex<Vec<CatalogKey>>,
    /// The calibration pictures asked for, in order. None is drawn.
    pub previews: Mutex<Vec<CalibrationPreview>>,
    /// The master previews asked for, in order. None is drawn.
    pub master_previews: Mutex<Vec<MasterPreview>>,
    pub astrometry: Arc<psf_guard_quality::astrometry::AstrometryContext>,
    pub registry_lock: psf_guard_core::db_registry::RegistryLock,
    /// Whether the server lets callers manage databases; off, as on a new
    /// server, until a test turns it on.
    database_management: AtomicBool,
}

impl TestHost {
    /// A server with one in-memory catalog, `test`, on `conn`.
    pub fn new_for_test(conn: Connection) -> Self {
        let catalog = Arc::new(TestCatalog::new_for_test(conn));
        Self {
            databases: RwLock::new(HashMap::from([(catalog.id.clone(), catalog)])),
            calibration: CalibrationJobs::default(),
            work: Compute::default(),
            shutdown: Arc::default(),
            watched: Mutex::default(),
            previews: Mutex::default(),
            master_previews: Mutex::default(),
            astrometry: Arc::default(),
            registry_lock: Default::default(),
            database_management: AtomicBool::new(false),
        }
    }

    /// Open the database at `database_path` as well, as the server opens
    /// each registered catalog, unless a catalog on that file is open
    /// already. Its cache goes in a folder beside the file. Jobs queued on
    /// a file's key find their catalog this way.
    pub fn open_also(&self, database_path: &str) -> anyhow::Result<()> {
        let key = CatalogKey::of(database_path);
        if self.catalog_with_key(&key).is_some() {
            return Ok(());
        }
        let mut databases = self.databases.write().unwrap();
        let id = DatabaseId::from(format!("file-{}", databases.len()));
        let storage = std::path::Path::new(database_path)
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .join("test-host");
        let catalog = Arc::new(TestCatalog::new(
            id.clone(),
            id.to_string(),
            database_path.to_string(),
            Vec::new(),
            storage,
        )?);
        databases.insert(id, catalog);
        Ok(())
    }

    /// A server with one catalog, `test`, on the database at
    /// `database_path`, its cache below `storage`.
    pub fn open(
        database_path: String,
        image_dirs: Vec<String>,
        storage: impl Into<std::path::PathBuf>,
    ) -> anyhow::Result<Self> {
        let catalog = Arc::new(TestCatalog::new(
            "test".into(),
            "Test".into(),
            database_path,
            image_dirs,
            storage,
        )?);
        Ok(Self {
            databases: RwLock::new(HashMap::from([(catalog.id.clone(), catalog)])),
            calibration: CalibrationJobs::default(),
            work: Compute::default(),
            shutdown: Arc::default(),
            watched: Mutex::default(),
            previews: Mutex::default(),
            master_previews: Mutex::default(),
            astrometry: Arc::default(),
            registry_lock: Default::default(),
            database_management: AtomicBool::new(false),
        })
    }
}

impl TestHost {
    /// Let callers manage databases, or stop them.
    pub fn set_database_management(&self, allowed: bool) {
        self.database_management.store(allowed, Ordering::Relaxed);
    }

    /// The workers leased at `priority` now.
    pub fn leased_workers(&self, priority: Priority) -> usize {
        self.work.leased_workers(priority)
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

impl ServerRuntime for TestHost {
    fn shutdown(&self) -> &Arc<Shutdown> {
        &self.shutdown
    }
    fn runtime(&self) -> Option<tokio::runtime::Handle> {
        tokio::runtime::Handle::try_current().ok()
    }
}

impl ServerSettings for TestHost {
    fn astrometry(&self) -> &Arc<psf_guard_quality::astrometry::AstrometryContext> {
        &self.astrometry
    }
    fn database_management_allowed(&self) -> bool {
        self.database_management.load(Ordering::Relaxed)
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

impl PreviewQueue for TestHost {
    fn preview_encoding(&self) -> psf_guard_core::preview_format::PreviewEncoding {
        psf_guard_core::preview_format::PreviewEncoding::png()
    }

    fn preview_status(
        &self,
        _cache_path: &std::path::Path,
        _source_path: &std::path::Path,
    ) -> Option<GenerationStatus> {
        None
    }

    fn queue_master_preview(self: &Arc<Self>, preview: MasterPreview) {
        self.master_previews.lock().unwrap().push(preview);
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
    fn watch_catalog(self: &Arc<Self>, key: &CatalogKey) {
        self.watched.lock().unwrap().push(key.clone());
    }
}

impl CalibrationHost for TestHost {
    fn calibration_jobs(&self) -> &CalibrationJobs<Self> {
        &self.calibration
    }

    fn calibration_preview_status(
        self: &Arc<Self>,
        preview: CalibrationPreview,
    ) -> GenerationStatus {
        self.previews.lock().unwrap().push(preview);
        GenerationStatus {
            state: GenerationState::Generating,
            error: None,
        }
    }
}
