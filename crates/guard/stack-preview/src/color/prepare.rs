//! Preparing a composition from its request: checking the request, choosing
//! the channel stacks, and resolving its processing before it is queued.

use super::super::color_calibration::{ColorCalibrationPlan, StackColorCalibration};
use super::super::{
    color_calibration, StackJobState, SEIZA_COMPOSE_OUTPUT_VERSION, SEIZA_STACKING_OUTPUT_VERSION,
};
use super::identity::{
    channel_tools, color_channel_roles, color_input_cache_id, color_job_id,
    color_rc_astro_chain_ids, comet_identity, processed_channel_ids, rgb_star_calibration_key,
    source_family_key, ChannelTools, ColorJobIdentity,
};
use super::progress::color_progress;
use super::sources::{collect_sources, load_latest_stacks};
use super::{
    comet, emission, narrowband, ColorInputProcessing, ColorRcAstroPlan, FollowedChannelProcessing,
    PreparedColorJob, ResolvedBackgroundProtection, StackBackgroundProtection, StackColorJob,
    StackColorKind, StackColorProcessing, StackColorProgressPhase, StackColorRequest,
    StackColorSource, StackNarrowbandPalette, TargetSources, COLOR_CHANNEL_TOOLS_VERSION,
    SEIZA_BACKGROUND_VERSION, STACK_COLOR_CACHE_VERSION,
};
use crate::catalog::StackCatalog;
use crate::host::StackHost;
use psf_guard_api::error::AppError;
use psf_stacking::ids::DatabaseId;
use psf_stacking::ids::{ImageId, ProjectId};
use psf_studio_core::color::StackColorRole;
use seiza_background::ProtectedRegion;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path as FsPath;

/// Refuses continuum subtraction by color, which PSF Studio alone runs.
pub(crate) fn one_scale_for_each_line(
    config: &psf_studio_core::color::EmissionProcessing,
) -> Result<(), String> {
    if config.color.is_none() {
        return Ok(());
    }
    Err("PSF Guard subtracts continuum at one scale for each line. Choose One scale under Method in PSF Studio, or keep the picture in PSF Studio".into())
}

