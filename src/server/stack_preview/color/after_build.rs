//! The color previews composed after a build: a target's first one, and the
//! ones that follow their channels' newest stacks.

use super::super::LatestStackPreviews;
use super::calibrate::shared_input_stages;
use super::prepare::required_roles;
use super::sources::{collect_sources, load_latest_colors, load_latest_stacks};
use super::{
    narrowband, StackColorCrop, StackColorJob, StackColorKind, StackColorProcessing,
    StackColorRequest, StackColorSource, StackColorSourceRef, StackNarrowbandPalette,
    TargetSources,
};
use crate::server::stack_preview::catalog::StackCatalog;
use psf_guard_api::error::AppError;
use psf_studio_core::color::StackColorRole;
use std::collections::BTreeMap;
use std::path::Path as FsPath;

/// The color previews to compose for a target once a build leaves none of
/// its channels waiting.
///
/// Every preview composed before for the target comes back with the newest
/// stack of each of its channels: the same role, filter, exposure group and
/// origin (PSF Guard or WBPP), so a choice the person made between families
/// holds. One whose channels did not change is left alone. A target with no
/// preview yet gets its first one when `defaults` carries a color pipeline,
/// as a person's build and an automatic refresh both do: LRGB when it has
/// L, R, G and B, else RGB, else the first narrowband palette its channels
/// allow, from PSF Guard's own stacks.
pub(in crate::server::stack_preview) fn requests_after_build(
    ctx: &dyn StackCatalog,
    project_id: i32,
    target_id: i32,
    defaults: Option<&StackColorProcessing>,
) -> Result<ColorAfterBuild, AppError> {
    let latest = load_latest_stacks(ctx, project_id)?;
    let sources = collect_sources(ctx.catalog().stack_root.as_path(), &latest);
    let Some(target) = sources.get(&target_id) else {
        return Ok(ColorAfterBuild::default());
    };
    let remembered = load_latest_colors(ctx, project_id)?
        .jobs
        .into_iter()
        .filter(|job| job.target_id == target_id)
        .collect::<Vec<_>>();
    Ok(ColorAfterBuild {
        requests: plan_after_build(target_id, target, &remembered, defaults),
        first: remembered.is_empty(),
    })
}

/// The color previews [`requests_after_build`] plans for one target.
#[derive(Debug, Default)]
pub(in crate::server::stack_preview) struct ColorAfterBuild {
    pub(in crate::server::stack_preview) requests: Vec<StackColorRequest>,
    /// The target has no color preview yet, so the request is its first.
    pub(in crate::server::stack_preview) first: bool,
}

/// What makes two channel stacks the same channel of a composition: the
/// filter, whether WBPP made it, and the exposure group. A rebuild of a
/// channel is a newer stack of the same family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::server::stack_preview) struct SourceFamily {
    filter_name: String,
    wbpp: bool,
    exposure_group: Option<String>,
}

impl SourceFamily {
    fn of(source: &StackColorSource) -> Self {
        Self {
            filter_name: source.filter_name.clone(),
            wbpp: source.wbpp,
            exposure_group: source
                .exposure_group
                .as_ref()
                .map(|group| group.key.clone()),
        }
    }

    fn holds(&self, source: &StackColorSource) -> bool {
        *self == Self::of(source)
    }
}

/// The family of each stack a request names, as the target lists them now.
/// A request that names none, or a stack the target no longer lists, has no
/// family for that role.
pub(in crate::server::stack_preview) fn named_families(
    ctx: &dyn StackCatalog,
    project_id: i32,
    request: &StackColorRequest,
) -> BTreeMap<StackColorRole, SourceFamily> {
    if request.input_sources.is_empty() {
        return BTreeMap::new();
    }
    let Ok(latest) = load_latest_stacks(ctx, project_id) else {
        return BTreeMap::new();
    };
    families_in(ctx.catalog().stack_root.as_path(), &latest, request)
}

/// [`named_families`] in a latest index already read.
fn families_in(
    stack_root: &FsPath,
    latest: &LatestStackPreviews,
    request: &StackColorRequest,
) -> BTreeMap<StackColorRole, SourceFamily> {
    let sources = collect_sources(stack_root, latest);
    let Some(target) = sources.get(&request.target_id) else {
        return BTreeMap::new();
    };
    request
        .input_sources
        .iter()
        .filter_map(|(role, named)| {
            target
                .by_role
                .get(role)?
                .iter()
                .find(|source| {
                    source.job_id == named.job_id
                        && source.group_index == named.group_index
                        && source.artifact_revision == named.artifact_revision
                })
                .map(|source| (*role, SourceFamily::of(source)))
        })
        .collect()
}

/// The request with each stack it names moved to the newest stack of the
/// same family, as [`plan_after_build`] moves a finished composition: a
/// composition asked for while its channels were building means the stacks
/// those builds made. A role whose family has no stack now keeps what it
/// named, and preparing it says that stack is no longer current.
pub(in crate::server::stack_preview) fn with_newest_sources(
    ctx: &dyn StackCatalog,
    project_id: i32,
    request: &StackColorRequest,
    families: &BTreeMap<StackColorRole, SourceFamily>,
) -> StackColorRequest {
    if families.is_empty() {
        return request.clone();
    }
    let Ok(latest) = load_latest_stacks(ctx, project_id) else {
        return request.clone();
    };
    newest_sources_in(
        ctx.catalog().stack_root.as_path(),
        &latest,
        request,
        families,
    )
}

