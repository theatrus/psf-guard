//! Queueing compositions: starting one from a request, putting it in the
//! line or the quick lane, and preparing it again at its turn.

#[allow(unused_imports)]
use crate::server::stack_preview::host::StackHost;
use super::super::{
    StackJobState, MAX_REMEMBERED_JOBS, SEIZA_COMPOSE_OUTPUT_VERSION, SEIZA_STACKING_OUTPUT_VERSION,
};
use super::prepare::prepare_color_job_with_mosaic_solve;
use super::run::run_color_job;
use super::storage::{color_job_artifacts_exist, color_manifest_path};
use super::{
    emission, PreparedColorJob, StackColorJob, StackColorProgress, StackColorProgressState,
    StackColorRequest, SEIZA_BACKGROUND_VERSION, STACK_COLOR_CACHE_VERSION,
};
use crate::concurrency::Stop;
use crate::server::state::AppState;
use psf_guard_api::error::AppError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Whether a composition runs in the quick lane, beside the stack line: a
/// person's, preparing nothing at length. One whose inputs another queued or
/// running composition is preparing now waits in the line instead, so two
/// never write the same cached inputs at once. Automatic compositions follow
/// the builds they depend on in the line.
fn takes_quick_lane<S: StackHost>(state: &S, prepared: &PreparedColorJob) -> bool {
    if prepared.public.automatic || !prepared.runs_quickly() {
        return false;
    }
    prepared.inputs_cached()
        || !prepared
            .public
            .linear_input_id
            .as_deref()
            .is_some_and(|input_id| {
                state
                    .jobs
                    .stack_previews
                    .color_inputs_in_flight(input_id, &prepared.public.job_id)
            })
}

/// The composition a request is while it is prepared, under `job_id`.
pub(in crate::server::stack_preview) fn preparing_color_job(
    database_id: &str,
    project_id: i32,
    request: &StackColorRequest,
    job_id: String,
) -> StackColorJob {
    let label = emission::label(request);
    let channels = emission::required(request).len();
    StackColorJob {
        comet: None,
        automatic_palette: request.automatic_palette,
        stars: request.stars,
        narrowband_resolution: None,
        narrowband_balance: None,
        continuum: Vec::new(),
        automatic: false,
        schema_version: 1,
        job_id,
        database_id: database_id.to_string(),
        project_id,
        target_id: request.target_id,
        target_name: String::new(),
        kind: request.kind,
        combination: request.combination,
        palette: request.palette,
        preparing: Some(label.clone()),
        label,
        source_family_key: String::new(),
        state: StackJobState::Preparing,
        phase: "Preparing".into(),
        processed_channels: 0,
        total_channels: channels,
        progress: StackColorProgress::default(),
        created_unix_seconds: chrono::Utc::now().timestamp(),
        artifact_revision: String::new(),
        cache_version: STACK_COLOR_CACHE_VERSION,
        stacking_version: SEIZA_STACKING_OUTPUT_VERSION.into(),
        compose_version: SEIZA_COMPOSE_OUTPUT_VERSION.into(),
        background_version: SEIZA_BACKGROUND_VERSION.into(),
        deconvolution_version: String::new(),
        linear_input_id: None,
        sources: Vec::new(),
        crop: request.crop,
        crop_report: None,
        processing: request.processing.clone(),
        resolved_input_stretches: BTreeMap::new(),
        resolved_input_deconvolutions: BTreeMap::new(),
        resolved_input_rc_astro: BTreeMap::new(),
        input_rc_astro_ids: BTreeMap::new(),
        input_deconvolution_ids: BTreeMap::new(),
        channel_tools_version: 0,
        followed_channel_processing: BTreeMap::new(),
        color_rc_astro_id: None,
        resolved_color_rc_astro: None,
        resolved_output_stretches: Vec::new(),
        resolved_backgrounds: BTreeMap::new(),
        resolved_background_protection: BTreeMap::new(),
        background_protection_fallbacks: BTreeMap::new(),
        color_calibration_basis: None,
        color_calibration: None,
        preview_url: String::new(),
        fits_url: String::new(),
        error: None,
        outdated: false,
        outdated_reason: None,
        replaced_by: Vec::new(),
    }
}

