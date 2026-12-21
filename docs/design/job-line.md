# One job line

Status: **Steps 1 to 10 built**: the stack line, the per-catalog jobs, the
WBPP line, the header's jobs route, requests carried in the line, priority
in the line, and the quality scans on `CatalogJobs`. Step 11, remote
workers, is built for RC-Astro steps; see [Remote workers](remote-workers.md).
Last updated: 2026-10-24

This record proposes one shared shape for the server's queued work. It
covers two things that grew separately: the line that runs stack builds,
color compositions and processing runs, and the per-catalog jobs that
[Background jobs](background-jobs.md) describes. It keeps the parts of
that record that work, the tiers, worker leases, the interactive guard and
stop holds, and replaces what each job now writes for itself.

The line must also be able to send work to another machine one day: a
stack, an RC-Astro chain or a composition run on a worker with more cores,
a GPU or a licence this server lacks. Remote work is not built here. The
shape is chosen so that adding it later changes who runs an entry, not what
an entry is. See [Remote work](#remote-work).

## What is built

`crates/guard/core/src/job_line/` holds the job line, its dispatchers and the
per-catalog job runner. Stack builds, preview re-renders, color
compositions and processing runs go through the stack line; WBPP runs go
through a second line; every per-catalog job runs on `CatalogJobs`;
previews run at once as the newest request
([Previews](#previews-the-newest-request-wins)); and timers run on one
schedule type ([Timers](#timers)).

The stack line:

- **The line owns the work.** An entry is its id, its lane, its `Stop`, and
  a `Submission`: the work's spec, serialized to JSON when it joins, with
  what the coordinator does once it has run (`publish`) or was stopped
  before it ran. Running it reads the spec back, as a worker on another
  machine would, so every build exercises that path.
- **One dispatcher per lane.** `JobLine::next` hands a lane's dispatcher the
  first entry that may run, with a `Lease` on the lane, or an entry stopped
  while it waited, to settle without running. The choice and the lease are
  taken under one lock. The dispatcher runs the work on this server's
  worker in a blocking task and does not wait for it, so an entry stopped
  while a long build runs is settled at once.
- **Held places.** A request still being prepared holds a place
  (`hold_place`) that runs nothing and does not block the entries behind
  it. The work it becomes takes the place, or goes just before it.
- **Reserved turns.** `reserve_turn` keeps the next turn on the worker for
  work about to join, such as a person's re-apply after the build it
  follows. The reservation blocks the main lane only for the time it was
  given, counted from when it first blocks anything; the work that fills it
  takes its place.
- **Keys.** Places and entries hold keys, and an entry can be
  `blocked_by` keys. While another place or entry, queued or running, or a
  hold taken from outside the line (`hold_key`), has one of them, the
  blocked entry keeps its place and the entries behind it in its lane run
  first. A color composition waits so in the quick lane for the builds of
  its target's channels, then goes back to preparation, since its spec
  depends on the stacks those builds make.
- **A last step that always runs.** A submission's `finally` runs however
  the entry ends, even when publishing or settling it panicked, and is told
  which (`Ending`). It stops tracking the job and ends the server stop's
  wait, so a panic cannot leave a build in the journal. A composition
  blocked by the build's channel keys runs once the build's entry leaves
  the line, however it ends: the line wakes its dispatchers when an entry
  ends or is settled after a stop.
- **Reservations go first.** Work that takes the worker outside the line,
  which is now only removing calibration masters, is counted while it
  waits, and the dispatcher leaves the lane to it, as the old semaphore's
  first-come order did. An artifact search is a person's entry in the line
  like a build.
- **One dispatcher per lane, for every line.** A line's `DispatchRules`
  implementation names the line, its lanes and how each entry runs (its
  priority, and whether background work pauses for it).
  `JobLine::ensure_dispatching` starts the lanes' dispatchers when work
  first joins. A line, its entries and its tasks take the type of the
  server they run on (`JobLine<H>`, `Task<H>`), so stack previews can run
  on any server that implements their host trait.
- **The line tracks each job.** From its request until it ends, a job has
  a stop flag and, when the journal keeps it, a journal record stored as
  JSON (`track`, `set_journal`, `journals`). A build is tracked while it is
  prepared, before it has an entry, and while its results are published,
  after its entry has left. The manager keeps only its build records.
- **Two lanes per line.** `Main` is the ordered lane a person can reorder:
  the stacking worker for the stack line, PixInsight for the WBPP line.
  `Quick` runs short work beside it in the order it joined.
- **Nothing hands out a bare `Arc`.** Stop flags are `concurrency::Stop`;
  an answer to whoever awaits a piece of work is a `job_line::Reply`, staged
  while the work's last steps run and delivered after them; the line's
  wake-ups stay inside it, and callers say only what changed
  (`JobLine::changed`).

The queue a person sees is unchanged: the same order, positions, **Move to
top**, Stop, quick lane, and the turn kept for a person's re-apply.

The WBPP line (`crates/guard/stack-preview/src/wbpp_queue.rs`) is a second `JobLine`. Its one
lane is PixInsight, which runs one WBPP run at a time across all
databases. A start runs at once when PixInsight is free and no run is
queued, holding the lane's lease until the run ends; otherwise it joins
the line, and the line's dispatcher starts it. A database's queued runs
are blocked by its key while it copies masters, so runs of other databases
go first. PixInsight runs as its own process, so a WBPP run does not pause
background work. Each queued run's details are its tracked journal
record, so the line holds both the order of the queue and what each run
is.

The per-catalog jobs (`job_line::catalog`) are described under
[Per-catalog jobs](#per-catalog-jobs).

## Why

### The stack line

Stack builds, color compositions, processing runs and re-applies share one
worker and one ordered line. That line lives inside `StackPreviewManager`
(`src/server/stack_preview.rs`, about 9,800 lines). The manager has 18
fields that cover four separate concerns:

- **Job records**: mono builds, color compositions and artifact searches, each
  in its own map.
- **The line**: the `waiting` list, the worker permit, the quick-lane
  permit, the turn notifier, and the held turn for a person's re-apply.
- **The journal**: what each queued job was asked for (`origins`) and the
  snapshot a server stop takes.
- **Separate lines for other work**: processing runs, re-applies, and the
  per-catalog preparation line.

The line has no single runner. Each queued build spawns a tokio task that
waits on a semaphore, and `wait_turn` checks the line, takes the permit and
checks the line again. Each new rule since has become a case of its own:

| Rule | Where it lives now |
|---|---|
| A person's re-apply runs right after the build it follows | `turn_held_until`, a timed hold on the next turn (#932) |
| A build being prepared keeps its place but does not block the line | `first_in_line` skips `Preparing` slots; prepared builds take the slot's place (#938) |
| A color composition waits for its target's channels | `waiting_for_channels` on the preparation line, released by every build that ends (#941, open) |
| A short composition runs beside a build | a second permit, the quick lane |
| A build a person asks for interrupts automatic work | `cancel_automatic` and `interrupt_automatic` |

Each of these is a version of the same rule: this entry cannot run until
something else has happened. They do not compose. For example, a re-apply
that waits for a build that is itself waiting for preparation is handled
by a hold timer, a slot, and a release hook working together.

### The per-catalog jobs

[Background jobs](background-jobs.md) defines a job by a template that each
module copies. Six modules define the same `static JOBS:
LazyLock<Mutex<HashMap<String, Arc<Job>>>>`. Six files write their own
`RunnerClaim`, the guard that frees a runner when it panics. Each module
also has its own queue merge, status shape, and Stop and Resume handling. The header's job line has
eleven row builders in `activityItems.ts`, each fed by its own status query.
Stack builds, WBPP runs, preview pre-generation, quality scans and
calibration health predate the template and follow none of it.

## What stays

- The tiers (`concurrency::Priority`), `plan_workers` and `lease_workers`,
  `ComputePool`, `begin_named_interactive_job` and
  `wait_for_interactive_work`, and `shutdown.hold`.
- Every route and what it answers: `202` with a job being prepared,
  `replaced_by`, job IDs a page follows, queue positions, **Move to top**,
  and Stop.
- The journal file (`<registry>.jobs.json`). New entry fields keep serde
  defaults, so an older journal still reads.
- What a job does: preparing frames, stacking, composing, processing. Only
  where it waits and who runs it moves.

## The line

A **line** is an ordered list of entries with one runner per lane. The
stack line is the first; the WBPP line can be the second.

### Entries

Each entry has:

| Field | Meaning |
|---|---|
| `id` | The ID a page follows. It never changes for the life of the entry. |
| `kind` | Stack build, color composition, processing run, re-apply. |
| `tier` | `Interactive` when a person asked for it, otherwise `Viewed` or `Background`. |
| `lane` | `Main` for the shared stacking worker, or `Quick` for a composition that runs beside it. |
| `state` | See [States](#states). |
| holds and blocks | The keys it holds, and the keys that block it. See [Waiting](#waiting). |
| `needs` | What a worker must offer to run it: cores and memory, a GPU, PixInsight or an RC-Astro licence, and read access to its inputs. |
| `assigned_to` | The worker running it and its lease, while it runs. |
| `stop` | Its stop flag. |
| `journal` | What it was asked for, as the journal stores it. |

### States

```text
preparing ──► queued ──► running ──► completed
    │            │          │      ├─► failed
    │            │          │      └─► cancelled
    └─► replaced (by the entries it became)
```

An entry is in its place in the line from the moment it is asked for. While
`preparing`, its catalog's preparation runner reads what it needs. When
preparation finishes, the entry becomes one or more queued entries in its
place, or is queued itself under the same ID. A failed preparation ends the
entry with the reason.

### Kinds

A kind implements `LineWork`:

```rust
trait LineWork {
    /// Everything the work needs, prepared by the coordinator.
    type Spec: Serialize + DeserializeOwned + Send + 'static;
    /// What the work made, for the coordinator to publish.
    type Output: Send + 'static;
    /// The worker it can run on.
    const NEEDS: Needs; // AnyWorker or ThisServer
    /// Run the work from its spec, on the worker, with its lane's lease held.
    fn execute(spec: Self::Spec, worker: &Worker<'_>) -> Self::Output;
}
```

Preparation happens before the work joins the line, as it did: the build
set's preparation runner, a color composition's preparation, or a
processing request's checks. Publishing is the `Submission`'s callback,
run on this server with the lease still held, since publishing can prune
files the next build would read.

| Kind | Spec | Needs | Why it still needs this server |
|---|---|---|---|
| Stack build | `PreparedJob`: frames, groups, method, order | `ThisServer` | It opens the calibration catalog to choose and build masters, reads the WCS and score caches, and records each channel's progress on the build |
| Preview re-render | The build's id and its stale channels | `ThisServer` | It reads the build's FITS from the stack cache and records progress on the build |
| Color composition | `PreparedColorJob`, with its plate solve as plain fields | `ThisServer` | It reads channel stacks from the stack cache, records progress, and writes the color index itself |
| Processing run | The run's identity, config, source and RC-Astro chain | `ThisServer` | It renders through the processing caches and writes the channel's selection |

A build's run now ends with its outputs; publishing the manifest, the
latest index, the re-apply, color after its channels and the cache prune
moved out of the run. The other kinds still write some of their own
results while they run.

### Requests and specs

Two things are serialized, for different reasons:

- **The journal keeps the request**: what was asked for. A restart prepares
  it again from the catalog as it is then, since frames, grades and
  calibration may have changed while the server was down.
- **The line carries the spec**: what to run now. It is a snapshot, right
  for handing to a worker and wrong as the record a restart rebuilds from.

Step 8 changes this: **the line carries the request until its turn**, and
the spec is made only then. A request is previewed when it is asked for
and prepared again at its turn:

- **Preview, on request.** The catalog's preparation runner reads enough
  to list what the request becomes: Build stacks splits into one entry per
  channel, each with its build record, so the page lists the channel builds
  at once as now. Each entry carries its channel's request, not a spec.
- **Prepare, at the turn.** When an entry reaches the front of its lane,
  its task chooses frames, groups and calibration again from the catalog
  as it is then, and runs the build with the lease held. When the prepared
  build's content differs from the preview's, it runs under the new
  content id, and the preview's record points to it (`replaced_by`), as a
  record being prepared does now. A matching completed build is reused, as
  now.
- **A color composition** waits in the quick lane, blocked by its
  target's channel keys, while its channels build. It is then previewed,
  which picks its lane, and prepared again at its turn from the stacks
  its channels made.

A spec is then never older than the turn it runs in. Its cost is a second
read of the catalog, which happens while the lane is held.

### Waiting

Step 4 replaced the rules in the table under [Why](#why) with three
mechanisms of the line, rather than the single `waits_on` field first
proposed:

- **Held places** cover preparation. A request being prepared holds its
  place; the entries behind it may run.
- **Reserved turns** cover a person's re-apply. The re-apply's turn is
  reserved right behind the build it follows, for a limited time, so no
  separate hold timer is needed.
- **Keys** cover a target's channels. A build holds its targets' channel
  keys while it is prepared, queued and run. A color composition joins the
  quick lane blocked by those keys (`blocked_by`), and the dispatcher passes
  over it until no other place or entry holds them. The line wakes its
  dispatchers whenever an entry ends, so nothing needs releasing by hand. A
  queued WBPP run is blocked the same way by its database's key, which the
  masters copy holds from outside the line.

Waiting entries keep their places. The header shows what each entry waits
for, using the same text it showed before.

### Coordinator and workers

The **coordinator** owns the line: order, waiting, stop flags, the journal,
and every write to the catalog and the stack cache's indexes. It assigns
each ready entry to a **worker**. A worker takes a spec, runs `execute`,
reports progress, and hands back outputs. It never reads the catalog or
changes the line.

Today there is one worker: this server, in process, with a dispatcher per
lane. It holds the interactive guard while a person's entry runs, and the
work leases cores for each step as before. This replaced the task each
build used to spawn to wait for the worker, and the permit races in
`wait_turn`. The lease has no expiry yet: a local worker cannot vanish
without the server going with it.

Assignment works the same whether the worker is local or remote:

- The coordinator offers the first ready entry whose `needs` a free worker
  meets. Entries a worker cannot run wait for one that can, and keep their
  places.
- The worker **claims** it with a lease. The lease names the entry, the
  worker and an expiry. The worker renews it with each progress report.
- An expired lease puts the entry back in its place as queued, with one
  more attempt counted, as a restart counts one now.
- Stop is a message on the lease. The worker stops at its next checkpoint
  and hands back what it has, as a stopped build does now.

Step 9 puts **priority in the line**. Each entry carries its tier: a
person's or automatic.

- **Order.** A person's entry joins ahead of every automatic entry in its
  lane, behind other people's entries. **Move to top** still moves any
  entry.
- **Preemption.** When a person's entry joins a lane on which automatic
  work runs, the line stops the automatic entry at its checkpoint and marks
  it preempted (`take_preempted`). Its kind puts its request back in the
  line, ahead of the other automatic entries (`first_automatic`): a build,
  a composition, or a re-render of stale previews. It is prepared again at
  its turn, and its checkpoint lets the build resume where it stopped. The
  header lists it as queued automatic work. Adopting automatic work
  (`set_tier`) moves it ahead and exempts it from preemption.
- **Work elsewhere.** The dispatcher passes over automatic entries while a
  person's work holds the interactive guard anywhere on the server, such as
  a quality scan (`DispatchRules::automatic_may_start`).

This replaced `cancel_automatic` and the refresh scheduler's list of
interrupted builds. The scheduler still holds due refreshes before
*planning* them, because planning reads every light's header on the
shared connection: it plans one refresh at a time, while no person's work
has run for 30 seconds and no automatic build waits in the line or runs.
Once planned, the line decides when the builds run. An automatic re-apply
of processing is probed and queued once no person's work runs. In the
line it is blocked by its target's channel key and by its project's key,
which a build still being prepared holds, so it waits only for builds of
its own target. A person's work preempts it like other automatic work. A
refresh whose builds start stops the running automatic re-applies of its
own project, which go back to waiting; re-applies of other projects run
on. The stop snapshot the journal's last write needs lives in
`journal::StopRecord`, not in the line, since it encodes the journal's
restart rules.

Preparation keeps one runner per catalog on this server, on `CatalogJobs`
(`build_set::Preparations`). A long preparation in one catalog then does not
hold up another, and a request whose storage is not readable yet waits in
its catalog's queue until its retry is due.

### Journal and restart

The line writes each entry's `journal()` as the journal writer does now. A
restart puts every entry back the same way a click adds it: in its place,
under its ID, as `preparing`. Retries for storage that is not mounted yet,
the two-restart limit, and the stop snapshot stay as they are, moved into
the line.

## Remote work

[Remote workers](remote-workers.md) records what is built: a task board
below the line, worker tokens, leases, shared and remote file modes, and
RC-Astro steps as the first tasks. This section is the shape that record
follows.

A remote worker is a process on another machine that registers with the
coordinator, says what it offers, and asks for work. The boundary is the
`execute` part of a kind:

- **Isolation.** A worker receives a spec and short-lived, scoped access to
  the inputs that spec names, for example signed URLs for its frames and
  masters. It gets no catalog, no API token, and no access to other
  entries. Its outputs go to its own scratch directory and are uploaded by
  digest.
- **Trust.** The coordinator checks each output against its digest and
  shape before `publish`. It publishes atomically and only for the lease
  that is current. A late result from an expired lease is dropped. A worker
  can waste time but cannot change the catalog.
- **Assignment.** The coordinator matches `needs` to what workers offer:
  cores and memory, a GPU, a PixInsight or RC-Astro licence, and whether the
  worker can read the inputs where they are or must have them sent. It can
  weigh the bytes to send against waiting for this server.
- **Priority.** Tiers carry over. A remote worker has no interactive guard,
  so a person's entry preempts automatic work by stopping it at its
  checkpoint, as above.
- **Checkpoints.** A stopped build's checkpoint (`resume.rs`) is an output
  like any other. It is uploaded, so the build can resume on another worker
  or on this server.
- **Progress.** Workers report progress on their lease. The header shows a
  remote entry like a local one, with where it runs.

Questions for that work, not this one: how workers authenticate (the
collaboration auth in [AstroCollab and Starfront
interoperability](collaboration.md) may fit), how inputs move when the
worker cannot read this server's storage, and which kinds go first.
RC-Astro chains and WBPP are likely, since they need a licence or a machine
this server may not have.

## Per-catalog jobs

Every background job that works on one catalog at a time runs on
`CatalogJobs<W>`: flat measuring, frame sites, calibration grading and
health, the duplicate check, reject removal, quality scans and the
database-wide analysis, arrivals, the Calibration page's header reads,
flat group use, catalog upkeep, the stack preparation line, Target
Scheduler imports and syncs, backups (one runner, server-wide), imports
and exports of frames, a database's cache refreshes (the file cache
and the stale folder index), and preview pre-generation. Each job
implements `CatalogWork`:

```rust
trait CatalogWork {
    type Host: LineHost;            // InteractiveWork + ServerRuntime
    type Queue: Default + Send;     // merged requests, retries, paused work
    type Status: Default + Clone;   // progress for the status route
    type Item: Send;                // one unit of work
    const RUNNER: &'static str;     // the thread's name
    const SHUTDOWN_WAITS_FOR: Option<&'static str>;
    fn next(state, catalog, &mut Queue, now) -> Step<Item>;   // Exit, Sleep, Run
    fn run(state, catalog, &CatalogJob<Self>, Item, &Stop);
    fn has_work(&Queue) -> bool;    // whether a request starts a thread
    fn runner_failed(&mut Queue, &mut Status);
}
```

`CatalogJobs` stores one job per catalog. `request` edits a catalog's
queue and starts its runner thread when none exists and the queue has
work. The runner thread enters the server's async runtime, so work it
runs can start async work. It runs each item when `next` returns it,
sleeps while queued work is not due, and exits when the queue is empty or
the server shuts down. A request wakes a sleeping runner at once. Each item gets a fresh `Stop`; `CatalogJob::stop` edits the
queue and requests it under one lock. When the runner thread panics or
cannot start,
`runner_failed` clears the running state and records the error, so the
next request starts a new thread. It runs under the queue lock, so a lock
it takes must never be held by a caller of `stop` or `request`. Shutdown waits for an item only when
`SHUTDOWN_WAITS_FOR` is set: the duplicate check stops at once, and the
duplicate repair and reject removal register their own shutdown holds
around their writes.

What each job queues, when an item is due, and what it does stay in its
own module. Requests that run once they stop arriving keep a `Settling` in
their queue: it runs them a quiet interval after the last one, or a
longest wait after the first. `after_queue_empty` runs once the queue is
empty, as calibration grading uses to request one health pass after its
last pass.

The jobs live on `AppState` (`CatalogJobRegistry`), not in statics, so a
server started again in the same process, as the desktop app does, starts
with none, and the caches each job keeps go with it. Shared flags are
named types: `Stop` for a stop, `LiveSetting` for a setting changed on a
live context, and `InFlight` for a mark its claim clears when dropped.

## Previews: the newest request wins

A preview of a sync, an import or an export is cheap next to a stack
build, and a person waits for each one. Previews never wait in a line.
`job_line::latest::LatestRequests` runs them: a request starts at once, as
a person's work holding the interactive guard, and a newer request for the
same subject stops the one before it. A sync another server pushes here is
no one's work on this server: it starts without the guard
(`start_unattended`), so background work keeps running. The older run sees its stop and ends
early, and its result is dropped (`LatestRun::is_latest`). The registry is
`AppState.jobs.previews`:

| Kind | Keyed by | How a stop ends it |
|---|---|---|
| Sync between databases | the local database | the snapshot copy checks it; the dry run's SQLite connections are interrupted (`Stop::interrupts`) |
| Import | the database | header reads stop at the next file; the rolled-back transaction is interrupted |
| AstroBin export | the database | it ends once the folder index is read; a stopped or replaced run's result is dropped |
| Sync with another server | the local database | the request to the peer is dropped; the local merge is interrupted |
| Sync pushed here | the catalog and the source that sent it | as a sync between databases |
| Night plans | what the request plans, or the edited night | between rigs; the server's own refresh starts without the guard. A stopped kept view's waiters get the view kept |

An import that writes replaces an import preview. A preview never
replaces an import that writes: it is refused while one runs. An import
preview claims the database's import record and starts its run under the
record's lock, so two previews asked for at once run in the order they
claimed it. The pages
keep their inputs live while a preview runs: a changed input stops the
preview (`POST /api/previews/{kind}/{key}/stop`), the next preview waits
until that stop is answered, and the page ignores a replaced request's
reply. A replaced sync preview the server kept anyway is deleted. The header lists previews under way with Stop.

The director's activation preview stays as it is: it runs on in-memory
copies in moments, and the dialog already keeps only the reply for its
current inputs.

A PSF Studio picture rendered on the server follows the same rule on jobs
of its own, since preparing one takes minutes and its file is kept: a
newer request for the same picture, output and place takes the turn of an
older one that waits, and stops one that is rendering. See
[Jobs today](background-jobs.md#jobs-today-and-the-gaps).

## Timers

Work the server does on a timer runs through `schedule::every`: automatic
import, Target Scheduler sync, backups, the job journal, the refresh
scheduler, the stack folder sweep, the cache budget, the away-frame watch,
the update notice, and the collaboration refresh and transfers. Each run
is a task of its own, so a run that panics is logged and the next comes on
time. The timer wakes as soon as the server stops, and holds the server
state weakly. A run decides what is due and asks a job for it; long work
belongs on the job machinery, not in the run.

## The header

`GET /api/jobs` (`crates/guard/server/src/jobs.rs`) lists every running, queued and
waiting job as uniform rows: key, kind, title, scope, detail, status, tier,
progress, place in line, what the job waits for, the controls it offers,
and a structured link to the view that shows it. The server builds the
rows from the same in-memory state the per-job status routes read, and
sorts them. The header reads this one route instead of a query per job
kind and database, and maps each row with one function (`jobItem`). See
[Background jobs](background-jobs.md#the-jobs-route).

## Migration

Steps 1 to 10 ship together in one PR. Each keeps behavior unless it says
otherwise.

1. **Move the line out of `stack_preview`.** *Built.*
2. **The coordinator and one local worker.** *Built:* the line owns its
   entries and a dispatcher per lane runs them.
3. **Split each kind into prepare, execute and publish.** *Built* for the
   spec, which every kind serializes and reads back on each run, and for
   the build's publishing. Still to do before any kind can leave this
   server: report progress through the worker rather than the build's
   record, move the color index and the processing selection writes into
   publishing, and, for builds, choose calibration masters while preparing
   rather than while running.
4. **Waiting rules.** *Built* as held places, reserved turns and keys
   rather than one `waits_on` field: `turn_held_until` and
   `release_waiting_colors` are gone.
5. **`CatalogJobs`.** *Built*, with all six per-catalog jobs on it.
6. **WBPP as a second line.** *Built*, with PixInsight as its single lane
   and the dispatcher shared with the stack line.
7. **The header route.** *Built.*
8. **Requests in the line.** *Built:* builds and compositions carry their
   request and are prepared again at their turn. See
   [Requests and specs](#requests-and-specs).
9. **Priority in the line.** *Built*, for re-applies too. See
   [Coordinator and workers](#coordinator-and-workers).
10. **The remaining background work.** *Built:* quality scans and the
    database-wide analysis run on `CatalogJobs`, and calibration grading
    and health have header rows.
11. **Remote workers.** *Built* for RC-Astro steps: registration, scoped
    input access, upload by digest, and assignment by what a worker offers.
    See [Remote workers](remote-workers.md); stack builds are next.

Steps 1 and 2 give most of the cleanup. Step 3 is what remote work needs,
and keeps the server's own work honest about its inputs even if remote
work never comes. Step 4 depends on step 2.

## Not covered

- The preview queue (`preview_queue.rs`) renders a preview someone opened,
  on a bounded pool of short tasks, not a line. Preview pre-generation,
  which writes previews before anyone opens them, is a catalog job
  (`preview_pregeneration.rs`).
- The automatic refresh scheduler decides *what* to queue and when. It
  stays separate and queues requests like any other caller; from step 9 the
  line, not the scheduler, decides when they run.

## Decisions on earlier open questions

- **A composition does not wait for a refresh that is still settling.**
  While new frames settle before an automatic refresh, nothing in the line
  holds the target's channel key, so a composition asked for then runs at
  once from the current stacks. The refresh rebuilds the channels later and
  the composition is made again. A result at once, sometimes made twice,
  suits a person's click better than one that waits up to the settle delay.
- **`Quick` stays a lane.** One lane with a "may run beside the current
  entry" rule would behave the same. The two lanes are built and keep the
  rule that short work never waits behind long work plain to see. Revisit
  this if remote workers need another model.
- **The in-process worker uses the remote path.** The server's own worker
  claims RC-Astro steps from the task board through the same lease and
  message path as a remote one, so every local run tests it. Line entries
  still run on this server's dispatchers directly.