pub(super) fn validate_request(request: &StackColorRequest) -> Result<(), AppError> {
    if let Some(recipe) = request.combination {
        let config = request
            .processing
            .as_ref()
            .and_then(|p| p.emission.as_ref())
            .ok_or_else(|| {
                AppError::BadRequest("Combined previews require emission settings".into())
            })?;
        config.validate().map_err(AppError::BadRequest)?;
        one_scale_for_each_line(config).map_err(AppError::BadRequest)?;
        if matches!(
            (recipe, request.kind),
            (
                emission::CombinedColorRecipe::Emission,
                StackColorKind::Narrowband
            ) | (
                emission::CombinedColorRecipe::BroadbandStructure,
                StackColorKind::Rgb | StackColorKind::Lrgb
            )
        ) {
            return Err(AppError::BadRequest(
                "Choose RGB/LRGB for emission or a narrowband palette for broadband structure"
                    .into(),
            ));
        }
        if recipe == emission::CombinedColorRecipe::BroadbandStructure
            && !matches!(
                request.stars,
                Some(
                    narrowband::ColorStars::Automatic
                        | narrowband::ColorStars::Rgb
                        | narrowband::ColorStars::None
                )
            )
        {
            return Err(AppError::BadRequest(
                "Combined broadband structure uses RGB stars or no stars".into(),
            ));
        }
    } else if request
        .processing
        .as_ref()
        .is_some_and(|p| p.emission.is_some())
    {
        return Err(AppError::BadRequest(
            "Choose a combined recipe to apply emission settings".into(),
        ));
    }
    if request.kind != StackColorKind::Narrowband
        && (request.automatic_palette || request.stars.is_some())
    {
        return Err(AppError::BadRequest(
            "Automatic narrowband palettes and star sources apply only to narrowband previews"
                .into(),
        ));
    }
    match (request.kind, request.palette) {
        (StackColorKind::Rgb | StackColorKind::Lrgb, Some(_)) => Err(AppError::BadRequest(
            "RGB and LRGB color previews do not take a narrowband palette".into(),
        )),
        (StackColorKind::Narrowband, None) => Err(AppError::BadRequest(
            "Narrowband color previews require a palette".into(),
        )),
        _ => {
            let mut required = emission::required(request);
            if request.automatic_palette {
                required.push(StackColorRole::Sii);
            }
            if matches!(
                request.stars,
                Some(narrowband::ColorStars::Automatic | narrowband::ColorStars::Rgb)
            ) {
                required.extend([
                    StackColorRole::Red,
                    StackColorRole::Green,
                    StackColorRole::Blue,
                ]);
            }
            if let Some(role) = request
                .input_sources
                .keys()
                .find(|role| !required.contains(role))
            {
                return Err(AppError::BadRequest(format!(
                    "{} is not an input to {}",
                    role.label(),
                    composition_label(request.kind, request.palette)
                )));
            }
            let Some(processing) = &request.processing else {
                return Ok(());
            };
            if let Some(config) = &processing.narrowband {
                config.validate().map_err(AppError::BadRequest)?;
            }
            if let Some(role) = processing
                .input_stretches
                .keys()
                .find(|role| !required.contains(role))
            {
                return Err(AppError::BadRequest(format!(
                    "{} is not an input to {}",
                    role.label(),
                    composition_label(request.kind, request.palette)
                )));
            }
            if let Some(calibration) = &processing.color_calibration {
                calibration.validate().map_err(AppError::BadRequest)?;
            }
            if let Some(extraction) = &processing.background_extraction {
                if !extraction.config.protected_regions.is_empty() {
                    return Err(AppError::BadRequest(
                        "Background protected regions come from fresh plate solves and cannot be supplied by the client"
                            .into(),
                    ));
                }
                if !extraction.strength.is_finite() || !(0.0..=1.0).contains(&extraction.strength) {
                    return Err(AppError::BadRequest(
                        "Background correction strength must be between 0 and 1".into(),
                    ));
                }
                extraction.config.validate().map_err(|error| {
                    AppError::BadRequest(format!("Invalid background settings: {error}"))
                })?;
            }
            if let Some(error) = processing
                .input_deconvolutions
                .values()
                .find_map(|request| request.validate().err())
            {
                return Err(AppError::BadRequest(error.to_string()));
            }
            if let Some(role) = processing
                .input_deconvolutions
                .keys()
                .find(|role| !required.contains(role))
            {
                return Err(AppError::BadRequest(format!(
                    "{} is not an input to {}",
                    role.label(),
                    composition_label(request.kind, request.palette)
                )));
            }
            for (role, config) in &processing.input_rc_astro {
                if !required.contains(role) {
                    return Err(AppError::BadRequest(format!(
                        "{} is not an input to {}",
                        role.label(),
                        composition_label(request.kind, request.palette)
                    )));
                }
                config.validate().map_err(AppError::BadRequest)?;
            }
            if let Some(config) = &processing.color_rc_astro {
                config.validate().map_err(AppError::BadRequest)?;
                if config.removes_stars() {
                    return Err(AppError::BadRequest(
                        "Star removal runs on channel stacks, not on the color channels together"
                            .into(),
                    ));
                }
            }
            if processing.input_stretches.values().flatten().any(|stage| {
                stage.color_strategy == seiza_stretch::ColorStrategy::LuminancePreserving
            }) {
                return Err(AppError::BadRequest(
                    "A mono input stretch cannot use luminance-preserving color".into(),
                ));
            }
            let stage_count = processing
                .input_stretches
                .values()
                .map(Vec::len)
                .sum::<usize>()
                + processing.output_stretches.len();
            if stage_count > 64 {
                return Err(AppError::BadRequest(
                    "A color processing stack may contain at most 64 total stages".into(),
                ));
            }
            Ok(())
        }
    }
}

/// Why an input's RC-Astro steps cannot run. Steps taken from a channel
/// card were not set in this build, so the message says which card's.
fn refused_rc_astro_steps(role: StackColorRole, follows_cards: bool, error: String) -> AppError {
    AppError::BadRequest(if follows_cards {
        format!(
            "The {} channel card's RC-Astro steps cannot run: {error}",
            role.label()
        )
    } else {
        error
    })
}

pub(crate) fn prepare_color_job_with_mosaic_solve<S: StackHost>(
    state: &S,
    ctx: &dyn StackCatalog,
    project_id: ProjectId,
    request: &StackColorRequest,
    priority: psf_stacking::concurrency::Priority,
) -> Result<PreparedColorJob, AppError> {
    let prepared = prepare_color_job(
        ctx,
        state.astrometry(),
        state.workers(),
        project_id,
        request,
    )?;
    let calibration = prepared.color_calibration.as_ref().or_else(|| {
        prepared
            .stars_plan
            .as_ref()
            .and_then(|plan| plan.calibration.as_ref())
    });
    if !calibration.is_some_and(|plan| {
        plan.settings.enabled && plan.basis.mosaic_canvas && plan.basis.catalog.is_some()
    }) {
        return Ok(prepared);
    }
    let Some(reference) = prepared
        .public
        .sources
        .iter()
        .find(|source| source.role == reference_role(prepared.public.kind))
    else {
        return Ok(prepared);
    };
    let path = super::super::fits_path(
        ctx.catalog().stack_root.as_path(),
        &reference.job_id,
        reference.group_index,
    );
    match super::super::canvas_astrometry::ensure_in_job(state, &path, priority) {
        Ok(true) => prepare_color_job(
            ctx,
            state.astrometry(),
            state.workers(),
            project_id,
            request,
        ),
        Ok(false) => Ok(prepared),
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "Could not prepare mosaic astrometry for color calibration");
            Ok(prepared)
        }
    }
}