/// Queue a prepared composition, or hand back the same one already queued,
/// running, or finished. A person's composition that takes the worker makes
/// automatic work yield; one in the quick lane runs beside the builds.
pub(in crate::server::stack_preview) fn start_prepared_color<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<crate::server::database_context::DatabaseContext>,
    project_id: i32,
    request: &StackColorRequest,
    mut prepared: PreparedColorJob,
    placement: super::super::build_set::Placement,
) -> Result<StackColorJob, AppError> {
    let person = !placement.automatic;
    if let Some(existing) = state.stack_previews().get_color(&prepared.public.job_id) {
        if matches!(
            existing.state,
            StackJobState::Queued | StackJobState::Running
        ) {
            // The same composition is already under way for the automatic
            // refresh: it is now the user's, and other automatic work yields.
            if existing.automatic && person {
                state.stack_previews().adopt(&existing.job_id);
                super::super::interrupt_automatic(state);
            }
            return Ok(state
                .jobs
                .stack_previews
                .get_color(&existing.job_id)
                .unwrap_or(existing));
        }
        if !request.force
            && existing.state == StackJobState::Completed
            && color_job_artifacts_exist(&prepared.stack_root, &existing)
        {
            let existing = mark_color_reused(existing);
            state
                .jobs
                .stack_previews
                .persist_latest_color(&prepared.stack_root, &existing)
                .map_err(AppError::InternalError)?;
            let _ = state.stack_previews().insert_color(existing.clone());
            return Ok(existing);
        }
    }
    let manifest = color_manifest_path(&prepared.stack_root, &prepared.public.job_id);
    if !request.force
        && let Ok(bytes) = std::fs::read(&manifest)
        && let Ok(existing) = serde_json::from_slice::<StackColorJob>(&bytes)
        && existing.state == StackJobState::Completed
        && color_job_artifacts_exist(&prepared.stack_root, &existing)
    {
        let existing = mark_color_reused(existing);
        state
            .jobs
            .stack_previews
            .persist_latest_color(&prepared.stack_root, &existing)
            .map_err(AppError::InternalError)?;
        let _ = state.stack_previews().insert_color(existing.clone());
        return Ok(existing);
    }

    prepared.public.automatic = placement.automatic;
    let response = prepared.public.clone();
    if !state.stack_previews().insert_color(response.clone()) {
        return Err(AppError::BadRequest(format!(
            "At most {MAX_REMEMBERED_JOBS} color preview jobs may be active at once"
        )));
    }
    let origin = super::super::journal::JournaledStackJob::color(
        &ctx.id,
        project_id,
        request,
        Some(&response.job_id),
        placement.automatic,
    );
    // Real work is queued. A composition in the quick lane runs beside the
    // builds; one in the line takes the worker, so automatic work yields.
    if !enqueue_color_job(Arc::clone(state), prepared, request, origin, placement.slot) && person {
        super::super::interrupt_automatic(state);
    }
    Ok(response)
}

fn mark_color_reused(mut job: StackColorJob) -> StackColorJob {
    job.phase = "Reused cached color preview".into();
    job.progress.active_phase = None;
    job.progress.current_role = None;
    job.progress.current_stage = None;
    job.progress.stage_count = None;
    for phase in &mut job.progress.phases {
        if phase.state == StackColorProgressState::Completed {
            phase.state = StackColorProgressState::Reused;
        }
    }
    job
}

/// Queue a composition: in the quick lane when [`takes_quick_lane`] says so,
/// otherwise in the stack line. Returns whether it went to the quick lane.
pub(in crate::server::stack_preview) fn enqueue_color_job<S: StackHost>(
    state: Arc<S>,
    prepared: PreparedColorJob,
    request: &StackColorRequest,
    origin: super::super::journal::JournaledStackJob,
    slot: Option<&str>,
) -> bool {
    let quick = takes_quick_lane(&state, &prepared);
    let spec = ColorRequest {
        job_id: prepared.public.job_id.clone(),
        database_id: prepared.public.database_id.clone(),
        project_id: prepared.public.project_id,
        request: request.clone(),
    };
    let lane = if quick {
        super::super::Lane::Quick
    } else {
        super::super::Lane::Main
    };
    submit_color(state, spec, lane, origin, prepared.public.automatic, slot);
    quick
}

