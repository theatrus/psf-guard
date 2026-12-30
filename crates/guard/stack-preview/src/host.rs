//! What stack previews read from the server, and the server work they
//! start. The server implements [`StackHost`] in `server/stack_host.rs`;
//! stack previews take any `StackHost` rather than the server's whole state.

use crate::catalog::StackCatalog;
use psf_stacking::ids::{DatabaseId, ProjectId};
use std::sync::Arc;

/// The server, as stack previews see it: the builds, refreshes and
/// workers stack previews keep in it, and the small traits for everything
/// else. A function that needs only one of those asks for that trait.
pub trait StackHost:
    Sized
    + psf_guard_core::job_line::LineHost
    + psf_guard_core::host::ComputeBudget
    + psf_guard_core::host::ServerSettings
    + psf_guard_core::host::PreviewQueue
    + psf_guard_studio_pictures::host::StudioHost
    + StackCatalogs
    + StackUpkeep
{
    /// The builds, compositions and processing runs, and the line they
    /// wait in.
    fn stack_previews(&self) -> &super::StackPreviewManager<Self>;
    /// The storage limits, and what the last storage pass found.
    fn cache_budget(&self) -> &crate::cache_budget::CacheBudget;
    /// The scheduled stack refreshes.
    fn auto_stacks(&self) -> &super::automatic::AutomaticStackRefresh;
    /// The remote workers and the tools on this computer.
    fn workers(&self) -> &psf_guard_workers::workers::Workers;
    /// The outside stacking runs waiting to start, in order.
    fn wbpp_queue(&self) -> &crate::wbpp_queue::WbppQueue<Self>;
    /// The folders outside stacking runs keep, and the last cleanup's report.
    fn wbpp_storage(&self) -> &crate::wbpp_storage::Manager;
    /// The job that removes old files of outside stacking runs.
    fn wbpp_cleanup_jobs(
        &self,
    ) -> &psf_guard_core::job_line::catalog::CatalogJobs<crate::wbpp_storage::Cleanup<Self>>;
    /// The disk limit other storage on this server already set for the
    /// volume holding `path`.
    fn volume_limit(&self, path: &std::path::Path) -> Option<u8>;
    /// The color processing a new color preview starts from: the default
    /// Color setup in the setups file beside the database registry.
    fn default_color_processing(&self) -> crate::color::StackColorProcessing {
        crate::processing_setups::default_color_processing(self.registry_path().as_deref())
    }
    /// The View setup a channel's first stack gets its processing from, when
    /// a person marked one.
    fn default_view_setup(&self) -> Option<crate::processing_setups::DefaultViewSetup> {
        crate::processing_setups::default_view_setup(self.registry_path().as_deref())
    }
}

/// The server's open catalogs, as stack previews read them.
pub trait StackCatalogs: Send + Sync + 'static {
    /// Every open catalog.
    fn all_databases(&self) -> Vec<Arc<dyn StackCatalog>>;
    /// The open catalog with slug `id`.
    fn catalog(&self, id: &DatabaseId) -> Option<Arc<dyn StackCatalog>>;
    /// The finished stacks kept under slug `id`: an open catalog's, or the
    /// server's fused projects, whose catalog has projects and targets but
    /// no frames.
    fn stacks_of(&self, id: &DatabaseId) -> Option<Arc<dyn StackCatalog>> {
        self.catalog(id)
    }
    /// Everything that keeps finished stacks: every open catalog, and the
    /// server's fused projects.
    fn all_stacks(&self) -> Vec<Arc<dyn StackCatalog>> {
        self.all_databases()
    }
    /// An open catalog on the file with key `key`. Contexts on one file
    /// share their store, so any of them serves.
    fn catalog_with_key(
        &self,
        key: &psf_guard_core::catalog::CatalogKey,
    ) -> Option<psf_guard_core::catalog::Catalog> {
        self.all_stacks()
            .into_iter()
            .find(|ctx| ctx.catalog().key() == *key)
            .map(|ctx| ctx.catalog().clone())
    }
    /// Run `read` on the catalog with key `key`: on one of its readers when
    /// the server has it open, else on a read-only connection of its own.
    /// Blocks.
    fn read_at<T>(
        &self,
        key: &psf_guard_core::catalog::CatalogKey,
        read: impl Fn(&rusqlite::Connection) -> anyhow::Result<T>,
    ) -> anyhow::Result<T>
    where
        Self: Sized,
    {
        match self.catalog_with_key(key) {
            Some(catalog) => catalog.read_blocking(read),
            None => {
                let conn =
                    psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags(
                        key,
                        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
                    )?;
                read(&conn)
            }
        }
    }
}

/// The server's other work that stack previews check or start.
pub trait StackUpkeep: Send + Sync + 'static {
    /// Whether a person paused the quality analysis of this catalog.
    fn quality_paused(&self, ctx: &dyn StackCatalog) -> bool;
    /// Whether the Seiza noise model is installed, and its state.
    fn noise_model_install(&self) -> psf_guard_workers::seiza_install::SeizaInstall;
    /// A project's cards show other finished stacks than before: from a new
    /// build, a stopped one or an earlier one used again, or because a card
    /// was removed. Work that is made from them outside their catalog may be
    /// out of date.
    fn stacks_changed(self: &Arc<Self>, _catalog: &DatabaseId, _project: ProjectId) {}
}
