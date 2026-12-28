# Next work for PSF Guard and PSF Studio

This record lists the cleanup, structure changes and missing features
proposed on 2026-12-14 for the releases after 0.16, and the order to do them
in. Update an item's status when its pull request merges, and remove the item
once a guide or a test covers it. Add new items under the heading they belong
to, with the date.

Sizes were measured on `main` on 2026-12-14.

## Order of work

Agreed on 2026-12-14. Each item is one pull request unless it says otherwise.

| # | Item | Status |
|---|---|---|
| 1 | [Write each dependency version once](#write-each-dependency-version-once) | Done (2026-12-15) |
| 2 | [Seiza's star removal in PSF Studio](#seizas-star-removal) | Done (2026-12-15) |
| 3 | [Split `calibration.rs` and `color.rs`](#split-the-largest-files) | Done (2026-12-15) |
| 4 | [Generate the browser's API types](#generate-the-browsers-api-types) | Done (2026-12-16) for every type in `src/api/types/`; the planner's types are item 19 |
| 5 | [Rejection and coverage maps](#rejection-and-coverage-maps) | Done (2026-12-15) |
| 6 | [Trim the PSF Studio design record](#trim-the-psf-studio-design-record) | Done (2026-12-15); the guide is not split |

The second round, proposed on 2026-12-15. The module moves wait until the
open PSF Studio pull requests have merged, so that they do not conflict
with them.

| # | Item | Status |
|---|---|---|
| 7 | Names for stack sets | Done (2026-12-15) for stacks with a recorded exposure length; the rest is under [Other items](#other-items) |
| 8 | [Group the PSF Studio app's modules](#group-the-psf-studio-apps-modules) | Done (2026-12-15); `studio.rs` is not split |
| 9 | Panel names for collaboration targets | Done (2026-12-15) |
| 10 | [Move the planner and stack previews into their own crates](#move-the-planner-and-stack-previews-into-their-own-crates) | Done (2026-12-19): the planner is `crates/director/planner` and stack previews are `crates/guard/stack-preview`; each reaches the server through its own traits. item 38 divided `StackHost` |
| 11 | [Starting values measured from the picture](#starting-values-measured-from-the-picture) | Done (2026-12-18): the Black point is measured (#1319); star width and Background extraction's Scale did worse than their fixed values on some real stacks and stay fixed |

The third round, agreed on 2026-12-15, revises PSF Guard's oldest code.
The sizes under [PSF Guard's oldest code](#psf-guards-oldest-code) were
measured on `main` that day.

| # | Item | Status |
|---|---|---|
| 12 | [Remove leftovers](#remove-leftovers) | Done (2026-12-15); the commands' printed output is not changed |
| 13 | [One function for each command](#one-function-for-each-command) | Done (2026-12-16) |
| 14 | [A router and handlers for each part of the API](#a-router-and-handlers-for-each-part-of-the-api) | Done (2026-12-16) |
| 15 | [How the server reaches a database](#how-the-server-reaches-a-database) | Done (2026-12-20): handlers read and write off the async threads, reads share read-only connections, jobs, routes, the Director and sync use the catalog's store instead of their own connections, and the catalog queries are split into modules by subject; see [database-access.md](database-access.md) |
| 16 | [Typed errors where a caller chooses by the error](#typed-errors-where-a-caller-chooses-by-the-error) | Done (2026-12-16) where PSF Guard's own errors were read as text; texts from Seiza and SQLite are still read |
| 17 | [Group the server's shared state](#group-the-servers-shared-state) | Done (2026-12-16) |
| 18 | [Group the browser's components and styles by page](#group-the-browsers-components-and-styles-by-page) | Done (2026-12-15), except dividing the `settings` and `stacks` folders further |

The fourth round, added on 2026-12-16 after the browser's API types were
generated.

| # | Item | Status |
|---|---|---|
| 19 | [Generate the planner's API types](#generate-the-planners-api-types) | Done (2026-12-17) |
| 20 | [Fix every target's position at once](#fix-every-targets-position-at-once) ([#1219](https://github.com/theatrus/psf-guard/issues/1219)) | Done (2026-12-17); backported to 0.16 |
| 21 | [Calibration limits that suit the frame's level](#calibration-limits-that-suit-the-frames-level) ([#1288](https://github.com/theatrus/psf-guard/issues/1288)) | Done (2026-12-17): each finding gives the number it was compared with, and a dark may drift a few sample steps before it is graded for stray light; backported to 0.16 on Seiza 0.73 ([#1298](https://github.com/theatrus/psf-guard/pull/1298), [#1317](https://github.com/theatrus/psf-guard/pull/1317)) |
| 22 | [Very large libraries](#very-large-libraries) ([#1290](https://github.com/theatrus/psf-guard/issues/1290)) | Done (2026-12-17) for Images: lights read in pages, cards drawn near the view; backported to 0.16 |

The fifth round, proposed on 2026-12-17: the rig and planning issues filed
that day, and rig cards on **Rigs › Live**. Fixes come first, because the
later items read the same project and rig settings. See
[Rigs and planning](#rigs-and-planning).

| # | Item | Status |
|---|---|---|
| 23 | [List projects that have no frames](#list-projects-that-have-no-frames) ([#1307](https://github.com/theatrus/psf-guard/issues/1307)) | Done (2026-12-17); backported to 0.16 |
| 24 | [Smart exposure order on each project](#smart-exposure-order-on-each-project) ([#1306](https://github.com/theatrus/psf-guard/issues/1306)) | Done (2026-12-18) for the project routes and `update_project`; backported to 0.16. The issue stays open: the rig scheduling part did not reproduce |
| 25 | [Target Scheduler templates in Firefox](#target-scheduler-templates-in-firefox) ([#1300](https://github.com/theatrus/psf-guard/issues/1300)) | Done (2026-12-18), with a Firefox test in CI; backported to 0.16 |
| 26 | [Rig cards on Rigs › Live](#rig-cards-on-rigs--live) ([#1320](https://github.com/theatrus/psf-guard/issues/1320)) | Done (2026-12-18): cards show the values the plugins and the newest light's metadata record; cooler power is left out, since no plugin reports it, and the offset from a fresh pixel solve is not shown yet; backported to 0.16 in [#1328](https://github.com/theatrus/psf-guard/pull/1328) |
| 27 | [Show whether changes reached each rig](#show-whether-changes-reached-each-rig) ([#1308](https://github.com/theatrus/psf-guard/issues/1308), [#1309](https://github.com/theatrus/psf-guard/issues/1309)) | Done (2026-12-18): Live lists the problems, `get_live` returns each rig's `reach`, and `remove_pairing` removes a pairing. Plan edits made outside an activation or rig scheduling do not count as waiting changes; backported to 0.16 in [#1330](https://github.com/theatrus/psf-guard/pull/1330); the pairing problems from #1309 are a new feature and stay in 0.17 |
| 28 | [Flats handling for every project on a rig](#flats-handling-for-every-project-on-a-rig) ([#1305](https://github.com/theatrus/psf-guard/issues/1305)) | Done (2026-12-18): flats handling is a scheduling default at every scope, compared and applied like the others. An MCP client with write access may save scheduling defaults. Cadences match Target Scheduler's days (1, 2, 3, 5, 7, 10, 14); backported to 0.16 in [#1332](https://github.com/theatrus/psf-guard/pull/1332) |
| 29 | [Dither intervals for each filter](#dither-intervals-for-each-filter) ([#1301](https://github.com/theatrus/psf-guard/issues/1301)) | Done (2026-12-18): library templates carry **Dither every**, activation writes and matches it, recipes carry the rig template's interval while the Director Session dithers, and forecasts count dithers per filter as the plugin does. The plugin's own check stays with theatrus/psf-guard-director-nina-plugin#105; backported to 0.16 in [#1334](https://github.com/theatrus/psf-guard/pull/1334) |
| 30 | [Each rig's own overheads in night forecasts](#each-rigs-own-overheads-in-night-forecasts) ([#1304](https://github.com/theatrus/psf-guard/issues/1304)) | Done (2026-12-18): forecast timings at global, site and rig scope, used by both forecast engines and by hours owed, with autofocus runs; the night's panel lists the times used. Reusing measured times waits for item 31; backported to 0.16 in [#1337](https://github.com/theatrus/psf-guard/pull/1337) |
| 31 | [The night's plan beside what was captured](#the-nights-plan-beside-what-was-captured) ([#1303](https://github.com/theatrus/psf-guard/issues/1303)) | Done (2026-12-18): forecasts saved per rig and night before dusk; night details list planned beside captured by target and filter and grade, and the time between exposures, split by a Director rig's reported steps. Reusing measured step times as forecast timings is left open |
| 32 | [Correct a panel's planned angle after capture](#correct-a-panels-planned-angle-after-capture) ([#1302](https://github.com/theatrus/psf-guard/issues/1302)) | Done (2026-12-18): reproduced; a locked panel can plan its target at the angle its frames were shot at; backported to 0.16 in [#1340](https://github.com/theatrus/psf-guard/pull/1340) |

The sixth round, proposed on 2026-12-18: an issue filed that day. See
[Act on many calibration frames at once](#act-on-many-calibration-frames-at-once).

| # | Item | Status |
|---|---|---|
| 33 | [Act on many calibration frames at once](#act-on-many-calibration-frames-at-once) ([#1335](https://github.com/theatrus/psf-guard/issues/1335)) | Done (2026-12-18, [#1347](https://github.com/theatrus/psf-guard/pull/1347)): all three steps, no file deletion |

The seventh round, asked for on 2026-12-18.

| # | Item | Status |
|---|---|---|
| 34 | [Divide the server into Guard and sync crates](#divide-the-server-into-guard-and-sync-crates) | Done (2026-12-20): sync, calibration and catalog crates; the route extractors share core's `database_id`; pairing, the bundle, the sync client, transfer previews, the Target Scheduler sync run, scheduled Target Scheduler syncs, peer sync, the remote sync routes, flat-history exchange and remote upload are in the sync crate; the calibration modules are in the calibration crate; the catalog crate holds the catalog's jobs and its per-catalog routes, and no longer depends on sync; the handlers that stay in the server, and why, are listed in step 5 |

The eighth round, asked for on 2026-12-19: the structural work, done in
this order after item 10's last step.

| # | Item | Status |
|---|---|---|
| 35 | [Split `crates/guard/core` into domain crates](#split-cratescore-into-domain-crates) | Done (2026-12-19): quality evidence is `crates/guard/quality`, remote workers `crates/guard/workers`, backups `crates/guard/backup`, Studio pictures `crates/guard/studio-pictures`, frames `crates/guard/frames`, imports and exports `crates/guard/import`, sync `crates/guard/sync` |
| 36 | [Typed values at each crate's entry points](#typed-values-at-each-crates-entry-points) | Done (2026-12-19): row ids and `DatabaseId` in `psf_stacking::ids`, carried through models, routes, caches, jobs and MCP; `StackTarget` for stack groups; the stacking engine and director-core keep plain numbers |
| 37 | [An error type for each domain crate](#an-error-type-for-each-domain-crate) | Done (2026-12-19): frames, backup and user preferences; sync and import have no caller that chooses by their errors; the sync markers moved into the sync crate with item 34 and are checked only there |
| 38 | [Small traits between the crates](#small-traits-between-the-crates) | Done (2026-12-19): `StackHost` keeps the crate's own state and requires `StudioHost`, `WbppRuns`, `PreviewQueue`, `StackCatalogs` and `StackUpkeep` |
| 39 | [Divide PSF Studio and PSF Guard in the repository](#divide-psf-studio-and-psf-guard-in-the-repository) | Done (2026-12-19): the server's Studio state and routes are in `crates/guard/studio-pictures`; `CLAUDE.md` lists the crates PSF Studio builds |

The ninth round, asked for on 2026-12-23: one stack for each filter, and one
color picture, from several telescopes. The design is in
[One image from several telescopes](multi-rig-views.md#410-one-image-from-several-telescopes).
PSF Studio comes first.

| # | Item | Status |
|---|---|---|
| 40 | One canvas for every filter of a picture in PSF Studio: one telescope's frame, or all the sky covered | Done (2026-12-23) |
| 41 | Mosaics from several telescopes in PSF Studio | Done (2026-12-23), with the weights by pixel of [theatrus/seiza#646](https://github.com/theatrus/seiza/pull/646) |
| 42 | Fused stacks in PSF Guard, inside one catalog | Done (2026-12-24) |
| 43 | Fused projects across catalogs, kept in a `fusion.sqlite` of their own, with a fused stack for each filter, a record of the rig, frames and share behind each, and links both ways; includes mosaics whose panels Director divides between rigs | Done (2026-12-24) |
| 44 | Color pictures from fused stacks: color previews on the fused project's page, and fused projects in PSF Studio's server panel | Done (2026-12-24). Catalogued nebulae are not protected during background extraction on a fused stack or a mosaic yet, because no frame has the picture's pixels |

Asked for on 2026-12-27:

| # | Item | Status |
|---|---|---|
| 45 | [Show a finished picture on the Sky](#show-a-finished-picture-on-the-sky) | Done (2026-12-27) |

The other items under [Cleanup and structure](#cleanup-and-structure) and
in the two feature lists are not ordered yet.

## Cleanup and structure

### Write each dependency version once

A Seiza update edits six manifests and two lock files. The crates under
`crates/` each write the Seiza versions they use, and none inherits a version
from the workspace. PSF Studio's workspace in `studio/` has
`[workspace.dependencies]`; the root workspace does not.

Move the shared versions to `[workspace.dependencies]` in the root
`Cargo.toml` and have each crate inherit them. `studio/` builds
`psf-stacking`, `psf-studio-core` and `psf-studio-scene` by path, so check
that those crates still resolve the root workspace's versions when
`studio/` builds them. Done when a Seiza update changes one manifest per
workspace.

Done on 2026-12-15. Each workspace writes the Seiza versions once, in the
`[workspace.dependencies]` of `Cargo.toml` and of `studio/Cargo.toml`, and
every crate inherits them. A crate under `crates/` takes the versions of
the workspace that builds it, so a Seiza update changes both tables and both
lock files.

### Split the largest files

Split each file by what its parts do, with no change in behavior, one pull
request per file. Tests move with the code they cover.

| File | Lines | Contents |
|---|---|---|
| `crates/shared/psf-studio-core/src/prepare.rs` | 6,967 | Preparing a picture's inputs |

`prepare.rs` follows when a change next touches it.

`crates/shared/psf-stacking/src/calibration.rs` was 14,040 lines. It now holds the
module's shared types and re-exports, and its parts are files under
`crates/shared/psf-stacking/src/calibration/`: `schema`, `catalog`, `matching`,
`report`, `explain`, `masters`, `master_build`, `master_records`, `rigs`,
`fingerprint`, `configure` and `export`. Each part's tests are in
`<part>/tests.rs`, and the helpers that several parts' tests share are in
`calibration/tests.rs`.

`crates/guard/quality/src/sequence_analysis.rs` was 8,349 lines. It now holds the types its parts
share and the re-exports. Its parts are files under `crates/guard/quality/src/sequence_analysis/`:
`analyzer`, `astrometry`, `config`, `issues`, `limits`, `metadata`, `overlay`,
`pointing`, `scoring`, `stars`, `target_context` and `temporal`. Each part's
tests are in `<part>/tests.rs`, and the helpers that several parts' tests
share are in `sequence_analysis/tests.rs`.

`src/server/stack_preview/color.rs` was 11,341 lines. It now holds the
request, job and progress types its parts share, and the re-exports. Its
parts are files under `src/server/stack_preview/color/`: `routes`,
`prepare`, `identity`, `queue`, `run`, `tools`, `compose`, `calibrate`,
`inputs`, `sources`, `after_build`, `progress` and `storage`, with their
tests laid out the same way.

### Generate the browser's API types

The types in `static/src/api/types/` (about 6,500 lines) and the methods in
`static/src/api/endpoints/` (about 4,800 lines) were written by hand to match
the server's response types. A
field added on the server must be added again in TypeScript, and nothing
fails when the two differ.

Generate the TypeScript types from the Rust types, or check the hand-written
types against a schema in CI. `schemars` is already a dependency, for the MCP
server. Start with one area, such as the mosaic and stack responses, and
decide from that whether to convert the rest.

Started on 2026-12-15 and done on 2026-12-16 for every type in `src/api/types/`. The mosaic types and `SkyPreview` are generated from
the Rust types with `ts-rs` into `static/src/generated/api/mosaic.ts`, and a
test fails when the file differs from the Rust types.
[Generated API types](../../static/README.md#generated-api-types) explains
how to generate another.

Decided on 2026-12-16: convert every area now, a few areas in each pull
request, rather than when a change next touches them.

Done on 2026-12-16: the database list and sync, imports, the server's
status and job list, sign-in and users, workers, and the catalog's
maintenance answers are generated, 103 types beside the mosaic ones.
Imports, exports, AstroBin exports and runs of the external stacking
program followed, then removing rejects, the astrometry catalogs and
their installs, comets and RC-Astro license checks, and projects,
targets, exposure plans and sky coverage: 101 more types. Then 152
more: an image's astrometry analysis, sky maps, Seiza's models and the
processing tools each machine has; the stack method, scoring and export
layout; Studio pictures and the Studio home folder; and the Settings
pages' answers. Each part has a file in `static/src/generated/api/`, and a file imports the
types it uses from the others. `psf-stacking` and `psf-studio-core` derive
the types only with their new `ts` feature, which PSF Guard turns on, so
PSF Studio's build does not change. The generated types also have the
fields the hand-written ones lacked, such as an import's paired
calibrated copies (`derivatives`) and its renamed files.

Done on 2026-12-16: the last 100 types, among them `common` and `images`,
the color processing settings, and the Seiza types they use. Seiza derives
its types with a new `ts` feature, which PSF Guard turns on; a processing
step, whose JSON is written by hand, is generated from a struct with the
same fields. `static/src/api/types/` is gone. The browser keeps a few
shapes of its own, such as a preview's descriptor, in
`static/src/api/browserTypes.ts`, and the forms' default values in
`static/src/api/constants.ts`. A test fails when two Rust types would
share a TypeScript name.

### Generate the planner's API types

The planner's types are generated like the rest: the `director-*` crates
and `ts-planner` derive `ts_rs::TS` behind a `ts` feature, each planner
route module lists the types it sends and reads, and
`src/server/tests/api_types.rs` writes them to `planner.ts`, `collaboration.ts`,
`nightPlans.ts`, `alerts.ts`, `backups.ts` and `weather.ts`. A test fails
when a generated type uses a type that no file declares. No API type is
written by hand any more.

The collaboration work route answers each operation with a different
shape. `CollaborationWorkReplies` in `static/src/api/browserTypes.ts` lists
the reply to each operation, so the client's `collaborationWork` returns
the right type for the input it is given.

Some Rust fields are `&'static str` with a fixed set of values, such as an
activation change's `action`. Their TypeScript type is set with
`#[ts(type = "...")]` beside the field; an enum would keep the two in step.

### Move the planner and stack previews into their own crates

`src/server` holds 238,000 lines of Rust in the main crate. `director` has
66,000 of them and `stack_preview` 59,000. As crates of their own they would
compile separately from the rest of the server, and what they use from the
server would be written down as a dependency.

Measured on 2026-12-15 on macOS, in the development profile with a warm
cache:

| Change | `cargo check` | `cargo build --lib` |
|---|---|---|
| None | | 0.2 s |
| One line in a function in `src/server/director.rs` | 5.7 s | 68 s |
| One line in `src/server/stack_preview.rs` | 5.8 s | 70 s |

The type check takes about 6 s. The rest of the 68 s is code generation
for the one crate, and linking the binaries after it takes 1 s. So a crate
split can save at most the code generation of the modules that did not
change. What the same change costs once the modules are crates is not
measured, and neither is a release build or a build on Linux or Windows.

Before starting: `director` and `stack_preview` use `AppState`, and the
server uses both modules. A crate split needs that dependency made
one-way first.

Measured on 2026-12-16: the root modules `director` and `stack_preview`
need come to about 89,000 lines (39 and 37 modules), so a crate for
either one takes most of the root crate's modules below it. Thirteen of
those modules imported from `crate::server`, which a lower crate cannot.

Done on 2026-12-16: the first step, so that these modules build on the
server rather than reaching into it.

- What a lower module used was moved down: the database slug
  (`crate::slug`), the remote upload template check
  (`crate::remote_upload_template`), the storage folder kinds and the
  server config's folders (`crate::config`), the alert, noise model and
  sky map settings (`crate::alert_settings`, `crate::db_registry`), the
  paths of files beside the registry and in the cache
  (`crate::server_files`), how the quality scan measures a frame's stars
  (`crate::frame_stars`), and the folder size and night helpers
  (`psf_stacking::hosted`).
- Where a type already lived in `psf-stacking`, the lower module now
  imports it from there rather than through `stack_preview`.
- Four modules that only the server and the command line use moved into
  the server: `color_steps` and `studio_sources` under `stack_preview`,
  `studio_flow` and `sync_client` under `server`.

Done on 2026-12-17: the second step, so that `commands` and `remote_work`
no longer import from the server either.

- The worker command moved from `commands::worker` to `crate::worker`,
  beside the tray and the desktop app's worker, which run it. The server
  used only the machine's name from it, now `remote_work::machine_name`.
- A worker's tools carry the function that stacks a channel
  (`LocalTools::stack_channel`). The server and the worker command set it
  to `stack_preview::remote_channel::execute`; a worker without it does
  not offer to stack.
- Remote sync moved from `commands::sync` to `server::sync_client`, beside
  the client it drives. The Studio commands moved from `commands` to
  `cli_main::studio_sources`.
- `file_body` moved from the server to the crate root.
- The test that sends a renamed light to a peer moved from
  `renamed_lights` to `server::remote_sync`; the worker's tests start a
  server, and moved with the worker command.

Open:

- `stack_preview` still reaches the server's modules; its route handlers
  take `AppState`. The steps for it follow the planner's below.

Measured on 2026-12-18, before any of this is started. `director` has
107 route handlers that take the whole `AppState` and 49 helpers that
take it as an argument. Of its 400 or so reads of the state, 170 go to
its own `Service` (`state.director`). The rest go to:

- database access: `get_database`, `all_databases` and `databases`;
- `access`: database management and trust of callers without a session;
- `transfers`: previews and the apply lock;
- `astrometry`, `shutdown`, `remote.audit`, `registry` and the worker
  leases.

It also calls about 30 other server modules: database contexts and
scheduler connections, sign-in (`auth::RequestAccess`), errors
(`handlers::AppError`), `api_types`, `sync_sequence`, `rig_plugins`,
`stack_preview`, `comets`, `remote_upload`, `peers`, `forecast`,
`alerts`, `flat_history`, `project_removal` and `schedule`.

Before `director` can be its own crate, each of these needs a home below
the server or an interface the server implements. Decided on 2026-12-18
to do it, in this order, a pull request each:

1. Done on 2026-12-18: a `Host` trait (`server/director/host.rs`) holds
   every read above, and director's routes and helpers are generic over
   it (`Router<Arc<S>>` with `S: Host`). `AppState` is the one host, and
   the compiler keeps director to the trait's methods. Some methods still
   return one of the server's groups (`access`, `transfers`, `jobs`,
   `remote`, `registry`) or the database map. `server()` and
   `shared_server()`, used in 18 places, hand over the whole state for
   server functions director still calls: `schedule::every`,
   `peers::registered_peers`, `SyncLive::for_catalog`,
   `auth::setup_owner`, the night plan previews, the scheduler sync, the
   plugin snapshot store and image uploads. File delivery's `Staged`
   keeps the whole state as a field.
2. Done on 2026-12-18: the trait is narrowed. Each method is one read
   or call director makes, in place of the groups and the database map.
   Scheduled jobs start through `schedule::every_until` and night plan
   previews through `LatestRequests::start_as`, so neither needs the whole
   state. The database list and the registry path are read even after a
   thread panicked while changing them. `shared_server()` remains in four
   places, for the three server functions that keep the whole state: the
   plugin snapshot store, image uploads and file delivery (`Staged`).
3. Done on 2026-12-18: errors, sign-in and the API type declarations
   moved to `crates/guard/api` (`psf-guard-api`). It holds `AppError`, the
   response envelope (`ApiResponse`, `ApiErrorCode`, `Updated`, `Deleted`,
   `Saved`), `RequestAccess` with `AccessRole` and `TokenScope`, and the
   functions that write TypeScript declarations. The server re-exports
   each at its old path, and director imports them from the crate.
   `RequestAccess::manages` takes whether the server allows database
   management in place of the whole state. The list of generated files
   stays in `server::api_types`, since it names types from every module.
4. The remaining server modules, one at a time, behind the trait; then
   `director` moves to its own crate. A crate of its own cannot import
   from the root crate either, so first:
   - Done on 2026-12-18: the 43 modules below the server (89,000 lines)
     moved to `crates/guard/core` (`psf-guard-core`), and `psf-guard` re-exports
     each at its old path. Four uses of the server and the command line
     came down with them: the clap enums of `noise-model`, `rc-astro`,
     `sky-maps` and `user` moved beside their commands, and
     `StorageRoots`, `FolderSource` and `StorageConfig::resolve`, which
     `backup` uses, moved to `config`. The server's tests reach core's
     test helpers through its `test-support` feature.
     Measured after the move on the same Mac, in the development profile
     with a warm cache: one line in `src/server/director.rs` costs 43 s of
     `cargo build --lib` (68 s on 2026-12-15, before the move), and one
     line in a module of `crates/guard/core` costs 12 s.
   - Done on 2026-12-18: catalogs. `director` holds `Arc<dyn Catalog>`
     (`server/director/host.rs`) in place of `DatabaseContext`, which is
     the one catalog. The trait reads a catalog's slug, name, database
     path, cache folder, sync settings, upload folder, plate solves and
     connection, and calls the four server operations director makes on
     one catalog: finding a frame's file, a target's latest stacks, the
     stacks drawn on the sky, and cleaning up after a project is removed.
     Flat history exchange and image uploads became `Host` methods that
     take the catalog's slug, so image uploads no longer need the whole
     server. Opening a catalog's database (flags, lock wait, page cache,
     table upgrade) moved to `crates/guard/core` (`scheduler_connection`).
   - Done on 2026-12-18: what `director` used from the server that needs
     no server state moved to `crates/guard/core`, and the server re-exports it
     at the old paths: `shutdown`, `forecast` and `remote_audit` whole;
     the timer (`schedule::every_until`); the Sync plugin's headers,
     reported profile and contacts (`sync_plugin`); its sequence reports
     and `SyncLive` (`sync_sequence`); and the file name and rotator angle
     from image metadata (`nina_metadata`).
   - Done on 2026-12-18: the rest. The plain types the planner exchanges
     with the server moved to `crates/guard/core`: flat history's records and
     decisions, `SkyPreview`, the upload response and size limits, the
     scheduler sync request and response with the database fingerprints,
     the plugin snapshot body, comet marks and the comet search, and one
     alert message with its delivery result. Where the planner called a
     server function, `Host` has a method in its place: refreshing stacks
     after a sync, starting a night plan computation, sending an alert,
     storing a plugin snapshot, a reviewed planning push to a peer, and
     staging, sending and forgetting a Target Scheduler planning transfer.
     `shared_server()` is gone, and a catalog's finished stacks come back
     as `StackOutput`.
   - Done on 2026-12-18: `director` is `crates/director/planner`
     (`psf-guard-director`). The server implements `Host` and `Catalog` in
     `server/director_host.rs`. The planner's tests that run it in a
     server (about 27,000 lines) moved to `server/director_tests`; its
     other tests stayed in the crate. Those tests use the planner's
     modules, so most of its items are `pub`, and the helpers and type
     lists they use are behind the crate's `test-support` feature.
   - Done on 2026-12-18: the server modules no longer re-export what moved
     to `crates/guard/core` and `crates/guard/api`. The server imports each item from
     the crate root (`crate::config::StorageRoots`,
     `crate::sync_plugin::SyncContact`) or from `psf_guard_api`
     (`psf_guard_api::error::AppError`), and from `psf_stacking` for the
     stacking types `stack_preview` used to re-export.
     Measured after the move on the same Mac, in the development profile
     with a warm cache: one line in a function in
     `crates/director/planner/src/activation.rs` costs 44–52 s of
     `cargo build --lib`, and one line in a function in
     `src/server/stack_preview.rs` costs 39–52 s (70 s on 2026-12-15).
     `cargo check --lib` takes 5 s for either.

`stack_preview` is next. Measured on 2026-12-18: it has 61,000 lines, 48
route handlers that take the whole `AppState` and 61 helpers that take
it as an argument. Most of its reads of the state go to its own manager
(`state.jobs.stack_previews`, 330); the rest go to the database map, the
workers and their leases, the interactive-job guard, the scheduled
refreshes, astrometry and shutdown. It imports from 11 server modules,
most often `storage`, `database_context`, `job_line`, `handlers`,
`workers::rc_astro` and `exposure_groups`.

1. Done on 2026-12-18: a `StackHost` trait
   (`server/stack_preview/host.rs`) holds every read above, and the
   module's work types, line holders, `StackPreviewManager` and helpers
   are generic over it. `AppState` is the one host
   (`server/stack_host.rs`). The job line takes the server's type: a
   line, its entries and its tasks are generic over it (`JobLine<H>`,
   `Task<H>`, `Worker<'_, H>`), a line's dispatch rules are a trait
   (`DispatchRules<H>`), and each kind of work names its server
   (`LineWork::Host`, `CatalogWork::Host`). Leases and key holds stay one
   type for every line. The route handlers still take `AppState`.
2. Done on 2026-12-18: the job line moved to `crates/guard/core`
   (`crate::job_line`). A preview run (`job_line::latest`) holds the
   host's interactive job guard without naming its type, and the job
   line's own tests run on a small test host.
3. Done on 2026-12-18: a `StackCatalog` trait
   (`server/stack_preview/catalog.rs`) holds what stack previews read
   from one catalog. Decided that day, in place of splitting
   `DatabaseContext`. Stack previews hold `Arc<dyn StackCatalog>`, and
   `DatabaseContext` implements the trait in `server/stack_host.rs`:
   - the slug, name, database path and connection;
   - the stack, cache and calibration folders, the image folders and
     their scanned tree, and the Studio home;
   - plate-solve results and their lock, and the spatial metrics;
   - finding a frame's file, a project's exposure groups, whether the
     quality analysis runs, and the outside stacking run under way.
   `sky_coverage`'s stack solutions, `resolve_image_meta` and
   `resolve_astrometry_input` take the trait. Host methods that need the
   server's own context for a catalog look it up by slug. Only the route
   handlers' extractor (`DbContext`) still holds a `DatabaseContext`.
4. Done on 2026-12-18: stack previews read the stack folder layout
   from `psf_stacking::hosted`, read previews and the Studio write lock
   through three narrow `StackHost` methods, and use the host's own guard
   type. The worker board, this server's worker and the license checks
   moved to `crates/guard/core` (`crate::workers`); the server keeps their
   routes and registers its channel stacker when it starts.
5. Open, decided on 2026-12-18: no large traits. `Host`, `StackHost` and
   `StackCatalog` each repeat dozens of methods; the steps below replace
   them.
   1. Done on 2026-12-18: **one catalog key.** Catalog jobs keyed a
      catalog three ways: by slug (preview generation, refresh, imports,
      exports), by database path as the registry spelled it (flats,
      sites and eight calibration jobs) and by the address of its
      spatial-metrics store (quality scans), which changed when a context
      was rebuilt. They now take a `CatalogKey`, the normalized path of
      the database file (`crates/guard/core/src/catalog.rs`), so a pause holds
      for every context on the file. Alerts and arrivals are still keyed
      by slug: their memory and the automatic stack refreshes they read
      are kept by slug.
   2. Done on 2026-12-18: **`DatabaseContext` split** from 45 fields to
      11:
      - `catalog`: `Catalog` (`crates/guard/core/src/catalog.rs`), with the slug,
        name, file, folders, Studio home and connection. It reopens the
        connection when the file is replaced, and the server registers
        what a reopen clears. The context dereferences to it.
      - `settings`: `CatalogSettings`, from the registry and Settings.
      - `files`: `CatalogFiles`, the folder index, file checks and
        remote-upload verifications.
      - `jobs`: `CatalogJobRecords`, the import, export, outside stacking
        run and quality analysis records.
      - Measurements stay as fields: exposure groups, frame shapes, plate
        solves and spatial metrics.

      `StackCatalog` and the planner's `Catalog` trait hand out the
      `Catalog`. They keep only the methods that reach the server's
      caches, which go when those caches move below the server.
   3. Done on 2026-12-18: **small shared host traits** in
      `crates/guard/core/src/host.rs`. `InteractiveWork` (the guard and the
      waits), `ComputeBudget` (worker policy and leases), `ServerRuntime`
      (stop and runtime) and `ServerSettings` (plate solving, database
      management, the registry file). `LineHost` is `InteractiveWork` plus
      `ServerRuntime`; the planner's `Host` and `StackHost` keep only what
      their feature alone needs. Still to do: one list of catalogs, once
      `StackCatalog` and the planner's `Catalog` shrink to `&Catalog`.
   4. Done on 2026-12-18: **`handlers` holds only routes.** About 3,500
      lines that are not HTTP code moved to modules below `server`:
      `frame_files` (finding a frame's file), `image_artifacts` (cache
      keys, copies and cached images), `quality_scan_work` (the scan and
      its metric merges), `registry_edits`, `import_run`,
      `scheduler_sync_run`, and `run_server_export` in `export_job`.
      Other modules now reach `handlers` only to mount its routes and for
      a few response types.
   5. Started on 2026-12-18 and done on 2026-12-19: the route handlers become generic and
      `stack_preview` (61,600 lines) moves to its own crate. Done: server
      timers run through `crate::schedule::every`, and the scoring
      defaults in force and the scoring overrides a request sends are in
      core. Outside its tests, `stack_preview` no longer names `AppState`
      or `DatabaseContext`. On 2026-12-19 the exposure groups and night
      caches, image artifacts, preview generation, the cache, the quality
      merges, remote mappings, the pixel window and the Seiza install
      state moved to core; the sky solutions a stack uses moved into
      `stack_preview/sky.rs`; a project's mosaic panels moved into the
      planner crate; and the outside stacking run's request and queue
      entries moved beside its export options. Taking a run's masters in
      as stacks is served from the run's module. Later on 2026-12-19 the
      routes stopped naming the server: they find their catalog through
      `RouteCatalog`, which looks up the `{db_id}` slug with
      `StackHost::catalog`; a master's preview is a `MasterPreview` the
      host turns into a queue job; the batch status response is in core;
      and a save that another save beat answers through the API crate's
      `changed_response`. Outside its tests, `stack_preview` names no
      server module. The crate split is next. About 34,500 of its 62,300
      lines are tests, and 22 test files build the server's state
      (`AppState::new_for_test`, `DatabaseContext::new_for_test`). The
      new crate needs a test host and a test catalog that implement
      `StackHost` and `StackCatalog` from core parts, with defaults for
      the server-only methods (outside stacking runs, the Studio home and
      the default color setup).
      On 2026-12-19 the re-exports that kept old paths working were
      removed: the root crate's lists of core, `psf-stacking`,
      `psf-studio-core` and planner modules, core's own lists, and the
      server modules' shims. Each caller names the crate that holds the
      item. A re-export stays only where it makes a crate's own API
      simpler to use.
      Each group is a change of its own. The crate split comes last.
   6. Done on 2026-12-19: **`crates/guard/stack-preview`**
      (`psf-guard-stack-preview`, 63,000 lines). The server keeps
      `stack_host.rs`, where `AppState` and `DatabaseContext` implement
      `StackHost` and `StackCatalog`, and mounts the crate's routes. The
      crate's tests run on `test_host.rs`, an in-memory `TestHost` and
      `TestCatalog`: the host draws a master preview as soon as it is
      queued, and the catalog finds frames by the capture-date layout or
      by name below its image folders. Two things moved with the crate
      because its tests need them and they are stack-preview work: the
      default Color setup (`processing_setups`, now a provided
      `StackHost` method that reads the setups file beside the registry)
      and drawing a calibration master's preview
      (`calibration_masters::draw_master_preview`), which the server's
      preview queue calls. The test that the server sweeps Studio files
      once an hour moved to the server. The worker tests' helpers (a
      synthetic channel stacked here or on a worker, and a stand-in
      rc-astro) are behind the crate's `test-support` feature.
      Measured on the same Mac in the development profile with a warm
      cache: one line in a function in
      `crates/guard/stack-preview/src/calibration_masters.rs` costs 6–7 s of
      `cargo build --lib -p psf-guard`, against 39–52 s for a line in
      `src/server/stack_preview.rs` before the move. The first build
      after the move took 38 s.

Building the main crate alone without optimization halves the rebuild
after a one-line change (34 s against 68 s), with the dependencies left
optimized. It is not a setting to turn on as it is: the unit tests then
stop in `cli::tests::backup_parses_its_scope_and_dry_run`, where the
command parser overflows the test thread's stack. How much slower the
tests and the browser tests' server run that way is not measured.

### Divide the server into Guard and sync crates

Asked for on 2026-12-18. On that day the root crate held 203,000 lines of
Rust, 189,000 of them in `src/server`, and `crates/` held 380,000. Most of
the code should be in `crates/`, divided by what it is for, so that a
change to one part rebuilds only that part:

- **Guard**: the catalog, grading, quality scans, previews and their
  routes.
- **Sync**: Target Scheduler sync, data transfer between catalogs, remote
  upload and the sync client, with their routes.
- **Stack previews**: item 10's crate.

The root crate would keep the binaries: the CLI, the server's startup,
the desktop app and the worker. Each crate exposes a router that the
server mounts, and reaches shared state through the small traits in
`crates/guard/core/src/host.rs`, as the planner and stack previews do.

Item 10 comes first: it moves the shared pieces that every part uses
into `crates/guard/core`, and item 35 splits core by domain. The exact
division and crate names need a design before code moves.

#### Proposed division (2026-12-19)

After items 10, 35, 38 and 39 the server held 123,600 lines, 26,000 of
them director tests. Three groups of its modules have clear edges:

| Crate | Server modules | Lines | Reads from the server |
|---|---|---|---|
| `psf-guard-sync` (exists; gains routes) | `ts_sync`, `scheduler_sync_run`, `sync_preview`, `remote_sync`, `remote_upload`, `remote_upload_layout`, `peers`, `pairing`, `sync_client` | 11,000 | the job line, the remote-intake and transfer state, the registry file, opening a catalog, the shutdown hold and the person's-work guard |
| `psf-guard-calibration` (new) | `calibration_*`, `flat_*`, `master_cleanup`, `wbpp_queue`, `wbpp_run`, `wbpp_storage` | 20,000 | the calibration catalog, the job line, previews of masters, the registry file |
| `psf-guard-catalog` (new; Guard) | `organization`, `handlers`, `previews`, `preview_queue`, `preview_pregeneration`, `quality_scans`, `quality_scan_work`, `sky_coverage`, `target_position(s)`, `frame_files`, `frame_sites`, `frame_shapes`, `reject_removal`, `project_removal`, `catalog_files`, `import_run`, `autoimport`, `cache_budget` | 24,000 | most of the server's state |

The root crate keeps the server's startup and state, sign-in, the route
list, the job rows, the API type export, MCP, alerts and the director
tests, and the binaries.

Each crate follows the pattern items 38 and 39 set: a host trait made of
core's `InteractiveWork`, `ServerRuntime` and `ServerSettings` plus the
few accessors the crate needs, routes generic over that trait, and one
catalog extractor. Every extractor reads the slug with
`psf_guard_core::route_database::database_id`, which answers 400 for a
route mounted without `{db_id}`; the server's `DbContext`, stack
previews' `RouteCatalog` and Studio's `StudioCatalog` do so since
2026-12-19. One generic extractor in core cannot serve them all: a
crate may not implement core's lookup trait for every host of its own
(the orphan rule), so each crate keeps its own extractor around the
shared reader.

Order: sync first, since its crate exists and its edge is the cleanest;
then calibration; then the catalog group, which is the largest and
reads the most state. Each is one PR.

The sync move started on 2026-12-19. The registry file's lock became
`psf_guard_core::db_registry::RegistryLock`, reached through
`ServerSettings::registry_lock`. Pairing moved to
`psf_guard_sync::pairing` behind `psf_guard_sync::host::SyncHost`, which
gives the pairing codes, the remote audit log, and opening a catalog
from its registry entry before putting it in use.

What remains reads Guard's follow-ups after frames arrive. Peer sync,
Target Scheduler sync (`ts_sync`, `scheduler_sync_run`), remote upload
and import each run some of these, in their own order and under their
own conditions: clear the folder index, refresh stacks, note frames for
quality scans, grade calibration, queue flat measuring (from the flat
state before the sync), and forget projects the sync deleted. Merging
them into one hook would change what each path does. Instead,
`SyncHost` gains one method per follow-up, and a `SyncCatalog` trait,
implemented by the server's `DatabaseContext`, gives the catalog's own
steps (`clear_directory_tree_cache`, `ensure_cache_available`,
`register_remote_image_arrivals`). Each path then calls the same steps
in the same order as before.

Moved so far: the catalog bundle's wire format (`psf_guard_sync::bundle`),
the client that syncs with another server (`psf_guard_sync::client`),
transfer previews (`psf_guard_sync::previews`), and the Target Scheduler
sync run (`psf_guard_sync::scheduler_sync_run`). The run reaches the
server through `psf_guard_sync::host::SchedulerSyncHost`, a trait apart
from `SyncHost` with one method per follow-up, and its catalogs through
`SyncCatalog`. The SQLite error checks it shares with remote sync are in
`psf_guard_core::scheduler_connection`. The scheduled Target Scheduler
syncs and imports (`psf_guard_sync::ts_sync_run`) reach the server
through `TsSyncHost`: their job records and runners, the transfer lock,
the director's planning retry, and flat measuring for every rig. The
database-management check is `ServerSettings::require_database_management`.
Peer sync (`psf_guard_sync::peers`) reaches the server through
`PeerSyncHost`: the page's previews and the director's notice that a
peer answered. The transfer lock is `SchedulerSyncHost::transfer_apply_lock`,
shared by every sync that writes. The `/sync/v1` routes that remote
clients call (`psf_guard_sync::remote_sync`, with `rig_plugins`) reach
the server through `RemoteSyncHost`: every open catalog, and the stores
of remote previews, exports, Sync plugin contacts and transfer previews.
`SyncCatalog` gives a catalog's remote access settings. Remote upload
(`psf_guard_sync::remote_upload`, `remote_upload_layout`) reaches the
server through `RemoteUploadHost`, for the steps after an image arrives,
and finds its catalog with `psf_guard_sync::route_catalog::SyncRouteCatalog`.
Flat-history exchange (`psf_guard_sync::flat_history`) uses the same
traits. With it the sync group is in the crate (2026-12-19). Next: the
calibration crate, then the catalog group.

The calibration move started on 2026-12-19. The folder layout below each
catalog's roots (`storage`, with its `relocate` step) moved to
`psf_guard_core::storage`, since the calibration and catalog crates both
read it.
`master_cleanup` went to the stack-preview crate rather than calibration:
it removes the masters stack builds write and waits for the stack line's
maintenance permit, so `StackUpkeep::sweep_masters` is gone.

The outside stacking runs (`wbpp_queue`, `wbpp_run`, `wbpp_storage`) also
went to the stack-preview crate: they import their results as stacks, and
the stack journal records and restores them. The journal now calls them
directly, so core's `WbppRuns` trait is gone, and `StackCatalog` gives a
catalog's run slot and its export and process folders in place of
`running_wbpp_request`. `StackHost` gained the run queue, the storage
manager, the cleanup job and `volume_limit`. To make this possible,
`update_registry` moved to `psf_guard_core::host` and the disk-volume
helpers to `psf_guard_core::volumes`.

The `psf-guard-calibration` crate began with calibration health, grading
and project scope (`health`, `quality`, `scope`), which call each other.
Its `CalibrationHost` trait adds only the calibration jobs and
`watch_catalog`, which asks a catalog to report its directory refreshes, to
core's `InteractiveWork`, `ComputeBudget` and `ServerRuntime` and the
stack-preview crate's `StackCatalogs`. Its routes find their catalog with
the stack-preview crate's `RouteCatalog`, and its tests run on a
`TestHost` of its own with the stack-preview crate's `TestCatalog`.

Flat measuring (`flat_measure`) followed. It queues frame-site reads,
which belong to the catalog group, through `CalibrationHost::queue_frame_sites`.
Its test flat library is in `test_library` for the server's route tests,
which stay in the server as `flat_measure_tests.rs`.

The flat group views (`flat_groups`) and what each group feeds
(`flat_group_use`) moved together, since the second's tests build on the
first's. A ratio picture is a `preview::CalibrationPreview`: the crate
asks for its status through `CalibrationHost::calibration_preview_status`,
which queues it, and the server's preview queue draws it through one
`GenKind::Calibration` variant.

The calibration browser (`browser`, with its renderer) moved with the
library's frame routes (`library`: the summary and details, forgetting
frames, and validity and quality choices), which it calls. A frame
picture is a second `CalibrationPicture` variant. Master previews go
through core's `PreviewQueue`, now a supertrait of `CalibrationHost`,
with `calibration_masters::generation_status`. Clearing generated
masters, a project's calibration report and calibrated copies stay in
the server: they need the stack line, the exposure groups or the
processing settings.

Flat group choices (`flat_choices`), the duplicate check and repair
(`duplicates`) and the calibration settings (`settings`) finished the
group on 2026-12-19, with 14,600 lines in the crate. Their
database-management check is core's `ServerSettings`, now a supertrait
of `CalibrationHost`, and a light's file comes from
`StackCatalog::find_frame_file`. The calibration crate cannot reach the
stack line, so a duplicate repair cannot wait for a stack build. Next:
the catalog crate.

#### The catalog crate (design, 2026-12-19)

Every module of the catalog group reads `DatabaseContext`. The type stays
in the server: it implements the director's `Catalog`, stack previews'
`StackCatalog` and sync's `SyncCatalog`, and Rust allows those impls only
in the crate that defines the type. The catalog crate holds the parts
`DatabaseContext` is built from, and the catalog modules read them. Four
steps:

1. **The catalog's files** (done 2026-12-19). `CatalogFiles` moved to
   `psf_guard_catalog::files` with its own logic: the directory tree
   cache, which projects and targets have files, refresh progress, the
   delayed probes for frames that arrive after their rows, and the checks
   on remote uploads. The server's refresh runs and `frame_files` call it
   through `ctx.files`. A Target Scheduler pull reports its changed rows
   as `RemoteArrival`, with `i32` ids. The frame sizes for thumbnails
   (`frame_shapes`) and finding a frame's file (`frame_files`) moved with
   it. `frame_files` reads a catalog through the crate's `FileCatalog`
   trait (the catalog, its files and its directory tree), which the
   server implements for `DatabaseContext`. It reads remote-upload
   mappings through the frames crate's `remote_mappings` (moved there
   from sync on 2026-12-20), so the catalog crate does not depend on
   sync. Still
   in the server: building and publishing the directory tree, and the
   file-cache refresh, which start jobs.
2. **Work with no server state** (done 2026-12-19): the sky coverage map
   (`sky_coverage`) and fixing a target's position from its frames'
   solves (`target_position`). Both read a catalog through stack
   previews' `StackCatalog`; the catalog crate depends on stack-preview,
   which does not depend back. `catalog_install` installs the star
   catalogs for astrometry, not a database's catalog, so it is not part
   of this crate. It stays in the server for now: it needs core's
   interactive-work guard, and the quality crate, which holds the
   astrometry settings, sits below core. The frame-sites job
   (`frame_sites`) reads the site of each calibration frame and hands on
   to flat measuring, so it moved to the calibration crate instead, and
   `CalibrationHost` lost `queue_frame_sites`. `catalog_files` serves the
   star-catalog and model files to PSF Studio, so it is not part of this
   crate either; it belongs beside the Studio code.
3. **Refresh the directory tree and file caches from the crate** (done
   2026-12-19): `psf_guard_catalog::refresh` holds the code that was on
   `DatabaseContext`, generic over `CatalogRefresh`, a `FileCatalog` that
   can queue a refresh on its server and hear that a tree was published.
   Organizing rows refreshes navigation through `CatalogFiles`.
4. **Work through a `CatalogHost`:** the target position check and
   move for every target (`target_positions`, done 2026-12-19; its job
   is the first in `psf_guard_catalog::host::CatalogJobs`), reject
   removal (`reject_removal`, done 2026-12-19, through an
   `OrganizedCatalog`: the refresh trait plus the organization lock and
   spatial metrics, with a route extractor; the host reports changed rows
   and the frames collaborations report), catalog upkeep
   (`catalog_upkeep`, done 2026-12-19; `watch_catalog` is now core's
   `CatalogWatch`, shared with `CalibrationHost`), project removal
   (`project_removal`, done 2026-12-19; Planning is the crate's
   `PlanningLinks` trait, and the sync's deletion rules stay in the
   server's `sync_deletions`), the quality scans and imports (done
   2026-12-19, see below), the preview queue (done 2026-12-19: its
   enqueue, status and cache check are `PreviewQueue` methods that take
   the server for the interactive guard and worker lease), and
   pre-generation (done 2026-12-19: `PregenerationHost` adds the preview
   settings, the pre-generation jobs and the storage check to
   `CatalogHost`; the Pause and Resume test stays in the server).
   `cache_budget` moved to the stack-preview crate instead (2026-12-19):
   it covers every volume, not one catalog, and it removes stack-preview
   files (Studio renders, checkpoints and calibration masters) through
   `StackHost`, which now has `cache_budget()`. `CatalogHost` takes core's small traits as supertraits and
   adds only what no other crate needs.
   The quality work moved as one group (2026-12-19): `quality_scans`
   (the per-catalog scanner), `quality_scan_work` (scanning a target),
   `quality_arrival` (scanning new frames) and their progress record,
   `quality_backfill`. Each catalog is a `QualityCatalog`: an
   `OrganizedCatalog` with the analysis record and the two scan
   Settings. `CatalogHost` gained core's `ComputeBudget`, the satellite
   elements, the quality catalogs, and calls for the automatic stacks and
   the alerts, so a separate `QualityHost` was not needed. The
   star-metadata fill moved from `import_run` to `quality_scan_work`,
   so the quality work no longer calls the import. `image_artifacts`
   (rendered-file keys and a light's copies) moved with it; checking a
   cached preview against the queue moved later with the queue.
   `alerts` moved last (2026-12-19), with its chat and webhook senders
   (`deliver`, `chatstronomy`) and the stacks message. An `AlertHost` is
   a `CatalogHost` and a `StackHost`, whose stack jobs show which
   projects are still stacking. Alerts read each catalog as a
   `StackedCatalog`: a `FileCatalog` with its stack catalog, which
   `ImportCatalog` now builds on. The settings routes stay in the
   server as `handlers::alert_routes`.
   Imports (`import_run`, `import_job`, `autoimport`) moved next
   (2026-12-19). Each catalog is an `ImportCatalog`: a `QualityCatalog`
   with its import record and lock, its scan rules, the **Pair
   calibrated copies** and auto-import Settings, and its stack catalog
   for imported master lights (since alerts moved, through
   `StackedCatalog`). An `ImportHost` is a `CatalogHost` and a
   `CalibrationHost`, so an import queues calibration grading and flat
   measuring itself. It owns the import jobs and the auto-import
   schedule (`ImportJobs`), and lists the import catalogs and import
   previews. `CatalogHost` did not grow, and the crate's test host needs
   no import support.
5. **Routes:** `handlers` and `organization`. `organization` moved
   (2026-12-19): its routes take a `RouteCatalog`, and Apply asks the
   host to refresh the automatic stacks. `OrganizedCatalog` now builds
   on `StackedCatalog`, because a reorganized target's stack previews
   move with it. The HTTP tests stay in the server.
   The per-catalog routes moved next, to `psf_guard_catalog::routes`:
   newest lights, cache refreshes, sequence analysis, image previews,
   stars and annotated images, the image list and grading, projects
   and targets, the overview statistics, exposure plans and templates
   (`scheduler`), a frame's plate solve and satellites, the calibration
   reports, and quality scans. Each takes a `RouteCatalog` and, when it
   needs the server, a `State<Arc<H>>` for the narrowest host trait:
   `PreviewHost` for previews (the preview settings and queue, which
   `PregenerationHost` builds on), `GradingHost` for grades (calibration
   health and the automatic stacks), `CatalogHost` otherwise. Routes
   that read only the stack catalog, such as plate solving, use
   stack-preview's own `RouteCatalog`. Frame sizes moved into
   `CatalogFiles`, and `StackCatalog` exposes its exposure-group cache.

   These handlers stay in the server, because each saves server or
   database settings, runs the server's per-database jobs, or manages
   the server itself:
   - `database_routes`: adding, opening and removing databases.
   - `quality_backfill_routes`: it starts and stops the per-database
     analysis job and saves its setting through the settings crate's
     `processing::save`.
   - `calibration_routes`: the calibrated-copy settings.

   These stay: each needs the server's settings store or its
   per-database jobs, and a host trait for those would only pass the
   server through.

   Syncs between the server's databases and their previews moved to the
   sync crate's `database_sync`, behind `DatabaseSyncHost`. Imports and
   exports moved to the catalog crate's `routes::import` and
   `routes::export`, behind `ImportHost` and `ExportHost`. A database's
   remote upload settings, and matching their folder layout to the
   catalog, moved to the sync crate's `remote_upload_settings`.

   Checking and installing plate-solving catalogs moved to the installs
   crate's `star_catalogs`. The alert settings (`alert_settings`), comet
   marks, renamed lights, imported copies and the AstroBin export
   (`routes::comets`, `routes::renamed_lights`, `routes::imported_copies`,
   `routes::astrobin`) moved to the catalog crate. Imported copies read the
   projects that plans link through `PlanningLinks::planned_project_guids`,
   and the AstroBin preview list comes from `AstroBinHost`.

### Split `crates/guard/core` into domain crates

Item 10 moves shared pieces into `crates/guard/core`, so it grew from 94,900
lines on `main` on 2026-12-18 to 99,500 on the item 10 branch. Split it
by domain. Each domain crate depends only on crates below it, and none
depends on the server:

| Crate | Modules | Lines | State |
|---|---|---|---|
| `psf-guard-quality` | `sequence_analysis`, `star_detection`, `spatial_analysis`, `spatial_scan`, `quality_merge`, `photometry`, `astrometry`, `satellites`, `grading`, `frame_stars`, `image_analysis`, `acquisition_context`, `zero_point`, `nina_metadata` | 22,500 | Done (2026-12-19) |
| `psf-guard-frames` | the removals, the reject and calibration archives, `frame_derivatives`, `known_files`, `imported_copies`, `renamed_lights`, `template_repeats`, `ts_guids`, `comet_targets`, `remote_mappings` | 12,900 | Done (2026-12-19) |
| `psf-guard-import` | `commands/import`, `commands/export`, `commands/screen_fits`, `astrobin`, `wbpp_output`, `pixinsight`, `remote_upload_response` | 14,500 | Done (2026-12-19) |
| `psf-guard-sync` | `scheduler_sync`, `sync_plugin`, `sync_sequence`, `ts_sync`, `remote_audit`, `commands/sync` | 8,900 | Done (2026-12-19); the base of item 34's sync crate |
| `psf-guard-workers` | `workers`, `remote_work`, `seiza_install`, and the `noise-model` and `rc-astro` commands | 8,900 | Done (2026-12-19) |
| `psf-guard-backup` | `backup` and the `backup` command; the settings and scope stay in core as `backup_settings` | 3,600 | Done (2026-12-19) |
| `psf-guard-studio-pictures` | `studio_documents`, `studio_home`, `processing_setups`, `web_step_defaults` | 3,600 | Done (2026-12-19); it depends on `psf-stacking` and `psf-studio-core` only. Item 39 moves the server's Studio routes beside it |

What stays in core is what every part needs: the catalog and its key,
the job line and host traits, scheduling, settings and the registries.
The command-line commands go with the domain they run.

By the end of 2026-12-19 core was 24,600 lines. Before the frames
moved, the registry's settings types became core modules of their own
(`scan_rules`, `import_settings`, `wbpp_options`, `ts_sync_settings`),
so nothing left in core uses the frames crate.

`psf-guard-frames` held three domains that share frame identity. In
production code they depend one way: import uses frame identity, sync
uses both, and export uses import. Only tests called the other way.

1. **Sync** (`psf-guard-sync`): done. One column check and one table
   check in `psf_stacking::ts_schema` replaced seventeen copies, so frame
   identity no longer calls sync. The tests of removals that run a pull
   moved to `crates/guard/sync/src/frame_tests`, and the frames crate shares
   their fixtures under its `test-support` feature.
2. **Imports and exports** (`psf-guard-import`): done. The tests of
   frame identity that run an import, with the renamed-light fixtures,
   moved to `crates/guard/import/src/frame_tests`; the sync crate's and the
   server's tests use those fixtures under `test-support`.

Core now holds the catalog, the registry and its settings types, the
job line and host traits, scheduling, the analysis commands and the
small shared helpers.

Rules for each move:

- Rewrite every caller to the new crate path. Leave no `pub use` at the
  old path. A re-export is fine where it makes a crate's own API simpler
  to use, not to keep an old path working.
- Where a module reaches up into another domain, as `db_registry` does
  into imports and sync, replace the call with a trait in core that the
  upper crate implements, or with a plain type in core.
- A crate owns its build-time inputs. The quality crate reads the Seiza
  versions its caches record from the lock file in its own `build.rs`.

### Typed values at each crate's entry points

Many functions at crate boundaries take an `i32` project or target id,
a `&str` database id, or a `String` path. Give each a newtype in core
(`ProjectId`, `TargetId`, `ImageId`, `DatabaseId`) and a typed request
struct where a function takes several of them. Start with the domain
crates' public functions, since those are what item 35 exposes. Keep
the wire format unchanged: the newtypes serialize as the plain value.

Done on 2026-12-19:

- `psf_stacking::ids` holds `ProjectId`, `TargetId` and `ImageId`. They
  live in psf-stacking rather than core because the quality crate, which
  core does not reach, takes image ids too. Each serializes and binds in
  SQL as its plain `i32`.
- Every public function of the frames and quality crates that took a
  bare project, target or image id now takes the typed one, and
  `psf_guard_frames::error::Error::TargetNotFound` carries a `TargetId`.
  The comet routes read a `TargetId` from the URL path.
- The id fields of `psf_stacking::models` are typed, and the ids are
  carried rather than unwrapped: struct fields, map keys, SQL rows
  (`row.get::<_, ImageId>`), URL path parameters, query fields, CLI
  arguments (`FromStr`), wire structs and the MCP tools' parameters
  (the `schema` feature describes each id as a plain integer). The
  browser's types still read `number`.
- `StackTarget` is the target a stack group belongs to: a target's own
  id, or the project id negated for a mosaic's group. Stack groups,
  stack indexes, sky previews and stack alerts key on it;
  `StackTarget::from(target)` names a target's own group, and
  `target()` gives the real target back, `None` for a mosaic.
- Director's reads of the rig database (mosaic panels, measured frames,
  imported drafts, plan removal and the plans list) and project and
  reject removal carry typed ids. Stored tombstones keep `i64`, since a
  damaged catalog can hold an id beyond `i32`;
  `RestoredFrame::as_removed` converts one for cache cleanup.
- Flat-group light angles and `PixelSolves` take `ImageId`.
- `psf_stacking::ids::DatabaseId` is a catalog's id in the registry. It
  serializes and binds in SQL as its text, and the browser's types read
  `string`. The registry entries, catalog contexts, `AppState`'s open
  databases, URL path extractors, host traits, wire structs and caches
  carry it. `DbRegistry::find` and `AppState::get_database` also accept
  text, such as a command's argument or a sync endpoint.
- The job line's `CatalogWork` names its own `Key`: a `CatalogKey` for
  work on one catalog file, a `DatabaseId` for work on one registered
  database, and a `String` for the fixed job names. Lookups borrow the
  key.
- Some ids stay text on purpose:
  - A sync endpoint is a catalog id or `ts:<slug>`, so the sync
    requests, peer ids and flat-history scopes keep `String`.
  - A bundle's sender label may be a file name, and the remote audit log
    records `-` for an unknown catalog.
  - The star-detection pairing and Director plugin snapshots receive a
    Director catalog's UUID as well as a registry id.
  - `validate_slug` checks text before it becomes an id.
  - The stacking engine, psf-studio-core, director-core and the backup
    crate take `&str`; their callers pass `as_str()`.
- Two places keep plain numbers by design:
  - The stacking engine (`psf_stacking::stacking`, `workspace`) takes
    `i32`, because PSF Studio's workspaces fill `PreparedFrame.target_id`
    with a panel number and `image_id` with a file number, and
    `CheckpointIdentity.target_id` holds a group number. PSF Guard
    converts its typed ids where it builds the engine's frames, in the
    stack-preview build set and remote channel.
  - Director's night plans, schedule views and Target Scheduler levers
    keep `i64` ids, because `director-core`'s scheduler, which the N.I.N.A.
    plugin also runs and which does not depend on psf-stacking, works in
    `i64`.

### An error type for each domain crate

Item 16 gave typed errors to the places that chose by PSF Guard's own
text. Each domain crate from item 35 gets one error enum for its public
functions, with variants a caller can act on, and the API maps it to an
`AppError` in one place. Functions inside a crate may keep `String` or
`anyhow` errors where no caller chooses by them.

Started and done on 2026-12-19:

- `psf_guard_frames::error::Error` replaces the HTTP `AppError` in the
  comet target and remote mapping functions, and the `Stopped` and
  `StaleRemovalPlan` markers that the server found by downcasting a
  reject removal's `anyhow` error. One `From<Error> for AppError` maps
  it.
- `psf_guard_backup::Error` tells a stopped backup (`Cancelled`) from a
  failed one at `write`, so the backup job matches a variant.

- `PreferencesError` in core's user preferences tells a document over
  the size cap (`TooLarge`) from other failures, so the preferences
  route matches a variant.

Checked later on 2026-12-19: no caller chooses by an error of the sync
or import crates, so neither needs an error type yet. The server does
choose by five markers of its own sync code: `PreviewStopped` and
`StaleSyncPreview` (`scheduler_sync_run`), `SyncSnapshotContention` and
`SnapshotStopped` (`sync_preview`), and `LiveDestinationCatalogAccess`
(`remote_sync`). Item 34 moved them, and every check of them, into the
sync crate (`scheduler_sync_run`, `previews` and `bundle`), which turns
them into HTTP answers itself. No caller outside the crate chooses by
them, so they stay markers inside the crate and the sync crate has no
public error type (checked 2026-12-20). `sqlite_copy::Cancelled` stays a
public marker because Target Scheduler sync uses it for its own stops.

### Small traits between the crates

The planner and stack previews reach the server through the small host
traits in `crates/guard/core/src/host.rs`, not through `AppState`. Do the same
for the domain crates: each trait covers one need, such as
`InteractiveWork` or `ComputeBudget`. No trait collects every need of a
crate. A shared handle is a named type, not a bare `Arc`.

`StackHost` is the first to divide. On 2026-12-19 it had 18 methods;
outside its tests the crate calls most of them from one or two files:

| Group | Methods | Where the crate calls them |
|---|---|---|
| The crate's own state | `stack_previews`, `auto_stacks`, `workers` | throughout (305, 18 and 21 calls) |
| Studio pictures | `lock_studio_documents`, `refuse_studio_write_during_move`, `studio_folder` | `studio_render` (9 calls in 6 files) |
| Outside stacking runs | `record_wbpp_cut_off`, `restore_wbpp_queue`, `wbpp_journal_entries` | `wbpp_stacks` and its queue (3) |
| Previews | `preview_encoding`, `preview_status`, `queue_master_preview` | `calibration_masters` and `stretch` (3) |
| Catalogs | `all_databases`, `catalog` | the janitor, the extractor and sweeps |
| Maintenance | `quality_paused`, `sweep_masters`, `noise_model_install` | `automatic`, the janitor and `rc_astro` (4) |

The plan: `StackHost` keeps the first group. The Studio group becomes a
trait in `crates/guard/studio-pictures`, which the server's Studio routes use
too once item 39 moves them there. The outside stacking run's methods
become a trait beside its queue entries in core. The others become small
traits in `crates/guard/core/src/host.rs`. Each function names the traits it
uses, so a change to one group rebuilds and retests only its callers.

Done on 2026-12-19. `StackHost` keeps `stack_previews`, `auto_stacks`
and `workers`, and requires the small traits:

- `psf_guard_studio_pictures::host::StudioHost` for the Studio group;
- `psf_guard_core::wbpp_options::WbppRuns` for outside stacking runs;
- `psf_guard_core::host::PreviewQueue` for previews, with
  `MasterPreview` moved to `psf_guard_core::preview_generation`;
- `StackCatalogs` and `StackUpkeep` in the stack-preview crate's `host`
  module, not in core: they return the crate's `StackCatalog` and the
  workers crate's install state, which core does not know.

Functions that use one group ask for that trait alone: the Studio
picture loaders and the Studio sweep's `live_documents` take a
`StudioHost`, and a master preview's `generation_status` takes a
`PreviewQueue`. The rest still take `StackHost`, because they also reach
the crate's own state or a person's work.

### Divide PSF Studio and PSF Guard in the repository

On 2026-12-19 PSF Studio's code was in four places: the `studio/`
workspace, `crates/shared/psf-studio-core` and `crates/shared/psf-studio-scene`, the
server's Studio routes (`src/server/studio_*`, 2,800 lines), and core's
Studio picture modules (3,500 lines). Make the division visible:

- Move the server's Studio routes and core's Studio picture modules into
  one crate that PSF Guard's server mounts and PSF Studio can read.
- Keep the crates both products build under `crates/`, and keep
  `scripts/check-studio-scene-deps.sh` passing.
- State in `CLAUDE.md`'s repository map which crates each product builds.

Later on 2026-12-19 core's Studio picture modules became
`crates/guard/studio-pictures` (item 35), so the server's Studio routes are
what is left: `studio_home` (1,217 lines), `studio_connect` (865),
`studio_documents` (501), `studio_flow` (183) and their route list (91).
They read the server's Studio state (`studio.home_moves`, `connects`,
`documents_write`), server sign-in for connecting PSF Studio, the
registry file and the storage roots. The plan:

1. Move the server's Studio state group into `crates/guard/studio-pictures`,
   with a `StudioHost` trait for the rest: the registry file, sign-in and
   stopping. It extends `psf_guard_studio_pictures::host::StudioHost`,
   which item 38 made from `StackHost`'s three Studio methods, so stack
   previews' Studio renders and the Studio routes share it.
2. Move the routes beside it, taking a catalog through a route
   extractor as stack previews do (`RouteCatalog`).
3. List in `CLAUDE.md` which crates each product builds.

Step 1's state is done on 2026-12-19: `psf_guard_studio_pictures` keeps
`StudioState`, with the connects waiting for approval (`connects`), the
folder moves (`home_moves`) and the write lock, and their unit tests.
The server's `AppState` holds one.

The picture routes followed the same day: `document_routes` in
`psf_guard_studio_pictures` serves `/studio-documents` for any server
that implements `StudioHost`, taking the catalog through its
`StudioCatalog` extractor. `StudioHost` gained `studio_home` and
`forget_studio_renders`. The route that answers a picture as color
processing, and `studio_flow` with it, moved to the stack-preview crate,
whose color types they use. The connect routes followed:
`connect_routes` serves `/auth/studio/*` for any server that implements
`StudioSignIn`, which covers the waiting connects, whether sign-in is
on, spending a sign-in attempt, and minting and revoking a Studio token.
`bearer_token` moved to `psf_guard_core::auth_registry`. Last, the
folder routes: `folder_routes` serves `/studio-home` for any server that
implements `StudioFolders`, which adds the Studio state, the storage
folders, the database-management gate and the registry file's lock to
core's `InteractiveWork`, `ServerRuntime` and `ServerSettings`.
`require_registry_path` moved to `psf_guard_core::host`, and
`same_folder` and `overlaps` to `psf_stacking::hosted` beside
`normalized`. Two folder tests that need the server's whole state stay
in the server (`studio_home_tests`).

Step 3 is done: `CLAUDE.md`'s repository map states which crates PSF
Studio builds. Of `src/server/studio_*`, only those two test modules
remain: `studio_documents_tests` and `studio_home_tests`.

### Group the PSF Studio app's modules

Done on 2026-12-15. `studio/app/src` had 84 files in one folder. 77 of them
are now in nine folders by what they are for: `canvas`, `canvas_tools`,
`controls`, `panels`, `pictures`, `processing`, `server`, `stacking` and
`video`. A comment above the module list in `studio.rs` describes each
folder. The modules are still children of `studio`, declared there by path,
so no module's name changed. Beyond the declarations, three paths to
included files changed.

Still open: `studio.rs` (4,350 lines) is not split, and `panels` has 20
files.

### Trim the PSF Studio design record

Done on 2026-12-15. `docs/design/psf-studio.md` was about 9,600 lines,
written as dated sections in the order the parts were proposed and built.
It is now about 6,200 lines in sections by subject, with one list of what
is open and one list of what was decided against. About three quarters of
its lines are the earlier text unchanged. The proposals as first written,
the measurements on real pictures and the order of the work are in the
file's history.

Nothing moved to `studio/README.md`. Compared by heading, the guide
already covers what the record described for a user.

Still open:

- `studio/README.md` is about 4,200 lines and is not split by task.
- The record still describes some pages in the detail of a guide: the start
  page, the top bar and the loupe. That text can move when the guide is
  split.
- The kept text was not checked line by line against the code. A statement
  that was already out of date before the trim is still there.

### Pass a request struct in place of a long argument list

Done (2026-12-16). No function in either workspace carries
`#[allow(clippy::too_many_arguments)]` now, so clippy refuses a new function
with more than seven arguments. Arguments that travel together are named
structs, such as a stack's location, a color job's plans or a slider's
value. A function whose caller already had a struct takes that struct:
the stretch run takes its `ProcessingSpec`, and the reference choice its
`GroupJob`. `line_work::submit` is gone; its three callers build the line
entry themselves. Some allowances were on functions with seven arguments or
fewer and were only removed.

## PSF Guard's oldest code

The largest files that date from August and September 2025 and still
change every week are `crates/shared/psf-stacking/src/db.rs`, `src/cli.rs`,
`src/cli_main.rs`, `crates/guard/core/src/config.rs`, `crates/guard/quality/src/grading.rs`, and the server's
`handlers.rs`, `api.rs`, `state.rs`, `database_context.rs` and `mod.rs`.

### Remove leftovers

Done on 2026-12-15:

- Five modules in `src/` each only re-exported a module that had moved to
  `seiza-stars`. Callers now use the `seiza_stars::` paths, and the five
  modules are deleted. `params_for_frame_path`, which chooses Hocus Focus
  settings from a frame's headers, is in `crates/guard/quality/src/star_detection/`.
- `src/test_star_detection.rs` had seven tests on synthetic frames. The
  five that had been ignored since 2025 are deleted. The two that run are
  in `crates/guard/quality/src/star_detection/synthetic_tests.rs`, with the same noise on every
  run.
- Log lines no longer start with emoji.
- `grading.rs` and `image_analysis.rs` each defined an `ImageStatistics`.
  The grader's row for one light is now `LightStatistics`.
- Both workspaces, the Dockerfile and the workflows pin Rust 1.100.1. The
  PSF Guard workspace pinned 1.99.1 and PSF Studio 1.100.0. Every crate
  declares Rust 1.100, and the RPM spec requires 1.100.0, which Fedora 44
  ships. The crates declared 1.89 or 1.90, which was lower than Seiza
  accepts, and PSF Studio's crates declared nothing. PSF Guard and PSF
  Studio are applications, so they declare the Rust they are built with
  and do not support older ones.

Not changed:

- `src/lib.rs` re-exports the modules of `psf-stacking` and
  `psf-studio-core` at their old paths. Several thousand callers use those
  paths, and the contributor guide gives them.
- The commands print marks such as a warning sign in front of some lines
  (30 lines in four files). That text is part of the commands' output.

### One function for each command

`main` in `src/cli_main.rs` was one function of 2,305 lines that matched 50
commands, and `src/cli.rs` declares their arguments.

Done on 2026-12-15: each command whose code in `main` was longer than 12
lines has a `run_` function in `src/cli_main/`, in a file for its group
(`catalog`, `rejects`, `analysis`, `studio`, `sync`, `server`). That is 26
commands. A command with four or more options takes them as a struct, such
as `ExportArgs`, declared in `src/cli.rs`. `main` is 321 lines: it calls
those functions and still contains the 24 short commands. The code moved
without changes, and every command's `--help` text is the same as before.
Each kind of sync (`remote`, `grades`, `pull`, `planning`) has a function
of its own, and `run_sync` only chooses one.

The argument structs moved out of `src/cli.rs` into `src/cli/`, in a file
for each group of `src/cli_main/`. `src/cli.rs` keeps the command list,
the options several commands share and the tests: 1,175 lines, from
2,693. The `run_` functions and the argument structs stay out of
`crates/guard/core/src/commands/`, because the server calls the code there too, and the
command line's parsing does not belong beside it.

Done on 2026-12-16: the 24 short commands moved out of `main` the same
way. Eleven of them have four or more options and now take an argument
struct. `main` matches each command to one call, either a `run_` function
or, for a command that only passes its options on, the function in
`crates/guard/core/src/commands/`. The helpers `main` kept moved to the group that uses them.
`src/cli_main.rs` is 126 lines and `src/cli.rs` 866. Every command's `--help` text is the same as before.

### A router and handlers for each part of the API

`api_router` in `src/server/mod.rs` was one function of 999 lines that
registered 293 routes, and `src/server/handlers.rs` had 2,785 lines for
calibration, astrometry, databases and projects together.

Done on 2026-12-15:

- The routes are in `src/server/routes/`, one file for each part of the
  API: `auth`, `status`, `settings`, `databases`, `remote_sync`,
  `astrometry`, `catalog`, `projects`, `images`, `rejects`, `calibrations`,
  `stack_previews`, `studio` and `transfer`. A file's `routes` are served
  under `/api` and its `db_routes` under `/api/db/{db_id}`. `api_router` is
  22 lines: it adds the routers that other modules build and the layers
  that apply to every route.
- The files follow the URL, not the handler's module, because one part of
  the API calls handlers from several modules. The calibration routes call
  handlers in 12 modules.
- The handlers that were left in `handlers.rs` are in
  `src/server/handlers/`: `calibration_routes.rs`, `astrometry_routes.rs`,
  `database_routes.rs`, `project_routes.rs`, `quality_backfill_routes.rs`,
  `cache_routes.rs` and `error.rs`. `handlers.rs` is 170 lines.

Every route's registration is unchanged, and the built router has the same
paths and methods as before.

Done on 2026-12-16:

- Every response the browser reads that was built with `json!` has a
  struct, which [Generate the browser's API types](#generate-the-browsers-api-types)
  can export: the Director collaboration connections, sign-ins, background
  work, transfers and contribution reports, a project's imported shares,
  the target, project and exposure plan updates, and a frame's statistics.
  `{"updated": true}`, `{"deleted": true}` and `{"saved": true}` are
  `api::Updated`, `api::Deleted` and `api::Saved`.
- The `json!` calls left are not browser responses: MCP tool results, the
  Director protocol answers a rig reads, requests sent to a collaboration
  server or a chat service, cache keys that are hashed, and tests. About
  320 of the 400 were in tests and MCP tools.
- `update_database_route` checks the request, applies the connection
  settings, scans the remote upload layout, applies the folders and import
  settings, and puts the new database in place, each in a function of its
  own. It is 80 lines.
- `director`, `backup_job` and `workers` keep their routers beside their
  handlers: their routes are each under one prefix. The other parts stay in
  `src/server/routes/`, where a file follows the URL.

### How the server reaches a database

Each database has one connection behind a mutex
(`DatabaseContext::db`), so one request reads at a time. Some handlers,
such as `get_calibration_library`, lock the connection on the async
thread. SQL is written in 147 files, and `db.rs` is one type of 2,305
lines.

Proposed: several read-only connections and one writer for each database,
reached through one function that runs the work off the async threads,
and each domain's SQL in a module of its own.

Proposed on 2026-12-20 in [How the server reaches a catalog](database-access.md):
a `CatalogStore` for each catalog with one writer, read-only connections on
catalogs that use write-ahead logging, and `read` and `write` functions that
run the work off the async threads. Direct Target Scheduler access is
deprecated, so the design does not plan for N.I.N.A. opening a catalog
while PSF Guard runs.

### Typed errors where a caller chooses by the error

531 functions return `Result<_, String>` and 373 call sites turn an error
into text with `map_err`. Twelve types derive an error. Where a caller or
the API has to tell one failure from another, as in import, sync and
jobs, give the module an error type. Do this when a change touches the
module; do not replace the strings in bulk.

Done on 2026-12-16 for every place that chose by PSF Guard's own text:

- A worker task that no connected worker takes ends with
  `WaitError::NoWorker`, and a remote stack reads that variant.
- A processing step that cannot run returns `StepUnavailable`, with the
  provider's readiness and remedy. A stack's processing is run again
  later only when a worker could bring the missing tool.
- A model download part reports whether it was installed already.
- The storage notes at start are `StorageNote::Moved` or
  `StorageNote::Problem`, logged as information or a warning.
- The final pass makes its scratch folder before it calls Seiza, so only
  Seiza's own messages are read.
- An API refusal can carry a `code`: `changed` when a record changed
  since the page read it, `rig_mode` when the rig's mode does not take
  the request. The night overrides tell their two 409 answers apart by it.

- A worker's failure carries a `cause` in the worker protocol:
  `inputs` when the task's inputs decide it, such as a mosaic whose
  frames joined from too few panels (`ChannelError::IncompleteMosaic`).
  This server does not run such a task or stack such a channel itself.

Still read as text, because the text comes from elsewhere:

- Seiza's scratch-folder failures
  (`final_integration::is_scratch_failure`). They need an error variant
  in Seiza.
- SQLite's "no such table" in `master_records.rs`.

Some pages also match words in a reason that is not an error: removing a
reject whose file backs another frame, and the flat groups' drift notes.
A `code` would serve them too when those answers change.

### Group the server's shared state

`AppState` had 53 fields, 17 of them locks. Group the fields that change
together, such as the registry, the caches and the jobs, into types with
their own methods.

Started and done on 2026-12-16. `AppState` had 34 fields, 5 of them locks. The
groups are in `src/server/state/groups.rs`:

| Field | Has |
|---|---|
| `registry` | The registry file's path and the locks for it and the files beside it |
| `access` | Sign-in, trust of callers without a session, database management and the site banner |
| `installs` | Catalog, model and sky map installs |
| `studio` | Studio connects, document saves and home folder moves |
| `transfers` | Transfer previews and the lock that applies one at a time |
| `remote` | Pairing codes, remote sync exports and preview jobs, the audit log, and what N.I.N.A. Sync reports |
| `work` | The worker policy, the worker budgets and the interactive jobs running |

`AppState` keeps `lease_workers`, `begin_named_interactive_job` and
`wait_for_interactive_work`, which read `work`.

Done on 2026-12-16: two more groups. `AppState` has 20 fields, 3 of them
locks.

| Field | Has |
|---|---|
| `image_previews` | How previews are encoded, whether they default to colour, what pre-generation makes, and the queue that makes them on request |
| `jobs` | The job managers: stack previews and their automatic refreshes, workers, automatic imports, backups, Target Scheduler imports, the queue of external stacking runs and their storage cleanup, catalog jobs, the previews where the newest request wins, the storage passes' budget and the jobs route's cache |

`catalog_jobs` is `jobs.catalogs` and `jobs_cache` is `jobs.route_cache`;
the other job managers kept their names.

### Group the browser's components and styles by page

`static/src/App.css` has 8,444 lines, and 151 components were files in
`static/src/components/` itself.

Done on 2026-12-15: every component, helper and style file that was in
`static/src/components/` itself is in a folder for its page, and each test
is in the `__tests__` folder beside the component it tests.
[Where a component goes](../../static/README.md#where-a-component-goes)
lists the folders. The files moved without changes other than their import
paths, and the built JavaScript and CSS are byte for byte the same as
before.

Also done on 2026-12-15:

- `App.css` keeps the theme tokens and the page's base rules, 299 lines. The
  other rules are in 28 files in `static/src/styles/`, one topic in each.
  `App.tsx` imports them in the order their rules had, so each rule keeps
  its place and the built files are byte for byte the same.
  [Styling](../../static/README.md#styling) explains where a new rule goes.
- `client.ts` (4,799 lines, 393 methods) is a file for each part of the API
  in `static/src/api/endpoints/`, named as the server's route files are.
  `types.ts` (6,546 lines, 537 declarations) was split the same way, and
  its types are now generated (see
  [Generate the browser's API types](#generate-the-browsers-api-types)).
  `apiClient` and `src/api/types` are imported as before. [API Integration](../../static/README.md#api-integration) explains
  where a new method and its types go.

Open:

- The rules in `static/src/styles/` are grouped by topic but are not yet
  beside the components they style. Moving a file's rules into a
  component's stylesheet changes their order, so compare screenshots of the
  page when doing it.
- `settings` has 72 files and `stacks` 48. A folder for each Settings
  section would be the next division.

Left as it is: `chrono` has 216 uses and `jiff` has six, all for the
local times in tonight's plan. Moving either to the other changes many
lines for little gain.

## Features missing in PSF Studio

### Starting values measured from the picture

Proposed on 2026-12-09 in a few lines of the PSF Studio design record
(under *Starting values and checks*). Written out on 2026-12-17 for a
decision; nothing is built.

A new step starts with the values in `step_defaults.rs`. Some of those
values should depend on the picture, and today they are fixed:

- **Deconvolution's star width.** A new step starts at 3.1 pixels. The
  same width is fixed in other places too: 3.1 in the server's stack
  previews, 3.0 in the server's Studio flow, and 2.5 where a store is
  prepared. Seiza's `DeconvolutionConfig::conservative` takes the width
  as an argument because it should be measured. A width wider than the
  stars sharpens too hard and rings; a narrower one does little.
- **Black point.** A new step makes 0.1 of the brightness black. On a
  picture whose sky sits above 0.1 after its stretch, that leaves the sky
  grey. On one whose sky sits well below, it cuts faint light.
- **Noise reduction.** The tool's own default strength applies whatever
  the input's signal over noise.
- **Scales.** Background extraction's **Scale** and **Object
  protection**, Multiscale HDR's **Scale** and Local histogram
  equalization's radius do not depend on how large the object is in the
  frame.

#### Proposal

One function beside `starting_settings`:
`measured_settings(operation, evidence) -> Option<Value>`. `evidence` holds
what was measured about one input or the picture. Each field is optional:

- the sky's level and the noise of one pixel (`signal_noise::SkyNoise`,
  from Seiza's `frame_noise` and `sky_level`);
- the stars' width, as the middle of Seiza's PSF field
  (`seiza_deconvolution` reports each channel's FWHM range);
- the share of samples at black and at white after the input's stretch;
- the catalog object's size in pixels, from its size and the plate scale.

When a measurement is missing, the step starts with the fixed value, as
grading does when evidence is missing. A measured value is written into
the step when the step is made, so the picture opens the same way next
time. Nothing is measured again without a person asking.

Values are measured from pixels, not from headers: a frame's recorded
HFR or the catalog's FWHM may help as a check, but the stack's own stars
decide.

Order of work, one pull request each, each value tried on real stacks
before it replaces the fixed one:

1. **Deconvolution's star width**, measured from the input's stars. All
   four fixed widths above take the measured one. Compare on the same
   stacks: the stars' width after deconvolution, and Seiza's check of the
   stars' profiles for ringing.
2. **Black point**, set from the sky's level and noise after the stretch,
   so that the sky's noise stays above black. Compare the share of sky
   samples at black.
3. **Background extraction's Scale and Object protection**, from the
   object's size, so that the model does not take the object for sky.
4. **Noise reduction** and the multiscale scales, only if steps 1 to 3
   show that measured values do better than fixed ones.

A value stays fixed if it does worse than the fixed one on any of the
stacks it is tried on. No new threshold is chosen in this work: a value
is measured and used, or it stays fixed.

The browser's editor reads fixed values from
`static/src/generated/stepDefaults.json`, which cannot hold values for one
picture. A measured value therefore has to come from the server for the
stack at hand. The server can measure each stack once, when the stack job
builds it, and store the evidence beside the stack. The editor then reads
stored numbers, and no request handler measures anything.

#### Decisions

Decided on 2026-12-17: start with Deconvolution's star width alone.

Tried on 2026-12-17, on the 56 distinct source stacks of the PSF Studio
pictures on one computer. Seiza's PSF field (`seiza_stars::PsfField`)
measured the width at the frame's centre in 0.2 to 1.6 s:

- 53 stacks gave a width, mostly 2.0 to 2.7 px, and one gave 4.8 px.
  3 color stacks had too few isolated, unsaturated stars and would keep
  3.1 px.
- With Seiza's conservative settings (4 iterations, amount 0.35), the
  measured width and 3.1 px gave stars within 0.05 px of each other after
  deconvolution on most stacks, and neither left a dark ring around
  stars. On 4 stacks the measured width left stars 0.03 to 0.29 px wider.
- With 20 iterations at full amount, on 11 of the stacks, the measured
  width left a smaller dark ring on 8 but wider stars on 4.
- The 4.8 px stack measures 3.1 px in its central 2,048 pixels. The
  field fitted over the whole frame does not describe the centre there.

So a measured width is not better than 3.1 px on every stack, and the
starting width stays fixed. Two ways forward, neither started: measure
the width over the part of the picture the step sees, or let the step
deconvolve with Seiza's measured PSF field (`deconvolve_field`), which
follows the stars' shape across the frame instead of one Gaussian width.

The Black point was built next, on 2026-12-17 (#1319). PSF Studio adds a
new Black point at Amount 0, samples its place, which is then its input,
and sets Amount 2.7 standard deviations of the sky's pixels below the
sky, in the darkest channel
(`signal_noise::patch_sky_spread`, `step_defaults::measured_settings`).
The sky is the median of the pixels in the darkest tenth of 8 px blocks;
blocks entirely at 0 are left out as empty edges. On the same 56 stacks,
after the default Layered stretch and sampled as Studio samples:

- Amount 0.1 turned 12 to 98% of the sky's pixels black on 50 stacks.
- The measured Amount turned at most 0.6% black on 47 stacks, and was 0
  where the stretch had already put the sky near black.
- On 3 stacks with a very smooth sky it turned 2.4 to 2.8% black, where
  0.1 turned 1.5 to 1.7%: about one point more, for a darker sky.

Taking the sky's level from `patch_sky` instead put the black point above
the sky on a third of the stacks: its noise term comes from differences
of block means, which stars inflate.

The measurement is PSF Studio's, from the sampling it already makes for
the histogram. A Black point added from PSF Guard's web page still starts
at 0.1; giving the web editor measured values needs the server-side
evidence described in this section's plan.

Open:

1. Should the inspector mark a measured value, for example with
   "Measured: 2.7 px" under the slider, and offer a button that measures
   again?
2. When there is no evidence, such as no stars found, should the step
   start with the fixed value without a note, or with a note that says
   the value was not measured?
3. On the server, should the evidence be measured as part of every stack
   job, which adds a star detection pass to each stack, or only when the
   editor first asks for it, as a job of its own?

Tried on 2026-12-18 for step 3, Background extraction's Scale and Object
protection; nothing is built:

- Only the Multiscale model has these settings. A new Background
  extraction starts with the surface model of the default setup, so a
  measured Scale would apply only after a person picks Multiscale.
- Seiza starts Multiscale at Scale 0.125 of the longer side and Object
  protection 1, the most, so Object protection has no room to go up.
  Objects smaller than about half of Scale stay out of the model.
- A picture's object is already known: Studio keeps the first stack's
  plate solve in the sources folder and lists the catalog's objects on the
  picture, largest first (`sky_objects::objects_on`). The Scale that keeps
  the largest object on the picture out of the model is four of its
  longer half-axes over the picture's longer side, within Scale's range.

On the 5 distinct stacks of the PSF Studio pictures on one computer that
have a kept solve, the largest object spanned more than a third of the
picture each time, so the measured Scale was 0.5, the most. Against 0.125:

- The share of the object's brightness the model took fell on 3 stacks
  (0.78 to 0.17, 0.70 to 0.29 and 0.56 to 0.43). It rose from 0.84 to 0.86
  on one where the largest object is a dark nebula, and could not be
  measured on the last.
- The spread of the sky after subtraction, from the medians of 64 px
  blocks away from every object, rose from 5.0 to 6.7 on one stack and
  was nearly the same on another. A larger Scale follows less of a
  gradient. On the rest too little sky lies away from the objects to
  measure it.

So a measured Scale is not better on every stack, and Scale stays fixed.
Step 4 was to follow only if steps 1 to 3 did better with measured values;
only the Black point did, so this work ends with the Black point.

### Seiza's star removal

Seiza 0.72.2 added a star removal model, `starless-v1-x74`. PSF Studio's
Star removal step runs StarXTerminator or StarNet, so a person who owns
neither has no star removal. Offer the Seiza model as a third choice,
installed from **Settings** like the noise and sharpen models.

Built on 2026-12-15. **Settings** installs **Seiza star removal model**,
and a **Star removal** step lists it under **Stars**; see
[Remove stars with the Seiza star removal model](../../studio/README.md#remove-stars-with-the-seiza-star-removal-model).
The decisions made while building it, which a person has not confirmed:

- The model needs the plate solution of the first stack, and the tools stop
  with the reason when there is none. On its detector's stars alone the
  model left most stars in place.
- The model's step runs before the stretch only. On stretched layers it
  removed next to nothing.
- Studio shows the starless image and the stars, as the other tools give
  them. Spikes go with the stars, and a catalogued galaxy stays in the
  starless image.

Still open:

- PSF Guard's server and workers do not run the model. A picture with the
  step shows on the web once PSF Studio has run it.
- A note from a run, such as an object catalog that could not be read, is
  stored with the result and not shown.
- Diffraction spikes and galaxies as layers of their own, if they are
  wanted.

### Rejection and coverage maps

Asked for on 2026-12-09. PSF Guard writes a stack's rejection and coverage
maps with the stack and shows them on the stack's card; see
[Coverage and rejection maps](../STACKING_PREVIEWS.md#coverage-and-rejection-maps).

PSF Studio downloads the maps with a server picture's stacks, reads the
maps its own stacker wrote, and shows both on an input's **Stack** row; see
[See a stack's coverage and rejection maps](../../studio/README.md#see-a-stacks-coverage-and-rejection-maps).

Not built:

- **The maps in a pane.** The maps are block means on at most 128 by 128
  cells, drawn in the inspector. A map on the canvas, lined up with the
  picture, needs the maps at the stack's resolution and a place in the
  picture's store.
- **Maps for a channel the server split from a color camera's stack.** The
  server builds each band as a stack of its own, without maps. PSF Studio
  shows the color stack's maps only for a stack it split itself.
- **Maps for a stack fused from several files.**

See [Rejection maps from PSF Guard](psf-studio.md#rejection-maps-from-psf-guard).

### Other items

- **Updates for PSF Studio on its own.** Studio shows that a release is out
  and opens the release page. It does not install the update.
- **PSD/PSB export.** Not started.
- **Names for stacks with no recorded exposure length.** A filter's
  several stacks are named for their exposure length when PSF Guard
  recorded one. Master lights made in another program are still numbered,
  as in “R 2”, and so are a set's groups and sums.
- **Masks for background extraction.**
- **An HDR canvas on Linux.**
- **Unchecked work.** One recipe has been compared with a finished picture
  of the same data; the others have not. The Windows video encoder has not
  run on real hardware.

## Features missing in PSF Guard

- **Marking a defect on frames.** A dust shadow that moves between frames is
  marked on the affected frames, and the stack rejects it there.
- **Issues:** [#1219](https://github.com/theatrus/psf-guard/issues/1219),
  [#1288](https://github.com/theatrus/psf-guard/issues/1288) and
  [#1290](https://github.com/theatrus/psf-guard/issues/1290) were items 20
  to 22 in the [order of work](#order-of-work), and all three are closed.
  These stay open outside the plan:
  [#1047](https://github.com/theatrus/psf-guard/issues/1047), a generalized
  mosaic stacker;
  [#945](https://github.com/theatrus/psf-guard/issues/945), a frame query
  language; and
  [#309](https://github.com/theatrus/psf-guard/issues/309), samples
  normalized to 0..1 instead of a 16-bit scale.
- **Stacking each night apart.** Draft pull request
  [#1040](https://github.com/theatrus/psf-guard/pull/1040).

### Fix every target's position at once

[#1219](https://github.com/theatrus/psf-guard/issues/1219): a catalog built
from existing frames can store targets in the wrong place, so frames that
solve on their target are marked “Target outside frame”. **Fix target
position** corrects one target (see
[Fix a target stored in the wrong place](../ASTROMETRY_QUALITY.md#fix-a-target-stored-in-the-wrong-place)).
On 2026-12-16 the reporter asked for a way to fix them all, because they
imported a whole library and have many projects. Wanted: a button in each
database's Settings that fixes every target's position at once, with a
preview of the targets it would move before it changes any.

### Calibration limits that suit the frame's level

[#1288](https://github.com/theatrus/psf-guard/issues/1288): a dark is
graded poor for noise 6.00 ADU while the frame panel's Session column shows
5.51 ADU, so the limit looks like half an ADU. The checks are not fractions
of the level. A dark's level is measured in the quietest peer's spread, and
its noise is compared with the median of the peers without stray light,
which can come from other nights. In that case the median was about
3.95 ADU, and the Session column showed a night whose darks mostly sat
above the quietest one. Make each finding give the number it was compared
with, in Seiza's finding text, so the panel shows the comparison the grade
made. If darks then still read as too strict, look at limits in ADU near
the sample step.

Built on 2026-12-17: Seiza's `Finding` gained `reference`, and its text
reads, for example, `noise 1.52 times the median of 3.95 among its peers
without stray light`. The limits are unchanged.

Built later on 2026-12-17 (theatrus/seiza#628): darks are still compared
with the quietest one, but **Dark stray light** defaults to Suspect 2 and
Poor 4 pixel spreads, and a rise of fewer than five sample steps is never
flagged. Noise is flagged only when it adds at least one sample step. On
real darks from several rigs, every night without a light leak grades Ok,
and every leak of 17 ADU or more grades Poor.

### Very large libraries

[#1290](https://github.com/theatrus/psf-guard/issues/1290): with no project
selected, Images loads at most 10,000 lights, though the catalog has more
than 18,000. Showing them all at once would make the browser and the
server slow or run out of memory. Load the Images list in pages, or as the
user scrolls, and check that the server builds each answer without reading
the whole catalog into memory. Check Sequence, the Library and the quality
summaries on a catalog of this size as well.

Built on 2026-12-17 and measured on a catalog of 20,973 lights: Images reads
the lights in pages of 5,000, each answered in about 40 ms, and draws only
the cards near the view once it shows more than 2,000. The page went from
733,375 elements to about 4,200. Still open: the 30-second refresh reads
every page again, though unchanged data redraws nothing. Sequence draws
one target's frames at a time, so it was not changed.

### Act on many calibration frames at once

[#1335](https://github.com/theatrus/psf-guard/issues/1335): a library with
many unusable calibration frames, such as flats graded too dim, has to be
handled one frame at a time, and the frames' files stay in the folders.

A flat graded Poor already stays out of masters and exports. What is
missing is acting on many frames at once, and moving their files. Chosen
on 2026-12-18 and done the same day in
[#1347](https://github.com/theatrus/psf-guard/pull/1347), all three steps:

1. On the calibration page, filter frames by reason, such as **too dim**,
   beside the grade filter.
2. Keep out every frame the filter shows, after a confirmation that counts
   them. Each frame then shows **Kept out by hand**, as **Keep out** does
   for one frame.
3. Let the reject archive take calibration frames kept out, with a dry
   run, no overwrites and a restore, as it does for rejected lights
   ([reject archive](reject-archive.md)).

PSF Guard never deletes raw frames, so the archive moves files rather than
deleting them. Deleting files as well was not chosen.

## Rigs and planning

Issues filed on 2026-12-17, most of them from running five rigs through
the MCP server, and rig cards for **Rigs › Live**. Each issue has the
details and what done means; this section lists what decides the order.

### List projects that have no frames

[#1307](https://github.com/theatrus/psf-guard/issues/1307): `GET /db/{db}/projects`, `/projects/overview` and the
`list_projects` tool leave out every project with no frames yet, including
active ones, while `get_rig_scheduling` counts them. New projects are the
ones that most need setting up, so list every project and make a
frames-only list an opt-in filter. Items 24, 27 and 28 read the same lists.

### Smart exposure order on each project

[#1306](https://github.com/theatrus/psf-guard/issues/1306): the project routes do not return `smartexposureorder`, and
`update_project` answers `updated` for a field it ignores. Return and
accept the field, make `update_project` refuse unknown fields by name, and
check that the rig scheduling comparison and **Apply** cover it.

### Target Scheduler templates in Firefox

[#1300](https://github.com/theatrus/psf-guard/issues/1300): in Firefox, Settings is narrow and off center, and the template
table's last columns, including **Dither every**, can be reached only by
selecting text. Item 29 adds controls to the same table, so fix it first,
with a Firefox test.

### Rig cards on Rigs › Live

[#1320](https://github.com/theatrus/psf-guard/issues/1320): show each rig as a card with its newest light frame, what it is
doing, its guiding, camera and frame numbers, a small trend chart and its
problems, with the table kept as a second view. First find which values
the plugins report today; a card shows only the values PSF Guard has.

### Show a finished picture on the Sky

Zoomed in, the **Sky** draws each target's stack preview inside its field.
Someone who has processed a picture elsewhere, such as a mosaic of six
panels, wants the project to show that picture instead.

- Add a finished picture to a project: a JPEG, PNG or TIFF file, or a
  picture saved from PSF Studio.
- Find its place on the sky by solving its stars, because a finished picture
  is often cropped, turned, resized or mirrored. When it cannot be solved,
  offer to place it by hand against the project's fields.
- Draw it once for the whole project, over the panels' stack previews, with
  a switch to go back to the stacks.
- Keep the original file, and let the user replace or remove the picture.
- Count nothing from it: hours, frames and sky area still come from the
  catalog.

Done on 2026-12-27, for a project's Stacks page and a fused project's page;
see [Show a finished picture](../SKY_COVERAGE.md#show-a-finished-picture). The
files are in a `finished-pictures` folder beside the database registry, and a
full backup contains the image the Sky draws without the original file. When
the timeline ends before the day the picture was added, the Sky shows the
stacks. A picture copied from PSF Studio stays at its revision, with a notice
when a newer one exists. The Library does not show finished pictures.

### Show whether changes reached each rig

[#1308](https://github.com/theatrus/psf-guard/issues/1308): nothing shows whether a rig pulled the planning or program the
server changed. A Target Scheduler rig can send frames for weeks without
pulling planning, and a Director rig can stop pulling its program, with
`problems` empty. [#1309](https://github.com/theatrus/psf-guard/issues/1309): a duplicate or missing plugin pairing is not
reported either. Both add entries to a rig's `problems`, which the rig
cards in item 26 show.

### Flats handling for every project on a rig

[#1305](https://github.com/theatrus/psf-guard/issues/1305): add Target Scheduler's flats handling to the scheduling
settings at global, site and rig scope, compared and applied like the
other fields, and given to projects PSF Guard creates or activates. Also
decide whether an MCP client with editor rights may save scheduling
defaults; today `save_preferences` is refused outside the browser.

### Dither intervals for each filter

[#1301](https://github.com/theatrus/psf-guard/issues/1301): **Dither every** on a Target Scheduler template does not reach
Director, whose recipes are built with no dither interval. Carry the
interval into the recipe and the night forecast, and keep "use the
session's interval" apart from "never dither". Tracked with
theatrus/psf-guard-director-nina-plugin#105.

### Each rig's own overheads in night forecasts

[#1304](https://github.com/theatrus/psf-guard/issues/1304): forecasts allow a fixed 15 s per exposure. Let each rig set its
download, dither and autofocus times, apply each at its own frequency, and
show which values a forecast used. It needs item 29's per-filter dithering.

### The night's plan beside what was captured

[#1303](https://github.com/theatrus/psf-guard/issues/1303): after a night, compare the forecast saved for it with the
frames captured, accepted and rejected, by target and filter, and show the
time between exposures. Gaps the events do not explain are labeled as
unexplained, not given a cause. It reuses item 30's overheads.

Built on 2026-12-18. Open: a rig's measured step times could fill its
forecast timings (item 30) with one click; Target Scheduler rigs report no
step times, so only Director rigs could offer that.

### Correct a panel's planned angle after capture

[#1302](https://github.com/theatrus/psf-guard/issues/1302): an observer who started a panel at a different angle than
planned could not correct the plan, and the frames were graded for
rotation off plan. The screenshots were lost, so first reproduce the lock
as the issue describes, then choose a fix.

Reproduced on 2026-12-18 from the server's own tests. A locked panel kept
its target at the planned angle however its frames were shot, so every
frame stayed graded against the plan. Unlocked and turned more than a
degree, the panel got a new target, and the frames stayed with the old one
at the old angle. Only editing the rotation in Target Scheduler cleared
the flag.

The fix: a locked panel measured from its frames shows its target's
planned angle beside the angle its frames were shot at, and **Plan at the
shot angle** has activation turn the same target to that angle. The
frames stay with the target and Sequence compares them with the new
angle. Grades already written stay until someone grades again.
