//! A fused project as its page shows it.

use crate::host::{existing, FusionHost};
use crate::job::{canvas_of, is_current, is_of, ChannelKey, RUNNER};
use crate::model::{
    FusedProject, FusedProjectId, FusedStack, FusedStackId, FusedTargetId, Member, StackSource,
};
use crate::sources::{channels, Channel, Rig, Rigs, Source};
use crate::store::{FusionError, FusionStore};
use psf_guard_api::error::AppError;
use psf_stacking::ids::{DatabaseId, ImageId, ProjectId, TargetId};
use serde::Serialize;

/// A fused project in a list.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct FusedProjectSummary {
    pub project: FusedProject,
    /// The filters that have a fused stack.
    pub filters: Vec<String>,
    /// The total exposure of every filter's stacks.
    pub exposure_seconds: f64,
    /// A stack to show for it: the newest.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shown: Option<FusedStackId>,
    /// Whether any filter has new stacks to fuse.
    pub out_of_date: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub job: Option<FusionJob>,
}

/// A project's work, under way or waiting its turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
pub struct FusionJob {
    /// Waits for another fused project to finish.
    pub queued: bool,
    /// Started by a change to the rigs' stacks, not by a person.
    pub automatic: bool,
    pub doing: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub waiting_for: Option<String>,
    pub stopping: bool,
}

/// A fused project's page.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct FusedProjectView {
    pub project: FusedProject,
    pub members: Vec<FusedMemberView>,
    pub channels: Vec<FusedChannelView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub job: Option<FusionJob>,
    /// Why nothing is fused now: a rig is missing, or the last run stopped
    /// before it fused anything.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

/// A member project, with its row for links while its catalog is there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
pub struct FusedMemberView {
    pub member: Member,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project_id: Option<ProjectId>,
    /// Why it cannot be read now.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub problem: Option<String>,
    /// Its targets that have frames, for editing the matches.
    pub targets: Vec<FusedMemberTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
pub struct FusedMemberTarget {
    /// The target's GUID.
    pub target: String,
    pub name: String,
}

/// Where a filter's fused stack stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum FusedChannelState {
    /// The rigs have stacks and none was fused yet.
    New,
    Current,
    /// The rigs' stacks changed since.
    OutOfDate,
    /// It is kept as it is, since a rig is missing or no rig has the stacks
    /// it was made from.
    Kept,
}

/// One filter of a target, or of the mosaic.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct FusedChannelView {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target: Option<FusedTargetId>,
    pub target_name: String,
    pub filter: String,
    pub state: FusedChannelState,
    /// What changed since the stack was fused, as sentences.
    pub changes: Vec<String>,
    /// Why the last try failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stack: Option<FusedStackView>,
    /// The rigs' stacks that would be fused now.
    pub sources: Vec<FusedSourceView>,
}

/// A finished fused stack and what it was made from.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct FusedStackView {
    pub id: FusedStackId,
    #[ts(type = "number")]
    pub created_unix_seconds: i64,
    pub summary: String,
    pub notes: Vec<String>,
    pub frames: usize,
    pub exposure_seconds: f64,
    pub sources: Vec<FusedSourceView>,
}

/// A rig's stack: one that would be fused now, or one that was.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct FusedSourceView {
    pub catalog: DatabaseId,
    /// The rig's name now, or when the stack was fused if it is gone.
    pub catalog_name: String,
    pub project_name: String,
    pub target_name: String,
    /// The rows its links open. Absent when the rig, the project or the
    /// target is gone, or for a stack of a whole mosaic.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project_id: Option<ProjectId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target_id: Option<TargetId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub panel: Option<u32>,
    /// The filter's name on that rig.
    pub filter: String,
    pub frames: usize,
    pub exposure_seconds: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub telescope: Option<String>,
    /// What only a finished fused stack has.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub part: Option<FusedSourcePart>,
}

/// What one rig's stack is in a fused stack.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct FusedSourcePart {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub camera: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub focal_length_mm: Option<f64>,
    pub scale_arcsec: f64,
    pub nights: Vec<String>,
    pub masters: usize,
    /// How much of the fused stack is this stack's, 0 to 1.
    pub share: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub star_width_arcsec: Option<f64>,
    /// The part of the fused stack it does not cover, 0 to 1.
    pub missing: f64,
}

/// A fused project that a project's stacks are used in.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct FusionUse {
    pub project: FusedProjectId,
    pub name: String,
    /// The other rigs in it.
    pub with: Vec<String>,
    pub out_of_date: bool,
    /// Its stacks that use the project's, or the frame asked about.
    pub stacks: Vec<FusedStackUse>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
pub struct FusedStackUse {
    pub id: FusedStackId,
    pub target_name: String,
    pub filter: String,
}

