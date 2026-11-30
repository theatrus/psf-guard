//! Preparing a picture on the server: its tile store, then the processing
//! tools after the Linear stage. One picture at a time per database.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use psf_studio_core::tools::host::CancelSignal;

use super::picture::{self, Source};
use super::{rank, sooner, Ask, Looked, Rows, Stage, StudioRenderLine, StudioRow, Superseded};
use crate::concurrency::{ComputePool, Priority, Stop};
use crate::server::database_context::DatabaseContext;
use crate::server::job_line::catalog::{CatalogJob, CatalogWork, Step};
use crate::server::state::AppState;

/// How often a job that waits for a person's work, or for channel builds,
/// looks again.
pub(super) const LOOK_EVERY: Duration = Duration::from_millis(200);
const CHANNELS_LOOK_EVERY: Duration = Duration::from_secs(1);

/// Why a request ended when a newer one took its turn.
pub(super) const REPLACED: &str = "A newer request for this picture replaced this one.";
/// Why a request ended when a person stopped its job.
pub(super) const STOPPED: &str = "Stopped before the picture was rendered.";

/// One document of a picture to prepare, with the requests that wait for
/// it. Its requests name the same document, so they need the same store
/// and the same tool results.
pub(super) struct Preparation {
    job_id: String,
    ctx: Arc<DatabaseContext>,
    document_id: String,
    name: String,
    project_id: i32,
    target_id: Option<i32>,
    source: Source,
    /// The store the document is prepared into.
    store: std::path::PathBuf,
    asks: Vec<Ask>,
}

impl Preparation {
    /// The most urgent of its requests; background work when none is left.
    fn priority(&self) -> Priority {
        self.asks
            .iter()
            .map(|ask| ask.priority)
            .reduce(sooner)
            .unwrap_or(Priority::Background)
    }

    fn first(&self) -> u64 {
        self.asks.iter().map(|ask| ask.number).min().unwrap_or(0)
    }

    fn row(&self) -> StudioRow {
        StudioRow {
            job_id: self.job_id.clone(),
            database_id: self.ctx.id.clone(),
            project_id: self.project_id,
            document_id: self.document_id.clone(),
            name: self.name.clone(),
            work: super::Work::Prepare,
            stage: Stage::Queued,
            detail: String::new(),
            percent: None,
            priority: self.priority(),
            waiting_for: None,
        }
    }

    /// Adds a request, or raises the priority of the one it repeats.
    fn join(&mut self, ask: Ask) {
        match self.asks.iter_mut().find(|known| known.key == ask.key) {
            Some(known) => {
                known.priority = sooner(known.priority, ask.priority);
                known.save_to_project |= ask.save_to_project;
            }
            None => self.asks.push(ask),
        }
    }
}

/// The preparation that runs now.
pub(super) struct RunningPreparation {
    preparation: Preparation,
    superseded: Superseded,
    /// Whether it is still writing the store, which a newer request for
    /// the same store waits for.
    storing: bool,
}

/// One database's pictures to prepare.
#[derive(Default)]
pub(super) struct PrepareQueue {
    pending: Vec<Preparation>,
    running: Option<RunningPreparation>,
}

/// What the runner is handed: which preparation runs. The preparation
/// itself stays in the queue, where requests join and leave it.
pub(super) struct Turn {
    job_id: String,
    superseded: Superseded,
}

pub(super) struct StudioPrepares;

/// Whether builds of the picture's channels are queued, running or being
/// prepared, so the picture waits for their stacks.
fn waits_for_channels(state: &AppState, preparation: &Preparation) -> bool {
    let database_id = &preparation.ctx.id;
    let mut keys = vec![super::super::project_channels_key(
        database_id,
        preparation.project_id,
    )];
    if let Some(target_id) = preparation.target_id {
        keys.push(super::super::channel_key(
            database_id,
            preparation.project_id,
            target_id,
        ));
    }
    state.stack_previews.line.holds_any(&keys)
}

impl CatalogWork for StudioPrepares {
    type Queue = PrepareQueue;
    type Status = Rows;
    type Item = Turn;
    const RUNNER: &'static str = "studio-prepare";
    /// A stop ends the preparation before its store is written, or ends
    /// the tool in hand.
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = Some("a PSF Studio picture being prepared");

