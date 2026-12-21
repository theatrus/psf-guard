//! The open catalog a sync route names in its `{db_id}` segment.

use std::sync::Arc;

use crate::host::SchedulerSyncHost;

/// The open catalog with the slug in the route's `{db_id}` segment: 404
/// when no open catalog has it, 400 when the route has no such segment.
pub struct SyncRouteCatalog<S: SchedulerSyncHost>(pub Arc<S::Catalog>);

impl<S> axum::extract::FromRequestParts<Arc<S>> for SyncRouteCatalog<S>
where
    S: SchedulerSyncHost,
{
    type Rejection = (axum::http::StatusCode, String);

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &Arc<S>,
    ) -> Result<Self, Self::Rejection> {
        let db_id = psf_guard_core::route_database::database_id(parts, state).await?;
        state.sync_catalog(&db_id).map(SyncRouteCatalog).ok_or((
            axum::http::StatusCode::NOT_FOUND,
            format!("unknown database: {db_id}"),
        ))
    }
}
