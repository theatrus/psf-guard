//! Running a composition as a job: the run itself, the record of how it
//! ended, and the steps its memory estimate counts.

#[allow(unused_imports)]
use crate::server::stack_preview::host::StackHost;
use super::super::{color_memory, StackJobState};
use super::compose::{compose_color, ColorPlans};
use super::progress::ColorProgressTracker;
use super::queue::ColorStop;
use super::sources::{load_latest_stacks, validate_current_color_sources};
use super::storage::persist_color_manifest;
use super::{PreparedColorJob, StackColorJob, StackColorProgressPhase, StackColorProgressState};
use crate::concurrency::Stop;
use crate::server::state::AppState;
use std::path::Path as FsPath;
use std::sync::Arc;

pub(super) fn run_color_job<S: StackHost>(state: &Arc<S>, prepared: PreparedColorJob, cancel: Stop) {
    let stop = ColorStop { cancel };
    let job_id = prepared.public.job_id.clone();
    state.stack_previews().update_color(&job_id, |job| {
        job.state = StackJobState::Running;
        job.phase = "Loading channel stacks".into();
    });
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // A mono rebuild ahead in the shared queue may have replaced a
        // selected revision while this color job waited for the permit.
        let ctx = state
            .get_database(&prepared.public.database_id)
            .ok_or_else(|| "The color source database is no longer available".to_string())?;
        let latest = load_latest_stacks(&ctx, prepared.public.project_id)
            .map_err(|error| format!("Failed to validate color sources: {error:?}"))?;
        validate_current_color_sources(&prepared.public, &latest)?;
        compose_color(
            state,
            &prepared.public,
            &prepared.stack_root,
            ColorPlans {
                background_regions: &prepared.background_regions,
                rc_astro_schemas: &prepared.rc_astro_schemas,
                rc_astro_chains: &prepared.rc_astro_chains,
                color_rc_astro: &prepared.color_rc_astro,
                color_calibration: prepared.color_calibration.as_ref(),
                stars_plan: prepared.stars_plan.as_ref(),
                comet_join: prepared.comet_join.as_ref(),
            },
            &stop,
        )
    }));
    let progress = ColorProgressTracker {
        state,
        job_id: &job_id,
    };
    match result {
        Ok(Ok(())) => {
            progress.begin(
                StackColorProgressPhase::PublishingArtifacts,
                "Publishing cached artifacts",
                None,
                None,
            );
            if let Some(mut completed) = state.stack_previews().get_color(&job_id) {
                finish_color_job(&mut completed);
                // A composition that ran beside a build of its own target can
                // finish after that build replaced one of its channels. The
                // newer color follows that build, so this one is kept but
                // does not take the card back.
                let superseded = state
                    .get_database(&completed.database_id)
                    .and_then(|ctx| load_latest_stacks(&ctx, completed.project_id).ok())
                    .is_some_and(|latest| {
                        validate_current_color_sources(&completed, &latest).is_err()
                    });
                if superseded {
                    tracing::info!(
                        job_id,
                        "Color composition finished after a newer channel stack; the card keeps the newer one"
                    );
                }
                let persisted =
                    persist_color_manifest(&prepared.stack_root, &completed).and_then(|()| {
                        if superseded {
                            Ok(())
                        } else {
                            state
                                .jobs
                                .stack_previews
                                .persist_latest_color(&prepared.stack_root, &completed)
                        }
                    });
                match persisted {
                    Ok(()) => {
                        let _ = state.stack_previews().insert_color(completed);
                        state.stack_previews().prune_cache(&prepared.stack_root);
                    }
                    Err(error) => {
                        tracing::warn!("Failed to publish color preview: {error}");
                        state.stack_previews().update_color(&job_id, |job| {
                            job.state = StackJobState::Failed;
                            job.phase = "Publishing color preview failed".into();
                            job.error = Some(error);
                            if let Some(entry) = job.progress.phases.iter_mut().find(|entry| {
                                entry.phase == StackColorProgressPhase::PublishingArtifacts
                            }) {
                                entry.state = StackColorProgressState::Failed;
                            }
                        });
                    }
                }
            }
        }
        // A stop kills a running tool, whose own complaint is not the
        // reason: the stop is.
        Ok(Err(_)) if stop.stopped() => {
            let phase = if state.shutdown().is_stopping() {
                "Stopped for the server stop; it resumes after the restart"
            } else {
                "Stopped"
            };
            state.stack_previews().update_color(&job_id, |job| {
                job.state = StackJobState::Cancelled;
                job.phase = phase.into();
                job.progress.active_phase = None;
                job.progress.partial_units = 0.0;
            });
        }
        Ok(Err(error)) => {
            progress.fail_active();
            state.stack_previews().update_color(&job_id, |job| {
                job.state = StackJobState::Failed;
                job.phase = "Color preview failed".into();
                job.error = Some(error);
            });
        }
        Err(_) => {
            progress.fail_active();
            state.stack_previews().update_color(&job_id, |job| {
                job.state = StackJobState::Failed;
                job.phase = "Color worker failed".into();
                job.error = Some("Color worker panicked".into());
            });
        }
    }
    // A failed combined build still has fit reports worth inspecting. It
    // must not replace the latest completed preview.
    if prepared.public.combination.is_some()
        && let Some(job) = state.stack_previews().get_color(&job_id)
        && matches!(job.state, StackJobState::Failed | StackJobState::Cancelled)
        && let Err(error) = persist_color_manifest(&prepared.stack_root, &job)
    {
        tracing::warn!("Failed to retain continuum diagnostics: {error}");
    }
}

