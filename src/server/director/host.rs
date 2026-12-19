//! What the planner reads from the server it runs in.
//!
//! The planner's routes and helpers are generic over [`Host`], so they reach
//! the server only through these methods, and reach a database only through
//! [`Catalog`]. The server's state is the one host and its databases the
//! catalogs; the server implements both traits.
use super::Service;
use crate::concurrency::Stop;
use crate::scheduler_sync::SchedulerSyncResponse;
use crate::star_detection::plugin_snapshot::{PluginProfileRequest, PluginProfileResponse};
use psf_guard_api::error::AppError;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// A database as the planner reads it.
pub(crate) trait Catalog: Send + Sync + 'static {
    /// The slug the catalog is served under.
    fn id(&self) -> &str;
    /// The name the person gave it.
    fn name(&self) -> &str;
    /// The Target Scheduler database file.
    fn database_path(&self) -> &str;
    /// Where the catalog's per-image results and caches are kept.
    fn cache_dir_path(&self) -> &Path;
    /// How the catalog syncs with Target Scheduler, when it does.
    fn ts_sync(&self) -> Option<&crate::ts_sync::Settings>;
    /// Where remote clients upload frames, when they may.
    fn remote_image_upload(&self) -> Option<&crate::db_registry::RemoteImageUploadConfig>;
    fn remote_image_upload_dir(&self) -> Option<&Path>;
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
    ) -> Result<PathBuf, AppError>;
    /// The finished stacks of a project's target that have a file.
    fn contribution_outputs(&self, project: i32, target: i32) -> Vec<StackOutput>;
    /// The stacks drawn on the sky, by target.
    fn sky_stacks(&self) -> std::collections::HashMap<i32, Vec<crate::sky_preview::SkyPreview>>;
    /// Clean up after the planner removed a project: its frames' derived
    /// files and the server's caches.
    fn after_project_removal(
        &self,
        connection: &rusqlite::Connection,
        project_id: i64,
        frames: &[crate::commands::project_removal::RemovedFrame],
    );
}

/// A finished stack of one target, as a contribution can offer it.
pub(crate) struct StackOutput {
    pub job_id: String,
    pub artifact_revision: String,
    /// The stack's group within its job.
    pub group_index: usize,
    pub target_name: String,
    pub filter_name: String,
    /// The external stacking program made it, and PSF Guard only took it
    /// in, so which frames it integrated is not recorded.
    pub imported: bool,
    /// What the stack decided for each frame.
    pub frames: Vec<psf_stacking::stacking::StackFrameDecision>,
    /// The stack's group as the stack index records it, for a manifest.
    pub group: serde_json::Value,
    /// Where an imported stack came from, as the stack index records it.
    pub imported_from: Option<serde_json::Value>,
    /// The stacked FITS file.
    pub path: PathBuf,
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
    fn cache_dir_path(&self) -> &Path {
        (**self).cache_dir_path()
    }
    fn ts_sync(&self) -> Option<&crate::ts_sync::Settings> {
        (**self).ts_sync()
    }
    fn remote_image_upload(&self) -> Option<&crate::db_registry::RemoteImageUploadConfig> {
        (**self).remote_image_upload()
    }
    fn remote_image_upload_dir(&self) -> Option<&Path> {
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
    ) -> Result<PathBuf, AppError> {
        (**self).find_fits_file(image, target_name, filename)
    }
    fn contribution_outputs(&self, project: i32, target: i32) -> Vec<StackOutput> {
        (**self).contribution_outputs(project, target)
    }
    fn sky_stacks(&self) -> std::collections::HashMap<i32, Vec<crate::sky_preview::SkyPreview>> {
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
    Vec<crate::flat_history::Decision>,
    Vec<crate::flat_history::Decision>,
);

/// A night plan computation the job line lists. A newer request with the
/// same key stops it.
pub(crate) trait NightPlanRun: Send + Sync + 'static {
    /// Set when the run should stop.
    fn stop(&self) -> &Stop;
    /// Whether no newer request with the same key has started.
    fn is_latest(&self) -> bool;
}

/// The response to an image upload.
pub(crate) type UploadAnswer = axum::Json<
    psf_guard_api::response::ApiResponse<crate::remote_upload_response::RemoteImageUploadResponse>,
>;

