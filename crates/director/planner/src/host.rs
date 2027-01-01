//! What the planner reads from the server it runs in.
//!
//! The planner's routes and helpers are generic over [`Host`], so they reach
//! the server only through these methods, and reach a database only through
//! [`Catalog`]. The server's state is the one host and its databases the
//! catalogs; the server implements both traits.
use super::Service;
use psf_guard_api::error::AppError;
use psf_guard_quality::star_detection::plugin_snapshot::{
    PluginProfileRequest, PluginProfileResponse,
};
use psf_guard_sync::scheduler_sync::SchedulerSyncResponse;
use psf_stacking::concurrency::Stop;
use psf_stacking::ids::DatabaseId;
use psf_stacking::ids::{ImageId, ProjectId, StackTarget, TargetId};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A database as the planner reads it.
pub trait Catalog: Send + Sync + 'static {
    /// The catalog's slug, name, file, folders and connection.
    fn catalog(&self) -> &psf_guard_core::catalog::Catalog;
    /// How the catalog syncs with Target Scheduler, when it does.
    fn ts_sync(&self) -> Option<&psf_guard_core::ts_sync_settings::Settings>;
    /// Where remote clients upload frames, when they may.
    fn remote_image_upload(&self) -> Option<&psf_guard_core::db_registry::RemoteImageUploadConfig>;
    fn remote_image_upload_dir(&self) -> Option<&Path>;
    /// Plate solves measured from the catalog's frames.
    fn astrometry_evidence(&self) -> &Arc<psf_guard_quality::astrometry::AstrometryEvidenceCache>;
    /// The background noise the quality scan measured in each frame.
    fn frame_noise(&self) -> std::collections::HashMap<ImageId, FrameNoise>;
    /// Held while files in the image folders are moved or renamed.
    fn organization_mutex(&self) -> &Arc<std::sync::Mutex<()>>;
    /// The files in the image folders, from the last scan.
    fn get_directory_tree(
        &self,
    ) -> anyhow::Result<Arc<psf_stacking::directory_tree::DirectoryTree>>;
    /// The file of a frame, found in the image folders.
    fn find_fits_file(
        &self,
        image: &psf_stacking::models::AcquiredImage,
        target_name: &str,
        filename: &str,
    ) -> Result<PathBuf, AppError>;
    /// The finished stacks of a project's target that have a file.
    fn contribution_outputs(&self, project: ProjectId, target: TargetId) -> Vec<StackOutput>;
    /// The stacks drawn on the sky, by target.
    fn sky_stacks(
        &self,
    ) -> std::collections::HashMap<StackTarget, Vec<psf_guard_core::sky_preview::SkyPreview>>;
    /// Clean up after the planner removed a project: its frames' derived
    /// files and the server's caches. Called once the removal is committed.
    fn after_project_removal(
        &self,
        project_id: ProjectId,
        frames: &[psf_guard_frames::commands::project_removal::RemovedFrame],
    );
}

/// A frame's background noise, as the quality scan measured it.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameNoise {
    /// The name of the file it was measured from.
    pub filename: String,
    pub sky_noise_adu: f64,
    /// Seconds since 1970.
    pub computed_at: i64,
}

