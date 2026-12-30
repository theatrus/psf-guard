//! Composing the picture: registering the channels, preparing the inputs,
//! and combining them.

use super::super::color_calibration;
use super::super::color_calibration::{ColorCalibrationPlan, StackColorCalibrationOutcome};
use super::calibrate::{
    calibrate_and_stretch_composition, calibrate_before_star_removal,
    calibrate_registered_channels, color_calibration_cards, composed_roles, composition_stretch,
    report_calibration, shared_input_stages, stretch_linear_composition, CalibrationInputs,
    ChannelGrid, StretchedComposition, RGB_ROLES,
};
use super::inputs::{
    largest_source, load_cached_color_input_manifest, load_source_frame, store_cached_color_inputs,
};
use super::prepare::reference_role;
use super::progress::{render_progress_label, render_progress_phase, ColorProgressTracker};
use super::queue::ColorStop;
use super::run::color_memory_plan;
use super::storage::{
    color_fits_path, color_input_fits_path, color_original_preview_path, color_preview_path,
};
use super::tools::{run_channel_tools, run_color_rc_astro, ColorStep};
use super::{
    comet, emission, narrowband, stars_removed_from_rgb, CachedColorInputs, ColorRcAstroPlan,
    StackColorCropReport, StackColorJob, StackColorKind, StackColorProgressPhase, StackColorSource,
    StackNarrowbandPalette, COLOR_INPUT_CACHE_VERSION,
};
use crate::host::StackHost;
use psf_studio_core::color::StackColorRole;
use seiza_background::ProtectedRegion;
use seiza_compose::{
    combine_lrgb, combine_narrowband, combine_rgb, write_color_fits_f32, ColorComposition,
    ColorNormalization, ColorOptions, ColorTransfer, ForaxxOptions,
};
use seiza_stacking::{FitsFrame, LinearImage};
use seiza_stretch::{ImageShape, StretchStack, StretchStackOutput, StretchStageProgress};
use std::collections::BTreeMap;
use std::path::Path as FsPath;
use std::sync::Arc;

/// Apply an input-channel stretch without turning registration gaps into
/// valid black pixels. Seiza's display stretch maps non-finite samples to
/// black, which is right for final rendering but would erase the coverage
/// mask before color composition and cropping.
pub(super) fn apply_input_stretch_stack(
    stack: &StretchStack,
    data: &[f32],
    shape: ImageShape,
    mut progress: impl FnMut(StretchStageProgress),
) -> Result<StretchStackOutput<f32>, seiza_stretch::StretchError> {
    let stage_count = stack.len();
    let mut current = data.to_vec();
    let mut plans = Vec::with_capacity(stage_count);
    for (stage_index, config) in stack.stages().iter().cloned().enumerate() {
        let output = StretchStack::single(config).apply_f32_image_with_progress(
            &current,
            shape,
            |event| {
                progress(StretchStageProgress {
                    stage_index,
                    stage_count,
                    state: event.state,
                });
            },
        )?;
        let mut next = output.data;
        for (sample, input) in next.iter_mut().zip(&current) {
            if !input.is_finite() {
                *sample = f32::NAN;
            }
        }
        current = next;
        plans.extend(output.plans);
    }
    Ok(StretchStackOutput {
        data: current,
        plans,
    })
}

/// What a color job was planned with: each channel's protected background
/// regions, tool schemas and chain ids, the tool chain run on the joined
/// color, and the color calibration, star and comet plans it uses.
#[derive(Clone, Copy)]
pub(super) struct ColorPlans<'a> {
    pub(super) background_regions: &'a BTreeMap<StackColorRole, Vec<ProtectedRegion>>,
    pub(super) rc_astro_schemas:
        &'a BTreeMap<StackColorRole, Vec<(String, seiza_stacking::ExternalToolSchema)>>,
    pub(super) rc_astro_chains: &'a BTreeMap<StackColorRole, Vec<String>>,
    pub(super) color_rc_astro: &'a ColorRcAstroPlan,
    pub(super) color_calibration: Option<&'a ColorCalibrationPlan>,
    pub(super) stars_plan: Option<&'a narrowband::StarsPlan>,
    pub(super) comet_join: Option<&'a comet::CometJoinPlan>,
}