pub(crate) fn prepare_color_job(
    ctx: &dyn StackCatalog,
    astrometry: &psf_guard_quality::astrometry::AstrometryContext,
    workers: &psf_guard_workers::workers::Workers,
    project_id: ProjectId,
    request: &StackColorRequest,
) -> Result<PreparedColorJob, AppError> {
    let mut request = request.clone();
    let latest = load_latest_stacks(ctx, project_id)?;
    let targets = collect_sources(ctx.catalog().stack_root.as_path(), &latest);
    let target = targets.get(&request.target_id).ok_or_else(|| {
        AppError::BadRequest("No completed channel stacks are available for that target".into())
    })?;
    let (sources, narrowband_resolution, separation) =
        narrowband::resolve(workers, target, &mut request)?;
    // Following the cards needs the stacks chosen first: each input takes
    // what its card applied to that exact stack revision.
    let mut followed_channel_processing = BTreeMap::new();
    if let Some(processing) = &mut request.processing
        && processing.input_processing == ColorInputProcessing::Channels
    {
        followed_channel_processing =
            channel_card_processing(ctx.catalog().stack_root.as_path(), &sources)?;
        follow_channel_cards(processing, &followed_channel_processing);
    }
    if request.kind == StackColorKind::Narrowband
        && (request.stars.is_some() || request.combination.is_some())
        && let Some(processing) = &mut request.processing
    {
        narrowband::defer_channel_star_removal(processing);
    }
    let (comet, comet_join) = if request.comet {
        if request.stars.is_some() || request.combination.is_some() {
            return Err(AppError::BadRequest(
                "A comet picture takes its stars from the channels' star stacks; it cannot replace them or combine emission.".into(),
            ));
        }
        if request.processing.as_ref().is_some_and(|processing| {
            !processing.input_deconvolutions.is_empty()
                || processing
                    .input_rc_astro
                    .values()
                    .any(|config| !config.steps.is_empty())
        }) {
            return Err(AppError::BadRequest(
                "A comet picture runs no deconvolution or RC-Astro on each channel: it removes each channel's stars itself. Turn those off, or use RC-Astro on the color channels together.".into(),
            ));
        }
        let (comet, plan) = comet::plan(
            &ctx.catalog().id,
            workers,
            target,
            &sources,
            reference_role(request.kind),
        )?;
        (Some(comet), Some(plan))
    } else {
        (None, None)
    };
    if request.combination == Some(emission::CombinedColorRecipe::Emission)
        && let Some(processing) = &request.processing
    {
        emission::validate_natural_star_removal(processing)?;
    }
    let rgb_branch = narrowband_resolution.as_ref().is_some_and(|resolved| {
        resolved.stars == narrowband::ColorStars::Rgb
            || request.combination == Some(emission::CombinedColorRecipe::BroadbandStructure)
    });
    let mut rc_astro_schemas = BTreeMap::new();
    if let Some(processing) = &mut request.processing {
        resolve_color_calibration(request.kind, rgb_branch, processing);
        let follows_cards = processing.input_processing == ColorInputProcessing::Channels;
        for (role, config) in &mut processing.input_rc_astro {
            let refused = |error| refused_rc_astro_steps(*role, follows_cards, error);
            let schemas = super::super::rc_astro::schemas_for(workers, config)
                .map_err(|unavailable| refused(unavailable.message))?;
            *config = super::super::rc_astro::normalize_against_schemas(config, &schemas)
                .map_err(refused)?;
            rc_astro_schemas.insert(*role, schemas);
        }
    }
    let mut color_rc_astro_schemas = Vec::new();
    if let Some(config) = request
        .processing
        .as_mut()
        .and_then(|processing| processing.color_rc_astro.as_mut())
    {
        let refused = |error| {
            AppError::BadRequest(format!(
                "RC-Astro on the color channels cannot run: {error}"
            ))
        };
        color_rc_astro_schemas = super::super::rc_astro::schemas_for(workers, config)
            .map_err(|unavailable| refused(unavailable.message))?;
        *config =
            super::super::rc_astro::normalize_against_schemas(config, &color_rc_astro_schemas)
                .map_err(refused)?;
    }
    let mut source_family_key = source_family_key(&sources);
    if comet.is_some() {
        source_family_key.push_str("|comet");
    }
    let color_calibration = request
        .processing
        .as_ref()
        .and_then(|processing| processing.color_calibration)
        .filter(|settings| settings.enabled && request.kind != StackColorKind::Narrowband)
        .map(|settings| plan_color_calibration(ctx, astrometry, request.kind, &sources, settings));
    let color_calibration_basis = color_calibration.as_ref().map(|plan| plan.basis.clone());

    let resolved_background_protection = if request.processing.as_ref().is_some_and(|processing| {
        processing
            .background_extraction
            .as_ref()
            .is_some_and(|extraction| extraction.protect_catalog_emission)
    }) {
        resolve_background_protection(ctx, &sources)?
    } else {
        BTreeMap::new()
    };
    let mut background_regions = BTreeMap::new();
    let mut background_protection_summary = BTreeMap::new();
    for (role, protection) in resolved_background_protection {
        background_regions.insert(role, protection.regions);
        background_protection_summary.insert(role, protection.summary);
    }
    let mut label = emission::label(&request);
    if let Some(comet) = &comet {
        label.push_str(&format!(" · {} over the stars", comet.name));
    }
    // Each input's tools run on its channel's own stack, under the ids its
    // channel card uses, so one run serves the card and every build.
    let ChannelTools {
        deconvolution_ids,
        rc_astro_chains,
    } = request
        .processing
        .as_ref()
        .map(|processing| channel_tools(&ctx.catalog().id, processing, &sources, &rc_astro_schemas))
        .transpose()?
        .unwrap_or_default();
    let processed_channels = processed_channel_ids(&deconvolution_ids, &rc_astro_chains);
    let linear_input_id = request
        .processing
        .as_ref()
        .map(|processing| {
            color_input_cache_id(
                &ctx.catalog().id,
                project_id,
                request.target_id,
                processing,
                &sources,
                &background_protection_summary,
                &processed_channels,
            )
        })
        .transpose()?
        // Joined channels are other pixels than their star stacks.
        .map(|input_id| match (&comet, &comet_join) {
            (Some(comet), Some(plan)) => comet_identity(&input_id, comet, plan),
            _ => input_id,
        });
    let clipping_id = request
        .combination
        .map(|_| emission::clipping_cache_revision(ctx.catalog().stack_root.as_path(), &sources));
    // A mapped residual changes the pixels supplied to color tools and SXT.
    // RGB star preparation remains independent of this nebula branch.
    let mapped_input_id = (request.combination
        == Some(emission::CombinedColorRecipe::BroadbandStructure))
    .then(|| {
        emission::mapped_input_identity(
            linear_input_id.as_deref().unwrap_or_default(),
            clipping_id.as_deref().unwrap_or_default(),
            request
                .processing
                .as_ref()
                .and_then(|p| p.emission.as_ref()),
        )
    })
    .transpose()?;
    let nebula_cache_input = mapped_input_id.as_deref().or(linear_input_id.as_deref());
    let color_rc_astro = match (
        request
            .processing
            .as_ref()
            .and_then(|processing| processing.color_rc_astro.as_ref()),
        nebula_cache_input,
    ) {
        (Some(config), Some(input_id)) => ColorRcAstroPlan {
            chain: color_rc_astro_chain_ids(
                &ctx.catalog().id,
                input_id,
                color_channel_roles(request.kind, request.palette),
                config,
                &color_rc_astro_schemas,
            )?,
            schemas: color_rc_astro_schemas,
        },
        _ => ColorRcAstroPlan::default(),
    };
    let stars_plan = separation
        .map(|(config, rgb_config, schemas)| {
            let input_id = linear_input_id.as_deref().ok_or_else(|| {
                AppError::BadRequest("RGB stars require a processing stack".into())
            })?;
            let calibration = narrowband_resolution
                .as_ref()
                .filter(|resolved| {
                    resolved.stars == narrowband::ColorStars::Rgb
                        || request.combination
                            == Some(emission::CombinedColorRecipe::BroadbandStructure)
                })
                .map(|_| {
                    plan_color_calibration(
                        ctx,
                        astrometry,
                        StackColorKind::Narrowband,
                        &sources,
                        request
                            .processing
                            .as_ref()
                            .and_then(|p| p.color_calibration)
                            .unwrap_or_default(),
                    )
                });
            let calibration_key = rgb_star_calibration_key(calibration.as_ref())?;
            let nebula_input = serde_json::to_string(&(
                nebula_cache_input.unwrap_or(input_id),
                &color_rc_astro.chain,
            ))
            .map_err(|error| AppError::InternalError(error.to_string()))?;
            let nebula_chain = super::super::rc_astro::rc_astro_chain_ids(
                &ctx.catalog().id,
                &format!("narrowband-stars:{nebula_input}"),
                &nebula_input,
                &config,
                &schemas,
                None,
            )?;
            let rgb_preparation = if calibration.is_some() {
                request
                    .processing
                    .as_ref()
                    .and_then(|p| p.narrowband.as_ref())
                    .and_then(|p| p.rgb_star_processing.as_ref())
                    .map(|config| {
                        let schemas = super::super::rc_astro::schemas_for(workers, config)
                            .map_err(|error| {
                                AppError::BadRequest(format!(
                                    "RGB star processing cannot run: {error}"
                                ))
                            })?;
                        let config =
                            super::super::rc_astro::normalize_against_schemas(config, &schemas)
                                .map_err(AppError::BadRequest)?;
                        let chain = super::super::rc_astro::rc_astro_chain_ids(
                            &ctx.catalog().id,
                            &format!("rgb-star-preparation:{input_id}"),
                            input_id,
                            &config,
                            &schemas,
                            None,
                        )?;
                        Ok::<_, AppError>(narrowband::RgbStarPreparation {
                            config,
                            schemas,
                            chain,
                        })
                    })
                    .transpose()?
            } else {
                None
            };
            let rgb_input = match &rgb_preparation {
                Some(preparation) => format!("{input_id}:{}", preparation.chain.join(":")),
                None => input_id.to_string(),
            };
            let rgb_chain = if calibration.is_some() {
                super::super::rc_astro::rc_astro_chain_ids(
                    &ctx.catalog().id,
                    // The chain reads the calibrated color picture, which
                    // Seiza's color composition makes.
                    &format!(
                        "rgb-stars:{rgb_input}:{calibration_key}:{SEIZA_COMPOSE_OUTPUT_VERSION}"
                    ),
                    &rgb_input,
                    &rgb_config,
                    &schemas,
                    None,
                )?
            } else {
                Vec::new()
            };
            Ok::<_, AppError>(narrowband::StarsPlan {
                rgb_config: Some(rgb_config),
                config,
                schemas,
                nebula_chain,
                rgb_chain,
                calibration,
                rgb_preparation,
            })
        })
        .transpose()?;
    let color_calibration_basis = color_calibration_basis.or_else(|| {
        stars_plan
            .as_ref()
            .and_then(|plan| plan.calibration.as_ref())
            .map(|plan| plan.basis.clone())
    });
    let mut narrowband_resolution = narrowband_resolution;
    if let (Some(plan), Some(resolution)) = (&stars_plan, &mut narrowband_resolution) {
        resolution.rc_astro_ids = plan
            .nebula_chain
            .iter()
            .chain(
                plan.rgb_preparation
                    .iter()
                    .flat_map(|preparation| &preparation.chain),
            )
            .chain(&plan.rgb_chain)
            .cloned()
            .collect();
    }
    let base_job_id = color_job_id(&ColorJobIdentity {
        database_id: &ctx.catalog().id,
        project_id,
        request: &request,
        label: &label,
        channel_tools_input_id: (!processed_channels.is_empty()).then(|| {
            linear_input_id
                .as_deref()
                .expect("channel tools require processed inputs")
        }),
        color_rc_astro_id: color_rc_astro.chain.last().map(String::as_str),
        background_protection: &background_protection_summary,
        color_calibration_basis: color_calibration_basis.as_ref(),
        sources: &sources,
    })?;
    let job_id = if request.automatic_palette || request.stars.is_some() {
        let mut hash = Sha256::new();
        hash.update(base_job_id.as_bytes());
        hash.update(
            psf_guard_workers::remote_work::steps::identity_json(
                &stars_plan
                    .as_ref()
                    .map(|plan| (&plan.nebula_chain, &plan.rgb_chain)),
            )
            .map_err(|error| AppError::InternalError(error.to_string()))?,
        );
        if request.automatic_palette || request.stars == Some(narrowband::ColorStars::Automatic) {
            hash.update(narrowband::available_sources(target).as_bytes());
        }
        hash.finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    } else {
        base_job_id
    };
    let job_id = match (&comet, &comet_join) {
        (Some(comet), Some(plan)) => comet_identity(&job_id, comet, plan),
        _ => job_id,
    };
    let job_id = if let Some(clipping_id) = clipping_id {
        let mut hash = Sha256::new();
        hash.update(job_id.as_bytes());
        hash.update(clipping_id.as_bytes());
        hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
    } else {
        job_id
    };
    let artifact_revision = super::super::new_artifact_revision();
    let total_channels = sources.len();
    let mut progress = color_progress(total_channels, request.processing.as_ref());
    if stars_plan.is_some()
        && let Some(phase) = progress
            .phases
            .iter_mut()
            .find(|phase| phase.phase == StackColorProgressPhase::SeparatingStars)
    {
        phase.total_units = 2 + stars_plan
            .as_ref()
            .and_then(|p| p.rgb_preparation.as_ref())
            .map_or(0, |p| p.config.steps.len());
    }
    if let Some(plan) = &comet_join
        && let Some(phase) = progress
            .phases
            .iter_mut()
            .find(|phase| phase.phase == StackColorProgressPhase::JoiningComet)
    {
        phase.total_units = plan.units();
        progress.total_units += phase.total_units;
    }
    Ok(PreparedColorJob {
        stars_plan,
        comet_join,
        public: StackColorJob {
            comet,
            automatic_palette: request.automatic_palette,
            stars: request.stars,
            narrowband_resolution,
            narrowband_balance: None,
            continuum: Vec::new(),
            automatic: false,
            schema_version: 1,
            job_id: job_id.clone(),
            database_id: ctx.catalog().id.clone(),
            project_id,
            target_id: request.target_id,
            target_name: target.target_name.clone(),
            kind: request.kind,
            combination: request.combination,
            palette: request.palette,
            label,
            source_family_key,
            state: StackJobState::Queued,
            phase: "Waiting for color processor".into(),
            processed_channels: 0,
            total_channels,
            progress,
            created_unix_seconds: chrono::Utc::now().timestamp(),
            artifact_revision: artifact_revision.clone(),
            cache_version: STACK_COLOR_CACHE_VERSION,
            stacking_version: SEIZA_STACKING_OUTPUT_VERSION.into(),
            compose_version: SEIZA_COMPOSE_OUTPUT_VERSION.into(),
            background_version: SEIZA_BACKGROUND_VERSION.into(),
            deconvolution_version: request
                .processing
                .as_ref()
                .filter(|processing| !processing.input_deconvolutions.is_empty())
                .map(|_| super::super::stretch::deconvolution_version())
                .unwrap_or_default(),
            linear_input_id,
            sources,
            crop: request.crop,
            crop_report: None,
            processing: request.processing.clone(),
            resolved_input_stretches: BTreeMap::new(),
            resolved_input_deconvolutions: BTreeMap::new(),
            resolved_input_rc_astro: BTreeMap::new(),
            input_rc_astro_ids: rc_astro_chains
                .iter()
                .filter_map(|(role, chain)| chain.last().map(|id| (*role, id.clone())))
                .collect(),
            input_deconvolution_ids: deconvolution_ids,
            channel_tools_version: if processed_channels.is_empty() {
                0
            } else {
                COLOR_CHANNEL_TOOLS_VERSION
            },
            followed_channel_processing,
            color_rc_astro_id: color_rc_astro.chain.last().cloned(),
            resolved_color_rc_astro: None,
            resolved_output_stretches: Vec::new(),
            resolved_backgrounds: BTreeMap::new(),
            resolved_background_protection: background_protection_summary,
            background_protection_fallbacks: BTreeMap::new(),
            color_calibration_basis,
            color_calibration: None,
            preview_url: format!(
                "/api/db/{}/stack-previews/color/{job_id}/preview?v={artifact_revision}",
                ctx.catalog().id.as_str()
            ),
            fits_url: format!(
                "/api/db/{}/stack-previews/color/{job_id}/fits?v={artifact_revision}",
                ctx.catalog().id.as_str()
            ),
            error: None,
            outdated: false,
            outdated_reason: None,
            preparing: None,
            replaced_by: Vec::new(),
        },
        stack_root: ctx.catalog().stack_root.clone(),
        background_regions,
        rc_astro_schemas,
        rc_astro_chains,
        color_rc_astro,
        color_calibration,
    })
}

