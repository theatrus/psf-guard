//! Where a composition's files are and whether they exist, its manifest,
//! and the index of each target's latest color previews.

use super::super::{StackJobState, SEIZA_COMPOSE_OUTPUT_VERSION, SEIZA_STACKING_OUTPUT_VERSION};
use super::sources::{color_artifacts_exist, load_latest_colors};
use super::{
    emission, narrowband, LatestStackColorPreviews, StackColorJob, StackColorRcAstroResult,
    STACK_COLOR_CACHE_VERSION,
};
use crate::server::stack_preview::catalog::StackCatalog;
use psf_studio_core::color::StackColorRole;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path as FsPath, PathBuf};

pub(super) fn rc_astro_artifacts_exist(
    stack_root: &FsPath,
    ids: &BTreeMap<StackColorRole, String>,
    results: &BTreeMap<StackColorRole, StackColorRcAstroResult>,
) -> bool {
    ids.iter().all(|(role, id)| {
        super::super::validate_job_id(id).is_ok()
            && super::super::rc_astro::rc_astro_fits_path(stack_root, id).is_file()
            && results.get(role).is_some_and(|result| {
                !result.result.has_stars
                    || super::super::rc_astro::rc_astro_stars_path(stack_root, id).is_file()
            })
    })
}

pub(in crate::server::stack_preview) fn color_job_artifacts_exist(
    stack_root: &FsPath,
    job: &StackColorJob,
) -> bool {
    color_artifacts_exist(stack_root, &job.job_id)
        && narrowband::separation_artifacts_exist(stack_root, job.narrowband_resolution.as_ref())
        && emission::artifacts_exist(stack_root, job)
        && rc_astro_artifacts_exist(
            stack_root,
            &job.input_rc_astro_ids,
            &job.resolved_input_rc_astro,
        )
        && job.color_rc_astro_id.as_ref().is_none_or(|id| {
            super::super::validate_job_id(id).is_ok()
                && super::super::rc_astro::rc_astro_fits_path(stack_root, id).is_file()
        })
}

pub(super) fn persist_color_manifest(
    stack_root: &FsPath,
    job: &StackColorJob,
) -> Result<(), String> {
    write_json_atomic(&color_manifest_path(stack_root, &job.job_id), job)
}

pub(in crate::server::stack_preview) fn persist_latest_color(
    stack_root: &FsPath,
    job: &StackColorJob,
) -> Result<(), String> {
    super::super::with_index_lock(stack_root, || persist_latest_color_locked(stack_root, job))
}

fn persist_latest_color_locked(stack_root: &FsPath, job: &StackColorJob) -> Result<(), String> {
    let path = latest_color_path(stack_root, job.project_id);
    let mut latest = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<LatestStackColorPreviews>(&bytes).ok())
        .filter(|value| value.database_id == job.database_id && value.project_id == job.project_id)
        .map(current_latest_colors)
        .unwrap_or_else(|| LatestStackColorPreviews {
            schema_version: 1,
            database_id: job.database_id.clone(),
            project_id: job.project_id,
            updated_unix_seconds: 0,
            jobs: Vec::new(),
        });
    if let Some(existing) = latest.jobs.iter_mut().find(|existing| {
        existing.target_id == job.target_id
            && existing.kind == job.kind
            && existing.combination == job.combination
            && existing.palette == job.palette
            && existing.source_family_key == job.source_family_key
    }) {
        *existing = job.clone();
    } else {
        latest.jobs.push(job.clone());
    }
    latest.updated_unix_seconds = chrono::Utc::now().timestamp();
    write_json_atomic(&path, &latest)
}

pub(super) fn current_latest_colors(
    mut latest: LatestStackColorPreviews,
) -> LatestStackColorPreviews {
    latest.jobs.retain(|job| {
        job.cache_version == STACK_COLOR_CACHE_VERSION
            && job.stacking_version == SEIZA_STACKING_OUTPUT_VERSION
            && job.compose_version == SEIZA_COMPOSE_OUTPUT_VERSION
    });
    latest
}

