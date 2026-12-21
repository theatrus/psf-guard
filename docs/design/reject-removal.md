# Reject removal

Status: **Implemented.** `crates/guard/frames/src/commands/reject_removal.rs` holds the core;
the CLI commands and the server routes (`crates/guard/catalog/src/reject_removal.rs`) call
it, and each database’s **Database & files** page in Settings has a **Purge Rejects**
button (the eraser icon) beside **Import**.

## Where to run it

Open a database under **Settings → Databases & rigs → Overview**, then choose
**Database & files**. Click **Purge Rejects** (the eraser icon) beside
**Import**. It opens a dialog: a number of days, **Preview**, then **Remove**
with how long to keep the files in the trash. Removed batches are listed with **Restore**; **Empty trash** appears
once a batch is past its retention, and **Purge** once its files are gone. These need an editor;
files move only between an image folder and its own trash, so the database-management gate does
not apply.

Preview, Remove, Restore and Empty trash read every image folder or move
files, which takes minutes on a network share, so each runs as the
catalog's reject removal job (`crates/guard/catalog/src/reject_removal.rs`, see
[background jobs](background-jobs.md)). Its route answers `202` with the
job's status, and the dialog follows the job: what it does and how far
(`Indexing folders 2 of 5`, `Moving to the trash 37 of 203`), with **Stop**.
The header's job line lists it too, with Stop. Stop lands between frames:
each frame's files and rows move together, so the frames done stay done and
the report says it stopped. A server stop waits for the frame in hand. A
Remove that finds the rejects changed since the preview removes nothing,
sets `changed` and leaves the new preview. Listing removals and Purge touch
only the database, and answer directly.

| Method | Route | Body or query |
| --- | --- | --- |
| GET | `/api/db/{db}/rejects/removal` | the job: `state`, `action`, `stage`, `done` of `total`, the latest preview (`plan`, with its `digest`), `changed`, and the last `outcome` |
| POST | `/api/db/{db}/rejects/removal/preview` | `{min_age_days, project_id?, target_id?}`: `202`; the plan, its skipped rejects and `digest` land in the status |
| POST | `/api/db/{db}/rejects/removal/apply` | the same and `digest`, `retention_days`: `202`; the outcome lands in the status |
| POST | `/api/db/{db}/rejects/removal/stop` | stops the run between frames |
| GET | `/api/db/{db}/rejects/removed` | `?batch=` adds that batch's frames |
| POST | `/api/db/{db}/rejects/removed/restore` | `{batch_id}` or `{guids}`: `202` |
| POST | `/api/db/{db}/rejects/trash/empty` | deletes files past their retention: `202` |
| POST | `/api/db/{db}/rejects/removed/purge` | `{batch_id?}`: forgets saved rows of emptied removals |

A run already under way on the catalog refuses another with 409.

The CLI has the same steps: `remove-rejects` (a preview unless `--apply`),
`list-removed`, `restore-removed`, `empty-reject-trash` and
`purge-removed`.

Rejected subframes that are truly bad cost disk space and clutter every view
that lists frames. Reject removal is an optional cleanup a person runs on
demand: it takes rejected frames out of a database's catalog, puts their
files in a trash folder, and keeps a tombstone that can bring both back. A
later purge empties tombstones for good.

It builds on the [reject archive](reject-archive.md), which moves rejected
files out of the light folders and never deletes anything.

## Decisions

These were settled with the owner on 2026-10-09.

- **On demand only.** Removal runs when someone asks for it, from Settings
  or the CLI, always as a preview and then an Apply. Nothing removes frames
  in the background.
- **A grace period.** Only frames rejected at least N days ago qualify, so a
  frame rejected by mistake can still be regraded. N is chosen for each run
  (7 by default; 0 takes every reject).
- **Trash, then delete.** Files move to a trash folder on the same disk.
  They are deleted only when someone empties the trash, and only for
  removals older than their retention period (14 days by default).
- **Tombstones, so frames can be restored.** A removed frame's Target
  Scheduler row, thumbnails and PSF Guard records are kept in a tombstone.
  Restore puts the row and the files back. Purging tombstones is a separate,
  later step.
- **This catalog only.** Removal changes this PSF Guard's database. A rig's
  own Target Scheduler copy keeps its rows; the tombstone stops Sync from
  bringing them back here.

