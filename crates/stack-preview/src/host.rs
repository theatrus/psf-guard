//! What stack previews read from the server, and the server work they
//! start. The server implements [`StackHost`] in `server/stack_host.rs`;
//! stack previews take any `StackHost` rather than the server's whole state.

use crate::catalog::StackCatalog;
use std::sync::Arc;

/// The server, as stack previews see it.
pub trait StackHost:
    Sized
    + psf_guard_core::job_line::LineHost
    + psf_guard_core::host::ComputeBudget
    + psf_guard_core::host::ServerSettings
{
    /// The builds, compositions and processing runs, and the line they
    /// wait in.
    fn stack_previews(&self) -> &super::StackPreviewManager<Self>;
    /// The scheduled stack refreshes.
    fn auto_stacks(&self) -> &super::automatic::AutomaticStackRefresh;
    /// The remote workers and the tools on this computer.
    fn workers(&self) -> &psf_guard_workers::workers::Workers;
    /// How the server encodes image previews.
    fn preview_encoding(&self) -> psf_guard_core::preview_format::PreviewEncoding;
    /// Whether the preview at `cache_path` of the frame at `source_path` is
    /// ready, being drawn or failed; `None` when it is not queued.
    fn preview_status(
        &self,
        cache_path: &std::path::Path,
        source_path: &std::path::Path,
    ) -> Option<psf_guard_core::preview_generation::GenerationStatus>;
    /// Held while a Studio picture is written, so writes do not overlap.
    fn lock_studio_documents(&self) -> std::sync::MutexGuard<'_, ()>;
    /// The color processing a new color preview starts from: the default
    /// Color setup in the setups file beside the database registry.
    fn default_color_processing(&self) -> crate::color::StackColorProcessing {
        crate::processing_setups::default_color_processing(self.registry_path().as_deref())
    }
    /// Records that the server stopped while a WBPP run was running.
    fn record_wbpp_cut_off(
        self: &Arc<Self>,
        db_id: &str,
        request: &psf_guard_core::wbpp_options::StartWbppRunRequest,
        pid: Option<u32>,
    );
    /// Puts back the WBPP runs that waited when the server stopped.
    fn restore_wbpp_queue(
        self: &Arc<Self>,
        runs: Vec<(String, psf_guard_core::wbpp_options::StartWbppRunRequest)>,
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
        home: &psf_guard_core::catalog::StudioHome,
    ) -> Result<std::path::PathBuf, psf_guard_api::error::AppError>;
    /// Whether a person paused the quality analysis of this catalog.
    fn quality_paused(&self, ctx: &dyn StackCatalog) -> bool;
    /// The WBPP runs waiting in line, for the job journal.
    fn wbpp_journal_entries(&self) -> Vec<psf_guard_core::wbpp_options::QueuedRun>;
    /// Whether the Seiza noise model is installed, and its state.
    fn noise_model_install(&self) -> psf_guard_workers::seiza_install::SeizaInstall;
    /// Removes calibration master files left by interrupted builds.
    fn sweep_masters(&self, ctx: &dyn StackCatalog, now: std::time::SystemTime) -> usize;
    /// Every open catalog.
    fn all_databases(&self) -> Vec<Arc<dyn StackCatalog>>;
    /// The open catalog with slug `id`.
    fn catalog(&self, id: &str) -> Option<Arc<dyn StackCatalog>>;
    /// Queues a calibration master's preview to be drawn.
    fn queue_master_preview(self: &Arc<Self>, preview: MasterPreview);
}

/// A calibration master's preview to draw: the master's file, where its
/// PNG goes and the display stretch.
#[derive(Debug, Clone)]
pub struct MasterPreview {
    pub fits_path: std::path::PathBuf,
    pub cache_path: std::path::PathBuf,
    pub midtone: f64,
    pub shadow: f64,
    pub max_dimensions: Option<(u32, u32)>,
}