pub(super) fn compose_color<S: StackHost>(
    state: &Arc<S>,
    job: &StackColorJob,
    stack_root: &FsPath,
    plans: ColorPlans<'_>,
    stop: &ColorStop,
) -> Result<(), String> {
    let ColorPlans {
        background_regions,
        rc_astro_schemas,
        rc_astro_chains,
        color_rc_astro,
        color_calibration,
        stars_plan,
        comet_join,
    } = plans;
    let progress = ColorProgressTracker {
        state,
        job_id: &job.job_id,
    };
    // The GPU setting when the composition starts, for every channel it
    // aligns.
    let gpu = super::super::gpu::current().options();
    let reference_role = reference_role(job.kind);
    let reference_source = job
        .sources
        .iter()
        .find(|source| source.role == reference_role)
        .ok_or_else(|| "Color job has no reference channel".to_string())?;
    let cached_inputs = job.linear_input_id.as_deref().and_then(|input_id| {
        load_cached_color_input_manifest(
            stack_root,
            input_id,
            reference_role,
            &job.sources,
            &job.input_rc_astro_ids,
        )
        .filter(|(manifest, _)| job.combination.is_none() || manifest.raw_linear)
        // A record without the spans a calibration needs is prepared again.
        .filter(|(manifest, _)| color_calibration.is_none() || manifest.can_calibrate())
    });
    let mut normalized_spans = cached_inputs
        .as_ref()
        .map(|(manifest, _)| manifest.normalized_spans.clone())
        .unwrap_or_default();
    let reused_inputs = cached_inputs.is_some();
    let (
        mut reference,
        mut resolved_backgrounds,
        mut background_protection_fallbacks,
        mut resolved_deconvolutions,
        mut resolved_rc_astro,
        mut registered_transforms,
    ) = if let Some((manifest, reference)) = cached_inputs {
        state.stack_previews().update_color(&job.job_id, |current| {
            current.processed_channels = current.total_channels;
            current.resolved_backgrounds = manifest.resolved_backgrounds.clone();
            current.background_protection_fallbacks =
                manifest.background_protection_fallbacks.clone();
            current.resolved_input_deconvolutions = manifest.resolved_deconvolutions.clone();
            current.resolved_input_rc_astro = manifest.resolved_rc_astro.clone();
            for source in &mut current.sources {
                source.registration_transform =
                    manifest.registered_transforms.get(&source.role).copied();
            }
        });
        (
            reference,
            manifest.resolved_backgrounds,
            manifest.background_protection_fallbacks,
            manifest.resolved_deconvolutions,
            manifest.resolved_rc_astro,
            manifest.registered_transforms,
        )
    } else {
        progress.begin(
            StackColorProgressPhase::LoadingSources,
            "Loading source stacks",
            None,
            None,
        );
        progress.begin(
            StackColorProgressPhase::LoadingSources,
            format!("Loading {} stack", reference_role.label()),
            Some(reference_role),
            None,
        );
        let reference = load_source_frame(stack_root, reference_source)?;
        progress.advance(StackColorProgressPhase::LoadingSources, 1);
        (
            reference,
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
        )
    };
    registered_transforms
        .entry(reference_role)
        .or_insert(seiza_stacking::SimilarityTransform::IDENTITY);
    state.stack_previews().update_color(&job.job_id, |current| {
        if let Some(source) = current
            .sources
            .iter_mut()
            .find(|source| source.role == reference_role)
        {
            source.registration_transform = Some(seiza_stacking::SimilarityTransform::IDENTITY);
        }
    });
    let pixels = reference.image.pixel_count();
    // Each source keeps its own size until it is on the reference's grid, and
    // the first steps run on it there. A binned reference is the smaller one.
    let largest = if reused_inputs {
        pixels
    } else {
        largest_source(stack_root, &job.sources).max(pixels)
    };
    let memory =
        color_memory_plan(state.as_ref(), job, stack_root, reused_inputs, plans).estimate(largest);
    tracing::info!(
        "Stack color {}: {} MiB estimated, {} bytes a pixel for {} channel(s) of up to {largest} pixels; largest step: {}",
        job.job_id,
        memory.bytes / (1024 * 1024),
        memory.bytes_per_pixel,
        job.sources.len(),
        memory.step,
    );
    let policy = state.worker_policy();
    psf_stacking::concurrency::check_processing_memory(
        "color-composition",
        memory.bytes,
        &policy,
        psf_stacking::concurrency::available_memory_bytes(),
    )?;

    let priority = super::super::job_priority(state.stack_previews().is_automatic(&job.job_id));
    let budget = psf_stacking::concurrency::plan_workers(None, &policy, priority, Some(pixels));
    let lease = state.lease_workers(priority, budget.workers);
    let pool = psf_stacking::concurrency::ComputePool::take("stack-color", lease.workers)
        .map_err(|error| error.to_string())?;
    // A processing step this job waits on runs on these workers.
    let _held = psf_guard_workers::remote_work::steps::hold_threads(lease.workers);
    tracing::info!(
        "Stack color {}: {} worker(s) — {}; {}",
        job.job_id,
        lease.workers,
        budget.rationale,
        lease.summary()
    );

    // Check the whole-pipeline budget after loading only the reference. Admit
    // the other channel buffers only after that check.
    let mut frames = BTreeMap::new();
    for source in job
        .sources
        .iter()
        .filter(|source| source.role != reference_role)
    {
        let frame = if reused_inputs {
            let input_id = job
                .linear_input_id
                .as_deref()
                .expect("cached inputs have an identity");
            let frame = psf_studio_core::image_io::open_linear_frame(color_input_fits_path(
                stack_root,
                input_id,
                source.role,
            ))
            .map_err(|error| error.to_string())?;
            validate_mono(&frame.image, source.role)?;
            frame
        } else {
            stop.check()?;
            progress.begin(
                StackColorProgressPhase::LoadingSources,
                format!("Loading {} stack", source.role.label()),
                Some(source.role),
                None,
            );
            let frame = load_source_frame(stack_root, source)?;
            progress.advance(StackColorProgressPhase::LoadingSources, 1);
            frame
        };
        frames.insert(source.role, frame);
    }
    if reused_inputs {
        progress.reuse(
            StackColorProgressPhase::LoadingSources,
            "Reused prepared input channels",
        );
    } else {
        progress.finish(StackColorProgressPhase::LoadingSources);
    }

    // A comet picture's channels are joined first: each star stack takes
    // its comet stack's comet, so registration and everything after it see
    // one picture per channel.
    let phase = StackColorProgressPhase::JoiningComet;
    match (job.comet.as_ref(), comet_join) {
        (Some(_), _) if reused_inputs => progress.reuse(phase, "Reused joined channels"),
        (Some(comet), Some(plan)) => {
            for source in &job.sources {
                let frame = if source.role == reference_role {
                    &mut reference
                } else {
                    frames
                        .get_mut(&source.role)
                        .ok_or_else(|| format!("{} source was not loaded", source.role.label()))?
                };
                pool.install(|| {
                    comet::join_channel(
                        ColorStep {
                            job,
                            stack_root,
                            progress: &progress,
                            stop,
                        },
                        comet,
                        plan,
                        source.role,
                        &mut frame.image,
                        &frame.headers,
                        &gpu,
                    )
                })?;
            }
            progress.finish(phase);
        }
        (Some(_), None) => return Err("The comet picture has no star removal planned".into()),
        (None, _) => progress.skip(phase, "No comet to join"),
    }

    // Registration is measured on the stacks as they came, so the transform
    // does not depend on any tool's settings. It is applied after background
    // extraction, which fits each channel in its own frame.
    if reused_inputs {
        progress.reuse(
            StackColorProgressPhase::RegisteringSources,
            "Reused registered input channels",
        );
    } else {
        let phase = StackColorProgressPhase::RegisteringSources;
        let size = |frame: &FitsFrame| (frame.image.width, frame.image.height);
        // Stacks fused on one canvas have the same sky at every pixel.
        let (on_canvas, to_register): (Vec<_>, Vec<_>) = frames.iter().partition(|(_, frame)| {
            psf_studio_core::shared_canvas::on_one_canvas(
                (&reference.headers, size(&reference)),
                (&frame.headers, size(frame)),
            )
        });
        for (role, _) in &on_canvas {
            registered_transforms.insert(**role, seiza_stacking::SimilarityTransform::IDENTITY);
        }
        let on_canvas = on_canvas.len();
        state.stack_previews().update_color(&job.job_id, |current| {
            for source in &mut current.sources {
                source.registration_transform = registered_transforms.get(&source.role).copied();
            }
            current.processed_channels = 1 + on_canvas;
        });
        if to_register.is_empty() {
            progress.skip(phase, "The channels share one canvas");
        } else {
            let others: Vec<_> = to_register
                .iter()
                .map(|(role, frame)| (**role, &frame.image))
                .collect();
            progress.begin(phase, "Registering the channels", None, None);
            progress.advance(phase, on_canvas);
            pool.install(|| {
            crate::color_steps::register_channels(
                (reference_role, &reference.image),
                &others,
                &gpu,
                |role, event| {
                    use crate::color_steps::RegistrationEvent as Event;
                    match event {
                        Event::PreparingReference => progress.begin(
                            phase,
                            format!("Using {} as registration reference", role.label()),
                            Some(role),
                            None,
                        ),
                        Event::ReferenceReady => {
                            progress.advance(phase, 1);
                            state.stack_previews().update_color(&job.job_id, |current| {
                                current.processed_channels = 1 + on_canvas;
                            });
                        }
                        Event::Registering => {
                            stop.check()?;
                            progress.begin(
                                phase,
                                format!("Registering {}", role.label()),
                                Some(role),
                                None,
                            );
                        }
                        Event::Registered(registration) => {
                            tracing::info!(
                                "Stack color {} registered {}: {:.3}px RMS, {:.1}px drift, {} stars",
                                job.job_id,
                                role.label(),
                                registration.rms_error_pixels,
                                registration.drift_pixels,
                                registration.matched_stars
                            );
                            registered_transforms.insert(role, registration.transform);
                            state.stack_previews().update_color(&job.job_id, |current| {
                                if let Some(current_source) = current
                                    .sources
                                    .iter_mut()
                                    .find(|current_source| current_source.role == role)
                                {
                                    current_source.registration_transform =
                                        Some(registration.transform);
                                }
                                current.processed_channels += 1;
                            });
                            progress.advance(phase, 1);
                        }
                    }
                    Ok(())
                },
            )
        })?;
            progress.finish(phase);
        }
    }

    // Each channel's deconvolution and RC-Astro tools run on its own stack,
    // in the cache its channel card uses: whichever asks first does the
    // work, and the other reads the result.
    if reused_inputs {
        progress.reuse(
            StackColorProgressPhase::DeconvolvingInputs,
            "Reused prepared deconvolution",
        );
        progress.reuse(
            StackColorProgressPhase::RcAstroInputs,
            "Reused RC-Astro input processing",
        );
    } else {
        frames.insert(reference_role, reference);
        let ran = run_channel_tools(
            ColorStep {
                job,
                stack_root,
                progress: &progress,
                stop,
            },
            &pool,
            &mut frames,
            rc_astro_schemas,
            rc_astro_chains,
            &mut resolved_deconvolutions,
            &mut resolved_rc_astro,
        );
        reference = frames
            .remove(&reference_role)
            .ok_or_else(|| format!("{} source was not loaded", reference_role.label()))?;
        ran?;
    }

    if reused_inputs {
        progress.reuse(
            StackColorProgressPhase::BackgroundPreparation,
            "Reused prepared backgrounds",
        );
    } else if let Some(extraction) = job
        .processing
        .as_ref()
        .and_then(|processing| processing.background_extraction.as_ref())
    {
        pool.install(|| {
            // The channels in source order, each as the image the step
            // corrects in place.
            let mut images: BTreeMap<StackColorRole, &mut LinearImage> = frames
                .iter_mut()
                .map(|(role, frame)| (*role, &mut frame.image))
                .collect();
            images.insert(reference_role, &mut reference.image);
            let mut channels = Vec::with_capacity(job.sources.len());
            for source in &job.sources {
                let image = images
                    .remove(&source.role)
                    .ok_or_else(|| format!("{} source was not loaded", source.role.label()))?;
                channels.push((source.role, image));
            }
            let phase = StackColorProgressPhase::BackgroundPreparation;
            crate::color_steps::correct_channel_backgrounds(
                &mut channels,
                extraction,
                |role| background_regions.get(&role).cloned().unwrap_or_default(),
                |role, event| {
                    use crate::color_steps::BackgroundEvent as Event;
                    let label = role.label();
                    match event {
                        Event::Fitting => {
                            stop.check()?;
                            progress.begin(
                                phase,
                                format!("Fitting {label} background"),
                                Some(role),
                                None,
                            );
                        }
                        Event::RetryingWithoutProtection(error) => {
                            tracing::warn!(
                                "Protected {label} background fit failed; retrying without catalog protection: {error}"
                            );
                            progress.begin(
                                phase,
                                format!("Retrying {label} background without catalog protection"),
                                Some(role),
                                None,
                            );
                        }
                        Event::Fitted => progress.advance(phase, 1),
                        Event::Refitting => progress.begin(
                            phase,
                            format!("Refitting {label} background to match the other channels"),
                            Some(role),
                            None,
                        ),
                        Event::Correcting => progress.begin(
                            phase,
                            format!("Correcting {label} background"),
                            Some(role),
                            None,
                        ),
                        Event::Corrected { fit, fallback } => {
                            progress.advance(phase, 1);
                            state.stack_previews().update_color(&job.job_id, |current| {
                                current.resolved_backgrounds.insert(role, fit.clone());
                                if let Some(reason) = fallback {
                                    current
                                        .background_protection_fallbacks
                                        .insert(role, reason.to_string());
                                }
                            });
                            if let Some(reason) = fallback {
                                background_protection_fallbacks.insert(role, reason.to_string());
                            }
                            resolved_backgrounds.insert(role, fit.clone());
                        }
                    }
                    Ok(())
                },
            )
        })?;
        progress.finish(StackColorProgressPhase::BackgroundPreparation);
    } else {
        progress.skip(
            StackColorProgressPhase::BackgroundPreparation,
            "Background preparation skipped (disabled)",
        );
    }

    pool.install(|| {
        let reference_headers = reference.headers;
        let reference_image = reference.image;
        // What color calibration did, and the stretch every composed channel
        // shares when calibration waits for the composition.
        let mut calibration: Option<StackColorCalibrationOutcome> = None;
        let mut deferred_stages: Option<Vec<super::super::stretch::StackStretchRequest>> = None;
        let mut rgb_stars = None;
        let open_catalog = || color_calibration::OpenedGaia::open(state.astrometry());
        let mut images = BTreeMap::new();
        images.insert(reference_role, reference_image);
        if reused_inputs {
            images.extend(frames.into_iter().map(|(role, frame)| (role, frame.image)));
            progress.reuse(
                StackColorProgressPhase::AligningSources,
                "Reused aligned input channels",
            );
        } else {
            for source in job
                .sources
                .iter()
                .filter(|source| source.role != reference_role)
            {
                stop.check()?;
                progress.begin(
                    StackColorProgressPhase::AligningSources,
                    format!(
                        "Aligning {} to {}",
                        source.role.label(),
                        reference_role.label()
                    ),
                    Some(source.role),
                    None,
                );
                let frame = frames
                    .remove(&source.role)
                    .ok_or_else(|| format!("{} source was not loaded", source.role.label()))?;
                let transform = registered_transforms
                    .get(&source.role)
                    .copied()
                    .ok_or_else(|| format!("{} was not registered", source.role.label()))?;
                let grid = (
                    images[&reference_role].width,
                    images[&reference_role].height,
                );
                let aligned = crate::color_steps::on_grid(frame.image, grid, transform, &gpu)
                    .map_err(|error| {
                        format!(
                            "Failed to resample {} onto the {} reference: {error}",
                            source.role.label(),
                            reference_role.label()
                        )
                    })?;
                images.insert(source.role, aligned);
                progress.advance(StackColorProgressPhase::AligningSources, 1);
            }
            progress.finish(StackColorProgressPhase::AligningSources);
        }
        // Only a composition that will be calibrated reads the maps.
        let mut clipped = color_calibration
            .is_some()
            .then(|| {
                clipped_on_reference(
                    stack_root,
                    &job.sources,
                    &registered_transforms,
                    (
                        images[&reference_role].width,
                        images[&reference_role].height,
                    ),
                    &gpu,
                )
            })
            .flatten();

        let options = if let Some(processing) = &job.processing {
            if reused_inputs {
                progress.reuse(
                    StackColorProgressPhase::NormalizingInputs,
                    "Reused normalized input channels",
                );
            } else {
                progress.begin(
                    StackColorProgressPhase::NormalizingInputs,
                    "Normalizing input channels",
                    None,
                    None,
                );
                if processing.emission.is_some() {
                    emission::store_linear(
                        stack_root,
                        job.linear_input_id
                            .as_deref()
                            .ok_or("Combined recipe has no linear cache identity")?,
                        &images,
                        &reference_headers,
                    )?;
                }
                for source in &job.sources {
                    progress.begin(
                        StackColorProgressPhase::NormalizingInputs,
                        format!("Normalizing {}", source.role.label()),
                        Some(source.role),
                        None,
                    );
                    let image = images.remove(&source.role).ok_or_else(|| {
                        format!("{} registered image is missing", source.role.label())
                    })?;
                    let (normalized, range) =
                        super::super::stretch::normalize_linear_image(&image)?;
                    normalized_spans.insert(source.role, range.white - range.black);
                    images.insert(source.role, normalized);
                    progress.advance(StackColorProgressPhase::NormalizingInputs, 1);
                }
                progress.finish(StackColorProgressPhase::NormalizingInputs);
                if let Some(input_id) = job.linear_input_id.as_deref() {
                    let manifest = CachedColorInputs {
                        schema_version: COLOR_INPUT_CACHE_VERSION,
                        input_id: input_id.into(),
                        raw_linear: processing.emission.is_some(),
                        roles: job.sources.iter().map(|source| source.role).collect(),
                        registered_transforms: registered_transforms.clone(),
                        resolved_backgrounds: resolved_backgrounds.clone(),
                        background_protection_fallbacks: background_protection_fallbacks.clone(),
                        resolved_deconvolutions: resolved_deconvolutions.clone(),
                        resolved_rc_astro: resolved_rc_astro.clone(),
                        normalized_spans: normalized_spans.clone(),
                    };
                    store_cached_color_inputs(
                        stack_root,
                        input_id,
                        &job.sources,
                        &images,
                        &reference_headers,
                        &manifest,
                    )?;
                }
            }

            stop.check()?;
            let emission_contribution = pool.install(|| {
                emission::apply(
                    ColorStep {
                        job,
                        stack_root,
                        progress: &progress,
                        stop,
                    },
                    &mut images,
                    &registered_transforms,
                    &resolved_backgrounds,
                    &reference_headers,
                    &gpu,
                )
            })?;
            match processing.color_rc_astro.as_ref() {
                Some(config) if !color_rc_astro.chain.is_empty() => {
                    let result = run_color_rc_astro(
                        state.workers(),
                        ColorStep {
                            job,
                            stack_root,
                            progress: &progress,
                            stop,
                        },
                        color_rc_astro,
                        config,
                        &mut images,
                        &reference_headers,
                    )?;
                    state.stack_previews().update_color(&job.job_id, |current| {
                        current.resolved_color_rc_astro = Some(result);
                    });
                }
                _ => progress.skip(
                    StackColorProgressPhase::RcAstroColor,
                    "RC-Astro on the color channels skipped (off)",
                ),
            }

            stop.check()?;
            if let Some(plan) = stars_plan {
                rgb_stars = narrowband::separate_stars(
                    ColorStep {
                        job,
                        stack_root,
                        progress: &progress,
                        stop,
                    },
                    plan,
                    &mut images,
                    &reference_headers,
                    &open_catalog,
                )?;
            } else {
                progress.skip(
                    StackColorProgressPhase::SeparatingStars,
                    "Star replacement skipped",
                );
            }
            // A starless channel has nebula where the clipped cores were,
            // which rendering them neutral would grey out.
            if resolved_rc_astro
                .values()
                .any(|rc_astro| rc_astro.result.removed_stars())
            {
                clipped = None;
            }
            // Calibration needs one stretch for every channel, after it:
            // three stretches of their own pull each channel to the same
            // median and undo it. When the composed channels share their
            // stages, as they do by default, they are composed linear and
            // stretched together after calibration.
            let ready = color_calibration.and_then(|plan| {
                plan.placement
                    .as_ref()
                    .ok()
                    .map(|placement| (plan, placement))
            });
            match color_calibration {
                None => progress.skip(
                    StackColorProgressPhase::CalibratingColor,
                    "Color calibration skipped (off)",
                ),
                Some(plan) => {
                    if let Err(skip) = &plan.placement {
                        calibration = Some(StackColorCalibrationOutcome::Skipped(skip.clone()));
                    }
                }
            }
            deferred_stages = if job.combination == Some(emission::CombinedColorRecipe::Emission) {
                // The combined linear color balance needs a linked transfer
                // even when Gaia is off or a fresh solve is unavailable.
                shared_input_stages(processing, &composed_roles(job.kind, job.palette))
            } else {
                ready.and_then(|_| {
                    shared_input_stages(processing, &composed_roles(job.kind, job.palette))
                })
            };
            // A star removal on red, green or blue left too few stars to
            // measure: the gains are measured on the stacks as loaded.
            let stars_removed = stars_removed_from_rgb(&resolved_rc_astro);
            // LRGB, channels with stretches of their own, and channels a star
            // removal emptied are calibrated now, before luminance joins or
            // anything stretches.
            if let Some((plan, placement)) = ready
                && (job.kind == StackColorKind::Lrgb
                    || deferred_stages.is_none()
                    || stars_removed
                    || job.combination == Some(emission::CombinedColorRecipe::Emission))
            {
                progress.begin(
                    StackColorProgressPhase::CalibratingColor,
                    if stars_removed {
                        "Calibrating color against Gaia on the stacks before star removal"
                    } else {
                        "Calibrating color against Gaia"
                    },
                    None,
                    None,
                );
                calibration = Some(if stars_removed {
                    calibrate_before_star_removal(
                        stack_root,
                        &job.sources,
                        ChannelGrid {
                            reference_role,
                            registered_transforms: &registered_transforms,
                            normalized_spans: &normalized_spans,
                        },
                        &gpu,
                        &mut images,
                        CalibrationInputs {
                            placement,
                            settings: &plan.settings,
                            open_catalog: &open_catalog,
                        },
                    )
                } else {
                    calibrate_registered_channels(
                        placement,
                        &plan.settings,
                        &mut images,
                        clipped.as_ref(),
                        &open_catalog,
                    )
                });
            }
            // Calibrated channels stretched one by one keep little of the
            // balance; the card says so.
            if deferred_stages.is_none()
                && processing
                    .input_stretches
                    .values()
                    .any(|stages| !stages.is_empty())
                && let Some(StackColorCalibrationOutcome::Calibrated(report)) = &mut calibration
            {
                report.stretched_separately = true;
            }
            if let Some(outcome) = &calibration {
                report_calibration(&progress, outcome);
            }

            if let Some(contribution) = emission_contribution {
                let base = narrowband::combine(&images, RGB_ROLES)?;
                let gains = match &calibration {
                    Some(StackColorCalibrationOutcome::Calibrated(report)) => report.gains,
                    _ => [1.0; 3],
                };
                let combined = seiza_stacking::add_rgb_contribution(&base, &contribution, gains)
                    .map_err(|e| e.to_string())?;
                narrowband::put_planes(&mut images, combined, RGB_ROLES)?;
            }

            let input_stage_count = processing
                .input_stretches
                .values()
                .map(Vec::len)
                .sum::<usize>();
            let shared_narrowband = job.kind == StackColorKind::Narrowband
                && !matches!(
                    job.palette,
                    Some(StackNarrowbandPalette::ForaxxSho | StackNarrowbandPalette::ForaxxHoo)
                )
                && processing
                    .narrowband
                    .as_ref()
                    .is_some_and(|config| config.shared_stretch);
            if shared_narrowband {
                narrowband::shared_stretch(state, job, processing, &mut images, &progress, stop)?;
            } else if deferred_stages.is_some() {
                progress.skip(
                    StackColorProgressPhase::StretchingInputs,
                    "Channel stretches run on the linear composition",
                );
            } else if input_stage_count == 0 {
                progress.skip(
                    StackColorProgressPhase::StretchingInputs,
                    "Input stretch stages skipped",
                );
            } else {
                for source in &job.sources {
                    let Some(stages) = processing.input_stretches.get(&source.role) else {
                        continue;
                    };
                    if stages.is_empty() {
                        continue;
                    }
                    let configs = stages
                        .iter()
                        .map(super::super::stretch::StackStretchRequest::config)
                        .collect::<Vec<_>>();
                    let stack = StretchStack::new(configs).map_err(|error| error.to_string())?;
                    let image = images.remove(&source.role).ok_or_else(|| {
                        format!("{} normalized image is missing", source.role.label())
                    })?;
                    let output = apply_input_stretch_stack(
                        &stack,
                        &image.data,
                        super::super::stretch::image_shape(&image),
                        |event| {
                            let number = event.stage_index + 1;
                            let action = match event.state {
                                seiza_stretch::StretchStageState::Resolving => "Resolving",
                                seiza_stretch::StretchStageState::Applying => "Applying",
                                seiza_stretch::StretchStageState::Completed => "Applied",
                            };
                            progress.begin(
                                StackColorProgressPhase::StretchingInputs,
                                format!(
                                    "{action} {} stretch {number}/{}",
                                    source.role.label(),
                                    event.stage_count
                                ),
                                Some(source.role),
                                Some((number, event.stage_count)),
                            );
                            if event.state == seiza_stretch::StretchStageState::Completed {
                                progress.advance(StackColorProgressPhase::StretchingInputs, 1);
                            }
                        },
                    )
                    .map_err(|error| error.to_string())?;
                    let resolved = output
                        .plans
                        .iter()
                        .map(|plan| serde_json::to_value(plan).map_err(|error| error.to_string()))
                        .collect::<Result<Vec<_>, _>>()?;
                    state.stack_previews().update_color(&job.job_id, |current| {
                        current
                            .resolved_input_stretches
                            .insert(source.role, resolved);
                    });
                    images.insert(
                        source.role,
                        LinearImage::new(image.width, image.height, 1, output.data)
                            .map_err(|error| error.to_string())?,
                    );
                }
                progress.finish(StackColorProgressPhase::StretchingInputs);
            }
            ColorOptions {
                normalization: ColorNormalization::None,
                input_transfer: if deferred_stages.is_some() {
                    ColorTransfer::LinearLight
                } else {
                    ColorTransfer::DisplayReferred
                },
                crop: job.crop.seiza(),
            }
        } else {
            progress.skip(
                StackColorProgressPhase::MeasuringContinuum,
                "Continuum fitting skipped (legacy quick look)",
            );
            progress.skip(
                StackColorProgressPhase::SubtractingContinuum,
                "Continuum subtraction skipped (legacy quick look)",
            );
            progress.begin(
                StackColorProgressPhase::NormalizingInputs,
                "Preparing legacy quick-look normalization",
                None,
                None,
            );
            progress.skip(
                StackColorProgressPhase::DeconvolvingInputs,
                "Input deconvolution skipped (legacy quick look)",
            );
            progress.skip(
                StackColorProgressPhase::RcAstroColor,
                "RC-Astro on the color channels skipped (legacy quick look)",
            );
            progress.skip(
                StackColorProgressPhase::SeparatingStars,
                "Star replacement skipped (legacy quick look)",
            );
            progress.skip(
                StackColorProgressPhase::CalibratingColor,
                "Color calibration skipped (legacy quick look)",
            );
            progress.skip(
                StackColorProgressPhase::StretchingInputs,
                "Input stretch stages skipped (legacy quick look)",
            );
            ColorOptions {
                crop: job.crop.seiza(),
                ..ColorOptions::default()
            }
        };

        if let Some(config) = job.processing.as_ref().and_then(|p| p.narrowband.as_ref())
            && job.kind == StackColorKind::Narrowband
            && config.balance.is_some()
            && !matches!(
                job.palette,
                Some(StackNarrowbandPalette::ForaxxSho | StackNarrowbandPalette::ForaxxHoo)
            )
        {
            narrowband::balance(
                state,
                job,
                config.balance.as_ref().unwrap(),
                &mut images,
                &progress,
            )?;
        } else {
            progress.skip(
                StackColorProgressPhase::BalancingNarrowband,
                "Narrowband balance skipped",
            );
        }
        stop.check()?;
        progress.begin(
            StackColorProgressPhase::ComposingColor,
            format!("Composing {}", job.label),
            None,
            None,
        );
        let composed_roles = composed_roles(job.kind, job.palette);
        let mut composition = match job.kind {
            StackColorKind::Rgb => combine_rgb(
                &images[&StackColorRole::Red],
                &images[&StackColorRole::Green],
                &images[&StackColorRole::Blue],
                &options,
            ),
            StackColorKind::Lrgb => combine_lrgb(
                &images[&StackColorRole::Luminance],
                &images[&StackColorRole::Red],
                &images[&StackColorRole::Green],
                &images[&StackColorRole::Blue],
                1.0,
                &options,
            ),
            StackColorKind::Narrowband => {
                let palette = job.palette.expect("validated narrowband palette");
                combine_narrowband(
                    &images[&StackColorRole::Ha],
                    &images[&StackColorRole::Oiii],
                    images.get(&StackColorRole::Sii),
                    palette.seiza(),
                    &options,
                    &ForaxxOptions::default(),
                )
            }
        }
        .map_err(|error| error.to_string())?;
        if job.kind == StackColorKind::Narrowband {
            let amount = job
                .processing
                .as_ref()
                .and_then(|p| p.narrowband.as_ref())
                .map_or(0.0, |p| p.green_reduction);
            if amount > 0.0 {
                if composition.transfer != ColorTransfer::DisplayReferred {
                    return Err("Green reduction requires a display stretch before mapping".into());
                }
                seiza_stacking::reduce_green_excess(&mut composition.image, amount)
                    .map_err(|e| e.to_string())?;
            }
        }
        if let Some(stars) = rgb_stars {
            if job.combination == Some(emission::CombinedColorRecipe::BroadbandStructure) {
                let amount = job
                    .processing
                    .as_ref()
                    .and_then(|p| p.emission.as_ref())
                    .map_or(0.0, |p| p.broadband_amount);
                let broadband = stars
                    .starless
                    .crop(composition.region)
                    .map_err(|e| e.to_string())?;
                composition.image =
                    seiza_stacking::blend_display_structure(&composition.image, &broadband, amount)
                        .map_err(|e| e.to_string())?;
            }
            let original = stars
                .original
                .crop(composition.region)
                .map_err(|error| error.to_string())?;
            let starless = stars
                .starless
                .crop(composition.region)
                .map_err(|error| error.to_string())?;
            if job.stars != Some(narrowband::ColorStars::None) {
                let reduction = job
                    .processing
                    .as_ref()
                    .and_then(|p| p.narrowband.as_ref())
                    .map_or(0.0, |p| p.star_reduction);
                if let Some(layer) = stars.layer {
                    let layer = layer.crop(composition.region).map_err(|e| e.to_string())?;
                    seiza_compose::screen_rgb_star_layer(&mut composition.image, &layer, reduction)
                        .map_err(|e| e.to_string())?;
                } else {
                    seiza_compose::screen_rgb_stars_reduced(
                        &mut composition.image,
                        &original,
                        &starless,
                        reduction,
                    )
                    .map_err(|error| error.to_string())?;
                }
            }
            composition.transfer = ColorTransfer::DisplayReferred;
        }
        if job.processing.is_none() {
            progress.finish(StackColorProgressPhase::NormalizingInputs);
        }
        if let Some(report) = composition.crop.as_ref() {
            let report = StackColorCropReport::from_seiza(report, &composed_roles);
            for channel in report.channels.iter().filter(|channel| channel.off_center) {
                tracing::warn!(
                    channel = %channel.name,
                    offset_pixels = channel.center_offset_pixels,
                    job_id = %job.job_id,
                    "color channel sits off center from the others and bounds the crop"
                );
            }
            state.stack_previews().update_color(&job.job_id, |current| {
                current.crop_report = Some(report.clone());
            });
        }
        progress.finish(StackColorProgressPhase::ComposingColor);

        if let (Some(processing), Some(channel_stages)) =
            (&job.processing, deferred_stages.as_ref())
        {
            stop.check()?;
            progress.begin(
                StackColorProgressPhase::StretchingOutput,
                "Stretching the composition",
                None,
                None,
            );
            let stretched = match calibration.as_ref() {
                // LRGB: calibrated before luminance joined.
                Some(outcome) => {
                    let linked = outcome.is_calibrated()
                        || job.combination == Some(emission::CombinedColorRecipe::Emission);
                    let (image, plans) = match composition_stretch(
                        channel_stages,
                        &processing.output_stretches,
                        linked,
                    )? {
                        Some(stack) => stretch_linear_composition(&composition.image, &stack)?,
                        None => (composition.image.clone(), Vec::new()),
                    };
                    StretchedComposition {
                        image,
                        calibration: None,
                        plans,
                    }
                }
                None if job.combination == Some(emission::CombinedColorRecipe::Emission) => {
                    let (image, plans) = match composition_stretch(
                        channel_stages,
                        &processing.output_stretches,
                        true,
                    )? {
                        Some(stack) => stretch_linear_composition(&composition.image, &stack)?,
                        None => (composition.image.clone(), Vec::new()),
                    };
                    StretchedComposition {
                        image,
                        calibration: None,
                        plans,
                    }
                }
                None => {
                    let plan = color_calibration.ok_or("Deferred calibration plan is missing")?;
                    let placement = plan
                        .placement
                        .as_ref()
                        .map_err(|skip| skip.detail.clone())?;
                    progress.begin(
                        StackColorProgressPhase::CalibratingColor,
                        "Calibrating color against Gaia",
                        None,
                        None,
                    );
                    let image = std::mem::replace(
                        &mut composition.image,
                        LinearImage::new(1, 1, 3, vec![0.0; 3])
                            .map_err(|error| error.to_string())?,
                    );
                    calibrate_and_stretch_composition(
                        CalibrationInputs {
                            placement,
                            settings: &plan.settings,
                            open_catalog: &open_catalog,
                        },
                        image,
                        composition.region,
                        clipped.as_ref(),
                        channel_stages,
                        &processing.output_stretches,
                    )?
                }
            };
            if let Some(outcome) = stretched.calibration {
                report_calibration(&progress, &outcome);
                calibration = Some(outcome);
            }
            let (channel_plans, output_plans) = stretched
                .plans
                .split_at(channel_stages.len().min(stretched.plans.len()));
            let (channel_plans, output_plans) = (channel_plans.to_vec(), output_plans.to_vec());
            let stretched_any = !stretched.plans.is_empty();
            state.stack_previews().update_color(&job.job_id, |current| {
                for role in &composed_roles {
                    current
                        .resolved_input_stretches
                        .insert(*role, channel_plans.clone());
                }
                current.resolved_output_stretches = output_plans;
            });
            composition = ColorComposition {
                image: stretched.image,
                transfer: if stretched_any {
                    ColorTransfer::DisplayReferred
                } else {
                    ColorTransfer::LinearLight
                },
                ..composition
            };
            progress.finish(StackColorProgressPhase::StretchingOutput);
        } else if let Some(processing) = &job.processing {
            if processing.output_stretches.is_empty() {
                progress.skip(
                    StackColorProgressPhase::StretchingOutput,
                    "Output stretch stages skipped",
                );
            } else {
                let configs = processing
                    .output_stretches
                    .iter()
                    .map(super::super::stretch::StackStretchRequest::config)
                    .collect::<Vec<_>>();
                let stack = StretchStack::new(configs).map_err(|error| error.to_string())?;
                let output = stack
                    .apply_f32_image_with_progress(
                        &composition.image.data,
                        super::super::stretch::image_shape(&composition.image),
                        |event| {
                            let number = event.stage_index + 1;
                            let action = match event.state {
                                seiza_stretch::StretchStageState::Resolving => "Resolving",
                                seiza_stretch::StretchStageState::Applying => "Applying",
                                seiza_stretch::StretchStageState::Completed => "Applied",
                            };
                            progress.begin(
                                StackColorProgressPhase::StretchingOutput,
                                format!("{action} output stretch {number}/{}", event.stage_count),
                                None,
                                Some((number, event.stage_count)),
                            );
                            if event.state == seiza_stretch::StretchStageState::Completed {
                                progress.advance(StackColorProgressPhase::StretchingOutput, 1);
                            }
                        },
                    )
                    .map_err(|error| error.to_string())?;
                let resolved = output
                    .plans
                    .iter()
                    .map(|plan| serde_json::to_value(plan).map_err(|error| error.to_string()))
                    .collect::<Result<Vec<_>, _>>()?;
                state.stack_previews().update_color(&job.job_id, |current| {
                    current.resolved_output_stretches = resolved;
                });
                composition = ColorComposition {
                    image: LinearImage::new(
                        composition.image.width,
                        composition.image.height,
                        3,
                        output.data,
                    )
                    .map_err(|error| error.to_string())?,
                    transfer: ColorTransfer::DisplayReferred,
                    ..composition
                };
                progress.finish(StackColorProgressPhase::StretchingOutput);
            }
        } else {
            progress.skip(
                StackColorProgressPhase::StretchingOutput,
                "Output stretch stages skipped (legacy quick look)",
            );
        }

        progress.begin(
            StackColorProgressPhase::WritingFits,
            "Writing color FITS",
            None,
            None,
        );
        let mut fits_headers_cards = Vec::new();
        let fits_destination = color_fits_path(stack_root, &job.job_id);
        let parent = fits_destination
            .parent()
            .ok_or_else(|| "Color FITS path has no parent".to_string())?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        let temporary = fits_destination.with_extension(format!("{}.tmp.fits", std::process::id()));
        if let Some(outcome) = calibration {
            fits_headers_cards = color_calibration_cards(&outcome);
            state.stack_previews().update_color(&job.job_id, |current| {
                current.color_calibration = Some(outcome);
            });
        }
        let mut fits_headers = reference_headers.clone();
        fits_headers.extend(fits_headers_cards);
        write_color_fits_f32(
            &temporary,
            &composition,
            &fits_headers,
            &fits_label(&job.label),
        )
        .map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, &fits_destination).map_err(|error| error.to_string())?;
        progress.finish(StackColorProgressPhase::WritingFits);
        let stretch_config = match composition.transfer {
            ColorTransfer::LinearLight => super::super::stretch::default_linear_config(),
            ColorTransfer::DisplayReferred => super::super::stretch::display_identity_config(),
        };
        let source_transfer = match composition.transfer {
            ColorTransfer::LinearLight => super::super::stretch::StackStretchSourceTransfer::Linear,
            ColorTransfer::DisplayReferred => {
                super::super::stretch::StackStretchSourceTransfer::DisplayReferred
            }
        };
        let mut active_render = None;
        let rendered = super::super::stretch::render_image_previews_atomic_with_progress(
            &composition.image,
            &stretch_config,
            source_transfer,
            &color_preview_path(stack_root, &job.job_id),
            &color_original_preview_path(stack_root, &job.job_id),
            |render_phase| {
                if let Some(previous) = active_render.replace(render_phase) {
                    progress.finish(render_progress_phase(previous));
                }
                progress.begin(
                    render_progress_phase(render_phase),
                    render_progress_label(render_phase),
                    None,
                    None,
                );
            },
        );
        if let Some(active) = active_render {
            progress.finish(render_progress_phase(active));
        }
        rendered.map(|_| ())
    })
}

