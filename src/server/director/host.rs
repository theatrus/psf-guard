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
use psf_guard_api::error::AppError;
use std::sync::Arc;
use std::time::Duration;

/// A database as the planner reads it. The server's `DatabaseContext` is
/// the one catalog.
pub(crate) trait Catalog: Send + Sync + 'static {
    /// The slug the catalog is served under.
    fn id(&self) -> &str;
    /// The name the person gave it.
    fn name(&self) -> &str;
    /// The Target Scheduler database file.
    fn database_path(&self) -> &str;
    /// Where the catalog's per-image results and caches are kept.
    fn cache_dir_path(&self) -> &std::path::Path;
    /// How the catalog syncs with Target Scheduler, when it does.
    fn ts_sync(&self) -> Option<&crate::ts_sync::Settings>;
    /// Where remote clients upload frames, when they may.
    fn remote_image_upload(&self) -> Option<&crate::db_registry::RemoteImageUploadConfig>;
    fn remote_image_upload_dir(&self) -> Option<&std::path::Path>;
    /// Plate solves measured from the catalog's frames.
    fn astrometry_evidence(&self) -> &Arc<crate::astrometry::AstrometryEvidenceCache>;
    /// Held while files in the image folders are moved or renamed.
    fn organization_mutex(&self) -> &Arc<std::sync::Mutex<()>>;
    /// The catalog's shared connection, opened again when the file changed.
    fn db(&self) -> Arc<std::sync::Mutex<rusqlite::Connection>>;
    /// The files in the image folders, from the last scan.
    fn get_directory_tree(&self) -> anyhow::Result<Arc<crate::directory_tree::DirectoryTree>>;
    /// The file of a frame, found in the image folders.
    fn find_fits_file(
        &self,
        image: &crate::models::AcquiredImage,
        target_name: &str,
        filename: &str,
    ) -> Result<std::path::PathBuf, AppError>;
    /// The latest stacks of a project's target, with their files.
    fn contribution_outputs(
        &self,
        project: i32,
        target: i32,
    ) -> Vec<(
        crate::server::stack_preview::LatestStackPreviewGroup,
        std::path::PathBuf,
    )>;
    /// The stacks drawn on the sky, by target.
    fn sky_stacks(
        &self,
    ) -> std::collections::HashMap<i32, Vec<crate::server::sky_coverage::SkyPreview>>;
    /// Clean up after the planner removed a project: its frames' derived
    /// files and the server's caches.
    fn after_project_removal(
        &self,
        connection: &rusqlite::Connection,
        project_id: i64,
        frames: &[crate::commands::project_removal::RemovedFrame],
    );
}

impl Catalog for DatabaseContext {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn database_path(&self) -> &str {
        &self.database_path
    }
    fn cache_dir_path(&self) -> &std::path::Path {
        &self.cache_dir_path
    }
    fn ts_sync(&self) -> Option<&crate::ts_sync::Settings> {
        self.ts_sync.as_ref()
    }
    fn remote_image_upload(&self) -> Option<&crate::db_registry::RemoteImageUploadConfig> {
        self.remote_image_upload.as_ref()
    }
    fn remote_image_upload_dir(&self) -> Option<&std::path::Path> {
        self.remote_image_upload_dir.as_deref()
    }
    fn astrometry_evidence(&self) -> &Arc<crate::astrometry::AstrometryEvidenceCache> {
        &self.astrometry_evidence
    }
    fn organization_mutex(&self) -> &Arc<std::sync::Mutex<()>> {
        &self.organization_mutex
    }
    fn db(&self) -> Arc<std::sync::Mutex<rusqlite::Connection>> {
        DatabaseContext::db(self)
    }
    fn get_directory_tree(&self) -> anyhow::Result<Arc<crate::directory_tree::DirectoryTree>> {
        DatabaseContext::get_directory_tree(self)
    }
    fn find_fits_file(
        &self,
        image: &crate::models::AcquiredImage,
        target_name: &str,
        filename: &str,
    ) -> Result<std::path::PathBuf, AppError> {
        crate::server::handlers::find_fits_file(self, image, target_name, filename)
    }
    fn contribution_outputs(
        &self,
        project: i32,
        target: i32,
    ) -> Vec<(
        crate::server::stack_preview::LatestStackPreviewGroup,
        std::path::PathBuf,
    )> {
        crate::server::stack_preview::contribution_outputs(self, project, target)
    }
    fn sky_stacks(
        &self,
    ) -> std::collections::HashMap<i32, Vec<crate::server::sky_coverage::SkyPreview>> {
        crate::server::sky_coverage::stacks_for(self)
    }
    fn after_project_removal(
        &self,
        connection: &rusqlite::Connection,
        project_id: i64,
        frames: &[crate::commands::project_removal::RemovedFrame],
    ) {
        crate::server::project_removal::after_removal(self, connection, project_id, frames)
    }
}

