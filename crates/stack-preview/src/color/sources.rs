//! The channel stacks a target offers a composition, and whether a finished
//! composition is still current.

use super::super::{
    LatestStackPreviews, StackJobState, SEIZA_COMPOSE_OUTPUT_VERSION, SEIZA_STACKING_OUTPUT_VERSION,
};
use super::prepare::{
    channel_card_processing, plan_color_calibration, resolve_background_protection,
};
use super::storage::{
    color_fits_path, color_job_artifacts_exist, color_original_preview_path, color_preview_path,
    current_latest_colors, latest_color_path,
};
use super::{
    comet, narrowband, ColorInputProcessing, LatestStackColorPreviews, StackColorAvailableRole,
    StackColorJob, StackColorSource, StackColorTargetAvailability, StackNarrowbandPalette,
    TargetSources, COLOR_CHANNEL_TOOLS_VERSION, SEIZA_BACKGROUND_VERSION,
    STACK_COLOR_CACHE_VERSION,
};
use crate::catalog::StackCatalog;
use psf_guard_api::error::AppError;
use psf_studio_core::color::{classify_filter, StackColorRole};
use std::collections::{BTreeMap, HashSet};
use std::path::Path as FsPath;

pub(crate) fn load_latest_stacks(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
) -> Result<LatestStackPreviews, AppError> {
    match std::fs::read(super::super::latest_path(
        ctx.catalog().stack_root.as_path(),
        project_id,
    )) {
        Ok(bytes) => {
            let latest: LatestStackPreviews = serde_json::from_slice(&bytes).map_err(|error| {
                AppError::InternalError(format!("Invalid latest stack preview index: {error}"))
            })?;
            if latest.database_id != ctx.catalog().id.as_str() || latest.project_id != project_id {
                return Err(AppError::NotFound);
            }
            let mut latest = super::super::current_project_latest_stacks(ctx, project_id, latest)?;
            // The channels split from the project's one-shot-color stacks
            // are channel sources, as a mono filter's stack is.
            let split = super::super::osc_bands::current_groups(ctx, project_id, &latest.groups);
            latest.groups.extend(split);
            // WBPP's stacks are channel sources too.
            latest
                .groups
                .extend(super::super::wbpp_stacks::load_index(ctx, project_id).groups);
            Ok(latest)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(LatestStackPreviews {
            schema_version: 1,
            database_id: ctx.catalog().id.clone(),
            project_id,
            updated_unix_seconds: 0,
            groups: super::super::wbpp_stacks::load_index(ctx, project_id).groups,
        }),
        Err(error) => Err(AppError::InternalError(format!(
            "Failed to read latest stack preview index: {error}"
        ))),
    }
}

pub(super) fn load_latest_colors(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
) -> Result<LatestStackColorPreviews, AppError> {
    match std::fs::read(latest_color_path(
        ctx.catalog().stack_root.as_path(),
        project_id,
    )) {
        Ok(bytes) => {
            let latest: LatestStackColorPreviews =
                serde_json::from_slice(&bytes).map_err(|error| {
                    AppError::InternalError(format!("Invalid latest color preview index: {error}"))
                })?;
            if latest.database_id != ctx.catalog().id.as_str() || latest.project_id != project_id {
                return Err(AppError::NotFound);
            }
            Ok(current_latest_colors(latest))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(LatestStackColorPreviews {
                schema_version: 1,
                database_id: ctx.catalog().id.clone(),
                project_id,
                updated_unix_seconds: 0,
                jobs: Vec::new(),
            })
        }
        Err(error) => Err(AppError::InternalError(format!(
            "Failed to read latest color preview index: {error}"
        ))),
    }
}

pub(crate) fn retained_calibration_source(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
    job_id: &str,
    revision: &str,
) -> Result<Option<StackColorJob>, AppError> {
    Ok(load_latest_colors(ctx, project_id)?
        .jobs
        .into_iter()
        .find(|job| {
            job.database_id == ctx.catalog().id.as_str()
                && job.project_id == project_id
                && job.job_id == job_id
                && job.artifact_revision == revision
                && job.state == StackJobState::Completed
        }))
}

pub(crate) fn collect_sources(
    stack_root: &FsPath,
    latest: &LatestStackPreviews,
) -> BTreeMap<psf_stacking::ids::StackTarget, TargetSources> {
    let mut targets = BTreeMap::<psf_stacking::ids::StackTarget, TargetSources>::new();
    for entry in &latest.groups {
        if super::super::validate_job_id(&entry.job_id).is_err()
            || entry.group.state != super::super::StackGroupState::Ready
            || entry.group.output_channels != 1
        {
            continue;
        }
        if !super::super::fits_path(stack_root, &entry.job_id, entry.group.index).is_file() {
            continue;
        }
        let target = targets.entry(entry.group.target_id).or_default();
        target.target_name = entry.group.target_name.clone();
        let Some(role) = classify_filter(&entry.group.filter_name) else {
            target
                .unmapped_filters
                .push(entry.group.filter_name.clone());
            continue;
        };
        let source = StackColorSource {
            role,
            filter_name: entry.group.filter_name.clone(),
            label: match (&entry.wbpp, &entry.group.exposure_group) {
                // A channel split from a one-shot-color stack says
                // which filter's stack it came from.
                _ if entry.osc.is_some() => {
                    let from = entry
                        .osc
                        .as_ref()
                        .map_or("", |source| source.parent_filter_name.as_str());
                    match &entry.group.exposure_group {
                        Some(group) => {
                            format!("{} (from {from}, {})", entry.group.filter_name, group.label)
                        }
                        None => format!("{} (from {from})", entry.group.filter_name),
                    }
                }
                // Two masters of one filter differ only in sub-exposure,
                // so the label carries it where WBPP's file name did.
                (Some(wbpp), _) => match wbpp.exposure_seconds {
                    Some(seconds) => {
                        format!("{} (WBPP, {seconds} s)", entry.group.filter_name)
                    }
                    None => format!("{} (WBPP)", entry.group.filter_name),
                },
                (None, Some(group)) => format!("{} ({})", entry.group.filter_name, group.label),
                (None, None) => entry.group.filter_name.clone(),
            },
            exposure_group: entry.group.exposure_group.clone(),
            job_id: entry.job_id.clone(),
            group_index: entry.group.index,
            artifact_revision: entry.artifact_revision.clone(),
            accepted_frames: entry.group.accepted_frames,
            wbpp: entry.wbpp.is_some(),
            total_exposure_seconds: Some(entry.group.total_exposure_seconds),
            reference_image_id: entry.group.reference_image_id,
            sky_orientation: entry.group.sky_orientation.clone(),
            registration_transform: None,
        };
        match &entry.group.comet {
            // A stack made on a comet joins its channel's star stack; one
            // that has not recorded where the comet lies cannot.
            Some(comet) => {
                if let Some(stacked) = comet.stacked {
                    target.comets.push(comet::ColorCometStack {
                        source,
                        name: comet.name.clone(),
                        stacked,
                    });
                }
            }
            None => target.by_role.entry(role).or_default().push(source),
        }
    }
    for target in targets.values_mut() {
        target.unmapped_filters.sort();
        target.unmapped_filters.dedup();
        for candidates in target.by_role.values_mut() {
            candidates.sort_by(|left, right| {
                left.filter_name.cmp(&right.filter_name).then_with(|| {
                    left.exposure_group
                        .as_ref()
                        .map(|group| &group.key)
                        .cmp(&right.exposure_group.as_ref().map(|group| &group.key))
                })
            });
        }
    }
    targets
}

pub(super) fn availability(
    sources: &BTreeMap<psf_stacking::ids::StackTarget, TargetSources>,
) -> Vec<StackColorTargetAvailability> {
    sources
        .iter()
        .map(|(target_id, target)| {
            let mut available_roles = Vec::new();
            let mut ambiguous_roles = Vec::new();
            for (role, candidates) in &target.by_role {
                match candidates.as_slice() {
                    [source] => available_roles.push(StackColorAvailableRole {
                        role: *role,
                        filter_name: source.filter_name.clone(),
                    }),
                    _ => ambiguous_roles.push(*role),
                }
            }
            let present = target.by_role.keys().copied().collect::<HashSet<_>>();
            let rgb_available = [
                StackColorRole::Red,
                StackColorRole::Green,
                StackColorRole::Blue,
            ]
            .iter()
            .all(|role| present.contains(role));
            let lrgb_available = rgb_available && present.contains(&StackColorRole::Luminance);
            let has_ha_oiii =
                present.contains(&StackColorRole::Ha) && present.contains(&StackColorRole::Oiii);
            let narrowband_palettes = if has_ha_oiii {
                StackNarrowbandPalette::all(present.contains(&StackColorRole::Sii))
            } else {
                Vec::new()
            };
            StackColorTargetAvailability {
                target_id: *target_id,
                target_name: target.target_name.clone(),
                available_roles,
                source_candidates: target.by_role.values().flatten().cloned().collect(),
                ambiguous_roles,
                unmapped_filters: target.unmapped_filters.clone(),
                rgb_available,
                lrgb_available,
                narrowband_palettes,
                comet: target.comets.first().map(|comet| comet.name.clone()),
                comet_candidates: target.comets.clone(),
            }
        })
        .collect()
}

fn source_is_current(
    source: &StackColorSource,
    target_id: psf_stacking::ids::StackTarget,
    latest: &LatestStackPreviews,
) -> bool {
    latest.groups.iter().any(|entry| {
        entry.job_id == source.job_id
            && entry.artifact_revision == source.artifact_revision
            && entry.group.index == source.group_index
            && entry.group.target_id == target_id
            && entry.group.filter_name == source.filter_name
            && entry.group.exposure_group == source.exposure_group
            && classify_filter(&entry.group.filter_name) == Some(source.role)
    })
}

pub(super) fn validate_current_color_sources(
    job: &StackColorJob,
    latest: &LatestStackPreviews,
) -> Result<(), String> {
    if latest.database_id != job.database_id || latest.project_id != job.project_id {
        return Err("The color source project changed while the build was queued".into());
    }
    if !job
        .sources
        .iter()
        .chain(
            job.comet
                .iter()
                .flat_map(|comet| comet.stacks.iter().map(|stack| &stack.source)),
        )
        .all(|source| source_is_current(source, job.target_id, latest))
    {
        return Err("A selected channel stack changed while the color build was queued; refresh the channel selection and build again".into());
    }
    Ok(())
}

pub(super) fn color_artifacts_exist(stack_root: &FsPath, job_id: &str) -> bool {
    color_preview_path(stack_root, job_id).is_file()
        && color_original_preview_path(stack_root, job_id).is_file()
        && color_fits_path(stack_root, job_id).is_file()
}

/// Why a build's channel tools are out of date: it ran them after
/// registration, before they moved to each channel's own stack, or it ran
/// RC-Astro before rc-astro kept the rows in order, so a channel from a
/// stack without `ROWORDER = 'TOP-DOWN'` came back upside down. A build
/// without tools never is.
fn outdated_channel_tools(job: &StackColorJob) -> Option<&'static str> {
    let processing = job.processing.as_ref()?;
    let rc_astro = processing
        .input_rc_astro
        .values()
        .any(|config| !config.steps.is_empty());
    if !rc_astro && processing.input_deconvolutions.is_empty() {
        return None;
    }
    match job.channel_tools_version {
        COLOR_CHANNEL_TOOLS_VERSION => None,
        0 => Some("deconvolution and RC-Astro now run on each channel's own stack"),
        _ if rc_astro => Some("RC-Astro could return a channel upside down"),
        _ => None,
    }
}

