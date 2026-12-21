//! What the sync routes need from the server that mounts them.

use psf_stacking::ids::ImageId;
use std::sync::Arc;

use psf_guard_api::error::AppError;
use psf_guard_core::db_registry::DbEntry;
use psf_guard_core::host::ServerSettings;
use psf_stacking::ids::DatabaseId;

/// The server's remote-client records and open catalogs, as pairing and
/// remote sync use them. The registry file and its lock come from core's
/// `ServerSettings`.
pub trait SyncHost: ServerSettings {
    /// A catalog opened from its registry entry and not yet in use.
    type Opened: Send;

    /// The pairing codes waiting to be used.
    fn pairing(&self) -> &crate::pairing::PairingStore;
    /// The record of what remote clients did.
    fn remote_audit(&self) -> &crate::remote_audit::RemoteAuditLog;
    /// Whether a catalog with this slug is open.
    fn database_is_open(&self, id: &DatabaseId) -> bool;
    /// Opens a catalog from its registry entry without putting it in use,
    /// so a caller can save the registry only once the catalog opened.
    fn open_database(&self, entry: &DbEntry) -> Result<Self::Opened, AppError>;
    /// Puts an opened catalog in use in place of the one with its slug.
    fn use_database(self: &Arc<Self>, opened: Self::Opened);
}

/// An open catalog, as a Target Scheduler sync into it uses it.
pub trait SyncCatalog: Send + Sync + 'static {
    /// The catalog's slug, name and file.
    fn catalog(&self) -> &psf_guard_core::catalog::Catalog;
    /// Records the frames a sync added or changed, so their files are
    /// awaited and their projects and targets show before the next scan.
    fn register_remote_image_arrivals(
        &self,
        changed: &[crate::commands::sync::ChangedAcquiredImage],
    );
    /// Starts a scan of the image folders when the catalog has none yet.
    fn ensure_cache_available(&self);
    /// Forgets the folder index, so the next read scans the image folders.
    fn clear_directory_tree_cache(&self);
    /// Remote image upload and sync settings: the tokens, clients and
    /// grants. `None` when remote access is not set up.
    fn remote_image_upload(&self) -> Option<&psf_guard_core::db_registry::RemoteImageUploadConfig>;
    /// The folder uploaded images are saved in, when uploads are on.
    fn remote_image_upload_dir(&self) -> Option<&std::path::Path>;
    /// Held while an image is imported, so imports into the catalog run
    /// one at a time.
    fn image_import_lock(&self) -> &tokio::sync::Mutex<()>;
    /// Whether Settings pairs calibrated copies with their raw lights.
    fn pairs_calibrated_copies(&self) -> bool;
    /// Forgets that frame `image_id`'s uploaded file was verified.
    fn clear_remote_image_verification(&self, image_id: ImageId);
    /// Deletes frame `image_id`'s pixel-quality evidence: true when there
    /// was some.
    fn invalidate_pixel_evidence(&self, image_id: ImageId) -> bool;
    /// Forgets which frame files were found, so the next check looks again.
    fn clear_file_check_cache(&self);
}

/// What a Target Scheduler sync needs from the server: its open catalogs,
/// the rules that keep projects from deletion, and the work PSF Guard
/// starts after a sync writes. Each follow-up is its own method, run in the
/// order the sync gives.
pub trait SchedulerSyncHost: ServerSettings {
    type Catalog: SyncCatalog;
    /// The calibration frames of a catalog by rig, read before a pull so
    /// flat measuring is asked only for the rigs the pull changed.
    type RigState: Send + 'static;

    /// The open catalog with slug `id`.
    fn sync_catalog(&self, id: &DatabaseId) -> Option<Arc<Self::Catalog>>;
    /// Held while a sync writes a catalog, so transfers do not overlap.
    fn transfer_apply_lock(&self) -> &tokio::sync::Mutex<()>;
    /// What keeps a sync from deleting a project its source deleted.
    /// `planning_slug` is the catalog whose Planning projects are protected.
    fn deletion_rules(
        &self,
        planning_slug: Option<&DatabaseId>,
    ) -> impl std::future::Future<
        Output = Result<crate::commands::sync::SourceDeletionRules, AppError>,
    > + Send;
    /// Makes Planning forget the projects, by GUID, that a sync deleted
    /// from catalog `database`.
    fn forget_synced_deletions(
        self: &Arc<Self>,
        database: &DatabaseId,
        guids: &[String],
    ) -> impl std::future::Future<Output = ()> + Send;
    /// Marks catalog `database`'s automatic stacks for a refresh.
    fn refresh_stacks_after_sync(&self, database: &DatabaseId);
    /// Starts quality analysis and alerts for the frames that arrived in
    /// catalog `database`.
    fn note_synced_arrival(self: &Arc<Self>, database: &DatabaseId);
    /// Grades the catalog's calibration frames, then judges every
    /// project's calibration health again.
    fn grade_synced_calibration(self: &Arc<Self>, catalog: &psf_guard_core::catalog::CatalogKey);
    /// The catalog's calibration frames by rig; `None` when they cannot be
    /// read. Blocks.
    fn rig_state_at(&self, catalog: &psf_guard_core::catalog::CatalogKey)
        -> Option<Self::RigState>;
    /// Queues flat measuring of `scope` in the catalog.
    fn queue_flat_measuring(
        self: &Arc<Self>,
        catalog: &psf_guard_core::catalog::CatalogKey,
        scope: psf_stacking::calibration::flat_groups::job::Scope,
    );
    /// Queues flat measuring for the rigs whose calibration frames changed
    /// since `before`, and for new lights. Blocks.
    fn queue_synced_flat_measuring(
        self: &Arc<Self>,
        catalog: &psf_guard_core::catalog::CatalogKey,
        before: Option<&Self::RigState>,
        new_lights: bool,
    );
}