/// A shared catalog is a catalog, so `&Arc<dyn Catalog>` passes where
/// `&dyn Catalog` is wanted.
impl<C: Catalog + ?Sized> Catalog for Arc<C> {
    fn id(&self) -> &str {
        (**self).id()
    }
    fn name(&self) -> &str {
        (**self).name()
    }
    fn database_path(&self) -> &str {
        (**self).database_path()
    }
    fn cache_dir_path(&self) -> &std::path::Path {
        (**self).cache_dir_path()
    }
    fn ts_sync(&self) -> Option<&crate::ts_sync::Settings> {
        (**self).ts_sync()
    }
    fn remote_image_upload(&self) -> Option<&crate::db_registry::RemoteImageUploadConfig> {
        (**self).remote_image_upload()
    }
    fn remote_image_upload_dir(&self) -> Option<&std::path::Path> {
        (**self).remote_image_upload_dir()
    }
    fn astrometry_evidence(&self) -> &Arc<crate::astrometry::AstrometryEvidenceCache> {
        (**self).astrometry_evidence()
    }
    fn organization_mutex(&self) -> &Arc<std::sync::Mutex<()>> {
        (**self).organization_mutex()
    }
    fn db(&self) -> Arc<std::sync::Mutex<rusqlite::Connection>> {
        (**self).db()
    }
    fn get_directory_tree(&self) -> anyhow::Result<Arc<crate::directory_tree::DirectoryTree>> {
        (**self).get_directory_tree()
    }
    fn find_fits_file(
        &self,
        image: &crate::models::AcquiredImage,
        target_name: &str,
        filename: &str,
    ) -> Result<std::path::PathBuf, AppError> {
        (**self).find_fits_file(image, target_name, filename)
    }
    fn contribution_outputs(
        &self,
        project: i32,
        target: i32,
    ) -> Vec<(
        crate::server::stack_preview::LatestStackPreviewGroup,
        std::path::PathBuf,
    )> {
        (**self).contribution_outputs(project, target)
    }
    fn sky_stacks(
        &self,
    ) -> std::collections::HashMap<i32, Vec<crate::server::sky_coverage::SkyPreview>> {
        (**self).sky_stacks()
    }
    fn after_project_removal(
        &self,
        connection: &rusqlite::Connection,
        project_id: i64,
        frames: &[crate::commands::project_removal::RemovedFrame],
    ) {
        (**self).after_project_removal(connection, project_id, frames)
    }
}

/// What a flat history exchange did: records received and acknowledged,
/// decisions made and retired.
pub(crate) type FlatExchange = (
    usize,
    usize,
    Vec<crate::server::flat_history::Decision>,
    Vec<crate::server::flat_history::Decision>,
);