pub(super) fn write_json_atomic(path: &FsPath, value: &impl Serialize) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "Color manifest path has no parent".to_string())?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!("{}.tmp", super::super::temporary_tag()));
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    std::fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, path).map_err(|error| error.to_string())
}

fn color_dir(stack_root: &FsPath, job_id: &str) -> PathBuf {
    crate::server::storage::stack_folder(stack_root, crate::server::storage::stack_kind::COLOR)
        .join(job_id)
}

pub(in crate::server::stack_preview) fn color_manifest_path(
    stack_root: &FsPath,
    job_id: &str,
) -> PathBuf {
    color_dir(stack_root, job_id).join("manifest.json")
}

pub(super) fn color_preview_path(stack_root: &FsPath, job_id: &str) -> PathBuf {
    color_dir(stack_root, job_id).join("preview.png")
}

pub(in crate::server::stack_preview) fn color_original_preview_path(
    stack_root: &FsPath,
    job_id: &str,
) -> PathBuf {
    color_dir(stack_root, job_id).join("preview-original.png")
}

pub(in crate::server::stack_preview) fn color_fits_path(
    stack_root: &FsPath,
    job_id: &str,
) -> PathBuf {
    color_dir(stack_root, job_id).join("color.fits")
}

pub(super) fn color_input_dir(stack_root: &FsPath, input_id: &str) -> PathBuf {
    crate::server::storage::stack_folder(
        stack_root,
        crate::server::storage::stack_kind::COLOR_INPUTS,
    )
    .join(input_id)
}

pub(super) fn color_input_manifest_path(stack_root: &FsPath, input_id: &str) -> PathBuf {
    color_input_dir(stack_root, input_id).join("manifest.json")
}

pub(super) fn color_input_fits_path(
    stack_root: &FsPath,
    input_id: &str,
    role: StackColorRole,
) -> PathBuf {
    color_input_dir(stack_root, input_id).join(format!("{}.fits", role_cache_name(role)))
}

pub(super) fn role_cache_name(role: StackColorRole) -> &'static str {
    match role {
        StackColorRole::Luminance => "luminance",
        StackColorRole::Red => "red",
        StackColorRole::Green => "green",
        StackColorRole::Blue => "blue",
        StackColorRole::Ha => "ha",
        StackColorRole::Oiii => "oiii",
        StackColorRole::Sii => "sii",
    }
}

pub(in crate::server::stack_preview) fn latest_color_rc_astro_ids(
    stack_root: &FsPath,
) -> Vec<String> {
    super::super::read_latest_indices::<LatestStackColorPreviews>(
        &crate::server::storage::stack_folder(
            stack_root,
            crate::server::storage::stack_kind::COLOR,
        ),
    )
    .into_iter()
    .flat_map(|latest| latest.jobs)
    .flat_map(|job| {
        job.input_rc_astro_ids
            .into_values()
            .chain(job.color_rc_astro_id)
            .chain(
                job.narrowband_resolution
                    .into_iter()
                    .flat_map(|resolved| resolved.rc_astro_ids),
            )
    })
    .collect()
}

/// The card preview of a target's newest finished color preview, when it has
/// one on disk.
pub(crate) fn target_color_picture(
    ctx: &dyn StackCatalog,
    project_id: i32,
    target_id: i32,
) -> Option<PathBuf> {
    load_latest_colors(ctx, project_id)
        .ok()?
        .jobs
        .into_iter()
        .filter(|job| job.target_id == target_id && job.state == StackJobState::Completed)
        .max_by_key(|job| job.created_unix_seconds)
        .map(|job| color_preview_path(ctx.stack_root(), &job.job_id))
        .filter(|path| path.is_file())
}

pub(super) fn latest_color_path(stack_root: &FsPath, project_id: i32) -> PathBuf {
    crate::server::storage::stack_folder(stack_root, crate::server::storage::stack_kind::COLOR)
        .join(format!("latest-project-{project_id}.json"))
}

#[cfg(test)]
mod tests;
