//! Rows for stack builds and processing, WBPP runs, automatic stack work,
//! artifact searches and PSF Studio pictures.

use std::collections::HashMap;

use psf_guard_core::job_text::{grouped, joined, percent, plural};
use psf_guard_stack_preview::artifact::{ArtifactSearchJob, ArtifactSearchState};
use psf_guard_stack_preview::wbpp_run::{WbppActiveRun, WbppQueuedActivity};
use psf_guard_stack_preview::{
    ScheduledRefreshView, StackActivityEntry, StackActivityKind, StackJobState, WaitingReapplyView,
};

use super::row::{
    stacks_link, target_link, waiting_detail, JobRow, LinkView, RowControl, RowKind, RowLink,
    RowQueue, RowStatus,
};
use super::state::ProjectOf;

/// A stretch, deconvolution or RC-Astro run on a finished stack. It waits
/// in the same line as builds, so it moves and leaves the line the same way.
pub(super) fn processing_row(entry: &StackActivityEntry) -> JobRow {
    let queued = entry.state == StackJobState::Queued;
    let processing = entry.processing.as_ref();
    let operation = processing.map(|run| run.operation.as_str());
    let waiting_for = processing.and_then(|run| run.waiting_for.as_deref());
    // The title is the operation. The detail is what a queued run waits
    // for, or the step under way when the title does not already show it;
    // the client adds when the run started, since a tool can take many
    // minutes.
    let started_at = processing
        .and_then(|run| run.started_unix_seconds)
        .filter(|_| !queued);
    let step = processing
        .and_then(|run| run.stage.as_deref())
        .filter(|stage| Some(*stage) != operation)
        .unwrap_or("");
    let detail = if queued {
        match waiting_for {
            Some(what) => format!("Waiting for {what}"),
            None => entry.detail.clone(),
        }
    } else if step.is_empty() && started_at.is_none() {
        entry.detail.clone()
    } else {
        step.to_string()
    };
    JobRow {
        detail,
        status: if queued {
            RowStatus::Queued
        } else {
            RowStatus::Running
        },
        percent: processing
            .and_then(|run| run.fraction)
            .filter(|_| !queued)
            .map(|fraction| (f64::from(fraction) * 100.0).min(100.0)),
        hint: Some(match waiting_for {
            Some(what) => format!(
                "{} on {}, waiting for {what}",
                operation.unwrap_or("Processing"),
                entry.label
            ),
            None => entry.detail.clone(),
        }),
        queue: Some(RowQueue::Stack),
        position: if queued { entry.queue_position } else { None },
        control: Some(RowControl::Stack {
            job_id: entry.job_id.clone(),
        }),
        // A running stretch or deconvolution finishes in moments; an
        // RC-Astro tool can be stopped.
        stoppable: queued || processing.is_some_and(|run| run.stoppable),
        // The channel's card is on its target's stacks.
        link: Some(stacks_link(
            &entry.database_id,
            entry.project_id,
            entry.target_id,
        )),
        started_at,
        ..JobRow::new(
            format!("stack:{}", entry.job_id),
            RowKind::Processing,
            operation.unwrap_or("Processing"),
            &entry.label,
        )
    }
    // Re-applied by the server after its stack refreshed.
    .automatic(entry.automatic)
}

pub(super) fn stack_row(entry: &StackActivityEntry) -> JobRow {
    if entry.kind == StackActivityKind::Processing {
        return processing_row(entry);
    }
    let mono = entry.kind == StackActivityKind::Mono;
    let queued = entry.state == StackJobState::Queued;
    // A build being prepared is in line while its frames and calibration
    // are read; it becomes the builds it was prepared into. A composition
    // being prepared may wait for its channel builds first.
    let title = match (entry.state == StackJobState::Preparing, mono) {
        (true, false) => "Preparing color preview",
        (true, true) => "Preparing stack build",
        (false, true) => "Stacking",
        (false, false) => "Composing color",
    };
    let unit = if mono { "frames" } else { "steps" };
    let detail = if queued {
        // A composition with no place in line waits in the quick lane,
        // behind another composition rather than a build.
        if !mono && entry.queue_position.is_none() {
            "Waiting for the composition ahead".to_string()
        } else {
            "Waiting for the build ahead".to_string()
        }
    } else if let Some(label) = &entry.progress_label {
        label.clone()
    } else if entry.total_units > 0 {
        format!("{}/{} {unit}", entry.processed_units, entry.total_units)
    } else {
        entry.detail.clone()
    };
    JobRow {
        detail,
        status: if queued {
            RowStatus::Queued
        } else {
            RowStatus::Running
        },
        percent: if queued {
            None
        } else {
            percent(entry.processed_units, entry.total_units)
        },
        hint: Some(entry.detail.clone()),
        queue: Some(RowQueue::Stack),
        position: if queued { entry.queue_position } else { None },
        control: Some(RowControl::Stack {
            job_id: entry.job_id.clone(),
        }),
        // A build stops at its next frame; a color composition at its next
        // channel or step.
        stoppable: true,
        link: Some(stacks_link(
            &entry.database_id,
            entry.project_id,
            entry.target_id,
        )),
        ..JobRow::new(
            format!("stack:{}", entry.job_id),
            RowKind::Stack,
            title,
            &entry.label,
        )
    }
    .automatic(entry.automatic)
}

