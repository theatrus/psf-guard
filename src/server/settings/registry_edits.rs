//! Editing the database registry, and the checks for whether this server
//! keeps one and lets callers manage databases.

use crate::server::state::AppState;
use psf_guard_api::error::AppError;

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
