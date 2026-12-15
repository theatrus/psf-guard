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
| 4 | [Generate the browser's API types](#generate-the-browsers-api-types) | Not started |
| 5 | [Rejection and coverage maps](#rejection-and-coverage-maps) | Done (2026-12-15) |
| 6 | [Trim the PSF Studio design record](#trim-the-psf-studio-design-record) | Not started |

The items under [Cleanup and structure](#cleanup-and-structure) and the two
feature lists that have no number are not ordered yet.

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
| `crates/psf-studio-core/src/prepare.rs` | 6,967 | Preparing a picture's inputs |

`prepare.rs` follows when a change next touches it.

`crates/psf-stacking/src/calibration.rs` was 14,040 lines. It now holds the
module's shared types and re-exports, and its parts are files under
`crates/psf-stacking/src/calibration/`: `schema`, `catalog`, `matching`,
`report`, `explain`, `masters`, `master_build`, `master_records`, `rigs`,
`fingerprint`, `configure` and `export`. Each part's tests are in
`<part>/tests.rs`, and the helpers that several parts' tests share are in
`calibration/tests.rs`.

`src/sequence_analysis.rs` was 8,349 lines. It now holds the types its parts
share and the re-exports. Its parts are files under `src/sequence_analysis/`:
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

`static/src/api/types.ts` (6,558 lines) and `static/src/api/client.ts`
(4,783 lines) are written by hand to match the server's response types. A
field added on the server must be added again in TypeScript, and nothing
fails when the two differ.

Generate the TypeScript types from the Rust types, or check the hand-written
types against a schema in CI. `schemars` is already a dependency, for the MCP
server. Start with one area, such as the mosaic and stack responses, and
decide from that whether to convert the rest.

### Move the planner and stack previews into their own crates

`src/server` holds 238,000 lines of Rust in the main crate. `director` has
66,000 of them and `stack_preview` 59,000. As crates of their own they would
compile separately from the rest of the server, and what they use from the
server would be written down as a dependency.

The saving in build time is not measured. Measure a build after a one-line
change in each module before starting. Do this after the file splits.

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

`docs/design/psf-studio.md` is 9,575 lines with 18 dated sections, and most
of their items are marked built. Keep the contracts that still hold, and one
list of what is open. Move anything a user needs into
`studio/README.md`, which is 4,151 lines and could be split by task.

### Pass a request struct in place of a long argument list

75 functions carry `#[allow(clippy::too_many_arguments)]`. When a file is
split, group the arguments that travel together into a named struct. No pull
request of its own.

## Features missing in PSF Studio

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

- **Starting values measured from the picture.** Proposed on 2026-12-09, not
  built.
- **Updates for PSF Studio on its own.** Studio shows that a release is out
  and opens the release page. It does not install the update.
- **PSD/PSB export.** Not started.
- **Names for stacks with no recorded exposure length.** A filter's
  several stacks are named for their exposure length when PSF Guard
  recorded one. Master lights made in another program are still numbered,
  as in “R 2”, and so are a set's groups and sums.
- **Masks for background extraction.**
- **Pixel math controls in PSF Guard's web editor.**
- **An HDR canvas on Linux.**
- **Unchecked work.** One recipe has been compared with a finished picture
  of the same data; the others have not. The Windows video encoder has not
  run on real hardware.

## Features missing in PSF Guard

- **Panel names after a rename in Target Scheduler.** A plan that follows
  Target Scheduler keeps its stored pattern after a target is renamed there.
- **Marking a defect on frames.** A dust shadow that moves between frames is
  marked on the affected frames, and the stack rejects it there.
- **MCP tools for night plans and Live.**
- **Open issues:**
  [#1219](https://github.com/theatrus/psf-guard/issues/1219), where “Target
  outside frame” looks wrong;
  [#1047](https://github.com/theatrus/psf-guard/issues/1047), a generalized
  mosaic stacker; and
  [#945](https://github.com/theatrus/psf-guard/issues/945), a frame query
  language.
- **Stacking each night apart.** Draft pull request
  [#1040](https://github.com/theatrus/psf-guard/pull/1040).
