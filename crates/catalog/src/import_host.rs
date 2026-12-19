//! What imports need from a catalog and from the server.

use std::sync::Arc;

use psf_guard_core::job_line::catalog::CatalogJobs;
use psf_guard_core::job_line::latest::LatestRequests;
use psf_stacking::concurrency::LiveSetting;

use crate::host::CatalogHost;
use crate::import_job::SharedImportJob;
use crate::quality_catalog::QualityCatalog;

/// A catalog that frames are imported into: its import record and lock,
/// the scan rules for its folders, and the import Settings.
pub trait ImportCatalog: QualityCatalog {
    /// The newest import or import preview.
    fn import_job(&self) -> &SharedImportJob;
    /// Held while an import, a remote upload or calibrated-copy pairing
    /// writes frames, so only one writes at a time.
    fn import_lock(&self) -> &Arc<tokio::sync::Mutex<()>>;
    /// Which files in the catalog's folders an import reads.
    fn scan_rules(&self) -> &psf_guard_core::scan_rules::ScanRules;
    /// **Pair calibrated copies** with their lights.
    fn pair_calibrated_copies(&self) -> &LiveSetting;
    /// The automatic import's schedule, if the catalog has one.
    fn autoimport_settings(&self) -> Option<&psf_guard_core::db_registry::AutoImportSettings>;
    /// The catalog's stacks, which imported master lights are added to.
    fn stack_catalog(&self) -> &dyn psf_guard_stack_preview::catalog::StackCatalog;
}

/// The server that runs imports. It runs the calibration jobs that new
/// calibration frames start, and the previews a person starts.
pub trait ImportHost: CatalogHost + psf_guard_calibration::host::CalibrationHost {
    /// The import jobs and the automatic import's schedule.
    fn import_jobs(&self) -> &ImportJobs<Self>;
    /// Import previews: the newest request for a catalog replaces the one
    /// running.
    fn import_previews(&self) -> &LatestRequests<String>;
    /// Every open catalog, for the automatic import.
    fn import_catalogs(&self) -> Vec<Arc<dyn ImportCatalog>>;
}

/// The import jobs of one server, one runner per catalog, and the
/// automatic import's schedule.
pub struct ImportJobs<H: ImportHost> {
    pub imports: CatalogJobs<crate::import_job::Imports<H>>,
    pub autoimport: crate::autoimport::AutoImportScheduler,
}

impl<H: ImportHost> Default for ImportJobs<H> {
    fn default() -> Self {
        Self {
            imports: CatalogJobs::default(),
            autoimport: Default::default(),
        }
    }
}
