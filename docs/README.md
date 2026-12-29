# Documentation

The root [README](../README.md) gives the product tour and installation path.
Use this index for detailed behavior and engineering records.

<a href="https://seiza.fyi/"><img src="../static/src/assets/powered-by-seiza.png" width="146" height="48" alt="Powered by Seiza"></a>

## Catalog and review workflows

- [Settings navigation and scope](SETTINGS.md)
- [Planning, framing, and activation](DIRECTOR.md#management-screen)
- [Adding image folders](IMPORTING.md)
- [Calibration libraries](CALIBRATION_LIBRARY.md)
- [Project stack previews](STACKING_PREVIEWS.md)
- [Sky coverage map and timeline](SKY_COVERAGE.md)
- [AstroBin acquisition export](ASTROBIN_EXPORT.md)
- [Stacking with PixInsight's WBPP](WBPP.md)
- [Workers: RC-Astro on another computer](REMOTE_WORKERS.md)
- [Statistical grading](STATISTICAL_GRADING.md)
- [Backups](BACKUPS.md)
- [Night alerts](ALERTS.md)

## Quality and sky analysis

- [Find light frames with a query](QUERY.md)
- [Quality screening](SCREENING.md)
- [Astrometry quality grading](ASTROMETRY_QUALITY.md)
- [Satellite track prediction](SATELLITES.md)

## Active design records

These files explain contracts that span several modules or still have planned
work. Historical checklists record delivery; they do not track current work.

- [Background jobs and priority](design/background-jobs.md)
- [Job queues](design/job-line.md)
- [Remote workers](design/remote-workers.md)
- [Data transfer and remote sync](design/data-transfer.md)
- [Multi-database architecture](design/multi-database.md)
- [How the server reaches a catalog](design/database-access.md)
- [Director: goal-driven acquisition and phased plan](design/director.md)
- [Rig/database normalization audit and plan (proposed)](design/director.md#rig-and-database-normalization-audit-and-plan)
- [Flexible mosaic panels](design/flexible-mosaics.md)
- [AstroCollab and Starfront interoperability (proposed)](design/collaboration.md)
- [Reject archive safety model](design/reject-archive.md)
- [Reject removal](design/reject-removal.md)
- [Night alerts](design/night-alerts.md)
- [Project removal](design/project-removal.md)
- [Calibrated subs](design/calibrated-subs.md)
- [Color previews and channel processing](design/color-channel-processing.md)
- [PSF Studio: design record](design/psf-studio.md)
- [One-shot-color processing](design/osc-processing.md)
- [Flat grouping](design/flat-grouping.md)
- [Night plans: per-rig summaries, schedule previews and availability (proposed)](design/night-plans.md)
- [Multi-rig views (proposed)](design/multi-rig-views.md)
- [Next work for PSF Guard and PSF Studio: cleanup, structure and missing features](design/next-work.md)

## Component-specific guides

- [Server authentication](AUTHENTICATION.md)
- [Director management and API](DIRECTOR.md) (plugin pairing and collaboration are in early beta)
- [MCP server for agents](MCP.md)
- [Release guide](RELEASING.md)
- [App and server updates](UPDATES.md)
- [RPM packaging](../packaging/rpm/README.md)
- [Target Scheduler schema snapshot](../crates/shared/psf-stacking/src/ts_schema/README.md)
- [Web frontend](../static/README.md)
- [Playwright FITS fixtures](../static/e2e/fixtures/README.md)

Contributor and agent rules live in [CLAUDE.md](../CLAUDE.md). `AGENTS.md`
links to the same file.
