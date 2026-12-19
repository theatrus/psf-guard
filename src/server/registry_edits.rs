//! Editing the database registry, and the checks for whether this server
//! keeps one and lets callers manage databases.

use crate::server::state::AppState;
use psf_guard_api::error::AppError;

/// Load the registry, let `change` edit it, and save it. The registry write
/// lock is held throughout, so two settings saves never lose one another's
/// edit. An error from `change` saves nothing.
pub(crate) async fn update_registry<T>(
    state: &AppState,
    change: impl FnOnce(&mut psf_guard_core::db_registry::DbRegistry) -> Result<T, AppError>,
) -> Result<T, AppError> {
    let path = require_registry_path(state)?;
    let _registry_guard = state.registry.write.lock().await;
    let mut registry = psf_guard_core::db_registry::DbRegistry::load_or_init(&path)
        .map_err(|error| AppError::InternalError(error.to_string()))?;
    let value = change(&mut registry)?;
    registry
        .save(&path)
        .map_err(|error| AppError::InternalError(error.to_string()))?;
    Ok(value)
}

pub(crate) fn require_registry_path(state: &AppState) -> Result<std::path::PathBuf, AppError> {
    state.registry.path.read().unwrap().clone().ok_or_else(|| {
        AppError::BadRequest(
            "database registry persistence is not configured for this server".into(),
        )
    })
}

/// Gate for endpoints that let a caller name a server filesystem path:
/// registry CRUD, database creation, local export, and folder import. Those
/// requests choose which files the server reads and writes, so anyone
/// reachable over the network could otherwise register an arbitrary path and
/// read it back through the normal API.
///
/// Bulk target merges and exposure moves also require this opt-in. Ordinary
/// grading, scheduler field edits, exposure plans, and sync do not: those
/// touch only data the operator already pointed the server at.
pub(crate) fn require_database_management_allowed(state: &AppState) -> Result<(), AppError> {
    if state.access.database_management_allowed() {
        Ok(())
    } else {
        Err(AppError::Forbidden(
            "database management is disabled on this server. Restart the server \
            with --allow-database-management to register or change databases, \
            or to name server folders for imports, exports, storage or PixInsight."
                .into(),
        ))
    }
}
