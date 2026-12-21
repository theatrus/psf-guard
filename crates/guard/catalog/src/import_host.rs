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
    /// The open catalog `id`, for the import routes.
    fn import_catalog(&self, id: &psf_stacking::ids::DatabaseId) -> Option<Arc<dyn ImportCatalog>>;
}

/// The catalog in a route's `{db_id}` segment, for the import routes: 404
/// when no open catalog has that slug.
pub struct ImportRouteCatalog(pub Arc<dyn ImportCatalog>);

impl<S: ImportHost> axum::extract::FromRequestParts<Arc<S>> for ImportRouteCatalog {
    type Rejection = (axum::http::StatusCode, String);

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &Arc<S>,
    ) -> Result<Self, Self::Rejection> {
        let db_id = psf_guard_core::route_database::database_id(parts, state).await?;
        state.import_catalog(&db_id).map(Self).ok_or((
            axum::http::StatusCode::NOT_FOUND,
            format!("unknown database: {db_id}"),
        ))
    }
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
