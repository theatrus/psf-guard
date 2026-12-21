# PSF Guard web interface

This React app is the shared PSF Guard interface. The desktop app embeds it,
and `psf-guard server` serves the same files to a browser.

## Development

### Prerequisites

- Node.js 24.15+ (24.x LTS, as in CI) and npm
- The PSF Guard backend server running

### Setup

```bash
# Install dependencies
npm install

# Start development server
npm run dev
```

The development server runs on http://localhost:5173 and proxies API requests to the backend at http://localhost:3000.

### Running with Backend

1. Start the backend server:
   ```bash
   cargo run -- server catalog.sqlite /path/to/images
   ```

2. Start the frontend dev server:
   ```bash
   cd static
   npm run dev
   ```

## Production build

```bash
# From static/
npm run build
```

`cargo build` also runs this build when the frontend sources are newer than
`static/dist`, then embeds that directory in the binary.

To test the loose files instead of the embedded copy:

```bash
cargo run --release -- server catalog.sqlite /path/to/images \
  --static-dir static/dist
```

## Running e2e locally

Run Playwright through the guard script, not bare `npx playwright test`:

```bash
cargo build --release                            # the server the specs start
scripts/e2e-local.mjs e2e/navigation.spec.ts     # from the repository root
scripts/e2e-local.mjs --director                 # Director suite; needs npm run build
PSF_GUARD_DIRECTOR_E2E_BROWSER=webkit scripts/e2e-local.mjs --director   # the same in WebKit
```

The Director suite runs one browser engine for each run, Chromium unless
`PSF_GUARD_DIRECTOR_E2E_BROWSER=webkit` is set. Its specs build on the plans
and rigs the specs before them left on the server, so each engine needs a
fresh server. The WebKit run covers the specs listed in
`playwright.director.config.ts`: the ones that check layout at several
widths, form fields and the sky drawings.

Arguments it does not know go to `playwright test`. The script:

- holds a machine-wide lock in `/tmp/psf-guard-e2e.lock`, so only one run
  goes at a time across worktrees. A second run prints
  `waiting for <worktree> (pid …, started …)` and waits; `--no-wait` exits
  with status 75 instead. A lock whose owner has died is broken.
- refuses to start while Playwright browsers sit in the exiting state (`E`
  in `ps`). macOS cannot kill them, even with `kill -9`, and new browser
  launches hang behind them. Reboot; do not retry or `pkill`.
- uses `PSF_GUARD_E2E_BINARY`, or else this worktree's
  `target/release/psf-guard`, and ports derived from the worktree path
  unless `PSF_GUARD_E2E_PORT`, `PSF_GUARD_DIRECTOR_E2E_PORT` or
  `PSF_GUARD_DIRECTOR_FORECAST_PORT` is set. The Director suite also runs
  `e2e-director/forecast-provider.mjs`, a stand-in for Open-Meteo that its
  server's config file points at. It refuses a port that is already in use
  rather than reuse that server.
- stops the run after `--max-time` (30 minutes), after `--idle` without
  output (5 minutes), or on Ctrl-C. It sends SIGTERM to the process groups
  the run created, browsers and servers included, then SIGKILL after
  `--grace` (10 seconds). It never signals anything else.
- ends with one line: passed, failed, timed out, watchdog, or interrupted.

Without the script, both Playwright configs still stop a local run after
30 minutes (`globalTimeout`); CI keeps no limit. `npm run test:scripts`
tests the script itself.

### Reshoot the import guide

From the repository root, run the capture spec through the local guard:

```bash
PSF_GUARD_E2E_BINARY=/path/to/psf-guard \
PSF_GUARD_E2E_TMP=/tmp/psf-guard-012-flow \
PSF_GUARD_CAPTURE_DIR=/absolute/path/to/captures \
scripts/e2e-local.mjs e2e/import-flow-captures.spec.ts --project=chromium
```

The spec creates disposable catalogs, imports a TS snapshot, saves sync settings,
previews and applies a transfer, and opens plugin pairing. It saves eight PNGs
and `import-flow-captures.json` with the build, fixture paths, viewport, UI state,
crop and checksum for each image. It skips the normal suite unless
`PSF_GUARD_CAPTURE_DIR` is set. Use a fresh capture directory and a disposable
`PSF_GUARD_E2E_TMP` path; global setup clears that fixture directory.

