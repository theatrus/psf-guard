//! What the planner reads from the server it runs in.
//!
//! The planner's routes and helpers are generic over [`Host`], so they reach
//! the server only through these methods. The server's `AppState` is the one
//! host. Each method is one read or call the planner makes, except
//! `shared_server()`, which hands over the whole state to the three server
//! functions that keep it: the plugin snapshot store, image uploads and
//! file delivery.
use super::Service;
use crate::server::database_context::DatabaseContext;
use crate::server::state::{AppState, InteractiveJobGuard};
use std::sync::Arc;
use std::time::Duration;

/// The server the planner runs in.
pub(crate) trait Host: Send + Sync + 'static {
    /// The planner's own state; `None` when the server was started without
    /// the planner.
    fn director(&self) -> Option<&Arc<Service>>;
    /// The database served under `slug`.
    fn get_database(&self, slug: &str) -> Option<Arc<DatabaseContext>>;
    /// Every database the server serves. The list is read even after a
    /// thread panicked while changing it.
    fn all_databases(&self) -> Vec<Arc<DatabaseContext>>;
    fn astrometry(&self) -> &Arc<crate::astrometry::AstrometryContext>;
    fn shutdown(&self) -> &Arc<crate::server::shutdown::Shutdown>;
    fn storage_roots(&self) -> &crate::server::storage::StorageRoots;
    /// Whether this server may add, change and remove databases.
    fn database_management_allowed(&self) -> bool;
    /// Whether a caller without a session is trusted, as the desktop app is.
    fn anonymous_trusted(&self) -> bool;
    /// Whether the server has sign-in turned on.
    fn has_sign_in(&self) -> bool;
    /// The owner a setup request acts for, from its session or the trusted
    /// desktop app; `None` when the request has neither.
    fn setup_owner(&self, headers: &axum::http::HeaderMap) -> Option<String>;
    /// The registry file the server was started with, if any.
    fn registry_path(&self) -> Option<std::path::PathBuf>;
    /// The servers this one is registered with.
    fn registered_peers(&self) -> Vec<crate::db_registry::PeerEntry>;
    /// The previews of database transfers, which Apply reads back.
    fn transfer_previews(&self) -> &crate::server::sync_preview::SyncPreviewManager;
    /// Held while a transfer writes a database, so two never overlap.
    fn transfer_apply_lock(&self) -> &tokio::sync::Mutex<()>;
    /// What remote clients last sent and received, by database.
    fn remote_audit(&self) -> &crate::server::remote_audit::RemoteAuditLog;
    /// The Sync plugins that last reached a database, by rig.
    fn sync_contacts_for(
        &self,
        catalog_id: &str,
    ) -> std::collections::BTreeMap<String, crate::server::rig_plugins::SyncContact>;
    /// A database's live Target Scheduler sync, when one is running.
    fn sync_live(
        &self,
        catalog: &DatabaseContext,
        now_ms: u64,
    ) -> Option<crate::server::sync_sequence::SyncLive>;
    /// Whether the person stopped the Target Scheduler sync of database
    /// `slug`.
    fn ts_sync_stopped(&self, slug: &str) -> bool;
    /// Mark a database's automatic stacks for a refresh.
    fn refresh_auto_stacks(
        &self,
        slug: &str,
        reason: crate::server::stack_preview::automatic::RefreshReason,
    );
    /// The night plan previews in the job line, newest request first.
    fn night_plan_previews(&self) -> &crate::server::job_line::latest::LatestRequests<String>;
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
    /// The server itself, shared, for the plugin snapshot store, image
    /// uploads and file delivery, which keep it.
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
        self.databases
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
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
    fn database_management_allowed(&self) -> bool {
        self.access.database_management_allowed()
    }
    fn anonymous_trusted(&self) -> bool {
        self.access.anonymous_trusted()
    }
    fn has_sign_in(&self) -> bool {
        self.access.server_auth().is_some()
    }
    fn setup_owner(&self, headers: &axum::http::HeaderMap) -> Option<String> {
        crate::server::auth::setup_owner(self, headers)
    }
    fn registry_path(&self) -> Option<std::path::PathBuf> {
        self.registry
            .path
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
    fn registered_peers(&self) -> Vec<crate::db_registry::PeerEntry> {
        crate::server::peers::registered_peers(self)
    }
    fn transfer_previews(&self) -> &crate::server::sync_preview::SyncPreviewManager {
        &self.transfers.previews
    }
    fn transfer_apply_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.transfers.apply_lock
    }
    fn remote_audit(&self) -> &crate::server::remote_audit::RemoteAuditLog {
        &self.remote.audit
    }
    fn sync_contacts_for(
        &self,
        catalog_id: &str,
    ) -> std::collections::BTreeMap<String, crate::server::rig_plugins::SyncContact> {
        self.remote.sync_contacts.for_catalog(catalog_id)
    }
    fn sync_live(
        &self,
        catalog: &DatabaseContext,
        now_ms: u64,
    ) -> Option<crate::server::sync_sequence::SyncLive> {
        crate::server::sync_sequence::SyncLive::for_catalog(self, catalog, now_ms)
    }
    fn ts_sync_stopped(&self, slug: &str) -> bool {
        self.jobs.ts_sync.stopped(slug)
    }
    fn refresh_auto_stacks(
        &self,
        slug: &str,
        reason: crate::server::stack_preview::automatic::RefreshReason,
    ) {
        self.jobs.auto_stacks.touch_database(slug, reason)
    }
    fn night_plan_previews(&self) -> &crate::server::job_line::latest::LatestRequests<String> {
        &self.jobs.previews.night_plans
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
    fn astrometry(&self) -> &Arc<crate::astrometry::AstrometryContext> {
        (**self).astrometry()
    }
    fn shutdown(&self) -> &Arc<crate::server::shutdown::Shutdown> {
        (**self).shutdown()
    }
    fn storage_roots(&self) -> &crate::server::storage::StorageRoots {
        (**self).storage_roots()
    }
    fn database_management_allowed(&self) -> bool {
        (**self).database_management_allowed()
    }
    fn anonymous_trusted(&self) -> bool {
        (**self).anonymous_trusted()
    }
    fn has_sign_in(&self) -> bool {
        (**self).has_sign_in()
    }
    fn setup_owner(&self, headers: &axum::http::HeaderMap) -> Option<String> {
        (**self).setup_owner(headers)
    }
    fn registry_path(&self) -> Option<std::path::PathBuf> {
        (**self).registry_path()
    }
    fn registered_peers(&self) -> Vec<crate::db_registry::PeerEntry> {
        (**self).registered_peers()
    }
    fn transfer_previews(&self) -> &crate::server::sync_preview::SyncPreviewManager {
        (**self).transfer_previews()
    }
    fn transfer_apply_lock(&self) -> &tokio::sync::Mutex<()> {
        (**self).transfer_apply_lock()
    }
    fn remote_audit(&self) -> &crate::server::remote_audit::RemoteAuditLog {
        (**self).remote_audit()
    }
    fn sync_contacts_for(
        &self,
        catalog_id: &str,
    ) -> std::collections::BTreeMap<String, crate::server::rig_plugins::SyncContact> {
        (**self).sync_contacts_for(catalog_id)
    }
    fn sync_live(
        &self,
        catalog: &DatabaseContext,
        now_ms: u64,
    ) -> Option<crate::server::sync_sequence::SyncLive> {
        (**self).sync_live(catalog, now_ms)
    }
    fn ts_sync_stopped(&self, slug: &str) -> bool {
        (**self).ts_sync_stopped(slug)
    }
    fn refresh_auto_stacks(
        &self,
        slug: &str,
        reason: crate::server::stack_preview::automatic::RefreshReason,
    ) {
        (**self).refresh_auto_stacks(slug, reason)
    }
    fn night_plan_previews(&self) -> &crate::server::job_line::latest::LatestRequests<String> {
        (**self).night_plan_previews()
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
    fn shared_server(self: &Arc<Self>) -> Arc<AppState> {
        H::shared_server(self)
    }
}