/// A finished stack of one target, as a contribution can offer it.
pub struct StackOutput {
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

/// Stacks fused from those of several rigs, as the sky views draw them.
#[derive(Clone, serde::Serialize, ts_rs::TS)]
#[ts(rename = "DirectorFusedStacks")]
pub struct FusedStacks {
    /// The fused project they belong to.
    pub fused_project: uuid::Uuid,
    /// The fused project's name, with its target's when that has another.
    pub name: String,
    /// One for each color composition and each filter, best first.
    pub stacks: Vec<psf_guard_core::sky_preview::SkyPreview>,
}

/// A shared catalog is a catalog, so `&Arc<dyn Catalog>` passes where
/// `&dyn Catalog` is wanted.
impl<C: Catalog + ?Sized> Catalog for Arc<C> {
    fn catalog(&self) -> &psf_guard_core::catalog::Catalog {
        (**self).catalog()
    }
    fn ts_sync(&self) -> Option<&psf_guard_core::ts_sync_settings::Settings> {
        (**self).ts_sync()
    }
    fn remote_image_upload(&self) -> Option<&psf_guard_core::db_registry::RemoteImageUploadConfig> {
        (**self).remote_image_upload()
    }
    fn remote_image_upload_dir(&self) -> Option<&Path> {
        (**self).remote_image_upload_dir()
    }
    fn astrometry_evidence(&self) -> &Arc<psf_guard_quality::astrometry::AstrometryEvidenceCache> {
        (**self).astrometry_evidence()
    }
    fn frame_noise(&self) -> std::collections::HashMap<ImageId, FrameNoise> {
        (**self).frame_noise()
    }
    fn organization_mutex(&self) -> &Arc<std::sync::Mutex<()>> {
        (**self).organization_mutex()
    }
    fn get_directory_tree(
        &self,
    ) -> anyhow::Result<Arc<psf_stacking::directory_tree::DirectoryTree>> {
        (**self).get_directory_tree()
    }
    fn find_fits_file(
        &self,
        image: &psf_stacking::models::AcquiredImage,
        target_name: &str,
        filename: &str,
    ) -> Result<PathBuf, AppError> {
        (**self).find_fits_file(image, target_name, filename)
    }
    fn contribution_outputs(&self, project: ProjectId, target: TargetId) -> Vec<StackOutput> {
        (**self).contribution_outputs(project, target)
    }
    fn sky_stacks(
        &self,
    ) -> std::collections::HashMap<StackTarget, Vec<psf_guard_core::sky_preview::SkyPreview>> {
        (**self).sky_stacks()
    }
    fn after_project_removal(
        &self,
        project_id: ProjectId,
        frames: &[psf_guard_frames::commands::project_removal::RemovedFrame],
    ) {
        (**self).after_project_removal(project_id, frames)
    }
}

/// What a flat history exchange did: records received and acknowledged,
/// decisions made and retired.
pub type FlatExchange = (
    usize,
    usize,
    Vec<psf_guard_core::flat_history::Decision>,
    Vec<psf_guard_core::flat_history::Decision>,
);

/// A night plan computation the job line lists. A newer request with the
/// same key stops it.
pub trait NightPlanRun: Send + Sync + 'static {
    /// Set when the run should stop.
    fn stop(&self) -> &Stop;
    /// Whether no newer request with the same key has started.
    fn is_latest(&self) -> bool;
}

impl NightPlanRun for psf_guard_core::job_line::latest::LatestRun<String> {
    fn stop(&self) -> &Stop {
        psf_guard_core::job_line::latest::LatestRun::stop(self)
    }
    fn is_latest(&self) -> bool {
        psf_guard_core::job_line::latest::LatestRun::is_latest(self)
    }
}

/// What a planning push to a peer did.
pub struct PlanningPush {
    /// The peer applied the rows.
    pub applied: bool,
    /// Rows changed, by table.
    pub summary: std::collections::BTreeMap<String, i64>,
}

/// The response to an image upload.
pub type UploadAnswer = axum::Json<
    psf_guard_api::response::ApiResponse<
        psf_guard_import::remote_upload_response::RemoteImageUploadResponse,
    >,
>;