/// Where the channels' raw frames clipped, on the reference channel's grid:
/// each channel stack's clipped map carried through the transform that
/// registered the channel, and at each pixel the largest share any channel
/// clipped, since a core clipped in one channel is tinted all the same.
/// Luminance is left out: it carries no colour for the gains to tint.
/// `None` when no channel kept a map, as a stack built before PSF Guard
/// kept them or a WBPP import.
fn clipped_on_reference(
    stack_root: &FsPath,
    sources: &[StackColorSource],
    registered: &BTreeMap<StackColorRole, seiza_stacking::SimilarityTransform>,
    (width, height): (usize, usize),
    gpu: &seiza_stacking::GpuOptions,
) -> Option<LinearImage> {
    let mut combined: Option<LinearImage> = None;
    for source in sources
        .iter()
        .filter(|source| source.role != StackColorRole::Luminance)
    {
        let Some(map) = super::super::read_clipped(&super::super::clipped_path(
            stack_root,
            &source.job_id,
            source.group_index,
        )) else {
            continue;
        };
        let Some(&transform) = registered.get(&source.role) else {
            continue;
        };
        let map = match crate::color_steps::on_grid(map, (width, height), transform, gpu) {
            Ok(map) => map,
            Err(error) => {
                tracing::warn!(
                    "Leaving out the {} channel's clipped map: {error}",
                    source.role.label()
                );
                continue;
            }
        };
        match &mut combined {
            None => combined = Some(map),
            Some(combined) => {
                for (share, &other) in combined.data.iter_mut().zip(&map.data) {
                    // A pixel a channel does not reach is NaN there.
                    if other.is_finite() && (share.is_nan() || *share < other) {
                        *share = other;
                    }
                }
            }
        }
    }
    combined
}

pub(super) fn validate_mono(image: &LinearImage, role: StackColorRole) -> Result<(), String> {
    if image.channels == 1 {
        Ok(())
    } else {
        Err(format!(
            "{} stack has {} channels; mono-stack color composition requires one channel",
            role.label(),
            image.channels
        ))
    }
}

/// The job's label as the color FITS records it in `SEIZACLR`. A FITS
/// string holds printable ASCII and fits one card, so a middle dot becomes a
/// hyphen, any other character outside ASCII becomes `?`, and the label is
/// cut to 68 characters.
fn fits_label(label: &str) -> String {
    label
        .chars()
        .map(|character| match character {
            '·' => '-',
            ' '..='~' => character,
            _ => '?',
        })
        .take(68)
        .collect()
}

#[cfg(test)]
mod tests;
