//! The server as its job lines and stack previews see it: the shared host
//! traits, [`StackHost`] and its small traits for [`AppState`], and
//! [`StackCatalog`] for each [`DatabaseContext`].

use psf_stacking::ids::{ImageId, ProjectId, TargetId};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::databases::database_context::DatabaseContext;
use crate::state::AppState;
use psf_guard_core::compute::InteractiveJobGuard;
use psf_guard_core::host::{
    ComputeBudget, InteractiveWork, PreviewQueue, ServerRuntime, ServerSettings,
};
use psf_guard_stack_preview::automatic::AutomaticStackRefresh;
use psf_guard_stack_preview::catalog::StackCatalog;
use psf_guard_stack_preview::host::{StackCatalogs, StackHost, StackUpkeep};
use psf_guard_stack_preview::StackPreviewManager;
use psf_guard_studio_pictures::host::{StudioFolders, StudioHost, StudioSignIn, StudioToken};
use psf_stacking::ids::DatabaseId;

impl InteractiveWork for AppState {
    type Guard = InteractiveJobGuard;
    fn begin_named_interactive_job(&self, name: impl Into<String>) -> InteractiveJobGuard {
        AppState::begin_named_interactive_job(self, name)
    }
    fn interactive_job_active(&self) -> bool {
        AppState::interactive_job_active(self)
    }
    fn interactive_job_name(&self) -> Option<String> {
        AppState::interactive_job_name(self)
    }
    fn interactive_quiet_for(&self) -> Option<Duration> {
        AppState::interactive_quiet_for(self)
    }
    fn wait_for_interactive_work(&self, nap: Duration, note: impl FnMut(Option<&str>)) -> bool {
        AppState::wait_for_interactive_work(self, nap, note)
    }
    fn wait_for_interactive_work_unless(
        &self,
        nap: Duration,
        stop: impl Fn() -> bool,
        note: impl FnMut(Option<&str>),
    ) -> bool {
        AppState::wait_for_interactive_work_unless(self, nap, stop, note)
    }
}

impl ComputeBudget for AppState {
    fn worker_policy(&self) -> psf_stacking::concurrency::WorkerPolicy {
        AppState::worker_policy(self)
    }
    fn lease_workers(
        &self,
        priority: psf_stacking::concurrency::Priority,
        wanted: usize,
    ) -> psf_stacking::concurrency::WorkerLease {
        AppState::lease_workers(self, priority, wanted)
    }
}

impl ServerSettings for AppState {
    fn astrometry(&self) -> &Arc<psf_guard_quality::astrometry::AstrometryContext> {
        &self.astrometry
    }
    fn database_management_allowed(&self) -> bool {
        self.access.database_management_allowed()
    }
    fn require_database_management(&self) -> Result<(), psf_guard_api::error::AppError> {
        super::database_management::require_database_management_allowed(self)
    }
    fn registry_path(&self) -> Option<std::path::PathBuf> {
        self.registry.path.read().unwrap().clone()
    }
    fn registry_lock(&self) -> &psf_guard_core::db_registry::RegistryLock {
        &self.registry.write
    }
}

impl ServerRuntime for AppState {
    fn shutdown(&self) -> &Arc<psf_guard_core::shutdown::Shutdown> {
        &self.shutdown
    }
    fn runtime(&self) -> Option<tokio::runtime::Handle> {
        AppState::runtime(self)
    }
}

impl StackHost for AppState {
    fn stack_previews(&self) -> &StackPreviewManager<AppState> {
        &self.jobs.stack_previews
    }

    fn auto_stacks(&self) -> &AutomaticStackRefresh {
        &self.jobs.auto_stacks
    }

    fn workers(&self) -> &psf_guard_workers::workers::Workers {
        &self.jobs.workers
    }

    fn wbpp_queue(&self) -> &psf_guard_stack_preview::wbpp_queue::WbppQueue<AppState> {
        &self.jobs.wbpp_queue
    }

    fn wbpp_storage(&self) -> &psf_guard_stack_preview::wbpp_storage::Manager {
        &self.jobs.wbpp_storage
    }

    fn wbpp_cleanup_jobs(
        &self,
    ) -> &psf_guard_core::job_line::catalog::CatalogJobs<
        psf_guard_stack_preview::wbpp_storage::Cleanup<AppState>,
    > {
        &self.jobs.catalogs.wbpp_storage
    }