pub(super) fn wbpp_stage_label(stage: &str) -> &str {
    match stage {
        "planning" => "Planning the run",
        "running" => "Running in PixInsight",
        "publishing" => "Copying masters",
        other => other,
    }
}

pub(super) fn wbpp_running_row(run: &WbppActiveRun, project_of: ProjectOf) -> JobRow {
    let publishing = run.stage == "publishing";
    let steps = if run.wbpp_steps > 0 {
        format!("{} steps done", run.wbpp_steps)
    } else {
        String::new()
    };
    JobRow {
        detail: joined([
            wbpp_stage_label(&run.stage),
            run.wbpp_stage.as_deref().unwrap_or(""),
            steps.as_str(),
        ]),
        queue: Some(RowQueue::Wbpp),
        // A masters copy is not PixInsight's work: Stop does not end it.
        stoppable: !publishing,
        control: (!publishing).then(|| RowControl::WbppRunning {
            db_id: run.db_id.clone(),
        }),
        // The stacks view shows a project's WBPP run and its outputs.
        link: Some(target_link(
            LinkView::Stacks,
            &run.db_id,
            run.target_id,
            run.project_id,
            project_of,
        )),
        // The start time is part of the key, so the next run on the same
        // database gets a new row, without the previous row's Stop
        // confirmation.
        ..JobRow::new(
            format!(
                "wbpp:{}:{}",
                run.db_id,
                run.started_at.map(|at| at.to_string()).unwrap_or_default()
            ),
            RowKind::Wbpp,
            "WBPP",
            format!("{} · {}", run.db_name, run.scope),
        )
    }
}

pub(super) fn wbpp_queued_row(
    run: &WbppQueuedActivity,
    index: usize,
    project_of: ProjectOf,
) -> JobRow {
    JobRow {
        detail: "Waiting for the run ahead".into(),
        status: RowStatus::Queued,
        queue: Some(RowQueue::Wbpp),
        position: Some(index),
        stoppable: true,
        control: Some(RowControl::WbppQueued {
            db_id: run.db_id.clone(),
            queue_id: run.run.id.clone(),
        }),
        link: Some(target_link(
            LinkView::Stacks,
            &run.db_id,
            run.run.target_id,
            run.run.project_id,
            project_of,
        )),
        ..JobRow::new(
            format!("wbpp-queued:{}", run.run.id),
            RowKind::Wbpp,
            "WBPP",
            format!("{} · {}", run.db_name, run.run.scope),
        )
    }
}

/// An automatic refresh that came due and waits for a quality analysis of
/// its database before its builds join the line.
pub(super) fn waiting_refresh_row(refresh: &ScheduledRefreshView) -> JobRow {
    let project = match (refresh.project_id, &refresh.project_name) {
        (None, _) => "every followed project".to_string(),
        (Some(_), Some(name)) => name.clone(),
        (Some(id), None) => format!("project {id}"),
    };
    let channels = refresh.channels.len();
    JobRow {
        detail: waiting_detail(refresh.waiting_for.as_deref(), ""),
        status: RowStatus::Waiting,
        waiting_for: refresh.waiting_for.clone(),
        percent: None,
        remaining: (channels > 0).then(|| {
            format!(
                "{channels} {} to stack",
                plural(channels, "channel", "channels")
            )
        }),
        hint: (channels > 0).then(|| format!("Restacks {}", refresh.channels.join(", "))),
        link: Some(match refresh.project_id {
            None => RowLink::view(LinkView::Grid, &refresh.database_id),
            Some(project) => stacks_link(&refresh.database_id, project, None),
        }),
        ..JobRow::new(
            format!(
                "refresh-waiting:{}:{}",
                refresh.database_id,
                refresh
                    .project_id
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| "all".into())
            ),
            RowKind::Stack,
            "Refreshing stacks",
            format!("{} · {project}", refresh.database_name),
        )
    }
    .automatic(true)
}

/// A re-apply, or the default View setup for a channel's first stack,
/// waiting for its turn: automatic after a refresh, the person's own after a
/// build they started.
pub(super) fn waiting_reapply_row(reapply: &WaitingReapplyView) -> JobRow {
    JobRow {
        detail: waiting_detail(reapply.waiting_for.as_deref(), ""),
        status: RowStatus::Waiting,
        waiting_for: reapply.waiting_for.clone(),
        link: Some(stacks_link(
            &reapply.database_id,
            reapply.project_id,
            reapply.target_id,
        )),
        ..JobRow::new(
            format!(
                "reapply-waiting:{}:{}:{}",
                reapply.database_id, reapply.project_id, reapply.label
            ),
            RowKind::Processing,
            if reapply.default_setup.is_some() {
                "Applying the default setup"
            } else {
                "Re-applying processing"
            },
            &reapply.label,
        )
    }
    .automatic(!reapply.personal)
}

