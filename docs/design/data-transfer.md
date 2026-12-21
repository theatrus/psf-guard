# Data transfer, database merge, and remote sync

Status: local and remote merge, planning, grade, and image-upload paths are
implemented, including saved TS file connections and the N.I.N.A. Sync API.
Native one-off file handles remain follow-up work.

## Purpose

Native-schema follow-on (planned): the
[Director design](director.md#native-catalogs-and-target-scheduler-exchange)
allows PSF Guard-owned catalog schemas. Target Scheduler becomes an explicit
import and bidirectional sync connection in Settings/UI. The transfer rules in
this document remain compatibility requirements at that boundary, not a demand
that native catalogs mirror TS tables. The future adapter must report unsupported
data and preserve the published Sync API during migration. New imports create
owned TS-shaped working catalogs and retain the source as a file sync
connection. Native-schema migration remains separate.

PSF Guard needs one safe way to:

- import FITS folders into a catalog;
- merge one Target Scheduler database into another;
- send planning changes or reviewed grades to another database;
- do the same work through a remote PSF Guard server; and
- let a N.I.N.A. plugin provide the telescope-side endpoint.

The design must not require Syncthing, Dropbox, or another file copier to move
a live SQLite database. N.I.N.A. may write that file while an outside process
copies it, and a copied database gives neither side a useful conflict preview.

Original FITS files stay outside the database-bundle protocol. A transfer can
copy database rows and stored thumbnails, then report which image files resolve
on the destination. The remote intake endpoint handles FITS upload as a
separate action.

## Current state

The repository already has most of the local merge rules:

- FITS import scans headers and runs a dry preview before the UI offers Apply.
- Per-database remote FITS ingest is opt-in, authenticated, and imports one
  verified light frame through the same target-resolution path.
- `sync pull` merges scheduler structure and captures by stable GUID.
- Pull keeps a reviewed destination grade and only fills a Pending grade.
- `sync planning` sends projects, targets, templates, plans, and rule weights
  without changing capture history, plan progress, or grades.
- `sync grades` sends grading state and reject reasons by image GUID.
- The management API and Settings UI expose previewed merges, planning pushes
  and grade pushes.
- Owned catalogs retain a TS connection for automatic capture imports and
  conditional grade writeback, or receive captures through the Sync plugin.

The remaining pieces are:

- durable job history across server restarts;
- one-off native file selection without retaining a connection.

## Terms

**Catalog endpoint**
: A readable or writable source of catalog records. It can be a registered
  local SQLite database, a file selected in the desktop app, a remote PSF Guard
  server, or a N.I.N.A. plugin.

**Merge**
: A one-way copy into a destination. It inserts and updates rows under the
  rules below. Version 1 deletes destination rows in two cases only: a
  project the source catalog deleted, when nothing was captured for it in
  the destination (see [Deleted projects](#deleted-projects)), and an
  exposure template the source catalog deleted, when no exposure plan in
  the destination uses it (see [Deleted templates](#deleted-templates)).

**Preview**
: A frozen source snapshot, selected options, destination preconditions, and
  the exact changes an Apply would make.

**Apply**
: One transactional write of an approved preview. Apply is not a fresh sync
  request.

This is not a three-way merge. Target Scheduler rows do not carry enough edit
history to prove that both sides changed the same field since a common base.
Direction and data class therefore define which side wins.

## User operations

### Import FITS folders

Source: one or more local folders.

Destination: one local writable catalog.

The importer reads FITS headers, attaches frames to a confirmed existing
target when possible, and creates structure for the rest. Pixel quality work
is a separate background action and defaults off.

### Merge catalog

Source: any catalog endpoint.

Destination: any writable catalog endpoint.

Copies projects, targets, exposure templates, exposure plans, rule weights,
captures, and optional stored thumbnails. Thumbnails are opt-in on a merge
export (`include_thumbnails`); they dominate a catalog's size and most
round trips do not need them. Matching uses stable GUIDs.
Destination reviewed grades win. New captures retain the source grade. Plan
`acquired` counts copy from the source; `accepted` counts are recomputed
from the merged grades, because local decisions can differ from the
source's counter.

### Send planning

Source planning fields win. The destination keeps capture history, plan
`acquired` and `accepted` counts, images, grades, and reject reasons.

Send planning carries only the exposure templates the sent plans use, and
so does the planning export, which the N.I.N.A. Sync plugin's **Pull
planning** and a PSF Guard peer receive. N.I.N.A. lists every template a
profile has, and the destination may be a rig's own Target Scheduler
database, so a template a catalog made for imported frames would only add
clutter there. A merge carries every template, so Planning can offer each
one.

### Send grades

Only `gradingStatus` and `rejectreason` change on images, and the
destination's `exposureplan.accepted` counters are recomputed from the
resulting grades so the scheduler plans against them. Images match by
stable GUID.
The source wins. The UI defaults to reviewed grades only, so a Pending source
row cannot erase a telescope decision by accident. Project, target, and grade
filters remain available.

## Merge rules

| Data | Match | Default rule |
| --- | --- | --- |
| Project, target, template, plan | Stable GUID | Directional source wins |
| Exposure template whose GUID the destination lacks, when the destination has a template in the same profile that is identical in every other column (profile, name and filter without case or surrounding spaces; a camera default written as `NULL` or below zero alike) | That template, the lowest `Id` first | Update it in place; it takes the source's GUID, so later syncs match it by GUID. One whose GUID another sent row has, or that an earlier row took, is only mapped to. A template that differs in any setting is never rewritten: the row is inserted |
| Destination templates that repeat one another: one profile, identical in every column but `Id` and `guid` | One whose GUID the sync sends, then the one most plans use, then the lowest `Id` | Merged before the sync: the copies' plans move to it and the copies are deleted (`exposuretemplate.deleted` counts them). Import and activation merge them the same way; activation keeps a copy with a Director library template's GUID |
| Rule weight | Project GUID plus name | Directional source wins |
| Captured image | Stable GUID | Insert or update capture fields |
| Captured image whose GUID the source has never seen, when the destination already holds a row it minted itself (import or upload) for the same target, file name, and capture time within 2 s | That row | Update it in place; it takes the source GUID and capture fields, keeps a reviewed grade |
| Captured image whose GUID the source has never seen, when no row in its target matches but exactly one row PSF Guard minted (its metadata has no `GuidingRMS`, which only N.I.N.A. writes) in any target has the same file name, exposure and filter, and a capture time within 2 s | That row | Update it in place as above; it also moves to the source's project, target and exposure plan. The plan it left, when the source did not send it, counts one frame fewer. In a catalog with PSF Guard tables, `psf_guard_merged_light` records the old GUID and target, so a peer's copy of the old row stays out and **Merge imported copies** can delete the project left empty. A merge of a catalog that imported the capture folder with one that has Target Scheduler's records of it puts the frames in different targets. Two such rows, or a row N.I.N.A. recorded, are left alone and the row is inserted |
| Captured image whose GUID the source has never seen, when the destination catalogued the same frame from its calibrated copy (no raw frame yet) on the same target, with matching capture time, exposure and filter | That row | Update it in place; it takes the source GUID and the raw file name, keeps a reviewed grade, and its calibrated record stops being the light's own file |
| Calibrated or registered copy record (`psf_guard_frame_derivative`) | `derivative_uuid`; its light by image GUID | Insert or update; skip a record whose light did not come across, or whose light already has its own record of that kind |
| Flat group split or join by hand (`psf_guard_flat_group_override`) | First flat UUID of the session the edge comes before; skipped when the destination lacks that flat | Newer `chosen_at` wins, a reset included |
| A light's flat side or group by hand (`psf_guard_flat_light_choice`) | Image GUID plus change key; skipped when the destination lacks the light | Newer `chosen_at` wins, a reset included |
| Existing reviewed grade during merge | Image GUID | Destination wins |
| Existing Pending grade during merge | Image GUID | Fill from source |
| Explicit grade push | Image GUID | Source grade and reason win |
| Destination-only row | None | Keep, except a project the source catalog deleted (its GUID in the source's `psf_guard_removed_project`, not allowed back) with no frames and no restorable removed rejects in the destination: delete it, with its targets and exposure plans |
| Destination project the source deleted, with frames in the destination | Project GUID | Keep and report how many exposures it has |
| Destination template the source deleted (its GUID in the source's `psf_guard_removed_template`, and no source template has it) | Template GUID | Delete it when no destination exposure plan uses it, after the sync writes the plans; otherwise keep it and report how many plans use it. A PSF Guard catalog records the deletion |
| Source template this catalog deleted | Template GUID | Leave it out, unless a plan the sync sends uses it: then insert it and drop the deletion record |
| Duplicate or empty GUID | None | Skip and report |
| Non-null parent that cannot map | Parent GUID | Skip and report |
| Same-looking object with another GUID | Name and coordinates | Warn; never auto-merge |

The preview can offer an explicit target mapping for likely duplicates in a
later phase. Name or coordinate similarity must never silently replace GUID
identity.

## Interface

Add a full Data Transfer page reached from Settings. Do not add another item to
the already busy image toolbar.

```
Data Transfer

[ Import FITS folders ] [ Merge catalogs ] [ Send changes ]

Source                               Destination
[ Local / Remote ]  Review copy  -> [ Local / Remote ]  Telescope

Data
[x] Projects and targets       [x] Captures
[x] Plans and templates        [ ] Stored thumbnails
[ ] Reviewed grades

Scope
[ All projects ] [ Optional target ] [ Optional grade ]

                                      [ Preview changes ]
```

Before a preview, the page has no Apply action. The preview page contains:

- source, destination, direction, snapshot time, and expiry;
- inserted, updated, unchanged, and skipped counts per data class;
- grade transitions;
- detailed row changes;
- duplicate GUID, schema, and missing-parent warnings;
- likely duplicate targets that need a mapping choice;
- stored-thumbnail bytes;
- resolved and missing image-file counts; and
- a clear note that original FITS files are not transferred.

Only a valid preview shows **Apply this preview**.

The page also shows recent and running jobs. Reloading the page must recover
their state.

### Local files

The desktop app can choose a source or destination SQLite file with a native
picker. The backend opens a source read-only and an existing destination
read-write. A selected file does not need to remain in the normal catalog
registry.

Browser mode can use registered local catalogs and saved TS connections.
Only database-management setup accepts a server filesystem path. Transfer
requests select saved endpoint IDs and never accept an arbitrary path.

Imported TS files are saved connections, addressed as `ts:<catalog-slug>` in
`peer_db_id`; they are not Library catalogs. Connection setup requires database
management, and normal sync requests select the stored endpoint rather than
supplying a filesystem path. Startup, file-change and scheduled jobs import
capture arrivals without overwriting local planning. Automatic grade writeback
uses saved baselines, conditional TS updates and a durable pending record to
recover an interrupted acknowledgement. Explicit planning and grade transfers
retain Preview and Apply. Director activation uses the same planning merge,
frozen source snapshots and destination guard for its retained TS connection.
Its source is restricted to the activated project and referenced templates;
TS-owned fields remain unchanged. The activation records an approved delivery
before writing TS, so retries use that frozen source and existing file-sync
triggers. Activation previews are private immutable records: ordinary Sync and
plugin preview endpoints cannot refresh or consume them. Their destination
guard covers the affected project, its descendants, referenced templates and
matching source GUIDs elsewhere in TS, excluding acquisition counts. It is
checked inside the TS write transaction. Independent projects do not invalidate
each other; shared-template edits still require review. Grade conflicts do not
block approved planning, while cancellation, shutdown and connection changes
stop later sends. A stale or expired approval requires another activation
preview.

Setup can instead import a standalone catalog copy, retaining all embedded
PSF Guard tables without a TS connection. An optional advanced destination is
a new absolute file path; atomic publication refuses to overwrite a file.

### Remote peers

Settings stores a peer name, HTTPS base URL, server-held credential, allowed
remote catalog, optional path mappings, and granted capabilities. The browser
never receives the credential.

The connection test shows:

- peer and protocol version;
- remote product and Target Scheduler schema versions;
- readable and writable catalogs allowed by the credential;
- read, merge, planning-write, and grade-write capabilities; and
- the last successful connection and sync.

## Preview and apply

The local API now records each dry run under an opaque preview ID and Apply
accepts only that ID. Preview takes an online SQLite snapshot of the source.
Apply reads that snapshot, takes the destination write lock, and checks the
destination fingerprint in the same transaction as the write. Source edits
wait for the next transfer; destination edits return `409 Conflict`.
Preview IDs are one-use, and guarded applies run one at a time so two requests
cannot both pass the same precondition check.

Complete the model in phases:

1. Read the source into an immutable, versioned transfer bundle.
2. Plan that bundle against the destination without writing destination rows.
3. Save the bundle, options, summary, detailed changes, and destination
   preconditions under an opaque preview ID.
4. Return the preview ID and expiry to the UI.
5. Apply only by preview ID.
6. Recheck destination preconditions under the destination write lock.
7. Return `409 preview_stale` if relevant destination rows changed.
8. Back up the destination, apply in one transaction, and save an audit result.

If the source changes after preview, Apply still uses the frozen source bundle.
Those later source changes arrive in the next transfer. If the destination
changes, the preview becomes stale because its conflict results may no longer
hold.

Previews and jobs live below the server cache, not only in React state. The
default preview lifetime is 30 minutes. Completed job records can persist
longer with a bounded count and size.

## Local API

The UI talks only to its local PSF Guard server.

```
GET    /api/data-transfer/capabilities
GET    /api/data-transfer/endpoints
POST   /api/data-transfer/previews
GET    /api/data-transfer/previews/{preview_id}
DELETE /api/data-transfer/previews/{preview_id}
POST   /api/data-transfer/previews/{preview_id}/apply
GET    /api/data-transfer/jobs
GET    /api/data-transfer/jobs/{job_id}
```

`POST /previews` accepts endpoint references, an operation, data selection,
and filters. It never accepts `apply=true`. Apply has its own endpoint and
requires the opaque preview ID.

The current guarded local routes are:

```
POST /api/databases/{id}/sync/preview
POST /api/databases/{id}/sync/previews/{preview_id}/apply
```

The existing `/api/databases/{id}/sync` endpoint remains during migration.
Omitting `dry_run` means preview, never Apply. New UI code uses only the
guarded routes.

## Remote protocol

The coordinator uses a versioned protocol rather than copying SQLite:

```
GET  /api/sync/v1/capabilities
POST /api/sync/v1/exports
GET  /api/sync/v1/exports/{export_id}
POST /api/sync/v1/previews
GET  /api/sync/v1/previews/{preview_id}
POST /api/sync/v1/previews/{preview_id}/apply
POST /api/sync/v1/previews/{preview_id}/refresh
GET  /api/sync/v1/jobs/{job_id}
POST /api/sync/v1/sequence-status
```

Clients send `Prefer: respond-async` when a preview may outlive an HTTP proxy
timeout. The server returns `202 Accepted` with a job ID, builds the preview in
the background, and exposes the eventual preview or failure through the job
route. Omitting the preference keeps the original synchronous response for
older clients. Retrying the same `Idempotency-Key` returns the existing job
instead of building a second preview.

For a pull, the coordinator requests a bundle from the remote source and plans
and applies it locally. For a push, it creates a local bundle and sends it to
the remote destination, which owns preview and Apply.

The bundle is compressed and contains:

- protocol and producer versions;
- source catalog identity and Target Scheduler schema facts;
- operation and filters;
- table schemas needed to preserve shared columns;
- rows keyed by stable GUID;
- optional stored-thumbnail chunks;
- source snapshot metadata; and
- an optional payload digest.

The protocol sets compressed and expanded size limits, row limits, timeouts,
and a bounded thumbnail budget. It rejects unknown required features rather
than guessing.

The digest is a courtesy checksum, not a credential. It carries no key, so it
says nothing about who built the bundle; the bearer token does that, and TLS
already covers truncation. The receiver therefore accepts a bundle whose
digest is absent or stale. Enforcing it would pin one canonical JSON encoding,
and reordering a single field would then reject every plugin already shipped.

A client that wants an integrity check on a pulled export must not
re-serialize the bundle and compare against `payload_sha256` — that check
only passes when the client reproduces the server's JSON writer byte for
byte, so it fails between implementations by construction. Instead, the
export endpoints stamp `X-Content-SHA256` on the response: the SHA-256 of
the exact body bytes sent. Hash the raw body before parsing and compare.
This mirrors the upload path, where the client sends the same header over
the raw image bytes.

A bundle must carry the tables its operation acts on — `project`, `target`,
and `acquiredimage` for grades, `project`/`target`/`exposureplan` for planning,
and both sets for a merge. Other tables in the operation's set may be omitted;
the receiver creates them empty from its own schema, and the merge finds
nothing to do. The current receiver accepts up to 512 MiB and one million rows
per bundle, and bounds the exports it builds by the same row limit.

A grade push carries `project` and `target` even though it writes neither,
because the receiver reads its source rows through the scheduler's own
project/target join. A bundle of bare `acquiredimage` rows is not a Target
Scheduler database and the read fails outright.

Each database opts into this protocol on its own. Holding a valid key is not
enough: the operator turns on **Scheduler sync** for that database (pairing
turns it on too), separately from **Image uploads**.

### Calibrated copy records

`frame_derivatives_v1` advertises that a peer reads and writes the pairing
records of [calibrated subs](calibrated-subs.md). A merge bundle carries
`psf_guard_frame_derivative` only when the receiver can read it: a client
sends it on a push only to a server that advertises the capability, and asks
for it on an export with `include_frame_derivatives`. An older peer rejects
a bundle carrying a table it does not know, so neither side sends one
unasked. A bundle without the table leaves the receiver's records alone.

### Plugin version and capabilities

The Sync plugin sends `X-PSF-Guard-Plugin-Version` (its release version, for
logs) and `X-PSF-Guard-Plugin-Capabilities` (a comma-separated list) with every
request. The server keys behavior on the list, never on the version, since a
local plugin build reports `0.1.0.0`. A request without the header comes from a
plugin older than it. The server's own version and list come back from
`GET /api/sync/v1/capabilities` as `product_version` and `capabilities`.

`waiting_profile_v1`, in both lists, covers rows on PSF Guard's waiting
profile (`00000000-0000-4000-8000-505346475244`). A plugin that lists it gets
planning and merge exports as stored and writes the rows into the profile it
runs in. For any other client, the export gives those rows the profile the
plugin last reported with its star-detection settings, else the bundle's only
other profile, and is sealed again. When neither is known, the rows go out
unchanged and the server logs a warning.

The server code for these rules is in `src/server/rig_plugins.rs`. The same
module records each paired client's last authenticated request, with the
version and capabilities it sent, in `sync-plugin-contacts.json` below the
cache folder. Settings shows that record beside each paired client and points
out a client whose plugin cannot place new projects. Losing the file loses
only this record.

### Deleted projects

`project_tombstones_v1` advertises that a peer reads the projects a catalog
deleted. Merge and planning bundles may carry the
`psf_guard_removed_project` table with these columns, one row for each
deletion whose GUID is a valid UUID, standing or allowed back:

| Column | Type | Meaning |
| --- | --- | --- |
| `project_guid` | TEXT | The project's GUID, a UUID |
| `name` | TEXT | The project's name, for change lines |
| `removed_at` | INTEGER | When the catalog deleted it, Unix seconds |
| `allowed_back_at` | INTEGER or NULL | When the catalog allowed it back; NULL while the deletion stands |

A reader must tolerate more columns.

- **Exports.** `POST /api/sync/v1/exports` takes
  `include_project_tombstones` (bool, default false). The export includes
  the table for `merge` and `push_planning` only when it is true; a
  `push_grades` export never does. An older client never sets the field,
  so the bundles it receives do not change.
- **Pushes.** A PSF Guard client sends the table on a merge or planning
  push only to a server that advertises the capability. An older server
  refuses a bundle with a table it does not know, so it never receives one.
- **Receiving.** A server accepts the table in merge and planning bundles
  and refuses it in a grade push. Accepting it is safe for both: the
  receiver deletes only projects with nothing captured in its catalog, and
  a preview shows each deletion before Apply. A bundle without the table
  deletes nothing, so older clients see no change.
- **Allow again.** A standing deletion is not applied where the receiver
  allowed the project back after `removed_at`. A deletion allowed back
  allows back the receiver's standing deletions of the GUID that a sync
  recorded and dated before `allowed_back_at`; a deletion a person made on
  the receiver stands until Allow again there. A receiver dates a deletion
  it records with the sender's `removed_at`, so all catalogs compare the
  same date. See
  [Allowing a project back](project-removal.md#allowing-a-project-back).

A merge or planning push into a PSF Guard catalog records each deletion as
a tombstone there, so a later sync from a rig does not bring the project
back, and Planning forgets the project after the commit. A planning push
into a Target Scheduler file (a `ts:` connection or Director file delivery)
deletes only the rows.

A pull from a peer previews one export and applies another, fetched when
the apply runs. So that Apply changes no more than the preview showed, the
dry run returns `deleted_projects`, the GUIDs it would delete, and the
apply request sends them back as `previewed_deletions`. The apply deletes
only those; a project the peer deleted after the preview stays, with a
change line, until the next preview lists it.

### Deleted templates

`template_tombstones_v1` advertises that a peer reads the exposure
templates a catalog deleted. A person deletes a template that no exposure
plan uses in **Rig setup › Target Scheduler templates**
(`DELETE /api/db/{db_id}/exposure-templates/{id}`). PSF Guard records the
deletion in `psf_guard_removed_template` when the template has a UUID
GUID; a template without one is deleted only in that catalog. Merge and
planning bundles may carry the table with these columns, one row for each
deletion:

| Column | Type | Meaning |
| --- | --- | --- |
| `template_guid` | TEXT | The template's GUID, a UUID |
| `name` | TEXT | The template's name, for change lines |
| `removed_at` | INTEGER | When the catalog deleted it, Unix seconds |

A reader must tolerate more columns.

- **Exports.** `POST /api/sync/v1/exports` takes
  `include_template_tombstones` (bool, default false), on the same terms
  as `include_project_tombstones`.
- **Pushes.** A PSF Guard client sends the table on a merge or planning
  push only to a server that advertises the capability.
- **Receiving.** After the bundle's exposure plans are written, the
  receiver deletes its template with each GUID, unless the bundle has a
  live template with that GUID or an exposure plan in the receiver uses
  it. Two templates with one GUID are left alone. A PSF Guard catalog
  records each deletion, dated with the sender's `removed_at`; a Target
  Scheduler database only loses the row. A peer pull's dry run lists the
  GUIDs in `deleted_templates`, and the apply sends them back in
  `previewed_deletions` with the projects.
- **Leaving out.** A catalog leaves out a source template it deleted, so
  the rig's next push does not bring it back. A copy under another GUID
  whose settings match the deleted template
  (`template_repeats::identical_template_key`, stored as the record's
  `settings_key`) is left out too, and the record takes that GUID, so the
  next export reaches the copy. When a plan the sync sends uses that
  template, the template comes back and the deletion record goes, since
  the plan cannot arrive without it.
- **Project filters.** Templates belong to no project, so a sync limited
  to some projects applies no template deletions. A full sync applies
  them.
- **Dates.** A record without `removed_at` is dated when it arrives.

The N.I.N.A. Sync plugin asks for the table when the server advertises
the capability, and applies it to Target Scheduler at **Pull planning**
under the receiving rules.

### Star detection settings

`star_detection_profile_v1` advertises the plugin's report of the N.I.N.A.
profile it captures with, which the quality scan uses to measure stars as that
profile did (see [quality screening](../SCREENING.md#nina-profiles)):

```
POST /api/sync/v1/star-detection/profile
```

The body carries `protocol_version: 1`, the paired `catalog_id`, `profile_id`
(the profile GUID), `profile_name`, `captured_at` (UTC), `nina_version`,
`hocus_focus_version` (the Hocus Focus assembly version, or null) and
`settings`: the star detector selection, star sensitivity, noise reduction,
autostretch, autofocus crop ratios and brightest-star count, focal length,
pixel size, and Hocus Focus's stored options by their own names
(`ProfileSettings` in `crates/guard/quality/src/star_detection/nina_profile.rs`). Unknown fields
and Hocus Focus options PSF Guard does not read are refused with 400.

The server stores the snapshot as the profile's record from `captured_at` on,
unless the record already in effect then has the same settings; the
response's `stored` says which. The Director plugin sends the same body,
without `catalog_id`, to `POST /api/director/v1/rigs/{rig_id}/star-detection-settings`.
Both write one store, so a rig running both plugins records each change once.
Records are process-global in the registry, not per catalog: a profile GUID
identifies the same N.I.N.A. profile whichever catalog its frames reach.

### Sequence status

`sequence_status_v1` advertises the plugin's report of what N.I.N.A.'s
Advanced Sequencer is doing, for the Live page:

```
POST /api/sync/v1/sequence-status
```

The body carries `session_id` (a UUID, new for each sequence run),
`reported_at_ms` (plugin clock), `running`, optional `fresh_for_ms` (15 s to
10 min, default 45 s), `operation` (the running instructions' paths, as the
Director plugin builds them), `activity` and `recent`. `activity` describes
the most specific running instruction: `kind` (`exposing`, `autofocus`,
`dithering`, `meridian_flip`, `mount_slew`, `mount_center`, `plate_solve`,
`camera_cooling`, `camera_warming`, `time_wait`, `astronomical_wait`,
`safety_wait`, `condition_wait`, `manual_wait`, `guiding`, or another the
page shows as an instruction), and optional `name`, `started_ms`, `until_ms`,
`target_name`, `filter`, `exposure_seconds`, `completed`, `total` and
`target_temperature_c`. `recent` holds optional `image_saved_ms`, `dither_ms`,
`autofocus_ms` and `meridian_flip_ms`. Unknown fields are ignored; text is
trimmed of control characters and cut to 200 characters. Nothing carries
coordinates, wait conditions or file paths.

The server keeps the newest report per database in memory. A report read
before the stored one, by `reported_at_ms`, is answered `accepted: false`
whatever its session, so a late retry from a finished run never replaces the
current one; once the stored report is stale, any report replaces it. Reports
go stale after `fresh_for_ms` and are lost on restart. Accepted reports are
not written to the audit log. Refusals are, at most once every ten minutes
per database, because a plugin whose key was revoked keeps reporting. A
plugin sends reports only to a server that lists the capability, so an older
server never receives one.

The Live page also shows what each database's Sync clients last did. The
audit log keeps the newest entry of each kind of action (action and
operation) per database in memory and saves it to `remote-sync-latest.json`
beside the log, so a restart keeps it however many polls fill the log. Without
that file, as on the first start after an upgrade, the server reads the end
of the log instead. Image uploads to `/api/db/{id}/images/upload` with a valid
key are now logged as `image_upload`, with the file name, frame kind, size and
whether the file was already present; a failed upload is logged as a server
error without its message, which can include server folders. An upload with a
valid key also counts as the client's contact.

### Director flat coverage

`POST /api/director/v1/rigs/{rig_id}/calibration` uses the paired Director token
and exact `X-PSF-Director-Profile`. The request includes `protocol_version: 1`,
`coordinator_instance_id`, `catalog_id`, up to 1000 `records`, and up to 1000
`acknowledgements` using the flat-history types below. Director records use
`flats_type: "Director panel"`, the paired profile ID, and a null target GUID.
The server chooses the profile UUID as the origin within the paired catalog;
the client cannot select another origin. Re-pairing the same profile preserves
that origin.

The response echoes the instance, catalog, rig, profile and origin. It returns
camera `configuration`, active-plan `recipes` (including completed light goals),
`received` and `acknowledged` counts, pending `decisions`, and `retired` decisions
for replayed coverage already voided and acknowledged. The client verifies the
identity and camera capabilities before applying responses. Retired decisions
also invalidate coverage restored from a local backup without requiring another
acknowledgement. This response grants no observing assignment or movement permit.

Director persists each confirmed flat save, applies invalidation and its pending
acknowledgement atomically, and gives replacement batches new IDs. It retries
after failed requests and never deletes image files. The existing operator
flat-history list and invalidation endpoints serve both clients.

### Scheduler flat coverage

`flat_history_v1` advertises a separate typed exchange for the NINA plugin.
Native `flathistory` has no GUID and is deliberately not added to merge or
grade bundles. These bearer-authenticated endpoints require the paired
catalog's existing scheduler-sync grant:

```
POST /api/sync/v1/flat-history/snapshot
POST /api/sync/v1/flat-history/pending
POST /api/sync/v1/flat-history/acknowledge
```

Every request carries `protocol_version: 1`, `catalog_id`, and the plugin's
persistent per-source-database `origin_id` UUID. Every response echoes the
catalog and origin, which the plugin checks before applying local changes.
Snapshots add `source_name` and up to 1000 typed `records`. Each record carries
`source_row_id`, `fingerprint`, resolved `target_guid` (null only for profile
coverage), `target_name`, `profile_id`, exact native session/capture timestamps,
`light_session_id`, flats type, filter, and acquisition settings. The SHA-256
fingerprint is computed and checked by the plugin over every native row value,
schema metadata, and resolved target GUID. The server treats it as opaque; it
does not try to reproduce another implementation's JSON serialization.

PSF-owned `psf_guard_scheduler_flat_history` records bind origin, row ID, and
fingerprint to a server UUID. Replayed snapshots update display metadata but
cannot clear invalidations; a replay whose other metadata differs is refused
as a reused fingerprint, with rotation and ROI compared within a small
relative tolerance because JSON float parsing may move them by a few ULPs. A new row generation can supersede an undecided
record, never a pending or acknowledged decision. Missing snapshot rows have
no meaning: a chunk or target-scoped snapshot is not a deletion request.

`GET /api/db/{id}/flat-history` supports `limit`, `offset`, `state`, and literal
substring `q` filters. It performs no schema writes. The editor-only
`POST /api/db/{id}/flat-history/invalidate` accepts
explicit `record_ids` and a nonempty `reason`, atomically marking recorded
coverage pending. This is a reviewed coverage operation, not image grading.

The plugin requests pending decisions, optionally restricted to an exact target
GUID, and applies them in batches of at most 1000. Local deletion requires an
unchanged row fingerprint and target identity inside a short transaction.
Acknowledgements carry the full decision identity and `removed`, `absent`, or
`conflict`. Compatible removed/absent retries retain the first audit result;
changed coverage is never deleted. See [calibration libraries](../CALIBRATION_LIBRARY.md#scheduler-flat-coverage)
for scheduler timing, duplicate coverage, and recapture eligibility.

### Speaking the protocol, not only answering it

`server/remote_sync.rs` answers `/api/sync/v1`; `server/sync_client.rs` speaks it.
Without both, a PSF Guard could only ever be the far end of somebody else's
sync — which left the two-instance arrangement this design is for unreachable
except through a script.

The client is one type over `reqwest`, and the directions sit on top of it in
`server/sync_client/remote.rs`:

- **Pull**: fetch a bundle from the peer, stage it as a throwaway SQLite
  source, and hand it to the same merge engine a local `sync pull` runs. The
  write is local, so the preview is too.
- **Push**: build a bundle from the local database, send it for review, and
  apply the preview ID the peer returns. Nothing is written there until an apply
  sends that ID, and a peer whose catalog moved under the preview refuses.

Two surfaces drive it. `psf-guard sync remote` for a terminal or a cron job,
and `POST /api/databases/{id}/sync/remote` for the Settings panel, which reads
its peers from `/api/peers`. Peers live in the registry beside the databases:
name, base URL, key, optional catalog. Unlike an incoming key, which is stored
as a digest because the server only needs to check it, an outgoing key must be
presented on every request and is therefore kept in the clear — the registry
file is a credential store, and the API never returns a key to a browser.

### Granting access without a Settings panel

The desktop app has Settings; a server run from the command line does not, and
the route Settings uses is gated behind `--allow-database-management` — far too
large a grant to demand for this, since it also lets a network caller name
server filesystem paths. A headless deployment therefore takes both grants from
`[[remote_sync]]` and `[[remote_upload]]` blocks in its `--config` file, each
giving a registry slug and a key (inline, or `token_file` for systemd
credentials and Docker secrets).

An upload block may set `placement = "target_tree"` and a validated
`directory_template` such as `%YEAR%/%TARGET%/%NIGHT%/%TYPE%`. The basename is
always appended by the server; clients cannot select a path. Available tokens
are `%PROJECT%`, `%TARGET%`, `%DATE%`, `%NIGHT%`, `%YEAR%`, `%TYPE%`, `%FILTER%`,
`%TELESCOPE%`, `%CAMERA%`, `%EXPOSURE%`, and `%GAIN%`. `%NIGHT%` follows N.I.N.A.'s
observing-night convention: `DATE-LOC` minus 12 hours. Omitting placement keeps
the compatibility `flat` layout.

The desktop Settings flow scans catalog-linked files below the selected receive
root when `target_tree` is first saved or a rescan is asked for. It persists a
uniquely dominant pattern and shows how many catalog files supported it. A date
inside a folder name (`NIGHT_2025-12-14`) becomes its token (`NIGHT_%NIGHT%`);
a pattern that still carries a literal date is refused, since it would file
every upload under one night. Empty or mixed catalogs keep the selected preset,
so placement never requires a filesystem scan during an image upload. Choosing
a preset or custom layout in Settings replaces a catalog match rather than
becoming its fallback, and a scan in the same save cannot override it unless
the person also asked for a rescan, the later wish; the save says which it
means with `directory_template_source`, sent only for a layout the person
touched. In catalog mode the save sends no template. A registry that still
holds a 0.9.2 match with a fixed date is returned to its fallback, and saved,
when it is loaded. Headless servers have no Settings scanner and use their explicit
`directory_template` (or the legacy target/type/filter default).

They apply to the in-memory database list at startup and are never written back
to the registry, so the config file stays the whole account of what a
deployment allows and rotating a key is a restart. A database has one key,
whichever grants it holds; two blocks giving it different keys are refused
rather than letting the later one silently disable the earlier. So is a block
for a database that is not registered — the alternative is a server that
answers every remote request with 403 and cannot say why.

### Keeping a preview across a refusal

Apply claims a preview once, so no two callers can apply the same one. But an
apply that refuses — the destination moved under the preview — or that breaks
on a locked file has written nothing, and its uploaded source data is still
good. The receiver therefore puts the preview back rather than dropping it.

The client's way forward is `POST .../refresh`: it re-runs the same stored
source against the destination as it now stands, keeps the preview ID, and
returns a fresh summary to review. Only a successful apply consumes the
preview. Without this, a stale destination would cost a remote client a
re-upload of the whole bundle.

### Audit log

Every remote action lands in `remote-sync-audit.jsonl` under the cache root,
one JSON object per line: when, which catalog, which action, which operation,
the outcome, and the row counts. Refusals are recorded too, including ones
with no catalog, because a run of rejected applies is what a stolen
token looks like from the server side. Entries carry no token, no filesystem
path, and no row contents. The file rolls at 8 MiB, keeping one previous
generation.

## N.I.N.A. plugin

A N.I.N.A. plugin can implement the remote protocol at the telescope without
exposing the SQLite file.

The plugin can:

- read a consistent Target Scheduler snapshot;
- expose schema and capability facts;
- export planning and capture history;
- preview and transactionally apply planning or grade changes;
- report new captures;
- expose configured image-history roots or manifests; and
- notify PSF Guard after a capture changes the catalog.

The first plugin release should remain manual and preview-first. Automatic
background sync can follow after the audit trail and conflict behavior have
real use.

### Remote image ingest

Image transfer is independent of Target Scheduler catalog sync. A capture
client can post a light or calibration frame directly to one opted-in PSF
Guard database:

```http
POST /api/db/{db_id}/images/upload
Authorization: Bearer <per-database-remote-api-key>
X-PSF-Guard-Database-ID: <db_id>
X-Content-SHA256: <64 lowercase hexadecimal characters>
Content-Type: multipart/form-data

image=@capture.fits
```

The database settings select one of that database's registered image roots as
the receive directory and a placement policy. **All in the receive folder**
keeps the compatibility layout with every upload at that root. **Folders like the
database's** uses the layout detected from the database's paths, or a preset
such as PSF Guard's standard tree: `<target>/LIGHT/<filter>` for lights,
`<target>/FLAT/<filter>` for flats, and top-level `BIAS`, `DARK`, or `DARKFLAT`
folders for the other calibration kinds. A light with no resolvable catalog
target or `OBJECT` header uses the importer's `Unknown Target`; a flat with no
`OBJECT` uses `Unsorted`. All segments come from catalog rows or verified
headers and are sanitized by the server. The upload client never supplies a
path.

For light frames, PSF Guard records the accepted local path and SHA-256 against
the acquired-image identity in a PSF Guard-owned table. Identical retries keep
using that registered file even if Target Scheduler later changes `FileName`,
the target is renamed, the parent tree is deleted, or the selected receive root
or layout changes. A database without acquired-image GUIDs also records a
capture-row fingerprint so reuse of an integer row ID cannot inherit an old
upload. Calibration uploads have separate provenance keyed by frame UUID with
the accepted path and SHA-256. A missing calibration file is restored only
when the retry matches that digest; different bytes return `409 Conflict`
rather than silently reusing its UUID. Older flat uploads are discovered
across the database's registered image roots and backfilled on their next
retry.

The server requires the URL slug and echoed database ID to agree,
authenticates with the selected database's salted token hash, streams at most
512 MiB to a sibling temporary file, verifies SHA-256 and the frame headers,
and publishes without overwriting an existing basename. The filename must
carry a frame extension: `.fits`, `.fit`, `.fts`, or `.xisf`.

For a light, the normal one-frame importer resolves an existing target by
object name or coordinates and reuses its exposure plan. If no target matches,
it builds the project, target, template, and plan from FITS headers. A bias,
dark, dark-flat, or flat instead enters PSF Guard's calibration library and
never creates a Target Scheduler `acquiredimage` row. This path therefore works
with an existing Target Scheduler catalog and with a fresh PSF Guard catalog
whose user never installed Target Scheduler.

When scheduler sync creates the light row before its file arrives, capture
time and filter normally establish the association. If either header is
missing, the unique basename must also resolve by `OBJECT` or coordinates to
that row's target. A supplied time, filter, object, or coordinate that resolves
elsewhere remains a conflict.

A light that a project deletion in this catalog took out (same file name
and a capture time within 2 s; without both times it imports) is refused
with
`410 Gone` and an error message, in the standard error envelope, that
names the project and explains how to allow it back. A light removed from
the catalog as a reject is refused with `410 Gone` and its own message,
which explains how to restore it. A client must not retry a 410. A frame
that only shares a removed frame's file name imports as usual.

Identical retries are idempotent. The response returns the resolved database,
frame kind, and either the project, target, and image IDs for a light or the
calibration frame and rig UUIDs. If scheduler sync registered a unique light
row first, the upload attaches the file to that row without importing a
duplicate. An ambiguous registered basename or an existing receive file with
different content returns `409 Conflict`.

Before publish, PSF Guard creates only server-derived directories below a
registered image root, rejects symlinks and Windows junctions in the parent
tree, and canonicalizes the parent again immediately before writing. Cleanup
after a failed import repeats the containment check and removes only the file
whose SHA-256 matches the upload.

### Files copied after scheduler sync

Scheduler metadata may arrive before an external copy puts the corresponding
frame below one of the database's image roots. File lookup checks the usual
target/date layout first, then safe suffixes of the remote `FileName` below
each configured root, flattened copies at the root, and filenames already in
the directory cache. A suffix is never allowed to escape its root. PSF Guard
reads candidate headers and requires a matching filter and `DATE-OBS` within
two seconds of metadata `ExposureStartTime` (or `acquireddate` when the metadata
omitted it). It treats more than one matching file as a terminal ambiguity
instead of showing or grading an arbitrary frame of the same name.

After a successful remote merge, newly inserted captures and captures whose
file-discovery identity changed get a ten-minute arrival window. Status requests
probe cached candidates after one, two, then five seconds without starting a
directory scan. A large merge seeds navigation for every changed project and
target but tracks only the newest 4096 captures for this automatic wait. Preview
and detail requests require two unchanged observations of path, size, and
modification time before decoding a tracked source. Preview generation also
checks that fingerprint again before publishing its artifact. A decoder failure
is reported without exposing the server path and becomes retryable after the
source fingerprint changes. Grade-only transfers do not start an arrival window.
When the ten-minute wait expires, requests stop reporting the source as pending,
but the running server keeps requiring matching capture headers for that row. A
matching file can still resolve later. This strict marker is in memory and shares
the 4096-entry cap; a restart or displacement by newer remote captures returns
the row to ordinary catalog lookup.

A file found after the directory scan is added to the directory and navigation
caches in place. This does not reset either cache's age and does not trigger a
tree-wide scan; ordinary expiry still revalidates everything. External copy
tools should write to a temporary non-frame name and rename it atomically when
complete. The automatic wait is bounded, so atomic publication remains the
reliable way to prevent a partially copied FITS or XISF file from being read.

## Security

Remote sync is disabled by default.

- Require HTTPS except for loopback development.
- Store peer credentials in the backend or desktop secret store.
- Store only salted token hashes on the receiving server.
- Scope tokens to catalog IDs and actions.
- Never expose arbitrary file paths or SQL through the protocol.
- Rate-limit preview and export creation.
- Log peer, catalog, operation, preview digest, actor, counts, and result.
- Redact credentials and local paths from logs returned to a remote caller.
- Keep database-management and sync permissions separate.

## Concurrency and recovery

Use one mutation coordinator per destination catalog. Import, merge, planning
push, grade push, and other database writes must not overlap on that catalog.
Reads and previews can run concurrently where SQLite permits.

Each job records queued, snapshotting, planning, waiting-for-approval,
applying, complete, cancelled, stale, or failed. A restart recovers durable
non-terminal jobs or marks an interrupted Apply for inspection. Apply remains
transactional, so it cannot leave half a merge committed.

## Delivery

### Phase 1: complete the existing local path

- [x] Add grade push to the management API and Settings UI.
- [x] Default grade push to reviewed rows only.
- [x] Make omitted `dry_run` mean preview.
- [x] Improve summaries and tests.

### Phase 2: immutable local previews

- [ ] Refactor sync cores into bundle, plan, and apply stages.
- [x] Add preview IDs, expiry, frozen source snapshots, and atomic destination
  stale checks.
- [ ] Add destination backups and audit jobs.
- [x] Add the Data Transfer workspace for registered local catalogs.
- [ ] Move FITS import onto the same preview and job model.

### Phase 3: desktop local files

- Add Tauri source and destination file pickers.
- Pass selected files through native commands, not arbitrary browser paths.
- Add optional path mappings and file-resolution reporting.

### Phase 4: remote PSF Guard peers

- [x] Add scoped per-database credentials and capability discovery.
- [x] Add JSON export bundles and remote preview/apply.
- Test interrupted transfers, limits, stale previews, and retries.

### Phase 5: N.I.N.A. plugin

- [x] Implement the same capability, export, preview, apply, and job contract.
- [x] Add durable capture bundle notifications and direct FITS upload.
- Add image-history manifests.

## Verification

Rust tests must cover:

- every merge policy and grade transition;
- dry preview making no row changes;
- source snapshot immutability;
- stale destination rejection;
- duplicate GUID and missing-parent handling;
- transaction rollback and backup failure;
- protocol version, authentication, and size limits; and
- restart recovery.

Frontend tests must cover:

- Apply absent before preview;
- changed options invalidating a preview;
- detailed counts and warnings;
- reload recovery;
- stale-preview handling;
- local file selection in Tauri;
- remote capability errors; and
- successful local and remote preview/apply flows in Playwright.