    fn cache_budget(&self) -> &psf_guard_stack_preview::cache_budget::CacheBudget {
        &self.jobs.cache_budget
    }

    fn volume_limit(&self, path: &std::path::Path) -> Option<u8> {
        psf_guard_stack_preview::cache_budget::limit_on_path(&self.jobs.cache_budget, path)
    }
}

impl PreviewQueue for AppState {
    fn preview_encoding(&self) -> psf_guard_core::preview_format::PreviewEncoding {
        self.image_previews.encoding()
    }

    fn preview_status(
        &self,
        cache_path: &Path,
        source_path: &Path,
    ) -> Option<psf_guard_core::preview_generation::GenerationStatus> {
        self.image_previews
            .queue
            .status_for_source(cache_path, source_path)
    }

    fn queue_master_preview(
        self: &Arc<Self>,
        preview: psf_guard_core::preview_generation::MasterPreview,
    ) {
        self.image_previews.queue.enqueue(self, preview.into())
    }
}

impl StudioHost for AppState {
    fn lock_studio_documents(&self) -> std::sync::MutexGuard<'_, ()> {
        self.studio
            .documents_write
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn refuse_studio_write_during_move(
        &self,
        database: &DatabaseId,
    ) -> Result<(), psf_guard_api::error::AppError> {
        psf_guard_studio_pictures::folder_routes::refuse_write_during_move(self, database)
    }

    fn studio_folder(
        &self,
        database: &DatabaseId,
        home: &psf_guard_core::catalog::StudioHome,
    ) -> Result<std::path::PathBuf, psf_guard_api::error::AppError> {
        psf_guard_studio_pictures::folder_routes::usable_folder(self, database, home)
    }
    fn studio_home(&self, database: &DatabaseId) -> Option<psf_guard_core::catalog::StudioHome> {
        self.stacks_of(database)
            .map(|ctx| ctx.catalog().studio_home.clone())
    }
    fn forget_studio_renders(&self, database: &DatabaseId, document_id: &str) {
        if let Some(ctx) = self.stacks_of(database) {
            psf_guard_stack_preview::studio_render::sweep::forget(
                &ctx.catalog().cache_dir_path,
                document_id,
            );
        }
    }
}

impl psf_guard_sync::host::SyncHost for AppState {
    type Opened = Arc<crate::databases::database_context::DatabaseContext>;

    fn pairing(&self) -> &psf_guard_sync::pairing::PairingStore {
        &self.remote.pairing
    }
    fn remote_audit(&self) -> &psf_guard_sync::remote_audit::RemoteAuditLog {
        &self.remote.audit
    }
    fn database_is_open(&self, id: &DatabaseId) -> bool {
        self.databases.read().unwrap().contains_key(id)
    }
    fn open_database(
        &self,
        entry: &psf_guard_core::db_registry::DbEntry,
    ) -> Result<Self::Opened, psf_guard_api::error::AppError> {
        crate::databases::database_context::DatabaseContext::from_entry(
            entry,
            self.storage_roots.clone(),
        )
        .map(Arc::new)
        .map_err(|error| {
            psf_guard_api::error::AppError::InternalError(format!("opening database: {error}"))
        })
    }
    fn use_database(self: &Arc<Self>, opened: Self::Opened) {
        self.add_database(opened);
    }
}

impl StudioFolders for AppState {
    fn studio_state(&self) -> &psf_guard_studio_pictures::StudioState {
        &self.studio
    }
    fn storage_roots(&self) -> &psf_guard_core::config::StorageRoots {
        &self.storage_roots
    }
}

