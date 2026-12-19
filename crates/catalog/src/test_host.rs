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

/// A test server with catalogs by id.
pub struct TestHost {
    pub databases: RwLock<HashMap<String, Arc<TestCatalog>>>,
    pub catalog_jobs: CatalogJobs<TestHost>,
    pub work: Compute,
    pub shutdown: Arc<Shutdown>,
    /// The catalogs asked to report their directory refreshes, in order.
    pub watched: Mutex<Vec<psf_guard_core::catalog::CatalogKey>>,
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
        }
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

    fn catalog(&self, id: &str) -> Option<Arc<dyn StackCatalog>> {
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

impl CatalogHost for TestHost {
    fn catalog_jobs(&self) -> &CatalogJobs<Self> {
        &self.catalog_jobs
    }

    /// The test catalogs keep no file caches, so none can be reorganized.
    fn organized_catalog(&self, _: &str) -> Option<Arc<dyn crate::organized::OrganizedCatalog>> {
        None
    }

    fn catalog_rows_changed(&self, _: &str) {}

    async fn reported_image_guids(&self) -> Result<std::collections::BTreeSet<String>, String> {
        Ok(Default::default())
    }
}