/// Why the color catalog would mark `job` out of date, against its
/// project's latest stacks.
#[cfg(test)]
pub(crate) fn outdated_reason(
    ctx: &dyn StackCatalog,
    astrometry: &psf_guard_quality::astrometry::AstrometryContext,
    job: &StackColorJob,
) -> Result<Option<String>, AppError> {
    let latest = load_latest_stacks(ctx, job.project_id)?;
    color_job_outdated_reason(ctx, astrometry, job, &latest)
}

/// Empty files where a finished build leaves its preview and FITS, so a
/// test's job counts as built.
#[cfg(test)]
pub(crate) fn write_placeholder_artifacts(stack_root: &FsPath, job_id: &str) {
    for path in [
        color_preview_path(stack_root, job_id),
        color_original_preview_path(stack_root, job_id),
        color_fits_path(stack_root, job_id),
    ] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"").unwrap();
    }
}

pub(super) fn color_job_outdated_reason(
    ctx: &dyn StackCatalog,
    astrometry: &psf_guard_quality::astrometry::AstrometryContext,
    job: &StackColorJob,
    latest: &LatestStackPreviews,
) -> Result<Option<String>, AppError> {
    if (job.automatic_palette || job.stars == Some(narrowband::ColorStars::Automatic))
        && let Some(target) =
            collect_sources(ctx.catalog().stack_root.as_path(), latest).get(&job.target_id)
        && job.narrowband_resolution.as_ref().is_some_and(|resolved| {
            resolved.available_sources != narrowband::available_sources(target)
        })
    {
        return Ok(Some(
            "the channels available for the automatic palette or RGB stars changed".into(),
        ));
    }
    if job.cache_version != STACK_COLOR_CACHE_VERSION
        || job.stacking_version != SEIZA_STACKING_OUTPUT_VERSION
        || job.compose_version != SEIZA_COMPOSE_OUTPUT_VERSION
        || job.background_version != SEIZA_BACKGROUND_VERSION
        || (job
            .processing
            .as_ref()
            .is_some_and(|processing| !processing.input_deconvolutions.is_empty())
            && job.deconvolution_version != super::super::stretch::deconvolution_version())
    {
        return Ok(Some("the color processing version changed".into()));
    }
    if let Some(reason) = outdated_channel_tools(job) {
        return Ok(Some(reason.into()));
    }
    if !job.sources.iter().all(|source| {
        source_is_current(source, job.target_id, latest)
            && super::super::fits_path(
                ctx.catalog().stack_root.as_path(),
                &source.job_id,
                source.group_index,
            )
            .is_file()
    }) {
        return Ok(Some("one or more source channel stacks changed".into()));
    }
    if job
        .processing
        .as_ref()
        .is_some_and(|processing| processing.input_processing == ColorInputProcessing::Channels)
        && channel_card_processing(ctx.catalog().stack_root.as_path(), &job.sources)?
            != job.followed_channel_processing
    {
        return Ok(Some(
            "a channel card's deconvolution or RC-Astro steps changed".into(),
        ));
    }
    if job.processing.as_ref().is_some_and(|processing| {
        processing
            .background_extraction
            .as_ref()
            .is_some_and(|extraction| extraction.protect_catalog_emission)
    }) {
        let current = resolve_background_protection(ctx, &job.sources)?
            .into_iter()
            .map(|(role, protection)| (role, protection.summary))
            .collect::<BTreeMap<_, _>>();
        if current != job.resolved_background_protection {
            return Ok(Some("the plate-solve background protection changed".into()));
        }
    }
    if let (Some(basis), Some(settings)) = (
        job.color_calibration_basis.as_ref(),
        job.processing
            .as_ref()
            .and_then(|processing| processing.color_calibration)
            .or_else(|| narrowband::rgb_calibration_settings(job)),
    ) {
        let current = plan_color_calibration(ctx, astrometry, job.kind, &job.sources, settings);
        if &current.basis != basis {
            return Ok(Some(
                "the plate solve or Gaia colors for color calibration changed".into(),
            ));
        }
    }
    if !color_job_artifacts_exist(ctx.catalog().stack_root.as_path(), job) {
        return Ok(Some("a cached color artifact is missing".into()));
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