/// The server the planner runs in.
pub trait Host:
    psf_guard_core::host::InteractiveWork
    + psf_guard_core::host::ComputeBudget
    + psf_guard_core::host::ServerRuntime
    + psf_guard_core::host::ServerSettings
{
    /// A night plan computation in the job line.
    type NightPlanRun: NightPlanRun;

    /// The planner's own state; `None` when the server was started without
    /// the planner.
    fn director(&self) -> Option<&Arc<Service>>;
    /// The database served under `slug`.
    fn get_database(&self, slug: &DatabaseId) -> Option<Arc<dyn Catalog>>;
    /// Every database the server serves. The list is read even after a
    /// thread panicked while changing it.
    fn all_databases(&self) -> Vec<Arc<dyn Catalog>>;
    /// The stacks fused from any of these projects with other rigs': each a
    /// database and the GUID of a project in it.
    fn fused_stacks(&self, projects: &[(DatabaseId, uuid::Uuid)]) -> Vec<FusedStacks>;
    fn storage_roots(&self) -> &psf_guard_core::config::StorageRoots;
    /// Whether a caller without a session is trusted, as the desktop app is.
    fn anonymous_trusted(&self) -> bool;
    /// Whether the server has sign-in turned on.
    fn has_sign_in(&self) -> bool;
    /// The owner a setup request acts for, from its session or the trusted
    /// desktop app; `None` when the request has neither.
    fn setup_owner(&self, headers: &axum::http::HeaderMap) -> Option<String>;
    /// The servers this one is registered with.
    fn registered_peers(&self) -> Vec<psf_guard_core::db_registry::PeerEntry>;
    /// Held while a transfer writes a database, so two never overlap.
    fn transfer_apply_lock(&self) -> &tokio::sync::Mutex<()>;
    /// What remote clients last sent and received, by database.
    fn remote_audit(&self) -> &psf_guard_sync::remote_audit::RemoteAuditLog;
    /// The Sync plugins that last reached a database, by rig.
    fn sync_contacts_for(
        &self,
        catalog_id: &DatabaseId,
    ) -> std::collections::BTreeMap<String, psf_guard_sync::sync_plugin::SyncContact>;
    /// The live Target Scheduler sync of database `slug`, when one is
    /// running.
    fn sync_live(
        &self,
        slug: &DatabaseId,
        now_ms: u64,
    ) -> Option<psf_guard_sync::sync_sequence::SyncLive>;
    /// Whether the person stopped the Target Scheduler sync of database
    /// `slug`.
    fn ts_sync_stopped(&self, slug: &DatabaseId) -> bool;
    /// Mark database `slug`'s automatic stacks for a refresh, because a
    /// sync changed the catalog.
    fn refresh_stacks_after_sync(&self, slug: &DatabaseId);
    /// Start a night plan computation under `key`, listed in the job line
    /// as `label`. A person's computation holds the interactive guard.
    fn start_night_plan(&self, key: String, label: String, person: bool) -> Self::NightPlanRun;
    fn forecast_client(&self) -> crate::forecast::ForecastClient;
    /// Exchange a rig's flat captures and decisions with the flat history
    /// of database `slug`: how many records it received and acknowledged,
    /// and the decisions it made and retired.
    fn flat_history_exchange(
        &self,
        slug: &DatabaseId,
        snapshot: psf_guard_core::flat_history::SnapshotRequest,
        results: Vec<psf_guard_core::flat_history::AcknowledgeResult>,
    ) -> impl Future<Output = Result<FlatExchange, AppError>> + Send;
    /// Take a frame a rig's Director plugin uploads into database `slug`.
    fn receive_director_image(
        self: &Arc<Self>,
        slug: &DatabaseId,
        headers: axum::http::HeaderMap,
        multipart: axum::extract::Multipart,
    ) -> impl Future<Output = Result<UploadAnswer, AppError>> + Send;
    /// Send `alert` to every destination `settings` turns on, and report
    /// what happened at each.
    fn send_alert(
        &self,
        settings: &psf_guard_core::alert_settings::AlertSettings,
        alert: &psf_guard_core::alert_message::Alert,
    ) -> impl Future<Output = Vec<psf_guard_core::alert_message::Delivery>> + Send;
    /// Send the planning rows of the database at `local_path`, served as
    /// `local_id`, to `peer` as a reviewed Sync planning push, which the
    /// peer applies. Captures and grades are not sent.
    fn push_planning(
        &self,
        local_path: PathBuf,
        local_id: String,
        peer: &psf_guard_core::db_registry::PeerEntry,
    ) -> impl Future<Output = anyhow::Result<PlanningPush>> + Send;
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
        slug: &DatabaseId,
        copy: &rusqlite::Connection,
        fingerprint: String,
        result: SchedulerSyncResponse,
    ) -> anyhow::Result<String>;
    /// Forget a staged planning transfer.
    fn discard_ts_planning(&self, slug: &DatabaseId, transfer: &str);
    /// Write a staged planning transfer into the Target Scheduler file
    /// `destination`, for the endpoint `peer_id`. It first compares, and
    /// writes only when the file needs a change. The error explains what
    /// to do.
    fn send_ts_planning(
        self: &Arc<Self>,
        slug: &DatabaseId,
        peer_id: &str,
        transfer: &str,
        destination: PathBuf,
    ) -> impl Future<Output = Result<SchedulerSyncResponse, String>> + Send;
}

