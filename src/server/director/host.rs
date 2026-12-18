//! What the planner reads from the server it runs in.
//!
//! The planner's routes and helpers are generic over [`Host`], so they reach
//! the server only through these methods. The server's `AppState` is the one
//! host. The methods that return one of the server's groups of state are the
//! next to narrow, so that a planner crate can take its host the same way.
use super::Service;
use crate::server::database_context::DatabaseContext;
use crate::server::state::{groups, AppState, InteractiveJobGuard};
use std::sync::Arc;
use std::time::Duration;

/// The server the planner runs in.
pub(crate) trait Host: Send + Sync + 'static {
    /// The planner's own state; `None` when the server was started without
    /// the planner.
    fn director(&self) -> Option<&Arc<Service>>;
    /// The database served under `slug`.
    fn get_database(&self, slug: &str) -> Option<Arc<DatabaseContext>>;
    /// Every database the server serves.
    fn all_databases(&self) -> Vec<Arc<DatabaseContext>>;
    /// The databases the server serves, by slug.
    fn databases(
        &self,
    ) -> &std::sync::RwLock<std::collections::HashMap<String, Arc<DatabaseContext>>>;
    fn astrometry(&self) -> &Arc<crate::astrometry::AstrometryContext>;
    fn shutdown(&self) -> &Arc<crate::server::shutdown::Shutdown>;
    fn storage_roots(&self) -> &crate::server::storage::StorageRoots;
    fn access(&self) -> &groups::Access;
    fn transfers(&self) -> &groups::Transfers;
    fn remote(&self) -> &groups::RemoteClients;
    fn registry(&self) -> &groups::RegistryFiles;
    fn jobs(&self) -> &groups::Jobs;
    fn forecast_client(&self) -> crate::server::forecast::ForecastClient;
    fn worker_policy(&self) -> crate::concurrency::WorkerPolicy;
    fn lease_workers(
        &self,
        priority: crate::concurrency::Priority,
        wanted: usize,
    ) -> crate::concurrency::WorkerLease;
    fn begin_named_interactive_job(&self, name: impl Into<String>) -> InteractiveJobGuard;
    fn wait_for_interactive_work_unless(
        &self,
        nap: Duration,
        stop: impl Fn() -> bool,
        note: impl FnMut(Option<&str>),
    ) -> bool;
    /// The server itself, for the server's own functions the planner still
    /// calls. Each use is one to replace with a narrower method.
    fn server(&self) -> &AppState;
    /// The server itself, shared, for the server's functions that keep it.
    fn shared_server(self: &Arc<Self>) -> Arc<AppState>;
}

impl Host for AppState {
    fn director(&self) -> Option<&Arc<Service>> {
        self.director.as_ref()
    }
    fn get_database(&self, slug: &str) -> Option<Arc<DatabaseContext>> {
        AppState::get_database(self, slug)
    }
    fn all_databases(&self) -> Vec<Arc<DatabaseContext>> {
        AppState::all_databases(self)
    }
    fn databases(
        &self,
    ) -> &std::sync::RwLock<std::collections::HashMap<String, Arc<DatabaseContext>>> {
        &self.databases
    }
    fn astrometry(&self) -> &Arc<crate::astrometry::AstrometryContext> {
        &self.astrometry
    }
    fn shutdown(&self) -> &Arc<crate::server::shutdown::Shutdown> {
        &self.shutdown
    }
    fn storage_roots(&self) -> &crate::server::storage::StorageRoots {
        &self.storage_roots
    }
    fn access(&self) -> &groups::Access {
        &self.access
    }
    fn transfers(&self) -> &groups::Transfers {
        &self.transfers
    }
    fn remote(&self) -> &groups::RemoteClients {
        &self.remote
    }
    fn registry(&self) -> &groups::RegistryFiles {
        &self.registry
    }
    fn jobs(&self) -> &groups::Jobs {
        &self.jobs
    }
    fn forecast_client(&self) -> crate::server::forecast::ForecastClient {
        AppState::forecast_client(self)
    }
    fn worker_policy(&self) -> crate::concurrency::WorkerPolicy {
        AppState::worker_policy(self)
    }
    fn lease_workers(
        &self,
        priority: crate::concurrency::Priority,
        wanted: usize,
    ) -> crate::concurrency::WorkerLease {
        AppState::lease_workers(self, priority, wanted)
    }
    fn begin_named_interactive_job(&self, name: impl Into<String>) -> InteractiveJobGuard {
        AppState::begin_named_interactive_job(self, name)
    }
    fn wait_for_interactive_work_unless(
        &self,
        nap: Duration,
        stop: impl Fn() -> bool,
        note: impl FnMut(Option<&str>),
    ) -> bool {
        AppState::wait_for_interactive_work_unless(self, nap, stop, note)
    }
    fn server(&self) -> &AppState {
        self
    }
    fn shared_server(self: &Arc<Self>) -> Arc<AppState> {
        self.clone()
    }
}

/// A shared host is a host, so a helper that takes `&S` takes the
/// `&Arc<S>` a route holds.
impl<H: Host> Host for Arc<H> {
    fn director(&self) -> Option<&Arc<Service>> {
        (**self).director()
    }
    fn get_database(&self, slug: &str) -> Option<Arc<DatabaseContext>> {
        (**self).get_database(slug)
    }
    fn all_databases(&self) -> Vec<Arc<DatabaseContext>> {
        (**self).all_databases()
    }
    fn databases(
        &self,
    ) -> &std::sync::RwLock<std::collections::HashMap<String, Arc<DatabaseContext>>> {
        (**self).databases()
    }
    fn astrometry(&self) -> &Arc<crate::astrometry::AstrometryContext> {
        (**self).astrometry()
    }
    fn shutdown(&self) -> &Arc<crate::server::shutdown::Shutdown> {
        (**self).shutdown()
    }
    fn storage_roots(&self) -> &crate::server::storage::StorageRoots {
        (**self).storage_roots()
    }
    fn access(&self) -> &groups::Access {
        (**self).access()
    }
    fn transfers(&self) -> &groups::Transfers {
        (**self).transfers()
    }
    fn remote(&self) -> &groups::RemoteClients {
        (**self).remote()
    }
    fn registry(&self) -> &groups::RegistryFiles {
        (**self).registry()
    }
    fn jobs(&self) -> &groups::Jobs {
        (**self).jobs()
    }
    fn forecast_client(&self) -> crate::server::forecast::ForecastClient {
        (**self).forecast_client()
    }
    fn worker_policy(&self) -> crate::concurrency::WorkerPolicy {
        (**self).worker_policy()
    }
    fn lease_workers(
        &self,
        priority: crate::concurrency::Priority,
        wanted: usize,
    ) -> crate::concurrency::WorkerLease {
        (**self).lease_workers(priority, wanted)
    }
    fn begin_named_interactive_job(&self, name: impl Into<String>) -> InteractiveJobGuard {
        (**self).begin_named_interactive_job(name)
    }
    fn wait_for_interactive_work_unless(
        &self,
        nap: Duration,
        stop: impl Fn() -> bool,
        note: impl FnMut(Option<&str>),
    ) -> bool {
        (**self).wait_for_interactive_work_unless(nap, stop, note)
    }
    fn server(&self) -> &AppState {
        (**self).server()
    }
    fn shared_server(self: &Arc<Self>) -> Arc<AppState> {
        H::shared_server(self)
    }
}
