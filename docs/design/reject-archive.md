# Out-of-tree reject archive

Status: **Implemented (A1–A8); retained as the original design record**
Owner: psf-guard maintainers
Last updated: 2026-07-23

> The task tracker near the end records the final state. Earlier references to
> restore as future work describe the design sequence, not the current
> product. See the main [README](../../README.md) for current commands.

## 1. Goal

Move user-rejected FITS files (DB `gradingStatus = 2`) out of the directory
tree that PixInsight loads in bulk, while keeping them findable per-project.
Today's `psf-guard filter-rejected` only renames `LIGHT/` → `LIGHT_REJECT/` as
a sibling directory under the same project root — PixInsight users who point
their session loader at the project still see the rejects unless they
manually exclude that folder. We want a true out-of-tree archive that's
discoverable per-project, configurable per-rig, and reversible.

### Concrete outcomes

- Rejected files (plus same-basename sidecars) land at:
  `<image_dir>/<P>/REJECT/<original-subpath>/<file>` by default, where
  `<P>` is the depth-1 segment under the configured image dir.
- The CLI is the only trigger surface (no UI button in v1). It's multi-DB
  aware via `--db <slug>`.
- The action is **idempotent**: re-running skips files already archived.
- Each move is recorded in a `psf_guard_archive` table in the same SQLite
  database, joined on `acquiredimage.guid`. A redundant JSON manifest lives
  at the REJECT root so disaster recovery (lost DB) is still possible.
- A future `psf-guard restore-rejects` command (out of scope for v1 but
  designed for) reverses the move using the recorded state.

### Non-goals (v1)
- No automatic move when the user clicks "reject" in the web UI — that
  stays a DB-only operation. Archiving is an explicit batch action.
- No HTTP API. The CLI is the only entry point.
- No deletion. We move files; we never `rm` them.
- No multi-base-dir conflict resolution beyond "each image_dir evaluated
  independently against the file's actual location."

---

## 2. Current state (survey, single-DB)

- **CLI**: `psf-guard filter-rejected <db> <base_dir> [--dry-run] [--project] [--target]` (`src/cli.rs:47-72`, `src/cli_main.rs:36-58`). Pre-multi-DB; takes a `&Connection` directly.
- **Core**: `crates/guard/frames/src/commands/filter_rejected.rs` — queries DB for `gradingStatus = 2`, generates ~28 candidate paths per image via `get_possible_paths` (date ±1 day, several reject-folder naming conventions), falls back to `DirectoryTree::find_file_first`.
- **Move action**: `process_file_movement:258-266` — string-substitutes `/LIGHT/` → `/LIGHT_REJECT/` in the source path, `fs::rename` to that. Sibling folder, same tree.
- **No state tracking**: `gradingStatus = 2` means "user rejected"; no flag for "file has been physically moved." Re-runs hit not-found errors silently.
- **No sidecar handling**: only the primary frame moves. Plate-solve `.json`, mask files stay.
- **No undo**.
- **Zero integration tests**.
- **UI never invokes it**: web UI's reject button only sets `gradingStatus = 2`; users drop to a terminal afterward.

---

## 3. Target Scheduler schema research

Done; full report in conversation thread, summary here.

- `acquiredimage.metadata` is **TEXT NOT NULL** owned by the Target Scheduler
  plugin. The C# DTO (`ImageMetadata`) deserializes with Newtonsoft defaults
  (`MissingMemberHandling.Ignore`, no `[JsonExtensionData]`). Round-tripping
  through the `Metadata` property pair is **lossy by design**: unknown keys
  are silently dropped on read.
- **Today** no upstream code path round-trips: writes on existing rows
  (`Grading/ImageGrader.cs` `UpdateDatabase`) mutate `GradingStatus` and
  `RejectReason` only, and EF6 sends the unchanged `metadata` string back
  verbatim. So extra keys would survive — for now.
- **Future risk**: any new upstream PR that does
  `acquiredImage.Metadata = newMetadata` anywhere strips our annotations
  silently. Detecting that requires monitoring the upstream repo.
- **No annotation columns** (no `notes`, `comments`, `tags`, etc.) on
  `acquiredimage`. The sibling `imagedata` table is for thumbnail BLOBs.
