//! The server as its job lines and stack previews see it: [`LineHost`]
//! and [`StackHost`] for [`AppState`].

use std::sync::Arc;
use std::time::Duration;

use crate::server::database_context::DatabaseContext;
use crate::server::job_line::LineHost;
use crate::server::stack_preview::automatic::AutomaticStackRefresh;
use crate::server::stack_preview::host::StackHost;
use crate::server::stack_preview::StackPreviewManager;
use crate::server::state::{AppState, InteractiveJobGuard};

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
    fn image_previews(&self) -> &crate::server::state::groups::ImagePreviews {
        &self.image_previews
    }
    fn studio(&self) -> &crate::server::state::groups::StudioState {
        &self.studio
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
    fn quality_paused(&self, ctx: &DatabaseContext) -> bool {
        self.jobs
            .catalogs
            .paused(crate::server::catalog_jobs::PausableJob::Quality, ctx)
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
    fn sweep_masters(&self, ctx: &DatabaseContext, now: std::time::SystemTime) -> usize {
        crate::server::master_cleanup::sweep(self, ctx, now)
    }
    fn all_databases(&self) -> Vec<Arc<DatabaseContext>> {
        AppState::all_databases(self)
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
