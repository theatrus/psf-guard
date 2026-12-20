# How the server reaches a catalog

This record describes how the server, its jobs and the CLI open and use a
catalog's SQLite file. It is item 15 of the
[next work](next-work.md#how-the-server-reaches-a-database). All four
steps of the [order of work](#order-of-work) are built.

## Who opens a catalog

Since 0.12 PSF Guard keeps its own catalogs. N.I.N.A. reaches them through
the Sync plugin, and Target Scheduler's own file is read or written only
during sync, on a short-lived connection. Direct Target Scheduler access,
where a registered catalog is the file N.I.N.A. itself uses, has been
deprecated since 0.12. It still works, but this design does not plan around
it. N.I.N.A. and PSF Guard opening one file at the same time is not a case
to support.

Write-ahead logging already depends on this. Since #1076 a catalog on a local
disk switches to write-ahead logging when it opens
(`psf_guard_core::catalog_journal`). There, readers never wait for a writer,
and a writer never waits for readers. A catalog on a network share keeps the
rollback journal, because write-ahead logging needs shared memory that
network filesystems do not provide reliably. Under the rollback journal, a
reader's shared lock makes a writer's commit wait.

A deprecated direct registration is opened the same way as any catalog, as
it has been since #1076. When direct access is removed, nothing in this
design changes.

## How it worked before the store

Measured on 2026-12-20, before step 1:

- Each catalog has one long-lived connection behind a `Mutex`
  (`CatalogConnection`, reached through `Catalog::db()`). Every request
  that reads or writes the catalog takes that one lock, so one request runs
  at a time per catalog. `Catalog::db()` has 128 callers.
- 39 files with `async fn`s call `Catalog::db()`, and some lock the connection
  on an async thread. `calibration::library`, for example, reads the
  library summary on the async thread, and reads the details there before
  it moves the file checks to `spawn_blocking`. A slow query there holds up the runtime thread as well as
  every other request on that catalog.
- Jobs avoid the lock by opening their own connections: file refresh,
  imports, quality scans, alerts and target positions each open one. 79
  files open a connection themselves, each choosing its flags and busy
  timeout. Each new opener repeats the busy-timeout and read-only rules in
  `scheduler_connection`.
- `Catalog::db()` reopens the connection when the file is replaced on disk,
  and `with_db` retries once after a corruption-class error. Only 2 callers
  use `with_db`. The rest lock the connection directly and get no retry.
- `psf_stacking::db::Database` is one type of 2,365 lines with the queries for
  Target Scheduler's tables and some of PSF Guard's. The other SQL is spread
  over about 250 files.

## Proposal

### One store for each catalog

`psf_guard_core::catalog` gains a `CatalogStore`, which replaces
`CatalogConnection`. It holds:

- one writer connection, opened read-write, behind a mutex. A catalog
  never has a second writer: SQLite allows one writer at a time, so more
  writer connections would only wait on each other at commit;
- a few read-only connections, which reads share;
- the file fingerprint and reopen hooks that `CatalogConnection` holds now.

Code reaches the catalog through five functions:

| Function | Runs on | Use |
|---|---|---|
| `read(f)` | a blocking thread; returns a future | a request handler's reads |
| `read_now(f)` | the async thread when a reader is free, else a blocking thread | a handler's lookup of one small row |
| `write(f)` | a blocking thread; returns a future | a request handler's writes |
| `read_blocking(f)` | the caller's thread | a job's reads, already off the async threads |
| `write_blocking(f)` | the caller's thread | a job's writes |

- `f` takes a typed handle, not a bare `Connection`. A read handle can only
  run reads. A write handle opens a transaction that begins
  `TransactionBehavior::Immediate`, so a transaction that reads before it
  writes waits for the write lock instead of failing with "database is
  locked". The rule in `scheduler_connection` becomes the store's default
  instead of something each caller must remember.
- `read` and `write` move the work to a blocking thread, so a handler never
  holds a catalog lock on an async thread. A handler cannot get a bare
  connection. See [Locks in async code](#locks-in-async-code) for the one
  exception.
- Each function reopens the connection after a corruption-class error and
  runs `f` again, as `with_db` does now. `f` must therefore be safe to run
  twice. A write runs in one transaction, so a failed attempt leaves nothing
  behind.
- Errors are a `StoreError` enum (busy, read-only, corrupt, SQL), so the API
  maps them to a status in one place.

### Readers

Reads run together and the one writer runs alone. How readers and the
writer share the file depends on the catalog's journal:

- **Write-ahead logging (a local disk).** The store keeps up to 4 read-only
  connections, fewer on a machine with fewer cores, opened when first
  needed. A read takes a free one, and waits for one when none is free
  rather than opening another. Readers do not wait for the writer, and the
  writer does not wait for readers, so reads and the write run at once.
- **Rollback journal (a network share).** A read-write lock guards the file:
  reads hold it shared and run together on the read-only connections, and a
  write holds it exclusive. This matches SQLite's own locking on that
  journal, where a commit must wait for every reader to finish. The lock
  makes the write wait in PSF Guard, in order, instead of retrying on
  "database is locked" until the 60-second busy timeout runs out.

A long read that needs one consistent view, such as an export or a refresh
pass, holds one reader for its whole run. On write-ahead logging that costs
the writer nothing. On the rollback journal it holds the shared lock and
makes a write wait, so such a job breaks its run into short reads that end
between steps, as file refresh does now.

### Locks in async code

No catalog lock is held across an `.await`, and no connection is used on an
async thread, unless the work is fast or can be stopped:

- **Fast:** a lookup by primary key or of one small row may use
  `read_now(f)`. It runs `f` on the calling thread when a reader is free at
  once, and otherwise moves to a blocking thread as `read` does, so it never
  waits on the async thread.
- **Can be stopped:** work that checks a `Stop` between steps, such as a
  sync apply, may hold the writer across its steps, so that a person's stop
  ends it at the next step.

Everything else runs on a blocking thread through `read` or `write`. Step 1
removes the handlers that now lock the connection on an async thread, and a
test fails when a handler reaches a bare connection.

### Jobs

Each job that opens its own connection to stay off the request lock uses
`read_blocking` and `write_blocking` instead. Each job kind runs one runner
thread for each catalog, so only a few jobs read a catalog at once, and a
read that finds every reader busy waits for one.

These keep their own connections:

- Sync's read-only source and its Target Scheduler connection, which open a
  different file;
- the backup copy, which uses SQLite's backup API on a connection of its own;
- the CLI, which runs without the server.

### SQL by domain

Each domain crate owns the SQL for its tables, in a module beside the code
that uses it. `psf_stacking::db::Database` is split by subject (projects and
targets, images and grades, exposure plans and templates) into modules of
free functions that take the typed handle. The calibration, quality, frames,
sync and Director crates already hold most of their own SQL. They move it
behind the same handles.

## Order of work

Each step is one pull request, and each leaves the server working.

All four steps are built. A rollback-journal catalog's read-write lock is
`parking_lot::RwLock`, so a read that arrives while a write waits goes
after the write on every platform.

1. Add `CatalogStore` with the writer only, and its functions. Move
   `Catalog::db()` callers to them, one crate at a time, until no handler
   locks a connection on an async thread. Concurrency does not change yet.
2. Add the readers: a pool on catalogs with write-ahead logging, and the
   read-write lock on catalogs with the rollback journal.
3. Move each job's own connection to `read_blocking` and `write_blocking`.
4. Split `psf_stacking::db::Database` by subject, then move each domain's SQL
   behind the handles.

`Catalog::db()` and `with_db` are gone. See
[What step 3 built](#what-step-3-built) and
[What step 4 built](#what-step-4-built).

The exposure groups cache compares revisions from SQLite's `data_version`
and `total_changes`, which SQLite counts on each connection. With readers,
the cache reads them on a read-only connection of its own, which sees every
commit.

A file renamed over a catalog that keeps write-ahead logging is read
through the old file's `-wal` and `-shm`, which stay beside it. This
happened with the single writer too, and needs its own fix: close every
connection to the old file before opening the new one.

## What step 3 built

Every job and route, the Director and sync reach a registered catalog
through its store. Code that runs on a blocking thread uses these:

| Function | Gives | Use |
|---|---|---|
| `Catalog::reader()` | a guard on a read-only connection | several reads that share one view |
| `Catalog::try_reader()` | the guard, or `None` when every reader is in use or a write holds the gate | a status line that polls, such as the job line or Live |
| `Catalog::writer()` | a guard on the writer | a write that runs in its own transaction, or several catalogs written in one apply |
| `read_blocking(f)`, `write_blocking(f)` | runs `f` on a reader or the writer | one short step |

`Catalog::is_read_only()` reports whether the file opened read-only, so a
write can be refused before it starts.

Code shared with the CLI takes `&dyn CatalogAccess` from
`psf_stacking::catalog_access`. The server passes the catalog; the CLI and
tests pass a `Connection`. `CatalogSteps` adds `read_step` and `write_step`,
which run a closure on a reader or the writer.

Rules for this code:

- **Read first, then do the slow work.** Header reads, folder scans, file
  copies and hashing run with no guard held. A calibration report, an
  export plan, an AstroBin export, a remote upload, mosaic measuring and a
  transfer manifest each read the rows they need in one step, then work
  on files. On the rollback journal a held reader keeps the gate shared,
  so a reader held across slow work makes every write wait.
- **Write in short steps.** Each write runs in its own transaction on the
  writer and ends before the next file is read.
- **Nesting.** A write inside a write panics, because the writer's mutex is
  already held on that thread. A read inside a write runs without taking
  the gate again. A read inside a read opens one more reader for the inner
  read, so it never waits on its own thread.
- **Busy timeout.** Code does not change the busy timeout on a pooled
  connection, because the change would outlive the guard. Plan activation
  shortens the writer's timeout while it runs in the background, and
  restores it when its `RigConnection` drops.

Activation holds every planned catalog's writer until all of them commit,
so the digests it records agree. It takes the transfer lock first, which
also serializes sync applies, so two activations never wait on each other's
writers.

A sync holds one side as `SyncSide`: a registered catalog's reader (the
source) or writer (the destination), or a file it opened itself, such as
Target Scheduler's own file or a peer's snapshot. The run holds them for
its whole transaction, so the fingerprint a preview recorded and the rows
it applies come from one view. A Target Scheduler sync takes the writer
only around the sync itself. Reading the deletion rules before it and
forgetting deleted projects after it reach the catalog from other
threads, and on the rollback journal a held writer would make those
reads wait for this thread. A bundle is exported on one reader. A
received bundle borrows any table definitions it lacks from the
destination catalog's reader. The guards take off a stop's progress
handler when they are dropped, so it never stays on a pooled connection.

These open their own connection: Target Scheduler's file for a rig in step
with it (take values, Target Scheduler levers and Target Scheduler sync),
the copy that activation plans on when the catalog cannot be written,
backup copies (including a transfer preview's copy of its source), the
Director's own store, a catalog the server has not opened, and the CLI.

## What step 4 built

`psf_stacking::db::Database` is now a small handle: a connection and the
optional Target Scheduler columns it has (`SchemaCapabilities`), with only
`new` and `with_transaction`. Its queries are free functions that take the
handle, in one module per subject:

| Module | Queries |
|---|---|
| `db::projects` | projects for the Library and navigation, finding one by name, renaming and merging |
| `db::targets` | targets with their frames and statistics, renaming, the Target Scheduler fields PSF Guard edits |
| `db::images` | frames by project, by id or by a query, and changes to their metadata |
| `db::grades` | setting and resetting `gradingStatus` and its reject reason |
| `db::stats` | the Overview's counts, captured and desired |

The proposal's typed handles are the store's guards. A `CatalogReader`
gives a read-only connection, so a write in a read fails. A
`CatalogWriter` gives the one writer. The calibration, quality, frames,
sync and Director crates keep the SQL for their own tables in their own
modules, and each function takes a connection from one of these guards,
or a `&dyn CatalogAccess` where the CLI shares the code.

## How to check it

- Run each step on a copy of a large catalog in a scratch folder, never on a
  live catalog.
- Measure the time to load Images and Sequence while a quality scan and a
  file refresh run, before and after step 2.
- Count "database is locked" errors in the server log over the same runs.
- Repeat on a catalog on a network share to confirm that the rollback-journal
  path behaves as it does today.
- Keep the existing tests for reopening a replaced file and for the
  corruption retry. Add one test that a request handler cannot reach a bare
  connection.

## Open questions

- Is 4 readers right? The number of cores and a catalog's size may matter
  more than a fixed count. Step 2 measures this.
- Should the CLI open a catalog through `CatalogStore` too? That would give
  the CLI the same busy and retry rules, at the cost of the store's
  threads in short commands.
