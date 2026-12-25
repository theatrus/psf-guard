//! The job that fuses: one runner for the server. A person's request runs
//! as interactive work. A refresh, after a rig's stacks changed, waits for
//! the changes to settle and for work a person started. Both take the stack
//! worker, so no build replaces a stack while it is read.

use crate::catalog::FusedCatalog;
use crate::host::{existing, projects, FusedProjects, FusionHost};
use crate::model::{FusedProject, FusedProjectId, FusedStack, FusedStackId, FusedTargetId};
use crate::model::{SourceFrame, StackSource};
use crate::sources::{channels, Channel, Rigs, Source};
use crate::store::{FusionError, FusionStore};
use psf_guard_core::job_line::catalog::{CatalogJob, CatalogWork, Settling, Step};
use psf_guard_core::job_line::Lease;
use psf_guard_stack_preview::catalog::StackCatalog;
use psf_guard_stack_preview::finished::{draw_stack, lights_of, StackLights};
use psf_guard_stack_preview::made_elsewhere::follow_new_stacks;
use psf_guard_stack_preview::{KeptCanvas, StackActivityKind};
use psf_stacking::concurrency::{ComputePool, Priority, Stop};
use psf_stacking::fuse::{
    fuse_stacks, solve_part, FuseOptions, PartLights, SharedCanvas, StackPart,
};
use psf_stacking::ids::{DatabaseId, ProjectId};
use psf_studio_core::calibration::StackSolution;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::marker::PhantomData;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The job has one runner, kept under this name.
pub(crate) const RUNNER: &str = "fuse-projects";
/// How long changes to the rigs' stacks must pause before a refresh.
const SETTLE: Duration = Duration::from_secs(60);
/// The longest a stream of changes holds a refresh back.
const SETTLE_LONGEST: Duration = Duration::from_secs(30 * 60);
/// How often waiting work looks again.
const POLL: Duration = Duration::from_millis(500);

pub struct FuseWork<H>(PhantomData<fn() -> H>);

#[derive(Default)]
pub struct Queue {
    /// Projects a person asked to fuse, in order.
    asked: VecDeque<FusedProjectId>,
    /// Projects whose rigs have new stacks.
    changed: BTreeMap<FusedProjectId, Settling>,
}

/// A project to fuse, and whether a person asked for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    project: FusedProjectId,
    asked: bool,
}

/// What the job does and what went wrong last.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub(crate) running: Option<Running>,
    /// The last failure of each channel, until it is fused.
    pub(crate) failed: HashMap<ChannelKey, String>,
    /// Why a whole project could not be fused.
    pub(crate) stopped: HashMap<FusedProjectId, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ChannelKey {
    pub project: FusedProjectId,
    pub target: Option<FusedTargetId>,
    pub filter: String,
}

/// The project being fused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(rename = "FusionRunning")]
pub struct Running {
    pub project: FusedProjectId,
    pub project_name: String,
    /// Started by a change to the rigs' stacks, not by a person.
    pub automatic: bool,
    /// What it does now, such as `Fusing OIII: placing the stack of …`.
    pub doing: String,
    /// The other work it waits for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub waiting_for: Option<String>,
    pub stopping: bool,
}

/// What was found out about the rigs' stacks, by [`Source::key`]: solving a
/// stack and reading its frames' headers each take seconds.
#[derive(Default)]
pub(crate) struct Known(Mutex<HashMap<String, Arc<KnownStack>>>);

pub(crate) struct KnownStack {
    lights: StackLights,
    solution: StackSolution,
}

impl Known {
    fn get(&self, key: &str) -> Option<Arc<KnownStack>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned()
    }

    fn keep(&self, key: String, stack: Arc<KnownStack>) {
        const MOST: usize = 500;
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if known.len() >= MOST {
            known.clear();
        }
        known.insert(key, stack);
    }
}

impl<H: FusionHost> CatalogWork for FuseWork<H> {
    type Host = H;
    type Key = String;
    type Queue = Queue;
    type Status = Status;
    type Item = Item;
    const RUNNER: &'static str = RUNNER;
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = None;

