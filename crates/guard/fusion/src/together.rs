//! How projects that belong together, such as those of one plan on each of
//! its rigs, stand with the fused projects: which use them, and what those
//! do not have yet.

use crate::host::{existing, FusionHost};
use crate::matching::{frame_guids, matched};
use crate::model::{FusedProject, LeftOutSource, Member};
use crate::routes::ProjectChoice;
use crate::sources::{find, Rig, RigTarget, Rigs};
use crate::view::{summary, FusedProjectSummary};
use psf_guard_api::error::AppError;
use psf_guard_stack_preview::catalog::project_guid;
use psf_guard_stack_preview::host::StackCatalogs;
use psf_stacking::ids::{DatabaseId, ProjectId};
use serde::Serialize;
use std::collections::HashSet;

/// Projects that belong together, and the fused projects that use them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, ts_rs::TS)]
pub struct ProjectsTogether {
    /// The fused projects that use any of the projects, the one that uses
    /// the most of them first.
    pub fused: Vec<FusedProjectSummary>,
    /// The projects with frames that no fused project uses. When there is no
    /// fused project, these are the ones to fuse, and there are at least
    /// two.
    pub left_out: Vec<LeftOutProject>,
    /// The targets with frames that the first fused project could take from
    /// its rigs, and that no fused project here has.
    pub left_out_targets: Vec<LeftOutTarget>,
}

/// A project that no fused project uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
pub struct LeftOutProject {
    pub catalog: DatabaseId,
    pub catalog_name: String,
    pub project_id: ProjectId,
    /// The project's GUID in that catalog.
    pub guid: String,
    /// Whether a person left it out of the first fused project on purpose.
    pub dismissed: bool,
}

/// A target that a fused project does not have from some of its rigs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
pub struct LeftOutTarget {
    pub name: String,
    /// The rigs it would come from.
    pub rigs: Vec<String>,
    /// The target on each of those rigs.
    pub sources: Vec<LeftOutSource>,
    /// Whether a person left it out on purpose, from each of those rigs.
    pub dismissed: bool,
}

/// What the fused projects have of `projects`. One whose database is away,
/// or that has no GUID, is passed over.
pub(crate) fn together<H: FusionHost>(
    state: &H,
    projects: &[ProjectChoice],
) -> Result<ProjectsTogether, AppError> {
    let rigs = readable(state, projects)?;
    let store = existing(state)?;
    let mut fused: Vec<(usize, FusedProject)> = match &store {
        Some(store) => store.projects()?,
        None => Vec::new(),
    }
    .into_iter()
    .map(|project| {
        let used = rigs.iter().filter(|rig| has_member(&project, rig)).count();
        (used, project)
    })
    .filter(|(used, _)| *used > 0)
    .collect();
    fused.sort_by_key(|(used, _)| std::cmp::Reverse(*used));
    let fused: Vec<FusedProject> = fused.into_iter().map(|(_, project)| project).collect();

    let first = fused
        .first()
        .map(|project| (project, Rigs::of(state, project)));
    let joined = first.as_ref().map_or(&[][..], |(_, rigs)| &rigs.found);
    let dismissed = match (&store, fused.first()) {
        (Some(store), Some(project)) => store.dismissed(project.id)?,
        _ => Vec::new(),
    };
    let left_out = left_out(&rigs, &fused, joined, &dismissed)?;
    Ok(ProjectsTogether {
        left_out,
        left_out_targets: first
            .as_ref()
            .map(|(project, rigs)| left_out_targets(project, &rigs.found, &fused, &dismissed))
            .unwrap_or_default(),
        fused: match store {
            Some(store) => fused
                .into_iter()
                .map(|project| summary(state, &store, project))
                .collect::<Result<_, _>>()?,
            None => Vec::new(),
        },
    })
}

fn readable<S: StackCatalogs>(state: &S, projects: &[ProjectChoice]) -> Result<Vec<Rig>, AppError> {
    let mut rigs = Vec::new();
    for choice in projects {
        let Some(catalog) = state.catalog(&choice.catalog) else {
            continue;
        };
        let Some(guid) = project_guid(&*catalog, choice.project_id)? else {
            continue;
        };
        let member = Member {
            catalog: choice.catalog.clone(),
            catalog_name: catalog.catalog().name.clone(),
            project: guid,
            project_name: String::new(),
        };
        match find(state, &member) {
            Ok(rig) => rigs.push(rig),
            Err(missing) => tracing::warn!("{}", missing.sentence(&member)),
        }
    }
    Ok(rigs)
}

