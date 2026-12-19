//! What the calibration work needs from the server that runs it.

use std::sync::Arc;

use psf_guard_core::catalog::CatalogKey;
use psf_guard_core::host::{ComputeBudget, InteractiveWork, ServerRuntime};
use psf_guard_core::job_line::catalog::CatalogJobs;
use psf_guard_stack_preview::host::StackCatalogs;

/// The server the calibration work runs in: its open catalogs, its worker
/// budget, interactive work and shutdown, and the calibration jobs.
pub trait CalibrationHost:
    Sized + InteractiveWork + ComputeBudget + ServerRuntime + StackCatalogs
{
    /// The calibration jobs, one of each kind per catalog.
    fn calibration_jobs(&self) -> &CalibrationJobs<Self>;

    /// Have the catalog at `key` tell this server when its directory
    /// refresh finishes, so the health pass looks at files that turned up,
    /// went or moved.
    fn watch_catalog(self: &Arc<Self>, key: &CatalogKey);

    /// Read the sites of new frames in the catalog at `key` whose headers
    /// could not be read when they arrived.
    fn queue_frame_sites(self: &Arc<Self>, key: &CatalogKey);
}

/// The calibration jobs of one server, one of each kind per catalog.
pub struct CalibrationJobs<H: CalibrationHost> {
    pub health: CatalogJobs<crate::health::CalibrationHealth<H>>,
    pub quality: CatalogJobs<crate::quality::CalibrationQuality<H>>,
    pub scope: CatalogJobs<crate::scope::ScopeWork<H>>,
    pub flat_measure: CatalogJobs<crate::flat_measure::FlatMeasure<H>>,
}

impl<H: CalibrationHost> Default for CalibrationJobs<H> {
    fn default() -> Self {
        Self {
            health: CatalogJobs::default(),
            quality: CatalogJobs::default(),
            scope: CatalogJobs::default(),
            flat_measure: CatalogJobs::default(),
        }
    }
}