## Styling

Colours are tokens in the `:root` block of `src/App.css`. Stylesheets and
inline styles use `var(--…)`, not literal colours. Name a new token by what
it means, such as `--color-status-bad` or `--color-calibration-poor`, not by
its value. A chart with a palette of its own, such as the framing's rig
colours or the visibility chart, declares it as custom properties on the
chart's root element.

`src/App.css` has the tokens and the page's base rules, and nothing else. A
component's own rules go in a stylesheet beside it, which the component
imports. The files in `src/styles/` have the rules that came before
components had stylesheets of their own, one topic in each: `images.css`,
`detail.css`, `sequence.css`, `stack-previews.css` and so on. `src/App.tsx`
imports them in a fixed order. Keep that order: where two rules have the
same weight, the later file's rule applies. Add a rule for something
already styled there to its topic's file, and start a stylesheet beside the
component for anything new.

Interaction states take the `--state-*` tokens:

- **On**: a pressed toggle, an open menu, a chosen tab or row, or the current
  view. Style it from the ARIA attribute the control carries
  (`aria-pressed`, `aria-expanded`, `aria-selected`, `aria-checked` or
  `aria-current`) with `--state-on-border` and `--state-on-bg`. A tab uses
  its underline and `--state-on-fg`. Where a tint would not read, such as
  the header's current view or a toggle over an image, the control fills
  with `--state-on-fill`.
- **Set**: a control whose value is off its default, so the view differs
  from how it opens: a filter or rule that narrows what is shown, or a
  changed sort, such as View when Newest first is on. Mark it `.is-set` and
  use `--state-set-*`. A control that only opens a panel says it with
  `aria-expanded`, not `.is-set`.
- **Focus**: `--state-focus-border` with `--state-focus-ring` on fields and
  boxed controls, or `outline: 2px solid var(--state-focus-border)`.

Form fields need no colours of their own. A base rule in `src/index.css`
draws text, number, search and date inputs, selects and textareas from the
`--color-input-*` tokens, including focus, `aria-invalid='true'` and
disabled, at no specificity, so a component sets only the size and spacing
it needs. The theme's `:root` block sets `color-scheme: dark`, which the
browser uses for its own parts of a control: spinners, date pickers, a
select's menu and scrollbars. A theme added later sets its own
`color-scheme` and input tokens beside its other tokens;
`src/__tests__/formFields.test.ts` checks that every theme does.
Dropdowns use a shared inset arrow in `src/index.css`, with space reserved
for it. Native menus and keyboard controls still work. List boxes and
toolbar pills keep their own styles; forced-colors mode uses the system arrow.

Write attribute selectors with single quotes, as in `[aria-pressed='true']`.
`src/components/toolbar/toolbar.css` shows the pattern: its states come from
one section and it writes no colour of its own.

`src/__tests__/themeTokens.test.ts` holds this in place. It fails on a colour
literal outside a token definition, a colour in a component's source, a
class that only says a state, or a double-quoted attribute selector. The few
kept on purpose are listed in `src/__tests__/themeTokens.allowlist.ts`, which
may only shrink; regenerate it after removing one with
`UPDATE_THEME_ALLOWLIST=1 npx vitest run src/__tests__/themeTokens.test.ts`.

## Features

- **Catalog overview** across every configured database. It keeps the scope of
  the view you came from, so it marks and scrolls to the project you were
  working in, and Images or Sequence takes you straight back to it.
- **Grid and sequence review** with project, target, grade, filter, date,
  search, and grouping controls.
- **Keyboard-first grading**: arrows or `J`/`K` navigate, `Space` toggles
  selection, `A` accepts, `X` rejects, and `U` returns a frame to Pending.
- **Full image inspection** with pan, wheel/pinch zoom, fit, and 1:1 views.
- **Comparison, star, PSF, sky, and satellite overlays** from the detail view.
- **Quality scanning, stack previews, planning, import, export, and catalog
  management** through the same API as the desktop app.

## Architecture

- **React 19** with TypeScript
- **Vite** for fast development and optimized builds
- **React Query** for server state management
- **Axios** for API communication
- **react-hotkeys-hook** for keyboard shortcuts
- **Playwright** and **Vitest** for browser and component tests