/// Plan calibration onto the reference channel's grid, which every other
/// channel is registered to: its acquired reference frame's pixel solve,
/// or its generated mosaic canvas's pixel solve, and the stack's sky layout.
pub(super) fn plan_color_calibration(
    ctx: &dyn StackCatalog,
    astrometry: &psf_guard_quality::astrometry::AstrometryContext,
    kind: StackColorKind,
    sources: &[StackColorSource],
    settings: StackColorCalibration,
) -> ColorCalibrationPlan {
    let reference = sources
        .iter()
        .find(|source| source.role == reference_role(kind));
    let reference_image_id = reference.and_then(|source| source.reference_image_id);
    let mosaic = super::super::canvas_astrometry::is_mosaic(
        reference.and_then(|source| source.sky_orientation.as_ref()),
    );
    let canvas_path = reference.map(|source| {
        super::super::fits_path(
            ctx.catalog().stack_root.as_path(),
            &source.job_id,
            source.group_index,
        )
    });
    let solution = if mosaic {
        canvas_path
            .as_deref()
            .and_then(super::super::canvas_astrometry::solution)
    } else {
        reference_image_id
            .and_then(|image_id| {
                ctx.astrometry_evidence().evidence_for_source(
                    ctx.catalog().cache_dir_path.as_path(),
                    image_id,
                    None,
                )
            })
            .and_then(|analysis| analysis.solution)
    };
    // An automatic sensor is the reference frame's camera's.
    let settings = if settings.sensor == psf_studio_core::calibration::CalibrationSensor::Auto {
        settings.for_camera(
            reference_image_id
                .and_then(|image_id| reference_camera(ctx, image_id))
                .as_deref(),
        )
    } else {
        settings
    };
    let mut plan = color_calibration::plan(
        settings,
        reference_image_id,
        reference.and_then(|source| source.sky_orientation.as_ref()),
        solution.as_ref(),
        astrometry.gaia_photometry_signature(),
        &astrometry.catalog_source(),
    );
    if mosaic && solution.is_none() && plan.basis.catalog.is_some() {
        plan.basis.mosaic_retry_fingerprint = Some(astrometry.solve_retry_fingerprint());
    }
    if mosaic
        && let Err(skip) = &mut plan.placement
        && skip.reason == color_calibration::StackColorCalibrationSkipReason::NoMosaicSolve
        && let Some(error) = canvas_path
            .as_deref()
            .and_then(super::super::canvas_astrometry::failure)
    {
        skip.detail = format!("The mosaic canvas could not be plate solved: {error}");
    }
    plan
}