    fn next(state: &AppState, catalog: &str, queue: &mut PrepareQueue, _: Instant) -> Step<Turn> {
        if queue.pending.is_empty() {
            return Step::Exit;
        }
        // A person's pictures first, then the ones a page shows, each in
        // the order asked for.
        let mut order: Vec<usize> = (0..queue.pending.len()).collect();
        order.sort_by_key(|at| {
            let preparation = &queue.pending[*at];
            (rank(preparation.priority()), preparation.first())
        });
        let job = state
            .stack_previews
            .studio_renders
            .prepares
            .existing(catalog);
        let mut waiting = Vec::new();
        for at in order {
            if waits_for_channels(state, &queue.pending[at]) {
                waiting.push(queue.pending[at].job_id.clone());
                continue;
            }
            let preparation = queue.pending.remove(at);
            let turn = Turn {
                job_id: preparation.job_id.clone(),
                superseded: Superseded::default(),
            };
            queue.running = Some(RunningPreparation {
                preparation,
                superseded: turn.superseded.clone(),
                storing: true,
            });
            return Step::Run(turn);
        }
        if let Some(job) = job {
            job.update(|rows| {
                for job_id in &waiting {
                    if let Some(row) = rows.of(job_id) {
                        row.stage = Stage::WaitingForChannels;
                    }
                }
            });
        }
        Step::Sleep(CHANNELS_LOOK_EVERY)
    }

    fn run(state: &Arc<AppState>, _: &str, job: &CatalogJob<Self>, turn: Turn, stop: &Stop) {
        let line = &state.stack_previews.studio_renders;
        let halt = Halt {
            stop: stop.clone(),
            superseded: turn.superseded.clone(),
            state: Arc::clone(state),
        };
        let outcome = prepare(state, job, &turn, &halt);
        let finished = job.queue().running.take();
        job.update(|rows| rows.remove(&turn.job_id));
        let Some(finished) = finished else {
            return;
        };
        match outcome {
            // The picture is prepared: its requests go on to be rendered.
            Ok(()) => {
                for ask in finished.preparation.asks {
                    super::render::request(line, state, ask);
                }
            }
            Err(reason) => {
                if !halt.requested() {
                    tracing::warn!(
                        "Could not prepare the Studio picture {}: {reason}",
                        finished.preparation.document_id
                    );
                }
                for ask in finished.preparation.asks {
                    line.end(&ask.key, reason.clone());
                }
            }
        }
    }

    fn has_work(queue: &PrepareQueue) -> bool {
        !queue.pending.is_empty()
    }

    fn runner_failed(queue: &mut PrepareQueue, rows: &mut Rows) {
        queue.pending.clear();
        queue.running = None;
        rows.rows.clear();
    }
}

/// What ends a job's work: its Stop, a newer request, or the server
/// stopping.
#[derive(Clone)]
pub(super) struct Halt {
    pub stop: Stop,
    pub superseded: Superseded,
    pub state: Arc<AppState>,
}

impl Halt {
    pub(super) fn requested(&self) -> bool {
        self.stop.requested() || self.superseded.requested() || self.state.shutdown.is_stopping()
    }

    /// The signal Seiza and the tools look at.
    pub(super) fn signal(&self) -> CancelSignal {
        let halt = self.clone();
        CancelSignal::new(move || halt.requested())
    }

    /// Why the work ended, when it was halted.
    pub(super) fn reason(&self) -> &'static str {
        if self.superseded.requested() && !self.stop.requested() {
            REPLACED
        } else {
            STOPPED
        }
    }
}