/// The server the planner runs in.
pub(crate) trait Host: Send + Sync + 'static {
    /// The planner's own state; `None` when the server was started without
    /// the planner.
    fn director(&self) -> Option<&Arc<Service>>;
    /// The database served under `slug`.
    fn get_database(&self, slug: &str) -> Option<Arc<dyn Catalog>>;
    /// Every database the server serves. The list is read even after a
    /// thread panicked while changing it.
    fn all_databases(&self) -> Vec<Arc<dyn Catalog>>;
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
    /// The live Target Scheduler sync of database `slug`, when one is
    /// running.
    fn sync_live(&self, slug: &str, now_ms: u64) -> Option<crate::server::sync_sequence::SyncLive>;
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
    /// Exchange a rig's flat captures and decisions with the flat history
    /// of database `slug`: how many records it received and acknowledged,
    /// and the decisions it made and retired.
    fn flat_history_exchange(
        &self,
        slug: &str,
        snapshot: crate::server::flat_history::SnapshotRequest,
        results: Vec<crate::server::flat_history::AcknowledgeResult>,
    ) -> impl std::future::Future<Output = Result<FlatExchange, AppError>> + Send;
    /// Take a frame a rig's Sync plugin uploads into database `slug`.
    fn receive_director_image(
        self: &Arc<Self>,
        slug: &str,
        headers: axum::http::HeaderMap,
        multipart: axum::extract::Multipart,
    ) -> impl std::future::Future<
        Output = Result<
            axum::Json<
                psf_guard_api::response::ApiResponse<crate::server::api::RemoteImageUploadResponse>,
            >,
            AppError,
        >,
    > + Send;
    /// The server itself, shared, for the plugin snapshot store and file
    /// delivery, which keep it.
    fn shared_server(self: &Arc<Self>) -> Arc<AppState>;
}

impl Host for AppState {
    fn director(&self) -> Option<&Arc<Service>> {
        self.director.as_ref()
    }
    fn get_database(&self, slug: &str) -> Option<Arc<dyn Catalog>> {
        AppState::get_database(self, slug).map(|catalog| catalog as Arc<dyn Catalog>)
    }
    fn all_databases(&self) -> Vec<Arc<dyn Catalog>> {
        self.databases
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .map(|catalog| catalog.clone() as Arc<dyn Catalog>)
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
    fn sync_live(&self, slug: &str, now_ms: u64) -> Option<crate::server::sync_sequence::SyncLive> {
        let catalog = AppState::get_database(self, slug)?;
        crate::server::sync_sequence::SyncLive::for_catalog(self, &catalog, now_ms)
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
    async fn flat_history_exchange(
        &self,
        slug: &str,
        snapshot: crate::server::flat_history::SnapshotRequest,
        results: Vec<crate::server::flat_history::AcknowledgeResult>,
    ) -> Result<FlatExchange, AppError> {
        let catalog = AppState::get_database(self, slug).ok_or(AppError::NotFound)?;
        crate::server::flat_history::director_exchange(catalog, snapshot, results).await
    }
    async fn receive_director_image(
        self: &Arc<Self>,
        slug: &str,
        headers: axum::http::HeaderMap,
        multipart: axum::extract::Multipart,
    ) -> Result<
        axum::Json<
            psf_guard_api::response::ApiResponse<crate::server::api::RemoteImageUploadResponse>,
        >,
        AppError,
    > {
        let catalog = AppState::get_database(self, slug).ok_or(AppError::NotFound)?;
        crate::server::remote_upload::receive_director_image(
            self.clone(),
            catalog,
            headers,
            multipart,
        )
        .await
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
    fn get_database(&self, slug: &str) -> Option<Arc<dyn Catalog>> {
        (**self).get_database(slug)
    }
    fn all_databases(&self) -> Vec<Arc<dyn Catalog>> {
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
    fn sync_live(&self, slug: &str, now_ms: u64) -> Option<crate::server::sync_sequence::SyncLive> {
        (**self).sync_live(slug, now_ms)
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
    fn flat_history_exchange(
        &self,
        slug: &str,
        snapshot: crate::server::flat_history::SnapshotRequest,
        results: Vec<crate::server::flat_history::AcknowledgeResult>,
    ) -> impl std::future::Future<Output = Result<FlatExchange, AppError>> + Send {
        (**self).flat_history_exchange(slug, snapshot, results)
    }
    fn receive_director_image(
        self: &Arc<Self>,
        slug: &str,
        headers: axum::http::HeaderMap,
        multipart: axum::extract::Multipart,
    ) -> impl std::future::Future<
        Output = Result<
            axum::Json<
                psf_guard_api::response::ApiResponse<crate::server::api::RemoteImageUploadResponse>,
            >,
            AppError,
        >,
    > + Send {
        H::receive_director_image(self, slug, headers, multipart)
    }
    fn shared_server(self: &Arc<Self>) -> Arc<AppState> {
        H::shared_server(self)
    }
}
