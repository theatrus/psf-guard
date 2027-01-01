//! What a composition's pixels depend on: the ids its job, its prepared
//! inputs and its channel tools are cached under.

use super::super::color_calibration::{ColorCalibrationPlan, StackColorCalibrationBasis};
use super::super::{SEIZA_COMPOSE_OUTPUT_VERSION, SEIZA_STACKING_OUTPUT_VERSION};
use super::calibrate::RGB_ROLES;
use super::storage::role_cache_name;
use super::{
    comet, StackBackgroundProtection, StackColorKind, StackColorProcessing, StackColorRequest,
    StackColorSource, StackNarrowbandPalette, COLOR_CHANNEL_TOOLS_VERSION,
    COLOR_INPUT_CACHE_VERSION, SEIZA_BACKGROUND_VERSION, STACK_COLOR_CACHE_VERSION,
};
use psf_guard_api::error::AppError;
use psf_stacking::ids::DatabaseId;
use psf_stacking::ids::{ProjectId, StackTarget};
use psf_studio_core::color::StackColorRole;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// `id` with a comet picture's join folded in: the comet stacks' revisions,
/// the moment the comets move to, and the star removals.
pub(super) fn comet_identity(
    id: &str,
    comet: &comet::ColorComet,
    plan: &comet::CometJoinPlan,
) -> String {
    let mut hash = Sha256::new();
    hash.update(id.as_bytes());
    hash.update(b"\0comet\0");
    hash.update(comet.name.as_bytes());
    hash.update(comet.julian_date.to_le_bytes());
    for stack in &comet.stacks {
        hash.update(stack.source.job_id.as_bytes());
        hash.update(stack.source.group_index.to_le_bytes());
        hash.update(stack.source.artifact_revision.as_bytes());
    }
    for chain in plan.identity() {
        hash.update(chain.as_bytes());
    }
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Everything a color job's pixels depend on: its cache identity.
pub(super) struct ColorJobIdentity<'a> {
    pub(super) database_id: &'a DatabaseId,
    pub(super) project_id: ProjectId,
    pub(super) request: &'a StackColorRequest,
    pub(super) label: &'a str,
    /// The prepared inputs' identity, when channel tools feed them.
    pub(super) channel_tools_input_id: Option<&'a str>,
    /// The RC-Astro result on the color channels, whose id also covers the
    /// CLI and model versions.
    pub(super) color_rc_astro_id: Option<&'a str>,
    pub(super) background_protection: &'a BTreeMap<StackColorRole, StackBackgroundProtection>,
    pub(super) color_calibration_basis: Option<&'a StackColorCalibrationBasis>,
    pub(super) sources: &'a [StackColorSource],
}

