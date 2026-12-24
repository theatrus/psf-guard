//! A mono stack build: choosing each channel's reference, stacking its
//! groups on the worker, rendering their previews, and publishing what the
//! build made.

use super::*;
use crate::catalog::StackCatalog;
use crate::host::StackHost;
use psf_stacking::fuse::StackPart;
use psf_stacking::ids::DatabaseId;
use psf_stacking::ids::ImageId;
use psf_stacking::stacking::PreparedFusion;

/// Whether every channel reached a state the job cannot improve on. A channel
/// that stopped short is not settled: it is work the stop took away.
pub(super) fn every_channel_settled(job: &StackPreviewJob) -> bool {
    job.groups.iter().all(|group| {
        matches!(
            group.state,
            StackGroupState::Ready | StackGroupState::Skipped | StackGroupState::Error
        )
    })
}

/// Mark whatever has not finished as cancelled. Channels that already produced
/// an artifact keep their Ready state and their preview.
pub(super) fn cancel_unfinished_groups(job: &mut StackPreviewJob) {
    for group in &mut job.groups {
        if matches!(
            group.state,
            StackGroupState::Queued | StackGroupState::Running
        ) {
            group.state = StackGroupState::Cancelled;
            group.phase = "cancelled".into();
            group.live_preview = None;
        }
    }
}

/// Which way up each group's reference frame faces, keyed by group index.
///
/// Every reference frame is read once, before any stacking, so the pier-to-sky
/// mapping learned from a solved channel is available to the channels that were
/// never solved. A frame that cannot be read contributes nothing rather than
/// failing the job; that group falls back to its own exposure.
pub(super) fn reference_anchors<S: StackHost>(
    state: &Arc<S>,
    database_id: &DatabaseId,
    groups: &[PreparedGroup],
    peers: &[PreparedFrame],
) -> HashMap<usize, Option<(bool, &'static str)>> {
    let Some(ctx) = state.catalog(database_id) else {
        return HashMap::new();
    };
    let orient = |reference: &PreparedFrame| {
        let headers = seiza_image_io::read_header(&reference.path)
            .map(|header| header.cards)
            .unwrap_or_default();
        ReferenceOrientation {
            north_up: cached_or_embedded_wcs(&ctx, reference, &headers)
                .and_then(|(wcs, _)| faces_north_up(wcs.cd)),
            west_of_pier: pier_side_from_headers(&headers).and_then(is_west_of_pier),
        }
    };
    let mut orientations = Vec::new();
    for group in groups {
        let Some(reference) = group.frames.first() else {
            continue;
        };
        if group.frames.len() < 2 {
            continue;
        }
        orientations.push((group.index, orient(reference)));
    }
    // Sibling channels stacked in their own jobs vote on the mapping too,
    // as they would have in one job.
    let calibration = calibrate_pier_side(
        &orientations
            .iter()
            .map(|(_, orientation)| *orientation)
            .chain(peers.iter().map(orient))
            .collect::<Vec<_>>(),
    );
    orientations
        .into_iter()
        .map(|(index, orientation)| (index, anchored_north_up(orientation, calibration)))
        .collect()
}

/// A frame's field rotation, from its cached plate solve or, failing that,
/// the WCS in its header. Only the reference choice reads it; registration
/// still measures every frame from its pixels.
pub(super) fn solved_orientation(
    ctx: &dyn StackCatalog,
    frame: &PreparedFrame,
) -> Option<reference::Orientation> {
    let (wcs, _) = cached_or_embedded_wcs(ctx, frame, &[]).or_else(|| {
        let headers = seiza_image_io::read_header(&frame.path)
            .map(|header| header.cards)
            .ok()?;
        cached_or_embedded_wcs(ctx, frame, &headers)
    })?;
    psf_guard_quality::sequence_analysis::field_rotation_from_cd(wcs.cd)
}

/// Put Seiza's choice of reference at the front of every group that will
/// stack, taken from the largest orientation group when the frames' plate
/// solves show more than one. Scores come from the cache where they can; a
/// group where no frame scores keeps its best-graded reference and says so.
pub(super) fn choose_references<S: StackHost>(
    state: &Arc<S>,
    job: &GroupJob<'_>,
    groups: &mut [PreparedGroup],
) {
    let GroupJob {
        database_id,
        job_id,
        stack_root,
        order,
        worker_policy,
        cancel,
        ..
    } = *job;
    let rotation_margin_degrees = job.method.reference_rotation_margin_degrees;
    let ctx = state.catalog(database_id);
    // A fused group's telescopes each have a reference, chosen when their
    // lights are stacked.
    for group in groups
        .iter_mut()
        .filter(|group| group.frames.len() >= 2 && !group.mosaic && group.fusion.is_none())
    {
        if cancel.requested() {
            return;
        }
        let priority = job_priority(state.stack_previews().is_automatic(job_id));
        let budget = psf_stacking::concurrency::plan_workers(
            None,
            worker_policy,
            priority,
            psf_stacking::concurrency::probe_frame_pixels(&group.frames[0].path),
        );
        let lease = state.lease_workers(priority, budget.workers);
        let pool =
            match psf_stacking::concurrency::ComputePool::take("stack-reference", lease.workers) {
                Ok(pool) => pool,
                Err(error) => {
                    tracing::warn!("Reference scoring pool: {error}");
                    continue;
                }
            };
        let index = group.index;
        let Some(scores) =
            reference::scores(&group.frames, stack_root, &pool, cancel, |done, count| {
                state.stack_previews().update(job_id, |job| {
                    job.groups[index].phase = format!("Choosing a reference: frame {done}/{count}");
                });
            })
        else {
            return;
        };
        let orientations = group
            .frames
            .iter()
            .map(|frame| {
                ctx.as_deref()
                    .and_then(|ctx| solved_orientation(ctx, frame))
            })
            .collect::<Vec<_>>();
        let chosen = reference::choose_oriented(&scores, &orientations, rotation_margin_degrees);
        match chosen.index {
            Some(index_chosen) => {
                let image_id = group.frames[index_chosen].image_id;
                let narrowed = chosen.narrowed.map(|(kept, solved)| {
                    format!(
                        "The reference comes from the largest orientation group, which keeps {kept} of {solved} plate-solved frames within the rotation limit"
                    )
                });
                reference::reorder(&mut group.frames, index_chosen, order);
                state.stack_previews().update(job_id, |job| {
                    job.groups[index].reference_image_id = Some(ImageId(image_id));
                    if let Some(narrowed) = &narrowed {
                        add_note(&mut job.groups[index].resume_note, narrowed);
                    }
                });
            }
            None => state.stack_previews().update(job_id, |job| {
                add_note(
                    &mut job.groups[index].resume_note,
                    "No frame could be scored as a reference; the best-graded frame is the reference",
                );
            }),
        }
    }
}

/// Add a sentence to a card's note without losing what is already there.
pub(super) fn add_note(note: &mut Option<String>, sentence: &str) {
    *note = Some(match note.take() {
        Some(previous) if previous.contains(sentence) => previous,
        Some(previous) => format!("{}. {sentence}", previous.trim_end_matches('.')),
        None => sentence.to_string(),
    });
}

/// The core share a build may use: a person's build takes the interactive
/// share, and an automatic refresh the background share, like the other
/// work nobody is waiting on.
pub(super) fn job_priority(automatic: bool) -> psf_stacking::concurrency::Priority {
    if automatic {
        psf_stacking::concurrency::Priority::Background
    } else {
        psf_stacking::concurrency::Priority::Interactive
    }
}

