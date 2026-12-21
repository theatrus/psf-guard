//! Target Scheduler sync jobs on the server: stopping and listing them,
//! and checking the connection between a sync's phases.

use crate::server::state::AppState;
use axum::extract::{Path as UrlPath, State};
use psf_guard_core::db_registry::DbRegistry;
use psf_guard_core::ts_sync_settings::Settings;
use psf_guard_sync::ts_sync_run::{current_settings, status_route, stop_route};
use psf_stacking::ids::DatabaseId;
use std::sync::Arc;

#[tokio::test]
async fn phase_boundary_refuses_stopped_removed_or_replaced_connections() {
    let temporary = tempfile::tempdir().unwrap();
    let state = Arc::new(
        AppState::from_databases(
            vec![],
            temporary
                .path()
                .join("cache")
                .to_string_lossy()
                .into_owned(),
            psf_guard_catalog::image_previews::PregenerationConfig::default(),
        )
        .unwrap(),
    );
    state.access.set_database_management(true);
    let catalog = temporary
        .path()
        .join("owned.sqlite")
        .to_string_lossy()
        .into_owned();
    let settings = Settings {
        source_path: temporary
            .path()
            .join("ts.sqlite")
            .to_string_lossy()
            .into_owned(),
        ..Default::default()
    };
    let mut registry = DbRegistry::default();
    registry
        .add("Rig".into(), catalog.clone(), vec![], Some("rig".into()))
        .unwrap();
    registry.databases[0].ts_sync = Some(settings.clone());
    let path = temporary.path().join("registry.json");
    registry.save(&path).unwrap();
    *state.registry.path.write().unwrap() = Some(path.clone());
    assert!(current_settings(&*state, &DatabaseId::from("rig"), &catalog, &settings).is_ok());
    state
        .jobs
        .ts_sync
        .begin("rig".into(), Some("rig".into()), "Rig".into(), true)
        .unwrap();
    let _ = stop_route(State(state.clone()), UrlPath("rig".into()))
        .await
        .unwrap();
    assert!(
        current_settings(&*state, &DatabaseId::from("rig"), &catalog, &settings)
            .unwrap_err()
            .is::<psf_guard_backup::sqlite_copy::Cancelled>()
    );
    state
        .jobs
        .ts_sync
        .finish("rig", Err(psf_guard_backup::sqlite_copy::Cancelled.into()));
    state
        .jobs
        .ts_sync
        .begin("rig".into(), Some("rig".into()), "Rig".into(), true)
        .unwrap();
    registry.databases[0].ts_sync = None;
    registry.save(&path).unwrap();
    assert!(current_settings(&*state, &DatabaseId::from("rig"), &catalog, &settings).is_err());
    let mut changed = settings.clone();
    changed.source_path.push_str(".replacement");
    registry.databases[0].ts_sync = Some(changed);
    registry.save(&path).unwrap();
    assert!(current_settings(&*state, &DatabaseId::from("rig"), &catalog, &settings).is_err());
    registry.databases[0].ts_sync = Some(settings.clone());
    registry.databases[0].db_path.push_str(".replacement");
    registry.save(&path).unwrap();
    assert!(current_settings(&*state, &DatabaseId::from("rig"), &catalog, &settings).is_err());
    state.shutdown.begin();
    assert!(
        current_settings(&*state, &DatabaseId::from("rig"), &catalog, &settings)
            .unwrap_err()
            .is::<psf_guard_backup::sqlite_copy::Cancelled>()
    );
}

#[tokio::test]
async fn removing_a_catalog_keeps_its_running_job_visible_until_it_stops() {
    let temporary = tempfile::tempdir().unwrap();
    let state = Arc::new(
        AppState::from_databases(
            vec![],
            temporary
                .path()
                .join("cache")
                .to_string_lossy()
                .into_owned(),
            psf_guard_catalog::image_previews::PregenerationConfig::default(),
        )
        .unwrap(),
    );
    state.access.set_database_management(true);
    state
        .jobs
        .ts_sync
        .begin("removed".into(), Some("removed".into()), "Rig".into(), true)
        .unwrap();
    let jobs = status_route(State(state.clone()))
        .await
        .unwrap()
        .0
        .data
        .unwrap();
    assert_eq!(jobs.len(), 1);
    let _ = stop_route(State(state.clone()), UrlPath("removed".into()))
        .await
        .unwrap();
    assert!(state.jobs.ts_sync.stopped("removed"));
    state.jobs.ts_sync.finish(
        "removed",
        Err(psf_guard_backup::sqlite_copy::Cancelled.into()),
    );
    let jobs = status_route(State(state.clone()))
        .await
        .unwrap()
        .0
        .data
        .unwrap();
    assert!(jobs.is_empty());
    state.shutdown.begin();
}