/// Puts a request in the line of pictures to prepare, and sees that the
/// database's runner prepares it. A request for the document of a
/// preparation that waits or runs joins it. An older request for the same
/// picture, output and place leaves the line; a running preparation left
/// with no request ends, unless it is writing the store the new request
/// needs.
pub(super) fn request(line: &StudioRenderLine, state: &Arc<AppState>, ask: Ask) {
    let database_id = ask.ctx.id.clone();
    let job_id = picture::job_id(
        "prepare",
        &database_id,
        &format!("{}\0{}", ask.document_id, ask.source.key()),
    );
    let store = ask.store.clone();
    let job = line.prepares.job(&database_id);
    let mut replaced = Vec::new();
    line.prepares.request(state, &database_id, |queue| {
        let mut gone = Vec::new();
        let mut leaves = |asks: &mut Vec<Ask>| {
            asks.retain(|old| {
                let replaces = old.slot == ask.slot && old.key != ask.key;
                if replaces {
                    replaced.push(old.key.clone());
                }
                !replaces
            });
        };
        for preparation in &mut queue.pending {
            leaves(&mut preparation.asks);
            if preparation.asks.is_empty() && preparation.job_id != job_id {
                gone.push(preparation.job_id.clone());
            }
        }
        queue
            .pending
            .retain(|preparation| !gone.contains(&preparation.job_id));
        if let Some(running) = &mut queue.running {
            leaves(&mut running.preparation.asks);
            let unwanted =
                running.preparation.asks.is_empty() && running.preparation.job_id != job_id;
            // The store it writes is the one the new request reads: it
            // finishes the store and ends there.
            let same_store = running.storing && running.preparation.store == store;
            if unwanted && !same_store {
                running.superseded.request();
            }
        }
        let joined = match &mut queue.running {
            Some(running) if running.preparation.job_id == job_id => Some(&mut running.preparation),
            _ => queue
                .pending
                .iter_mut()
                .find(|preparation| preparation.job_id == job_id),
        };
        let row = match joined {
            Some(preparation) => {
                preparation.join(ask.clone());
                preparation.row()
            }
            None => {
                let preparation = Preparation {
                    job_id: job_id.clone(),
                    ctx: Arc::clone(&ask.ctx),
                    document_id: ask.document_id.clone(),
                    name: ask.name.clone(),
                    project_id: ask.project_id,
                    target_id: ask.target_id,
                    source: ask.source.clone(),
                    store: store.clone(),
                    asks: vec![ask.clone()],
                };
                let row = preparation.row();
                queue.pending.push(preparation);
                row
            }
        };
        job.update(|rows| {
            for job_id in &gone {
                rows.remove(job_id);
            }
            match rows.of(&row.job_id) {
                Some(known) => known.priority = row.priority,
                None => rows.add(row),
            }
        });
    });
    for key in replaced {
        line.end(&key, REPLACED);
    }
}

/// Stop the preparation `job_id`. See [`StudioRenderLine::stop`].
pub(super) fn stop(line: &StudioRenderLine, job_id: &str) -> bool {
    for catalog in line.prepares.catalogs() {
        let Some(job) = line.prepares.existing(&catalog) else {
            continue;
        };
        let mut found = false;
        let mut ended = Vec::new();
        job.stop_if(|queue| {
            let waiting = queue.pending.len();
            queue.pending.retain(|preparation| {
                if preparation.job_id == job_id {
                    ended.extend(preparation.asks.iter().map(|ask| ask.key.clone()));
                    false
                } else {
                    true
                }
            });
            let waited = queue.pending.len() != waiting;
            let running = queue
                .running
                .as_ref()
                .is_some_and(|running| running.preparation.job_id == job_id);
            found = waited || running;
            if waited {
                job.update(|rows| rows.remove(job_id));
            }
            running
        });
        for key in ended {
            line.end(&key, STOPPED);
        }
        if found {
            return true;
        }
    }
    false
}

/// The preparation that holds the request `key`, by its job id.
pub(super) fn job_of_ask(line: &StudioRenderLine, database_id: &str, key: &str) -> Option<String> {
    let job = line.prepares.existing(database_id)?;
    let queue = job.queue();
    queue
        .running
        .iter()
        .map(|running| &running.preparation)
        .chain(&queue.pending)
        .find(|preparation| preparation.asks.iter().any(|ask| ask.key == key))
        .map(|preparation| preparation.job_id.clone())
}

#[cfg(test)]
pub(super) fn is_idle(line: &StudioRenderLine, database_id: &str) -> bool {
    line.prepares.existing(database_id).is_none_or(|job| {
        let queue = job.queue();
        !queue.has_runner() && queue.pending.is_empty() && queue.running.is_none()
    })
}

/// What the running preparation is for, read from the queue: requests join
/// and leave it while it runs.
struct Now {
    ctx: Arc<DatabaseContext>,
    document_id: String,
    wanted: picture::Wanted,
    priority: Priority,
    wanted_by_anyone: bool,
}