/// Put a composition in the line from its request. An automatic
/// composition that a person's work stops goes back in the line as its
/// request, and its finished RC-Astro steps stay cached.
fn submit_color<S: StackHost>(
    state: Arc<S>,
    spec: ColorRequest,
    lane: super::super::Lane,
    origin: super::super::journal::JournaledStackJob,
    automatic: bool,
    slot: Option<&str>,
) {
    let job_id = spec.job_id.clone();
    // A composition stops while it waits for the worker, and while it runs
    // at its next channel or step; a running RC-Astro tool is killed.
    let cancel = state.stack_previews().track_job(&job_id);
    state
        .jobs
        .stack_previews
        .remember_origin(&job_id, origin.clone());
    // A server stop waits for a running composition to reach its next stop
    // point; the journal brings it back, and its finished RC-Astro steps
    // stay cached.
    let work = state.shutdown().hold(format!(
        "color composition for project {} (db={})",
        spec.project_id, spec.database_id
    ));
    let (failed_job, stopped_job) = (job_id.clone(), job_id.clone());
    let again = (spec.clone(), origin);
    let submission = super::super::Submission::<ColorWork>::new(
        "a color composition",
        &spec,
        move |state, composed| {
            if let Err(error) = composed {
                state.stack_previews().update_color(&failed_job, |job| {
                    job.state = StackJobState::Failed;
                    job.phase = "Color worker failed".into();
                    job.error = Some(format!("Color worker failed: {error}"));
                });
            }
        },
        move |state| {
            state.stack_previews().update_color(&stopped_job, |job| {
                job.state = StackJobState::Cancelled;
                job.phase = "Stopped before composing".into();
            });
        },
    )
    .map(|submission| {
        let (job_id, cancel) = (job_id.clone(), cancel.clone());
        // A stop that lands as its turn comes still keeps it from starting.
        let start_stop = cancel.clone();
        submission
            .starting_with(move |_| !start_stop.requested())
            .finally(move |state, ending| {
                if let crate::server::job_line::Ending::Panicked(error) = ending {
                    state.stack_previews().update_color(&job_id, |job| {
                        job.state = StackJobState::Failed;
                        job.phase = "Color worker failed".into();
                        job.error = Some(format!("Color worker panicked: {error}"));
                    });
                }
                state.stack_previews().forget_job_of(&job_id, &cancel);
                drop(work);
                if state.stack_previews().line.take_preempted(&job_id)
                    && !state.shutdown().is_stopping()
                    && requeue_stopped_color(state, &job_id)
                {
                    let (spec, mut origin) = again;
                    // A person may have adopted it while it stopped.
                    let automatic = state.stack_previews().is_automatic(&job_id);
                    origin.set_automatic(automatic);
                    submit_color(Arc::clone(state), spec, lane, origin, automatic, None);
                    if automatic {
                        state
                            .jobs
                            .stack_previews
                            .line
                            .move_ahead_of_automatic(&job_id);
                    }
                }
            })
    });
    match submission {
        Ok(submission) => {
            super::super::submit_entry(
                &state,
                super::super::Entry::new(&job_id, lane, cancel, Box::new(submission))
                    .tier(super::super::tier_of(automatic)),
                slot,
            );
        }
        Err(error) => {
            state.stack_previews().update_color(&job_id, |job| {
                job.state = StackJobState::Failed;
                job.error = Some(error);
            });
            state.stack_previews().forget_job_of(&job_id, &cancel);
        }
    }
}

/// Make a composition that a person's work stopped queued again. False
/// when it did not stop, such as one that finished before the stop
/// reached it: it is not queued again.
fn requeue_stopped_color<S: StackHost>(state: &S, job_id: &str) -> bool {
    let mut requeued = false;
    state.stack_previews().update_color(job_id, |job| {
        if job.state != StackJobState::Cancelled {
            return;
        }
        job.state = StackJobState::Queued;
        job.error = None;
        job.phase = "Queued".into();
        requeued = true;
    });
    requeued
}

/// A color composition on the line.
struct ColorWork;

impl super::super::LineWork for ColorWork {
    type Spec = ColorRequest;
    type Output = ();
    /// It reads this server's catalog to prepare the composition at its
    /// turn, reads the channel stacks from the stack cache, records its
    /// progress on the composition, and writes the color index itself.
    const NEEDS: super::super::Needs = super::super::Needs::ThisServer;

