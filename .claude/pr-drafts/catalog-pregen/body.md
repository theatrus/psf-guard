Item 34 of `docs/design/next-work.md`: the last catalog jobs move out of the server, along with the first of the routes (step 5).

## What moves

- **Preview pre-generation** (`preview_pregeneration`) moves to `psf_guard_catalog`, generic over a `PregenerationHost`. That is a `CatalogHost` with the preview settings, the pre-generation jobs and the storage check.
  - Its tests run on the crate's test host. The test host now has these, plus image folders for a test catalog.
  - The Pause and Resume test uses the server's pause controls, so it stays in the server.
- **Alerts** (`alerts`, with the chat and webhook senders and the stacks message) move as well.
  - An `AlertHost` is a `CatalogHost` and a `StackHost`; the stack jobs show which projects are still stacking.
  - Alerts read each catalog as a `StackedCatalog`: a `FileCatalog` with its stack catalog.
  - The settings routes stay in the server as `handlers::alert_routes`, with the pairing test.
  - Delivery now sends the release version in its user agent, as the other crates do. A guard test caught the crate's own version there after the move.
- **Organization** (`organization`) moves too.
  - Its routes take a `RouteOrganizedCatalog`, and Apply asks the host to refresh the automatic stacks.
  - `OrganizedCatalog` now builds on `StackedCatalog`, because a moved or merged target's stack previews move with it. `ImportCatalog` gets its stack catalog through it and no longer has its own accessor.
  - The HTTP tests stay in the server.
- **HTTP types:** the server's `api` module held every route's request and response types. The catalog's types move to `psf_guard_catalog::api`, ahead of their routes: projects, targets, images and grades, stars and tilt, file checks, sequence analysis, the quality scans and imports. Server information, database management, remote uploads, sync previews and exports stay in the server's `api`.

The rest of the route handlers come in later PRs.

The only behaviour change is the version in the alert user agent. The generated TypeScript types are unchanged.

## Checks

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- `cargo test --workspace --no-fail-fast`: 5,090 passed. The 4 failures are the known ones from an empty `static/dist` (`embedded_static` ×3, `page_build` ×1).
- `PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types`: no changes under `static/`
- `git diff --check`

## Review

I read each moved module against its old version. Things I checked:
- Pre-generation still finds its catalog by catalog key, and alerts by database id, as before.
- The alerts job and the pre-generation job still use the same server jobs, so Pause, Resume and the header rows are unchanged.
- The test catalog's stack catalog is built on the same `Catalog`, including its name and image folders, so the stacks message tests read the same rows.
- Moving the pairing test to the server keeps it on the real settings response.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