/// What a channel stands at, beside its finished stack.
struct Standing<'a> {
    channel: &'a Channel,
    stack: Option<&'a FusedStack>,
    state: FusedChannelState,
}

/// Compares the rigs' present stacks with the fused ones. A stack whose
/// channel is gone is not in the result.
fn standings<'a, H: FusionHost>(
    state: &H,
    project: &FusedProject,
    rigs: &Rigs,
    channels: &'a [Channel],
    stacks: &'a [FusedStack],
) -> Vec<Standing<'a>> {
    channels
        .iter()
        .map(|channel| {
            let stack = stacks.iter().find(|stack| is_of(stack, channel));
            let canvas = canvas_of(state, project, channel.target).kept();
            Standing {
                channel,
                stack,
                state: match stack {
                    None => FusedChannelState::New,
                    Some(_) if !rigs.missing.is_empty() => FusedChannelState::Kept,
                    Some(stack) if is_current(state, project, channel, stack, canvas.as_ref()) => {
                        FusedChannelState::Current
                    }
                    Some(_) => FusedChannelState::OutOfDate,
                },
            }
        })
        .collect()
}

/// The work a project has, running or waiting for its turn.
fn job_of<H: FusionHost>(state: &H, project: FusedProjectId) -> Option<FusionJob> {
    let job = state.fusion().jobs.existing(RUNNER)?;
    let status = job.status();
    if let Some(running) = status.running.filter(|running| running.project == project) {
        return Some(FusionJob {
            queued: false,
            automatic: running.automatic,
            doing: running.doing,
            waiting_for: running.waiting_for,
            stopping: running.stopping,
        });
    }
    job.queue().is_asked(project).then(|| FusionJob {
        queued: true,
        automatic: false,
        doing: "Waiting for another fused project".into(),
        waiting_for: None,
        stopping: false,
    })
}

/// The projects being fused and those waiting for their turn, by name, for
/// the server's list of jobs.
pub fn jobs<H: FusionHost>(state: &H) -> Vec<(FusedProjectId, String, FusionJob)> {
    let Some(job) = state.fusion().jobs.existing(RUNNER) else {
        return Vec::new();
    };
    let running = job.status().running;
    let waiting = job.queue().asked();
    let store = existing(state).ok().flatten();
    let name = |id: FusedProjectId| {
        store
            .as_ref()
            .and_then(|store| store.project(id).ok())
            .map(|project| project.name)
    };
    running
        .map(|running| (running.project, running.project_name))
        .into_iter()
        .chain(waiting.into_iter().filter_map(|id| Some((id, name(id)?))))
        .filter_map(|(id, name)| Some((id, name, job_of(state, id)?)))
        .collect()
}

/// Every fused project.
pub(crate) fn list<H: FusionHost>(state: &H) -> Result<Vec<FusedProjectSummary>, AppError> {
    let Some(store) = existing(state)? else {
        return Ok(Vec::new());
    };
    store
        .projects()?
        .into_iter()
        .map(|project| summary(state, &store, project))
        .collect()
}

pub(crate) fn summary<H: FusionHost>(
    state: &H,
    store: &FusionStore,
    project: FusedProject,
) -> Result<FusedProjectSummary, AppError> {
    let stacks = store.stacks(project.id)?;
    let mut filters: Vec<String> = Vec::new();
    for stack in &stacks {
        if !filters.contains(&stack.filter) {
            filters.push(stack.filter.clone());
        }
    }
    Ok(FusedProjectSummary {
        filters,
        exposure_seconds: stacks
            .iter()
            .flat_map(|stack| &stack.sources)
            .map(|source| source.exposure_seconds)
            .sum(),
        shown: stacks
            .iter()
            .max_by_key(|stack| stack.created_unix_seconds)
            .map(|stack| stack.id),
        out_of_date: is_out_of_date(state, &project, &stacks)?,
        job: job_of(state, project.id),
        project,
    })
}

/// Whether a project that was fused has something new to fuse.
fn is_out_of_date<H: FusionHost>(
    state: &H,
    project: &FusedProject,
    stacks: &[FusedStack],
) -> Result<bool, AppError> {
    if stacks.is_empty() {
        return Ok(false);
    }
    let rigs = Rigs::of(state, project);
    if !rigs.missing.is_empty() {
        return Ok(false);
    }
    let channels = channels(project, &rigs.found)?;
    Ok(standings(state, project, &rigs, &channels, stacks)
        .iter()
        .any(|standing| standing.state != FusedChannelState::Current))
}