/// A shared host is a host, so a helper that takes `&S` takes the
/// `&Arc<S>` a route holds.
impl<H: Host> Host for Arc<H> {
    type NightPlanRun = H::NightPlanRun;

    fn director(&self) -> Option<&Arc<Service>> {
        (**self).director()
    }
    fn get_database(&self, slug: &DatabaseId) -> Option<Arc<dyn Catalog>> {
        (**self).get_database(slug)
    }
    fn all_databases(&self) -> Vec<Arc<dyn Catalog>> {
        (**self).all_databases()
    }
    fn fused_stacks(&self, projects: &[(DatabaseId, uuid::Uuid)]) -> Vec<FusedStacks> {
        (**self).fused_stacks(projects)
    }
    fn storage_roots(&self) -> &psf_guard_core::config::StorageRoots {
        (**self).storage_roots()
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
    fn registered_peers(&self) -> Vec<psf_guard_core::db_registry::PeerEntry> {
        (**self).registered_peers()
    }
    fn transfer_apply_lock(&self) -> &tokio::sync::Mutex<()> {
        (**self).transfer_apply_lock()
    }
    fn remote_audit(&self) -> &psf_guard_sync::remote_audit::RemoteAuditLog {
        (**self).remote_audit()
    }
    fn sync_contacts_for(
        &self,
        catalog_id: &DatabaseId,
    ) -> std::collections::BTreeMap<String, psf_guard_sync::sync_plugin::SyncContact> {
        (**self).sync_contacts_for(catalog_id)
    }
    fn sync_live(
        &self,
        slug: &DatabaseId,
        now_ms: u64,
    ) -> Option<psf_guard_sync::sync_sequence::SyncLive> {
        (**self).sync_live(slug, now_ms)
    }
    fn ts_sync_stopped(&self, slug: &DatabaseId) -> bool {
        (**self).ts_sync_stopped(slug)
    }
    fn refresh_stacks_after_sync(&self, slug: &DatabaseId) {
        (**self).refresh_stacks_after_sync(slug)
    }
    fn start_night_plan(&self, key: String, label: String, person: bool) -> Self::NightPlanRun {
        (**self).start_night_plan(key, label, person)
    }
    fn forecast_client(&self) -> crate::forecast::ForecastClient {
        (**self).forecast_client()
    }
    fn flat_history_exchange(
        &self,
        slug: &DatabaseId,
        snapshot: psf_guard_core::flat_history::SnapshotRequest,
        results: Vec<psf_guard_core::flat_history::AcknowledgeResult>,
    ) -> impl Future<Output = Result<FlatExchange, AppError>> + Send {
        (**self).flat_history_exchange(slug, snapshot, results)
    }
    fn receive_director_image(
        self: &Arc<Self>,
        slug: &DatabaseId,
        headers: axum::http::HeaderMap,
        multipart: axum::extract::Multipart,
    ) -> impl Future<Output = Result<UploadAnswer, AppError>> + Send {
        H::receive_director_image(self, slug, headers, multipart)
    }
    fn send_alert(
        &self,
        settings: &psf_guard_core::alert_settings::AlertSettings,
        alert: &psf_guard_core::alert_message::Alert,
    ) -> impl Future<Output = Vec<psf_guard_core::alert_message::Delivery>> + Send {
        (**self).send_alert(settings, alert)
    }
    fn push_planning(
        &self,
        local_path: PathBuf,
        local_id: String,
        peer: &psf_guard_core::db_registry::PeerEntry,
    ) -> impl Future<Output = anyhow::Result<PlanningPush>> + Send {
        (**self).push_planning(local_path, local_id, peer)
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
        slug: &DatabaseId,
        copy: &rusqlite::Connection,
        fingerprint: String,
        result: SchedulerSyncResponse,
    ) -> anyhow::Result<String> {
        (**self).stage_ts_planning(slug, copy, fingerprint, result)
    }
    fn discard_ts_planning(&self, slug: &DatabaseId, transfer: &str) {
        (**self).discard_ts_planning(slug, transfer)
    }
    fn send_ts_planning(
        self: &Arc<Self>,
        slug: &DatabaseId,
        peer_id: &str,
        transfer: &str,
        destination: PathBuf,
    ) -> impl Future<Output = Result<SchedulerSyncResponse, String>> + Send {
        H::send_ts_planning(self, slug, peer_id, transfer, destination)
    }
}