pub(super) fn color_job_id(identity: &ColorJobIdentity<'_>) -> Result<String, AppError> {
    let request = identity.request;
    let mut hasher = Sha256::new();
    hasher.update(identity.database_id.as_str().as_bytes());
    hasher.update(identity.project_id.to_le_bytes());
    hasher.update(request.target_id.to_le_bytes());
    hasher.update(identity.label.as_bytes());
    if let Some(combination) = request.combination {
        hasher.update(b"combined-color-v1");
        hasher.update(
            psf_guard_workers::remote_work::steps::identity_json(&combination)
                .map_err(|e| AppError::InternalError(e.to_string()))?,
        );
        // Empty for one scale, so those builds keep their ids.
        let emission = request
            .processing
            .as_ref()
            .and_then(|processing| processing.emission.as_ref());
        hasher.update(super::emission::by_color_identity(emission).as_bytes());
    }
    hasher.update(STACK_COLOR_CACHE_VERSION.to_le_bytes());
    hasher.update(SEIZA_STACKING_OUTPUT_VERSION.as_bytes());
    hasher.update(SEIZA_COMPOSE_OUTPUT_VERSION.as_bytes());
    hasher.update(SEIZA_BACKGROUND_VERSION.as_bytes());
    if request.automatic_palette || request.stars.is_some() {
        hasher.update(b"narrowband-stars-v1");
        hasher.update(
            psf_guard_workers::remote_work::steps::identity_json(&(
                request.automatic_palette,
                request.stars,
            ))
            .map_err(|error| AppError::InternalError(error.to_string()))?,
        );
    }
    // Only a build with tools adds these, so a build without them keeps its
    // id across the change to where tools run.
    if let Some(input_id) = identity.channel_tools_input_id {
        hasher.update(b"channel-tools");
        hasher.update(COLOR_CHANNEL_TOOLS_VERSION.to_le_bytes());
        hasher.update(input_id.as_bytes());
    }
    // A build whose red, green or blue loses its stars before calibration
    // measures its gains on the stacks as loaded, since this version.
    if identity.color_calibration_basis.is_some()
        && request.processing.as_ref().is_some_and(|processing| {
            processing
                .input_rc_astro
                .iter()
                .any(|(role, chain)| RGB_ROLES.contains(role) && chain.removes_stars())
        })
    {
        hasher.update(b"calibrated-before-star-removal-v1");
    }
    if let Some(id) = identity.color_rc_astro_id {
        hasher.update(b"color-rc-astro");
        hasher.update(id.as_bytes());
    }
    if request
        .processing
        .as_ref()
        .is_some_and(|processing| !processing.input_deconvolutions.is_empty())
    {
        hasher.update(super::super::stretch::deconvolution_version().as_bytes());
    }
    hasher.update(
        psf_guard_workers::remote_work::steps::identity_json(&request.crop).map_err(|error| {
            AppError::InternalError(format!("Failed to encode color crop mode: {error}"))
        })?,
    );
    // A build that follows the cards is a job of its own even when its tools
    // match a build's own settings: a finished job is reused as it stands,
    // and it records whether it follows the cards. The color inputs and
    // RC-Astro chains key on the tools alone, so switching only composes
    // again.
    hasher.update(
        psf_guard_workers::remote_work::steps::identity_json(&request.processing).map_err(
            |error| {
                AppError::InternalError(format!(
                    "Failed to encode color processing options: {error}"
                ))
            },
        )?,
    );
    hasher.update(
        psf_guard_workers::remote_work::steps::identity_json(identity.background_protection)
            .map_err(|error| {
                AppError::InternalError(format!("Failed to encode background protection: {error}"))
            })?,
    );
    hasher.update(
        psf_guard_workers::remote_work::steps::identity_json(&identity.color_calibration_basis)
            .map_err(|error| {
                AppError::InternalError(format!(
                    "Failed to encode color calibration basis: {error}"
                ))
            })?,
    );
    for source in identity.sources {
        hasher.update([source.role as u8]);
        hasher.update(source.filter_name.as_bytes());
        hasher.update(source.job_id.as_bytes());
        hasher.update(source.group_index.to_le_bytes());
        hasher.update(source.artifact_revision.as_bytes());
    }
    let mut job_id = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(&mut job_id, "{byte:02x}").expect("writing to a String cannot fail");
    }
    Ok(job_id)
}

pub(super) fn rgb_star_calibration_key(
    plan: Option<&ColorCalibrationPlan>,
) -> Result<String, AppError> {
    serde_json::to_string(&plan.map(|plan| (&plan.settings, &plan.basis)))
        .map_err(|error| AppError::InternalError(error.to_string()))
}

