//! Remote plugin protocol coverage: token scope, export, preview, and apply.

use std::{path::PathBuf, sync::Arc};

use axum::{
    body::Body,
    extract::DefaultBodyLimit,
    http::{Request, StatusCode},
    routing::{get, post},
    Router,
};
use http_body_util::BodyExt;
use psf_guard::server::state::AppState;
use psf_guard_catalog::image_previews::PregenerationConfig;
use psf_guard_core::db_registry::{DbEntry, RemoteImageUploadConfig};
use psf_guard_sync::remote_sync;
use rusqlite::Connection;
use serde_json::{json, Value};
use tempfile::tempdir;
use tower::ServiceExt;

const SOURCE_TOKEN: &str = "source-remote-api-key-1234567890";
const DESTINATION_TOKEN: &str = "destination-remote-api-key-123456";

fn schema(connection: &Connection) {
    connection
        .execute_batch(
            "PRAGMA user_version=22;
             CREATE TABLE project (Id INTEGER PRIMARY KEY, profileId TEXT, name TEXT, description TEXT, state INTEGER, priority INTEGER, guid TEXT);
             CREATE TABLE target (Id INTEGER PRIMARY KEY, name TEXT, active INTEGER, ra REAL, dec REAL, epochcode INTEGER, projectid INTEGER, guid TEXT);
             CREATE TABLE exposuretemplate (Id INTEGER PRIMARY KEY, profileId TEXT, name TEXT, filtername TEXT, gain INTEGER, guid TEXT);
             CREATE TABLE exposureplan (Id INTEGER PRIMARY KEY, profileId TEXT, exposure REAL, desired INTEGER, acquired INTEGER, accepted INTEGER, enabled INTEGER, targetid INTEGER, exposureTemplateId INTEGER, guid TEXT);
             CREATE TABLE acquiredimage (Id INTEGER PRIMARY KEY, projectId INTEGER, targetId INTEGER, acquireddate INTEGER, filtername TEXT, gradingStatus INTEGER NOT NULL, metadata TEXT NOT NULL, rejectreason TEXT, profileId TEXT, exposureId INTEGER, guid TEXT);
             CREATE TABLE ruleweight (Id INTEGER PRIMARY KEY, name TEXT, weight REAL, projectid INTEGER);
             CREATE TABLE imagedata (Id INTEGER PRIMARY KEY, tag TEXT, imagedata BLOB, acquiredimageid INTEGER, width INTEGER, height INTEGER);",
        )
        .unwrap();
}

fn api_config(token: &str) -> RemoteImageUploadConfig {
    let mut config = RemoteImageUploadConfig {
        enabled: false,
        sync_enabled: true,
        ..Default::default()
    };
    config.set_token(token).unwrap();
    config
}

/// A key configured for image upload only, from before the sync protocol.
fn upload_only_config(token: &str) -> RemoteImageUploadConfig {
    let mut config = api_config(token);
    config.sync_enabled = false;
    config
}

fn app(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/sync/v1/capabilities", get(remote_sync::capabilities))
        .route(
            "/api/sync/v1/previews",
            post(remote_sync::create_preview)
                .layer(DefaultBodyLimit::max(remote_sync::MAX_SYNC_BODY_BYTES)),
        )
        .route(
            "/api/sync/v1/previews/{preview_id}",
            get(remote_sync::get_preview),
        )
        .route(
            "/api/sync/v1/previews/{preview_id}/apply",
            post(remote_sync::apply_preview),
        )
        .route(
            "/api/sync/v1/previews/{preview_id}/refresh",
            post(remote_sync::refresh_preview),
        )
        .route("/api/sync/v1/exports", post(remote_sync::create_export))
        .route(
            "/api/sync/v1/exports/{export_id}",
            get(remote_sync::get_export),
        )
        .route(
            "/api/sync/v1/jobs/{job_id}",
            get(remote_sync::get_preview_job),
        )
        .route(
            "/api/db/{db_id}/images/generation-status",
            post(psf_guard_catalog::routes::annotated::post_generation_status::<AppState>),
        )
        .with_state(state)
}