impl StudioSignIn for AppState {
    fn studio_connects(&self) -> &psf_guard_studio_pictures::connects::StudioConnects {
        &self.studio.connects
    }
    fn has_sign_in(&self) -> bool {
        self.access.server_auth().is_some()
    }
    fn claim_sign_in_attempt(&self) -> bool {
        self.access
            .server_auth()
            .is_none_or(|auth| auth.claim_login_slot())
    }
    fn mint_studio_token(
        &self,
        username: &str,
        label: &str,
        days: u32,
    ) -> Result<StudioToken, psf_guard_api::error::AppError> {
        use psf_guard_api::error::AppError;
        use psf_guard_core::auth_registry::{AccessRole, AuthRegistry, TokenScope};
        let auth = self.access.server_auth().ok_or_else(|| {
            AppError::BadRequest(
                "This server has no sign-in, so PSF Studio connects without a token".to_string(),
            )
        })?;
        let registry = AuthRegistry::path_for_database_registry(
            &psf_guard_core::host::require_registry_path(self)?,
        );
        let minted = auth
            .create_token(
                &registry,
                username,
                label,
                true,
                Some(days),
                TokenScope::Studio,
            )
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let role = auth
            .token_access(&minted.token)
            .map_or(AccessRole::ReadOnly, |grant| grant.user_role);
        Ok(StudioToken {
            token: minted.token,
            username: minted.summary.username,
            role,
            expires_at: minted.summary.expires_at,
        })
    }
    fn revoke_studio_token(&self, secret: &str) -> Result<(), psf_guard_api::error::AppError> {
        use psf_guard_api::error::AppError;
        let auth = self.access.server_auth().ok_or_else(|| {
            AppError::BadRequest("Send the PSF Studio token to revoke".to_string())
        })?;
        let id = auth.token_id_of(secret).ok_or(AppError::NotFound)?;
        let registry = psf_guard_core::auth_registry::AuthRegistry::path_for_database_registry(
            &psf_guard_core::host::require_registry_path(self)?,
        );
        auth.revoke_token(&registry, &id, None)
            .map_err(|error| AppError::BadRequest(error.to_string()))
    }
}

impl StackCatalogs for AppState {
    fn all_databases(&self) -> Vec<Arc<dyn StackCatalog>> {
        AppState::all_databases(self)
            .into_iter()
            .map(|ctx| ctx as Arc<dyn StackCatalog>)
            .collect()
    }

    fn catalog(&self, id: &DatabaseId) -> Option<Arc<dyn StackCatalog>> {
        AppState::get_database(self, id).map(|ctx| ctx as Arc<dyn StackCatalog>)
    }

    fn stacks_of(&self, id: &DatabaseId) -> Option<Arc<dyn StackCatalog>> {
        if id.as_str() == psf_guard_core::slug::FUSION {
            return psf_guard_fusion::host::stacks(self);
        }
        self.catalog(id)
    }

    fn all_stacks(&self) -> Vec<Arc<dyn StackCatalog>> {
        let mut all = StackCatalogs::all_databases(self);
        all.extend(psf_guard_fusion::host::stacks(self));
        all
    }
}

impl StackUpkeep for AppState {
    fn quality_paused(&self, catalog: &dyn StackCatalog) -> bool {
        self.get_database(&catalog.catalog().id).is_some_and(|ctx| {
            self.jobs.catalogs.paused(
                psf_guard_core::job_line::catalog::PausableJob::Quality,
                &ctx,
            )
        })
    }

    fn noise_model_install(&self) -> psf_guard_workers::seiza_install::SeizaInstall {
        psf_guard_installs::noise_model::install_state(self)
    }

    fn stacks_changed(self: &Arc<Self>, catalog: &DatabaseId, project: ProjectId) {
        psf_guard_fusion::job::stacks_changed(self, catalog, project);
    }
}

impl psf_guard_fusion::host::FusionHost for AppState {
    fn fusion(&self) -> &psf_guard_fusion::host::Fusion<Self> {
        &self.fusion
    }
}

impl psf_guard_finished_pictures::host::PictureHost for AppState {
    fn finished_pictures(&self) -> &psf_guard_finished_pictures::host::FinishedPictures<Self> {
        &self.finished_pictures
    }

    fn fused_from(&self, project: &str) -> Vec<psf_guard_finished_pictures::host::ProjectRow> {
        psf_guard_fusion::host::members(self, project)
            .into_iter()
            .map(
                |(catalog, project_id)| psf_guard_finished_pictures::host::ProjectRow {
                    catalog,
                    project_id,
                },
            )
            .collect()
    }
}

