//! What the catalog work needs from the server that runs it.

use std::sync::Arc;

use psf_guard_core::host::{
    CatalogWatch, ComputeBudget, InteractiveWork, ServerRuntime, ServerSettings,
};
use psf_guard_core::job_line::catalog::CatalogJobs as Jobs;
use psf_guard_stack_preview::host::StackCatalogs;
use psf_stacking::ids::DatabaseId;

/// The server the catalog work runs in: its open catalogs and the
/// refreshes it hears about, interactive work, its worker budget and
/// shutdown, its settings, Planning, satellite elements, and the catalog
/// jobs.
pub trait CatalogHost:
    Sized
    + InteractiveWork
    + ComputeBudget
    + ServerRuntime
    + ServerSettings
    + CatalogWatch
    + StackCatalogs
    + crate::planning::PlanningLinks
{
    /// The catalog jobs, one of each kind per catalog.
    fn catalog_jobs(&self) -> &CatalogJobs<Self>;

    /// The catalog `id`, for work that reorganizes its rows.
    fn organized_catalog(
        &self,
        id: &DatabaseId,
    ) -> Option<Arc<dyn crate::organized::OrganizedCatalog>>;

    /// Frames of catalog `id` or their measurements changed for `reason`:
    /// the server refreshes the automatic stacks that follow its projects
    /// after the reason's delay.
    fn refresh_automatic_stacks(
        &self,
        id: &DatabaseId,
        reason: psf_guard_stack_preview::automatic::RefreshReason,
    );

    /// A project of catalog `id` was merged into another, both given by
    /// their GUIDs. What the server keeps for the first outside its catalog
    /// now belongs to the second.
    fn project_merged(&self, _catalog: &DatabaseId, _from: &str, _into: &str) {}

    /// The catalog `id`, for the quality work.
    fn quality_catalog(
        &self,
        id: &DatabaseId,
    ) -> Option<Arc<dyn crate::quality_catalog::QualityCatalog>>;

    /// Every open catalog, for the quality work.
    fn quality_catalogs(&self) -> Vec<Arc<dyn crate::quality_catalog::QualityCatalog>>;

    /// The cached satellite elements that quality scans predict trails
    /// from.
    fn satellites(&self) -> &Arc<psf_guard_quality::satellites::SatelliteContext>;

    /// Frames of catalog `id` arrived or were measured: the server checks
    /// the catalog's alerts.
    fn note_catalog_change(self: &Arc<Self>, id: &DatabaseId);
}

/// The catalog jobs of one server, one of each kind per catalog.
pub struct CatalogJobs<H: CatalogHost> {
    pub target_positions: Jobs<crate::target_positions::TargetPositions<H>>,
    pub reject_removal: Jobs<crate::reject_removal::RejectRemoval<H>>,
    pub catalog_upkeep: Jobs<crate::catalog_upkeep::CatalogUpkeep<H>>,
    pub quality_scans: Jobs<crate::quality_scans::QualityScans<H>>,
    pub arrivals: Jobs<crate::quality_arrival::Arrivals<H>>,
}

impl<H: CatalogHost> Default for CatalogJobs<H> {
    fn default() -> Self {
        Self {
            target_positions: Jobs::default(),
            reject_removal: Jobs::default(),
            catalog_upkeep: Jobs::default(),
            quality_scans: Jobs::default(),
            arrivals: Jobs::default(),
        }
    }
}