/// Stack each channel of a prepared build, recording how each one went.
pub(super) fn execute_build<S: StackHost>(
    prepared: PreparedJob,
    worker: &Worker<'_, S>,
) -> BuildOutput {
    let state = &worker.server();
    let cancel = worker.stop_flag();
    let job_id = prepared.public.job_id.clone();
    let database_id = prepared.public.database_id.clone();
    let accepted_only = prepared.public.accepted_only;
    let scoring = prepared.public.scoring;
    // Every job this process prepares records its method.
    let method = prepared.public.method.unwrap_or_default();
    // Read as the build starts: a change made while the build is queued
    // applies to it, and a change made while it runs applies to the next
    // build.
    let gpu = super::gpu::current();
    let PreparedJob {
        public: _,
        mut groups,
        orientation_peers,
        stack_root,
        calibration_root,
        north_up,
        order,
    } = prepared;
    state.stack_previews().update(&job_id, |job| {
        job.state = StackJobState::Running;
    });
    let worker_policy = state.worker_policy();
    let group_job = GroupJob {
        database_id: &database_id,
        job_id: &job_id,
        stack_root: &stack_root,
        calibration_root: &calibration_root,
        north_up,
        accepted_only,
        scoring,
        method,
        gpu,
        order,
        worker_policy: &worker_policy,
        cancel,
    };
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // The reference decides the anchors below, so it is chosen first. A
        // stop while scoring falls through to the loop, which sees it.
        if method.reference == StackReference::Auto {
            choose_references(state, &group_job, &mut groups);
        }
        // Read every reference frame's orientation before the first stack is
        // built. A channel that was never solved has to borrow the pier-to-sky
        // mapping from one that was, and it cannot do that from a decision taken
        // after its own. Headers only, so this costs no pixel reads.
        let anchors = reference_anchors(state, &database_id, &groups, &orientation_peers);
        for group in groups {
            if group.frames.len() < 2 {
                continue;
            }
            if cancel.requested() {
                return;
            }
            state.stack_previews().update(&job_id, |job| {
                job.groups[group.index].state = StackGroupState::Running;
                job.groups[group.index].phase = "calibration".into();
            });
            let anchor = anchors.get(&group.index).copied().flatten();
            let result = run_group(state, &group_job, group.clone(), anchor, &orientation_peers);
            state.stack_previews().update(&job_id, |job| {
                // However the channel ended, it is no longer building masters.
                job.groups[group.index].calibration_progress = None;
                job.groups[group.index].live_preview = None;
            });
            state.stack_previews().update(&job_id, |job| match result {
                Ok(GroupOutcome::Built) => {
                    job.groups[group.index].state = StackGroupState::Ready;
                    job.groups[group.index].phase = "ready".into();
                }
                Ok(GroupOutcome::Cancelled) => {
                    job.groups[group.index].state = StackGroupState::Cancelled;
                    job.groups[group.index].phase = "cancelled".into();
                }
                Err(error) => {
                    job.groups[group.index].state = StackGroupState::Error;
                    job.groups[group.index].phase = "error".into();
                    job.groups[group.index].error = Some(error);
                }
            });
        }
    }));
    let cancelled = cancel.requested();
    state.stack_previews().update(&job_id, |job| match run {
        // A stop that lands after the last channel finished took nothing away,
        // so the job completed. Calling it cancelled would also stop the next
        // build from reusing work that is sitting there finished.
        Ok(()) if cancelled && !every_channel_settled(job) => {
            cancel_unfinished_groups(job);
            job.state = StackJobState::Cancelled;
        }
        Ok(()) => job.state = StackJobState::Completed,
        Err(_) => {
            job.state = StackJobState::Failed;
            job.error = Some("Stack worker panicked".into());
        }
    });
    BuildOutput {
        job_id,
        database_id,
        stack_root,
    }
}

/// Take a finished build in: record it, point the cards at what it built,
/// and start what follows it.
pub(super) fn publish_build<S: StackHost>(state: &Arc<S>, output: BuildOutput) {
    let BuildOutput {
        job_id,
        database_id,
        stack_root,
    } = output;
    if let Some(job) = state.stack_previews().get(&job_id)
        && let Err(error) = persist_manifest(&stack_root, &job)
    {
        tracing::warn!("Failed to persist stack preview manifest: {error}");
    }
    // A cancelled job still remembers the channels it finished before the
    // stop: those artifacts are complete and are what the user asked for.
    // An automatic build that was stopped for a user's build keeps its
    // artifacts for its own next run but leaves the cards alone: a color
    // composition the user queued against the current cards must still
    // find them current when its turn comes.
    if let Some(job) = state.stack_previews().get(&job_id)
        && (job.state == StackJobState::Completed
            || (job.state == StackJobState::Cancelled && !job.automatic))
        && let Some(ctx) = state.catalog(&database_id)
        // A stopped build's finished channels are not the person's to
        // process now: Stop all must not start RC-Astro.
        && let Err(error) = persist_latest_and_reapply(
            state,
            &ctx,
            &job,
            job.state == StackJobState::Completed && !job.automatic,
        )
    {
        tracing::warn!("Failed to persist latest stack preview index: {error}");
    }
    // Color follows the channels: once no build is left for a target, its
    // color previews are composed again from the newest channel stacks.
    // A failed last channel still lets the channels before it reach their
    // color previews. A stopped one does not: Stop all must not start color
    // work, and the next build or a cache hit composes what is due.
    if let Some(job) = state.stack_previews().get(&job_id)
        && matches!(job.state, StackJobState::Completed | StackJobState::Failed)
        && let Some(ctx) = state.catalog(&database_id)
    {
        automatic::compose_colors_after(state, &ctx, &job);
        // The project's Studio pictures the server has rendered are
        // rendered again from the new stacks, as background work.
        super::studio_render::after_stacks_changed(state, &ctx, job.project_id);
        state.stacks_changed(&database_id, job.project_id);
    }
    state.stack_previews().prune_cache(&stack_root);
}

/// Whether a channel produced an artifact or stopped on request. A failure is
/// the error arm instead: a cancel is not a fault to report.
#[derive(Debug, PartialEq)]
pub(super) enum GroupOutcome {
    Built,
    Cancelled,
}

/// Everything a group build needs from the job that owns it: where it writes,
/// how the caller asked for it, and how it is told to stop.
pub(super) struct GroupJob<'a> {
    pub(super) database_id: &'a DatabaseId,
    pub(super) job_id: &'a str,
    pub(super) stack_root: &'a FsPath,
    pub(super) calibration_root: &'a FsPath,
    pub(super) north_up: bool,
    pub(super) accepted_only: bool,
    pub(super) scoring: StackScoringSettings,
    pub(super) method: StackMethod,
    /// Which passes run on the GPU, for every channel of the build.
    pub(super) gpu: super::StackGpu,
    pub(super) order: snr::StackFrameOrder,
    pub(super) worker_policy: &'a psf_stacking::concurrency::WorkerPolicy,
    pub(super) cancel: &'a Stop,
}