async fn call(
    app: Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let response = app
        .oneshot(
            builder
                .body(body.map_or_else(Body::empty, |value| {
                    Body::from(serde_json::to_vec(&value).unwrap())
                }))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

async fn create_async_preview(app: Router, operation: &str, bundle: Value) -> (StatusCode, Value) {
    let idempotency_key = bundle["bundle_id"].as_str().unwrap().to_string();
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/sync/v1/previews")
                .header("authorization", format!("Bearer {DESTINATION_TOKEN}"))
                .header("content-type", "application/json")
                .header("prefer", "respond-async")
                .header("idempotency-key", idempotency_key)
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "protocol_version": 1,
                        "catalog_id": "destination",
                        "operation": operation,
                        "bundle": bundle
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn preview_generation_state(harness: &Harness, image_id: i64) -> Value {
    let (status, response) = call(
        harness.router.clone(),
        "POST",
        "/api/db/destination/images/generation-status",
        None,
        Some(json!({
            "requests": [{
                "image_id": image_id,
                "kind": "preview",
                "size": "screen"
            }]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response:#}");
    response["data"]["statuses"][0].clone()
}

/// Two token-scoped catalogs wired to one router, the shape every remote sync
/// exercise needs.
struct Harness {
    /// Held so the databases and cache outlive the test.
    _directory: tempfile::TempDir,
    state: Arc<AppState>,
    router: Router,
    destination_path: PathBuf,
}

impl Harness {
    fn new(source_rows: &str, destination_rows: &str) -> Self {
        let directory = tempdir().unwrap();
        let source_path = directory.path().join("source.sqlite");
        let destination_path = directory.path().join("destination.sqlite");
        let image_path = directory.path().join("images");
        std::fs::create_dir(&image_path).unwrap();
        for (path, rows) in [
            (&source_path, source_rows),
            (&destination_path, destination_rows),
        ] {
            let connection = Connection::open(path).unwrap();
            schema(&connection);
            if !rows.trim().is_empty() {
                connection.execute_batch(rows).unwrap();
            }
        }

        let image_dirs = vec![image_path.to_string_lossy().into_owned()];
        let state = Arc::new(
            AppState::from_databases(
                vec![
                    DbEntry {
                        ts_sync: None,
                        id: "source".into(),
                        name: "Source".into(),
                        db_path: source_path.to_string_lossy().into_owned(),
                        image_dirs: image_dirs.clone(),
                        reject_archive: None,
                        remote_image_upload: Some(api_config(SOURCE_TOKEN)),
                        export_dir: None,
                        process_dir: None,
                        studio_dir: None,
                        autoimport: None,
                        scan_rules: None,
                        analyze_new_frames: false,
                        pair_calibrated_copies: true,
                        scan_calibrated_copies: false,
                        processing_overrides: None,
                    },
                    DbEntry {
                        ts_sync: None,
                        id: "destination".into(),
                        name: "Destination".into(),
                        db_path: destination_path.to_string_lossy().into_owned(),
                        image_dirs,
                        reject_archive: None,
                        remote_image_upload: Some(api_config(DESTINATION_TOKEN)),
                        export_dir: None,
                        process_dir: None,
                        studio_dir: None,
                        autoimport: None,
                        scan_rules: None,
                        analyze_new_frames: false,
                        pair_calibrated_copies: true,
                        scan_calibrated_copies: false,
                        processing_overrides: None,
                    },
                ],
                directory
                    .path()
                    .join("cache")
                    .to_string_lossy()
                    .into_owned(),
                PregenerationConfig::default(),
            )
            .unwrap(),
        );
        Self {
            _directory: directory,
            router: app(Arc::clone(&state)),
            state,
            destination_path,
        }
    }

    /// Build a bundle on the source catalog, exactly as a remote client would.
    async fn export(&self, operation: &str) -> Value {
        self.export_with_thumbnails(operation, false).await
    }

    async fn export_with_thumbnails(&self, operation: &str, include_thumbnails: bool) -> Value {
        let (status, exported) = call(
            self.router.clone(),
            "POST",
            "/api/sync/v1/exports",
            Some(SOURCE_TOKEN),
            Some(json!({
                "protocol_version": 1,
                "catalog_id": "source",
                "operation": operation,
                "reviewed_only": false,
                "include_thumbnails": include_thumbnails
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{exported:#}");
        exported["data"]["bundle"].clone()
    }

    /// Upload a bundle against the destination catalog and return its ID.
    async fn preview(&self, operation: &str, bundle: Value) -> String {
        let (status, preview) = call(
            self.router.clone(),
            "POST",
            "/api/sync/v1/previews",
            Some(DESTINATION_TOKEN),
            Some(json!({
                "protocol_version": 1,
                "catalog_id": "destination",
                "operation": operation,
                "bundle": bundle
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{preview:#}");
        preview["data"]["preview_id"].as_str().unwrap().to_string()
    }

    async fn apply(&self, preview_id: &str) -> (StatusCode, Value) {
        call(
            self.router.clone(),
            "POST",
            &format!("/api/sync/v1/previews/{preview_id}/apply"),
            Some(DESTINATION_TOKEN),
            None,
        )
        .await
    }

    fn destination(&self) -> Connection {
        Connection::open(&self.destination_path).unwrap()
    }

    /// Every audit line written so far, oldest first.
    fn audit_entries(&self) -> Vec<Value> {
        let contents = std::fs::read_to_string(self.state.remote.audit.path()).unwrap_or_default();
        contents
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

#[tokio::test]
async fn token_scoped_export_previews_and_applies_to_the_selected_database() {
    let harness = Harness::new(
        "INSERT INTO project VALUES (1,'p','M42','remote settings',2,8,'project-guid');
         INSERT INTO target VALUES (1,'M42',1,5.5,-5.4,0,1,'target-guid');
         INSERT INTO exposuretemplate VALUES (1,'p','Ha 300','Ha',120,'template-guid');
         INSERT INTO exposureplan VALUES (1,'p',300,40,18,16,1,1,1,'plan-guid');
         INSERT INTO ruleweight VALUES (1,'Priority',2.5,1);",
        "INSERT INTO project VALUES (20,'p','M42','old settings',1,2,'project-guid');
         INSERT INTO target VALUES (30,'Old target',1,5.4,-5.3,0,20,'target-guid');
         INSERT INTO exposuretemplate VALUES (40,'p','Old Ha','Ha',100,'template-guid');
         INSERT INTO exposureplan VALUES (50,'p',180,20,7,6,0,30,40,'plan-guid');
         INSERT INTO ruleweight VALUES (60,'Priority',1.0,20);",
    );
    let destination_path = harness.destination_path.clone();
    let router = harness.router.clone();

    let (status, capabilities) = call(
        router.clone(),
        "GET",
        "/api/sync/v1/capabilities",
        Some(DESTINATION_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(capabilities["data"]["catalogs"][0]["id"], "destination");
    assert_eq!(
        capabilities["data"]["catalogs"].as_array().unwrap().len(),
        1
    );

    let (status, _) = call(
        router.clone(),
        "POST",
        "/api/sync/v1/exports",
        Some(SOURCE_TOKEN),
        Some(json!({
            "protocol_version": 1,
            "catalog_id": "destination",
            "operation": "push_planning",
            "reviewed_only": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, exported) = call(
        router.clone(),
        "POST",
        "/api/sync/v1/exports",
        Some(SOURCE_TOKEN),
        Some(json!({
            "protocol_version": 1,
            "catalog_id": "source",
            "operation": "push_planning",
            "reviewed_only": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let bundle = exported["data"]["bundle"].clone();
    assert_eq!(bundle["payload_sha256"].as_str().unwrap().len(), 64);

    let (status, preview) = call(
        router.clone(),
        "POST",
        "/api/sync/v1/previews",
        Some(DESTINATION_TOKEN),
        Some(json!({
            "protocol_version": 1,
            "catalog_id": "destination",
            "operation": "push_planning",
            "bundle": bundle
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview:#}");
    assert_eq!(preview["data"]["summary"]["project_updated"], 1);
    let preview_id = preview["data"]["preview_id"].as_str().unwrap();

    let destination = Connection::open(&destination_path).unwrap();
    let description: String = destination
        .query_row("SELECT description FROM project", [], |row| row.get(0))
        .unwrap();
    assert_eq!(description, "old settings");
    drop(destination);

    let (status, _) = call(
        router.clone(),
        "GET",
        &format!("/api/sync/v1/previews/{preview_id}"),
        Some(SOURCE_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, applied) = call(
        router,
        "POST",
        &format!("/api/sync/v1/previews/{preview_id}/apply"),
        Some(DESTINATION_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied:#}");
    assert_eq!(applied["data"]["state"], "applied");
    assert_eq!(applied["data"]["summary"]["total_updated"], 5);

    let destination = Connection::open(destination_path).unwrap();
    let description: String = destination
        .query_row("SELECT description FROM project", [], |row| row.get(0))
        .unwrap();
    assert_eq!(description, "remote settings");
}

#[tokio::test]
async fn capabilities_only_advertise_image_upload_when_its_gate_is_enabled() {
    let harness = Harness::new("", "");
    let (status, response) = call(
        harness.router,
        "GET",
        "/api/sync/v1/capabilities",
        Some(DESTINATION_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response:#}");
    let capabilities = response["data"]["capabilities"].as_array().unwrap();
    assert!(capabilities
        .iter()
        .any(|value| value == "async_preview_jobs"));
    assert!(!capabilities.iter().any(|value| value == "image_upload"));
}

#[tokio::test]
async fn async_preview_jobs_return_before_building_and_remain_token_scoped() {
    let harness = Harness::new(
        "INSERT INTO project VALUES (1,'p','M42','remote settings',2,8,'project-guid');
         INSERT INTO target VALUES (1,'M42',1,5.5,-5.4,0,1,'target-guid');
         INSERT INTO exposuretemplate VALUES (1,'p','Ha 300','Ha',120,'template-guid');
         INSERT INTO exposureplan VALUES (1,'p',300,40,18,16,1,1,1,'plan-guid');",
        "",
    );
    let bundle = harness.export("push_planning").await;
    let (status, started) =
        create_async_preview(harness.router.clone(), "push_planning", bundle.clone()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started:#}");
    assert_eq!(started["data"]["state"], "running");
    let job_id = started["data"]["job_id"].as_str().unwrap();

    let (status, retried) =
        create_async_preview(harness.router.clone(), "push_planning", bundle).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{retried:#}");
    assert_eq!(retried["data"]["job_id"], job_id);

    let (status, _) = call(
        harness.router.clone(),
        "GET",
        &format!("/api/sync/v1/jobs/{job_id}"),
        Some(SOURCE_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let ready = loop {
        let (status, job) = call(
            harness.router.clone(),
            "GET",
            &format!("/api/sync/v1/jobs/{job_id}"),
            Some(DESTINATION_TOKEN),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{job:#}");
        if job["data"]["state"] == "ready" {
            break job;
        }
        assert_eq!(job["data"]["state"], "running", "{job:#}");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    };
    let preview_id = ready["data"]["preview"]["preview_id"].as_str().unwrap();
    let (status, applied) = harness.apply(preview_id).await;
    assert_eq!(status, StatusCode::OK, "{applied:#}");
    assert_eq!(count(&harness.destination(), "project"), 1);
}

/// Rows for a source catalog that has actually observed something.
const OBSERVED: &str = "INSERT INTO project VALUES (1,'p','M42','remote settings',2,8,'project-guid');
     INSERT INTO target VALUES (1,'M42',1,5.5,-5.4,0,1,'target-guid');
     INSERT INTO exposuretemplate VALUES (1,'p','Ha 300','Ha',120,'template-guid');
     INSERT INTO exposureplan VALUES (1,'p',300,40,18,16,1,1,1,'plan-guid');
     INSERT INTO ruleweight VALUES (1,'Priority',2.5,1);
     INSERT INTO acquiredimage VALUES (1,1,1,1750000000,'Ha',1,'{\"FileName\":\"one.fits\"}',NULL,'p',1,'image-one');
     INSERT INTO acquiredimage VALUES (2,1,1,1750000600,'Ha',2,'{\"FileName\":\"two.fits\"}','clouds','p',1,'image-two');";

#[tokio::test]
async fn merge_brings_a_remote_catalogs_projects_targets_and_captures_across() {
    let harness = Harness::new(OBSERVED, "");

    // Thumbnails are opt-in payload: the default merge export leaves the
    // imagedata table out entirely so a season of blobs never rides along
    // uninvited.
    let lean = harness.export("merge").await;
    assert!(
        lean["tables"].get("imagedata").is_none(),
        "default merge export carried thumbnails: {lean:#}"
    );

    let bundle = harness.export_with_thumbnails("merge", true).await;
    // A merge has to carry the capture tables, not only the planning ones.
    for table in ["project", "target", "acquiredimage", "imagedata"] {
        assert!(
            bundle["tables"].get(table).is_some(),
            "merge bundle is missing {table}: {bundle:#}"
        );
    }
    let preview_id = harness.preview("merge", bundle).await;

    // Nothing lands until apply.
    assert_eq!(count(&harness.destination(), "acquiredimage"), 0);

    let (status, applied) = harness.apply(&preview_id).await;
    assert_eq!(status, StatusCode::OK, "{applied:#}");
    let destination = harness.destination();
    assert_eq!(count(&destination, "project"), 1);
    assert_eq!(count(&destination, "target"), 1);
    assert_eq!(count(&destination, "acquiredimage"), 2);
    let first_id: i64 = destination
        .query_row(
            "SELECT Id FROM acquiredimage WHERE guid = 'image-one'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    drop(destination);
    assert_eq!(
        preview_generation_state(&harness, first_id).await["state"],
        "generating",
        "a committed capture merge should wait for its separately copied file"
    );
    let destination = harness.destination();
    let (grade, reason): (i64, Option<String>) = destination
        .query_row(
            "SELECT gradingStatus, rejectreason FROM acquiredimage WHERE guid = 'image-two'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(grade, 2, "a new image takes the remote catalog's grade");
    assert_eq!(reason.as_deref(), Some("clouds"));
}

#[tokio::test]
async fn a_second_merge_keeps_the_grade_the_local_reviewer_gave() {
    // The merge contract: the telescope owns structure, this end owns grading.
    // A re-merge must not undo a review done here.
    let harness = Harness::new(OBSERVED, "");
    let bundle = harness.export("merge").await;
    let preview_id = harness.preview("merge", bundle).await;
    let (status, applied) = harness.apply(&preview_id).await;
    assert_eq!(status, StatusCode::OK, "{applied:#}");

    harness
        .destination()
        .execute(
            "UPDATE acquiredimage SET gradingStatus = 2, rejectreason = 'reviewed here' \
             WHERE guid = 'image-one'",
            [],
        )
        .unwrap();

    let bundle = harness.export("merge").await;
    let preview_id = harness.preview("merge", bundle).await;
    let (status, applied) = harness.apply(&preview_id).await;
    assert_eq!(status, StatusCode::OK, "{applied:#}");

    let (grade, reason): (i64, Option<String>) = harness
        .destination()
        .query_row(
            "SELECT gradingStatus, rejectreason FROM acquiredimage WHERE guid = 'image-one'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(grade, 2, "the remote catalog still says Accepted");
    assert_eq!(reason.as_deref(), Some("reviewed here"));
}

#[tokio::test]
async fn push_grades_moves_grading_state_and_leaves_planning_alone() {
    let harness = Harness::new(
        OBSERVED,
        "INSERT INTO project VALUES (20,'p','M42','local settings',1,2,'project-guid');
         INSERT INTO target VALUES (30,'M42',1,5.5,-5.4,0,20,'target-guid');
         INSERT INTO exposuretemplate VALUES (40,'p','Ha 300','Ha',120,'template-guid');
         INSERT INTO exposureplan VALUES (50,'p',300,40,18,16,1,30,40,'plan-guid');
         INSERT INTO acquiredimage VALUES (60,20,30,1750000000,'Ha',0,'{\"FileName\":\"one.fits\"}',NULL,'p',50,'image-one');
         INSERT INTO acquiredimage VALUES (61,20,30,1750000600,'Ha',0,'{\"FileName\":\"two.fits\"}',NULL,'p',50,'image-two');",
    );

    let bundle = harness.export("push_grades").await;
    let preview_id = harness.preview("push_grades", bundle).await;
    let (status, applied) = harness.apply(&preview_id).await;
    assert_eq!(status, StatusCode::OK, "{applied:#}");
    assert_eq!(applied["data"]["summary"]["grades_changed"], 2);

    let destination = harness.destination();
    let mut statement = destination
        .prepare("SELECT guid, gradingStatus, rejectreason FROM acquiredimage ORDER BY guid")
        .unwrap();
    let grades: Vec<(String, i64, Option<String>)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        grades,
        vec![
            ("image-one".to_string(), 1, None),
            ("image-two".to_string(), 2, Some("clouds".to_string())),
        ]
    );
    // A grade push must not touch planning, however different the two ends are.
    let description: String = destination
        .query_row("SELECT description FROM project", [], |row| row.get(0))
        .unwrap();
    assert_eq!(description, "local settings");
    drop(statement);
    drop(destination);
    assert_eq!(
        preview_generation_state(&harness, 60).await["state"],
        "error",
        "a grade-only apply must not start a delayed-file grace window"
    );
}

#[tokio::test]
async fn plugin_endpoints_cannot_read_refresh_or_apply_an_activation_approval() {
    let harness = Harness::new("", "");
    let normal_id = harness
        .preview("push_planning", harness.export("push_planning").await)
        .await;
    let normal = harness
        .state
        .transfers
        .previews
        .get(&normal_id)
        .unwrap()
        .unwrap();
    let snapshot = harness
        .state
        .transfers
        .previews
        .create_source_snapshot(
            &harness.destination_path,
            &psf_stacking::concurrency::Stop::new(),
        )
        .unwrap();
    let approved = harness
        .state
        .transfers
        .previews
        .store_activation(
            "destination".into(),
            normal.request,
            snapshot,
            "approved-destination".into(),
            normal.result,
        )
        .unwrap();
    for (method, suffix) in [("GET", ""), ("POST", "/refresh"), ("POST", "/apply")] {
        let (status, response) = call(
            harness.router.clone(),
            method,
            &format!("/api/sync/v1/previews/{}{suffix}", approved.id),
            Some(DESTINATION_TOKEN),
            None,
        )
        .await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "{method} {suffix}: {response}"
        );
    }
    let unchanged = harness
        .state
        .transfers
        .previews
        .get(&approved.id)
        .unwrap()
        .unwrap();
    assert_eq!(
        unchanged.destination_fingerprint,
        approved.destination_fingerprint
    );
    assert_eq!(
        unchanged.source_snapshot_file,
        approved.source_snapshot_file
    );
    assert_eq!(unchanged.expires_at, approved.expires_at);
}

#[tokio::test]
async fn a_destination_that_moved_refuses_the_apply_but_keeps_the_preview() {
    let harness = Harness::new(
        "INSERT INTO project VALUES (1,'p','M42','remote settings',2,8,'project-guid');
         INSERT INTO target VALUES (1,'M42',1,5.5,-5.4,0,1,'target-guid');
         INSERT INTO exposuretemplate VALUES (1,'p','Ha 300','Ha',120,'template-guid');
         INSERT INTO exposureplan VALUES (1,'p',300,40,18,16,1,1,1,'plan-guid');",
        "INSERT INTO project VALUES (20,'p','M42','old settings',1,2,'project-guid');
         INSERT INTO target VALUES (30,'M42',1,5.4,-5.3,0,20,'target-guid');
         INSERT INTO exposuretemplate VALUES (40,'p','Old Ha','Ha',100,'template-guid');
         INSERT INTO exposureplan VALUES (50,'p',180,20,7,6,0,30,40,'plan-guid');",
    );

    let bundle = harness.export("push_planning").await;
    let preview_id = harness.preview("push_planning", bundle).await;

    // Somebody edits the destination between preview and apply.
    harness
        .destination()
        .execute("UPDATE project SET priority = 9", [])
        .unwrap();

    let (status, refused) = harness.apply(&preview_id).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused:#}");
    let description: String = harness
        .destination()
        .query_row("SELECT description FROM project", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        description, "old settings",
        "a refused apply writes nothing"
    );

    // The point of the fix: the uploaded source data survives the refusal, so
    // the client re-reviews rather than re-uploading a whole bundle.
    let (status, kept) = call(
        harness.router.clone(),
        "GET",
        &format!("/api/sync/v1/previews/{preview_id}"),
        Some(DESTINATION_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{kept:#}");

    let (status, refreshed) = call(
        harness.router.clone(),
        "POST",
        &format!("/api/sync/v1/previews/{preview_id}/refresh"),
        Some(DESTINATION_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{refreshed:#}");
    assert_eq!(refreshed["data"]["preview_id"], preview_id);
    assert_eq!(refreshed["data"]["summary"]["project_updated"], 1);

    let (status, applied) = harness.apply(&preview_id).await;
    assert_eq!(status, StatusCode::OK, "{applied:#}");
    let description: String = harness
        .destination()
        .query_row("SELECT description FROM project", [], |row| row.get(0))
        .unwrap();
    assert_eq!(description, "remote settings");

    // Applying twice is still impossible: the successful apply consumed it.
    let (status, _) = harness.apply(&preview_id).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Every step of that is on the record, refusals included.
    let entries = harness.audit_entries();
    let applies: Vec<_> = entries
        .iter()
        .filter(|entry| entry["action"] == "apply")
        .map(|entry| entry["outcome"].as_str().unwrap())
        .collect();
    assert_eq!(applies, vec!["refused", "ok", "refused"], "{entries:#?}");
    assert!(
        entries
            .iter()
            .any(|entry| entry["action"] == "preview_refresh" && entry["outcome"] == "ok"),
        "{entries:#?}"
    );
    let applied_ok = entries
        .iter()
        .find(|entry| entry["action"] == "apply" && entry["outcome"] == "ok")
        .unwrap();
    assert_eq!(applied_ok["catalog_id"], "destination");
    assert_eq!(applied_ok["operation"], "push_planning");
    assert_eq!(applied_ok["summary"]["total_updated"], 4);
}

#[tokio::test]
async fn a_rejected_token_is_recorded_without_naming_a_catalog() {
    let harness = Harness::new("", "");

    let (status, _) = call(
        harness.router.clone(),
        "GET",
        "/api/sync/v1/capabilities",
        Some("not-a-configured-token-000000000000"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let entries = harness.audit_entries();
    assert_eq!(entries.len(), 1, "{entries:#?}");
    assert_eq!(entries[0]["action"], "capabilities");
    assert_eq!(entries[0]["outcome"], "refused");
    assert_eq!(entries[0]["catalog_id"], "-");
    assert_eq!(entries[0]["detail"], "Invalid API token");
}

#[tokio::test]
async fn merge_carries_image_data_blobs_across() {
    // imagedata is the only table whose payload is not text or numbers, so the
    // base64 wire encoding is reachable through merge and nothing else.
    let harness = Harness::new(
        &format!(
            "{OBSERVED}
         INSERT INTO imagedata VALUES (1,'thumb',X'89504E470D0A1A0A0000FFFE',1,64,48);"
        ),
        "",
    );

    let bundle = harness.export_with_thumbnails("merge", true).await;
    let preview_id = harness.preview("merge", bundle).await;
    let (status, applied) = harness.apply(&preview_id).await;
    assert_eq!(status, StatusCode::OK, "{applied:#}");

    let destination = harness.destination();
    let (blob, image_id): (Vec<u8>, i64) = destination
        .query_row(
            "SELECT imagedata, acquiredimageid FROM imagedata",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        blob,
        vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0xff, 0xfe],
        "a blob must survive base64 without gaining or losing a byte"
    );
    let owner: String = destination
        .query_row(
            "SELECT guid FROM acquiredimage WHERE Id = ?1",
            [image_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        owner, "image-one",
        "the thumbnail must follow its remapped Id"
    );
}

#[tokio::test]
async fn a_bundle_that_omits_optional_tables_still_merges() {
    // What a third-party plugin sends: the tables the operation needs and
    // nothing else. The receiver creates the rest empty from its own schema.
    let harness = Harness::new(OBSERVED, "");
    let mut bundle = harness.export("merge").await;
    bundle["tables"]
        .as_object_mut()
        .unwrap()
        .retain(|name, _| ["project", "target", "acquiredimage"].contains(&name.as_str()));

    let preview_id = harness.preview("merge", bundle).await;
    let (status, applied) = harness.apply(&preview_id).await;
    assert_eq!(status, StatusCode::OK, "{applied:#}");
    let destination = harness.destination();
    assert_eq!(count(&destination, "acquiredimage"), 2);
    assert_eq!(count(&destination, "project"), 1);
    // Nothing invents rows for the tables the client left out.
    assert_eq!(count(&destination, "ruleweight"), 0);
    assert_eq!(count(&destination, "imagedata"), 0);
}

#[tokio::test]
async fn an_export_is_refetchable_only_with_the_token_that_built_it() {
    let harness = Harness::new(OBSERVED, "");

    let (status, exported) = call(
        harness.router.clone(),
        "POST",
        "/api/sync/v1/exports",
        Some(SOURCE_TOKEN),
        Some(json!({
            "protocol_version": 1,
            "catalog_id": "source",
            "operation": "merge",
            "reviewed_only": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{exported:#}");
    let export_id = exported["data"]["export_id"].as_str().unwrap();

    // A client that dropped the response can ask for the same bundle again.
    let (status, refetched) = call(
        harness.router.clone(),
        "GET",
        &format!("/api/sync/v1/exports/{export_id}"),
        Some(SOURCE_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{refetched:#}");
    assert_eq!(refetched["data"]["bundle"], exported["data"]["bundle"]);

    // The other catalog's key must not read it, even with the right ID.
    let (status, _) = call(
        harness.router.clone(),
        "GET",
        &format!("/api/sync/v1/exports/{export_id}"),
        Some(DESTINATION_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // The store is capped, so a client that keeps building loses its oldest.
    // Say so in the 404 rather than leaving it looking like an auth failure.
    for _ in 0..16 {
        let (status, _) = call(
            harness.router.clone(),
            "POST",
            "/api/sync/v1/exports",
            Some(SOURCE_TOKEN),
            Some(json!({
                "protocol_version": 1,
                "catalog_id": "source",
                "operation": "merge",
                "reviewed_only": false
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, dropped) = call(
        harness.router.clone(),
        "GET",
        &format!("/api/sync/v1/exports/{export_id}"),
        Some(SOURCE_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(
        dropped["error"]
            .as_str()
            .unwrap()
            .contains("create a new export"),
        "{dropped:#}"
    );
}

#[tokio::test]
async fn a_reviewed_only_grade_export_still_carries_the_tables_it_joins_against() {
    // reviewed_only narrows the captures, not the structure the read needs.
    let harness = Harness::new(OBSERVED, "");
    let (status, exported) = call(
        harness.router.clone(),
        "POST",
        "/api/sync/v1/exports",
        Some(SOURCE_TOKEN),
        Some(json!({
            "protocol_version": 1,
            "catalog_id": "source",
            "operation": "push_grades",
            "reviewed_only": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{exported:#}");
    let tables = &exported["data"]["bundle"]["tables"];
    assert_eq!(tables["project"]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(tables["target"]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(tables["acquiredimage"]["rows"].as_array().unwrap().len(), 2);
}

fn count(connection: &Connection, table: &str) -> i64 {
    connection
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

/// A key that predates the sync protocol authenticates but reaches nothing.
/// Upgrading PSF Guard must not hand an existing upload token the power to
/// merge into the user's scheduler database.
#[tokio::test]
async fn an_upload_only_key_cannot_reach_the_sync_protocol() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("catalog.sqlite");
    let image_path = directory.path().join("images");
    std::fs::create_dir(&image_path).unwrap();
    let connection = Connection::open(&database_path).unwrap();
    schema(&connection);
    drop(connection);

    let state = Arc::new(
        AppState::from_databases(
            vec![DbEntry {
                ts_sync: None,
                id: "catalog".into(),
                name: "Catalog".into(),
                db_path: database_path.to_string_lossy().into_owned(),
                image_dirs: vec![image_path.to_string_lossy().into_owned()],
                reject_archive: None,
                remote_image_upload: Some(upload_only_config(SOURCE_TOKEN)),
                export_dir: None,
                process_dir: None,
                studio_dir: None,
                autoimport: None,
                scan_rules: None,
                analyze_new_frames: false,
                pair_calibrated_copies: true,
                scan_calibrated_copies: false,
                processing_overrides: None,
            }],
            directory
                .path()
                .join("cache")
                .to_string_lossy()
                .into_owned(),
            PregenerationConfig::default(),
        )
        .unwrap(),
    );
    let router = app(state);

    for (method, uri) in [
        ("GET", "/api/sync/v1/capabilities"),
        ("POST", "/api/sync/v1/exports"),
    ] {
        let body = (method == "POST").then(|| {
            json!({
                "protocol_version": 1,
                "catalog_id": "catalog",
                "operation": "push_planning",
                "reviewed_only": false
            })
        });
        let (status, response) = call(router.clone(), method, uri, Some(SOURCE_TOKEN), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {response:#}");
    }
}

const EMPTY_GUID: &str = "5e5e5e5e-0000-4000-8000-000000000005";

/// The source catalog deleted Empty, which had no frames, and allowed
/// another deletion back. Rows without a valid UUID never travel.
const DELETED_IN_SOURCE: &str = "
     CREATE TABLE psf_guard_removed_project (id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL,
       project_guid TEXT, name TEXT NOT NULL, removed_at INTEGER NOT NULL, frames INTEGER NOT NULL,
       allowed_back_at INTEGER, left_out_at INTEGER, origin TEXT NOT NULL DEFAULT 'local');
     INSERT INTO psf_guard_removed_project (id, project_id, project_guid, name, removed_at, frames, allowed_back_at) VALUES
       (1, 5, '5e5e5e5e-0000-4000-8000-000000000005', 'Empty', 100, 0, NULL),
       (2, 6, '6e6e6e6e-0000-4000-8000-000000000006', 'Allowed back', 100, 4, 200),
       (3, 7, NULL, 'From before', 100, 0, 100),
       (4, 8, '', 'No GUID', 100, 0, NULL),
       (5, 9, 'not-a-uuid', 'Not a UUID', 100, 0, NULL);";

/// The destination still has Empty, with nothing captured for it.
const EMPTY_IN_DESTINATION: &str =
    "INSERT INTO project VALUES (5,'p','Empty','',1,1,'5e5e5e5e-0000-4000-8000-000000000005');
     INSERT INTO target VALUES (50,'Empty',1,1.0,2.0,0,5,'empty-target');";

impl Harness {
    async fn export_with(
        &self,
        operation: &str,
        include_project_tombstones: Option<bool>,
    ) -> Value {
        let mut request = json!({
            "protocol_version": 1,
            "catalog_id": "source",
            "operation": operation,
            "reviewed_only": false,
        });
        if let Some(include) = include_project_tombstones {
            request["include_project_tombstones"] = json!(include);
        }
        let (status, exported) = call(
            self.router.clone(),
            "POST",
            "/api/sync/v1/exports",
            Some(SOURCE_TOKEN),
            Some(request),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{exported:#}");
        exported["data"]["bundle"].clone()
    }
}

#[tokio::test]
async fn capabilities_advertise_project_tombstones() {
    let harness = Harness::new("", "");
    let (status, response) = call(
        harness.router,
        "GET",
        "/api/sync/v1/capabilities",
        Some(DESTINATION_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response:#}");
    assert!(response["data"]["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|value| value == psf_guard_sync::bundle::PROJECT_TOMBSTONES_CAPABILITY));
    assert_eq!(
        psf_guard_sync::bundle::PROJECT_TOMBSTONES_CAPABILITY,
        "project_tombstones_v1"
    );
}

/// An export carries the deleted projects only when the client asks: an
/// older client, which never asks, sees the bundle it always did.
#[tokio::test]
async fn exports_carry_deleted_projects_only_when_asked() {
    let harness = Harness::new(&format!("{OBSERVED}{DELETED_IN_SOURCE}"), "");
    for operation in ["merge", "push_planning", "push_grades"] {
        for asked in [None, Some(false)] {
            let bundle = harness.export_with(operation, asked).await;
            assert!(
                bundle["tables"].get("psf_guard_removed_project").is_none(),
                "{operation} {asked:?}: {bundle:#}"
            );
        }
    }
    for operation in ["merge", "push_planning"] {
        let bundle = harness.export_with(operation, Some(true)).await;
        let table = &bundle["tables"]["psf_guard_removed_project"];
        let columns: Vec<&str> = table["columns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|column| column["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            columns,
            ["project_guid", "name", "removed_at", "allowed_back_at"],
            "{operation}"
        );
        let rows = table["rows"].as_array().unwrap();
        assert_eq!(
            rows.len(),
            2,
            "rows with a UUID, standing or allowed back: {table:#}"
        );
        assert_eq!(rows[0]["values"][0]["value"], EMPTY_GUID);
        assert_eq!(rows[0]["values"][1]["value"], "Empty");
        assert_eq!(rows[0]["values"][2]["value"], "100");
        assert_eq!(rows[0]["values"][3]["kind"], "null");
        assert_eq!(rows[1]["values"][3]["value"], "200");
    }
    // A grade push never carries it.
    let bundle = harness.export_with("push_grades", Some(true)).await;
    assert!(bundle["tables"].get("psf_guard_removed_project").is_none());
}

/// A merge bundle with the deleted projects deletes the destination's
/// frameless copy and records it; one without them changes nothing.
#[tokio::test]
async fn a_merge_with_deleted_projects_deletes_the_destinations_frameless_copy() {
    let harness = Harness::new(
        &format!("{OBSERVED}{DELETED_IN_SOURCE}"),
        EMPTY_IN_DESTINATION,
    );

    // An older client's bundle: nothing is deleted.
    let old = harness.export_with("merge", None).await;
    let preview_id = harness.preview("merge", old).await;
    let (status, applied) = harness.apply(&preview_id).await;
    assert_eq!(status, StatusCode::OK, "{applied:#}");
    let present = |harness: &Harness| {
        harness
            .destination()
            .query_row(
                "SELECT COUNT(*) FROM project WHERE guid = '5e5e5e5e-0000-4000-8000-000000000005'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
    };
    assert_eq!(present(&harness), 1);

    let bundle = harness.export_with("merge", Some(true)).await;
    let preview_id = harness.preview("merge", bundle).await;
    assert_eq!(present(&harness), 1, "a preview deletes nothing");
    let (status, applied) = harness.apply(&preview_id).await;
    assert_eq!(status, StatusCode::OK, "{applied:#}");
    assert_eq!(present(&harness), 0);
    assert_eq!(
        applied["data"]["summary"]["project_deleted"], 1,
        "{applied:#}"
    );
    let recorded: i64 = harness
        .destination()
        .query_row(
            "SELECT COUNT(*) FROM psf_guard_removed_project WHERE project_guid = '5e5e5e5e-0000-4000-8000-000000000005' AND origin = 'sync'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(recorded, 1, "a pulled-into catalog records the deletion");
}

/// A planning push from a peer with the deleted projects deletes the
/// frameless copy. The destination is a registered PSF Guard catalog, so
/// it records the deletion, hidden from Deleted projects, and a later sync
/// from a rig does not bring the project back.
#[tokio::test]
async fn a_planning_push_from_a_peer_deletes_and_records_the_deletion() {
    let harness = Harness::new(
        &format!("{OBSERVED}{DELETED_IN_SOURCE}"),
        EMPTY_IN_DESTINATION,
    );
    let bundle = harness.export_with("push_planning", Some(true)).await;
    let preview_id = harness.preview("push_planning", bundle).await;
    let (status, applied) = harness.apply(&preview_id).await;
    assert_eq!(status, StatusCode::OK, "{applied:#}");
    assert_eq!(
        applied["data"]["summary"]["project_deleted"], 1,
        "{applied:#}"
    );
    let destination = harness.destination();
    assert_eq!(count(&destination, "project"), 1, "M42 arrives, Empty goes");
    let (recorded, listed): (i64, i64) = destination
        .query_row(
            "SELECT COUNT(*), COUNT(left_out_at) FROM psf_guard_removed_project
             WHERE project_guid = '5e5e5e5e-0000-4000-8000-000000000005' AND frames = 0 AND allowed_back_at IS NULL AND origin = 'sync'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((recorded, listed), (1, 0));
}

/// A grade push carrying the table is refused: only merge and planning
/// bundles may carry it.
#[tokio::test]
async fn a_grade_push_carrying_deleted_projects_is_refused() {
    let harness = Harness::new(&format!("{OBSERVED}{DELETED_IN_SOURCE}"), "");
    let merge = harness.export_with("merge", Some(true)).await;
    let mut grades = harness.export_with("push_grades", None).await;
    grades["tables"]["psf_guard_removed_project"] =
        merge["tables"]["psf_guard_removed_project"].clone();
    let (status, response) = call(
        harness.router.clone(),
        "POST",
        "/api/sync/v1/previews",
        Some(DESTINATION_TOKEN),
        Some(json!({
            "protocol_version": 1,
            "catalog_id": "destination",
            "operation": "push_grades",
            "bundle": grades
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{response:#}");
}
