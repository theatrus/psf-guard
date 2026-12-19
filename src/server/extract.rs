//! Axum extractors for the multi-DB server.
//!
//! `DbContext` reads `{db_id}` from the matched path, looks it up in
//! `AppState.databases`, and yields an `Arc<DatabaseContext>`. Handlers
//! attached to nested routes (`/api/db/{db_id}/...`) take this extractor
//! instead of `State<Arc<AppState>>` for per-DB work.

use std::ops::Deref;
use std::sync::Arc;

use axum::extract::{FromRequestParts, RawPathParams};
use axum::http::request::Parts;
use axum::http::StatusCode;

use crate::server::database_context::DatabaseContext;
use crate::server::state::AppState;

/// Resolves the `{db_id}` path param to a live `DatabaseContext`. 404 if the
/// slug isn't configured; 400 if the route was wired without a `{db_id}`
/// segment.
pub struct DbContext(pub Arc<DatabaseContext>);

impl DbContext {
    /// The catalog, as stack previews see it.
    pub fn stack_catalog(&self) -> Arc<dyn crate::server::stack_preview::catalog::StackCatalog> {
        Arc::clone(&self.0) as Arc<dyn crate::server::stack_preview::catalog::StackCatalog>
    }
}

impl Deref for DbContext {
    type Target = DatabaseContext;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Finds an open database by its slug, for [`DbContext`]: the server's
/// state, or what a module that takes any host is given.
pub trait DatabaseLookup {
    /// The open database with this slug.
    fn get_database(&self, slug: &str) -> Option<Arc<DatabaseContext>>;
}

impl DatabaseLookup for AppState {
    fn get_database(&self, slug: &str) -> Option<Arc<DatabaseContext>> {
        AppState::get_database(self, slug)
    }
}

impl<T: DatabaseLookup + ?Sized> DatabaseLookup for Arc<T> {
    fn get_database(&self, slug: &str) -> Option<Arc<DatabaseContext>> {
        T::get_database(self, slug)
    }
}

impl<S> FromRequestParts<S> for DbContext
where
    S: DatabaseLookup + Send + Sync,
{
    type Rejection = (StatusCode, String);

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let raw = RawPathParams::from_request_parts(parts, state)
            .await
            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        let db_id = raw
            .iter()
            .find(|(k, _)| *k == "db_id")
            .map(|(_, v)| v.to_string())
            .ok_or((
                StatusCode::BAD_REQUEST,
                "route is missing required {db_id} segment".to_string(),
            ))?;
        state.get_database(&db_id).map(DbContext).ok_or((
            StatusCode::NOT_FOUND,
            format!("unknown database: {}", db_id),
        ))
    }
}