/// Build a channel's stack: of all its frames, or fused from a stack of
/// each telescope's. `peers` are the sibling channels' reference frames,
/// which the orientation of an unsolved reference is worked out from.
pub(super) fn run_group<S: StackHost>(
    state: &Arc<S>,
    job: &GroupJob<'_>,
    mut group: PreparedGroup,
    mut anchor: Option<(bool, &'static str)>,
    peers: &[PreparedFrame],
) -> Result<GroupOutcome, String> {
    log_excluded_frames(state, job.job_id, group.index);
    if let Some(fusion) = group.fusion.take() {
        let before = state
            .stack_previews()
            .get(job.job_id)
            .map(|job| job.groups[group.index].clone())
            .ok_or_else(|| "Stack job disappeared while running".to_string())?;
        match run_fused_group(state, job, &group, &fusion, peers) {
            Ok(outcome) => return Ok(outcome),
            Err(error) if job.cancel.requested() => return Err(error),
            Err(error) => {
                tracing::warn!(
                    job_id = job.job_id,
                    group_index = group.index,
                    "Could not fuse the telescopes' stacks: {error}"
                );
                remove_telescope_stacks(job, &group, fusion.telescopes.len());
                state.stack_previews().update(job.job_id, |job| {
                    let status = &mut job.groups[group.index];
                    *status = StackGroupStatus {
                        state: status.state,
                        fusion: None,
                        ..before
                    };
                    add_note(
                        &mut status.resume_note,
                        &format!(
                            "The lights of {} telescopes were stacked together, because their \
                             stacks could not be fused: {error}",
                            fusion.telescopes.len()
                        ),
                    );
                });
                (group, anchor) = with_reference(state, job, group, peers);
            }
        }
    }
    let ctx = state
        .catalog(job.database_id)
        .ok_or_else(|| format!("Database {} is no longer configured", job.database_id))?;
    let whole = LightsToStack::whole(state.as_ref(), job, group, anchor)?;
    let Some(stacked) = stack_lights(state, job, &ctx, whole)? else {
        return Ok(GroupOutcome::Cancelled);
    };
    publish_group(state, job, &ctx, stacked)?;
    Ok(GroupOutcome::Built)
}

/// `group` with its reference frame first, chosen as the build's method
/// says, and which way that frame faces. The best-graded frame is the
/// reference until another is chosen, as in a group just prepared: a
/// telescope's frames are in the whole group's order.
fn with_reference<S: StackHost>(
    state: &Arc<S>,
    job: &GroupJob<'_>,
    mut group: PreparedGroup,
    peers: &[PreparedFrame],
) -> (PreparedGroup, Option<(bool, &'static str)>) {
    if !group.mosaic
        && let Some(best) = fused_channel::best_graded(&group.frames)
    {
        reference::reorder(&mut group.frames, best, job.order);
    }
    let index = group.index;
    let mut group = [group];
    if job.method.reference == StackReference::Auto {
        choose_references(state, job, &mut group);
    }
    let anchor = reference_anchors(state, job.database_id, &group, peers)
        .get(&index)
        .copied()
        .flatten();
    let [group] = group;
    (group, anchor)
}

/// The stacks of a fused group's telescopes, which are of no use once the
/// group is stacked as one.
fn remove_telescope_stacks(job: &GroupJob<'_>, group: &PreparedGroup, telescopes: usize) {
    for at in 0..telescopes {
        let fits = fused_channel::telescope_fits_path(job.stack_root, job.job_id, group.index, at);
        for file in [
            stack_maps_path_beside(&fits),
            clipped_path_beside(&fits),
            fits,
        ] {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Stack each telescope's lights, then fuse those stacks into the group's.
fn run_fused_group<S: StackHost>(
    state: &Arc<S>,
    job: &GroupJob<'_>,
    group: &PreparedGroup,
    fusion: &PreparedFusion,
    peers: &[PreparedFrame],
) -> Result<GroupOutcome, String> {
    let ctx = state
        .catalog(job.database_id)
        .ok_or_else(|| format!("Database {} is no longer configured", job.database_id))?;
    let Some(parts) = stack_telescopes(state, job, &ctx, group, fusion, peers)? else {
        return Ok(GroupOutcome::Cancelled);
    };
    fuse_telescopes(state, job, &ctx, group, fusion, parts)
}

/// Stack the lights of each of the group's telescopes, one after another,
/// recording each stack on the card. `None` when the build was stopped.
pub(super) fn stack_telescopes<S: StackHost>(
    state: &Arc<S>,
    job: &GroupJob<'_>,
    ctx: &Arc<dyn StackCatalog>,
    group: &PreparedGroup,
    fusion: &PreparedFusion,
    peers: &[PreparedFrame],
) -> Result<Option<Vec<StackPart>>, String> {
    let &GroupJob { job_id, cancel, .. } = job;
    let update = |change: &mut dyn FnMut(&mut StackGroupStatus)| {
        state
            .stack_previews()
            .update(job_id, |job| change(&mut job.groups[group.index]));
    };
    let status = || {
        state
            .stack_previews()
            .get(job_id)
            .and_then(|job| job.groups.get(group.index).cloned())
            .ok_or_else(|| "Stack job disappeared while running".to_string())
    };
    let mut parts = Vec::with_capacity(fusion.telescopes.len());
    for (at, telescope) in fusion.telescopes.iter().enumerate() {
        if cancel.requested() {
            return Ok(None);
        }
        update(&mut |status| {
            if let Some(fusion) = &mut status.fusion {
                fusion.stacking = Some(at);
            }
            status.phase = "calibration".into();
            status.live_preview = None;
            status.final_pass = None;
            status.snr = None;
        });
        let (part, anchor) = with_reference(state, job, group.of_telescope(telescope), peers);
        let reference = (!part.mosaic).then(|| ImageId(part.frames[0].image_id));
        // The notes on this telescope's stack are read apart from those on
        // the others, so that the card can say which stack each is about.
        let mut notes = None;
        update(&mut |status| notes = status.resume_note.take());
        let before = status()?;
        let lights = LightsToStack::of_telescope(job, part, anchor, at, telescope, &before);
        let path = lights.outputs.fits.clone();
        let Some(stacked) = stack_lights(state, job, ctx, lights)
            .map_err(|error| format!("{}: {error}", telescope.label))?
        else {
            return Ok(None);
        };
        // The stack is read again to be fused: its pixels and the workers
        // are free until then.
        drop(stacked);
        let mut exposure_seconds = None;
        update(&mut |status| {
            if let Some(note) = &status.resume_note {
                add_note(&mut notes, &format!("{}: {note}", telescope.label));
            }
            status.resume_note = notes.take();
            let orientation = status.sky_orientation.take();
            let calibration = status.calibration.clone();
            let (accepted, rejected, exposure) = (
                status.accepted_frames - before.accepted_frames,
                status.rejected_frames - before.rejected_frames,
                status.total_exposure_seconds - before.total_exposure_seconds,
            );
            if let Some(fusion) = &mut status.fusion {
                let telescope = &mut fusion.telescopes[at];
                telescope.accepted_frames = accepted;
                telescope.rejected_frames = rejected;
                telescope.total_exposure_seconds = exposure;
                exposure_seconds = Some(exposure);
                telescope.reference_image_id = reference;
                telescope.sky_orientation = orientation;
                telescope.calibration = Some(calibration);
            }
        });
        let lights: Vec<_> = telescope.lights.iter().collect();
        let hint = if telescope.panels.len() > 1 {
            let panels: HashMap<&FsPath, i32> = group
                .frames
                .iter()
                .map(|frame| (frame.path.as_path(), frame.target_id))
                .collect();
            psf_stacking::telescopes::mosaic_hint(&lights, &path, |light| {
                panels.get(light.path.as_path()).copied()
            })
        } else {
            psf_stacking::telescopes::pointing_hint(&lights, &path)
        };
        parts.push(StackPart {
            lights: psf_stacking::fuse::PartLights {
                telescope: lights.iter().find_map(|light| light.telescope.clone()),
                exposure_seconds,
            },
            label: telescope.label.clone(),
            path,
            hint,
            solution: None,
        });
    }
    update(&mut |status| {
        if let Some(fusion) = &mut status.fusion {
            fusion.stacking = None;
        }
        status.phase = format!("{PHASE_FUSING} {} stacks", fusion.telescopes.len());
        status.live_preview = None;
        status.final_pass = None;
        status.snr = None;
    });

    Ok(Some(parts))
}

/// Fuse the telescopes' stacks, `parts`, into the group's stack, on the
/// canvas of its target, and record on the card where each came from.
pub(super) fn fuse_telescopes<S: StackHost>(
    state: &Arc<S>,
    job: &GroupJob<'_>,
    ctx: &Arc<dyn StackCatalog>,
    group: &PreparedGroup,
    fusion: &PreparedFusion,
    mut parts: Vec<StackPart>,
) -> Result<GroupOutcome, String> {
    let &GroupJob {
        database_id,
        job_id,
        stack_root,
        north_up,
        cancel,
        ..
    } = job;
    let update = |change: &mut dyn FnMut(&mut StackGroupStatus)| {
        state
            .stack_previews()
            .update(job_id, |job| change(&mut job.groups[group.index]));
    };
    let priority = job_priority(state.stack_previews().is_automatic(job_id));
    let budget = psf_stacking::concurrency::plan_workers(
        None,
        job.worker_policy,
        priority,
        psf_stacking::concurrency::probe_frame_pixels(&parts[0].path),
    );
    let lease = state.lease_workers(priority, budget.workers);
    let catalogs = fused_channel::star_folder(state.astrometry());
    let mut options = psf_stacking::fuse::FuseOptions {
        catalogs: catalogs.as_deref(),
        canvas: None,
        workers: Some(lease.workers),
    };
    let mut progress = |doing: String| {
        update(&mut |status| status.phase = format!("{PHASE_FUSING} {doing}"));
    };
    for part in &mut parts {
        if cancel.requested() {
            return Ok(GroupOutcome::Cancelled);
        }
        psf_stacking::fuse::solve_part(part, &options, &mut progress)?;
    }
    let target = state
        .stack_previews()
        .get(job_id)
        .map(|job| job.groups[group.index].target_id)
        .ok_or_else(|| "Stack job disappeared while running".to_string())?;
    let kept = fused_channel::KeptCanvas::of(stack_root, target, fusion.cover, north_up);
    let canvas = kept.for_stacks(&parts.iter().collect::<Vec<_>>(), parts.len())?;
    options.canvas = Some(&canvas);
    let output = fits_path(stack_root, job_id, group.index);
    let Some(fused) =
        psf_stacking::fuse::fuse_stacks(&parts, &output, &options, cancel, &mut progress)?
    else {
        return Ok(GroupOutcome::Cancelled);
    };
    // A telescope's clipping map is of its own pixels, and nothing shows it.
    for part in &parts {
        let _ = std::fs::remove_file(clipped_path_beside(&part.path));
    }
    if let Err(error) = kept.keep(&canvas) {
        tracing::warn!(job_id, "Could not keep the target's canvas: {error}");
    }
    // A stack of all the lights had a clipping map, which is not this one's.
    let _ = std::fs::remove_file(clipped_path(stack_root, job_id, group.index));
    let revision = state
        .stack_previews()
        .get(job_id)
        .map(|job| job.artifact_revision)
        .unwrap_or_default();
    update(&mut |status| {
        let Some(fusion) = &mut status.fusion else {
            return;
        };
        fusion.fused(&fused);
        for (at, (telescope, part)) in fusion.telescopes.iter_mut().zip(&parts).enumerate() {
            let placing = part
                .solution
                .as_ref()
                .and_then(|solution| canvas.canvas.placing(solution));
            telescope.sky_orientation = telescope
                .sky_orientation
                .take()
                .zip(placing)
                .map(|(own, placing)| fused_channel::placed(own, placing, &canvas.canvas));
            telescope.fits_url = Some(format!(
                "/api/db/{database_id}/stack-previews/{job_id}/{}/telescopes/{at}/fits?v={revision}",
                group.index
            ));
        }
        status.calibration = psf_stacking::calibration::AppliedCalibration::of_fused(
            &fusion
                .telescopes
                .iter()
                .filter_map(|telescope| {
                    Some((telescope.calibration.as_ref()?, telescope.accepted_frames))
                })
                .collect::<Vec<_>>(),
        );
        let grid = &fusion.telescopes[fused.grid];
        if group.mosaic {
            status.reference_image_id = None;
            status.sky_orientation = Some(StackSkyOrientation::source_frame(
                canvas.canvas.width as usize,
                canvas.canvas.height as usize,
                psf_studio_core::calibration::MOSAIC_CANVAS,
            ));
        } else {
            status.reference_image_id = grid.reference_image_id;
            status.sky_orientation = grid.sky_orientation.clone();
        }
        status.phase = "rendering".into();
    });
    let image = psf_stacking::image_io::open_linear_frame(&output)
        .map_err(|error| format!("Reading the fused stack: {error}"))?
        .image;
    let pool = psf_stacking::concurrency::ComputePool::take("stack-preview", lease.workers)
        .map_err(|error| error.to_string())?;
    pool.install(|| {
        render_group_previews(
            state.as_ref(),
            ctx,
            stack_root,
            job_id,
            group.index,
            &image,
            None,
        )
    })?;
    Ok(GroupOutcome::Built)
}

/// Lights that make one stack, and where it goes: a channel's, or those of
/// one of its telescopes.
struct LightsToStack {
    group: PreparedGroup,
    anchor: Option<(bool, &'static str)>,
    identity: integrate::CheckpointIdentity,
    outputs: StackFiles,
    /// What the card shows of the channel's other telescopes, which this
    /// stack's frames are added to. `None` for a channel's one stack.
    earlier: Option<EarlierFrames>,
}

/// The files of one stack.
#[derive(Clone)]
struct StackFiles {
    fits: PathBuf,
    clipped: PathBuf,
    maps: PathBuf,
}

impl StackFiles {
    fn at(fits: PathBuf) -> Self {
        Self {
            clipped: clipped_path_beside(&fits),
            maps: stack_maps_path_beside(&fits),
            fits,
        }
    }
}

/// A card's frames and counts before one of its telescopes was stacked.
#[derive(Clone)]
pub(super) struct EarlierFrames {
    frames: Vec<StackFrameDecision>,
    processed: usize,
    accepted: usize,
    rejected: usize,
    reused: usize,
    exposure_seconds: f64,
}

impl EarlierFrames {
    fn of(status: &StackGroupStatus) -> Self {
        Self {
            frames: status.frames.clone(),
            processed: status.processed_frames,
            accepted: status.accepted_frames,
            rejected: status.rejected_frames,
            reused: status.reused_frames,
            exposure_seconds: status.total_exposure_seconds,
        }
    }
}

impl LightsToStack {
    fn whole<S: StackHost>(
        state: &S,
        job: &GroupJob<'_>,
        group: PreparedGroup,
        anchor: Option<(bool, &'static str)>,
    ) -> Result<Self, String> {
        let status = state
            .stack_previews()
            .get(job.job_id)
            .and_then(|job| job.groups.get(group.index).cloned())
            .ok_or_else(|| "Stack job disappeared while running".to_string())?;
        Ok(Self {
            identity: checkpoint_identity(&status, None),
            outputs: StackFiles::at(fits_path(job.stack_root, job.job_id, group.index)),
            group,
            anchor,
            earlier: None,
        })
    }

    /// The lights of the telescope at `at` of a channel whose card is
    /// `status`.
    fn of_telescope(
        job: &GroupJob<'_>,
        group: PreparedGroup,
        anchor: Option<(bool, &'static str)>,
        at: usize,
        telescope: &psf_stacking::stacking::PreparedTelescope,
        status: &StackGroupStatus,
    ) -> Self {
        Self {
            identity: checkpoint_identity(status, Some(&telescope.file_part)),
            outputs: StackFiles::at(fused_channel::telescope_fits_path(
                job.stack_root,
                job.job_id,
                group.index,
                at,
            )),
            group,
            anchor,
            earlier: Some(EarlierFrames::of(status)),
        }
    }
}

/// Which checkpoint a channel's stack is kept as, or that of one of its
/// telescopes.
fn checkpoint_identity(
    status: &StackGroupStatus,
    telescope: Option<&str>,
) -> integrate::CheckpointIdentity {
    let key = exposure_group_key(status);
    integrate::CheckpointIdentity {
        target_id: status.target_id.get(),
        filter_name: status.filter_name.clone(),
        exposure_group_key: match telescope {
            Some(telescope) => Some(format!("{}~{telescope}", key.unwrap_or_default())),
            None => key.map(str::to_owned),
        },
    }
}

/// A stack as it was integrated, with the workers that made it.
struct StackedLights {
    group: PreparedGroup,
    outputs: StackFiles,
    built: Box<integrate::BuiltChannel>,
    pool: psf_stacking::concurrency::ComputePool,
    _lease: psf_stacking::concurrency::WorkerLease,
}

/// Calibrate, register and integrate one stack's lights, reporting on the
/// channel's card. `None` when the build was stopped.
fn stack_lights<S: StackHost>(
    state: &Arc<S>,
    job: &GroupJob<'_>,
    ctx: &Arc<dyn StackCatalog>,
    lights: LightsToStack,
) -> Result<Option<StackedLights>, String> {
    let &GroupJob {
        database_id,
        job_id,
        stack_root,
        calibration_root,
        north_up,
        accepted_only,
        scoring,
        method,
        gpu,
        order,
        worker_policy,
        cancel,
    } = job;
    let LightsToStack {
        mut group,
        anchor,
        identity,
        outputs: files,
        earlier,
    } = lights;
    // Read for each channel: a build adopted part way takes the person's
    // share from its next channel on.
    let priority = job_priority(state.stack_previews().is_automatic(job_id));
    let available_memory = psf_stacking::concurrency::available_memory_bytes();
    let reference_path = &group
        .frames
        .first()
        .ok_or_else(|| "Stack group has no input frames".to_string())?
        .path;
    let budget = psf_stacking::concurrency::plan_workers(
        None,
        worker_policy,
        priority,
        psf_stacking::concurrency::probe_frame_pixels(reference_path),
    );
    // Held until the group is built: its workers come out of the budget the
    // other jobs of this priority share.
    let lease = state.lease_workers(priority, budget.workers);
    let threads = execution::ThreadBudget::from_total(lease.workers);
    let pool = psf_stacking::concurrency::ComputePool::take("stack-preview", lease.workers)
        .map_err(|error| error.to_string())?;
    tracing::info!(
        job_id,
        group_index = group.index,
        total_worker_budget = budget.workers,
        phase_workers = lease.workers,
        compute_workers = threads.compute_workers,
        preparation_workers = threads.preparation_workers,
        serial = threads.serial,
        rationale = %budget.rationale,
        shared = %lease.summary(),
        "Stack worker budget configured"
    );
    // The catalog's store: masters are matched on a reader and recorded on
    // the writer, one step at a time, with nothing held while they build.
    let calibration_catalog = ctx.catalog().clone();
    let directory_tree = ctx
        .directory_tree()
        .map_err(|error| format!("Indexing calibration folders: {error}"))?;
    // Building a night of masters is minutes of work, so the stop flag reaches
    // between them too. The plan partitions a multi-night group into
    // sessions, each with its own masters; a single-night group gets one
    // session and stacks exactly as before.
    //
    // Each frame a master build reads moves the card, and a stop reaches
    // into the build instead of waiting for it.
    let watch = {
        let state = Arc::clone(state);
        let job_id = job_id.to_string();
        let index = group.index;
        psf_stacking::calibration::MasterBuildWatch {
            report: Some(Arc::new(move |progress| {
                state.stack_previews().update(&job_id, |job| {
                    job.groups[index].calibration_progress = Some(progress);
                });
            })),
            stop: Some(cancel.clone()),
            ..Default::default()
        }
    };
    let calibration_started = std::time::Instant::now();
    // The rules for a plan that cannot be built, and for the checkpoint
    // key, are the shared ones: PSF Studio's stacks follow them too.
    let calibrated = {
        let group = &group;
        pool.install(move || {
            channel::calibrate(
                channel::MasterSource {
                    catalog: &calibration_catalog,
                    masters_root: calibration_root,
                    directory_tree: Some(&directory_tree),
                },
                group,
                watch,
                cancel,
            )
        })
    };
    tracing::info!(
        job_id,
        group_index = group.index,
        elapsed_seconds = calibration_started.elapsed().as_secs_f64(),
        "Stack calibration plan finished"
    );
    let Some(channel::ChannelCalibration {
        plan,
        applied: applied_calibration,
        fingerprint: calibration_fingerprint,
    }) = calibrated?
    else {
        return Ok(None);
    };
    state.stack_previews().update(job_id, |job| {
        let status = &mut job.groups[group.index];
        status.calibration = applied_calibration;
        status.calibration_progress = None;
        status.phase = "stacking".into();
    });
    let place = channel::CheckpointPlace {
        stack_root,
        database_id: database_id.as_str(),
        identity: &identity,
    };
    let resumed = channel::resume_checkpoint(
        place,
        &group,
        channel::ChannelSettings {
            accepted_only,
            scoring,
            method,
            order,
        },
        &calibration_fingerprint,
    );
    if let Some(reason) = resumed.restacked {
        tracing::info!(
            target_id = identity.target_id,
            filter = %identity.filter_name,
            "Full restack: {reason}"
        );
        state.stack_previews().update(job_id, |job| {
            add_note(
                &mut job.groups[group.index].resume_note,
                &format!("Full restack: {reason}"),
            );
        });
    }
    let checkpoint = resumed.checkpoint;
    // Which way the stack is published is settled before it is stacked: a
    // north-up stack needs its reference's plate solve, and a stack that
    // cannot get one fails before it spends its frames.
    let orientation = if group.mosaic {
        // A mosaic plans its own canvas, from no single reference.
        state.stack_previews().update(job_id, |job| {
            job.groups[group.index].reference_image_id = None;
        });
        integrate::Orientation::MosaicCanvas
    } else if north_up {
        state.stack_previews().update(job_id, |job| {
            job.groups[group.index].phase = "orienting".into();
        });
        let headers = seiza_image_io::read_header(&group.frames[0].path)
            .map(|header| header.cards)
            .map_err(|error| error.to_string())?;
        // On the build's leased pool, as everything this build computes.
        let (wcs, source) =
            pool.install(|| resolve_stack_wcs(state.as_ref(), ctx, &group.frames[0], &headers))?;
        state.stack_previews().update(job_id, |job| {
            job.groups[group.index].phase = "stacking".into();
        });
        integrate::Orientation::NorthUp { wcs, source }
    } else {
        integrate::Orientation::Reference { anchor }
    };
    // A stack made on a comet follows the comet's track across the
    // reference frame, placed from its plate solution before any frame is
    // stacked, so a worker stacking the channel receives it with the group.
    if group.comet.is_some() {
        state.stack_previews().update(job_id, |job| {
            job.groups[group.index].phase = "placing the comet".into();
        });
        pool.install(|| place_comet(state.as_ref(), ctx, &mut group))?;
        let placed = group.comet.as_ref().and_then(|comet| comet.placed.clone());
        state.stack_previews().update(job_id, |job| {
            let status = &mut job.groups[group.index];
            status.phase = "stacking".into();
            if let (Some(comet), Some(placed)) = (status.comet.as_mut(), placed) {
                comet.reference_nucleus = Some(placed.nucleus);
                comet.pixels_per_hour = Some(placed.pixels_per_hour);
                comet.from_site = placed.from_site;
            }
        });
    }
    let outputs = integrate::ChannelOutputs {
        fits: files.fits.clone(),
        clipped: files.clipped.clone(),
        maps: files.maps.clone(),
        checkpoint_context: place.context_path(),
        checkpoint_manifest: place.manifest_path(),
        scratch: psf_stacking::hosted::stack_scratch(stack_root),
        mosaic_scratch: stack_dir(stack_root, job_id),
    };
    // What the card lists before the stack begins, such as the frames the
    // build left out: a worker, and this server after it, start from it.
    let listed_before = state
        .stack_previews()
        .get(job_id)
        .and_then(|job| {
            job.groups
                .get(group.index)
                .map(|status| status.frames.clone())
        })
        .unwrap_or_default();
    let stack_here = |pool: &psf_stacking::concurrency::ComputePool,
                      checkpoint: Option<resume::ResumeState>| {
        let mut events = CardEvents {
            state,
            job_id,
            index: group.index,
            live: Some(live::Publisher::new(
                state.as_ref(),
                stack_root,
                job_id,
                group.index,
                pool,
            )),
            stack_root,
            database_id,
            identity: identity.clone(),
            listed_before: Some(listed_before.clone()),
            earlier: earlier.clone(),
        };
        integrate::integrate_channel(
            integrate::ChannelWork {
                job_id,
                group: &group,
                plan: &plan,
                checkpoint,
                accepted_only,
                scoring,
                method,
                gpu,
                order,
                calibration_fingerprint: &calibration_fingerprint,
                identity: identity.clone(),
                orientation: orientation.clone(),
                outputs: outputs.clone(),
                pool,
                threads,
                available_memory,
                worker_policy,
                cancel,
            },
            &mut events,
        )
    };
    // A worker on another machine stacks the channel when Settings ›
    // Workers sends stack builds there. This server's cores are free for
    // other work while it does, and are leased again for the previews.
    // A mosaic that cannot be planned from its frames fails here, before
    // any frame is sent.
    if group.mosaic {
        mosaic::panel_references(&group, method.bayer_drizzle)?;
    }
    // A worker from an earlier release would stack a comet group on its
    // stars, unaware of the track, so comet groups stack on this server.
    let (integrated, lease, pool) =
        if remote_channel::wanted(state.as_ref()) && group.comet.is_none() {
            drop(pool);
            drop(lease);
            let mut events = CardEvents {
                state,
                job_id,
                index: group.index,
                live: None,
                stack_root,
                database_id,
                identity: identity.clone(),
                listed_before: Some(listed_before.clone()),
                earlier: earlier.clone(),
            };
            let remote = remote_channel::run_on_worker(
                state,
                remote_channel::RemoteChannel {
                    job_id,
                    automatic: state.stack_previews().is_automatic(job_id),
                    group: &group,
                    plan: &plan,
                    checkpoint: checkpoint.clone(),
                    accepted_only,
                    scoring,
                    method,
                    gpu,
                    order,
                    calibration_fingerprint: &calibration_fingerprint,
                    identity: identity.clone(),
                    orientation: &orientation,
                    outputs: &outputs,
                    cancel,
                },
                &mut events,
            );
            let lease = state.lease_workers(priority, budget.workers);
            let pool = psf_stacking::concurrency::ComputePool::take("stack-preview", lease.workers)
                .map_err(|error| error.to_string())?;
            let integrated = match remote {
                Ok(outcome) => outcome,
                // Under workers first, this server stacks a channel no worker
                // could take, or one a worker failed, such as when it ran out
                // of memory. A channel its frames made fail, such as a mosaic
                // whose frames joined from too few panels, would fail the same
                // way here.
                Err(
                    remote_channel::NotStacked::NoWorker(message)
                    | remote_channel::NotStacked::Failed(message),
                ) if state
                    .workers()
                    .board
                    .placement(psf_guard_workers::remote_work::protocol::TaskKind::StackChannel)
                    .allows(true) =>
                {
                    tracing::warn!(job_id, "{message}; this server stacks the channel");
                    add_note_to(
                        state.as_ref(),
                        job_id,
                        group.index,
                        &format!("{message}; stacked on this server"),
                    );
                    stack_here(&pool, checkpoint).map_err(|error| error.to_string())?
                }
                Err(
                    remote_channel::NotStacked::NoWorker(message)
                    | remote_channel::NotStacked::Failed(message)
                    | remote_channel::NotStacked::Inputs(message),
                ) => return Err(message),
            };
            (integrated, lease, pool)
        } else {
            (
                stack_here(&pool, checkpoint).map_err(|error| error.to_string())?,
                lease,
                pool,
            )
        };
    let built = match integrated {
        integrate::ChannelOutcome::Built(built) => built,
        integrate::ChannelOutcome::Cancelled => return Ok(None),
    };
    Ok(Some(StackedLights {
        group,
        outputs: files,
        built,
        pool,
        _lease: lease,
    }))
}

/// Render the previews of a channel's stack, and record its curve and the
/// comet it was made on.
fn publish_group<S: StackHost>(
    state: &Arc<S>,
    job: &GroupJob<'_>,
    ctx: &Arc<dyn StackCatalog>,
    stacked: StackedLights,
) -> Result<(), String> {
    let &GroupJob {
        database_id,
        job_id,
        stack_root,
        ..
    } = job;
    let StackedLights {
        group,
        outputs,
        built,
        pool,
        _lease,
    } = stacked;
    pool.install(|| {
        render_group_previews(
            state.as_ref(),
            ctx,
            stack_root,
            job_id,
            group.index,
            &built.image,
            built.clipped.as_ref(),
        )
    })?;
    let snr_url = state.stack_previews().get(job_id).and_then(|current| {
        publish_snr_artifact(
            &snr_path(stack_root, job_id, group.index),
            &built.progressive,
            format!(
                "/api/db/{}/stack-previews/{}/{}/snr?v={}",
                database_id, job_id, group.index, current.artifact_revision
            ),
        )
    });
    // A stack made on a comet records where the comet lies in it; the card
    // reads it back, whichever machine stacked the channel.
    let stacked_comet = group
        .comet
        .is_some()
        .then(|| seiza_image_io::read_header(&outputs.fits).ok())
        .flatten()
        .and_then(|header| psf_stacking::comet::StackedComet::from_cards(&header.cards));
    state.stack_previews().update(job_id, |job| {
        let status = &mut job.groups[group.index];
        status.snr = Some(built.progressive);
        status.snr_url = snr_url;
        if let Some(comet) = status.comet.as_mut() {
            comet.stacked = stacked_comet;
            let mut offsets = status
                .frames
                .iter()
                .filter(|frame| frame.disposition == "accepted")
                .filter_map(|frame| frame.comet?.nucleus_offset)
                .map(|(x, y)| x.hypot(y))
                .collect::<Vec<_>>();
            offsets.sort_by(f64::total_cmp);
            comet.measured_frames = offsets.len();
            comet.median_nucleus_offset = (!offsets.is_empty()).then(|| offsets[offsets.len() / 2]);
        }
    });
    Ok(())
}

/// Add a sentence to a channel card's note.
fn add_note_to<S: StackHost>(state: &S, job_id: &str, index: usize, sentence: &str) {
    state.stack_previews().update(job_id, |job| {
        add_note(&mut job.groups[index].resume_note, sentence);
    });
}

/// A channel's integration, as it shows on this server's build card.
pub(super) struct CardEvents<'a, S: StackHost> {
    pub(super) state: &'a Arc<S>,
    pub(super) job_id: &'a str,
    pub(super) index: usize,
    /// The running image, for a channel this server stacks.
    pub(super) live: Option<live::Publisher<'a, S>>,
    pub(super) stack_root: &'a FsPath,
    pub(super) database_id: &'a DatabaseId,
    pub(super) identity: integrate::CheckpointIdentity,
    /// The frames the card listed before the channel started, such as those
    /// the build left out. A worker that takes the channel over after
    /// another starts from these again.
    pub(super) listed_before: Option<Vec<StackFrameDecision>>,
    /// The frames of the channel's other telescopes, when this stack is one
    /// telescope's: its own are added to them.
    pub(super) earlier: Option<EarlierFrames>,
}

impl<S: StackHost> CardEvents<'_, S> {
    fn update(&self, change: impl FnOnce(&mut StackGroupStatus)) {
        let index = self.index;
        self.state
            .stack_previews()
            .update(self.job_id, |job| change(&mut job.groups[index]));
    }
}

impl<S: StackHost> integrate::ChannelEvents for CardEvents<'_, S> {
    fn calibration_note(&mut self, note: String) {
        self.update(|status| {
            let calibration = &mut status.calibration;
            calibration.warning = Some(match calibration.warning.take() {
                Some(previous) if previous.contains(&note) => previous,
                Some(previous) => format!("{previous}. {note}"),
                None => note,
            });
        });
    }

    fn resume_note(&mut self, note: &str) {
        self.update(|status| add_note(&mut status.resume_note, note));
    }

    fn checkpoint_unusable(&mut self, why: &str) {
        resume::discard(
            self.stack_root,
            self.database_id.as_str(),
            self.identity.target_id,
            &self.identity.filter_name,
            self.identity.exposure_group_key.as_deref(),
        );
        self.update(|status| add_note(&mut status.resume_note, why));
    }

    fn frames_restored(&mut self, restored: integrate::RestoredFrames) {
        if self.listed_before.is_none() {
            self.listed_before = Some(
                self.state
                    .stack_previews()
                    .get(self.job_id)
                    .and_then(|job| job.groups.get(self.index).map(|group| group.frames.clone()))
                    .unwrap_or_default(),
            );
        }
        let listed_before = self.listed_before.clone().unwrap_or_default();
        if let Some(earlier) = self.earlier.clone() {
            self.update(|status| {
                status.live_preview = None;
                status.processed_frames = earlier.processed + restored.frames.len();
                status.accepted_frames = earlier.accepted + restored.accepted;
                status.rejected_frames = earlier.rejected + restored.rejected;
                status.reused_frames = earlier.reused + restored.reused;
                status.output_channels = restored.output_channels;
                status.total_exposure_seconds =
                    earlier.exposure_seconds + restored.total_exposure_seconds;
                status.frames = earlier.frames;
                status.frames.extend(restored.frames);
                status.snr = restored.snr;
            });
            return;
        }
        self.update(|status| {
            // A worker's running image from before a requeue or a fallback
            // no longer shows this stack.
            status.live_preview = None;
            status.processed_frames = restored.frames.len();
            status.accepted_frames = restored.accepted;
            status.rejected_frames = restored.rejected;
            status.output_channels = restored.output_channels;
            status.total_exposure_seconds = restored.total_exposure_seconds;
            if restored.reused > 0 {
                // A checkpoint's ledger is the whole list.
                status.reused_frames = restored.reused;
                status.frames = restored.frames;
            } else {
                // A fresh stack's reference joins the frames the build
                // listed before, such as those it left out.
                status.frames = listed_before;
                status.frames.extend(restored.frames);
            }
            if restored.snr.is_some() {
                status.snr = restored.snr;
            }
        });
    }

    fn frame(&mut self, decision: StackFrameDecision, exposure_seconds: f64) {
        self.update(|status| {
            status.processed_frames += 1;
            if matches!(decision.disposition.as_str(), "accepted") {
                status.accepted_frames += 1;
                status.total_exposure_seconds += exposure_seconds;
            } else {
                status.rejected_frames += 1;
            }
            status.frames.push(decision);
        });
    }

    fn snr(&mut self, progressive: snr::ProgressiveSnr) {
        self.update(|status| status.snr = Some(progressive));
    }

    fn phase(&mut self, phase: String, final_pass: Option<FinalPassProgress>) {
        self.update(|status| {
            status.phase = phase;
            if final_pass.is_some() {
                status.final_pass = final_pass;
            }
        });
    }

    fn integrated_fractions(&mut self, fractions: Vec<f32>) {
        let earlier = self
            .earlier
            .as_ref()
            .map_or(0, |earlier| earlier.frames.len());
        self.update(|status| {
            let mut fractions = fractions.into_iter();
            for frame in status.frames.iter_mut().skip(earlier) {
                if matches!(frame.disposition.as_str(), "reference" | "accepted")
                    && let Some(fraction) = fractions.next()
                {
                    frame.integrated_fraction = Some(fraction);
                }
            }
        });
    }

    fn sky_orientation(&mut self, orientation: StackSkyOrientation) {
        self.update(|status| status.sky_orientation = Some(orientation));
    }

    fn live(&mut self, stacker: &seiza_stacking::LiveStacker, accepted: u32, force: bool) {
        if let Some(live) = &mut self.live {
            live.publish(stacker, accepted, force);
        }
    }

    fn batch_frames(&self) -> usize {
        self.live
            .as_ref()
            .map_or(usize::MAX, |live| live.batch_frames())
    }

    fn observe_batch(&mut self, elapsed: std::time::Duration, frames: usize) {
        if let Some(live) = &mut self.live {
            live.observe_batch(elapsed, frames);
        }
    }

    fn worker_image(&mut self, png: &[u8], accepted: u32) {
        live::show_received(
            self.state.as_ref(),
            self.stack_root,
            self.job_id,
            self.index,
            png,
            accepted,
        );
    }
}

/// Render a channel's card previews from its integrated image, and record
/// the stretch release that rendered them. A one-shot-color stack's preview
/// is color calibrated against Gaia first, as its processing is by default;
/// the FITS stays as integrated. A build renders the image it just
/// integrated, and a preview refresh the FITS that build wrote. `clipped`,
/// the stack's clipped map, keeps a calibrated preview's clipped star cores
/// neutral.
pub(super) fn render_group_previews<S: StackHost>(
    state: &S,
    ctx: &dyn StackCatalog,
    stack_root: &FsPath,
    job_id: &str,
    group_index: usize,
    image: &seiza_stacking::LinearImage,
    clipped: Option<&seiza_stacking::LinearImage>,
) -> Result<(), String> {
    let calibrated = if image.channels == 3 {
        let status = state
            .stack_previews()
            .get(job_id)
            .and_then(|job| job.groups.get(group_index).cloned());
        let stack_path = fits_path(stack_root, job_id, group_index);
        if status.as_ref().is_some_and(|group| {
            super::canvas_astrometry::is_mosaic(group.sky_orientation.as_ref())
        }) && state.astrometry().gaia_photometry_signature().is_some()
            && let Err(error) = super::canvas_astrometry::ensure(state.astrometry(), &stack_path)
        {
            tracing::warn!(%job_id, group_index, %error, "Could not plate solve the OSC mosaic for color calibration");
        }
        let source = osc_calibration_source(
            state,
            ctx,
            status.as_ref().and_then(|status| status.reference_image_id),
            status.and_then(|status| status.sky_orientation),
            &stack_path,
        );
        let plan = source.plan(color_calibration::StackColorCalibration::default());
        let open_catalog = || color_calibration::OpenedGaia::open(state.astrometry());
        let (calibrated, outcome) =
            color_calibration::calibrate_stack(&plan, image, clipped, &open_catalog);
        let basis = source.basis();
        state.stack_previews().update(job_id, |job| {
            job.groups[group_index].color_calibration = Some(outcome);
            job.groups[group_index].color_calibration_basis = Some(basis);
        });
        calibrated
    } else {
        None
    };
    stretch::render_image_previews_atomic(
        calibrated.as_ref().unwrap_or(image),
        &stretch::default_linear_config(),
        stretch::StackStretchSourceTransfer::Linear,
        &preview_path(stack_root, job_id, group_index),
        &original_preview_path(stack_root, job_id, group_index),
    )
    .map_err(|error| error.to_string())?;
    state.stack_previews().update(job_id, |job| {
        job.groups[group_index].preview_stretch_version =
            Some(stretch::SEIZA_STRETCH_OUTPUT_VERSION.into());
    });
    Ok(())
}

/// The reference frame's WCS from sources already at hand: a cached
/// pixel-derived solve first, then a valid embedded FITS WCS. Never solves, so
/// a caller that only wants to know which way up the frame is does not pay for
/// a plate solve.
pub(super) fn cached_or_embedded_wcs(
    ctx: &dyn StackCatalog,
    reference: &PreparedFrame,
    headers: &[(String, seiza_fits::HeaderValue)],
) -> Option<(seiza::Wcs, String)> {
    if let Some(solution) = ctx
        .astrometry_evidence()
        .evidence_for_source(
            ctx.catalog().cache_dir_path.as_path(),
            ImageId(reference.image_id),
            reference.expected_target,
        )
        .and_then(|analysis| analysis.solution)
    {
        return Some((
            psf_guard_quality::astrometry::wcs_from_response(&solution.wcs),
            "cached_pixel_solve".into(),
        ));
    }
    let embedded = psf_stacking::astrometry_headers::FitsAstrometryHeaders::from_headers(headers)
        .embedded_wcs?;
    let value = embedded.value;
    Some((
        seiza::Wcs {
            crval: (value.crval[0], value.crval[1]),
            crpix: (value.crpix[0], value.crpix[1]),
            cd: value.cd,
            sip: None,
        },
        "embedded_wcs".into(),
    ))
}

/// Place a comet group's track on its reference frame: the comet's orbit
/// from the minor-body catalog, seen from the site in the reference's
/// headers, across the reference's plate solution.
fn place_comet<S: StackHost>(
    state: &S,
    ctx: &dyn StackCatalog,
    group: &mut PreparedGroup,
) -> Result<(), String> {
    let Some(name) = group.comet.as_ref().map(|comet| comet.name.clone()) else {
        return Ok(());
    };
    let catalog = state.astrometry().minor_body_catalog().map_err(|error| {
        format!("Stacking on {name} needs the Seiza minor-body catalog: {error}")
    })?;
    let body = psf_stacking::comet::find(&catalog, &name)?;
    let reference = &group.frames[0];
    let headers = seiza_image_io::read_header(&reference.path)
        .map(|header| header.cards)
        .map_err(|error| error.to_string())?;
    let (wcs, _) = resolve_stack_wcs(state, ctx, reference, &headers).map_err(|error| {
        format!("Stacking on {name} needs a plate solution of the reference frame. {error}")
    })?;
    let times = group
        .frames
        .iter()
        .filter_map(|frame| frame.acquired_date)
        .collect::<Vec<_>>();
    let placed = psf_stacking::comet::track_on_reference(body, &wcs, &headers, &times)?;
    tracing::info!(
        comet = %name,
        nucleus_x = placed.nucleus.0,
        nucleus_y = placed.nucleus.1,
        pixels_per_hour_x = placed.pixels_per_hour.0,
        pixels_per_hour_y = placed.pixels_per_hour.1,
        from_site = placed.from_site,
        "Comet track placed on the stack reference"
    );
    if let Some(comet) = group.comet.as_mut() {
        comet.track = Some(placed.track.clone());
        comet.reference_nucleus = Some(placed.nucleus);
        comet.reference_julian_date = Some(placed.reference_julian_date);
        comet.placed = Some(PlacedCometSummary {
            nucleus: placed.nucleus,
            pixels_per_hour: placed.pixels_per_hour,
            from_site: placed.from_site,
        });
    }
    Ok(())
}

pub(super) fn resolve_stack_wcs<S: StackHost>(
    state: &S,
    ctx: &dyn StackCatalog,
    reference: &PreparedFrame,
    headers: &[(String, seiza_fits::HeaderValue)],
) -> Result<(seiza::Wcs, String), String> {
    if let Some(resolved) = cached_or_embedded_wcs(ctx, reference, headers) {
        return Ok(resolved);
    }
    let analysis = state
        .astrometry()
        .solve_image(
            ImageId(reference.image_id),
            &reference.path,
            reference.expected_target,
        )
        .map_err(|error| format!("Plate solving the stack reference failed: {error}"))?;
    let solution = analysis.solution.ok_or_else(|| {
        let detail = analysis
            .error
            .unwrap_or_else(|| "the solver found no match".into());
        format!(
            "Stack preview needs a plate solution for north-up display, but {detail}. Install the Seiza solver catalogs or solve a source image first."
        )
    })?;
    Ok((
        psf_guard_quality::astrometry::wcs_from_response(&solution.wcs),
        "stack_reference_solve".into(),
    ))
}
