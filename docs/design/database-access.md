# How the server reaches a catalog (proposed)

This record proposes how the server, its jobs and the CLI open and use a
catalog's SQLite file. It is item 15 of the
[next work](next-work.md#how-the-server-reaches-a-database). Nothing here is
built yet.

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

## How it works today

Measured on 2026-12-20:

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

- one writer connection, opened read-write, as now;
- a few read-only connections, on a catalog that uses write-ahead logging;
- the file fingerprint and reopen hooks that `CatalogConnection` holds now.

Code reaches the catalog through four functions:

| Function | Runs on | Use |
|---|---|---|
| `read(f)` | a blocking thread; returns a future | a request handler's reads |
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
  connection.
- Each function reopens the connection after a corruption-class error and
  runs `f` again, as `with_db` does now. `f` must therefore be safe to run
  twice. A write runs in one transaction, so a failed attempt leaves nothing
  behind.
- Errors are a `StoreError` enum (busy, read-only, corrupt, SQL), so the API
  maps them to a status in one place.

### Readers

On a catalog with write-ahead logging, the store keeps up to 4 read-only
connections, fewer on a machine with fewer cores, opened when first needed.
A read takes a free one. When none is free, the read waits for one rather
than opening another. Reads then run alongside each other and alongside the
writer.

On a catalog with the rollback journal, the store keeps no readers, and
reads use the writer connection, as they do today. There, more readers would
hold shared locks that make each commit wait. The 60-second busy timeout
already exists for the wait that the file-refresh connection causes.

A long read that needs one consistent view, such as an export or a refresh
pass, holds one reader for its whole run. On write-ahead logging that costs a
writer nothing. On the rollback journal it holds the writer connection, so
such a job breaks its run into transactions that end between steps, as file
refresh does now.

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

1. Add `CatalogStore` with the writer only, and the four functions. Move
   `Catalog::db()` callers to them, one crate at a time, until no handler
   locks a connection on an async thread. Concurrency does not change yet.
2. Add the readers for catalogs with write-ahead logging.
3. Move each job's own connection to `read_blocking` and `write_blocking`.
4. Split `psf_stacking::db::Database` by subject, then move each domain's SQL
   behind the handles.

Remove `Catalog::db()` and `with_db` after step 3.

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