fn now(job: &CatalogJob<StudioPrepares>) -> Option<Now> {
    let queue = job.queue();
    let running = queue.running.as_ref()?;
    let preparation = &running.preparation;
    Some(Now {
        ctx: Arc::clone(&preparation.ctx),
        document_id: preparation.document_id.clone(),
        wanted: match &preparation.source {
            Source::Revision(revision) => picture::Wanted::Revision(*revision),
            Source::Draft(draft) => picture::Wanted::Draft(draft.clone()),
        },
        priority: preparation.priority(),
        wanted_by_anyone: !preparation.asks.is_empty(),
    })
}

/// Changes the row of the job `job_id`.
pub(super) fn show<W>(job: &CatalogJob<W>, job_id: &str, change: impl FnOnce(&mut StudioRow))
where
    W: CatalogWork<Status = Rows>,
{
    job.update(|rows| {
        if let Some(row) = rows.of(job_id) {
            change(row);
        }
    });
}

/// Holds the interactive guard while the work is a person's, and
/// otherwise waits for a person's work before each step.
pub(super) struct Turns<'a> {
    state: &'a AppState,
    person: Option<crate::server::state::InteractiveJobGuard>,
}

impl<'a> Turns<'a> {
    pub(super) fn new(state: &'a AppState) -> Self {
        Self {
            state,
            person: None,
        }
    }

    /// Before a step at `priority`: a person's work takes the guard, and
    /// other work waits for a person's, telling `note` what it waits for.
    /// False when the work was halted meanwhile.
    pub(super) fn step(
        &mut self,
        priority: Priority,
        halt: &Halt,
        note: impl FnMut(Option<&str>),
    ) -> bool {
        if priority == Priority::Interactive {
            if self.person.is_none() {
                self.person = Some(self.state.begin_named_interactive_job(super::WAITED_FOR));
            }
        } else {
            self.person = None;
            self.state
                .wait_for_interactive_work_unless(LOOK_EVERY, || halt.requested(), note);
        }
        !halt.requested()
    }
}

/// Prepares the picture of the running preparation: the store when the
/// cache has none, then each late tool that has no result and that the
/// server can run.
fn prepare(
    state: &Arc<AppState>,
    job: &CatalogJob<StudioPrepares>,
    turn: &Turn,
    halt: &Halt,
) -> Result<(), String> {
    let Some(first) = now(job) else {
        return Ok(());
    };
    let mut turns = Turns::new(state);
    let waits = |waiting_for: Option<&str>| {
        show(job, &turn.job_id, |row| {
            row.waiting_for = waiting_for.map(str::to_string)
        })
    };
    let looked = super::look(state, &first.ctx, &first.document_id, &first.wanted)
        .map_err(|error| error.message())?;
    if looked.readiness.store_key.is_none() {
        if !turns.step(first.priority, halt, waits) {
            return Err(halt.reason().to_string());
        }
        show(job, &turn.job_id, |row| {
            row.stage = Stage::Preparing;
            row.detail.clear();
            row.percent = None;
        });
        write_store(
            state,
            &first.ctx,
            &looked,
            first.priority,
            halt,
            &|detail, percent| {
                show(job, &turn.job_id, |row| {
                    row.detail = detail.to_string();
                    row.percent = percent;
                })
            },
        )?;
        // The stores this document no longer uses, and the folders of
        // documents that are gone.
        super::sweep::after_store(state, &first.ctx, &first.document_id, &looked.plan.store);
    }
    if let Some(running) = job.queue().running.as_mut() {
        running.storing = false;
    }
    // Each tool's image is rendered from the results of the tools before
    // it, so they run one at a time, in order.
    let mut tried: Vec<String> = Vec::new();
    loop {
        let Some(current) = now(job) else {
            return Ok(());
        };
        // A newer request took every turn this document had.
        if !current.wanted_by_anyone {
            return Ok(());
        }
        let readiness = picture::readiness(&looked.picture.document, &looked.plan, &state.workers);
        let Some(late) = readiness
            .late
            .into_iter()
            .find(|late| !late.present && late.unavailable.is_none())
        else {
            return Ok(());
        };
        if tried.contains(&late.step.identity) {
            return Err(format!("{} ran but left no result", late.step.words));
        }
        tried.push(late.step.identity.clone());
        let waits = |waiting_for: Option<&str>| {
            show(job, &turn.job_id, |row| {
                row.waiting_for = waiting_for.map(str::to_string)
            })
        };
        if !turns.step(current.priority, halt, waits) {
            return Err(halt.reason().to_string());
        }
        show(job, &turn.job_id, |row| {
            row.stage = Stage::Tool(late.step.words.clone());
            row.detail.clear();
            row.percent = None;
        });
        run_tool(
            state,
            &first.ctx,
            &looked,
            &late.step,
            current.priority,
            halt,
            &|detail, percent| {
                show(job, &turn.job_id, |row| {
                    row.detail = detail.to_string();
                    row.percent = percent;
                })
            },
        )
        .map_err(|error| {
            if halt.requested() {
                halt.reason().to_string()
            } else {
                format!("{}: {error}", late.step.words)
            }
        })?;
    }
}