/// What the scheduled Target Scheduler syncs and imports need beyond a
/// sync: their job records and runners, the lock that keeps transfers
/// apart, and the steps PSF Guard runs that a single sync does not.
pub trait TsSyncHost:
    SchedulerSyncHost
    + SyncHost
    + psf_guard_core::host::InteractiveWork
    + psf_guard_core::host::ServerRuntime
    + Sized
{
    /// The import and sync jobs, for the job list.
    fn ts_sync_jobs(&self) -> &crate::ts_sync_run::Manager;
    /// One runner per catalog for its sync, and one for imports.
    fn ts_sync_runners(
        &self,
    ) -> &psf_guard_core::job_line::catalog::CatalogJobs<crate::ts_sync_run::TsSyncWork<Self>>;
    /// Sends the planning waiting for catalog `slug`'s Target Scheduler
    /// file.
    fn retry_ts_planning(
        self: &Arc<Self>,
        slug: &DatabaseId,
    ) -> impl std::future::Future<Output = anyhow::Result<()>> + Send;
}

/// What syncing with a peer PSF Guard server needs beyond a sync: the
/// page's previews, and the director's notice that the peer answered.
pub trait PeerSyncHost:
    SchedulerSyncHost + psf_guard_core::host::InteractiveWork + psf_guard_core::host::ServerRuntime
{
    /// The previews of peer syncs, by catalog: a newer one stops the last.
    fn peer_sync_previews(&self) -> &psf_guard_core::job_line::latest::LatestRequests<String>;
    /// Tells the director that peer `peer_id` answered, so an activation
    /// that missed it is sent again.
    fn peer_reached(self: &Arc<Self>, peer_id: &str);
}

/// What the remote sync routes need beyond a sync: every open catalog, to
/// find the one a token belongs to, and the stores of remote previews,
/// exports, Sync plugin contacts and transfer previews.
pub trait RemoteSyncHost: SchedulerSyncHost + SyncHost {
    /// Every open catalog.
    fn all_sync_catalogs(&self) -> Vec<Arc<Self::Catalog>>;
    /// Remote previews that run in the background, for their status route.
    fn remote_preview_jobs(&self) -> &crate::remote_sync::PreviewJobStore;
    /// Exports a remote client asked for, until it reads them.
    fn remote_exports(&self) -> &crate::remote_sync::ExportStore;
    /// When each Sync plugin last called, by catalog.
    fn sync_contacts(&self) -> &crate::sync_plugin::SyncContacts;
    /// Previewed transfers, until they are applied or discarded.
    fn transfer_previews(&self) -> &crate::previews::SyncPreviewManager;
    /// Syncs pushed here, by catalog and source: a newer push replaces the
    /// older preview.
    fn incoming_previews(&self) -> &psf_guard_core::job_line::latest::LatestRequests<String>;
    /// What each rig's Sync plugin last reported about its sequence.
    fn sync_sequences(&self) -> &crate::sync_sequence::SyncSequenceStatuses;
}

/// What receiving uploaded images needs beyond the remote sync routes: the
/// steps PSF Guard runs after an image arrives that a sync does not.
pub trait RemoteUploadHost: RemoteSyncHost {
    /// Marks catalog `database`'s automatic stacks for a refresh after a
    /// frame arrived.
    fn refresh_stacks_after_arrival(&self, database: &DatabaseId);
    /// Grades an uploaded calibration frame once the batch stops arriving,
    /// then judges every project's calibration health again.
    fn note_calibration_upload(self: &Arc<Self>, catalog: &psf_guard_core::catalog::CatalogKey);
}
