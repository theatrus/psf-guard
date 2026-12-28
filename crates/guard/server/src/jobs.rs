//! `GET /api/jobs`: every running, queued and waiting job on the server, as
//! uniform rows for the header's job list.
//!
//! The route reads the same in-memory state as each job's own status route:
//! catalog refreshes, quality scans and analyses, flat measuring, frame
//! sites, duplicate checks and repairs, reject removal, stack builds and
//! processing runs, automatic stack work waiting for the worker, WBPP runs,
//! collaboration transfers, Target Scheduler syncs and imports, backups and
//! catalog installs. It builds each row's title, scope and progress text on
//! the server and returns the rows in the order the header shows them: a
//! person's work first, then automatic work; within each, work that needs a
//! person, running work, each line's queued work in line order, then
//! waiting work.
//!
//! The route also lists each database's state for two client effects: the
//! header refreshes a database's views when its work finishes, and keeps a
//! note of a quality scan's frame errors once the scan ends.

pub mod row;
pub mod state;

mod catalog_rows;
mod list;
mod server_rows;
mod stack_rows;

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Extension, State};
use axum::Json;
use psf_guard_api::access::RequestAccess;
use psf_guard_api::response::ApiResponse;
use psf_stacking::ids::{DatabaseId, ProjectId, TargetId};
use serde_json::Value;

use crate::state::AppState;
use list::{databases, rows};
use state::{DatabaseState, JobsResponse, Snapshot, TsSyncJob};

/// Read every job's state from memory. Naming scheduled refreshes reads a
/// short query each, so call this off the async runtime.
fn snapshot(state: &Arc<AppState>, transfers: Vec<Value>, manages: bool) -> Snapshot {
    let databases = state
        .all_databases()
        .iter()
        .map(|ctx| DatabaseState {
            id: ctx.id.clone(),
            name: ctx.name.clone(),
            refresh: ctx.files.get_cache_refresh_progress(),
            scan: psf_guard_quality::spatial_scan::progress_snapshot(&ctx.spatial_metrics).0,
            backfill: psf_guard_catalog::quality_backfill::snapshot(&ctx.jobs.quality_backfill),
            flats: psf_guard_calibration::flat_measure::status(&**state, &ctx.key()),
            sites: psf_guard_calibration::frame_sites::status(&**state, &ctx.key()),
            duplicates: psf_guard_calibration::duplicates::status(&**state, &ctx.key()),
            rejects: psf_guard_catalog::reject_removal::status(&**state, &ctx.key()),
            target_positions: psf_guard_catalog::target_positions::status(&**state, &ctx.key()),
            grading: psf_guard_calibration::quality::progress(&**state, &ctx.key()),
            health: psf_guard_calibration::health::progress(&**state, &ctx.key()),
            header_reads: psf_guard_calibration::scope::header_reads(&**state, &ctx.key()),
            flat_use: psf_guard_calibration::flat_group_use::refreshing(&**state, &ctx.key()),
            upkeep: psf_guard_catalog::catalog_upkeep::status(&**state, &ctx.key()),
            import: Some(psf_guard_catalog::import_job::progress_snapshot(
                &ctx.jobs.import_job,
            ))
            .filter(|progress| progress.running && !progress.preview),
            export: Some(psf_guard_catalog::export_job::progress_snapshot(
                &ctx.jobs.export_job,
            ))
            .filter(|progress| progress.running),
            pregeneration: psf_guard_catalog::preview_pregeneration::status(&**state, &ctx.key()),
            paused: state.jobs.catalogs.paused_jobs(ctx),
        })
        .collect();
    let backups_allowed = manages && psf_guard_core::host::require_registry_path(state).is_ok();
    Snapshot {
        databases,
        stacks: psf_guard_stack_preview::activity::stack_activity(
            state,
            psf_guard_stack_preview::activity::RefreshPlanning::CachedOnly,
        ),
        wbpp: psf_guard_stack_preview::wbpp_run::wbpp_activity(&**state),
        transfers,
        ts_sync: if manages {
            psf_guard_sync::ts_sync_run::listed_jobs(&**state)
                .into_iter()
                .map(TsSyncJob::from)
                .collect()
        } else {
            Vec::new()
        },
        backup: backups_allowed.then(|| state.jobs.backups.job()).flatten(),
        wbpp_cleanup: psf_guard_stack_preview::wbpp_storage::status(&**state),
        catalog_install: Some(state.installs.catalogs.status().progress),
        noise_model_download: Some(state.installs.models.progress()),
        sky_map_install: Some(state.installs.sky_maps.progress()),
        license_checks: state.jobs.workers.license_checks.running(),
        previews: state.jobs.previews.running(),
        artifact_searches: state.jobs.stack_previews.artifact_searches_under_way(),
        osc_splits: state.jobs.stack_previews.osc_splits_under_way(),
        studio_pictures: state.jobs.stack_previews.studio_rows(),
        fusions: psf_guard_fusion::view::jobs(&**state),
        finished_pictures: psf_guard_finished_pictures::view::jobs(&**state),
        planning_pushes: if manages {
            psf_guard_director::resends_under_way(state)
        } else {
            Vec::new()
        },
        studio_moves: if manages {
            state
                .studio
                .home_moves
                .running()
                .into_iter()
                .map(|(id, running)| {
                    let name = state
                        .get_database(&id)
                        .map_or_else(|| id.to_string(), |ctx| ctx.name.clone());
                    (id, name, running)
                })
                .collect()
        } else {
            Vec::new()
        },
        interactive: state.interactive_job_name(),
    }
}

