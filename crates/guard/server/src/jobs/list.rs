//! The whole job list, in the order the header shows it, and each
//! database's state for the header's effects.

use std::collections::HashMap;

use psf_guard_core::job_line::catalog::PausableJob;
use psf_guard_stack_preview::{StackActivityEntry, StackJobState};

use super::catalog_rows::{
    duplicates_row, export_row, flat_use_row, flats_row, grading_row, headers_row, health_row,
    import_row, pregeneration_row, quality_rows, refresh_row, rejects_row, sites_row,
    target_positions_row, upkeep_row,
};
use super::row::{JobRow, RowKind, RowQueue, RowStatus};
use super::server_rows::{
    backup_row, catalog_install_row, finished_picture_row, fusion_row, license_check_row,
    noise_model_download_row, preview_row, sky_map_install_row, studio_move_row, transfer_row,
    ts_sync_row,
};
use super::stack_rows::{
    artifact_search_row, osc_split_row, stack_row, studio_picture_row, waiting_reapply_row,
    waiting_refresh_row, wbpp_queued_row, wbpp_running_row,
};
use super::state::{DatabaseJobs, DatabaseState, ProjectOf, ScanResult, Snapshot};

/// A person's work first, then automatic work. Within each: work that needs
/// a person, running work, each line's queued rows in line order, then
/// waiting work. One line can hold rows of both tiers; a queued row's
/// position is its place in the whole line.
fn compare(left: &JobRow, right: &JobRow) -> std::cmp::Ordering {
    let tier = left.background.cmp(&right.background);
    if tier.is_ne() {
        return tier;
    }
    let status = left.status.order().cmp(&right.status.order());
    if status.is_ne() || left.status != RowStatus::Queued {
        return status;
    }
    // A line's order is its positions. A queued transfer has no line and
    // keeps the order it came in.
    let place = |row: &JobRow| {
        row.queue.map_or(2, RowQueue::order) * 1_000_000
            + row.position.map_or(999_999, |p| p as u64)
    };
    place(left).cmp(&place(right))
}

