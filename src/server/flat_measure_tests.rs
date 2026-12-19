//! Flat measuring through the server's routes: a forget or a use/exclude
//! choice queues the frames' rig alone.

use crate::server::state::AppState;
use axum::extract::State;
use axum::Json;
use psf_guard_calibration::flat_measure::status;
use psf_guard_calibration::test_library::library;
use std::sync::Arc;

/// A forget through its route queues the forgotten frame's rig alone.
#[tokio::test]
async fn forgetting_through_the_route_queues_its_rig() {
    let library = library();
    let state = Arc::new(
        AppState::new(
            library.path.clone(),
            vec![library.root.to_string_lossy().into_owned()],
            library.root.join("cache").to_string_lossy().into_owned(),
            Default::default(),
        )
        .unwrap(),
    );
    let ctx = state.all_databases()[0].clone();
    let path = ctx.database_path.clone();
    let ctx: Arc<dyn psf_guard_stack_preview::catalog::StackCatalog> = ctx;
    let uuid: String = library
        .conn
        .query_row(
            "SELECT frame_uuid FROM psf_guard_calibration_frame WHERE source_path LIKE '%b2-0.fits'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let _ = psf_guard_calibration::library::forget_calibration_frames(
        State(Arc::clone(&state)),
        psf_guard_stack_preview::catalog::RouteCatalog(ctx),
        Json(
            psf_guard_calibration::library::ForgetCalibrationFramesRequest {
                frame_uuids: vec![uuid],
            },
        ),
    )
    .await
    .unwrap();
    let queued = status(&*state, &psf_guard_core::catalog::CatalogKey::of(&path));
    assert_eq!(queued.rigs, std::slice::from_ref(&library.b), "{queued:?}");
    state
        .jobs
        .catalogs
        .calibration
        .flat_measure
        .job(&psf_guard_core::catalog::CatalogKey::of(&path))
        .pause();
}

/// A use/exclude choice through its route queues the frames' rig alone.
#[tokio::test]
async fn a_keep_out_choice_through_the_route_queues_its_rig() {
    let library = library();
    let state = Arc::new(
        AppState::new(
            library.path.clone(),
            vec![library.root.to_string_lossy().into_owned()],
            library.root.join("cache").to_string_lossy().into_owned(),
            Default::default(),
        )
        .unwrap(),
    );
    let ctx = state.all_databases()[0].clone();
    let path = ctx.database_path.clone();
    let ctx: Arc<dyn psf_guard_stack_preview::catalog::StackCatalog> = ctx;
    let uuid: String = library
        .conn
        .query_row(
            "SELECT frame_uuid FROM psf_guard_calibration_frame WHERE source_path LIKE '%a1-0.fits'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let _ = psf_guard_calibration::library::set_calibration_quality_override(
        State(Arc::clone(&state)),
        psf_guard_stack_preview::catalog::RouteCatalog(ctx),
        Json(
            psf_guard_calibration::library::SetCalibrationQualityOverrideRequest {
                frame_uuids: vec![uuid],
                choice: "exclude".into(),
            },
        ),
    )
    .await
    .unwrap();
    let queued = status(&*state, &psf_guard_core::catalog::CatalogKey::of(&path));
    assert_eq!(queued.rigs, std::slice::from_ref(&library.a), "{queued:?}");
    state
        .jobs
        .catalogs
        .calibration
        .flat_measure
        .job(&psf_guard_core::catalog::CatalogKey::of(&path))
        .pause();
}