fn has_member(project: &FusedProject, rig: &Rig) -> bool {
    project.members.iter().any(|member| {
        member.catalog == rig.member.catalog
            && member.project.eq_ignore_ascii_case(&rig.member.project)
    })
}

/// The projects with frames that none of `fused` uses. One with copies of
/// frames that a rig of the first fused project has, or an earlier one of
/// these, is not among them: the frames would count twice.
fn left_out(
    rigs: &[Rig],
    fused: &[FusedProject],
    joined: &[Rig],
    dismissed: &[LeftOutSource],
) -> Result<Vec<LeftOutProject>, AppError> {
    let frames = |rig: &Rig| {
        rig.catalog
            .catalog()
            .read_blocking(|conn| frame_guids(conn, rig.project))
    };
    let unused: Vec<&Rig> = rigs
        .iter()
        .filter(|rig| rig.targets.iter().any(|target| target.has_frames))
        .filter(|rig| !fused.iter().any(|project| has_member(project, rig)))
        .collect();
    if unused.is_empty() {
        return Ok(Vec::new());
    }
    let mut seen: Vec<HashSet<String>> = joined.iter().map(frames).collect::<Result<_, _>>()?;
    let mut found = Vec::new();
    for rig in unused {
        let own = frames(rig)?;
        if seen.iter().any(|other| !other.is_disjoint(&own)) {
            continue;
        }
        seen.push(own);
        let source = LeftOutSource {
            catalog: rig.member.catalog.clone(),
            guid: rig.member.project.clone(),
        };
        found.push(LeftOutProject {
            dismissed: source.is_among(dismissed),
            catalog: source.catalog,
            catalog_name: rig.member.catalog_name.clone(),
            project_id: rig.project,
            guid: source.guid,
        });
    }
    // One project alone has nothing to be fused with.
    if fused.is_empty() && found.len() < 2 {
        found.clear();
    }
    Ok(found)
}

/// The targets that matching the rigs of `project` again would add to it.
/// The matches it has stay as they are, so a target whose place another
/// target of its rig has is not among them.
fn left_out_targets(
    project: &FusedProject,
    rigs: &[Rig],
    fused: &[FusedProject],
    dismissed: &[LeftOutSource],
) -> Vec<LeftOutTarget> {
    let is = |member: &crate::model::TargetMember, rig: &Rig, target: &RigTarget| {
        member.catalog == rig.member.catalog && member.target.eq_ignore_ascii_case(&target.guid)
    };
    let listed = |rig: &Rig, target: &RigTarget| {
        fused
            .iter()
            .flat_map(|project| &project.targets)
            .flat_map(|target| &target.members)
            .any(|member| is(member, rig, target))
    };
    matched(rigs, project.mosaic)
        .into_iter()
        .filter_map(|group| {
            let row = project.targets.iter().find(|row| {
                group.iter().any(|(at, target)| {
                    row.members
                        .iter()
                        .any(|member| is(member, &rigs[*at], target))
                })
            });
            let has_rig = |at: usize| {
                row.is_some_and(|row| {
                    rigs[at]
                        .targets
                        .iter()
                        .any(|own| row.members.iter().any(|member| is(member, &rigs[at], own)))
                })
            };
            let new: Vec<_> = group
                .iter()
                .filter(|(at, target)| !listed(&rigs[*at], target) && !has_rig(*at))
                .collect();
            if new.is_empty() || (row.is_none() && !project.mosaic && new.len() < 2) {
                return None;
            }
            let sources: Vec<_> = new
                .iter()
                .map(|(at, target)| LeftOutSource {
                    catalog: rigs[*at].member.catalog.clone(),
                    guid: target.guid.clone(),
                })
                .collect();
            Some(LeftOutTarget {
                name: row.map_or_else(|| new[0].1.name.clone(), |row| row.name.clone()),
                rigs: new
                    .iter()
                    .map(|(at, _)| rigs[*at].member.catalog_name.clone())
                    .collect(),
                dismissed: sources.iter().all(|source| source.is_among(dismissed)),
                sources,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