## Where a component goes

Each folder in `src/components/` contains the components of one page or one
part of the interface, with the page's own styles and helpers. A component's
tests are in the `__tests__` folder beside it.

| Folder | Contents |
|---|---|
| `app` | What `App.tsx` shows around every page: the site banner, update notice, What's New, keyboard help and the PSF Studio connection page |
| `header`, `toolbar`, `projectSelector` | The header, the view toolbar and the project and target menu |
| `library` | The Library page, its project cards and the dialogs it opens |
| `images` | The Images grid, image cards and the comparison view |
| `detail` | The image detail view and its panels |
| `sequence` | The Sequence page |
| `stacks` | The Stacks page, stack and color previews and their processing controls |
| `studioPicture` | The page for a PSF Studio picture |
| `calibration` | The Calibration page |
| `director`, `nights`, `rigs`, `sky` | The planner's pages |
| `settings` | Settings and each of its sections |
| `viewer` | The zoomable image frame that several pages use |
| `shared` | Controls that more than one page uses, such as `Dialog`, `NumberInput` and `PathField` |

Put a new component in the folder of the page that shows it. Move a
component to `shared` when a second page starts to use it.

Hooks and helpers follow the same rule. A hook or helper that one page
uses lives in that page's folder, such as `settings/useTsSyncJobs.ts` or
`sequence/frameTime.ts`. `src/hooks/` and `src/utils/` hold the ones that
several pages, `App.tsx` or the e2e tests use, and `src/api/` holds every
call to the server. A helper whose name differs from a component's only
in case stays in `src/utils/`, because macOS and Windows treat the two
file names as the same.

## API Integration

The frontend expects the backend API at `/api`. Vite proxies this to
`http://localhost:3000` in development. In production, the Rust server serves
both the API and the embedded frontend.

`apiClient` in `src/api/client.ts` has a method for every request. Each part
of the API has two files, named as the server's route files in
`crates/guard/server/src/routes/` are:

- `src/api/endpoints/<part>.ts` has the part's methods. `client.ts` puts them
  all in `apiClient`, so callers import `apiClient` and nothing else.
