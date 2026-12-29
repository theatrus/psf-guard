//! A composition's prepared inputs on disk: reading a channel stack, and
//! caching the registered inputs whole.

use super::compose::validate_mono;
use super::storage::{
    color_input_fits_path, color_input_manifest_path, rc_astro_artifacts_exist, write_json_atomic,
};
use super::{emission, CachedColorInputs, StackColorSource, COLOR_INPUT_CACHE_VERSION};
use psf_studio_core::color::StackColorRole;
use seiza_stacking::{write_processed_image_fits_f32, FitsFrame, LinearImage};
use std::collections::BTreeMap;
use std::path::Path as FsPath;

pub(super) fn load_source_frame(
    stack_root: &FsPath,
    source: &StackColorSource,
) -> Result<FitsFrame, String> {
    let frame = psf_studio_core::image_io::open_linear_frame(super::super::fits_path(
        stack_root,
        &source.job_id,
        source.group_index,
    ))
    .map_err(|error| {
        format!(
            "Failed to read {} channel stack: {error}",
            source.role.label()
        )
    })?;
    validate_mono(&frame.image, source.role)?;
    Ok(frame)
}

/// The pixels of the largest channel stack, from the files' headers. A file
/// that cannot be read counts as none: loading it reports why.
pub(super) fn largest_source(stack_root: &FsPath, sources: &[StackColorSource]) -> usize {
    sources
        .iter()
        .filter_map(|source| {
            let path = super::super::fits_path(stack_root, &source.job_id, source.group_index);
            let (width, height, _) = crate::made_elsewhere::fits_size(&path)?;
            Some(width * height)
        })
        .max()
        .unwrap_or(0)
}

/// A composition's prepared inputs, when they are cached whole: the manifest
/// reads, matches this version, these roles and RC-Astro results, and every
/// channel's FITS is there. Reads no pixels.
pub(super) fn cached_color_inputs(
    stack_root: &FsPath,
    input_id: &str,
    sources: &[StackColorSource],
    rc_astro_ids: &BTreeMap<StackColorRole, String>,
) -> Option<CachedColorInputs> {
    let bytes = std::fs::read(color_input_manifest_path(stack_root, input_id)).ok()?;
    let manifest = serde_json::from_slice::<CachedColorInputs>(&bytes).ok()?;
    let roles = sources.iter().map(|source| source.role).collect::<Vec<_>>();
    if manifest.schema_version != COLOR_INPUT_CACHE_VERSION
        || manifest.input_id != input_id
        || manifest.roles != roles
        || !rc_astro_artifacts_exist(stack_root, rc_astro_ids, &manifest.resolved_rc_astro)
    {
        return None;
    }
    (roles
        .iter()
        .all(|role| color_input_fits_path(stack_root, input_id, *role).is_file())
        && (!manifest.raw_linear || emission::raw_artifacts_exist(stack_root, input_id, &roles)))
    .then_some(manifest)
}

pub(super) fn load_cached_color_input_manifest(
    stack_root: &FsPath,
    input_id: &str,
    reference_role: StackColorRole,
    sources: &[StackColorSource],
    rc_astro_ids: &BTreeMap<StackColorRole, String>,
) -> Option<(CachedColorInputs, FitsFrame)> {
    let manifest = cached_color_inputs(stack_root, input_id, sources, rc_astro_ids)?;
    let reference = psf_studio_core::image_io::open_linear_frame(color_input_fits_path(
        stack_root,
        input_id,
        reference_role,
    ))
    .ok()?;
    validate_mono(&reference.image, reference_role).ok()?;
    Some((manifest, reference))
}

pub(super) fn store_cached_color_inputs(
    stack_root: &FsPath,
    input_id: &str,
    sources: &[StackColorSource],
    images: &BTreeMap<StackColorRole, LinearImage>,
    reference_headers: &[(String, seiza_fits::HeaderValue)],
    manifest: &CachedColorInputs,
) -> Result<(), String> {
    for source in sources {
        let image = images
            .get(&source.role)
            .ok_or_else(|| format!("{} prepared image is missing", source.role.label()))?;
        let destination = color_input_fits_path(stack_root, input_id, source.role);
        let parent = destination
            .parent()
            .ok_or_else(|| "Color input FITS path has no parent".to_string())?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        let temporary =
            destination.with_extension(format!("{}.tmp.fits", super::super::temporary_tag()));
        write_processed_image_fits_f32(&temporary, image, reference_headers, &[])
            .map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, &destination).map_err(|error| error.to_string())?;
    }
    write_json_atomic(&color_input_manifest_path(stack_root, input_id), manifest)
}