- **`guid` column** (added in migration 22) is explicitly designed as a
  cross-tool identifier; it's stable across export/reimport whereas `Id`
  is auto-increment.

**Decision**: do NOT stamp `metadata`. Use a new sibling table
(`psf_guard_archive`) in the same SQLite file, keyed on `acquiredimage.guid`.
Plus a JSON manifest at the REJECT root for redundancy.

---

## 4. Design

### 4.1 Destination rule

Compute the archive path from `(image_dir, source_path)`:

```
relative   = source_path.strip_prefix(image_dir)
segments   = relative.path_components()
if segments.len() >= depth + 1:
    head, tail = segments[..depth], segments[depth..]
    archive  = image_dir / head.join(/) / segment_name / tail.join(/)
else:
    # File lives shallower than the configured depth. Fall back to
    # placing it directly under <image_dir>/<segment_name>/<file>.
    archive  = image_dir / segment_name / relative
```

Defaults:
- `segment_name = "REJECT"`
- `depth = 1` (insert below the project folder)

Example with depth=1, segment="REJECT":

| Source | Archive |
|---|---|
| `Targets/M31/2026-04-16/B/LIGHT/img.fits` | `Targets/M31/REJECT/2026-04-16/B/LIGHT/img.fits` |
| `Targets/M42/LIGHT/img.fits` | `Targets/M42/REJECT/LIGHT/img.fits` |
| `Targets/img.fits` (depth-0) | `Targets/REJECT/img.fits` |

### 4.2 Config precedence

CLI flag > per-DB registry override > global default.

- Global default: `{ segment_name: "REJECT", depth: 1, sidecar_exts: [".json", ".txt"] }`. Hardcoded in source.
- A sidecar extension may not be a frame container's (`.fits`, `.fit`, `.fts`, `.xisf`). PSF Guard catalogs those as images with their own grade, so archiving one as a sibling's companion would move a file the catalog still calls accepted. Such a list is refused with an error.
- Per-DB registry override: optional `reject_archive` block in each `DbEntry`. New fields on the JSON shape (additive — old configs keep working):
  ```jsonc
  {
    "id": "imaging-rig",
    "name": "Imaging Rig",
    "db_path": "...",
    "image_dirs": [...],
    "reject_archive": {            // optional
      "segment_name": "REJECT",    // optional
      "depth": 1,                  // optional
      "sidecar_exts": [".wcs", ".json"]  // optional
    }
  }
  ```
- CLI: `--reject-segment NAME`, `--reject-depth N`, `--sidecar-exts ".wcs,.json"` override the per-DB / global values for this invocation only.

### 4.3 Sidecar handling

For each rejected file, after locating the primary on disk, collect siblings
in the same directory whose **stem matches** and whose **extension is in
the configured `sidecar_exts` list** (case-insensitive compare on the ext).
Move every match alongside the primary into the same archive directory.

Calibration masters (`Bias_*.fits`, `Dark_*.fits`, etc.) have a different
stem and are therefore never selected.

### 4.3a Paired calibrated and registered copies

A light can have calibrated and registered copies paired with it (see
[calibrated subs](calibrated-subs.md)). They move with the light:

- Each recorded copy is found through the image directory index by its
  name, its folder tail and its size (`frame_derivatives::resolve_record_path`).
- It moves into the archive mirror of **its own** folder, by the same
  segment and depth rules as the light: with depth 1, WBPP's
  `<image_dir>/_Process/M31/calibrated/x_c.xisf` goes to
  `<image_dir>/_Process/REJECT/M31/calibrated/x_c.xisf`.
- A copy that cannot be found, lies outside every image directory, or would
  overwrite something is listed and left where it is. It never stops the
  light's move.