    fn execute(spec: ColorRequest, worker: &super::super::Worker<'_>) {
        let state = worker.server();
        if let Some(prepared) = prepare_color_at_turn(&spec, state, worker.stop_flag()) {
            run_color_job(state, prepared, worker.stop_flag().clone());
        }
    }
}

/// A composition in the line: its request, prepared at its turn.
#[derive(Clone, Serialize, Deserialize)]
struct ColorRequest {
    /// The id the composition was listed under when it was previewed.
    job_id: String,
    database_id: String,
    project_id: i32,
    request: StackColorRequest,
}

/// Prepare a composition again from its request, from the channel stacks
/// as they are now. Returns the prepared composition when it is the one
/// that was previewed. When its sources changed while it waited, the
/// request becomes another composition: that one is queued, or a matching
/// finished one is reused, and the previewed record points to it. A
/// composition that cannot be prepared fails with the reason.
fn prepare_color_at_turn<S: StackHost>(
    spec: &ColorRequest,
    state: &Arc<S>,
    stop: &Stop,
) -> Option<PreparedColorJob> {
    let fail = |error: String| {
        state.stack_previews().update_color(&spec.job_id, |job| {
            job.state = StackJobState::Failed;
            job.phase = "Could not be prepared".into();
            job.error = Some(error);
        });
    };
    let Some(ctx) = state.get_database(&spec.database_id) else {
        fail("The database was removed while the composition waited".into());
        return None;
    };
    let prepared = match prepare_color_job_with_mosaic_solve(
        state,
        &ctx,
        spec.project_id,
        &spec.request,
        super::super::job_priority(state.stack_previews().is_automatic(&spec.job_id)),
    ) {
        Ok(prepared) => prepared,
        Err(error) => {
            fail(error.message());
            return None;
        }
    };
    if prepared.public.job_id == spec.job_id {
        return Some(prepared);
    }
    // Stopped while it was read, or the server is stopping: no other
    // composition takes its place. A preempted one goes back in the line
    // as its request.
    if stop.requested() || state.shutdown().is_stopping() {
        state.stack_previews().update_color(&spec.job_id, |job| {
            job.state = StackJobState::Cancelled;
            job.phase = "Stopped before composing".into();
        });
        return None;
    }
    let automatic = state.stack_previews().is_automatic(&spec.job_id);
    let placement = super::super::build_set::Placement {
        automatic,
        ..Default::default()
    };
    match start_prepared_color(
        state,
        &ctx,
        spec.project_id,
        &spec.request,
        prepared,
        placement,
    ) {
        Ok(became) => {
            tracing::info!(
                job_id = spec.job_id,
                became = became.job_id,
                "A queued composition's sources changed while it waited; it runs as a new composition"
            );
            state.stack_previews().update_color(&spec.job_id, |job| {
                job.state = StackJobState::Replaced;
                job.replaced_by = vec![became.job_id.clone()];
                job.phase = "Queued".into();
            });
            // It keeps the turn the previewed composition had: a person's
            // next, an automatic one ahead of the other automatic work.
            if automatic {
                state
                    .jobs
                    .stack_previews
                    .line
                    .move_ahead_of_automatic(&became.job_id);
            } else {
                state.stack_previews().move_in_line(&became.job_id, 0);
            }
        }
        Err(error) => fail(error.message()),
    }
    None
}

/// The error a composition ends with when it is stopped, read back so the
/// card says it stopped rather than that it failed.
const COLOR_STOPPED: &str = "Stopped";

/// Where a running composition may stop: between channels and steps.
pub(super) struct ColorStop {
    pub(super) cancel: Stop,
}

impl ColorStop {
    pub(super) fn stopped(&self) -> bool {
        self.cancel.requested()
    }

    pub(super) fn check(&self) -> Result<(), String> {
        if self.stopped() {
            Err(COLOR_STOPPED.into())
        } else {
            Ok(())
        }
    }

    /// Kills a running RC-Astro tool when the composition is stopped.
    pub(super) fn signal(&self) -> seiza_stacking::CancelSignal {
        seiza_stacking::CancelSignal::from(self.cancel.clone())
    }
}

#[cfg(test)]
mod tests;
