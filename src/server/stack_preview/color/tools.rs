//! A composition's tool steps: each channel's deconvolution and RC-Astro
//! tools on its own stack, and the RC-Astro chain on the color channels.

use super::compose::validate_mono;
use super::identity::color_channel_roles;
use super::progress::ColorProgressTracker;
use super::queue::ColorStop;
use super::{ColorRcAstroPlan, StackColorJob, StackColorProgressPhase, StackColorRcAstroResult};
use crate::server::stack_preview::host::StackHost;
use psf_studio_core::color::StackColorRole;
use seiza_stacking::{FitsFrame, LinearImage};
use std::collections::BTreeMap;
use std::path::Path as FsPath;

/// What every step of a color job reads: the job, the folder its stacks
/// are kept in, where it reports progress, and its stop.
pub(super) struct ColorStep<'a, S: StackHost> {
    pub(super) job: &'a StackColorJob,
    pub(super) stack_root: &'a FsPath,
    pub(super) progress: &'a ColorProgressTracker<'a, S>,
    pub(super) stop: &'a ColorStop,
}

impl<S: StackHost> Clone for ColorStep<'_, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: StackHost> Copy for ColorStep<'_, S> {}

/// Run each channel's deconvolution and RC-Astro tools on its own stack and
/// put the result in its place. Deconvolution comes from, or goes to, the
/// cache its channel card uses (`input_deconvolution_ids`); RC-Astro caches
/// each step under the card's chain ids. A channel without tools is left as
/// it is.
pub(super) fn run_channel_tools<S: StackHost>(
    step: ColorStep<'_, S>,
    pool: &psf_stacking::concurrency::ComputePool,
    frames: &mut BTreeMap<StackColorRole, FitsFrame>,
    rc_astro_schemas: &BTreeMap<StackColorRole, Vec<(String, seiza_stacking::ExternalToolSchema)>>,
    rc_astro_chains: &BTreeMap<StackColorRole, Vec<String>>,
    resolved_deconvolutions: &mut BTreeMap<
        StackColorRole,
        super::super::stretch::StackDeconvolutionResult,
    >,
    resolved_rc_astro: &mut BTreeMap<StackColorRole, StackColorRcAstroResult>,
) -> Result<(), String> {
    let ColorStep {
        job,
        stack_root,
        progress,
        stop,
    } = step;
    let state = progress.state;
    let processing = job.processing.as_ref();
    if job.input_deconvolution_ids.is_empty() {
        progress.skip(
            StackColorProgressPhase::DeconvolvingInputs,
            "Input deconvolution skipped (disabled)",
        );
    } else {
        for source in &job.sources {
            let Some(deconvolution_id) = job.input_deconvolution_ids.get(&source.role) else {
                continue;
            };
            let request = processing
                .and_then(|processing| processing.input_deconvolutions.get(&source.role))
                .copied()
                .ok_or_else(|| {
                    format!("{} deconvolution settings are missing", source.role.label())
                })?;
            stop.check()?;
            let role_label = source.role.label();
            // A cached RC-Astro result already includes the deconvolution
            // under it, so the deconvolution need not run, or even be
            // cached, again.
            let chain_cached = rc_astro_chains
                .get(&source.role)
                .zip(processing.and_then(|processing| processing.input_rc_astro.get(&source.role)))
                .is_some_and(|(chain, config)| {
                    super::super::rc_astro::rc_astro_chain_cached(stack_root, chain, config)
                });
            if chain_cached {
                progress.begin(
                    StackColorProgressPhase::DeconvolvingInputs,
                    format!("Reusing {role_label} RC-Astro result, deconvolution included"),
                    Some(source.role),
                    None,
                );
                if let Some(result) = super::super::stretch::deconvolution_result(
                    stack_root,
                    deconvolution_id,
                    request,
                ) {
                    resolved_deconvolutions.insert(source.role, result.clone());
                    state.stack_previews().update_color(&job.job_id, |current| {
                        current
                            .resolved_input_deconvolutions
                            .insert(source.role, result);
                    });
                }
                progress.advance(StackColorProgressPhase::DeconvolvingInputs, 1);
                continue;
            }
            let frame = frames
                .get_mut(&source.role)
                .ok_or_else(|| format!("{role_label} source was not loaded"))?;
            let result = if let Some((cached, result)) =
                super::super::stretch::cached_deconvolution(stack_root, deconvolution_id, request)?
            {
                progress.begin(
                    StackColorProgressPhase::DeconvolvingInputs,
                    format!("Reusing {role_label} deconvolution"),
                    Some(source.role),
                    None,
                );
                validate_mono(&cached.image, source.role)?;
                frame.image = cached.image;
                result
            } else {
                progress.begin(
                    StackColorProgressPhase::DeconvolvingInputs,
                    format!("Deconvolving {role_label}"),
                    Some(source.role),
                    None,
                );
                let (restored, result) = pool
                    .install(|| {
                        crate::server::stack_preview::color_steps::deconvolve(&frame.image, request)
                    })
                    .map_err(|error| format!("Failed to deconvolve {role_label}: {error}"))?;
                super::super::stretch::store_deconvolution(
                    stack_root,
                    deconvolution_id,
                    &restored,
                    &frame.headers,
                    &result,
                )?;
                frame.image = restored;
                result
            };
            resolved_deconvolutions.insert(source.role, result.clone());
            state.stack_previews().update_color(&job.job_id, |current| {
                current
                    .resolved_input_deconvolutions
                    .insert(source.role, result);
            });
            progress.advance(StackColorProgressPhase::DeconvolvingInputs, 1);
        }
        progress.finish(StackColorProgressPhase::DeconvolvingInputs);
    }

    if rc_astro_chains.is_empty() {
        progress.skip(
            StackColorProgressPhase::RcAstroInputs,
            "RC-Astro input processing skipped (disabled)",
        );
        return Ok(());
    }
    for source in &job.sources {
        let Some(chain) = rc_astro_chains.get(&source.role) else {
            continue;
        };
        let config = processing
            .and_then(|processing| processing.input_rc_astro.get(&source.role))
            .ok_or_else(|| format!("{} RC-Astro settings are missing", source.role.label()))?;
        let schemas = rc_astro_schemas
            .get(&source.role)
            .ok_or_else(|| "RC-Astro tool schemas are missing".to_string())?;
        let frame = frames
            .get_mut(&source.role)
            .ok_or_else(|| format!("{} source was not loaded", source.role.label()))?;
        let steps = config.steps.len();
        let outcome = pool.install(|| {
            crate::server::stack_preview::color_steps::run_tool_chain(
                psf_guard_workers::workers::rc_astro::RcAstroRunner {
                    workers: state.workers(),
                    person: !job.automatic,
                },
                psf_studio_core::tools::chain::ChainSteps {
                    stack_root,
                    chain_ids: chain,
                    config,
                    schemas,
                },
                &frame.image,
                &frame.headers,
                // A stop kills the tool in hand; the steps it finished stay
                // cached for the next composition and the channel's card.
                Some(&stop.signal()),
                |crate::server::stack_preview::color_steps::ToolEvent::Running {
                     label,
                     fraction,
                 }| {
                    let percent = (fraction.clamp(0.0, 1.0) * 100.0).round() as u8;
                    progress.begin(
                        StackColorProgressPhase::RcAstroInputs,
                        format!("{}: {label} ({percent}%)", source.role.label()),
                        Some(source.role),
                        None,
                    );
                    progress.partial(steps, fraction);
                },
                &mut || stop.check(),
            )
        })?;
        let id = chain
            .last()
            .ok_or_else(|| "RC-Astro chain is empty".to_string())?;
        let result = StackColorRcAstroResult {
            fits_url: format!(
                "/api/db/{}/stack-previews/rc-astro/{id}/fits",
                job.database_id
            ),
            stars_fits_url: outcome.result.has_stars.then(|| {
                format!(
                    "/api/db/{}/stack-previews/rc-astro/{id}/fits?stars=true",
                    job.database_id
                )
            }),
            result: outcome.result,
        };
        frame.image = outcome.image;
        resolved_rc_astro.insert(source.role, result.clone());
        state.stack_previews().update_color(&job.job_id, |current| {
            current.resolved_input_rc_astro.insert(source.role, result);
        });
        progress.advance(StackColorProgressPhase::RcAstroInputs, steps);
    }
    progress.finish(StackColorProgressPhase::RcAstroInputs);
    Ok(())
}