## Rejection dates

`psf_guard_rejected_at(acquired_image_guid PRIMARY KEY, rejected_at)` holds
when each rejected frame was first seen rejected, in Unix seconds.
`db::record_rejection_times` runs beside `reconcile_accepted_counts` after
every grade change PSF Guard makes, and the removal preview runs it too.
Grade sync and catalog pulls update the dates only in a database that
already keeps them, so a rig's Target Scheduler copy never gains the table.
Each run:

- a rejected frame without a date gets the current time;
- a frame that is no longer rejected loses its date, so rejecting it again
  starts the wait over;
- frames without a GUID are left out, since tombstones key on it.

A reject made outside PSF Guard, such as by Target Scheduler's own grader
on a shared database, is dated when PSF Guard first notices it. Frames
rejected before this table existed are dated on first sight; choosing 0
days removes them at once.

## Removal

Removal is a preview and an Apply, like organization changes. Apply carries
the preview's digest and refuses with 409 when the candidates changed. It
needs an editor.

A frame qualifies when it is rejected, has a GUID, was dated at least N
days ago, and lies in the chosen scope (database, project or target). The
preview lists each frame left out and why:

- it appears in a collaboration report or capture (a later correction must
  include it);
- its file also backs another row;
- a file could not be moved to the trash.

For each frame Apply:

1. finds its files: the light (or its archived copy, with the archive's
   sidecars), and its calibrated and registered copies;
2. moves them to `<image dir>/.psf-guard-trash/<batch>/<relative path>`,
   never overwriting; a file outside every image directory goes to a
   `.psf-guard-trash` folder beside it;
3. in one transaction, writes the tombstone and deletes the
   `acquiredimage` row, its `imagedata` rows, and its
   `psf_guard_frame_derivative`, `psf_guard_remote_image_file`,
   `psf_guard_archive` and `psf_guard_rejected_at` rows; if the transaction
   fails, the files move back;
4. deletes the frame's per-image caches (previews, annotated previews,
   stars, PSF views, statistics, astrometry, satellites, spatial metrics),
   since Target Scheduler can reuse a deleted row's Id.

Afterwards it reconciles accepted counts. The server also forgets the
frames' pixel evidence, refreshes the directory tree, file lookups and
navigation counts, and tells automatic stacks the database changed.

`exposureplan.acquired` is left alone: Target Scheduler owns it, and a pull
copies the rig's value back. Plan progress still counts removed rejects as
rejected, from the tombstones.

## Tombstones

`psf_guard_removed_image` holds one row per removed frame: its GUID, its
original row Id, target and exposure plan, when and in which batch it was
removed, its rejection date, the `acquiredimage` row and its side rows as
JSON (thumbnails base64-encoded), the files with their trash paths, when
the batch's trash may be emptied, and when its files were deleted.

The GUID suppresses the frame everywhere a row could come back:

- Sync pulls (CLI, local database sync, remote peers and the N.I.N.A. Sync
  plugin's Pull) skip a tombstoned GUID and count it as removed here;
- import, auto-import and remote uploads skip a file whose frame is
  tombstoned;
- folder scans and the directory tree skip `.psf-guard-trash`.

## Restore and the trash

Restore takes a batch or single frames. While the files are still in the
trash it moves them back (a taken name gets a `.restored` suffix, as
archive restore does), inserts the row (under its old Id when that is free)
and its side rows, restores its rejection date, and drops the tombstone.
Once the trash has been emptied, a frame cannot be restored.

Emptying the trash deletes the files of every batch past its retention and
marks those tombstones as having no files. It runs only on request.

## Purging

Once the trash has deleted a removal's files, it can never be restored, so
its saved rows, thumbnails and file list only take space. Purging empties
those (`rows_json` and `files_json`) and stamps `purged_at`. The rest of the
row stays as a marker: the GUID keeps Sync pulls from bringing the frame
back, the file name keeps imports from adding it again, and the target and
plan keep it in plan progress's rejected count. Purge runs on request, for
one batch or every emptied one; SQLite reuses the freed pages.

## Later

- Reaching a rig's own Target Scheduler copy through the N.I.N.A. Sync
  plugin, with an acknowledged delete like flat history uses.