pub(super) fn source_family_key(sources: &[StackColorSource]) -> String {
    let wbpp = sources.iter().any(|source| source.wbpp);
    // Preserve the pre-grouping latest identity for legacy unsplit projects.
    if !wbpp && sources.iter().all(|source| source.exposure_group.is_none()) {
        return String::new();
    }
    let families = sources
        .iter()
        .map(|source| {
            (
                source.role,
                (
                    source.filter_name.as_str(),
                    source
                        .exposure_group
                        .as_ref()
                        .map(|group| group.key.as_str()),
                ),
            )
        })
        .collect::<BTreeMap<_, _>>();
    // A WBPP master and PSF Guard's stack of the same filter are different
    // families, so neither composite replaces the other. Keys without WBPP
    // channels stay as they were.
    let bytes = if wbpp {
        let origins = sources
            .iter()
            .map(|source| (source.role, source.wbpp))
            .collect::<BTreeMap<_, _>>();
        psf_guard_workers::remote_work::steps::identity_json(&("wbpp-origin", &families, &origins))
    } else {
        psf_guard_workers::remote_work::steps::identity_json(&families)
    }
    .expect("color source families are serializable");
    let mut key = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(&mut key, "{byte:02x}").expect("writing to a String cannot fail");
    }
    key
}

/// Each input's deconvolution and RC-Astro chain, under the ids its channel
/// card uses: the channel's own stack (`mono:{job}:{group}` at its
/// revision) and the settings. Neither background extraction, registration
/// nor another channel enters them, so a new frame in one channel reruns the
/// tools on that channel alone, and a card that ran the same settings has
/// done the work already.
#[derive(Debug, Default)]
pub(super) struct ChannelTools {
    pub(super) deconvolution_ids: BTreeMap<StackColorRole, String>,
    pub(super) rc_astro_chains: BTreeMap<StackColorRole, Vec<String>>,
}

pub(super) fn channel_tools(
    database_id: &DatabaseId,
    processing: &StackColorProcessing,
    sources: &[StackColorSource],
    schemas: &BTreeMap<StackColorRole, Vec<(String, seiza_stacking::ExternalToolSchema)>>,
) -> Result<ChannelTools, AppError> {
    let mut tools = ChannelTools::default();
    for source in sources {
        let key = super::super::stretch::mono_source_key(&source.job_id, source.group_index);
        let deconvolution_id = processing
            .input_deconvolutions
            .get(&source.role)
            .map(|config| {
                super::super::stretch::deconvolution_cache_id(
                    database_id,
                    &key,
                    &source.artifact_revision,
                    config,
                )
            })
            .transpose()?;
        if let Some(config) = processing
            .input_rc_astro
            .get(&source.role)
            .filter(|config| !config.steps.is_empty())
        {
            let schemas = schemas.get(&source.role).ok_or_else(|| {
                AppError::InternalError("RC-Astro input schemas are missing".into())
            })?;
            let chain = super::super::rc_astro::rc_astro_chain_ids(
                database_id,
                &key,
                &source.artifact_revision,
                config,
                schemas,
                deconvolution_id.as_deref(),
            )?;
            tools.rc_astro_chains.insert(source.role, chain);
        }
        if let Some(id) = deconvolution_id {
            tools.deconvolution_ids.insert(source.role, id);
        }
    }
    Ok(tools)
}

/// The id of each processed channel stack: its RC-Astro chain's last step,
/// which already names any deconvolution before it, or else its
/// deconvolution. Channels without tools are left out.
pub(super) fn processed_channel_ids(
    deconvolution_ids: &BTreeMap<StackColorRole, String>,
    rc_astro_chains: &BTreeMap<StackColorRole, Vec<String>>,
) -> BTreeMap<StackColorRole, String> {
    let mut ids = deconvolution_ids.clone();
    for (role, chain) in rc_astro_chains {
        if let Some(last) = chain.last() {
            ids.insert(*role, last.clone());
        }
    }
    ids
}