/// The camera a frame's FITS file names, read once per frame: the plan is
/// made again each time a card checks whether it is out of date.
pub(crate) fn reference_camera(ctx: &dyn StackCatalog, image_id: ImageId) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    /// Each frame's camera, by database and frame.
    type Cameras = HashMap<(DatabaseId, ImageId), Option<String>>;
    static CAMERAS: LazyLock<Mutex<Cameras>> = LazyLock::new(Default::default);
    let key = (ctx.catalog().id.clone(), image_id);
    if let Some(known) = CAMERAS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
    {
        return known.clone();
    }
    let camera = psf_guard_core::image_artifacts::resolve_image_meta(ctx.catalog(), image_id)
        .ok()
        .and_then(|(image, file, target)| ctx.find_frame_file(&image, &target, &file).ok())
        .and_then(|path| psf_guard_quality::image_analysis::FitsImage::extract_camera_model(&path));
    CAMERAS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, camera.clone());
    camera
}

/// What each input's channel card has applied to the stack revision a build
/// uses: its deconvolution and RC-Astro steps. An input whose card shows no
/// processing, or only a stretch, gets an empty entry, so a card that later
/// adds a tool makes the build out of date.
pub(crate) fn channel_card_processing(
    stack_root: &FsPath,
    sources: &[StackColorSource],
) -> Result<BTreeMap<StackColorRole, FollowedChannelProcessing>, AppError> {
    sources
        .iter()
        .map(|source| {
            let applied = super::super::stretch::applied_request(
                stack_root,
                &super::super::stretch::mono_source_key(&source.job_id, source.group_index),
                &source.artifact_revision,
            )?;
            let followed = applied
                .map(|request| FollowedChannelProcessing {
                    deconvolution: request.deconvolution,
                    rc_astro: request.rc_astro.filter(|config| !config.steps.is_empty()),
                })
                .unwrap_or_default();
            Ok((source.role, followed))
        })
        .collect()
}

