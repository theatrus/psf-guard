//! What the catalog work needs from the server that runs it.

use psf_guard_core::host::{InteractiveWork, ServerRuntime};
use psf_guard_core::job_line::catalog::CatalogJobs as Jobs;
use psf_guard_stack_preview::host::StackCatalogs;

/// The server the catalog work runs in: its open catalogs, interactive
/// work and shutdown, and the catalog jobs.
pub trait CatalogHost: Sized + InteractiveWork + ServerRuntime + StackCatalogs {
    /// The catalog jobs, one of each kind per catalog.
    fn catalog_jobs(&self) -> &CatalogJobs<Self>;
}

/// The catalog jobs of one server, one of each kind per catalog.
pub struct CatalogJobs<H: CatalogHost> {
    pub target_positions: Jobs<crate::target_positions::TargetPositions<H>>,
}

impl<H: CatalogHost> Default for CatalogJobs<H> {
    fn default() -> Self {
        Self {
            target_positions: Jobs::default(),
        }
    }
}