    fn next(_: &H, _: &String, queue: &mut Queue, now: Instant) -> Step<Item> {
        queue.next(now)
    }

    fn has_work(queue: &Queue) -> bool {
        !queue.asked.is_empty() || !queue.changed.is_empty()
    }

    fn run(state: &Arc<H>, _: &String, job: &CatalogJob<Self>, item: Item, stop: &Stop) {
        if let Err(error) = run(state, job, item, stop) {
            tracing::warn!(project = %item.project, "Could not fuse a project: {error}");
            job.update(|status| {
                status.stopped.insert(item.project, error);
            });
        }
        job.update(|status| status.running = None);
    }

    fn runner_failed(queue: &mut Queue, status: &mut Status) {
        *queue = Queue::default();
        if let Some(running) = status.running.take() {
            status
                .stopped
                .insert(running.project, "Fusing ended unexpectedly".into());
        }
    }
}

impl Queue {
    fn ask(&mut self, project: FusedProjectId) {
        self.changed.remove(&project);
        if !self.asked.contains(&project) {
            self.asked.push_back(project);
        }
    }

    fn change(&mut self, project: FusedProjectId, now: Instant) {
        if !self.asked.contains(&project) {
            self.changed.entry(project).or_default().touch(now);
        }
    }

    fn forget(&mut self, project: FusedProjectId) {
        self.asked.retain(|waiting| *waiting != project);
        self.changed.remove(&project);
    }

    pub(crate) fn is_asked(&self, project: FusedProjectId) -> bool {
        self.asked.contains(&project)
    }

    pub(crate) fn asked(&self) -> Vec<FusedProjectId> {
        self.asked.iter().copied().collect()
    }

    fn next(&mut self, now: Instant) -> Step<Item> {
        if let Some(project) = self.asked.pop_front() {
            return Step::Run(Item {
                project,
                asked: true,
            });
        }
        let mut soonest: Option<Duration> = None;
        for (project, changes) in &mut self.changed {
            match changes.step(now, SETTLE, Some(SETTLE_LONGEST)) {
                Step::Run(()) => {
                    let project = *project;
                    self.changed.remove(&project);
                    return Step::Run(Item {
                        project,
                        asked: false,
                    });
                }
                Step::Sleep(wait) => {
                    soonest = Some(soonest.map_or(wait, |soonest| soonest.min(wait)));
                }
                Step::Exit => {}
            }
        }
        soonest.map_or(Step::Exit, Step::Sleep)
    }
}

/// Fuses what is out of date in a project, because a person asked.
pub fn ask<H: FusionHost>(state: &Arc<H>, project: FusedProjectId) {
    let jobs = &state.fusion().jobs;
    jobs.job(RUNNER).update(|status| {
        status.stopped.remove(&project);
        status
            .failed
            .retain(|channel, _| channel.project != project);
    });
    jobs.request(state, RUNNER, |queue| queue.ask(project));
}

/// Stops fusing a project, running or waiting.
pub fn stop<H: FusionHost>(state: &H, project: FusedProjectId) {
    let job = state.fusion().jobs.job(RUNNER);
    let status = job.status();
    let runs = status
        .running
        .is_some_and(|running| running.project == project);
    job.stop_if(|queue| {
        queue.forget(project);
        runs
    });
    job.update(|status| {
        if let Some(running) = &mut status.running
            && running.project == project
        {
            running.stopping = true;
        }
    });
}

/// A project's finished stacks changed on its rig: fused projects that use
/// them are looked at again.
pub fn stacks_changed<H: FusionHost>(state: &Arc<H>, catalog: &DatabaseId, project: ProjectId) {
    look_again(state, |store| {
        let Some(ctx) = state.catalog(catalog) else {
            return Ok(Vec::new());
        };
        let guid = crate::sources::project_guid(&*ctx, project).map_err(|error| error.message())?;
        let Some(guid) = guid else {
            return Ok(Vec::new());
        };
        store
            .projects_with(catalog, &guid)
            .map_err(|error| error.to_string())
    });
}

