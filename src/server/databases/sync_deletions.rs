//! What a sync into a catalog asks of Planning: which projects and frames
//! a source catalog's deletion may not remove, and forgetting the
//! projects it removed.

use std::sync::Arc;

use psf_guard_api::error::AppError;
use uuid::Uuid;

use crate::server::state::AppState;
use psf_stacking::ids::DatabaseId;

/// What keeps a sync into catalog `db_slug` (or into a Target Scheduler
/// file, with no slug) from deleting a project its source deleted: frames
/// reported to a collaboration, and the catalog's projects whose plan came
/// from one. An error reading Planning stops the sync, as it stops Delete
/// project.
pub(crate) async fn sync_deletion_rules(
    state: &AppState,
    db_slug: Option<&DatabaseId>,
) -> Result<psf_guard_sync::commands::sync::SourceDeletionRules, AppError> {
    let mut rules = psf_guard_sync::commands::sync::SourceDeletionRules {
        protected_frames: psf_guard_catalog::planning::PlanningLinks::reported_image_guids(state)
            .await
            .map_err(|error| {
                AppError::InternalError(format!("reading collaboration reports: {error}"))
            })?,
        ..Default::default()
    };
    if let (Some(service), Some(slug)) = (state.director.clone(), db_slug) {
        rules.protected_projects = service
            .collaboration_source_projects(
                psf_guard_director::Host::all_databases(state),
                slug.to_string(),
            )
            .await
            .map_err(|error| {
                AppError::InternalError(format!("reading collaboration plans: {error}"))
            })?
            .into_iter()
            .collect();
    }
    Ok(rules)
}

/// Make Planning forget the projects a sync deleted from catalog `db_id`
/// because their source catalog deleted them, as it forgets a project the
/// Library deletes. Runs after the sync's transaction commits. A failure is
/// logged; the plan then still links a project that is gone, as after a
/// Delete project whose Planning step failed.
pub(crate) async fn forget_synced_deletions(
    state: &Arc<AppState>,
    db_id: &DatabaseId,
    guids: &[String],
) {
    let Some(service) = state.director.clone() else {
        return;
    };
    for guid in guids {
        let Ok(guid) = Uuid::parse_str(guid) else {
            continue;
        };
        if let Err(error) = service
            .clone()
            .forget_source_project(
                psf_guard_director::Host::all_databases(state),
                db_id.to_string(),
                guid,
            )
            .await
        {
            tracing::warn!(db = %db_id, %guid, "A sync deleted a project but its plan still links it: {error}");
        }
    }
}
