//! The flat-history routes as the server mounts them: Sync keys, the audit
//! log and catalog lookup against the server's own state.

use std::sync::Arc;

use axum::{
    body::Body,
    http::{Request, StatusCode},
    routing::{get, post},
    Router,
};
use http_body_util::BodyExt;
use psf_guard_sync::flat_history::{acknowledge, invalidate, list, pending, snapshot};
use rusqlite::Connection;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::server::{database_context::DatabaseContext, state::AppState};
use psf_stacking::ids::DatabaseId;

const ORIGIN: &str = "11111111-1111-4111-8111-111111111111";
const TARGET: &str = "33333333-3333-4333-8333-333333333333";
const TOKEN: &str = "flat-history-test-token-1234567890";

fn capture(id: i64) -> Value {
    json!({
        "source_row_id": id,
        "fingerprint": format!("{id:064x}"),
        "target_guid": TARGET,
        "target_name": "M31",
        "profile_id": "profile-one",
        "light_session_date": 100,
        "light_session_id": 42,
        "flats_taken_date": 200 + id,
        "flats_type": "AFTER",
        "filter_name": "L",
        "gain": 100,
        "offset": 50,
        "bin": 1,
        "readout_mode": 0,
        "rotation": 0.0,
        "roi": 1.0
    })
}

fn history_table_exists(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' \
         AND name='psf_guard_scheduler_flat_history')",
        [],
        |row| row.get(0),
    )
    .unwrap()
}

fn http_fixture() -> (tempfile::TempDir, Arc<AppState>, Router) {
    let directory = tempfile::tempdir().unwrap();
    let state = AppState::new_for_test(Connection::open_in_memory().unwrap());
    let mut state = state;
    state.remote.audit = psf_guard_sync::remote_audit::RemoteAuditLog::new(directory.path());
    let state = Arc::new(state);
    let mut databases = state.databases.write().unwrap();
    databases.clear();
    for (id, token, sync_enabled) in [
        ("test", TOKEN, true),
        ("other", "other-flat-history-token-1234567890", true),
        ("disabled", "disabled-flat-history-token-1234567890", false),
    ] {
        let path = directory.path().join(format!("{id}.sqlite"));
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE flathistory (Id INTEGER PRIMARY KEY); INSERT INTO flathistory VALUES (1);").unwrap();
        let mut ctx = DatabaseContext::new_for_test(conn);
        ctx.id = id.into();
        ctx.database_path = path.to_string_lossy().into_owned();
        let mut config = psf_guard_core::db_registry::RemoteImageUploadConfig {
            sync_enabled,
            ..Default::default()
        };
        config.set_token(token).unwrap();
        ctx.settings.remote_image_upload = Some(config);
        databases.insert(id.into(), Arc::new(ctx));
    }
    drop(databases);
    let router = Router::new()
        .route(
            "/api/sync/v1/capabilities",
            get(psf_guard_sync::remote_sync::capabilities),
        )
        .route("/api/sync/v1/flat-history/snapshot", post(snapshot))
        .route("/api/sync/v1/flat-history/pending", post(pending))
        .route("/api/sync/v1/flat-history/acknowledge", post(acknowledge))
        .route("/api/db/{db_id}/flat-history", get(list))
        .route("/api/db/{db_id}/flat-history/invalidate", post(invalidate))
        .with_state(Arc::clone(&state));
    (directory, state, router)
}

async fn call(
    router: &Router,
    method: &str,
    url: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(url);
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let request = if let Some(body) = body {
        request
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    } else {
        request.body(Body::empty()).unwrap()
    };
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn snapshot_json() -> Value {
    json!({"protocol_version":1,"catalog_id":"test","origin_id":ORIGIN,"source_name":"C925","records":[capture(1)]})
}

#[tokio::test]
async fn http_routes_enforce_token_scope_sync_grant_management_and_echo_origin() {
    let (_directory, state, router) = http_fixture();
    let snapshot_url = "/api/sync/v1/flat-history/snapshot";
    assert_eq!(
        call(&router, "POST", snapshot_url, None, Some(snapshot_json()))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &router,
            "POST",
            snapshot_url,
            Some("bad-token"),
            Some(snapshot_json())
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &router,
            "POST",
            snapshot_url,
            Some("other-flat-history-token-1234567890"),
            Some(snapshot_json())
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &router,
            "POST",
            snapshot_url,
            Some("disabled-flat-history-token-1234567890"),
            Some(snapshot_json())
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (_, capabilities) = call(
        &router,
        "GET",
        "/api/sync/v1/capabilities",
        Some(TOKEN),
        None,
    )
    .await;
    assert!(capabilities["data"]["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("flat_history_v1")));
    let (status, result) = call(
        &router,
        "POST",
        snapshot_url,
        Some(TOKEN),
        Some(snapshot_json()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["data"]["origin_id"], ORIGIN);
    assert_eq!(result["data"]["catalog_id"], "test");
    assert_eq!(result["data"]["received"], 1);
    let (status, page) = call(
        &router,
        "GET",
        "/api/db/test/flat-history?state=recorded&limit=1&offset=0&q=M31",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["data"]["total"], 1);
    assert_eq!(page["data"]["records"][0]["target_guid"], TARGET);
    let record_id = page["data"]["records"][0]["record_id"].as_str().unwrap();
    // An editor's row edit: no database-management gate.
    let invalidation = json!({"record_ids":[record_id],"reason":"Flat panel reflection"});
    assert!(!state.access.database_management_allowed());
    assert_eq!(
        call(
            &router,
            "POST",
            "/api/db/test/flat-history/invalidate",
            None,
            Some(invalidation)
        )
        .await
        .0,
        StatusCode::OK
    );
    let pending = json!({"protocol_version":1,"catalog_id":"test","origin_id":ORIGIN});
    let (status, result) = call(
        &router,
        "POST",
        "/api/sync/v1/flat-history/pending",
        Some(TOKEN),
        Some(pending),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["data"]["decisions"][0]["record_id"], record_id);
    let ack = json!({"protocol_version":1,"catalog_id":"test","origin_id":ORIGIN,"results":[{
        "record_id":record_id,"source_row_id":1,"fingerprint":capture(1)["fingerprint"],"status":"removed","detail":"Removed native coverage"
    }]});
    let (status, result) = call(
        &router,
        "POST",
        "/api/sync/v1/flat-history/acknowledge",
        Some(TOKEN),
        Some(ack),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["data"]["acknowledged"], 1);
    let conn = state.get_database(&DatabaseId::from("test")).unwrap().db();
    let conn = conn.lock().unwrap();
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM flathistory", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        1,
        "server must not delete native history"
    );
    let other = state.get_database(&DatabaseId::from("other")).unwrap().db();
    assert!(!history_table_exists(&other.lock().unwrap()));
}