/// A rig's database was opened while the server runs: its stacks may have
/// changed while it was away.
pub fn rig_opened<H: FusionHost>(state: &Arc<H>, catalog: &DatabaseId) {
    look_again(state, |store| {
        let mut projects = store.projects().map_err(|error| error.to_string())?;
        projects.retain(|project| {
            project
                .members
                .iter()
                .any(|member| member.catalog == *catalog)
        });
        Ok(projects)
    });
}

/// The server started: a refresh that waited when it stopped is lost, and
/// this version may fuse in another way than the last. Blocks while it reads
/// the fusion database.
pub fn server_started<H: FusionHost>(state: &Arc<H>) {
    look_again(state, |store| {
        store.projects().map_err(|error| error.to_string())
    });
}

/// Queues the projects that `find` returns. Each is fused again once changes
/// settle, if it is out of date then, a person fused it before, and stacks
/// are kept up to date automatically.
fn look_again<H: FusionHost>(
    state: &Arc<H>,
    find: impl FnOnce(&FusionStore) -> Result<Vec<FusedProject>, String>,
) {
    if !psf_guard_stack_preview::automatic::policy().enabled {
        return;
    }
    let queue = || -> Result<(), String> {
        let Some(store) = existing(&**state).map_err(|error| error.to_string())? else {
            return Ok(());
        };
        for project in find(&store)? {
            let stacks = store
                .stacks(project.id)
                .map_err(|error| error.to_string())?;
            if !stacks.is_empty() {
                state.fusion().jobs.request(state, RUNNER, |queue| {
                    queue.change(project.id, Instant::now());
                });
            }
        }
        Ok(())
    };
    if let Err(error) = queue() {
        tracing::warn!("Could not look for fused projects to refresh: {error}");
    }
}

/// The work under way, for its progress and its stop.
struct Work<'a, H: FusionHost> {
    state: &'a Arc<H>,
    job: &'a CatalogJob<FuseWork<H>>,
    project: &'a FusedProject,
    store: &'a FusionStore,
    catalog: &'a Arc<FusedCatalog>,
    stop: &'a Stop,
    priority: Priority,
}

fn run<H: FusionHost>(
    state: &Arc<H>,
    job: &CatalogJob<FuseWork<H>>,
    item: Item,
    stop: &Stop,
) -> Result<(), String> {
    let FusedProjects { store, catalog } = projects(&**state)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| FusionError::NotFound.to_string())?;
    let project = match store.project(item.project) {
        Ok(project) => project,
        // Deleted while it waited.
        Err(FusionError::NotFound) => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    job.update(|status| {
        status.stopped.remove(&project.id);
        status.running = Some(Running {
            project: project.id,
            project_name: project.name.clone(),
            automatic: !item.asked,
            doing: "Looking for stacks".into(),
            waiting_for: None,
            stopping: false,
        });
    });
    let work = Work {
        state,
        job,
        project: &project,
        store: &store,
        catalog: &catalog,
        stop,
        priority: if item.asked {
            Priority::Interactive
        } else {
            Priority::Background
        },
    };
    if !item.asked && work.is_current()? {
        return Ok(());
    }
    let Some(_worker) = work.wait_for_worker() else {
        return Ok(());
    };
    let _interactive = item
        .asked
        .then(|| state.begin_named_interactive_job(format!("fusing {}", project.name)));
    work.fuse()
}

