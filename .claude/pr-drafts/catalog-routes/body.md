Moves the per-catalog route handlers from `src/server/handlers` to `psf_guard_catalog::routes`. This continues item 34 (divide the server into Guard and sync crates) in `docs/design/next-work.md`. No behavior changes; the generated API types are unchanged.

## What moved

- **Newest lights, cache refreshes, sequence analysis**: `routes::{newest_lights, cache, sequence}`.
- **Image previews, stars, annotated images and generation status**: `routes::{image_files, annotated}`. They take a new `PreviewHost` (the preview settings and queue), which `PregenerationHost` now builds on. The delayed-arrival tests moved with them onto the crate's test host.
- **The image list and grading, projects and targets, overview statistics, exposure plans and templates**: `routes::{images, projects, overview, scheduler}`. Grading takes a `GradingHost` (calibration health and the automatic stacks). Target moves and merges refresh the stacks through `CatalogHost`.
- **A frame's plate solve and satellites**: `routes::astrometry`, on stack-preview's `RouteCatalog`, since they read only the stack catalog.
- **Calibration report, gaps, uncalibrated rejection, per-image calibration, clearing masters**: `routes::calibration`.
- **Quality scans**: `routes::quality_scans`. The routes look up the catalog's quality work through `CatalogHost`.

Supporting changes:
- Frame sizes moved into `CatalogFiles`.
- `StackCatalog` exposes its exposure-group cache. Its exposure-group methods are now default methods.
- `display_project_name` and `nights_view` moved to `routes`.
- The catalog crate depends on `psf-guard-director-core`, for the Moon policy that template validation uses.

## What stays in the server

The next-work entry lists these handlers and why each stays: they save server or database settings, run the server's per-database jobs, or manage the server. They are database management, imports, the quality analysis, exports, syncs, plate-solving catalog installs, the calibrated-copy settings and the alert settings. Moving them needs a host trait for the settings store and per-database jobs first.

The next-work entry also marks item 35 (split core into domain crates) done.

## Checks

- `cargo clippy --workspace --all-targets --all-features -- -D warnings`: clean.
- `cargo test --workspace --no-fail-fast`: 5,090 passed. The 4 failures are the known ones that need a built frontend (`embedded_static` ×3, `page_build` ×1); this worktree's `static/dist` is empty.
- `PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types`: no change under `static/`.
- Frontend and Playwright: not run locally. The frontend did not change; CI runs them.

## Review

I read the diff for changes beyond paths and trait bounds. The large hunks in `annotated.rs`, `images.rs` and `projects.rs` are rustfmt rewraps. I confirmed that the guarded branches (`cache_path.exists()`, the `NotFound` returns, the probe bookkeeping) are all still present.

Both `DatabaseContext` constructors build fresh `CatalogFiles`, so frame sizes are still dropped when a database is reopened, as they were before.

The scan routes now return 404 if the catalog closes between extraction and lookup. Before this change, the request held the old context.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