- `src/generated/api/<part>.ts` has the types of the part's requests and
  replies, written from the server's Rust types (see
  [Generated API types](#generated-api-types)). `src/api/types.ts`
  re-exports every one, so import a type from `src/api/types`.

Add a method to the file of the part its URL belongs to. `src/api/http.ts`
has the connection and the URL helpers the endpoint files share.
`src/api/browserTypes.ts` has the few shapes the browser keeps for itself,
such as a preview's descriptor, and `src/api/constants.ts` has the default
values the forms start with.

## Generated API types

The files under `src/generated/api/` are written from the server's Rust
request and response types; do not edit them. `src/api/types.ts` re-exports
their types, so import them from there as before. These areas are generated
so far:

- `alerts.ts`: alert settings and how each alert was delivered.
- `astrometry.ts`: Seiza's catalogs and their installs, comets, and
  RC-Astro license checks.
- `auth.ts`: signing in, users, access tokens and a user's preferences.
- `backups.ts`: backups, their schedule, destinations and past runs.
- `calibrations.ts`: the calibration library, its frames, sessions and
  masters, calibration health and reports, duplicate frames, and flat
  groups.
- `collaboration.ts`: collaboration servers, their connections and
  sign-in, shared work requests, contribution reports, file transfers, and
  background refresh.
- `common.ts`: a target, an image's astrometry analysis, batch grading,
  and a preview's state.
- `catalog.ts`: file checks, the directory cache, moving frames and
  targets, GUIDs, and lights catalogued twice.
- `databases.ts`: the database list, sync between databases and with peers,
  and creating a database.
- `images.ts`: a light's details, previews, stars, tilt and satellites, why
  it got its calibration masters, sequence scoring, and quality scans.
- `import.ts`: an import's progress and result, and automatic import
  settings.
- `mosaic.ts`: a project's mosaic and `SkyPreview`.
- `nightPlans.ts`: night plans, schedules, night marks and overrides, and
  the Target Scheduler settings the planner changes.
- `planner.ts`: plans, framing and mosaics, activation, rigs and their
  profiles, sites, sky searches and visibility, Director plugins, and
  observing preferences.
- `projects.ts`: projects, targets, exposure plans and templates, sky
  coverage, a target's position, deleting a project, and a catalog's
  statistics.
- `rejects.ts`: removing rejected frames and restoring them.
- `settings.ts`: the Settings pages: stacking, star detection,
  calibration, storage, workers, processing setups and the external
  stacking program.
- `stackPreviews.ts`: stack builds and their frames, the stacking queue,
  color and narrowband previews, continuum subtraction, stretch previews
  and artifact searches.
- `stacking.ts`: how a stack registers, normalizes, weights and scores
  its frames, and how an export lays out its files.
- `status.ts`: the server's version and banner, the job list, and the
  update notice.
- `studio.ts`: Studio pictures, their tree, edits, revisions and exports,
  and the Studio home folder.
- `tools.ts`: sky maps, Seiza's models and their download, and the
  processing tools each machine has.
- `transfer.ts`: imports and exports, AstroBin exports, and runs of the
  external stacking program.
- `weather.ts`: forecasts and weather reports for each rig.
- `workers.ts`: remote workers and their tokens.

Seiza's types, such as the calibration rules, the stretch models and the
continuum fit, are generated too: Seiza derives them with its `ts` feature,
which PSF Guard turns on. So are the planner's crates, through their own
`ts` features.

To change a generated type, change the Rust type, then rewrite the files from
the repository root:

```bash
PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types
```

`cargo test` fails when a generated file differs from the Rust types.

To generate another type:

1. Derive `ts_rs::TS` on the Rust type and on each type its fields use. In
   `crates/shared/psf-stacking`, write
   `#[cfg_attr(feature = "ts", derive(ts_rs::TS))]`: the crate derives the
   types only with its `ts` feature, which PSF Guard turns on and PSF Studio
   does not.
2. List the types in `crates/guard/server/src/tests/api_types.rs`, in the file for their part
   of the API. A generated file imports the types it uses from the others.
3. Delete the hand-written type. `src/api/types.ts` re-exports each
   generated file.
4. Run `npx tsc -b` and fix what it reports, usually a test's sample object
   that lacks a field the server always sends. The builders in
   `src/test/importFixtures.ts` give an import result with every field.

Mark the fields so the TypeScript says what the server sends or reads:

- A field the server leaves out (`skip_serializing_if`) gets
  `#[ts(optional)]`, or `#[ts(optional, as = "Option<_>")]` when it is not
  an `Option`. The generated field is then `name?: T`, never `null`. An
  `Option` the server always sends is `name: T | null`. A field inside an
  enum's variant needs the same mark.
- In a request, a field the server fills in when it is missing
  (`#[serde(default)]`) is optional in the same way. `#[ts(optional_fields)]`
  on the struct marks all its `Option` fields at once. An `Option` the
  browser sends as `null` gets `#[ts(optional = nullable)]`, which gives
  `name?: T | null`.
- A type with its own `Serialize` impl gets `#[ts(as = "Shape")]`, where
  `Shape` is a struct with the fields the JSON has.
- Keep the browser's name for a type with `#[ts(rename = "Name")]` when the
  Rust name is too general for one list of names, such as `ProjectSummary`.
- A string the server reads as one of a few values can say so with
  `#[ts(type = "'a' | 'b'")]`, or `#[ts(as = "Enum")]` when an enum has the
  same values.
- A field the server sends as untyped JSON (`serde_json::Value`) needs
  `#[ts(type = "…")]`. It may name a browser type with `import('…').Name`.
- Two types may not share a TypeScript name: a test fails when they do.
  Rename one with `#[ts(rename = "Name")]`.

## Step starting values

The values a stretch, deconvolution, background extraction and the other
processing steps start with come from the core crate, the same source PSF
Studio uses. `src/generated/stepDefaults.json` is written from the core; do
not edit it. Read a starting value through `src/api/stepDefaults.ts`, and do
not write one in a component. To change a value, change it in the core, then
rewrite the file from the repository root:

```bash
PSF_GUARD_WRITE_STEP_DEFAULTS=1 cargo test -p psf-guard --lib web_step_defaults
```

A Rust test fails when the file differs from the core. See "One source of
starting values for every step" in
[the PSF Studio design record](../docs/design/psf-studio.md).