impl StackCatalog for DatabaseContext {
    fn catalog(&self) -> &psf_guard_core::catalog::Catalog {
        &self.catalog
    }
    fn astrometry_evidence(&self) -> &Arc<psf_guard_quality::astrometry::AstrometryEvidenceCache> {
        &self.astrometry_evidence
    }
    fn astrometry_solve_mutex(&self) -> &Arc<tokio::sync::Mutex<()>> {
        &self.astrometry_solve_mutex
    }
    fn quality_analysis_running(&self) -> bool {
        psf_guard_catalog::quality_backfill::snapshot(&self.jobs.quality_backfill).running
    }
    fn find_frame_file(
        &self,
        image: &psf_stacking::models::AcquiredImage,
        target_name: &str,
        filename: &str,
    ) -> Result<PathBuf, psf_guard_api::error::AppError> {
        psf_guard_catalog::frame_files::find_fits_file(self, image, target_name, filename)
    }
    fn directory_tree(&self) -> anyhow::Result<Arc<psf_stacking::directory_tree::DirectoryTree>> {
        psf_guard_catalog::refresh::directory_tree(self)
    }
    fn exposure_groups_cache(
        &self,
    ) -> &Arc<std::sync::Mutex<psf_guard_core::exposure_groups::ProjectExposureGroupsCache>> {
        &self.exposure_groups_cache
    }
    fn spatial_metrics(&self) -> &psf_guard_quality::spatial_scan::SharedSpatialStore {
        &self.spatial_metrics
    }
    fn wbpp_run(&self) -> &psf_guard_stack_preview::wbpp_run::SharedWbppRun {
        &self.jobs.wbpp_run
    }
    fn export_dir(&self) -> Option<&std::path::Path> {
        self.settings.export_dir.as_deref()
    }
    fn process_dir(&self) -> Option<&std::path::Path> {
        self.settings.process_dir.as_deref()
    }
}

impl psf_guard_catalog::refresh::CatalogRefresh for DatabaseContext {
    fn queue_refresh(&self, refresh: psf_guard_catalog::refresh::Refresh) -> bool {
        let Some(state) = self.server.server() else {
            return false;
        };
        crate::databases::catalog_refresh::request(&state, self, refresh);
        true
    }

    fn tree_published(
        &self,
        tree: &Arc<psf_stacking::directory_tree::DirectoryTree>,
        build: psf_guard_catalog::refresh::TreeBuild,
    ) {
        let Some(state) = self.server.server() else {
            return;
        };
        if build == psf_guard_catalog::refresh::TreeBuild::OnDemand {
            psf_guard_catalog::catalog_upkeep::tree_published(
                &state,
                &self.key(),
                Arc::clone(tree),
                self.settings.pair_calibrated_copies.clone(),
                Arc::clone(&self.jobs.image_import_mutex),
            );
        }
        psf_guard_calibration::health::tree_published(&state, &self.key());
    }
}

impl psf_guard_catalog::files::FileCatalog for DatabaseContext {
    fn catalog(&self) -> &psf_guard_core::catalog::Catalog {
        &self.catalog
    }
    fn files(&self) -> &psf_guard_catalog::files::CatalogFiles {
        &self.files
    }
    fn directory_tree(&self) -> anyhow::Result<Arc<psf_stacking::directory_tree::DirectoryTree>> {
        psf_guard_catalog::refresh::directory_tree(self)
    }
}

impl DatabaseContext {
    /// The catalog, as stack previews see it.
    pub fn stack_catalog(self: &Arc<Self>) -> Arc<dyn StackCatalog> {
        Arc::clone(self) as Arc<dyn StackCatalog>
    }
}

