//! The quality scans as the server runs them: the scan route, and Pause
//! and Resume on the server's job controls.

use std::sync::Arc;

use crate::server::database_context::DatabaseContext;
use crate::server::state::AppState;
use psf_guard_catalog::quality_backfill;
use psf_guard_catalog::quality_scans::{queue_analysis, queue_scan, SpatialScanRequest};
use psf_guard_core::host::ServerRuntime;
use psf_guard_quality::spatial_scan;
use std::time::Duration;

/// A catalog file with two targets and no frames, and a server that lists
/// it. The runner reads the catalog on a connection of its own, so the
/// catalog must be a file.
fn catalog(directory: &std::path::Path) -> (Arc<AppState>, Arc<DatabaseContext>) {
    let path = directory.join("catalog.sqlite");
    let conn = rusqlite::Connection::open(&path).unwrap();
    psf_stacking::ts_schema::apply_schema(&conn).unwrap();
    conn.execute_batch(
        "INSERT INTO project(Id,name,profileId,guid) VALUES(1,'Project','profile','project-one');
         INSERT INTO target(Id,name,projectId,active,ra,dec,epochcode,rotation,roi,guid)
             VALUES(1,'One',1,1,10,20,0,0,100,'target-one'),
                   (2,'Two',1,1,11,21,0,0,100,'target-two');",
    )
    .unwrap();
    let mut ctx = DatabaseContext::new_for_test(conn);
    ctx.database_path = path.to_string_lossy().into_owned();
    ctx.use_storage_for_test(directory);
    let ctx = Arc::new(ctx);
    let state = Arc::new(AppState::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    state
        .databases
        .write()
        .unwrap()
        .insert(ctx.id.clone(), Arc::clone(&ctx));
    (state, ctx)
}

fn request(target_id: psf_stacking::ids::TargetId) -> SpatialScanRequest {
    SpatialScanRequest {
        target_id,
        filter_name: None,
        force: false,
        force_spatial: false,
        force_astrometry: false,
        force_satellites: false,
        fill_metadata: Some(false),
    }
}

/// Whether a scan just queued shows as this scan: still running, or
/// already finished.
fn settled_or_running(progress: &spatial_scan::SpatialScanProgress) -> bool {
    progress.running || (progress.stage == "complete" && progress.finished_at.is_some())
}

async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_scan_route_queues_and_answers_at_once() {
    let directory = tempfile::tempdir().unwrap();
    let (state, ctx) = catalog(directory.path());
    let axum::Json(response) = psf_guard_catalog::routes::quality_scans::start_spatial_scan(
        axum::extract::State(Arc::clone(&state)),
        psf_guard_catalog::organized::RouteCatalog(Arc::clone(&ctx) as _),
        axum::Json(request(psf_stacking::ids::TargetId(2))),
    )
    .await
    .unwrap();
    let data = response.data.unwrap();
    assert!(data.started);
    // A page polls from the answer on. The empty catalog can let the scan
    // finish before the route reads its progress.
    assert!(
        settled_or_running(&data.progress),
        "{}",
        serde_json::to_string(&data.progress).unwrap()
    );
    assert_eq!(
        data.progress.target_id,
        Some(psf_stacking::ids::TargetId(2))
    );
    let job = state.jobs.catalogs.catalog.quality_scans.job(&ctx.key());
    until("the runner never exited", || !job.queue().has_runner()).await;
    // While the server shuts down, nothing is queued.
    state.shutdown().begin();
    let axum::Json(response) = psf_guard_catalog::routes::quality_scans::start_spatial_scan(
        axum::extract::State(Arc::clone(&state)),
        psf_guard_catalog::organized::RouteCatalog(Arc::clone(&ctx) as _),
        axum::Json(request(psf_stacking::ids::TargetId(2))),
    )
    .await
    .unwrap();
    assert!(!response.data.unwrap().started);
}

/// A pause holds the analysis, but a person's scan still runs; Resume
/// scans the analysis's targets.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_holds_the_analysis_but_not_a_persons_scan() {
    let directory = tempfile::tempdir().unwrap();
    let (state, ctx) = catalog(directory.path());
    let jobs = &state.jobs.catalogs;
    assert!(jobs.pause(crate::server::catalog_jobs::PausableJob::Quality, &ctx));
    assert!(queue_analysis(
        &state,
        ctx.clone(),
        vec![
            psf_stacking::ids::TargetId(1),
            psf_stacking::ids::TargetId(2)
        ],
        false,
        false
    ));
    let job = jobs.catalog.quality_scans.job(&ctx.key());
    assert!(!job.queue().has_runner(), "the paused analysis waits");

    assert!(queue_scan(
        &state,
        ctx.clone(),
        request(psf_stacking::ids::TargetId(1))
    ));
    until("the person's scan runs", || {
        !job.queue().has_runner()
            && !spatial_scan::progress_snapshot(&ctx.spatial_metrics)
                .0
                .running
    })
    .await;
    assert_eq!(
        quality_backfill::snapshot(&ctx.jobs.quality_backfill).processed_targets,
        0,
        "the analysis is still held"
    );

    assert!(jobs.resume(
        &state,
        crate::server::catalog_jobs::PausableJob::Quality,
        &ctx
    ));
    until("the analysis finishes after Resume", || {
        !quality_backfill::snapshot(&ctx.jobs.quality_backfill).running
    })
    .await;
    assert_eq!(
        quality_backfill::snapshot(&ctx.jobs.quality_backfill).processed_targets,
        2
    );
}