/// A share from 0 to 1 as a whole percent.
pub(super) fn percent_of(share: f32) -> u32 {
    (share.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// Leases workers at `priority` for a picture whose first stack is at
/// `stack`, and gives the pool Seiza runs in.
pub(super) fn leased_pool(
    state: &AppState,
    priority: Priority,
    stack: &Path,
    name: &'static str,
) -> Result<(crate::concurrency::WorkerLease, ComputePool), String> {
    let budget = crate::concurrency::plan_workers(
        None,
        &state.worker_policy(),
        priority,
        crate::concurrency::probe_frame_pixels(stack),
    );
    let lease = state.lease_workers(priority, budget.workers);
    let pool = ComputePool::take(name, lease.workers).map_err(|error| error.to_string())?;
    Ok((lease, pool))
}

/// Writes the picture's store with `psf_studio_core::prepare::prepare_store`,
/// as `psf-guard studio-sources` does: the stacks read in place, the
/// Linear tools run on the server's workers, and red, green and blue
/// calibrated against Gaia from the reference frame's plate solve. A
/// halted run writes no store.
fn write_store(
    state: &Arc<AppState>,
    ctx: &Arc<DatabaseContext>,
    looked: &Looked,
    priority: Priority,
    halt: &Halt,
    tell: &(dyn Fn(&str, Option<u32>) + Sync),
) -> Result<(), String> {
    use psf_studio_core::calibration::{FirstStack, SkyLayout};
    use psf_studio_core::color::StackColorRole;
    use psf_studio_core::prepare::{prepare_store, Prepare};
    let plan = &looked.plan;
    let folder = plan.store.with_extension("sources");
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let first_source = &plan.stacks.sources[0];
    let first = FirstStack {
        identity: psf_studio_core::calibration::stack_identity(
            &first_source.job_id,
            first_source.group_index as u64,
            &first_source.artifact_revision,
        ),
        layout: first_source
            .sky_orientation
            .as_ref()
            .map(|orientation| SkyLayout {
                source: orientation.source.clone(),
                output_width: orientation.output_width,
                output_height: orientation.output_height,
                source_to_output: orientation.source_to_output,
            }),
    };
    let has = |role: StackColorRole| plan.stacks.prepare.iter().any(|stack| stack.role == role);
    let colors =
        has(StackColorRole::Red) && has(StackColorRole::Green) && has(StackColorRole::Blue);
    let gaia = crate::server::catalog_files::catalog_source(state);
    let cancel = halt.signal();
    let (_lease, pool) = leased_pool(
        state,
        priority,
        &plan.stacks.prepare[0].path,
        "studio-prepare",
    )?;
    pool.install(|| {
        if colors {
            tell("Finding the reference frame's plate solve", None);
            keep_solve(
                state,
                ctx,
                first_source.reference_image_id,
                &first.identity,
                &folder,
            );
        }
        if halt.requested() {
            return Err(halt.reason().to_string());
        }
        let tools = crate::studio_sources::WorkerTools {
            host: &state.workers,
            cache: &folder,
            cancel: Some(&cancel),
        };
        prepare_store(Prepare {
            stacks: &plan.stacks.prepare,
            document: &plan.runs,
            tools: Some(&tools),
            folder: &folder,
            output: &plan.store,
            calibrate: &|prepared| {
                psf_studio_core::calibration::calibrate_colors(
                    prepared, &first, &folder, &plan.runs, &gaia,
                )
            },
            report: &|line| tell(line.trim(), None),
            progress: &|channel, tool, share| {
                tell(&format!("{channel}: {tool}"), Some(percent_of(share)))
            },
            stopped: &|| halt.requested(),
        })
        .map(|_| ())
        .map_err(|error| {
            if halt.requested() {
                halt.reason().to_string()
            } else {
                format!("{error:#}")
            }
        })
    })
}

/// Keeps the plate solve of the reference frame `image_id` in the sources
/// folder, for color calibration: the pixel solve the server has, or a new
/// one. Nothing is kept when the frame cannot be solved; colors then stay
/// uncalibrated, and the store's record says why.
fn keep_solve(
    state: &Arc<AppState>,
    ctx: &Arc<DatabaseContext>,
    image_id: Option<i32>,
    identity: &str,
    folder: &Path,
) {
    use psf_studio_core::calibration::{read_solve, write_solve, KeptSolve};
    if read_solve::<KeptSolve>(folder, identity).is_some() {
        return;
    }
    let (Some(image_id), Some(runtime)) = (image_id, state.runtime()) else {
        return;
    };
    let solved = (|| -> Result<Option<crate::astrometry::AstrometrySolutionResponse>, String> {
        // One solve of a frame at a time, as the frame's own route does.
        let _one_solve = runtime.block_on(ctx.astrometry_solve_mutex.lock());
        let (path, expected) = runtime
            .block_on(crate::server::handlers::resolve_astrometry_input(
                ctx, image_id,
            ))
            .map_err(|error| error.message())?;
        let astrometry = &state.astrometry;
        let fresh = astrometry.analyze_image(image_id, &path, expected)?;
        let known = astrometry.with_cached_solution(&ctx.cache_dir_path, fresh);
        // Only a solve of the pixels shows where the stars are; a WCS
        // from the file's header may describe other pixels.
        let pixel_solve = known.solution.is_some()
            && known.mode != Some(crate::astrometry::AstrometrySolveMode::EmbeddedWcs);
        if pixel_solve {
            return Ok(known.solution);
        }
        let analysis = astrometry.solve_image(image_id, &path, expected)?;
        if analysis
            .solve_attempt
            .as_ref()
            .is_some_and(|attempt| attempt.cacheable)
        {
            crate::astrometry::persist_pixel_analysis(&ctx.cache_dir_path, &analysis)?;
        }
        Ok(analysis.solution)
    })();
    match solved {
        Ok(Some(solution)) => {
            if let Err(error) = write_solve(folder, identity, &solution) {
                tracing::warn!("The plate solve of frame {image_id} was not kept: {error:#}");
            }
        }
        Ok(None) => {}
        Err(error) => tracing::info!("No plate solve of frame {image_id}: {error}"),
    }
}

/// Runs one late tool with `psf_studio_scene::late_tools::run_step` on
/// the server's workers, and keeps its result beside the store.
fn run_tool(
    state: &Arc<AppState>,
    ctx: &Arc<DatabaseContext>,
    looked: &Looked,
    step: &psf_studio_scene::late_tools::LateStep,
    priority: Priority,
    halt: &Halt,
    tell: &(dyn Fn(&str, Option<u32>) + Sync),
) -> Result<(), String> {
    use psf_studio_scene::late_tools::Running;
    let files = picture::StoredFiles {
        store: picture::documents(state, ctx).map_err(|error| error.message())?,
        cache: picture::document_cache(&ctx.cache_dir_path, &looked.picture.id),
    };
    let cancel = halt.signal();
    let (_lease, pool) = leased_pool(
        state,
        priority,
        &looked.plan.stacks.prepare[0].path,
        "studio-prepare",
    )?;
    pool.install(|| {
        psf_studio_scene::late_tools::run_step(
            &state.workers,
            &looked.picture.document,
            &looked.plan.store,
            &files,
            step,
            Some(&cancel),
            &|running| match running {
                Running::Rendering => tell("Rendering the image the tool takes", None),
                Running::Without(_) => {}
                Running::Tool(tool, share) => tell(tool, Some(percent_of(share))),
            },
        )
    })
}
