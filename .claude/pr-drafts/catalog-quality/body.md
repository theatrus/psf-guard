Item 34, step 4 of `docs/design/next-work.md`: the quality work moves to the catalog crate.

## What moves

- `quality_backfill`, `quality_scans`, `quality_scan_work` and `quality_arrival` go to `psf_guard_catalog`, along with `SpatialScanRequest`. Their jobs join the crate's `CatalogJobs`. Pause and Resume reach them there.
- A queued scan keeps its catalog as an `Arc<dyn QualityCatalog>`, so the queue has no server type. `QualityCatalog` is an `OrganizedCatalog` plus the quality analysis record and the two scan Settings (**Analyze new frames as they arrive** and the calibrated-copy scan).
- `CatalogHost` gains core's `ComputeBudget`, the quality catalogs, the satellite elements, and calls that refresh the automatic stacks and check alerts. `catalog_rows_changed` becomes `refresh_automatic_stacks` and takes the refresh reason. No separate `QualityHost` was needed.
- `image_artifacts` moves too: rendered-file cache keys, a light's calibrated or registered copy, and the remote-upload revision. It is generic over `FileCatalog`. The check of a cached preview against the preview queue stays in the server's `preview_queue`.
- The quality work no longer calls the import. `fill_missing_star_metadata` moves from `import_run` to `quality_scan_work`, and imports, new frames and the route queue the analysis directly instead of through `spawn_quality_backfill`.
- The catalog crate's test host gains `TestFileCatalog`, a file-backed catalog that implements these traits. The queue tests run against it. The scan-route and Pause tests stay in the server (`src/server/quality_scans_tests.rs`).

`alerts` stays in the server until its chat and webhook senders have a home. Imports come next; they also need the calibration host and the auto-import scheduler.

No behaviour change and no API change: the generated TypeScript types are unchanged.

## Checks

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- `cargo test --workspace --no-fail-fast`: 5,090 passed. The 4 failures are the known ones from an empty `static/dist` (`embedded_static` ×3, `page_build` ×1).
- `PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types`: no changes under `static/`
- `git diff --check`

## Review

I read the whole diff again after the last commit. Things I checked:
- Every move of a `ctx.<field>` read to a trait method. A multi-line `ctx\n.spatial_metrics` read was missed at first; clippy caught it.
- The queue's `running_ctx`, which finishes progress when a runner fails. It still covers person scans and the analysis.
- That `scan_queued` and `queue_scan` use the same job key, the catalog key, as before.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