/// Replace the inputs' deconvolution and RC-Astro steps with what their
/// channel cards applied. An input whose card applied neither gets none.
pub(super) fn follow_channel_cards(
    processing: &mut StackColorProcessing,
    followed: &BTreeMap<StackColorRole, FollowedChannelProcessing>,
) {
    processing.input_deconvolutions = followed
        .iter()
        .filter_map(|(role, card)| card.deconvolution.map(|config| (*role, config)))
        .collect();
    processing.input_rc_astro = followed
        .iter()
        .filter_map(|(role, card)| card.rc_astro.clone().map(|config| (*role, config)))
        .collect();
}

/// Spell a request's color calibration out, so the job and its cache key
/// say what runs: on by default for RGB and LRGB, never for a false-color
/// palette.
pub(super) fn resolve_color_calibration(
    kind: StackColorKind,
    rgb_branch: bool,
    processing: &mut StackColorProcessing,
) {
    processing.color_calibration = match kind {
        StackColorKind::Rgb | StackColorKind::Lrgb => {
            Some(processing.color_calibration.unwrap_or_default())
        }
        StackColorKind::Narrowband if rgb_branch => {
            Some(processing.color_calibration.unwrap_or_default())
        }
        StackColorKind::Narrowband => None,
    };
}

pub(super) fn select_sources(
    target: &TargetSources,
    request: &StackColorRequest,
) -> Result<Vec<StackColorSource>, AppError> {
    let roles = emission::required(request);
    let mut sources = Vec::with_capacity(roles.len());
    for role in roles {
        let candidates = target.by_role.get(&role).map(Vec::as_slice).unwrap_or(&[]);
        if let Some(selected) = request.input_sources.get(&role) {
            let source = candidates.iter().find(|source| {
                source.job_id == selected.job_id
                    && source.group_index == selected.group_index
                    && source.artifact_revision == selected.artifact_revision
            });
            let Some(source) = source else {
                return Err(AppError::BadRequest(format!(
                    "The selected {} stack is not a current source for this target; refresh the channel selection",
                    role.label()
                )));
            };
            sources.push(source.clone());
            continue;
        }
        match candidates {
            [source] => sources.push(source.clone()),
            [] => {
                return Err(AppError::BadRequest(format!(
                    "{} requires a {} channel stack",
                    composition_label(request.kind, request.palette),
                    role.label()
                )))
            }
            _ => {
                return Err(AppError::BadRequest(format!(
                "{} has multiple {} channel stacks; select the source exposure group explicitly",
                target.target_name,
                role.label()
            )))
            }
        }
    }
    Ok(sources)
}

