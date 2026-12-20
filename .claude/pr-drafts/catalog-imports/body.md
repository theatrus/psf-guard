Item 34, step 4 of `docs/design/next-work.md`: imports, the storage budget and the preview queue move out of the server.

## What moves

- **Imports** (`import_job`, `import_run`, `autoimport`) move to `psf_guard_catalog`.
  - Each catalog is an `ImportCatalog`: a `QualityCatalog` with its import record and lock, its scan rules, the **Pair calibrated copies** and auto-import Settings, and its stack catalog.
  - `ImportHost` is a `CatalogHost` and a `CalibrationHost`, so an import queues calibration grading and flat measuring itself. It owns the import jobs and the automatic import's schedule (`ImportJobs`), and lists the import catalogs and import previews.
  - `CatalogHost` does not grow, and the crate's test host needs no import support.
  - `split_image_dirs` moves onto core's `Catalog`.
- **Storage budget:** `cache_budget` moves to the stack-preview crate, not the catalog crate. It covers every volume, and it removes stack-preview files (Studio renders, checkpoints, calibration masters). `StackHost` gains `cache_budget()`.
- **Preview queue:** `preview_queue` moves to the catalog crate. Enqueueing a preview, reading its status and checking a cached preview against its source become `PreviewQueue` methods, generic over the server's interactive work and worker budget. They replace `AppState::enqueue_preview` and two free functions.
- **Preview settings:** `PregenerationConfig` moves from `cli` to the catalog crate's `image_previews`, along with the server's `ImagePreviews` group. Its callers use the new path; there is no re-export.

Pre-generation itself, `alerts`, and the routes come in later PRs.

No behaviour change and no API change: the generated TypeScript types are unchanged.

## Checks

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`. This covers the Tauri build; `cargo build --features tauri` also ran.
- `cargo test --workspace --no-fail-fast`: 5,090 passed. The 4 failures are the known ones from an empty `static/dist` (`embedded_static` ×3, `page_build` ×1).
- `PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types`: no changes under `static/`
- `git diff --check`

## Review

I read the diff of each moved module against its old version. Things I checked:
- The preview queue's spawned task now holds its own handle to the queue's state, not the server, and still clears the in-flight entry on every path.
- `autoimport::start` takes the catalog by value, so the route, the tick and the test hand it the same catalog as before.
- Import Stop still stops a preview through the import previews, and a queued run through the import jobs.
- The test-only limit lift in `cache_budget` and the test-only completed-source hook in the preview queue are now under the crates' `test-support` features, because server tests use them.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