/// Every job's row, in the order the header lists them. An automatic
/// refresh still settling is not work yet; it is listed once it is due.
pub fn rows(snapshot: &Snapshot, project_of: ProjectOf) -> Vec<JobRow> {
    let mut rows = Vec::new();
    for db in &snapshot.databases {
        if let Some(refresh) = &db.refresh {
            rows.push(refresh_row(db, refresh));
        }
        rows.extend(quality_rows(db, project_of));
        // A paused job keeps its row, so Resume is at hand.
        if db.flats.active || db.paused.contains(&PausableJob::Flats) {
            rows.push(flats_row(db, &db.flats));
        }
        if db.sites.active || db.paused.contains(&PausableJob::Sites) {
            rows.push(sites_row(db, &db.sites));
        }
        if db.duplicates.state == "running" {
            rows.push(duplicates_row(db, &db.duplicates));
        }
        if db.target_positions.state == "running" {
            rows.push(target_positions_row(db, &db.target_positions));
        }
        if db.rejects.state == "running" {
            rows.push(rejects_row(db, &db.rejects));
        }
        if db.grading.running && db.grading.to_measure > 0 {
            rows.push(grading_row(db, snapshot.interactive.as_deref()));
        }
        if db.health.running && db.health.total > 0 {
            rows.push(health_row(db));
        }
        if let Some(reads) = db.header_reads {
            rows.push(headers_row(db, reads));
        }
        if db.flat_use {
            rows.push(flat_use_row(db));
        }
        if let Some(row) = upkeep_row(db) {
            rows.push(row);
        }
        if let Some(import) = &db.import {
            rows.push(import_row(db, import));
        }
        if let Some(export) = &db.export {
            rows.push(export_row(db, export));
        }
        if (db.pregeneration.active && db.pregeneration.total > 0)
            || db.paused.contains(&PausableJob::Pregeneration)
        {
            rows.push(pregeneration_row(db));
        }
    }
    // Running builds first, then the line in order.
    let mut stacks: Vec<&StackActivityEntry> = snapshot.stacks.active.iter().collect();
    stacks.sort_by_key(|entry| {
        (
            entry.state == StackJobState::Queued,
            entry.queue_position.unwrap_or(usize::MAX),
        )
    });
    rows.extend(stacks.into_iter().map(stack_row));
    rows.extend(
        snapshot
            .wbpp
            .running
            .iter()
            .map(|run| wbpp_running_row(run, project_of)),
    );
    rows.extend(
        snapshot
            .wbpp
            .queued
            .iter()
            .enumerate()
            .map(|(index, run)| wbpp_queued_row(run, index, project_of)),
    );
    rows.extend(snapshot.transfers.iter().filter_map(transfer_row));
    rows.extend(
        snapshot
            .stacks
            .scheduled
            .iter()
            .filter(|refresh| refresh.waiting)
            .map(waiting_refresh_row),
    );
    rows.extend(
        snapshot
            .stacks
            .waiting_reapplies
            .iter()
            .map(waiting_reapply_row),
    );
    if snapshot.wbpp_cleanup.running {
        let cleanup = &snapshot.wbpp_cleanup;
        rows.push(
            JobRow {
                detail: cleanup.current.clone().unwrap_or_default(),
                waiting_for: cleanup.waiting_for.clone(),
                status: if cleanup.waiting_for.is_some() {
                    RowStatus::Waiting
                } else {
                    RowStatus::Running
                },
                ..JobRow::new(
                    "wbpp-cleanup",
                    RowKind::WbppCleanup,
                    "Cleaning WBPP storage",
                    "WBPP runs",
                )
            }
            .automatic(true),
        );
    }
    if let Some(backup) = &snapshot.backup {
        rows.push(backup_row(backup));
    }
    if let Some(install) = snapshot.catalog_install.as_ref().filter(|p| p.running) {
        rows.push(catalog_install_row(install));
    }
    if let Some(download) = snapshot.noise_model_download.as_ref().filter(|p| p.running) {
        rows.push(noise_model_download_row(download));
    }
    if let Some(install) = snapshot.sky_map_install.as_ref().filter(|p| p.running) {
        rows.push(sky_map_install_row(install));
    }
    rows.extend(
        snapshot
            .studio_moves
            .iter()
            .map(|(id, name, running)| studio_move_row(id, name, running)),
    );
    rows.extend(snapshot.license_checks.iter().map(license_check_row));
    rows.extend(snapshot.ts_sync.iter().filter_map(ts_sync_row));
    let names: HashMap<&str, &str> = snapshot
        .databases
        .iter()
        .map(|db| (db.id.as_str(), db.name.as_str()))
        .collect();
    rows.extend(snapshot.previews.iter().map(|run| preview_row(run, &names)));
    rows.extend(snapshot.planning_pushes.iter().map(|peer| {
        // A site answered: the plans it was not sent go to it now.
        JobRow {
            background: true,
            automatic: true,
            ..JobRow::new(
                format!("planning-push:{peer}"),
                RowKind::PlanningPush,
                "Sending planning",
                peer,
            )
        }
    }));
    rows.extend(
        snapshot
            .artifact_searches
            .iter()
            .map(|(search, position)| artifact_search_row(search, *position, &names)),
    );
    rows.extend(
        snapshot
            .osc_splits
            .iter()
            .filter_map(|split| osc_split_row(split, &names)),
    );
    rows.extend(
        snapshot
            .studio_pictures
            .iter()
            .map(|picture| studio_picture_row(picture, &names)),
    );
    rows.extend(
        snapshot
            .fusions
            .iter()
            .map(|(id, name, job)| fusion_row(*id, name, job)),
    );
    rows.extend(
        snapshot
            .finished_pictures
            .iter()
            .filter_map(finished_picture_row),
    );
    // A stable sort: rows that compare equal keep the order above.
    rows.sort_by(compare);
    rows
}

/// Whether the quality analysis runs: queued, and not paused.
fn analysis_runs(db: &DatabaseState) -> bool {
    db.backfill.running && !db.paused.contains(&PausableJob::Quality)
}

/// Whether work that changes the database's images, metrics or grades runs.
/// A duplicate check, a removal preview and a target position check change
/// nothing.
fn database_busy(db: &DatabaseState) -> bool {
    db.refresh.is_some()
        || db.scan.running
        || analysis_runs(db)
        || db.flats.active
        || db.sites.active
        || (db.duplicates.state == "running" && db.duplicates.action.as_deref() == Some("repair"))
        || (db.rejects.state == "running" && db.rejects.action.as_deref() != Some("preview"))
        || (db.target_positions.state == "running"
            && db.target_positions.action.as_deref() == Some("move"))
}

/// Each database's state, for the header's effects.
pub fn databases(snapshot: &Snapshot, project_of: ProjectOf) -> Vec<DatabaseJobs> {
    snapshot
        .databases
        .iter()
        .map(|db| DatabaseJobs {
            id: db.id.clone(),
            name: db.name.clone(),
            busy: database_busy(db),
            scanning: db.scan.running || analysis_runs(db),
            scan: ScanResult {
                errors: db.scan.errors,
                last_error: db.scan.last_error.clone(),
                target_id: db.scan.target_id,
                project_id: db
                    .scan
                    .target_id
                    .and_then(|target| project_of(&db.id, target)),
            },
        })
        .collect()
}