- A primary copy (the light's own file is the copy) moves once, as the
  light.
- Dry runs list each copy (`+ copy src → dest`, or `! copy … left alone`).
- The row's `copy_files` holds each moved copy's uuid, original path and
  archive path. Restore brings them back by the same no-overwrite rule as
  the light, and prunes the emptied copy archive folders.
- After a move or restore, the copy's record gets the new folder tail, so
  later lookups find it at once. Size and modification time survive a
  rename.

An older build reading a row with copies restores the light and leaves its
copies in the archive.

### 4.4 State tracking — sibling table on the TS database

The metadata-column stamping path is rejected (see §3). Use a sibling table:

```sql
CREATE TABLE IF NOT EXISTS psf_guard_archive (
  acquired_image_guid TEXT PRIMARY KEY,  -- joins to acquiredimage.guid
  acquired_image_id   INTEGER NOT NULL,  -- joins to acquiredimage.Id (current run convenience)
  moved_at            INTEGER NOT NULL,  -- unix seconds
  original_path       TEXT NOT NULL,
  archive_path        TEXT NOT NULL,
  segment_name        TEXT NOT NULL,
  archive_depth       INTEGER NOT NULL,
  sidecar_files       TEXT NOT NULL DEFAULT '[]',  -- JSON array of relative sidecar names
  source_db_slug      TEXT,                         -- our registry slug, for cross-DB tooling later
  copy_files          TEXT NOT NULL DEFAULT '[]'    -- JSON array of moved copies (§4.3a)
);
CREATE INDEX IF NOT EXISTS idx_psf_guard_archive_image_id ON psf_guard_archive(acquired_image_id);
```

`copy_files` is added to a table an older build created the first time a
live move or restore runs; reads before then leave it out.

The table is **owned by psf-guard**. It doesn't shadow the upstream
`gradingStatus` field — `gradingStatus = 2` means "user marked rejected,"
and presence in `psf_guard_archive` means "file has been moved."

Idempotency: before moving a file, check if a row exists for that
`acquired_image_guid` (or `acquired_image_id` if guid is missing). If yes
and the archive path exists, skip. If yes and the archive path is missing,
log and skip (manual intervention; we don't auto-recover).

**Requires** Target Scheduler schema `user_version >= 22` for the `guid`
column. Older DBs are detected at startup of the command — emit a clear
error pointing the user at how to upgrade their plugin.

### 4.5 Manifest at the REJECT root

A redundant JSON file lives at `<image_dir>/<P>/REJECT/.psf-guard-manifest.json`
(one per archive root). Schema:

```jsonc
{
  "version": 1,
  "moves": [
    {
      "guid": "...",
      "image_id": 42,
      "moved_at": 1776470400,
      "original_path": "...",
      "archive_path": "...",
      "sidecar_files": ["img.wcs", "img.json"],
      "segment_name": "REJECT",
      "archive_depth": 1
    }
  ]
}
```

Appended to atomically (write to `.tmp`, rename). Used only for disaster
recovery if the DB is lost; the table is the authoritative source.

### 4.6 CLI surface

A new subcommand replaces the existing one (which becomes a deprecated
alias):

```
psf-guard move-rejects --db <slug> [--dry-run]
                       [--reject-segment NAME] [--reject-depth N]
                       [--sidecar-exts ".json,.txt"]
                       [--registry <path>]
                       [--project NAME] [--target NAME]
```

- `--db <slug>` — required. Looks up the entry in the shared registry.
- Project/target filters narrow scope (same as today).
- `--dry-run` prints the plan (source → destination, sidecars) without
  touching disk or the DB.
- `--registry <path>` overrides the default registry location (matches the
  server flag from B3 of the multi-DB work, for dev/test isolation).

The legacy `filter-rejected <db> <base_dir>` stays as a thin alias that
prints a deprecation warning, looks up the DB in the registry by canonical
path of the supplied `<db>`, and calls into the new code with default
arguments. Removed in a future cycle once the docs and any scripts catch up.

### 4.7 Restore command (implemented, A8)

```
psf-guard restore-rejects --db <slug> [--all]
                          [--image-id N] [--guid X]
                          [--dry-run] [--registry <path>] [--verbose]
```

Reads `psf_guard_archive` (LEFT JOIN to `acquiredimage` on `guid` for the
current grade), moves each eligible archived file plus sidecars back toward
`original_path`, deletes the row, and prunes emptied archive directories.

- **Default scope:** only rows whose current `gradingStatus` is no longer
  `Rejected` — i.e. files un-rejected in the UI, whether re-Accepted or set
  back to Pending (the `U` undo key). This is the everyday "I changed my
  mind, bring it back" flow and the reason the join exists.
- `--all` restores every archived row regardless of current grade.
- `--image-id N` / `--guid X` target a single row and restore it regardless
  of grade (an explicit, deliberate request).
- **Never overwrites.** If `original_path` (or a sidecar's original path) is
  occupied by a different file, the restored file lands beside it with a
  `.restored` suffix inserted before the extension (`img.fits` →
  `img.restored.fits`, then `.restored.1`, … on further collision).
- **Pruning.** After a successful restore the now-empty leaf archive dirs are
  removed up to and including the `REJECT` segment, stopping at the first
  non-empty directory. A `REJECT` dir that still holds the manifest (or other
  not-yet-restored files) is kept.
- Rows whose `archive_path` is missing on disk are reported (`missing_archive`
  counter) and left in place so the loss stays visible.
- `--dry-run` prints the plan without moving files or deleting rows.

### 4.8 Calibration frames

`move-rejects --calibration` moves the files of raw calibration frames kept
out by hand (**Keep out** on the calibration page, choice `exclude`). It
uses the same segment, depth and sidecar rules, from the image folder that
holds the frame. Frames kept out only by their grade stay where they are,
since a later grade can let them back in. A file outside every image folder
is listed and left alone, as is one whose archive path is taken.

Each move is a row in `psf_guard_calibration_archive` (frame uuid, time,
original and archive paths, segment, sidecars, database slug). The frame's
record follows its file: its `source_path` and `source_fingerprint` change,
and its measurement takes the new fingerprint. A rescan, archive folder
included, meets the frame it already knows and adds nothing. The frame
stays kept out, in the library.

`restore-rejects --calibration` brings back the files of frames no longer
kept out by hand, or every archived file with `--all`. It follows the
light rules: never overwrite, `.restored` beside an occupant, prune the
emptied archive folders. The code is `crates/guard/frames/src/commands/calibration_archive.rs`.

---

## 5. Implementation phases

Each phase ends in a green build (`cargo build && cargo test`) and a
mergeable commit.

### Phase A1 — Schema bootstrap + read helpers
- `crates/shared/psf-stacking/src/db.rs`: add `ensure_psf_guard_archive_table(&Connection)` that issues
  the `CREATE TABLE IF NOT EXISTS` + index. Called at start of any command
  that uses it.
- Read helper: `get_archive_record(guid_or_id) -> Option<ArchiveRecord>`.
- Schema-version check: `assert_target_scheduler_schema(>= 22)` reads
  `PRAGMA user_version`. Older DB → clear error with upgrade hint.
- Unit tests against an in-memory SQLite.

### Phase A2 — Per-DB registry field
- Extend `DbEntry` in `crates/guard/core/src/db_registry.rs` with optional `reject_archive`
  block. Default-construct when absent. Backwards-compatible: existing
  v2 configs load unchanged.
- Round-trip test (load → save → load).
- Update the Tauri settings types (`static/src/utils/tauri.ts`) so future
  settings UI can edit it. UI editor is *not* added in v1.

### Phase A3 — Destination computation
- Pure function `archive_path_for(image_dir, source_path, depth, segment)`
  in a new `crates/guard/frames/src/commands/reject_archive.rs`. No I/O.
- Property tests over realistic NINA path shapes; explicit unit tests
  for the depth-0 edge case and multi-`image_dir` independence.

### Phase A4 — Sidecar discovery
- `find_sidecars(primary_path, exts) -> Vec<PathBuf>`. Tested against a
  tempdir layout including non-matching siblings and calibration masters.

### Phase A5 — `move-rejects` command
- New `Commands::MoveRejects` clap variant + handler in `src/cli_main.rs`.
- Reuses existing `query_images` + `get_possible_paths` + `DirectoryTree`
  fallback for source-on-disk discovery.
- For each rejected row:
  1. Check `psf_guard_archive` — skip if already moved.
  2. Compute destination + sidecars.
  3. Print plan (dry-run exits here).
  4. `fs::create_dir_all` destination parent.
  5. `fs::rename` primary, then each sidecar.
  6. INSERT row into `psf_guard_archive`.
  7. Append entry to the REJECT-root manifest.
- Transactional behavior: if step 4 or 5 fails, rollback any moves already
  made for this image (move them back) before failing the run. The DB
  insert (step 6) is the commit point.

### Phase A6 — Deprecation notice on `filter-rejected`
- Print a one-time deprecation warning at the top of the command that
  points users at `move-rejects` for the out-of-tree archiving flow.
- Keep the old behavior working — the existing command also runs
  statistical analysis (`--stat-*` flags) that `move-rejects` doesn't
  duplicate, and silently redirecting would break workflows. Removal
  in a future cycle once the docs settle.
- Update README + CLAUDE.md with the new command and a migration note.

### Phase A7 — Integration test
- Synthesize a tiny SQLite (the test-fixture pattern from
  `tests/integration_sequence_analysis.rs::create_test_schema`) plus a
  tempdir with realistic NINA-style folder layout. Bump `user_version` to
  22 and populate a `guid` column.
- Spec: register 3 rejected images, run `move-rejects --dry-run`, assert
  the plan; run for real, assert files moved + sidecars moved + rows
  inserted + manifest written; re-run, assert no-op.

### Phase A8 (future) — `restore-rejects`
- Designed for in §4.7; not built in v1.

---

## 6. Open questions / deferred work

- **Multiple image_dirs configured for the same DB**: today each is
  scanned for the source file; archive lands relative to whichever dir
  the file was found under. Need to confirm this matches user
  expectation — if a file in dir B should always archive into dir A
  (preferred archive root), we need an explicit `archive_root` per DB
  rather than computing from `image_dir`.
- **Cross-DB archive search** (looking up "where was this file archived?"
  given just a filename): possible later via the `psf_guard_archive`
  table since `original_path` is recorded.
- **Restore command**: phase A8, after v1 ships and we have real moves
  in the wild.
- **Guid backfill**: if a user has a TS DB at `user_version >= 22` but
  the `guid` column was populated only for newly-acquired images
  (existing rows have NULL), we may need a backfill path. Need to
  check whether TS backfills on migration or only on INSERT going
  forward.
- **UI trigger**: not in v1, but eventually a "Move rejected files
  out-of-tree" button on each DB section in the merged Library would
  close the workflow loop. It needs an editor: files move only within an
  image folder, so `--allow-database-management` does not apply.

---

## 7. Task tracker

`[ ]` pending, `[~]` in progress, `[x]` done.

### Research
- [x] Verify safety of stamping `acquiredimage.metadata` (verdict: unsafe long-term; pivot to sibling table on `acquiredimage.guid`)

### Implementation
- [x] **A1** Schema bootstrap (`psf_guard_archive` table) + version check
- [x] **A2** Per-DB `reject_archive` registry field (additive)
- [x] **A3** `archive_path_for` pure function + tests
- [x] **A4** `find_sidecars` discovery + tests
- [x] **A5** `psf-guard move-rejects` CLI command (multi-DB-aware) with transactional move + DB row + manifest entry
- [x] **A6** Deprecation shim for `filter-rejected`
- [x] **A7** Integration test against a synthesized NINA-style tempdir
  (`tests/integration_reject_archive.rs`: move cases — dry-run, live move +
  sidecar discrimination + single manifest at REJECT root, idempotent
  re-run, legacy DB refusal; restore cases — default un-rejected-only,
  `--all` + dir pruning, never-overwrite suffix, dry-run, targeted-by-guid)
- [x] **A8** `psf-guard restore-rejects` command — default restores files no
  longer graded Rejected; `--all` / `--image-id` / `--guid` override the
  grade filter; never overwrites (`.restored[.N]` suffix beside an
  occupant); deletes the archive row and prunes emptied REJECT dirs
  (keeping a dir that still holds the manifest)

### Docs / follow-up
- [x] Update `README.md` (CLI section)
- [x] Update `CLAUDE.md` (Architecture / Multi-database support note)
- [ ] Watch upstream `tcpalmer/nina.plugin.targetscheduler` for any new
      writes to `acquiredImage.Metadata` (would invalidate the residual
      "metadata stamping is safe today" claim — we're not relying on it,
      but a regression there could affect anyone else who is)

### Deferred
- [ ] UI trigger (button on Library DB section)
- [ ] Cross-DB archive lookup helper