/// A source-frame search for an artifact, in the stack line. Stop ends it
/// before its next frame.
pub(super) fn artifact_search_row(
    search: &ArtifactSearchJob,
    position: Option<usize>,
    names: &HashMap<&str, &str>,
) -> JobRow {
    let queued = search.state == ArtifactSearchState::Queued;
    JobRow {
        detail: if queued {
            String::new()
        } else {
            search.phase.clone()
        },
        status: if queued {
            RowStatus::Queued
        } else {
            RowStatus::Running
        },
        percent: if queued {
            None
        } else {
            percent(search.completed_work_units, search.total_work_units)
        },
        queue: Some(RowQueue::Stack),
        position,
        control: Some(RowControl::Stack {
            job_id: search.search_id.clone(),
        }),
        stoppable: true,
        link: Some(RowLink::view(LinkView::Stacks, &search.database_id)),
        ..JobRow::new(
            format!("artifact:{}", search.search_id),
            RowKind::ArtifactSearch,
            "Searching source frames for an artifact",
            names
                .get(search.database_id.as_str())
                .copied()
                .unwrap_or(search.database_id.as_str()),
        )
    }
}

/// A split of one filter's one-shot-color stacks into channel stacks, which
/// a person started with **Split into** on a stack's card. Stop ends it
/// before its next stack.
pub(super) fn osc_split_row(
    split: &psf_guard_stack_preview::osc_bands::OscSplitStatus,
    names: &HashMap<&str, &str>,
) -> Option<JobRow> {
    let job_id = split.job_id.clone()?;
    let database = names
        .get(split.database_id.as_str())
        .copied()
        .unwrap_or(split.database_id.as_str());
    Some(JobRow {
        detail: format!(
            "{} of {} {} split",
            grouped(split.stacks_done.min(split.stacks_total)),
            grouped(split.stacks_total),
            plural(split.stacks_total, "stack", "stacks")
        ),
        percent: percent(split.stacks_done, split.stacks_total),
        control: Some(RowControl::Stack {
            job_id: job_id.clone(),
        }),
        stoppable: true,
        link: Some(stacks_link(&split.database_id, split.project_id, None)),
        ..JobRow::new(
            format!("osc-split:{job_id}"),
            RowKind::Processing,
            "Splitting color stacks into channels",
            format!("{database} · {}", split.filter_name),
        )
    })
}

/// A PSF Studio picture the server prepares, runs a processing tool on, or
/// renders. A person's is theirs; one a page shows or the server renders
/// again after the stacks changed is automatic. Stop ends it and leaves no
/// part of a file.
pub(super) fn studio_picture_row(
    picture: &psf_guard_stack_preview::studio_render::StudioRow,
    names: &HashMap<&str, &str>,
) -> JobRow {
    use psf_guard_stack_preview::studio_render::{Stage, Work};
    use psf_stacking::concurrency::Priority;
    let database = names
        .get(picture.database_id.as_str())
        .copied()
        .unwrap_or(picture.database_id.as_str());
    let name = &picture.name;
    let title = match &picture.stage {
        Stage::Tool(tool) => format!("Running {tool} on {name}"),
        Stage::Rendering => format!("Rendering {name}"),
        Stage::Queued | Stage::WaitingForChannels | Stage::Preparing => {
            format!("Preparing {name}")
        }
    };
    // A render that waits its turn reads as a render, not a preparation.
    let title = if picture.work == Work::Render {
        format!("Rendering {name}")
    } else {
        title
    };
    let automatic = picture.priority != Priority::Interactive;
    let (status, detail) = match (&picture.stage, picture.waiting_for.as_deref()) {
        (Stage::Queued, _) => (
            RowStatus::Waiting,
            "Waiting for the picture ahead".to_string(),
        ),
        (Stage::WaitingForChannels, _) => (
            RowStatus::Waiting,
            "Waiting for the channel builds to finish".to_string(),
        ),
        (_, Some(waiting_for)) => (
            RowStatus::Waiting,
            waiting_detail(Some(waiting_for), &picture.detail),
        ),
        _ => (RowStatus::Running, picture.detail.clone()),
    };
    JobRow {
        detail,
        status,
        percent: picture
            .percent
            .filter(|_| status == RowStatus::Running)
            .map(|percent| f64::from(percent.min(100))),
        automatic,
        background: automatic,
        control: Some(RowControl::Stack {
            job_id: picture.job_id.clone(),
        }),
        stoppable: true,
        link: Some(stacks_link(&picture.database_id, picture.project_id, None)),
        ..JobRow::new(
            format!("studio-picture:{}", picture.job_id),
            RowKind::Processing,
            title,
            format!("{database} · {name}"),
        )
    }
}
