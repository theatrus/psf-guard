//! Target moves through the HTTP API, with stack indices on disk.

use crate::server::state::AppState;
use axum::{body::Body, http::Request, Router};
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

struct Rig {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    stacks: std::path::PathBuf,
    app: Router,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rig.sqlite");
    let images = dir.path().join("images");
    std::fs::create_dir_all(&images).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    psf_stacking::ts_schema::apply_schema(&conn).unwrap();
    conn.execute_batch(
        "INSERT INTO project (Id,profileId,name,state,guid) VALUES
            (1,'p','Bubble',1,'pg1'), (2,'p','Cassiopeia',1,'pg2'), (3,'other','Other rig',1,'pg3');
         INSERT INTO target (Id,name,active,ra,dec,epochcode,projectid,guid) VALUES
            (1,'Bubble Nebula',1,23.3,61.2,0,1,'tg1'), (2,'Bubble Nebula',1,23.3,61.2,0,2,'tg2');
         INSERT INTO exposuretemplate (Id,profileId,name,filtername,guid) VALUES (1,'p','SII','SII','eg');
         INSERT INTO exposureplan (Id,profileId,exposure,desired,acquired,accepted,targetid,exposureTemplateId,guid)
            VALUES (1,'p',300,50,1,0,1,1,'lg');
         INSERT INTO acquiredimage (Id,projectId,targetId,acquireddate,filtername,gradingStatus,metadata,profileId,exposureId,guid)
            VALUES (1,1,1,1000,'SII',0,'{}','p',1,'ig1');",
    )
    .unwrap();
    drop(conn);
    let catalog = crate::server::databases::database_context::DatabaseContext::new(
        "rig".into(),
        "Rig".into(),
        path.display().to_string(),
        crate::server::databases::database_context::DatabaseFolders::images(vec![images
            .display()
            .to_string()]),
        dir.path().join("cache"),
    )
    .unwrap();
    let stacks = psf_guard_core::storage::stacks(&catalog.stack_root);
    std::fs::create_dir_all(&stacks).unwrap();
    std::fs::write(
        stacks.join("latest-project-1.json"),
        json!({"project_id": 1, "database_id": "rig", "groups": [
            {"job_id": "sii", "created_unix_seconds": 1,
             "group": {"index": 0, "target_id": 1, "filter_name": "SII"}}]})
        .to_string(),
    )
    .unwrap();
    let state = AppState::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
    {
        let mut databases = state.databases.write().unwrap();
        databases.clear();
        databases.insert(catalog.id.clone(), Arc::new(catalog));
    }
    let app = Router::new().nest("/api", crate::server::api_router(Arc::new(state)));
    Rig {
        _dir: dir,
        path,
        stacks,
        app,
    }
}

async fn send(app: &Router, method: &str, uri: &str, body: Value) -> (u16, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn target(rig: &Rig) -> (i32, String) {
    rusqlite::Connection::open(&rig.path)
        .unwrap()
        .query_row(
            "SELECT projectid, name FROM target WHERE Id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn index_jobs(rig: &Rig, project: i32) -> Vec<String> {
    let path = rig.stacks.join(format!("latest-project-{project}.json"));
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let index: Value = serde_json::from_slice(&bytes).unwrap();
    index["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["job_id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn put_refuses_a_move_without_changing_anything_else() {
    let rig = rig();
    let (status, body) = send(
        &rig.app,
        "PUT",
        "/api/db/rig/targets/1",
        json!({ "name": "Renamed", "active": false, "project_id": 3 }),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("has 1 exposure"),
        "{body}"
    );
    assert_eq!(target(&rig), (1, "Bubble Nebula".to_string()));
    let active: bool = rusqlite::Connection::open(&rig.path)
        .unwrap()
        .query_row("SELECT active FROM target WHERE Id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(active, "a refused move leaves the other changes unmade");

    let (status, body) = send(
        &rig.app,
        "PUT",
        "/api/db/rig/targets/1",
        json!({ "project_id": 2 }),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("Merge target"),
        "{body}"
    );
    assert_eq!(index_jobs(&rig, 1), ["sii"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stack_previews_follow_a_target_moved_by_put_and_by_apply() {
    let rig = rig();
    let (status, body) = send(
        &rig.app,
        "PUT",
        "/api/db/rig/targets/1",
        json!({ "name": "Bubble Nebula west", "project_id": 2 }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["images_moved"], 1);
    assert_eq!(target(&rig), (2, "Bubble Nebula west".to_string()));
    assert_eq!(index_jobs(&rig, 2), ["sii"]);
    assert!(index_jobs(&rig, 1).is_empty());

    let operation = json!({ "kind": "move_target", "target_id": 1,
        "destination": { "project_id": 1 } });
    let (status, preview) = send(
        &rig.app,
        "POST",
        "/api/db/rig/organization/preview",
        operation.clone(),
    )
    .await;
    assert_eq!(status, 200, "{preview}");
    let fingerprint = preview["data"]["fingerprint"].as_str().unwrap();
    let (status, result) = send(
        &rig.app,
        "POST",
        "/api/db/rig/organization/apply",
        json!({ "operation": operation, "expected_fingerprint": fingerprint }),
    )
    .await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["data"]["source_project_id"], 2);
    assert_eq!(target(&rig).0, 1);
    assert_eq!(index_jobs(&rig, 1), ["sii"]);
    assert!(index_jobs(&rig, 2).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn put_refuses_invalid_fields_without_renaming() {
    let rig = rig();
    let (status, body) = send(
        &rig.app,
        "PUT",
        "/api/db/rig/targets/1",
        json!({ "name": "Renamed", "ra_hours": 25.0 }),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(target(&rig), (1, "Bubble Nebula".to_string()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_target_merge_removes_the_merged_targets_stack_previews() {
    let rig = rig();
    let operation = json!({ "kind": "merge_targets", "source_target_id": 1,
        "destination_target_id": 2 });
    let (status, preview) = send(
        &rig.app,
        "POST",
        "/api/db/rig/organization/preview",
        operation.clone(),
    )
    .await;
    assert_eq!(status, 200, "{preview}");
    let fingerprint = preview["data"]["fingerprint"].as_str().unwrap();
    let (status, result) = send(
        &rig.app,
        "POST",
        "/api/db/rig/organization/apply",
        json!({ "operation": operation, "expected_fingerprint": fingerprint }),
    )
    .await;
    assert_eq!(status, 200, "{result}");
    assert!(index_jobs(&rig, 1).is_empty());
}