impl<H: FusionHost> Work<'_, H> {
    fn doing(&self, doing: String) {
        self.job.update(|status| {
            if let Some(running) = &mut status.running {
                running.doing = doing;
                running.waiting_for = None;
            }
        });
    }

    fn waits_for(&self, other: Option<String>) {
        self.job.update(|status| {
            if let Some(running) = &mut status.running {
                running.waiting_for = other;
            }
        });
    }

    fn stopped(&self) -> bool {
        self.stop.requested() || self.state.shutdown().is_stopping()
    }

    /// The channels to fuse now. `None` when a rig is missing, which the
    /// project's page explains for as long as it is.
    fn channels(&self) -> Result<Option<Vec<Channel>>, String> {
        let rigs = Rigs::of(&**self.state, self.project);
        if let Some(why) = rigs.halt() {
            tracing::info!(project = %self.project.id, "Not fused: {why}");
            return Ok(None);
        }
        channels(self.project, &rigs.found)
            .map(Some)
            .map_err(|error| error.message())
    }

    /// Whether there is nothing to fuse.
    fn is_current(&self) -> Result<bool, String> {
        let kept = self.stacks()?;
        let Some(channels) = self.channels()? else {
            return Ok(true);
        };
        Ok(channels
            .iter()
            .all(|channel| !self.is_stale(channel, &kept, None)))
    }

    fn stacks(&self) -> Result<Vec<FusedStack>, String> {
        self.store
            .stacks(self.project.id)
            .map_err(|error| error.to_string())
    }

    /// Whether a channel has no fused stack of its present sources, on
    /// `canvas` when that is given.
    fn is_stale(
        &self,
        channel: &Channel,
        kept: &[FusedStack],
        canvas: Option<&SharedCanvas>,
    ) -> bool {
        !kept
            .iter()
            .any(|stack| is_current(&**self.state, self.project, channel, stack, canvas))
    }

    /// Waits until no stack is being built, and for a refresh until no work
    /// a person started runs. `None` when stopped meanwhile.
    fn wait_for_worker(&self) -> Option<Lease> {
        let previews = self.state.stack_previews();
        let rigs = Rigs::of(&**self.state, self.project).found;
        loop {
            if self.priority != Priority::Interactive
                && !self.state.wait_for_interactive_work_unless(
                    POLL,
                    || self.stop.requested(),
                    |other| self.waits_for(other.map(str::to_string)),
                )
            {
                return None;
            }
            if self.stopped() {
                return None;
            }
            // Stacks of this project that are in the line come first.
            let building = previews.active().into_iter().find(|entry| {
                entry.kind == StackActivityKind::Mono
                    && rigs.iter().any(|rig| {
                        rig.member.catalog == entry.database_id && rig.project == entry.project_id
                    })
            });
            if building.is_none()
                && let Some(lease) = previews.try_maintenance_permit()
            {
                self.waits_for(None);
                return Some(lease);
            }
            self.waits_for(Some(match building {
                Some(entry) => format!("the stack of {}", entry.label),
                None => "stacks being built".into(),
            }));
            std::thread::sleep(POLL);
        }
    }

    fn fuse(&self) -> Result<(), String> {
        let Some(mut channels) = self.channels()? else {
            return Ok(());
        };
        if channels.is_empty() {
            return Err(
                "None of the rigs has a finished stack of these targets yet. Build stacks on \
                 the rigs' Stacks pages first."
                    .into(),
            );
        }
        let all_placed = channels
            .iter()
            .flat_map(|channel| &channel.sources)
            .all(|source| self.state.fusion().known.get(&source.key()).is_some());
        if !all_placed && !psf_guard_stack_preview::stars_installed(self.state.astrometry()) {
            return Err(
                "Fusing stacks needs the star catalog, which is not installed. Install it in \
                 Settings › Storage & backups › Reference catalogs."
                    .into(),
            );
        }
        let kept = self.stacks()?;
        let mut changed = BTreeSet::new();
        while !channels.is_empty() {
            let target = channels[0].target;
            let (of_target, others): (Vec<_>, Vec<_>) = channels
                .into_iter()
                .partition(|channel| channel.target == target);
            channels = others;
            if self.stopped() {
                return Ok(());
            }
            if self.fuse_target(target, of_target, &kept)? {
                changed.extend(self.project.stack_target(target));
            }
        }
        // A stopped run starts no color work, as a stopped build does not.
        if !changed.is_empty() && !self.stopped() {
            follow_new_stacks(
                self.state,
                &(Arc::clone(self.catalog) as Arc<dyn StackCatalog>),
                self.project.number,
                &changed,
                self.priority != Priority::Interactive,
            );
        }
        Ok(())
    }

    /// Fuses the filters of one target, or of the mosaic, on one canvas.
    /// Returns whether it has a new stack.
    fn fuse_target(
        &self,
        target: Option<FusedTargetId>,
        channels: Vec<Channel>,
        kept: &[FusedStack],
    ) -> Result<bool, String> {
        let canvas = canvas_of(&**self.state, self.project, target);
        let now = canvas.kept();
        if channels
            .iter()
            .all(|channel| !self.is_stale(channel, kept, now.as_ref()))
            && now.is_some()
        {
            return Ok(false);
        }
        // Every filter's stacks are placed on the sky first, so that the
        // canvas suits all of them.
        let mut ready = Vec::new();
        for channel in channels {
            match self.solve(&channel) {
                Ok(Some(parts)) => ready.push((channel, parts)),
                Ok(None) => return Ok(false),
                Err(error) => self.failed(&channel, error),
            }
        }
        if ready.is_empty() {
            return Ok(false);
        }
        let all: Vec<&StackPart> = ready
            .iter()
            .flat_map(|(_, parts)| parts.iter().map(|(part, _)| part))
            .collect();
        let at_once = ready.iter().map(|(_, parts)| parts.len()).max();
        let shared = canvas.for_stacks(&all, at_once.unwrap_or(1))?;
        let mut fused = false;
        for (channel, parts) in &ready {
            if self.stopped() {
                return Ok(fused);
            }
            if !self.is_stale(channel, kept, Some(&shared)) {
                continue;
            }
            match self.fuse_channel(channel, parts, &shared) {
                Ok(true) => {
                    fused = true;
                    self.job.update(|status| {
                        status.failed.remove(&self.key(channel));
                    });
                    canvas.keep(&shared)?;
                }
                Ok(false) => return Ok(fused),
                Err(error) => self.failed(channel, error),
            }
        }
        Ok(fused)
    }

    fn key(&self, channel: &Channel) -> ChannelKey {
        ChannelKey {
            project: self.project.id,
            target: channel.target,
            filter: channel.filter.clone(),
        }
    }

    fn failed(&self, channel: &Channel, error: String) {
        tracing::warn!(
            project = %self.project.id,
            filter = %channel.filter,
            "Could not fuse a filter: {error}"
        );
        let key = self.key(channel);
        self.job.update(|status| {
            status.failed.insert(key, error);
        });
    }

    /// The channel's stacks, each with its place on the sky and what its
    /// frames say of it. `None` when stopped.
    #[allow(clippy::type_complexity)]
    fn solve(&self, channel: &Channel) -> Result<Option<Vec<(StackPart, StackLights)>>, String> {
        let catalogs = psf_guard_stack_preview::star_folder(self.state.astrometry());
        let mut parts = Vec::with_capacity(channel.sources.len());
        for source in &channel.sources {
            if self.stopped() {
                return Ok(None);
            }
            let part = StackPart {
                lights: PartLights {
                    telescope: None,
                    exposure_seconds: Some(source.stack.exposure_seconds),
                },
                path: source.stack.path.clone(),
                label: source.label.clone(),
                hint: Default::default(),
                solution: None,
            };
            let key = source.key();
            if let Some(known) = self.state.fusion().known.get(&key) {
                parts.push((
                    StackPart {
                        hint: known.lights.hint,
                        lights: PartLights {
                            telescope: known.lights.telescope.clone(),
                            ..part.lights
                        },
                        solution: Some(known.solution.clone()),
                        ..part
                    },
                    known.lights.clone(),
                ));
                continue;
            }
            self.doing(format!(
                "{}: reading the frames of {}",
                channel.filter, source.label
            ));
            let lights =
                lights_of(&*source.rig.catalog, &source.stack).map_err(|error| error.message())?;
            let mut part = StackPart {
                hint: lights.hint,
                lights: PartLights {
                    telescope: lights.telescope.clone(),
                    ..part.lights
                },
                ..part
            };
            let lease = self.lease(&part);
            solve_part(
                &mut part,
                &FuseOptions {
                    catalogs: catalogs.as_deref(),
                    canvas: None,
                    workers: Some(lease.workers),
                },
                &mut |doing| self.doing(format!("{}: {doing}", channel.filter)),
            )?;
            if let Some(solution) = &part.solution {
                self.state.fusion().known.keep(
                    key,
                    Arc::new(KnownStack {
                        lights: lights.clone(),
                        solution: solution.clone(),
                    }),
                );
            }
            parts.push((part, lights));
        }
        Ok(Some(parts))
    }

    fn lease(&self, part: &StackPart) -> psf_stacking::concurrency::WorkerLease {
        let wanted = psf_stacking::concurrency::plan_workers(
            None,
            &self.state.worker_policy(),
            self.priority,
            psf_stacking::concurrency::probe_frame_pixels(&part.path),
        );
        self.state.lease_workers(self.priority, wanted.workers)
    }

    /// Fuses a channel's stacks onto the canvas and keeps the result in
    /// place of the last. False when stopped.
    fn fuse_channel(
        &self,
        channel: &Channel,
        parts: &[(StackPart, StackLights)],
        canvas: &SharedCanvas,
    ) -> Result<bool, String> {
        let id = FusedStackId::new();
        let files = self.catalog.files(id);
        let made = self.make_stack(channel, parts, canvas, id);
        match made {
            Ok(Some(stack)) => {
                self.store
                    .keep_stack(&stack)
                    .inspect_err(|_| files.remove())
                    .map_err(|error| error.to_string())?;
                // The files of the stack it replaces stay for a day, as a
                // build's do: a color preview may be reading them.
                self.catalog.publish(self.store, self.project.id)?;
                Ok(true)
            }
            Ok(None) => {
                files.remove();
                Ok(false)
            }
            Err(error) => {
                files.remove();
                Err(error)
            }
        }
    }

    fn make_stack(
        &self,
        channel: &Channel,
        parts: &[(StackPart, StackLights)],
        canvas: &SharedCanvas,
        id: FusedStackId,
    ) -> Result<Option<FusedStack>, String> {
        let files = self.catalog.files(id);
        for folder in [&files.folder, &self.state.fusion().folder(self.project.id)] {
            std::fs::create_dir_all(folder)
                .map_err(|error| format!("Creating {}: {error}", folder.display()))?;
        }
        let catalogs = psf_guard_stack_preview::star_folder(self.state.astrometry());
        let lease = self.lease(&parts[0].0);
        let stacks: Vec<StackPart> = parts.iter().map(|(part, _)| part.clone()).collect();
        let Some(fused) = fuse_stacks(
            &stacks,
            &files.fits,
            &FuseOptions {
                catalogs: catalogs.as_deref(),
                canvas: Some(canvas),
                workers: Some(lease.workers),
            },
            self.stop,
            &mut |doing| self.doing(format!("{}: {doing}", channel.filter)),
        )?
        else {
            return Ok(None);
        };
        self.doing(format!("{}: drawing the preview", channel.filter));
        let image = psf_stacking::image_io::open_linear_frame(&files.fits)
            .map_err(|error| format!("Reading the fused stack: {error}"))?
            .image;
        ComputePool::take("fused-preview", lease.workers)
            .map_err(|error| error.to_string())?
            .install(|| draw_stack(&image, &files.screen, &files.original))?;
        Ok(Some(FusedStack {
            id,
            project: self.project.id,
            target: channel.target,
            filter: channel.filter.clone(),
            inputs: channel.inputs(self.project.cover),
            canvas: canvas.id(),
            created_unix_seconds: unix_now(),
            summary: fused.sentence(),
            notes: fused.notes.clone(),
            sources: channel
                .sources
                .iter()
                .zip(parts)
                .zip(&fused.parts)
                .map(|((source, (_, lights)), part)| record(source, lights, part))
                .collect(),
        }))
    }
}

