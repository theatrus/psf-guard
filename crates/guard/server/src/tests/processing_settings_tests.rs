//! Processing defaults and per-database overrides, saved through the
//! settings crate and applied to the server's open catalogs.

use crate::state::AppState;
use axum::{extract::State, Json};
use psf_guard_api::error::AppError;
use psf_guard_core::db_registry::DbRegistry;
use psf_guard_core::host::require_registry_path;
use psf_guard_settings::processing::{save, UpdateProcessing};
use psf_stacking::ids::DatabaseId;
use std::sync::Arc;

fn fixture() -> (tempfile::TempDir, Arc<AppState>) {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = DbRegistry::default();
    for id in ["legacy", "inherited"] {
        let file = dir.path().join(format!("{id}.sqlite"));
        drop(psf_stacking::ts_schema::create_fresh_db(&file).unwrap());
        let entry = registry
            .add(
                id.into(),
                file.to_string_lossy().into(),
                vec![dir.path().to_string_lossy().into_owned()],
                Some(id.into()),
            )
            .unwrap();
        let _ = entry;
    }
    registry.databases[0].processing_overrides = None;
    let path = dir.path().join("registry.json");
    registry.save(&path).unwrap();
    let state = Arc::new(
        AppState::from_databases(
            registry.databases,
            dir.path().join("cache").to_string_lossy().into_owned(),
            psf_guard_catalog::image_previews::PregenerationConfig::default(),
        )
        .unwrap(),
    );
    state.registry.set_path(Some(path));
    state.access.set_database_management(true);
    (dir, state)
}
fn change(database: Option<&str>, values: &[(&str, Option<bool>)]) -> UpdateProcessing {
    UpdateProcessing {
        database_id: database.map(DatabaseId::from),
        values: values
            .iter()
            .map(|(key, value)| (key.to_string(), *value))
            .collect(),
    }
}
#[tokio::test]
async fn defaults_override_reset_and_reload_preserve_scope_and_legacy_choices() {
    let (_dir, state) = fixture();
    save(
        &state,
        change(None, &[("pair_calibrated_copies", Some(false))]),
    )
    .await
    .unwrap();
    assert!(state
        .get_database(&DatabaseId::from("legacy"))
        .unwrap()
        .settings
        .pair_calibrated_copies
        .is_on());
    assert!(!state
        .get_database(&DatabaseId::from("inherited"))
        .unwrap()
        .settings
        .pair_calibrated_copies
        .is_on());
    save(
        &state,
        change(Some("inherited"), &[("pair_calibrated_copies", Some(true))]),
    )
    .await
    .unwrap();
    assert!(state
        .get_database(&DatabaseId::from("inherited"))
        .unwrap()
        .settings
        .pair_calibrated_copies
        .is_on());
    // Reset one legacy choice without changing its other explicit values.
    save(
        &state,
        change(Some("legacy"), &[("pair_calibrated_copies", None)]),
    )
    .await
    .unwrap();
    let path = require_registry_path(&state).unwrap();
    let registry = DbRegistry::load_or_init(&path).unwrap();
    let legacy = registry.find(&DatabaseId::from("legacy")).unwrap();
    assert!(!legacy.pair_calibrated_copies);
    assert_eq!(legacy.processing_overrides().pair_calibrated_copies, None);
    assert_eq!(
        legacy.processing_overrides().analyze_new_frames,
        Some(false)
    );
    assert!(
        registry
            .find(&DatabaseId::from("inherited"))
            .unwrap()
            .pair_calibrated_copies
    );
    let restarted = AppState::from_databases(
        registry.databases,
        path.parent()
            .unwrap()
            .join("restart-cache")
            .to_string_lossy()
            .into_owned(),
        psf_guard_catalog::image_previews::PregenerationConfig::default(),
    )
    .unwrap();
    assert!(!restarted
        .get_database(&DatabaseId::from("legacy"))
        .unwrap()
        .settings
        .pair_calibrated_copies
        .is_on());
    assert!(restarted
        .get_database(&DatabaseId::from("inherited"))
        .unwrap()
        .settings
        .pair_calibrated_copies
        .is_on());
}
#[tokio::test]
async fn rejects_unknown_fields_missing_databases_and_ungated_saves_without_writing() {
    let (_dir, state) = fixture();
    let path = require_registry_path(&state).unwrap();
    let before = std::fs::read(&path).unwrap();
    for request in [
        change(None, &[("unknown", Some(true))]),
        change(Some("removed"), &[("pair_calibrated_copies", None)]),
        change(None, &[("pair_calibrated_copies", None)]),
    ] {
        assert!(save(&state, request).await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
    state.access.set_database_management(false);
    assert!(matches!(
        save(
            &state,
            change(None, &[("pair_calibrated_copies", Some(false))])
        )
        .await,
        Err(AppError::Forbidden(_))
    ));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}
#[tokio::test]
async fn concurrent_partial_defaults_and_legacy_api_saves_keep_explicit_overrides() {
    let (_dir, state) = fixture();
    let (a, b) = tokio::join!(
        save(
            &state,
            change(None, &[("pair_calibrated_copies", Some(false))])
        ),
        save(
            &state,
            change(None, &[("scan_calibrated_copies", Some(true))])
        )
    );
    a.unwrap();
    b.unwrap();
    let response = crate::handlers::update_calibrated_copies(
        State(state.clone()),
        crate::databases::extract::DbContext(
            state.get_database(&DatabaseId::from("inherited")).unwrap(),
        ),
        Json(crate::handlers::CalibratedCopiesRequest {
            pair: Some(true),
            scan_calibrated: None,
        }),
    )
    .await;
    assert!(response.is_ok());
    save(
        &state,
        change(None, &[("scan_calibrated_copies", Some(false))]),
    )
    .await
    .unwrap();
    let registry = DbRegistry::load_or_init(&require_registry_path(&state).unwrap()).unwrap();
    assert!(!registry.processing_defaults.pair_calibrated_copies);
    assert!(!registry.processing_defaults.scan_calibrated_copies);
    assert_eq!(
        registry
            .find(&DatabaseId::from("inherited"))
            .unwrap()
            .processing_overrides()
            .pair_calibrated_copies,
        Some(true)
    );
    assert!(state
        .get_database(&DatabaseId::from("inherited"))
        .unwrap()
        .settings
        .pair_calibrated_copies
        .is_on());
    assert!(!state
        .get_database(&DatabaseId::from("inherited"))
        .unwrap()
        .settings
        .scan_calibrated_copies
        .is_on());
}