/// The page of one fused project.
pub(crate) fn page<H: FusionHost>(
    state: &H,
    id: FusedProjectId,
) -> Result<FusedProjectView, AppError> {
    let store = existing(state)?.ok_or(FusionError::NotFound)?;
    let project = store.project(id)?;
    let stacks = store.stacks(id)?;
    let rigs = Rigs::of(state, &project);
    let channels = channels(&project, &rigs.found)?;
    let status = state
        .fusion()
        .jobs
        .existing(RUNNER)
        .map(|job| job.status())
        .unwrap_or_default();
    let target_name = |target: Option<FusedTargetId>| {
        target
            .and_then(|id| project.targets.iter().find(|target| target.id == id))
            .map_or_else(|| project.name.clone(), |target| target.name.clone())
    };
    let mut views: Vec<FusedChannelView> = standings(state, &project, &rigs, &channels, &stacks)
        .into_iter()
        .map(|standing| {
            let channel = standing.channel;
            FusedChannelView {
                target: channel.target,
                target_name: target_name(channel.target),
                filter: channel.filter.clone(),
                state: standing.state,
                changes: match (standing.state, standing.stack) {
                    (FusedChannelState::OutOfDate, Some(stack)) => changes(channel, stack),
                    _ => Vec::new(),
                },
                error: status
                    .failed
                    .get(&ChannelKey {
                        project: id,
                        target: channel.target,
                        filter: channel.filter.clone(),
                    })
                    .cloned(),
                stack: standing.stack.map(|stack| stack_view(stack, &rigs)),
                sources: channel.sources.iter().map(present_source).collect(),
            }
        })
        .collect();
    // A stack whose filter no rig has a stack of now.
    for stack in &stacks {
        if !channels.iter().any(|channel| is_of(stack, channel)) {
            views.push(FusedChannelView {
                target: stack.target,
                target_name: target_name(stack.target),
                filter: stack.filter.clone(),
                state: FusedChannelState::Kept,
                changes: if rigs.missing.is_empty() {
                    vec!["The rigs no longer have the stacks this was fused from.".into()]
                } else {
                    Vec::new()
                },
                error: None,
                stack: Some(stack_view(stack, &rigs)),
                sources: Vec::new(),
            });
        }
    }
    let place = |view: &FusedChannelView| {
        project
            .targets
            .iter()
            .position(|target| Some(target.id) == view.target)
    };
    // The filters stay in their order within each target.
    views.sort_by_key(place);
    Ok(FusedProjectView {
        members: project
            .members
            .iter()
            .map(|member| member_view(member, &rigs))
            .collect(),
        channels: views,
        job: job_of(state, id),
        error: rigs.halt().or_else(|| status.stopped.get(&id).cloned()),
        project,
    })
}

impl FusedMemberView {
    /// A project that its catalog has now.
    pub(crate) fn of(rig: &Rig) -> Self {
        Self {
            member: rig.member.clone(),
            project_id: Some(rig.project),
            problem: None,
            targets: rig
                .targets
                .iter()
                .filter(|target| target.has_frames)
                .map(|target| FusedMemberTarget {
                    target: target.guid.clone(),
                    name: target.name.clone(),
                })
                .collect(),
        }
    }
}

fn member_view(member: &Member, rigs: &Rigs) -> FusedMemberView {
    let is = |other: &Member| other.catalog == member.catalog && other.project == member.project;
    match rigs.found.iter().find(|rig| is(&rig.member)) {
        Some(rig) => FusedMemberView::of(rig),
        None => FusedMemberView {
            member: member.clone(),
            project_id: None,
            problem: rigs
                .missing
                .iter()
                .find(|(other, _)| is(other))
                .map(|(member, missing)| format!("{}.", missing.sentence(member))),
            targets: Vec::new(),
        },
    }
}

fn stack_view(stack: &FusedStack, rigs: &Rigs) -> FusedStackView {
    FusedStackView {
        id: stack.id,
        created_unix_seconds: stack.created_unix_seconds,
        summary: stack.summary.clone(),
        notes: stack.notes.clone(),
        frames: stack.sources.iter().map(|source| source.frames.len()).sum(),
        exposure_seconds: stack
            .sources
            .iter()
            .map(|source| source.exposure_seconds)
            .sum(),
        sources: stack
            .sources
            .iter()
            .map(|source| recorded_source(source, rigs))
            .collect(),
    }
}

fn present_source(source: &Source) -> FusedSourceView {
    FusedSourceView {
        catalog: source.rig.member.catalog.clone(),
        catalog_name: source.rig.member.catalog_name.clone(),
        project_name: source.rig.member.project_name.clone(),
        target_name: source.stack.target_name.clone(),
        project_id: Some(source.rig.project),
        target_id: source.target.as_ref().map(|target| target.id),
        panel: source.panel,
        filter: source.stack.filter.clone(),
        frames: source.stack.frames.len(),
        exposure_seconds: source.stack.exposure_seconds,
        telescope: source.stack.telescope_label.clone(),
        part: None,
    }
}