/// The canvas of a target's fused stacks, or of the mosaic's.
pub(crate) fn canvas_of<H: FusionHost>(
    state: &H,
    project: &FusedProject,
    target: Option<FusedTargetId>,
) -> KeptCanvas {
    KeptCanvas::at(
        state.fusion().folder(project.id).join(format!(
            "canvas-{}-{:?}.json",
            target.map_or_else(|| "mosaic".to_string(), |target| target.to_string()),
            project.cover
        )),
        project.cover,
    )
}

/// Whether `stack` is made from the channel's present stacks, on `canvas`
/// when that is given.
pub(crate) fn is_current<H: FusionHost>(
    state: &H,
    project: &FusedProject,
    channel: &Channel,
    stack: &FusedStack,
    canvas: Option<&SharedCanvas>,
) -> bool {
    is_of(stack, channel)
        && stack.inputs == channel.inputs(project.cover)
        && canvas.is_none_or(|canvas| canvas.id() == stack.canvas)
        && crate::catalog::stack_files(state.fusion().folders(), stack.id)
            .fits
            .is_file()
}

/// Whether `stack` is of `channel`.
pub(crate) fn is_of(stack: &FusedStack, channel: &Channel) -> bool {
    stack.target == channel.target && stack.filter.eq_ignore_ascii_case(&channel.filter)
}