/// The channel every other channel registers onto.
pub(super) fn reference_role(kind: StackColorKind) -> StackColorRole {
    match kind {
        StackColorKind::Rgb => StackColorRole::Red,
        StackColorKind::Lrgb => StackColorRole::Luminance,
        StackColorKind::Narrowband => StackColorRole::Ha,
    }
}

pub(super) fn resolve_background_protection(
    ctx: &dyn StackCatalog,
    sources: &[StackColorSource],
) -> Result<BTreeMap<StackColorRole, ResolvedBackgroundProtection>, AppError> {
    let mut resolved = BTreeMap::new();
    for source in sources {
        let Some(reference_image_id) = source.reference_image_id else {
            continue;
        };
        let Some(orientation) = source.sky_orientation.as_ref() else {
            continue;
        };
        let Some(analysis) = ctx.astrometry_evidence().evidence_for_source(
            ctx.catalog().cache_dir_path.as_path(),
            reference_image_id,
            None,
        ) else {
            continue;
        };
        let Some(solution) = analysis.solution.as_ref() else {
            continue;
        };
        let (regions, object_names) = background_regions_from_solution(solution, orientation);
        let bytes = serde_json::to_vec(&regions).map_err(|error| {
            AppError::InternalError(format!(
                "Failed to encode background-protection regions: {error}"
            ))
        })?;
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        let mut region_fingerprint = String::with_capacity(64);
        for byte in hasher.finalize() {
            write!(&mut region_fingerprint, "{byte:02x}").expect("writing to a String cannot fail");
        }
        resolved.insert(
            source.role,
            ResolvedBackgroundProtection {
                summary: StackBackgroundProtection {
                    reference_image_id,
                    catalog_version: solution.catalog_version.clone(),
                    object_names,
                    region_count: regions.len(),
                    region_fingerprint,
                },
                regions,
            },
        );
    }
    Ok(resolved)
}