/// The server the planner runs in.
pub(crate) trait Host: Send + Sync + 'static {
    /// Held while a person's job runs, so background work yields to it.
    type InteractiveGuard: Send + 'static;
    /// A night plan computation in the job line.
    type NightPlanRun: NightPlanRun;

    /// The planner's own state; `None` when the server was started without
    /// the planner.
    fn director(&self) -> Option<&Arc<Service>>;
    /// The database served under `slug`.
    fn get_database(&self, slug: &str) -> Option<Arc<dyn Catalog>>;
    /// Every database the server serves. The list is read even after a
    /// thread panicked while changing it.
    fn all_databases(&self) -> Vec<Arc<dyn Catalog>>;
    fn astrometry(&self) -> &Arc<crate::astrometry::AstrometryContext>;
    fn shutdown(&self) -> &Arc<crate::shutdown::Shutdown>;
    fn storage_roots(&self) -> &crate::config::StorageRoots;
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
    fn registry_path(&self) -> Option<PathBuf>;
    /// The servers this one is registered with.
    fn registered_peers(&self) -> Vec<crate::db_registry::PeerEntry>;
    /// Held while a transfer writes a database, so two never overlap.
    fn transfer_apply_lock(&self) -> &tokio::sync::Mutex<()>;
    /// What remote clients last sent and received, by database.
    fn remote_audit(&self) -> &crate::remote_audit::RemoteAuditLog;
    /// The Sync plugins that last reached a database, by rig.
    fn sync_contacts_for(
        &self,
        catalog_id: &str,
    ) -> std::collections::BTreeMap<String, crate::sync_plugin::SyncContact>;
    /// The live Target Scheduler sync of database `slug`, when one is
    /// running.
    fn sync_live(&self, slug: &str, now_ms: u64) -> Option<crate::sync_sequence::SyncLive>;
    /// Whether the person stopped the Target Scheduler sync of database
    /// `slug`.
    fn ts_sync_stopped(&self, slug: &str) -> bool;
    /// Mark database `slug`'s automatic stacks for a refresh, because a
    /// sync changed the catalog.
    fn refresh_stacks_after_sync(&self, slug: &str);
    /// Start a night plan computation under `key`, listed in the job line
    /// as `label`. A person's computation holds the interactive guard.
    fn start_night_plan(&self, key: String, label: String, person: bool) -> Self::NightPlanRun;
    fn forecast_client(&self) -> crate::forecast::ForecastClient;
    fn worker_policy(&self) -> crate::concurrency::WorkerPolicy;
    fn lease_workers(
        &self,
        priority: crate::concurrency::Priority,
        wanted: usize,
    ) -> crate::concurrency::WorkerLease;
    fn begin_named_interactive_job(&self, name: impl Into<String>) -> Self::InteractiveGuard;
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
        snapshot: crate::flat_history::SnapshotRequest,
        results: Vec<crate::flat_history::AcknowledgeResult>,
    ) -> impl Future<Output = Result<FlatExchange, AppError>> + Send;
    /// Take a frame a rig's Director plugin uploads into database `slug`.
    fn receive_director_image(
        self: &Arc<Self>,
        slug: &str,
        headers: axum::http::HeaderMap,
        multipart: axum::extract::Multipart,
    ) -> impl Future<Output = Result<UploadAnswer, AppError>> + Send;
    /// Send `alert` to every destination `settings` turns on, and report
    /// what happened at each.
    fn send_alert(
        &self,
        settings: &crate::alert_settings::AlertSettings,
        alert: &crate::alert_message::Alert,
    ) -> impl Future<Output = Vec<crate::alert_message::Delivery>> + Send;
    /// Store a plugin's star detection snapshot for the catalog
    /// `catalog_id`, as the Sync plugin's route does.
    fn store_plugin_snapshot(
        self: &Arc<Self>,
        catalog_id: String,
        request: PluginProfileRequest,
    ) -> impl Future<Output = Result<PluginProfileResponse, AppError>> + Send;
    /// Keep an approved planning transfer to database `slug`'s Target
    /// Scheduler file until the activation is sent: `copy` holds the
    /// projected planning rows, `fingerprint` what the file held when
    /// previewed, and `result` the preview. Returns the transfer's ID.
    fn stage_ts_planning(
        &self,
        slug: &str,
        copy: &rusqlite::Connection,
        fingerprint: String,
        result: SchedulerSyncResponse,
    ) -> anyhow::Result<String>;
    /// Forget a staged planning transfer.
    fn discard_ts_planning(&self, slug: &str, transfer: &str);
    /// Write a staged planning transfer into the Target Scheduler file
    /// `destination`, for the endpoint `peer_id`. It first compares, and
    /// writes only when the file needs a change. The error explains what
    /// to do.
    fn send_ts_planning(
        self: &Arc<Self>,
        slug: &str,
        peer_id: &str,
        transfer: &str,
        destination: PathBuf,
    ) -> impl Future<Output = Result<SchedulerSyncResponse, String>> + Send;
}