fn recorded_source(source: &StackSource, rigs: &Rigs) -> FusedSourceView {
    let rig = rigs.found.iter().find(|rig| {
        rig.member.catalog == source.catalog
            && rig.member.project.eq_ignore_ascii_case(&source.project)
    });
    FusedSourceView {
        catalog: source.catalog.clone(),
        catalog_name: rig.map_or_else(
            || source.catalog_name.clone(),
            |rig| rig.member.catalog_name.clone(),
        ),
        project_name: source.project_name.clone(),
        target_name: source.target_name.clone(),
        project_id: rig.map(|rig| rig.project),
        target_id: rig.zip(source.target.as_ref()).and_then(|(rig, guid)| {
            rig.targets
                .iter()
                .find(|target| target.guid.eq_ignore_ascii_case(guid))
                .map(|target| target.id)
        }),
        panel: source.panel,
        filter: source.filter.clone(),
        frames: source.frames.len(),
        exposure_seconds: source.exposure_seconds,
        telescope: source.telescope.clone(),
        part: Some(FusedSourcePart {
            camera: source.camera.clone(),
            focal_length_mm: source.focal_length_mm,
            scale_arcsec: source.scale_arcsec,
            nights: source.nights.clone(),
            masters: source.masters.len(),
            share: source.share,
            star_width_arcsec: source.star_width_arcsec,
            missing: source.missing,
        }),
    }
}

/// What is different between the rigs' stacks now and those `stack` was
/// fused from.
fn changes(channel: &Channel, stack: &FusedStack) -> Vec<String> {
    let is_same = |now: &Source, then: &StackSource| {
        now.rig.member.project.eq_ignore_ascii_case(&then.project)
            && now.rig.member.catalog == then.catalog
            && now.target.as_ref().map(|target| &target.guid) == then.target.as_ref()
            && now.stack.telescope == then.telescope_index
    };
    let mut changes = Vec::new();
    for now in &channel.sources {
        let before: Vec<_> = stack
            .sources
            .iter()
            .filter(|then| is_same(now, then))
            .collect();
        if before.is_empty() {
            changes.push(format!("{} has a stack that was not fused yet.", now.label));
        } else if !before
            .iter()
            .any(|then| then.job == now.stack.job && then.revision == now.stack.revision)
        {
            changes.push(format!("{} has a newer stack.", now.label));
        }
    }
    for then in &stack.sources {
        if !channel.sources.iter().any(|now| is_same(now, then)) {
            changes.push(format!(
                "{} no longer has its stack of {}.",
                then.catalog_name, then.target_name
            ));
        }
    }
    if changes.is_empty() {
        changes.push("The sky in the picture or the way stacks are fused changed.".into());
    }
    changes.dedup();
    changes
}

/// The fused projects that use a project's stacks. With `image`, only the
/// fused stacks that frame is part of, and no project without one.
pub(crate) fn uses<H: FusionHost>(
    state: &H,
    catalog: &DatabaseId,
    project: ProjectId,
    image: Option<ImageId>,
) -> Result<Vec<FusionUse>, AppError> {
    let Some(store) = existing(state)? else {
        return Ok(Vec::new());
    };
    let ctx = state.catalog(catalog).ok_or(AppError::NotFound)?;
    let Some(guid) = psf_guard_stack_preview::catalog::project_guid(&*ctx, project)? else {
        return Ok(Vec::new());
    };
    let mut uses = Vec::new();
    for fused in store.projects_with(catalog, &guid)? {
        let stacks = store.stacks(fused.id)?;
        let named = |stack: &FusedStack| FusedStackUse {
            id: stack.id,
            target_name: stack
                .target
                .and_then(|id| fused.targets.iter().find(|target| target.id == id))
                .map_or_else(|| fused.name.clone(), |target| target.name.clone()),
            filter: stack.filter.clone(),
        };
        let with_it: Vec<FusedStackUse> = stacks
            .iter()
            .filter(|stack| {
                stack.sources.iter().any(|source| {
                    source.catalog == *catalog
                        && source.project.eq_ignore_ascii_case(&guid)
                        && image.is_none_or(|image| {
                            source.frames.iter().any(|frame| frame.image == image)
                        })
                })
            })
            .map(named)
            .collect();
        if image.is_some() && with_it.is_empty() {
            continue;
        }
        uses.push(FusionUse {
            project: fused.id,
            name: fused.name.clone(),
            with: fused
                .members
                .iter()
                .filter(|member| member.catalog != *catalog || member.project != guid)
                .map(|member| {
                    state.catalog(&member.catalog).map_or_else(
                        || member.catalog_name.clone(),
                        |catalog| catalog.catalog().name.clone(),
                    )
                })
                .collect(),
            // A frame's details do not need it, and it reads every rig.
            out_of_date: image.is_none() && is_out_of_date(state, &fused, &stacks)?,
            stacks: with_it,
        });
    }
    Ok(uses)
}