impl psf_guard_sync::host::SyncCatalog for crate::databases::database_context::DatabaseContext {
    fn catalog(&self) -> &psf_guard_core::catalog::Catalog {
        &self.catalog
    }
    fn register_remote_image_arrivals(
        &self,
        changed: &[psf_guard_sync::commands::sync::ChangedAcquiredImage],
    ) {
        // Rows whose ids do not fit an i32 are not frames this server shows.
        let arrivals: Vec<_> = changed
            .iter()
            .filter_map(|image| {
                Some(psf_guard_catalog::files::RemoteArrival {
                    id: ImageId::try_from(image.id).ok()?,
                    project_id: ProjectId::try_from(image.project_id).ok()?,
                    target_id: TargetId::try_from(image.target_id).ok()?,
                    acquired_date: image.acquired_date,
                })
            })
            .collect();
        self.files.register_remote_image_arrivals(&arrivals);
    }
    fn ensure_cache_available(&self) {
        let _ = psf_guard_catalog::refresh::ensure_cache_available(self);
    }
    fn clear_directory_tree_cache(&self) {
        self.files.clear_directory_tree_cache(&self.id);
    }
    fn remote_image_upload(&self) -> Option<&psf_guard_core::db_registry::RemoteImageUploadConfig> {
        self.settings.remote_image_upload.as_ref()
    }
    fn remote_image_upload_dir(&self) -> Option<&std::path::Path> {
        self.settings.remote_image_upload_dir.as_deref()
    }
    fn image_import_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.jobs.image_import_mutex
    }
    fn pairs_calibrated_copies(&self) -> bool {
        self.settings.pair_calibrated_copies.is_on()
    }
    fn clear_remote_image_verification(&self, image_id: ImageId) {
        self.files.clear_remote_image_verification(image_id);
    }
    fn invalidate_pixel_evidence(&self, image_id: ImageId) -> bool {
        psf_guard_quality::spatial_scan::invalidate_image_source(
            &self.spatial_metrics,
            &self.cache_dir_path,
            image_id,
        )
    }
    fn clear_file_check_cache(&self) {
        self.files.file_check_cache.write().unwrap().clear();
    }
}

impl psf_guard_sync::host::SchedulerSyncHost for AppState {
    type Catalog = crate::databases::database_context::DatabaseContext;
    type RigState = psf_guard_calibration::flat_measure::RigState;

    fn sync_catalog(&self, id: &DatabaseId) -> Option<Arc<Self::Catalog>> {
        self.get_database(id)
    }
    fn transfer_apply_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.transfers.apply_lock
    }
    fn deletion_rules(
        &self,
        planning_slug: Option<&DatabaseId>,
    ) -> impl std::future::Future<
        Output = Result<
            psf_guard_sync::commands::sync::SourceDeletionRules,
            psf_guard_api::error::AppError,
        >,
    > + Send {
        crate::databases::sync_deletions::sync_deletion_rules(self, planning_slug)
    }
    fn forget_synced_deletions(
        self: &Arc<Self>,
        database: &DatabaseId,
        guids: &[String],
    ) -> impl std::future::Future<Output = ()> + Send {
        crate::databases::sync_deletions::forget_synced_deletions(self, database, guids)
    }
    fn refresh_stacks_after_sync(&self, database: &DatabaseId) {
        self.jobs.auto_stacks.touch_database(
            database,
            psf_guard_stack_preview::automatic::RefreshReason::Sync,
        );
    }
    fn note_synced_arrival(self: &Arc<Self>, database: &DatabaseId) {
        psf_guard_catalog::quality_arrival::note_arrival(self, database);
    }
    fn grade_synced_calibration(self: &Arc<Self>, catalog: &psf_guard_core::catalog::CatalogKey) {
        psf_guard_calibration::quality::request(self, catalog);
    }
    fn queue_flat_measuring(
        self: &Arc<Self>,
        catalog: &psf_guard_core::catalog::CatalogKey,
        scope: psf_stacking::calibration::flat_groups::job::Scope,
    ) {
        psf_guard_calibration::flat_measure::queue(self, catalog, scope);
    }
    fn rig_state_at(
        &self,
        catalog: &psf_guard_core::catalog::CatalogKey,
    ) -> Option<Self::RigState> {
        psf_guard_calibration::flat_measure::rig_state_at(self, catalog)
    }
    fn queue_synced_flat_measuring(
        self: &Arc<Self>,
        catalog: &psf_guard_core::catalog::CatalogKey,
        before: Option<&Self::RigState>,
        new_lights: bool,
    ) {
        psf_guard_calibration::flat_measure::queue_change(self, catalog, before, new_lights);
    }
}