/// [`with_newest_sources`] in a latest index already read.
fn newest_sources_in(
    stack_root: &FsPath,
    latest: &LatestStackPreviews,
    request: &StackColorRequest,
    families: &BTreeMap<StackColorRole, SourceFamily>,
) -> StackColorRequest {
    let mut request = request.clone();
    let sources = collect_sources(stack_root, latest);
    let Some(target) = sources.get(&request.target_id) else {
        return request;
    };
    for (role, family) in families {
        if let Some(newest) = target
            .by_role
            .get(role)
            .and_then(|candidates| candidates.iter().find(|source| family.holds(source)))
        {
            request.input_sources.insert(
                *role,
                StackColorSourceRef {
                    job_id: newest.job_id.clone(),
                    group_index: newest.group_index,
                    artifact_revision: newest.artifact_revision.clone(),
                },
            );
        }
    }
    request
}

/// [`requests_after_build`] once the target's channel stacks and its
/// remembered color previews are in hand.
fn plan_after_build(
    target_id: i32,
    target: &TargetSources,
    remembered: &[StackColorJob],
    defaults: Option<&StackColorProcessing>,
) -> Vec<StackColorRequest> {
    let reference = |source: &StackColorSource| StackColorSourceRef {
        job_id: source.job_id.clone(),
        group_index: source.group_index,
        artifact_revision: source.artifact_revision.clone(),
    };
    let mut requests = Vec::new();
    for previous in remembered {
        let mut input_sources = BTreeMap::new();
        let mut changed = (previous.automatic_palette
            || previous.stars == Some(narrowband::ColorStars::Automatic))
            && previous
                .narrowband_resolution
                .as_ref()
                .is_some_and(|resolved| {
                    resolved.available_sources != narrowband::available_sources(target)
                });
        for source in &previous.sources {
            let newest = target.by_role.get(&source.role).and_then(|candidates| {
                candidates.iter().find(|candidate| {
                    candidate.filter_name == source.filter_name
                        && candidate.wbpp == source.wbpp
                        && candidate.exposure_group.as_ref().map(|group| &group.key)
                            == source.exposure_group.as_ref().map(|group| &group.key)
                })
            });
            let chosen = match newest {
                Some(candidate) => {
                    changed |= candidate.job_id != source.job_id
                        || candidate.group_index != source.group_index
                        || candidate.artifact_revision != source.artifact_revision;
                    reference(candidate)
                }
                None => reference(source),
            };
            input_sources.insert(source.role, chosen);
        }
        if changed {
            requests.push(StackColorRequest {
                automatic_palette: previous.automatic_palette,
                stars: previous.stars,
                target_id,
                kind: previous.kind,
                combination: previous.combination,
                palette: previous.palette,
                force: false,
                crop: previous.crop,
                processing: previous.processing.clone(),
                input_sources,
                comet: previous.comet.is_some(),
            });
        }
    }
    if let (true, Some(defaults)) = (remembered.is_empty(), defaults)
        && let Some(request) = first_composite(target_id, target, defaults)
    {
        requests.push(request);
    }
    requests
}

/// A target's first color preview: the richest kind its channels make, each
/// role from its one PSF Guard stack, with the build's color pipeline
/// narrowed to those roles. `None` when no kind has exactly one stack for
/// every role it needs.
fn first_composite(
    target_id: i32,
    target: &TargetSources,
    defaults: &StackColorProcessing,
) -> Option<StackColorRequest> {
    let own = |role: StackColorRole| -> Option<&StackColorSource> {
        let candidates = target
            .by_role
            .get(&role)?
            .iter()
            .filter(|candidate| !candidate.wbpp)
            .collect::<Vec<_>>();
        match candidates.as_slice() {
            [only] => Some(*only),
            _ => None,
        }
    };
    let has = |role: StackColorRole| own(role).is_some();
    let mut kinds = vec![(StackColorKind::Lrgb, None), (StackColorKind::Rgb, None)];
    if has(StackColorRole::Ha) && has(StackColorRole::Oiii) {
        kinds.extend(
            StackNarrowbandPalette::all(has(StackColorRole::Sii))
                .into_iter()
                .map(|palette| (StackColorKind::Narrowband, Some(palette))),
        );
    }
    kinds.into_iter().find_map(|(kind, palette)| {
        let roles = required_roles(kind, palette);
        let input_sources = roles
            .iter()
            .map(|&role| {
                own(role).map(|source| {
                    (
                        role,
                        StackColorSourceRef {
                            job_id: source.job_id.clone(),
                            group_index: source.group_index,
                            artifact_revision: source.artifact_revision.clone(),
                        },
                    )
                })
            })
            .collect::<Option<BTreeMap<_, _>>>()?;
        let mut processing = defaults.clone();
        if kind == StackColorKind::Narrowband && processing.narrowband.is_none() {
            processing.narrowband = Some(narrowband::NarrowbandProcessing {
                shared_stretch: shared_input_stages(defaults, &roles).is_some(),
                balance: Some(Default::default()),
                ..Default::default()
            });
        }
        processing
            .input_stretches
            .retain(|role, _| roles.contains(role));
        processing
            .input_deconvolutions
            .retain(|role, _| roles.contains(role));
        processing
            .input_rc_astro
            .retain(|role, _| roles.contains(role));
        Some(StackColorRequest {
            combination: None,
            automatic_palette: kind == StackColorKind::Narrowband,
            stars: (kind == StackColorKind::Narrowband)
                .then_some(narrowband::ColorStars::Automatic),
            target_id,
            kind,
            palette,
            force: false,
            crop: StackColorCrop::default(),
            processing: Some(processing),
            input_sources,
            comet: false,
        })
    })
}

#[cfg(test)]
mod tests;
