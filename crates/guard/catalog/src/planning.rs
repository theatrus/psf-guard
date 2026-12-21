//! What catalog work reads from and tells Planning: the frames that
//! collaborations report, which no removal may touch, and the plan that
//! links a project.

use std::collections::BTreeSet;
use std::future::Future;

use psf_guard_director_meta::merge::SourcePlan;
use psf_stacking::ids::DatabaseId;
use uuid::Uuid;

/// Planning, as the catalog work sees it. A server without Director
/// reports no frames and links no plans. Each error explains why Planning
/// could not be read or changed.
pub trait PlanningLinks: Send + Sync + 'static {
    /// The GUIDs of frames that a collaboration capture or report refers
    /// to.
    fn reported_image_guids(&self)
        -> impl Future<Output = Result<BTreeSet<String>, String>> + Send;

    /// The GUIDs, lower case, of the projects a plan links.
    fn planned_project_guids(
        &self,
    ) -> impl Future<Output = Result<BTreeSet<String>, String>> + Send;

    /// The plan that links project `project` of catalog `catalog_id`.
    fn linked_plan(
        &self,
        catalog_id: &DatabaseId,
        project: Uuid,
    ) -> impl Future<Output = Result<Option<SourcePlan>, String>> + Send;

    /// Make Planning forget project `project` of catalog `catalog_id`,
    /// which was deleted. Returns whether a plan linked it.
    fn forget_project(
        &self,
        catalog_id: &DatabaseId,
        project: Uuid,
    ) -> impl Future<Output = Result<bool, String>> + Send;
}
