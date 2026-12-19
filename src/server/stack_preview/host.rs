//! What stack previews read from the server, and the server work they
//! start. The server implements [`StackHost`] in `server/stack_host.rs`;
//! stack previews take any `StackHost` rather than the server's whole state.

use crate::server::stack_preview::catalog::StackCatalog;
use std::sync::Arc;
use std::time::Duration;

/// The server, as stack previews see it.
pub trait StackHost:
    Sized + crate::server::extract::DatabaseLookup + crate::job_line::LineHost
{
    /// The builds, compositions and processing runs, and the line they
    /// wait in.
    fn stack_previews(&self) -> &super::StackPreviewManager<Self>;
    /// The scheduled stack refreshes.
    fn auto_stacks(&self) -> &super::automatic::AutomaticStackRefresh;
    /// The remote workers and the tools on this computer.
    fn workers(&self) -> &crate::server::workers::Workers;
    /// Plate solving, its catalogs and their settings.
    fn astrometry(&self) -> &Arc<crate::astrometry::AstrometryContext>;
    /// Whether this server lets people change its databases.
    fn database_management_allowed(&self) -> bool;
    /// How the server encodes image previews.
    fn preview_encoding(&self) -> crate::preview_format::PreviewEncoding;
    /// Whether the preview at `cache_path` of the frame at `source_path` is
    /// ready, being drawn or failed; `None` when it is not queued.
    fn preview_status(
        &self,
        cache_path: &std::path::Path,
        source_path: &std::path::Path,
    ) -> Option<crate::server::preview_queue::GenerationStatus>;
    /// Held while a Studio picture is written, so writes do not overlap.
    fn lock_studio_documents(&self) -> std::sync::MutexGuard<'_, ()>;
    /// The registry file the job journal is written beside, if any.
    fn registry_path(&self) -> Option<std::path::PathBuf>;
    /// How long no interactive work has run, or `None` while some runs.
    fn interactive_quiet_for(&self) -> Option<Duration>;
    /// The color processing a new color preview starts from.
    fn default_color_processing(&self)
        -> crate::server::stack_preview::color::StackColorProcessing;
    /// Records that the server stopped while a WBPP run was running.
    fn record_wbpp_cut_off(
        self: &Arc<Self>,
        db_id: &str,
        request: &crate::server::wbpp_run::StartWbppRunRequest,
        pid: Option<u32>,
    );
    /// Puts back the WBPP runs that waited when the server stopped.
    fn restore_wbpp_queue(
        self: &Arc<Self>,
        runs: Vec<(String, crate::server::wbpp_run::StartWbppRunRequest)>,
    );
    /// Refuses a Studio write in a database whose Studio folder is moving.
    fn refuse_studio_write_during_move(
        &self,
        database: &str,
    ) -> Result<(), psf_guard_api::error::AppError>;
    /// The folder a database's Studio pictures are kept in, checked.
    fn studio_folder(
        &self,
        database: &str,
        home: &crate::server::studio_home::StudioHome,
    ) -> Result<std::path::PathBuf, psf_guard_api::error::AppError>;
    /// Whether a person paused the quality analysis of this catalog.
    fn quality_paused(&self, ctx: &dyn StackCatalog) -> bool;
    /// Keeps WBPP's storage cleanup away from `path` while the guard lives.
    fn protect_wbpp_output(&self, path: &std::path::Path)
        -> crate::server::wbpp_storage::Protected;
    /// The WBPP runs waiting in line, for the job journal.
    fn wbpp_journal_entries(&self) -> Vec<crate::server::wbpp_queue::QueuedRun>;
    /// Whether the Seiza noise model is installed, and its state.
    fn noise_model_install(&self) -> crate::server::noise_model::SeizaInstall;
    /// Removes calibration master files left by interrupted builds.
    fn sweep_masters(&self, ctx: &dyn StackCatalog, now: std::time::SystemTime) -> usize;
    /// Every open catalog.
    fn all_databases(&self) -> Vec<Arc<dyn StackCatalog>>;
    /// The open catalog with slug `id`.
    fn catalog(&self, id: &str) -> Option<Arc<dyn StackCatalog>>;
    /// How many workers this computer gives heavy work.
    fn worker_policy(&self) -> crate::concurrency::WorkerPolicy;
    /// Workers for one job at `priority`, up to `wanted`.
    fn lease_workers(
        &self,
        priority: crate::concurrency::Priority,
        wanted: usize,
    ) -> crate::concurrency::WorkerLease;
    /// Marks work a person started, which background work yields to.
    fn begin_interactive_job(&self) -> Self::Guard;
    /// Whether work a person started is running.
    fn interactive_job_active(&self) -> bool;
    /// The name of the interactive work running, if any.
    fn interactive_job_name(&self) -> Option<String>;
    /// Waits while interactive work runs, napping `nap` at a time; `note`
    /// receives what it waits for. False when the server stops.
    fn wait_for_interactive_work(&self, nap: Duration, note: impl FnMut(Option<&str>)) -> bool;
    /// As [`StackHost::wait_for_interactive_work`], ending early when
    /// `stop` returns true.
    fn wait_for_interactive_work_unless(
        &self,
        nap: Duration,
        stop: impl Fn() -> bool,
        note: impl FnMut(Option<&str>),
    ) -> bool;
    /// Queues an image preview to be drawn.
    fn enqueue_preview(self: &Arc<Self>, job: crate::server::preview_queue::GenJob);
}