/// What the jobs route keeps between polls, for the life of the server
/// state.
#[derive(Default)]
pub struct JobsCache {
    /// Projects of targets read before, by database id and target id. A
    /// target's project never changes.
    target_projects: std::sync::Mutex<HashMap<(DatabaseId, TargetId), ProjectId>>,
    /// The transfer list of the last poll that read it in time.
    transfers: std::sync::Mutex<Vec<Value>>,
}

/// How long a poll waits for the Director's transfer list before it uses
/// the last list it read.
const TRANSFERS_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// The project of each target the rows link to. A target not cached yet is
/// read from the database's `target` table only when the shared connection
/// is free: the header's poll never waits for other work. A row whose
/// project is not known links to the database's images instead.
fn project_lookup(
    state: &AppState,
    snapshot: &Snapshot,
) -> HashMap<(DatabaseId, TargetId), ProjectId> {
    let mut wanted: Vec<(DatabaseId, TargetId)> = Vec::new();
    for db in &snapshot.databases {
        for target in [db.scan.target_id, db.backfill.current_target_id]
            .into_iter()
            .flatten()
        {
            wanted.push((db.id.clone(), target));
        }
    }
    for run in &snapshot.wbpp.running {
        if let (None, Some(target)) = (run.project_id, run.target_id) {
            wanted.push((run.db_id.clone(), target));
        }
    }
    for run in &snapshot.wbpp.queued {
        if let (None, Some(target)) = (run.run.project_id, run.run.target_id) {
            wanted.push((run.db_id.clone(), target));
        }
    }
    let mut cached = state
        .jobs
        .route_cache
        .target_projects
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut projects = HashMap::new();
    for (db_id, target) in wanted {
        let key = (db_id.clone(), target);
        if projects.contains_key(&key) {
            continue;
        }
        if let Some(project) = cached.get(&key) {
            projects.insert(key, *project);
            continue;
        }
        let Some(ctx) = state.get_database(&db_id) else {
            continue;
        };
        let Some(conn) = ctx.catalog.try_reader() else {
            continue;
        };
        let project = conn
            .query_row(
                "SELECT projectid FROM target WHERE id = ?1",
                [target],
                |row| row.get::<_, ProjectId>(0),
            )
            .ok();
        if let Some(project) = project {
            cached.insert(key.clone(), project);
            projects.insert(key, project);
        }
    }
    projects
}

/// Build the response from the server's state. `manages` is whether the
/// request may see backups and Target Scheduler syncs: an editor's request
/// on a server that allows database management.
fn build(state: &Arc<AppState>, transfers: Vec<Value>, manages: bool) -> JobsResponse {
    let snapshot = snapshot(state, transfers, manages);
    let projects = project_lookup(state, &snapshot);
    let project_of =
        |db: &DatabaseId, target: TargetId| projects.get(&(db.clone(), target)).copied();
    JobsResponse {
        jobs: rows(&snapshot, &project_of),
        databases: databases(&snapshot, &project_of),
    }
}

/// `GET /api/jobs` — every running, queued and waiting job on the server,
/// as the header lists them, and each database's state for the header's
/// effects. Backups and Target Scheduler syncs are listed only for an
/// editor on a server that allows database management, as their own
/// status routes are.
pub async fn get_jobs(
    State(state): State<Arc<AppState>>,
    access: Option<Extension<RequestAccess>>,
) -> Json<ApiResponse<JobsResponse>> {
    let manages = RequestAccess::manages(
        access.as_ref().map(|Extension(access)| access),
        state.access.database_management_allowed(),
    );
    let transfers =
        match tokio::time::timeout(TRANSFERS_WAIT, psf_guard_director::transfer_jobs(&state)).await
        {
            Ok(transfers) => {
                *state
                    .jobs
                    .route_cache
                    .transfers
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = transfers.clone();
                transfers
            }
            // The Director's store is busy: the transfer rows of the last
            // poll stand in.
            Err(_) => state
                .jobs
                .route_cache
                .transfers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone(),
        };
    let response = tokio::task::spawn_blocking(move || build(&state, transfers, manages))
        .await
        .unwrap_or_else(|error| {
            tracing::warn!("Could not list the jobs: {error}");
            JobsResponse {
                jobs: Vec::new(),
                databases: Vec::new(),
            }
        });
    Json(ApiResponse::success(response))
}

#[cfg(test)]
mod tests;
