//! Preparing a picture on the server: its tile store, then the processing
//! tools after the Linear stage. One picture at a time per database.

use crate::catalog::StackCatalog;
use crate::host::StackHost;
use psf_stacking::ids::{ImageId, ProjectId, StackTarget, TargetId};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use psf_studio_core::tools::host::CancelSignal;

use super::picture::{self, Source};
use super::{
    rank, sooner, Ask, Ended, Looked, Rows, Stage, StudioRenderLine, StudioRow, Superseded,
};
use psf_guard_core::job_line::catalog::{CatalogJob, CatalogWork, Step};
use psf_stacking::concurrency::{ComputePool, Priority, Stop};
use psf_stacking::ids::DatabaseId;

/// How often a job that waits for a person's work, or for channel builds,
/// looks again.
pub(super) const LOOK_EVERY: Duration = Duration::from_millis(200);
const CHANNELS_LOOK_EVERY: Duration = Duration::from_secs(1);

/// Why a request ended when a newer one took its turn.
pub(super) const REPLACED: &str = "A newer request for this picture replaced this one.";
/// Why a request ended when a person stopped its job.
pub(super) const STOPPED: &str = "Stopped before the picture was rendered.";
/// Why a picture was not prepared, as an account that does not manage the
/// server reads it.
const NOT_PREPARED: &str =
    "The server could not prepare this picture. The server's log has the reason.";

/// One document of a picture to prepare, with the requests that wait for
/// it. Its requests name the same document, so they need the same store
/// and the same tool results.
pub(super) struct Preparation {
    job_id: String,
    ctx: Arc<dyn StackCatalog>,
    document_id: String,
    name: String,
    project_id: ProjectId,
    target_id: Option<TargetId>,
    source: Source,
    /// The store the document is prepared into.
    store: PathBuf,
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
            database_id: self.ctx.catalog().id.clone(),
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
            Some(known) => known.join(&ask),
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
    /// Whether a person stopped it.
    stopped: bool,
}

impl RunningPreparation {
    /// Whether the preparation is ending with its picture not prepared: a
    /// request for its document waits for a new turn.
    fn ending(&self) -> bool {
        self.stopped || self.superseded.requested()
    }
}

/// What becomes of a preparation's requests once its work returns.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Next {
    /// The picture is prepared: its requests go on to be rendered.
    Render,
    /// The requests end, with the reason.
    End(Ended),
}