fn finish_color_job(job: &mut StackColorJob) {
    if let Some(entry) = job
        .progress
        .phases
        .iter_mut()
        .find(|entry| entry.phase == StackColorProgressPhase::PublishingArtifacts)
    {
        let remaining = entry.total_units.saturating_sub(entry.completed_units);
        entry.completed_units = entry.total_units;
        entry.state = StackColorProgressState::Completed;
        job.progress.completed_units += remaining;
    }
    job.state = StackJobState::Completed;
    job.phase = if job.continuum.iter().any(|r| r.status == "skipped") {
        "Color preview ready with warnings"
    } else {
        "Color preview ready"
    }
    .into();
    job.progress.active_phase = None;
    job.progress.current_role = None;
    job.progress.current_stage = None;
    job.progress.stage_count = None;
}

/// An RC-Astro chain: its step ids, its steps, and the schema each tool
/// runs with.
type ToolChain<'a> = (
    &'a [String],
    &'a super::super::rc_astro::RcAstroProcessing,
    &'a [(String, seiza_stacking::ExternalToolSchema)],
);

/// The steps `job` runs, for its memory estimate. A tool step counts the
/// RC-Astro process when its result is not cached and this server would
/// run it.
pub(super) fn color_memory_plan<S: StackHost>(
    state: &S,
    job: &StackColorJob,
    stack_root: &FsPath,
    reused_inputs: bool,
    plans: ColorPlans<'_>,
) -> color_memory::ColorMemoryPlan {
    let ColorPlans {
        rc_astro_schemas,
        rc_astro_chains,
        color_rc_astro,
        color_calibration,
        stars_plan,
        ..
    } = plans;
    let calibration = color_calibration.is_some();
    use color_memory::ToolRun;
    let processing = job.processing.as_ref();
    let tool = |chains: &[ToolChain<'_>]| {
        let runs_here = chains.iter().any(|(chain, config, schemas)| {
            !super::super::rc_astro::rc_astro_chain_cached(stack_root, chain, config)
                && config.steps.iter().any(|step| {
                    // A step with no schema fails before any tool runs.
                    schemas
                        .iter()
                        .find(|(tool, _)| *tool == step.provider)
                        .is_some_and(|(_, schema)| state.workers().step_runs_here(schema))
                })
        });
        if runs_here {
            ToolRun::Here
        } else {
            ToolRun::Elsewhere
        }
    };
    let input_chains = rc_astro_chains
        .iter()
        .filter_map(|(role, chain)| {
            let config = processing?.input_rc_astro.get(role)?;
            let schemas = rc_astro_schemas.get(role)?;
            Some((chain.as_slice(), config, schemas.as_slice()))
        })
        .collect::<Vec<_>>();
    let color_chain = processing
        .and_then(|processing| processing.color_rc_astro.as_ref())
        .filter(|_| !color_rc_astro.chain.is_empty());
    color_memory::ColorMemoryPlan {
        channels: job.sources.len(),
        calibration,
        input_deconvolution: !reused_inputs && !job.input_deconvolution_ids.is_empty(),
        input_rc_astro: (!reused_inputs && !input_chains.is_empty()).then(|| tool(&input_chains)),
        emission: processing.is_some_and(|processing| processing.emission.is_some()),
        color_rc_astro: color_chain.map(|config| {
            tool(&[(
                color_rc_astro.chain.as_slice(),
                config,
                color_rc_astro.schemas.as_slice(),
            )])
        }),
        stars: stars_plan.map(|plan| {
            let rgb = plan.calibration.is_some();
            let mut chains = vec![(
                plan.nebula_chain.as_slice(),
                &plan.config,
                plan.schemas.as_slice(),
            )];
            if rgb {
                chains.push((
                    plan.rgb_chain.as_slice(),
                    plan.rgb_config.as_ref().unwrap_or(&plan.config),
                    plan.schemas.as_slice(),
                ));
                if let Some(preparation) = &plan.rgb_preparation {
                    chains.push((
                        preparation.chain.as_slice(),
                        &preparation.config,
                        preparation.schemas.as_slice(),
                    ));
                }
            }
            color_memory::StarsMemory {
                rgb,
                tool: tool(&chains),
            }
        }),
    }
}
