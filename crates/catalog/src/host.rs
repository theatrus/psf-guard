//! What the catalog work needs from the server that runs it.

use std::sync::Arc;

use psf_guard_core::host::{CatalogWatch, InteractiveWork, ServerRuntime, ServerSettings};
use psf_guard_core::job_line::catalog::CatalogJobs as Jobs;
use psf_guard_stack_preview::host::StackCatalogs;

/// The server the catalog work runs in: its open catalogs and the
/// refreshes it hears about, interactive work and shutdown, its settings,
/// Planning, and the catalog jobs.
pub trait CatalogHost:
    Sized
    + InteractiveWork
    + ServerRuntime
    + ServerSettings
    + CatalogWatch
    + StackCatalogs
    + crate::planning::PlanningLinks
{
    /// The catalog jobs, one of each kind per catalog.
    fn catalog_jobs(&self) -> &CatalogJobs<Self>;

    /// The catalog `id`, for work that reorganizes its rows.
    fn organized_catalog(&self, id: &str) -> Option<Arc<dyn crate::organized::OrganizedCatalog>>;

    /// Frames were removed from or restored to catalog `id`: the server
    /// refreshes the automatic stacks that follow its projects.
    fn catalog_rows_changed(&self, id: &str);
}

/// The catalog jobs of one server, one of each kind per catalog.
pub struct CatalogJobs<H: CatalogHost> {
    pub target_positions: Jobs<crate::target_positions::TargetPositions<H>>,
    pub reject_removal: Jobs<crate::reject_removal::RejectRemoval<H>>,
    pub catalog_upkeep: Jobs<crate::catalog_upkeep::CatalogUpkeep<H>>,
}

impl<H: CatalogHost> Default for CatalogJobs<H> {
    fn default() -> Self {
        Self {
            target_positions: Jobs::default(),
            reject_removal: Jobs::default(),
            catalog_upkeep: Jobs::default(),
        }
    }
}
