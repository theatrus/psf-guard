//! The Sync plugin's sequence reports, from the report route to the Live
//! page.

use crate::state::AppState;
use psf_guard_sync::remote_audit::AuditAction;
use psf_guard_sync::sync_sequence::{sync_live, SEQUENCE_STATUS_CAPABILITY};
use psf_stacking::ids::DatabaseId;
use std::sync::Arc;
use uuid::Uuid;

const TOKEN: &str = "observatory-key-long-enough-to-pass";

fn served() -> (tempfile::TempDir, Arc<AppState>, axum::Router) {
    use axum::routing::{get, post};
    use psf_guard_core::db_registry::{DbEntry, RemoteImageUploadConfig};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rig.sqlite");
    psf_stacking::ts_schema::create_fresh_db(&path).unwrap();
    let mut access = RemoteImageUploadConfig::default();
    access.set_token(TOKEN).unwrap();
    access.sync_enabled = true;
    let entry = DbEntry {
        ts_sync: None,
        id: "observatory".into(),
        name: "Observatory".into(),
        db_path: path.to_string_lossy().into_owned(),
        image_dirs: vec![dir.path().to_string_lossy().into_owned()],
        reject_archive: None,
        remote_image_upload: Some(access),
        export_dir: None,
        process_dir: None,
        studio_dir: None,
        autoimport: None,
        scan_rules: None,
        analyze_new_frames: false,
        pair_calibrated_copies: true,
        scan_calibrated_copies: false,
        processing_overrides: None,
    };
    let state = Arc::new(
        AppState::from_databases(
            vec![entry],
            dir.path().join("cache").to_string_lossy().into_owned(),
            psf_guard_catalog::image_previews::PregenerationConfig::default(),
        )
        .unwrap(),
    );
    let router = axum::Router::new()
        .route(
            "/api/sync/v1/capabilities",
            get(psf_guard_sync::remote_sync::capabilities),
        )
        .route(
            "/api/sync/v1/sequence-status",
            post(psf_guard_sync::sync_sequence::report::<AppState>),
        )
        .with_state(state.clone());
    (dir, state, router)
}

async fn send(
    router: &axum::Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: serde_json::Value,
) -> (u16, serde_json::Value) {
    use tower::ServiceExt;
    let mut request = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header("x-psf-guard-plugin-version", "1.5.0.0");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let body = if body.is_null() {
        axum::body::Body::empty()
    } else {
        axum::body::Body::from(body.to_string())
    };
    let response = router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

fn now_ms() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

#[tokio::test]
async fn a_paired_plugin_reports_its_sequence_and_the_live_view_shows_it() {
    use psf_guard_sync::remote_audit::{AuditOutcome, AuditRecord};
    let (_dir, state, router) = served();
    let (status, capabilities) = send(
        &router,
        "GET",
        "/api/sync/v1/capabilities",
        Some(TOKEN),
        serde_json::Value::Null,
    )
    .await;
    assert_eq!(status, 200, "{capabilities}");
    assert!(capabilities["data"]["capabilities"]
        .as_array()
        .unwrap()
        .contains(&serde_json::json!(SEQUENCE_STATUS_CAPABILITY)));

    let body = serde_json::json!({
        "session_id": Uuid::new_v4(), "reported_at_ms": 100, "running": true,
        "operation": "M 31 › Imaging › Smart Exposure",
        "activity": { "kind": "exposing", "target_name": "M 31", "exposure_seconds": 300.0, "completed": 3, "total": 30 },
    });
    let (status, _) = send(
        &router,
        "POST",
        "/api/sync/v1/sequence-status",
        Some("wrong-key-long-enough-to-pass-too"),
        body.clone(),
    )
    .await;
    assert!(status == 401 || status == 403, "{status}");
    assert!(state
        .remote
        .sync_sequences
        .get(&DatabaseId::from("observatory"))
        .is_none());

    let (status, answer) = send(
        &router,
        "POST",
        "/api/sync/v1/sequence-status",
        Some(TOKEN),
        body,
    )
    .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["data"]["accepted"], true);

    state.remote.audit.record(
        "observatory",
        AuditAction::Apply,
        AuditOutcome::Ok,
        AuditRecord {
            operation: Some("merge"),
            ..Default::default()
        },
    );
    let catalog = state
        .get_database(&DatabaseId::from("observatory"))
        .unwrap();
    let live = sync_live(&*state, &catalog, now_ms()).unwrap();
    assert!(live.last_contact_ms.is_some());
    assert_eq!(live.plugin_version.as_deref(), Some("1.5.0.0"));
    assert_eq!(
        live.latest_action.unwrap().operation.as_deref(),
        Some("merge")
    );
    let sequence = live.sequence.unwrap();
    assert_eq!(
        sequence.activity.unwrap().target_name.as_deref(),
        Some("M 31")
    );
    assert!(!live.sequence_stale);
}