fn background_regions_from_solution(
    solution: &psf_guard_quality::astrometry::AstrometrySolutionResponse,
    orientation: &super::super::StackSkyOrientation,
) -> (Vec<ProtectedRegion>, Vec<String>) {
    let width = orientation.output_width;
    let height = orientation.output_height;
    if width < 2 || height < 2 {
        return (Vec::new(), Vec::new());
    }

    let mut regions = Vec::new();
    let mut object_names = Vec::new();
    for object in
        psf_guard_quality::sequence_analysis::cataloged_extended_emission_objects(solution)
    {
        let before = regions.len();
        for outline in &object.outlines {
            if !matches!(outline.quality.as_str(), "catalog" | "curated") {
                continue;
            }
            for contour in &outline.contours {
                if contour.closed {
                    let points = contour
                        .points
                        .iter()
                        .map(|point| {
                            let (x, y) = orientation.source_to_output.apply(point[0], point[1]);
                            [x, y]
                        })
                        .collect::<Vec<_>>();
                    if let Ok(region) = ProtectedRegion::polygon_from_pixels(&points, width, height)
                    {
                        regions.push(region);
                    }
                }
            }
        }
        if regions.len() == before
            && object.x.is_finite()
            && object.y.is_finite()
            && object.semi_major_px.is_finite()
            && object.semi_minor_px.is_finite()
            && object.semi_major_px > 0.0
            && object.semi_minor_px > 0.0
        {
            let angle = object.angle_deg.unwrap_or(0.0).to_radians();
            let points = (0..48)
                .map(|index| {
                    let phase = std::f64::consts::TAU * index as f64 / 48.0;
                    let major = object.semi_major_px * phase.cos();
                    let minor = object.semi_minor_px * phase.sin();
                    orientation.source_to_output.apply(
                        object.x + major * angle.cos() - minor * angle.sin(),
                        object.y + major * angle.sin() + minor * angle.cos(),
                    )
                })
                .map(|(x, y)| [x, y])
                .collect::<Vec<_>>();
            if let Ok(region) = ProtectedRegion::polygon_from_pixels(&points, width, height) {
                regions.push(region);
            }
        }
        if regions.len() > before {
            object_names.push(if object.common_name.is_empty() {
                object.name.clone()
            } else {
                object.common_name.clone()
            });
        }
    }
    object_names.sort();
    object_names.dedup();
    (regions, object_names)
}

pub(super) fn required_roles(
    kind: StackColorKind,
    palette: Option<StackNarrowbandPalette>,
) -> Vec<StackColorRole> {
    match kind {
        StackColorKind::Rgb => vec![
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
        ],
        StackColorKind::Lrgb => vec![
            StackColorRole::Luminance,
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
        ],
        StackColorKind::Narrowband => {
            let palette = palette.expect("validated narrowband palette");
            let mut roles = vec![StackColorRole::Ha, StackColorRole::Oiii];
            if palette.requires_sii() {
                roles.push(StackColorRole::Sii);
            }
            roles
        }
    }
}

pub(super) fn composition_label(
    kind: StackColorKind,
    palette: Option<StackNarrowbandPalette>,
) -> &'static str {
    match kind {
        StackColorKind::Rgb => "RGB",
        StackColorKind::Lrgb => "LRGB",
        StackColorKind::Narrowband => palette.expect("validated narrowband palette").label(),
    }
}

#[cfg(test)]
mod tests;
