//! The fused stacks as the sky views draw a rig's own.

use crate::host::{projects, FusionHost};
use crate::model::FusedProjectId;
use crate::store::FusionError;
use psf_guard_core::sky_preview::SkyPreview;
use psf_stacking::ids::DatabaseId;

/// The stacks of one target of a fused project, or of its mosaic.
pub struct FusedOnSky {
    pub project: FusedProjectId,
    /// The project's name, with the target's when it has another.
    pub name: String,
    /// One for each color composition and each filter, best first.
    pub stacks: Vec<SkyPreview>,
}

/// The stacks of every fused project that uses one of `members`: a catalog
/// and the GUID of a project in it.
pub fn on_sky<H: FusionHost>(
    state: &H,
    members: &[(DatabaseId, String)],
) -> Result<Vec<FusedOnSky>, FusionError> {
    let Some(saved) = projects(state)? else {
        return Ok(Vec::new());
    };
    let used: Vec<_> = saved
        .store
        .projects()?
        .into_iter()
        .filter(|project| {
            project.members.iter().any(|member| {
                members.iter().any(|(catalog, guid)| {
                    member.catalog == *catalog && member.project.eq_ignore_ascii_case(guid)
                })
            })
        })
        .collect();
    if used.is_empty() {
        return Ok(Vec::new());
    }
    let mut stacks = psf_guard_stack_preview::sky::stacks_for(&*saved.catalog);
    let mut found = Vec::new();
    for project in &used {
        let shown = std::iter::once(None)
            .chain(project.targets.iter().map(|target| Some(target.id)))
            .filter_map(|target| Some((target, project.stack_target(target)?)));
        for (target, on_stack) in shown {
            let Some(stacks) = stacks.remove(&on_stack) else {
                continue;
            };
            let own = project.target_name(target);
            found.push(FusedOnSky {
                project: project.id,
                name: if own.eq_ignore_ascii_case(&project.name) {
                    project.name.clone()
                } else {
                    format!("{}: {own}", project.name)
                },
                stacks,
            });
        }
    }
    Ok(found)
}