impl psf_guard_sync::host::TsSyncHost for AppState {
    fn ts_sync_jobs(&self) -> &psf_guard_sync::ts_sync_run::Manager {
        &self.jobs.ts_sync
    }
    fn ts_sync_runners(
        &self,
    ) -> &psf_guard_core::job_line::catalog::CatalogJobs<
        psf_guard_sync::ts_sync_run::TsSyncWork<Self>,
    > {
        &self.jobs.catalogs.ts_sync
    }
    fn retry_ts_planning(
        self: &Arc<Self>,
        slug: &DatabaseId,
    ) -> impl std::future::Future<Output = anyhow::Result<()>> + Send {
        psf_guard_director::retry_ts_planning(self, slug)
    }
}

impl psf_guard_sync::host::PeerSyncHost for AppState {
    fn peer_sync_previews(&self) -> &psf_guard_core::job_line::latest::LatestRequests<String> {
        &self.jobs.previews.peer_sync
    }
    fn peer_reached(self: &Arc<Self>, peer_id: &str) {
        psf_guard_director::peer_reached(self, peer_id);
    }
}

impl psf_guard_sync::host::RemoteSyncHost for AppState {
    fn all_sync_catalogs(&self) -> Vec<Arc<Self::Catalog>> {
        self.all_databases()
    }
    fn remote_preview_jobs(&self) -> &psf_guard_sync::remote_sync::PreviewJobStore {
        &self.remote.preview_jobs
    }
    fn remote_exports(&self) -> &psf_guard_sync::remote_sync::ExportStore {
        &self.remote.exports
    }
    fn sync_contacts(&self) -> &psf_guard_sync::sync_plugin::SyncContacts {
        &self.remote.sync_contacts
    }
    fn transfer_previews(&self) -> &psf_guard_sync::previews::SyncPreviewManager {
        &self.transfers.previews
    }
    fn incoming_previews(&self) -> &psf_guard_core::job_line::latest::LatestRequests<String> {
        &self.jobs.previews.incoming
    }
    fn sync_sequences(&self) -> &psf_guard_sync::sync_sequence::SyncSequenceStatuses {
        &self.remote.sync_sequences
    }
}

impl psf_guard_sync::database_sync::DatabaseSyncHost for AppState {
    fn database_sync_previews(&self) -> &psf_guard_core::job_line::latest::LatestRequests<String> {
        &self.jobs.previews.sync
    }
}

impl psf_guard_sync::host::RemoteUploadHost for AppState {
    fn refresh_stacks_after_arrival(&self, database: &DatabaseId) {
        self.jobs.auto_stacks.touch_database(
            database,
            psf_guard_stack_preview::automatic::RefreshReason::Arrival,
        );
    }
    fn note_calibration_upload(self: &Arc<Self>, catalog: &psf_guard_core::catalog::CatalogKey) {
        psf_guard_calibration::quality::note_upload(self, catalog);
    }
}

impl psf_guard_catalog::host::CatalogHost for AppState {
    fn catalog_jobs(&self) -> &psf_guard_catalog::host::CatalogJobs<Self> {
        &self.jobs.catalogs.catalog
    }

    fn organized_catalog(
        &self,
        id: &DatabaseId,
    ) -> Option<Arc<dyn psf_guard_catalog::organized::OrganizedCatalog>> {
        self.get_database(id)
            .map(|ctx| ctx as Arc<dyn psf_guard_catalog::organized::OrganizedCatalog>)
    }

    fn refresh_automatic_stacks(
        &self,
        id: &DatabaseId,
        reason: psf_guard_stack_preview::automatic::RefreshReason,
    ) {
        self.jobs.auto_stacks.touch_database(id, reason);
    }

    fn project_merged(&self, catalog: &DatabaseId, from: &str, into: &str) {
        psf_guard_finished_pictures::host::project_merged(self, catalog, from, into);
    }

    fn quality_catalog(
        &self,
        id: &DatabaseId,
    ) -> Option<Arc<dyn psf_guard_catalog::quality_catalog::QualityCatalog>> {
        self.get_database(id)
            .map(|ctx| ctx as Arc<dyn psf_guard_catalog::quality_catalog::QualityCatalog>)
    }

    fn quality_catalogs(&self) -> Vec<Arc<dyn psf_guard_catalog::quality_catalog::QualityCatalog>> {
        self.all_databases()
            .into_iter()
            .map(|ctx| ctx as Arc<dyn psf_guard_catalog::quality_catalog::QualityCatalog>)
            .collect()
    }