/// Run (or reuse) the RC-Astro chain on the aligned, normalized color
/// channels as one three-channel image, and put each channel back. Every
/// step is cached under `plan.chain`, so a stop keeps the finished ones.
pub(super) fn run_color_rc_astro<S: StackHost>(
    workers: &psf_guard_workers::workers::Workers,
    step: ColorStep<'_, S>,
    plan: &ColorRcAstroPlan,
    config: &super::super::rc_astro::RcAstroProcessing,
    images: &mut BTreeMap<StackColorRole, LinearImage>,
    reference_headers: &[(String, seiza_fits::HeaderValue)],
) -> Result<StackColorRcAstroResult, String> {
    let ColorStep {
        job,
        stack_root,
        progress,
        stop,
    } = step;
    let roles = color_channel_roles(job.kind, job.palette);
    let channels = roles
        .iter()
        .map(|role| {
            images
                .get(role)
                .ok_or_else(|| format!("{} normalized image is missing", role.label()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let (width, height) = (channels[0].width, channels[0].height);
    if channels
        .iter()
        .any(|image| (image.width, image.height, image.channels) != (width, height, 1))
    {
        return Err("The color channels are not on one grid".into());
    }
    let mut data = vec![0.0f32; width * height * 3];
    for (channel, image) in channels.iter().enumerate() {
        for (pixel, sample) in image.data.iter().enumerate() {
            data[pixel * 3 + channel] = *sample;
        }
    }
    let combined = LinearImage::new(width, height, 3, data).map_err(|error| error.to_string())?;
    let steps = config.steps.len();
    let reused = super::super::rc_astro::rc_astro_chain_cached(stack_root, &plan.chain, config);
    progress.begin(
        StackColorProgressPhase::RcAstroColor,
        if reused {
            "Reusing RC-Astro on the color channels"
        } else {
            "Processing the color channels with RC-Astro"
        },
        None,
        None,
    );
    let outcome = super::super::rc_astro::apply_rc_astro(
        psf_guard_workers::workers::rc_astro::RcAstroRunner {
            workers,
            person: !job.automatic,
        },
        psf_studio_core::tools::chain::ChainSteps {
            stack_root,
            chain_ids: &plan.chain,
            config,
            schemas: &plan.schemas,
        },
        &combined,
        reference_headers,
        &mut |label, fraction| {
            let percent = (fraction.clamp(0.0, 1.0) * 100.0).round() as u8;
            progress.begin(
                StackColorProgressPhase::RcAstroColor,
                format!("Color channels: {label} ({percent}%)"),
                None,
                None,
            );
            progress.partial(steps, fraction);
        }, // A stop kills the tool in hand; the steps it finished stay cached.
        Some(&stop.signal()),
        &mut || stop.check(),
    )?;
    drop(combined);
    // A palette without SII sent OIII twice; the first copy is kept.
    for (channel, role) in roles.iter().enumerate() {
        if roles[..channel].contains(role) {
            continue;
        }
        let plane = outcome
            .image
            .data
            .iter()
            .skip(channel)
            .step_by(3)
            .copied()
            .collect();
        images.insert(
            *role,
            LinearImage::new(width, height, 1, plane).map_err(|error| error.to_string())?,
        );
    }
    if reused {
        progress.reuse(
            StackColorProgressPhase::RcAstroColor,
            "Reused RC-Astro on the color channels",
        );
    } else {
        progress.advance(StackColorProgressPhase::RcAstroColor, steps);
        progress.finish(StackColorProgressPhase::RcAstroColor);
    }
    let id = plan
        .chain
        .last()
        .ok_or_else(|| "RC-Astro chain is empty".to_string())?;
    Ok(StackColorRcAstroResult {
        fits_url: format!(
            "/api/db/{}/stack-previews/rc-astro/{id}/fits",
            job.database_id
        ),
        stars_fits_url: None,
        result: outcome.result,
    })
}

#[cfg(test)]
mod tests;