/// The record a fused stack keeps of one of the stacks it was made from.
fn record(
    source: &Source,
    lights: &StackLights,
    part: &psf_stacking::fuse::FusedPart,
) -> StackSource {
    let member = &source.rig.member;
    let guids: HashMap<_, _> = lights
        .frames
        .iter()
        .map(|(image, guid)| (*image, guid.clone()))
        .collect();
    let mut seen = HashSet::new();
    StackSource {
        telescope: lights.telescope.clone(),
        camera: lights.camera.clone(),
        focal_length_mm: lights.focal_length_mm,
        scale_arcsec: part.scale_arcsec,
        catalog: member.catalog.clone(),
        catalog_name: member.catalog_name.clone(),
        project: member.project.clone(),
        project_name: member.project_name.clone(),
        target: source.target.as_ref().map(|target| target.guid.clone()),
        target_name: source.stack.target_name.clone(),
        panel: source.panel,
        job: source.stack.job.clone(),
        group: source.stack.group,
        telescope_index: source.stack.telescope,
        revision: source.stack.revision.clone(),
        filter: source.stack.filter.clone(),
        frames: source
            .stack
            .frames
            .iter()
            .filter(|image| seen.insert(**image))
            .map(|image| SourceFrame {
                image: *image,
                guid: guids.get(image).cloned().flatten(),
            })
            .collect(),
        exposure_seconds: source.stack.exposure_seconds,
        nights: lights.nights.clone(),
        masters: source.stack.masters.clone(),
        share: part.share,
        star_width_arcsec: part.star_width_arcsec,
        missing: part.missing,
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// Runs [`sweep`] soon after the server starts, then once a day.
pub fn spawn_sweep<H: FusionHost>(state: &Arc<H>) {
    psf_guard_core::schedule::every(
        state,
        "fused project cleanup",
        psf_guard_core::schedule::Every::after(
            Duration::from_secs(10 * 60),
            Duration::from_secs(24 * 60 * 60),
        ),
        |state| async move {
            let swept = tokio::task::spawn_blocking(move || sweep(&*state)).await;
            if let Ok(Err(error)) = swept {
                tracing::warn!("Could not clean up the files of fused projects: {error}");
            }
        },
    );
}

/// Lists every project's stacks again, in case a stop came between keeping
/// a stack and listing it, and removes what is left of deleted projects.
/// The files of stacks are removed by the hourly cleanup of stacks.
pub fn sweep<H: FusionHost>(state: &H) -> Result<(), FusionError> {
    const AGE: Duration = Duration::from_secs(24 * 60 * 60);
    let Some(FusedProjects { store, catalog }) = projects(state)? else {
        // No database: files may belong to one that is away. Leave them.
        return Ok(());
    };
    let known = store.projects()?;
    for project in &known {
        if let Err(error) = catalog.publish(&store, project.id) {
            tracing::warn!(project = %project.id, "Could not list the fused stacks: {error}");
        }
    }
    let is_old = |path: &std::path::Path| {
        std::fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > AGE)
    };
    for folder in std::fs::read_dir(state.fusion().folders())
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
    {
        // Only folders named by a project's id are a project's.
        let id = folder
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.parse::<FusedProjectId>().ok());
        if id.is_some_and(|id| !known.iter().any(|project| project.id == id)) && is_old(&folder) {
            let _ = std::fs::remove_dir_all(&folder);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