    fn satellites(&self) -> &Arc<psf_guard_quality::satellites::SatelliteContext> {
        &self.satellites
    }

    fn note_catalog_change(self: &Arc<Self>, id: &DatabaseId) {
        psf_guard_catalog::alerts::note_change(self, id);
    }
}

impl psf_guard_catalog::planning::PlanningLinks for AppState {
    async fn reported_image_guids(&self) -> Result<std::collections::BTreeSet<String>, String> {
        match self.director.clone() {
            Some(service) => service
                .reported_image_guids()
                .await
                .map_err(|error| error.to_string()),
            None => Ok(std::collections::BTreeSet::new()),
        }
    }

    async fn planned_project_guids(&self) -> Result<std::collections::BTreeSet<String>, String> {
        match self.director.clone() {
            Some(service) => service.linked_source_project_guids().await,
            None => Ok(std::collections::BTreeSet::new()),
        }
    }

    async fn linked_plan(
        &self,
        catalog_id: &DatabaseId,
        project: uuid::Uuid,
    ) -> Result<Option<psf_guard_director_meta::merge::SourcePlan>, String> {
        let Some(service) = self.director.clone() else {
            return Ok(None);
        };
        service
            .source_project_plan(
                psf_guard_director::Host::all_databases(self),
                catalog_id.to_string(),
                project,
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn forget_project(
        &self,
        catalog_id: &DatabaseId,
        project: uuid::Uuid,
    ) -> Result<bool, String> {
        let Some(service) = self.director.clone() else {
            return Ok(false);
        };
        service
            .forget_source_project(
                psf_guard_director::Host::all_databases(self),
                catalog_id.to_string(),
                project,
            )
            .await
            .map(|plan| plan.is_some())
            .map_err(|error| error.to_string())
    }
}

impl psf_guard_catalog::import_host::ImportCatalog for DatabaseContext {
    fn import_job(&self) -> &psf_guard_catalog::import_job::SharedImportJob {
        &self.jobs.import_job
    }
    fn import_lock(&self) -> &Arc<tokio::sync::Mutex<()>> {
        &self.jobs.image_import_mutex
    }
    fn scan_rules(&self) -> &psf_guard_core::scan_rules::ScanRules {
        &self.settings.scan_rules
    }
    fn pair_calibrated_copies(&self) -> &psf_stacking::concurrency::LiveSetting {
        &self.settings.pair_calibrated_copies
    }
    fn autoimport_settings(&self) -> Option<&psf_guard_core::db_registry::AutoImportSettings> {
        self.settings.autoimport.as_ref()
    }
}

impl psf_guard_catalog::routes::astrobin::AstroBinHost for AppState {
    fn astrobin_previews(&self) -> &psf_guard_core::job_line::latest::LatestRequests<String> {
        &self.jobs.previews.export
    }
}

impl psf_guard_catalog::export_job::ExportCatalog for DatabaseContext {
    fn export_job(&self) -> &psf_guard_catalog::export_job::SharedExportJob {
        &self.jobs.export_job
    }
    fn export_dir(&self) -> Option<&std::path::Path> {
        self.settings.export_dir.as_deref()
    }
}

impl psf_guard_catalog::export_job::ExportHost for AppState {
    fn exports(
        &self,
    ) -> &psf_guard_core::job_line::catalog::CatalogJobs<psf_guard_catalog::export_job::Exports<Self>>
    {
        &self.jobs.catalogs.exports
    }
    fn export_catalog(
        &self,
        id: &DatabaseId,
    ) -> Option<Arc<dyn psf_guard_catalog::export_job::ExportCatalog>> {
        self.get_database(id)
            .map(|ctx| ctx as Arc<dyn psf_guard_catalog::export_job::ExportCatalog>)
    }
}

impl psf_guard_catalog::import_host::ImportHost for AppState {
    fn import_jobs(&self) -> &psf_guard_catalog::import_host::ImportJobs<Self> {
        &self.jobs.catalogs.imports
    }
    fn import_previews(&self) -> &psf_guard_core::job_line::latest::LatestRequests<String> {
        &self.jobs.previews.import
    }
    fn import_catalogs(&self) -> Vec<Arc<dyn psf_guard_catalog::import_host::ImportCatalog>> {
        self.all_databases()
            .into_iter()
            .map(|ctx| ctx as Arc<dyn psf_guard_catalog::import_host::ImportCatalog>)
            .collect()
    }
    fn import_catalog(
        &self,
        id: &DatabaseId,
    ) -> Option<Arc<dyn psf_guard_catalog::import_host::ImportCatalog>> {
        self.get_database(id)
            .map(|ctx| ctx as Arc<dyn psf_guard_catalog::import_host::ImportCatalog>)
    }
}

impl psf_guard_catalog::quality_catalog::QualityCatalog for DatabaseContext {
    fn quality_backfill(&self) -> &psf_guard_catalog::quality_backfill::SharedQualityBackfill {
        &self.jobs.quality_backfill
    }
    fn analyze_new_frames(&self) -> &psf_stacking::concurrency::LiveSetting {
        &self.settings.analyze_new_frames
    }
    fn scan_calibrated_copies(&self) -> &psf_stacking::concurrency::LiveSetting {
        &self.settings.scan_calibrated_copies
    }
}

impl psf_guard_catalog::organized::OrganizedCatalog for DatabaseContext {
    fn organization_lock(&self) -> &Arc<std::sync::Mutex<()>> {
        &self.organization_mutex
    }
    fn spatial_metrics(&self) -> &psf_guard_quality::spatial_scan::SharedSpatialStore {
        &self.spatial_metrics
    }
    fn sync_source(&self) -> Option<String> {
        self.settings
            .ts_sync
            .as_ref()
            .map(|sync| sync.source_path.clone())
            .filter(|path| !path.is_empty())
    }
}

impl psf_guard_core::host::CatalogWatch for AppState {
    fn watch_catalog(self: &Arc<Self>, key: &psf_guard_core::catalog::CatalogKey) {
        self.link_contexts(key);
    }
}

impl psf_guard_calibration::host::CalibrationHost for AppState {
    fn calibration_jobs(&self) -> &psf_guard_calibration::host::CalibrationJobs<Self> {
        &self.jobs.catalogs.calibration
    }

    fn calibration_preview_status(
        self: &Arc<Self>,
        preview: psf_guard_calibration::preview::CalibrationPreview,
    ) -> psf_guard_core::preview_generation::GenerationStatus {
        self.image_previews
            .queue
            .generation_status(self, preview.into())
    }
}

impl psf_guard_catalog::image_previews::PreviewHost for AppState {
    fn image_previews(&self) -> &psf_guard_catalog::image_previews::ImagePreviews {
        &self.image_previews
    }
}

impl psf_guard_catalog::preview_pregeneration::PregenerationHost for AppState {
    fn pregeneration_jobs(
        &self,
    ) -> &psf_guard_core::job_line::catalog::CatalogJobs<
        psf_guard_catalog::preview_pregeneration::Pregeneration<Self>,
    > {
        &self.jobs.catalogs.pregeneration
    }

    fn room_for_previews(&self, cache_dir: &std::path::Path) -> bool {
        psf_guard_stack_preview::cache_budget::room_for_previews(&self.jobs.cache_budget, cache_dir)
    }
}

impl psf_guard_catalog::alerts::AlertHost for AppState {
    fn stacked_catalog(
        &self,
        id: &DatabaseId,
    ) -> Option<Arc<dyn psf_guard_catalog::files::StackedCatalog>> {
        self.get_database(id)
            .map(|ctx| ctx as Arc<dyn psf_guard_catalog::files::StackedCatalog>)
    }

    fn stacked_catalogs(&self) -> Vec<Arc<dyn psf_guard_catalog::files::StackedCatalog>> {
        self.all_databases()
            .into_iter()
            .map(|ctx| ctx as Arc<dyn psf_guard_catalog::files::StackedCatalog>)
            .collect()
    }

    fn alert_jobs(
        &self,
    ) -> &psf_guard_core::job_line::catalog::CatalogJobs<psf_guard_catalog::alerts::Alerts<Self>>
    {
        &self.jobs.catalogs.alerts
    }
}

impl psf_guard_catalog::files::StackedCatalog for DatabaseContext {
    fn stack_catalog(&self) -> &dyn psf_guard_stack_preview::catalog::StackCatalog {
        self
    }
}