/// A shared host is a host, so a helper that takes `&S` takes the
/// `&Arc<S>` a route holds.
impl<H: Host> Host for Arc<H> {
    type InteractiveGuard = H::InteractiveGuard;
    type NightPlanRun = H::NightPlanRun;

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
    fn shutdown(&self) -> &Arc<crate::shutdown::Shutdown> {
        (**self).shutdown()
    }
    fn storage_roots(&self) -> &crate::config::StorageRoots {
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
    fn registry_path(&self) -> Option<PathBuf> {
        (**self).registry_path()
    }
    fn registered_peers(&self) -> Vec<crate::db_registry::PeerEntry> {
        (**self).registered_peers()
    }
    fn transfer_apply_lock(&self) -> &tokio::sync::Mutex<()> {
        (**self).transfer_apply_lock()
    }
    fn remote_audit(&self) -> &crate::remote_audit::RemoteAuditLog {
        (**self).remote_audit()
    }
    fn sync_contacts_for(
        &self,
        catalog_id: &str,
    ) -> std::collections::BTreeMap<String, crate::sync_plugin::SyncContact> {
        (**self).sync_contacts_for(catalog_id)
    }
    fn sync_live(&self, slug: &str, now_ms: u64) -> Option<crate::sync_sequence::SyncLive> {
        (**self).sync_live(slug, now_ms)
    }
    fn ts_sync_stopped(&self, slug: &str) -> bool {
        (**self).ts_sync_stopped(slug)
    }
    fn refresh_stacks_after_sync(&self, slug: &str) {
        (**self).refresh_stacks_after_sync(slug)
    }
    fn start_night_plan(&self, key: String, label: String, person: bool) -> Self::NightPlanRun {
        (**self).start_night_plan(key, label, person)
    }
    fn forecast_client(&self) -> crate::forecast::ForecastClient {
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
    fn begin_named_interactive_job(&self, name: impl Into<String>) -> Self::InteractiveGuard {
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
        snapshot: crate::flat_history::SnapshotRequest,
        results: Vec<crate::flat_history::AcknowledgeResult>,
    ) -> impl Future<Output = Result<FlatExchange, AppError>> + Send {
        (**self).flat_history_exchange(slug, snapshot, results)
    }
    fn receive_director_image(
        self: &Arc<Self>,
        slug: &str,
        headers: axum::http::HeaderMap,
        multipart: axum::extract::Multipart,
    ) -> impl Future<Output = Result<UploadAnswer, AppError>> + Send {
        H::receive_director_image(self, slug, headers, multipart)
    }
    fn send_alert(
        &self,
        settings: &crate::alert_settings::AlertSettings,
        alert: &crate::alert_message::Alert,
    ) -> impl Future<Output = Vec<crate::alert_message::Delivery>> + Send {
        (**self).send_alert(settings, alert)
    }
    fn store_plugin_snapshot(
        self: &Arc<Self>,
        catalog_id: String,
        request: PluginProfileRequest,
    ) -> impl Future<Output = Result<PluginProfileResponse, AppError>> + Send {
        H::store_plugin_snapshot(self, catalog_id, request)
    }
    fn stage_ts_planning(
        &self,
        slug: &str,
        copy: &rusqlite::Connection,
        fingerprint: String,
        result: SchedulerSyncResponse,
    ) -> anyhow::Result<String> {
        (**self).stage_ts_planning(slug, copy, fingerprint, result)
    }
    fn discard_ts_planning(&self, slug: &str, transfer: &str) {
        (**self).discard_ts_planning(slug, transfer)
    }
    fn send_ts_planning(
        self: &Arc<Self>,
        slug: &str,
        peer_id: &str,
        transfer: &str,
        destination: PathBuf,
    ) -> impl Future<Output = Result<SchedulerSyncResponse, String>> + Send {
        H::send_ts_planning(self, slug, peer_id, transfer, destination)
    }
}
