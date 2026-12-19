//! The server as its job lines and stack previews see it: [`LineHost`]
//! and [`StackHost`] for [`AppState`], and [`StackCatalog`] for each
//! [`DatabaseContext`].

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::job_line::LineHost;
use crate::server::database_context::DatabaseContext;
use crate::server::stack_preview::automatic::AutomaticStackRefresh;
use crate::server::stack_preview::catalog::StackCatalog;
use crate::server::stack_preview::host::StackHost;
use crate::server::stack_preview::StackPreviewManager;
use crate::server::state::{AppState, InteractiveJobGuard};
use rusqlite::Connection;

impl LineHost for AppState {
    type Guard = InteractiveJobGuard;
    fn begin_named_interactive_job(&self, name: impl Into<String>) -> InteractiveJobGuard {
        AppState::begin_named_interactive_job(self, name)
    }
    fn shutdown(&self) -> &Arc<crate::shutdown::Shutdown> {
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
    fn workers(&self) -> &crate::server::workers::Workers {
        &self.jobs.workers
    }
    fn astrometry(&self) -> &Arc<crate::astrometry::AstrometryContext> {
        &self.astrometry
    }
    fn database_management_allowed(&self) -> bool {
        self.access.database_management_allowed()
    }
    fn preview_encoding(&self) -> crate::preview_format::PreviewEncoding {
        self.image_previews.encoding()
    }
    fn preview_status(
        &self,
        cache_path: &Path,
        source_path: &Path,
    ) -> Option<crate::server::preview_queue::GenerationStatus> {
        self.image_previews
            .queue
            .status_for_source(cache_path, source_path)
    }
    fn lock_studio_documents(&self) -> std::sync::MutexGuard<'_, ()> {
        self.studio
            .documents_write
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    fn registry_path(&self) -> Option<std::path::PathBuf> {
        self.registry.path.read().unwrap().clone()
    }
    fn interactive_quiet_for(&self) -> Option<Duration> {
        AppState::interactive_quiet_for(self)
    }
    fn default_color_processing(
        &self,
    ) -> crate::server::stack_preview::color::StackColorProcessing {
        crate::server::processing_setups::default_color_processing(self)
    }
    fn record_wbpp_cut_off(
        self: &Arc<Self>,
        db_id: &str,
        request: &crate::server::wbpp_run::StartWbppRunRequest,
        pid: Option<u32>,
    ) {
        crate::server::wbpp_run::record_cut_off(self, db_id, request, pid)
    }
    fn restore_wbpp_queue(
        self: &Arc<Self>,
        runs: Vec<(String, crate::server::wbpp_run::StartWbppRunRequest)>,
    ) {
        crate::server::wbpp_run::restore_queue(self, runs)
    }
    fn refuse_studio_write_during_move(
        &self,
        database: &str,
    ) -> Result<(), psf_guard_api::error::AppError> {
        crate::server::studio_home::refuse_write_during_move(self, database)
    }
    fn studio_folder(
        &self,
        database: &str,
        home: &crate::server::studio_home::StudioHome,
    ) -> Result<std::path::PathBuf, psf_guard_api::error::AppError> {
        crate::server::studio_home::usable_folder(self, database, home)
    }
    fn quality_paused(&self, catalog: &dyn StackCatalog) -> bool {
        self.get_database(catalog.id()).is_some_and(|ctx| {
            self.jobs
                .catalogs
                .paused(crate::server::catalog_jobs::PausableJob::Quality, &ctx)
        })
    }
    fn protect_wbpp_output(
        &self,
        path: &std::path::Path,
    ) -> crate::server::wbpp_storage::Protected {
        self.jobs.wbpp_storage.protect(path)
    }
    fn wbpp_journal_entries(&self) -> Vec<crate::server::wbpp_queue::QueuedRun> {
        self.jobs.wbpp_queue.journal_entries()
    }
    fn noise_model_install(&self) -> crate::server::noise_model::SeizaInstall {
        crate::server::noise_model::install_state(self)
    }
    fn sweep_masters(&self, catalog: &dyn StackCatalog, now: std::time::SystemTime) -> usize {
        self.get_database(catalog.id()).map_or(0, |ctx| {
            crate::server::master_cleanup::sweep(self, &ctx, now)
        })
    }
    fn all_databases(&self) -> Vec<Arc<dyn StackCatalog>> {
        AppState::all_databases(self)
            .into_iter()
            .map(|ctx| ctx as Arc<dyn StackCatalog>)
            .collect()
    }
    fn catalog(&self, id: &str) -> Option<Arc<dyn StackCatalog>> {
        AppState::get_database(self, id).map(|ctx| ctx as Arc<dyn StackCatalog>)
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
    fn begin_interactive_job(&self) -> InteractiveJobGuard {
        AppState::begin_interactive_job(self)
    }
    fn interactive_job_active(&self) -> bool {
        AppState::interactive_job_active(self)
    }
    fn interactive_job_name(&self) -> Option<String> {
        AppState::interactive_job_name(self)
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
    fn enqueue_preview(self: &Arc<Self>, job: crate::server::preview_queue::GenJob) {
        AppState::enqueue_preview(self, job)
    }
}

impl StackCatalog for DatabaseContext {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn database_path(&self) -> &str {
        &self.database_path
    }
    fn db(&self) -> Arc<Mutex<Connection>> {
        DatabaseContext::db(self)
    }
    fn stack_root(&self) -> &Path {
        &self.stack_root
    }
    fn cache_dir_path(&self) -> &Path {
        &self.cache_dir_path
    }
    fn calibration_root(&self) -> &Path {
        &self.calibration_root
    }
    fn image_dirs(&self) -> &[String] {
        &self.image_dirs
    }
    fn image_dir_paths(&self) -> &[PathBuf] {
        &self.image_dir_paths
    }
    fn studio_home(&self) -> &crate::server::studio_home::StudioHome {
        &self.studio_home
    }
    fn astrometry_evidence(&self) -> &Arc<crate::astrometry::AstrometryEvidenceCache> {
        &self.astrometry_evidence
    }
    fn astrometry_solve_mutex(&self) -> &Arc<tokio::sync::Mutex<()>> {
        &self.astrometry_solve_mutex
    }
    fn quality_analysis_running(&self) -> bool {
        crate::server::quality_backfill::snapshot(&self.quality_backfill).running
    }
    fn find_frame_file(
        &self,
        image: &crate::models::AcquiredImage,
        target_name: &str,
        filename: &str,
    ) -> Result<PathBuf, psf_guard_api::error::AppError> {
        crate::server::handlers::find_fits_file(self, image, target_name, filename)
    }
    fn directory_tree(&self) -> anyhow::Result<Arc<crate::directory_tree::DirectoryTree>> {
        self.get_directory_tree()
    }
    fn exposure_groups(
        &self,
        conn: &Connection,
        project_id: i32,
        mosaic: bool,
    ) -> Result<
        Arc<crate::server::exposure_groups::ProjectExposureGroups>,
        psf_guard_api::error::AppError,
    > {
        crate::server::exposure_groups::cached_groups(self, conn, project_id, mosaic)
    }
    fn project_exposure_groups(
        &self,
        conn: &Connection,
        project_id: i32,
    ) -> Result<
        Arc<crate::server::exposure_groups::ProjectExposureGroups>,
        psf_guard_api::error::AppError,
    > {
        crate::server::exposure_groups::cached_project_groups(self, conn, project_id)
    }
    fn spatial_metrics(&self) -> &crate::server::spatial_scan::SharedSpatialStore {
        &self.spatial_metrics
    }
    fn running_wbpp_request(
        &self,
    ) -> Option<(crate::server::wbpp_run::StartWbppRunRequest, Option<u32>)> {
        self.wbpp_run.read().unwrap().running_request()
    }
}

impl DatabaseContext {
    /// The catalog, as stack previews see it.
    pub fn catalog(self: &Arc<Self>) -> Arc<dyn StackCatalog> {
        Arc::clone(self) as Arc<dyn StackCatalog>
    }
}
