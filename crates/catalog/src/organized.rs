//! A catalog whose rows PSF Guard reorganizes: removes, restores, moves or
//! deletes. Such a change holds the catalog's organization lock, and
//! afterwards forgets the pixel evidence and file lookups of the frames it
//! touched.

use std::sync::{Arc, Mutex};

use psf_guard_quality::spatial_scan::SharedSpatialStore;

use crate::refresh::CatalogRefresh;

/// A catalog with what reorganizing its rows needs, on top of its file
/// caches and their refresh.
pub trait OrganizedCatalog: CatalogRefresh + crate::files::StackedCatalog {
    /// Held while rows of the catalog are reorganized, so two changes do not
    /// interleave.
    fn organization_lock(&self) -> &Arc<Mutex<()>>;
    /// The catalog's spatial (occlusion) metrics, whose entries for a
    /// changed frame are forgotten.
    fn spatial_metrics(&self) -> &SharedSpatialStore;
    /// The Target Scheduler database this catalog syncs from, when a sync
    /// is set up; its sync can bring a deleted project back.
    fn sync_source(&self) -> Option<String>;
}

impl<T: OrganizedCatalog + ?Sized> OrganizedCatalog for Arc<T> {
    fn organization_lock(&self) -> &Arc<Mutex<()>> {
        (**self).organization_lock()
    }
    fn spatial_metrics(&self) -> &SharedSpatialStore {
        (**self).spatial_metrics()
    }
    fn sync_source(&self) -> Option<String> {
        (**self).sync_source()
    }
}

/// The catalog in a route's `{db_id}` segment, for routes that reorganize
/// its rows.
pub struct RouteOrganizedCatalog(pub Arc<dyn OrganizedCatalog>);

impl std::ops::Deref for RouteOrganizedCatalog {
    type Target = dyn OrganizedCatalog;
    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

impl<S> axum::extract::FromRequestParts<Arc<S>> for RouteOrganizedCatalog
where
    S: crate::host::CatalogHost,
{
    type Rejection = (axum::http::StatusCode, String);

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &Arc<S>,
    ) -> Result<Self, Self::Rejection> {
        let db_id = psf_guard_core::route_database::database_id(parts, state).await?;
        state.organized_catalog(&db_id).map(Self).ok_or((
            axum::http::StatusCode::NOT_FOUND,
            format!("unknown database: {db_id}"),
        ))
    }
}