/// What a build's prepared inputs depend on. `processed_channels` names
/// each channel stack's tool results; a build without tools hashes nothing
/// for them, so it keeps its id.
pub(super) fn color_input_cache_id(
    database_id: &DatabaseId,
    project_id: ProjectId,
    target_id: StackTarget,
    processing: &StackColorProcessing,
    sources: &[StackColorSource],
    resolved_background_protection: &BTreeMap<StackColorRole, StackBackgroundProtection>,
    processed_channels: &BTreeMap<StackColorRole, String>,
) -> Result<String, AppError> {
    let mut hasher = Sha256::new();
    hasher.update(database_id.as_str().as_bytes());
    hasher.update(project_id.to_le_bytes());
    hasher.update(target_id.to_le_bytes());
    hasher.update(COLOR_INPUT_CACHE_VERSION.to_le_bytes());
    hasher.update(SEIZA_STACKING_OUTPUT_VERSION.as_bytes());
    if processing.background_extraction.is_some() {
        hasher.update(SEIZA_BACKGROUND_VERSION.as_bytes());
    }
    if !processing.input_deconvolutions.is_empty() {
        hasher.update(seiza_deconvolution::ALGORITHM_VERSION.to_le_bytes());
    }
    hasher.update(
        psf_guard_workers::remote_work::steps::identity_json(&(
            &processing.background_extraction,
            &processing.input_deconvolutions,
            resolved_background_protection,
        ))
        .map_err(|error| {
            AppError::InternalError(format!("Failed to encode color input processing: {error}"))
        })?,
    );
    for source in sources {
        hasher.update([source.role as u8]);
        hasher.update(source.filter_name.as_bytes());
        hasher.update(source.job_id.as_bytes());
        hasher.update(source.group_index.to_le_bytes());
        hasher.update(source.artifact_revision.as_bytes());
    }
    if !processed_channels.is_empty() {
        hasher.update(b"channel-tools");
        hasher.update(COLOR_CHANNEL_TOOLS_VERSION.to_le_bytes());
        hasher.update(
            psf_guard_workers::remote_work::steps::identity_json(processed_channels).map_err(
                |error| AppError::InternalError(format!("Failed to encode channel tools: {error}")),
            )?,
        );
    }
    if processing.emission.is_some() {
        hasher.update(b"aligned-linear-continuum-v1");
    }
    let mut id = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(&mut id, "{byte:02x}").expect("writing to a String cannot fail");
    }
    Ok(id)
}

/// The channels RC-Astro processes together, in the order they form its
/// three-channel image: the channels a composition colors with. LRGB leaves
/// luminance out. A palette without SII sends OIII twice, since the tools
/// take one channel or three; the second copy is dropped afterwards.
pub(super) fn color_channel_roles(
    kind: StackColorKind,
    palette: Option<StackNarrowbandPalette>,
) -> [StackColorRole; 3] {
    match kind {
        StackColorKind::Rgb | StackColorKind::Lrgb => RGB_ROLES,
        StackColorKind::Narrowband => [
            StackColorRole::Ha,
            StackColorRole::Oiii,
            if palette.is_some_and(|palette| palette.seiza().requires_sii()) {
                StackColorRole::Sii
            } else {
                StackColorRole::Oiii
            },
        ],
    }
}

/// The cache ids of the RC-Astro chain on the color channels: one per
/// step, keyed on the prepared inputs it reads, so a change to calibration,
/// a stretch or the crop reuses the result.
pub(super) fn color_rc_astro_chain_ids(
    database_id: &DatabaseId,
    input_id: &str,
    roles: [StackColorRole; 3],
    config: &super::super::rc_astro::RcAstroProcessing,
    schemas: &[(String, seiza_stacking::ExternalToolSchema)],
) -> Result<Vec<String>, AppError> {
    super::super::rc_astro::rc_astro_chain_ids(
        database_id,
        // The chain reads the combined color channels, which Seiza's color
        // composition makes.
        &format!("color-channels:{input_id}:{SEIZA_COMPOSE_OUTPUT_VERSION}"),
        &roles.map(role_cache_name).join(","),
        config,
        schemas,
        None,
    )
}

#[cfg(test)]
mod tests;