/// What becomes of a preparation's requests. `outcome` is what the work
/// returned, and `stopped` whether its Stop was asked for: a Stop that
/// arrives after the last tool returned still ends the requests.
pub(super) fn next_of(outcome: Result<(), String>, stopped: bool) -> Next {
    match outcome {
        Ok(()) if stopped => Next::End(Ended::said(STOPPED)),
        Ok(()) => Next::Render,
        // The server's own words for a halt quote no path.
        Err(reason) if reason == REPLACED || reason == STOPPED => Next::End(Ended::said(reason)),
        Err(reason) => Next::End(Ended::failed(reason, NOT_PREPARED)),
    }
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

pub(super) struct StudioPrepares<S>(std::marker::PhantomData<fn() -> S>);

/// Whether builds of the picture's channels are queued, running or being
/// prepared, so the picture waits for their stacks.
fn waits_for_channels<S: StackHost>(state: &S, preparation: &Preparation) -> bool {
    let database_id = &preparation.ctx.catalog().id;
    let mut keys = vec![super::super::project_channels_key(
        database_id,
        preparation.project_id,
    )];
    if let Some(target_id) = preparation.target_id {
        keys.push(super::super::channel_key(
            database_id,
            preparation.project_id,
            StackTarget::from(target_id),
        ));
    }
    state.stack_previews().line.holds_any(&keys)
}

impl<S: StackHost> CatalogWork for StudioPrepares<S> {
    type Host = S;
    type Key = DatabaseId;
    type Queue = PrepareQueue;
    type Status = Rows;
    type Item = Turn;
    const RUNNER: &'static str = "studio-prepare";
    /// A stop ends the preparation before its store is written, or ends
    /// the tool in hand.
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = Some("a PSF Studio picture being prepared");

    fn next(state: &S, catalog: &DatabaseId, queue: &mut PrepareQueue, _: Instant) -> Step<Turn> {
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
            .stack_previews()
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
                stopped: false,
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

    fn run(state: &Arc<S>, _: &DatabaseId, job: &CatalogJob<Self>, turn: Turn, stop: &Stop) {
        let line = &state.stack_previews().studio_renders;
        let halt = Halt {
            stop: stop.clone(),
            superseded: turn.superseded.clone(),
            state: Arc::clone(state),
        };
        let outcome = prepare(state, job, &turn, &halt);
        // Under the queue's lock, so a request for the same document
        // either joins this preparation or finds the row as this leaves it.
        let (finished, asked_again, _in_use) = {
            let mut queue = job.queue();
            let finished = queue.running.take();
            // The same document waits again: it was asked for while this
            // preparation was ending.
            let again = queue
                .pending
                .iter()
                .find(|pending| pending.job_id == turn.job_id);
            let asked_again: Option<Vec<String>> =
                again.map(|again| again.asks.iter().map(|ask| ask.key.clone()).collect());
            job.update(|rows| {
                if asked_again.is_some() {
                    if let Some(row) = rows.of(&turn.job_id) {
                        row.stage = Stage::Queued;
                        row.detail.clear();
                        row.percent = None;
                        row.waiting_for = None;
                    }
                } else {
                    rows.remove(&turn.job_id);
                }
            });
            // The store stays in use while its requests go to the render
            // job.
            let in_use = finished
                .as_ref()
                .map(|finished| line.hold_store(&finished.preparation.store));
            (finished, asked_again.unwrap_or_default(), in_use)
        };
        let Some(finished) = finished else {
            return;
        };
        match next_of(outcome, finished.stopped || stop.requested()) {
            Next::Render => {
                for ask in finished.preparation.asks {
                    super::render::request(line, state, ask);
                }
            }
            Next::End(why) => {
                if why.without_paths.is_some() {
                    tracing::warn!(
                        "Could not prepare the Studio picture {}: {}",
                        finished.preparation.document_id,
                        why.reason
                    );
                }
                for ask in finished.preparation.asks {
                    // A request that waits again is answered by its own
                    // turn.
                    if !asked_again.contains(&ask.key) {
                        line.end(&ask.key, why.clone());
                    }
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
pub(super) struct Halt<S: StackHost> {
    pub stop: Stop,
    pub superseded: Superseded,
    pub state: Arc<S>,
}

impl<S: StackHost> Clone for Halt<S> {
    fn clone(&self) -> Self {
        Self {
            stop: self.stop.clone(),
            superseded: self.superseded.clone(),
            state: self.state.clone(),
        }
    }
}

impl<S: StackHost> Halt<S> {
    pub(super) fn requested(&self) -> bool {
        self.stop.requested() || self.superseded.requested() || self.state.shutdown().is_stopping()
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

/// The id of the job that prepares the document `ask` names.
fn job_id_of(ask: &Ask) -> String {
    picture::job_id(
        "prepare",
        &ask.ctx.catalog().id,
        &format!("{}\0{}", ask.document_id, ask.source.key()),
    )
}

/// Takes out of the line the requests `ask` replaces, and gives their keys
/// to `replaced` ([`Ask::replaces`]). A preparation that waits with no
/// request left leaves the line. The running preparation left with no
/// request ends, unless it is writing the store `ask` needs: it finishes
/// the store and ends there.
fn take_turns<S: StackHost>(
    job: &CatalogJob<StudioPrepares<S>>,
    queue: &mut PrepareQueue,
    ask: &Ask,
    replaced: &mut Vec<String>,
) {
    let job_id = job_id_of(ask);
    let mut leaves = |asks: &mut Vec<Ask>| {
        asks.retain(|old| {
            let replaces = ask.replaces(old);
            if replaces {
                replaced.push(old.key.clone());
            }
            !replaces
        });
    };
    let mut gone = Vec::new();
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
        let unwanted = running.preparation.asks.is_empty() && running.preparation.job_id != job_id;
        let same_store = running.storing && running.preparation.store == ask.store;
        if unwanted && !same_store {
            running.superseded.request();
        }
    }
    // A preparation that is ending keeps the row it shares with a request
    // for the same document.
    let running = queue
        .running
        .as_ref()
        .map(|running| running.preparation.job_id.clone());
    job.update(|rows| {
        for job_id in gone
            .iter()
            .filter(|job_id| running.as_ref() != Some(job_id))
        {
            rows.remove(job_id);
        }
    });
}

/// Puts a request in the line of pictures to prepare, and sees that the
/// database's runner prepares it. A request for the document of a
/// preparation that waits or runs joins it, unless that preparation is
/// ending: then the document waits for a new turn. The requests it
/// replaces leave ([`take_turns`]). A request that a newer one in the line
/// replaces ends as replaced.
pub(super) fn request<S: StackHost>(line: &StudioRenderLine<S>, state: &Arc<S>, ask: Ask) {
    let database_id = ask.ctx.catalog().id.clone();
    let job_id = job_id_of(&ask);
    let job = line.prepares.job(&database_id);
    let mut replaced = Vec::new();
    line.prepares.request(state, &database_id, |queue| {
        // The preparations a request may join: one that is ending takes
        // no request.
        fn open(queue: &mut PrepareQueue) -> impl Iterator<Item = &mut Preparation> {
            queue
                .running
                .iter_mut()
                .filter(|running| !running.ending())
                .map(|running| &mut running.preparation)
                .chain(&mut queue.pending)
        }
        // The request as it stands once it has joined the one it repeats.
        let mut ask = ask;
        let known = open(queue)
            .flat_map(|preparation| &preparation.asks)
            .find(|known| known.key == ask.key)
            .cloned();
        match known {
            Some(mut known) => {
                known.join(&ask);
                ask = known;
            }
            None => {
                let newer_has_the_turn = open(queue)
                    .flat_map(|preparation| &preparation.asks)
                    .any(|newer| newer.replaces(&ask));
                if newer_has_the_turn {
                    replaced.push(ask.key.clone());
                    return;
                }
            }
        }
        take_turns(&job, queue, &ask, &mut replaced);
        let joined = open(queue)
            .find(|preparation| preparation.job_id == job_id)
            .map(|preparation| {
                preparation.join(ask.clone());
                preparation.row()
            });
        let row = match joined {
            Some(row) => row,
            None => {
                let preparation = Preparation {
                    job_id: job_id.clone(),
                    ctx: Arc::clone(&ask.ctx),
                    document_id: ask.document_id.clone(),
                    name: ask.name.clone(),
                    project_id: ask.project_id,
                    target_id: ask.target_id,
                    source: ask.source.clone(),
                    store: ask.store.clone(),
                    asks: vec![ask.clone()],
                };
                let row = preparation.row();
                queue.pending.push(preparation);
                row
            }
        };
        job.update(|rows| match rows.of(&row.job_id) {
            Some(known) => known.priority = sooner(known.priority, row.priority),
            None => rows.add(row),
        });
    });
    for key in replaced {
        line.end(&key, Ended::said(REPLACED));
    }
}

/// Takes out of the line of pictures to prepare the requests `ask`
/// replaces, when `ask` itself joins the render job.
pub(super) fn give_way<S: StackHost>(line: &StudioRenderLine<S>, ask: &Ask) {
    let Some(job) = line.prepares.existing(&ask.ctx.catalog().id) else {
        return;
    };
    let mut replaced = Vec::new();
    take_turns(&job, &mut job.queue(), ask, &mut replaced);
    for key in replaced {
        line.end(&key, Ended::said(REPLACED));
    }
}

/// Stop the preparation `job_id`. See [`StudioRenderLine::stop`].
pub(super) fn stop<S: StackHost>(line: &StudioRenderLine<S>, job_id: &str) -> bool {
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
            let running = match &mut queue.running {
                Some(running) if running.preparation.job_id == job_id => {
                    running.stopped = true;
                    true
                }
                _ => false,
            };
            found = waited || running;
            if waited && !running {
                job.update(|rows| rows.remove(job_id));
            }
            running
        });
        for key in ended {
            line.end(&key, Ended::said(STOPPED));
        }
        if found {
            return true;
        }
    }
    false
}

/// Adds the stores the line's pictures are prepared into.
pub(super) fn stores(queue: &PrepareQueue, stores: &mut HashSet<PathBuf>) {
    for preparation in queue
        .running
        .iter()
        .map(|running| &running.preparation)
        .chain(&queue.pending)
    {
        stores.insert(preparation.store.clone());
        stores.extend(preparation.asks.iter().map(|ask| ask.store.clone()));
    }
}

/// The preparation that holds the request `key`, by its job id.
pub(super) fn job_of_ask<S: StackHost>(
    line: &StudioRenderLine<S>,
    database_id: &DatabaseId,
    key: &str,
) -> Option<String> {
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
pub(super) fn is_idle<S: StackHost>(line: &StudioRenderLine<S>, database_id: &DatabaseId) -> bool {
    line.prepares.existing(database_id).is_none_or(|job| {
        let queue = job.queue();
        !queue.has_runner() && queue.pending.is_empty() && queue.running.is_none()
    })
}

/// What the running preparation is for, read from the queue: requests join
/// and leave it while it runs.
struct Now {
    ctx: Arc<dyn StackCatalog>,
    document_id: String,
    wanted: picture::Wanted,
    priority: Priority,
    wanted_by_anyone: bool,
}

fn now<S: StackHost>(job: &CatalogJob<StudioPrepares<S>>) -> Option<Now> {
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
pub(super) struct Turns<'a, S: StackHost> {
    state: &'a S,
    person: Option<S::Guard>,
}

impl<'a, S: StackHost> Turns<'a, S> {
    pub(super) fn new(state: &'a S) -> Self {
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
        halt: &Halt<S>,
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
fn prepare<S: StackHost>(
    state: &Arc<S>,
    job: &CatalogJob<StudioPrepares<S>>,
    turn: &Turn,
    halt: &Halt<S>,
) -> Result<(), String> {
    let Some(first) = now(job) else {
        return Ok(());
    };
    let mut turns = Turns::new(state.as_ref());
    let waits = |waiting_for: Option<&str>| {
        show(job, &turn.job_id, |row| {
            row.waiting_for = waiting_for.map(str::to_string)
        })
    };
    let looked = super::look(
        state.as_ref(),
        &first.ctx,
        &first.document_id,
        &first.wanted,
    )
    .map_err(|error| error.message())?;
    // The store as planned now, which the stacks may have changed since
    // the request: the sweep and the storage budget leave it while this
    // works on it.
    let _in_use = state
        .stack_previews()
        .studio_renders
        .hold_store(&looked.plan.store);
    if let Some(running) = job.queue().running.as_mut() {
        running.preparation.store = looked.plan.store.clone();
    }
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
        let readiness = picture::readiness(&looked.picture.document, &looked.plan, state.workers());
        let Some(late) = readiness.late.into_iter().find(|late| !late.present) else {
            return Ok(());
        };
        // The first tool without a result cannot run here: no tool after
        // it runs either. A later tool's image would be without this
        // one's result, and `run_step` keeps no result of such an image.
        // The picture is rendered without them, and the readiness lists
        // each with the reason.
        if late.unavailable.is_some() {
            return Ok(());
        }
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
pub(super) fn leased_pool<S: StackHost>(
    state: &S,
    priority: Priority,
    stack: &Path,
    name: &'static str,
) -> Result<(psf_stacking::concurrency::WorkerLease, ComputePool), String> {
    let budget = psf_stacking::concurrency::plan_workers(
        None,
        &state.worker_policy(),
        priority,
        psf_stacking::concurrency::probe_frame_pixels(stack),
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
fn write_store<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    looked: &Looked,
    priority: Priority,
    halt: &Halt<S>,
    tell: &(dyn Fn(&str, Option<u32>) + Sync),
) -> Result<(), String> {
    use psf_studio_core::calibration::{FirstStack, SkyLayout};
    use psf_studio_core::color::StackColorRole;
    use psf_studio_core::prepare::{prepare_store, Prepare};
    let plan = &looked.plan;
    let folder = plan.sources();
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let first_source = &plan.stacks.sources[0];
    let first = FirstStack {
        identity: plan.first_identity(),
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
    // Red, green and blue may be calibrated, or lines through narrowband
    // filters: either rests on the first stack's plate solve.
    let solves =
        has(StackColorRole::Red) && has(StackColorRole::Green) && has(StackColorRole::Blue)
            || psf_studio_core::calibration::wants_calibration(&plan.runs);
    let gaia = state.astrometry().catalog_source();
    let cancel = halt.signal();
    let (_lease, pool) = leased_pool(
        state.as_ref(),
        priority,
        &plan.stacks.prepare[0].path,
        "studio-prepare",
    )?;
    pool.install(|| {
        if solves {
            if first_source.reference_image_id.is_some() {
                tell("Finding the reference frame's plate solve", None);
                keep_solve(
                    state,
                    ctx,
                    first_source.reference_image_id,
                    &first.identity,
                    &folder,
                );
            } else {
                // A mosaic's stack has no reference frame: it is its own
                // canvas, solved from its own pixels.
                keep_stack_solve(
                    state,
                    &plan.stacks.prepare[0].path,
                    &first.identity,
                    &folder,
                    &|| tell("Plate solving the first stack", None),
                );
            }
        }
        if halt.requested() {
            return Err(halt.reason().to_string());
        }
        let tools = crate::studio_sources::WorkerTools {
            host: state.workers(),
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
                    prepared,
                    &first,
                    &folder,
                    &plan.runs,
                    &gaia,
                    &gaia,
                    psf_studio_scene::canvas::DOCUMENT_COLORS,
                )
            },
            // None of the tools the server and its workers run reads the
            // sky.
            sky: None,
            report: &|line| tell(line.trim(), None),
            progress: &|channel, tool, share| {
                tell(&format!("{channel}: {tool}"), Some(percent_of(share)))
            },
            stopped: &|| halt.requested(),
        })
        .map(|_| picture::share_late_results(&plan.store))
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
fn keep_solve<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    image_id: Option<ImageId>,
    identity: &str,
    folder: &Path,
) {
    use psf_studio_core::calibration::{read_solve, write_solve, KeptSolve};
    // A solve kept before PSF Guard kept the camera is kept again with it.
    if read_solve::<KeptSolve>(folder, identity).is_some_and(|kept| kept.camera.is_some()) {
        return;
    }
    let (Some(image_id), Some(runtime)) = (image_id, state.runtime()) else {
        return;
    };
    let mut camera = None;
    let solved = (|| -> Result<Option<psf_guard_quality::astrometry::AstrometrySolutionResponse>, String> {
        // One solve of a frame at a time, as the frame's own route does.
        let _one_solve = runtime.block_on(ctx.astrometry_solve_mutex().lock());
        let (path, expected) = runtime
            .block_on(
                crate::catalog::resolve_astrometry_input(ctx, image_id),
            )
            .map_err(|error| error.message())?;
        camera = psf_guard_quality::image_analysis::FitsImage::extract_camera_model(&path);
        let astrometry = state.astrometry();
        let fresh = astrometry.analyze_image(image_id, &path, expected)?;
        let known = astrometry.with_cached_solution(ctx.catalog().cache_dir_path.as_path(), fresh);
        // Only a solve of the pixels shows where the stars are; a WCS
        // from the file's header may describe other pixels.
        let pixel_solve = known.solution.is_some()
            && known.mode != Some(psf_guard_quality::astrometry::AstrometrySolveMode::EmbeddedWcs);
        if pixel_solve {
            return Ok(known.solution);
        }
        let analysis = astrometry.solve_image(image_id, &path, expected)?;
        if analysis
            .solve_attempt
            .as_ref()
            .is_some_and(|attempt| attempt.cacheable)
        {
            psf_guard_quality::astrometry::persist_pixel_analysis(
                ctx.catalog().cache_dir_path.as_path(),
                &analysis,
            )?;
        }
        Ok(analysis.solution)
    })();
    match solved {
        Ok(Some(solution)) => {
            // Empty when the frame names no camera, so it is not asked
            // for again.
            let kept = serde_json::to_value(&solution).map(|mut kept| {
                kept["camera"] = camera.unwrap_or_default().into();
                kept
            });
            let written = kept
                .map_err(anyhow::Error::from)
                .and_then(|kept| write_solve(folder, identity, &kept));
            if let Err(error) = written {
                tracing::warn!("The plate solve of frame {image_id} was not kept: {error:#}");
            }
        }
        Ok(None) => {}
        Err(error) => tracing::info!("No plate solve of frame {image_id}: {error}"),
    }
}

/// Keeps a plate solve of the stack file `path` itself in the sources
/// folder, marked as a solve of the stack: what calibrates a mosaic,
/// whose stack is its canvas and has no reference frame. The solve is the
/// one PSF Guard keeps beside the stack for its color previews, made now
/// when there is none. Nothing is kept when the stack cannot be solved.
/// `solving` is called before a solve is made, not when one is kept.
fn keep_stack_solve<S: StackHost>(
    state: &Arc<S>,
    path: &Path,
    identity: &str,
    folder: &Path,
    solving: &dyn Fn(),
) {
    use super::super::canvas_astrometry;
    use psf_studio_core::calibration::{keep_stack_camera, read_solve, write_solve, KeptSolve};
    // An automatic sensor is found from the camera the stack's header names.
    let keep_camera = || {
        if let Err(error) = keep_stack_camera(folder, identity, path) {
            tracing::warn!(
                "The camera of the stack {} was not kept: {error:#}",
                path.display()
            );
        }
    };
    if read_solve::<KeptSolve>(folder, identity).is_some_and(|kept| kept.of_stack) {
        keep_camera();
        return;
    }
    solving();
    if let Err(error) = canvas_astrometry::ensure(state.astrometry(), path) {
        tracing::info!("No plate solve of the stack {}: {error}", path.display());
        return;
    }
    let Some(solution) = canvas_astrometry::solution(path) else {
        return;
    };
    let kept = serde_json::to_value(&solution).map(|mut kept| {
        kept["of_stack"] = true.into();
        kept
    });
    match kept {
        Ok(kept) => {
            if let Err(error) = write_solve(folder, identity, &kept) {
                tracing::warn!(
                    "The plate solve of the stack {} was not kept: {error:#}",
                    path.display()
                );
            }
            keep_camera();
        }
        Err(error) => tracing::warn!("The plate solve could not be written: {error}"),
    }
}

/// Runs one late tool with `psf_studio_scene::late_tools::run_step` on
/// the server's workers, and keeps its result beside the store.
fn run_tool<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    looked: &Looked,
    step: &psf_studio_scene::late_tools::LateStep,
    priority: Priority,
    halt: &Halt<S>,
    tell: &(dyn Fn(&str, Option<u32>) + Sync),
) -> Result<(), String> {
    use psf_studio_scene::late_tools::Running;
    let files = picture::StoredFiles {
        store: picture::documents(state.as_ref(), ctx).map_err(|error| error.message())?,
        cache: picture::document_cache(ctx.catalog().cache_dir_path.as_path(), &looked.picture.id),
    };
    let cancel = halt.signal();
    // A tool may run longer than the storage budget's few minutes: the
    // store it reads is in use.
    psf_stacking::hosted::note_served(&looked.plan.store);
    let (_lease, pool) = leased_pool(
        state.as_ref(),
        priority,
        &looked.plan.stacks.prepare[0].path,
        "studio-prepare",
    )?;
    pool.install(|| {
        psf_studio_scene::late_tools::run_step(
            state.workers(),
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
        // A tool that did not run says why: what stopped it, or which
        // part of its image is missing.
        .map_err(|not_run| not_run.to_string())
    })
}
