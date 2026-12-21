//! End-to-end tests for the create-and-import server flow:
//! `POST /api/databases/create` and `POST/GET /api/db/{db_id}/import`.
//!
//! Spins up an in-process axum app shaped like the production router,
//! generates small synthetic N.I.N.A.-style FITS files, and drives the whole
//! flow: create DB → background import job → poll progress → verify rows.

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use http_body_util::BodyExt;
use psf_guard_catalog::routes::{export, import};
use psf_guard_server::handlers;
use psf_guard_server::state::AppState;
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;

fn build_app(state: Arc<AppState>) -> Router {
    use axum::routing::put;
    let db_routes: Router<Arc<AppState>> = Router::new()
        .route(
            "/stats/overall",
            get(psf_guard_catalog::routes::overview::get_overall_stats),
        )
        .route(
            "/projects/overview",
            get(psf_guard_catalog::routes::overview::get_projects_overview),
        )
        .route(
            "/targets/overview",
            get(psf_guard_catalog::routes::overview::get_targets_overview),
        )
        .route(
            "/projects",
            get(psf_guard_catalog::routes::projects::list_projects),
        )
        .route(
            "/projects/{project_id}",
            put(psf_guard_catalog::routes::projects::update_project_route),
        )
        .route(
            "/projects/{project_id}/merge",
            post(psf_guard_catalog::routes::projects::merge_project_route::<AppState>),
        )
        .route(
            "/projects/{project_id}/scheduler",
            get(psf_guard_catalog::routes::scheduler::get_project_scheduler),
        )
        .route(
            "/targets/{target_id}",
            put(psf_guard_catalog::routes::projects::update_target_route::<AppState>),
        )
        .route(
            "/targets/{target_id}/exposure-plans",
            post(psf_guard_catalog::routes::scheduler::create_exposure_plan),
        )
        .route(
            "/exposure-plans/{plan_id}",
            put(psf_guard_catalog::routes::scheduler::update_exposure_plan),
        )
        .route(
            "/import",
            post(import::start_import_route::<AppState>).get(import::get_import_progress),
        )
        .route("/import/stop", post(import::stop_import_route::<AppState>))
        .route("/export", get(export::export_archive_route))
        .route(
            "/export/local",
            post(export::export_local_route::<AppState>),
        );

    Router::new()
        .route(
            "/api/databases",
            get(handlers::list_databases).post(handlers::add_database_route),
        )
        .route(
            "/api/databases/create",
            post(handlers::create_database_route),
        )
        .nest("/api/db/{db_id}", db_routes)
        .with_state(state)
}

/// Write one FITS card, padded to 80 bytes.
fn card(out: &mut Vec<u8>, text: &str) {
    let mut bytes = text.as_bytes().to_vec();
    assert!(bytes.len() <= 80, "card too long: {text}");
    bytes.resize(80, b' ');
    out.extend_from_slice(&bytes);
}

/// Minimal N.I.N.A.-flavored light frame: valid header + 10x10 zero payload.
fn write_fits(path: &std::path::Path, object: &str, filter: &str, date_obs: &str, ra: f64) {
    let mut header = Vec::new();
    card(&mut header, "SIMPLE  =                    T");
    card(&mut header, "BITPIX  =                   16");
    card(&mut header, "NAXIS   =                    2");
    card(&mut header, "NAXIS1  =                   10");
    card(&mut header, "NAXIS2  =                   10");
    card(&mut header, "IMAGETYP= 'LIGHT   '");
    card(&mut header, &format!("OBJECT  = '{object}'"));
    card(&mut header, &format!("FILTER  = '{filter}'"));
    card(&mut header, &format!("DATE-OBS= '{date_obs}'"));
    card(&mut header, "EXPTIME =                300.0");
    card(&mut header, "GAIN    =                  100");
    card(&mut header, "OFFSET  =                   30");
    card(&mut header, "XBINNING=                    1");
    card(&mut header, "YBINNING=                    1");
    card(&mut header, "READOUTM=                    2");
    card(&mut header, &format!("RA      = {ra:>20.6}"));
    card(&mut header, "DEC     =            41.268700");
    card(&mut header, "TELESCOP= 'TestScope'");
    card(&mut header, "INSTRUME= 'TestCam '");
    card(&mut header, "FOCALLEN=                518.0");
    card(&mut header, "END");
    header.resize(header.len().div_ceil(2880) * 2880, b' ');

    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(&header).unwrap();
    file.write_all(&[0u8; 2880]).unwrap(); // 10*10*2 bytes, padded
}

/// The same light frame in a monolithic XISF container. Written by the XISF
/// writer rather than hand-assembled, so the sample stays a real file.
fn write_xisf(path: &std::path::Path, object: &str, filter: &str, date_obs: &str, ra: f64) {
    use seiza_fits::{F32ImageData, HeaderValue, WriteHeaderCard};

    let pixels = vec![0.0f32; 100];
    seiza_xisf::write_f32_image(
        path,
        10,
        10,
        F32ImageData::Mono(&pixels),
        &[
            WriteHeaderCard::new("IMAGETYP", HeaderValue::String("LIGHT".into())),
            WriteHeaderCard::new("OBJECT", HeaderValue::String(object.into())),
            WriteHeaderCard::new("FILTER", HeaderValue::String(filter.into())),
            WriteHeaderCard::new("DATE-OBS", HeaderValue::String(date_obs.into())),
            WriteHeaderCard::new("EXPTIME", HeaderValue::Float(300.0)),
            WriteHeaderCard::new("GAIN", HeaderValue::Integer(100)),
            WriteHeaderCard::new("OFFSET", HeaderValue::Integer(30)),
            WriteHeaderCard::new("XBINNING", HeaderValue::Integer(1)),
            WriteHeaderCard::new("YBINNING", HeaderValue::Integer(1)),
            WriteHeaderCard::new("READOUTM", HeaderValue::Integer(2)),
            WriteHeaderCard::new("RA", HeaderValue::Float(ra)),
            WriteHeaderCard::new("DEC", HeaderValue::Float(41.2687)),
            WriteHeaderCard::new("TELESCOP", HeaderValue::String("TestScope".into())),
            WriteHeaderCard::new("INSTRUME", HeaderValue::String("TestCam".into())),
            WriteHeaderCard::new("FOCALLEN", HeaderValue::Float(518.0)),
        ],
    )
    .unwrap();
}

async fn json_request(
    app: Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(match body {
            Some(v) => Body::from(serde_json::to_vec(&v).unwrap()),
            None => Body::empty(),
        })
        .unwrap();

    let response = app.oneshot(req).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json: Value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, json)
}

/// Poll the import progress endpoint until the job finishes (or panic after
/// ~30s — synthetic imports complete in well under a second).
async fn wait_for_import(state: &Arc<AppState>, slug: &str) -> Value {
    for _ in 0..300 {
        let (status, body) = json_request(
            build_app(state.clone()),
            "GET",
            &format!("/api/db/{slug}/import"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let progress = &body["data"]["progress"];
        if progress["running"] == Value::Bool(false) && progress["stage"] != "" {
            return progress.clone();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("import job did not finish in time");
}

/// Project listing may return a successful `loading` response while its cold
/// file cache starts. Wait for the first data-bearing response instead of
/// relying on one platform's cache scan winning the race.
async fn wait_for_projects(state: &Arc<AppState>, slug: &str) -> Vec<Value> {
    for _ in 0..300 {
        let (status, body) = json_request(
            build_app(state.clone()),
            "GET",
            &format!("/api/db/{slug}/projects"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "projects response: {body}");
        if let Some(projects) = body["data"].as_array() {
            return projects.clone();
        }
        assert_eq!(body["status"], "loading", "projects response: {body}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("project list did not finish loading");
}

fn state_with_management(dir: &std::path::Path) -> Arc<AppState> {
    let registry_path = dir.join("config.json");
    let cache_dir = dir.join("cache");
    std::fs::create_dir_all(&cache_dir).unwrap();
    let state = Arc::new(
        AppState::from_databases(
            vec![],
            cache_dir.to_string_lossy().into_owned(),
            psf_guard_catalog::image_previews::PregenerationConfig::default(),
        )
        .unwrap(),
    );
    state.registry.set_path(Some(registry_path));
    state.access.set_database_management(true);
    state
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn create_empty_database_serves_zero_statistics() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("incoming");
    std::fs::create_dir_all(&images).unwrap();
    let state = state_with_management(dir.path());

    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "Sync destination",
            "image_dirs": [images],
            "backfill": false,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create response: {body}");
    let slug = body["data"]["database"]["id"].as_str().unwrap();

    // Overview requests start as soon as the catalog is registered, even
    // before its first import or incoming NINA sync has produced any rows.
    for wait in [false, true] {
        if wait {
            let progress = wait_for_import(&state, slug).await;
            assert_eq!(progress["stage"], "complete", "{progress}");
            assert_eq!(progress["outcome"]["imported"], 0);
        }
        let (status, body) = json_request(
            build_app(state.clone()),
            "GET",
            &format!("/api/db/{slug}/stats/overall"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "statistics response: {body}");
        for field in [
            "total_images",
            "accepted_images",
            "rejected_images",
            "pending_images",
            "total_projects",
            "active_projects",
            "total_targets",
            "active_targets",
            "total_desired",
            "files_found",
            "files_missing",
        ] {
            assert_eq!(body["data"][field], 0, "{field}: {body}");
        }
        assert_eq!(body["data"]["unique_filters"], serde_json::json!([]));
        for field in ["earliest", "latest", "span_days"] {
            assert!(body["data"]["date_range"][field].is_null());
        }
    }
    for route in ["projects/overview", "targets/overview"] {
        let (status, body) = json_request(
            build_app(state.clone()),
            "GET",
            &format!("/api/db/{slug}/{route}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{route}: {body}");
        assert_eq!(body["data"], serde_json::json!([]));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn create_database_imports_fits_folders() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("lights");
    std::fs::create_dir_all(&images).unwrap();
    write_fits(
        &images.join("m31_ha_0001.fits"),
        "M31",
        "Ha",
        "2026-01-15T04:00:00.000",
        10.6847,
    );
    write_fits(
        &images.join("m31_ha_0002.fits"),
        "M31",
        "Ha",
        "2026-01-15T04:05:10.000",
        10.6851,
    );
    write_fits(
        &images.join("m33_oiii_0001.fits"),
        "M33",
        "OIII",
        "2026-01-15T05:00:00.000",
        23.4621,
    );

    let state = state_with_management(dir.path());

    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "Imported Rig",
            "image_dirs": [images.to_string_lossy()],
            "backfill": false,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create failed: {body}");
    let slug = body["data"]["database"]["id"].as_str().unwrap().to_string();
    assert_eq!(body["data"]["database"]["name"], "Imported Rig");
    // The managed DB file lives under <registry dir>/databases/.
    let db_path = body["data"]["database"]["database_path"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        db_path.contains("databases"),
        "unexpected db location: {db_path}"
    );

    let progress = wait_for_import(&state, &slug).await;
    assert_eq!(progress["stage"], "complete", "progress: {progress}");
    let outcome = &progress["outcome"];
    assert_eq!(outcome["imported"], 3);
    assert_eq!(outcome["projects_created"], 2);
    assert_eq!(outcome["targets_created"], 2);
    assert_eq!(outcome["dry_run"], false);

    // The DB is live in AppState: per-DB routes serve the imported project.
    let projects = wait_for_projects(&state, &slug).await;
    assert_eq!(projects.len(), 2, "projects: {projects:?}");

    // And the file itself is a real v23 Target Scheduler database.
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 23);
    let pending: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM acquiredimage WHERE gradingStatus = 0 AND guid IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(pending, 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn import_into_existing_db_is_idempotent() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("lights");
    std::fs::create_dir_all(&images).unwrap();
    write_fits(
        &images.join("m42_l_0001.fits"),
        "M42",
        "L",
        "2026-02-01T02:00:00.000",
        83.822,
    );

    let state = state_with_management(dir.path());

    // Create with one frame.
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "Orion",
            "image_dirs": [images.to_string_lossy()],
            "backfill": false,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let slug = body["data"]["database"]["id"].as_str().unwrap().to_string();
    let progress = wait_for_import(&state, &slug).await;
    assert_eq!(progress["outcome"]["imported"], 1);

    // Add one new frame, then re-import the same directory.
    write_fits(
        &images.join("m42_l_0002.fits"),
        "M42",
        "L",
        "2026-02-01T02:06:00.000",
        83.823,
    );
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        &format!("/api/db/{slug}/import"),
        Some(serde_json::json!({ "backfill": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "import failed: {body}");
    assert_eq!(body["data"]["started"], true);

    let progress = wait_for_import(&state, &slug).await;
    let outcome = &progress["outcome"];
    assert_eq!(outcome["scanned"], 2);
    assert_eq!(outcome["skipped_existing"], 1);
    assert_eq!(outcome["imported"], 1, "outcome: {outcome}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn import_dry_run_writes_nothing() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("lights");
    std::fs::create_dir_all(&images).unwrap();
    write_fits(
        &images.join("m45_l_0001.fits"),
        "M45",
        "L",
        "2026-03-01T02:00:00.000",
        56.75,
    );

    let state = state_with_management(dir.path());
    let empty_dir = dir.path().join("empty");
    std::fs::create_dir_all(&empty_dir).unwrap();

    // Create an empty DB first (no frames imported from the empty dir).
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "Dry",
            "image_dirs": [empty_dir.to_string_lossy()],
            "backfill": false,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let slug = body["data"]["database"]["id"].as_str().unwrap().to_string();
    let db_path = body["data"]["database"]["database_path"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for_import(&state, &slug).await;

    // Dry-run import of the real folder.
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        &format!("/api/db/{slug}/import"),
        Some(serde_json::json!({
            "image_dirs": [images.to_string_lossy()],
            "dry_run": true,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "import failed: {body}");
    let progress = wait_for_import(&state, &slug).await;
    let outcome = &progress["outcome"];
    assert_eq!(outcome["imported"], 1);
    assert_eq!(outcome["dry_run"], true);

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM acquiredimage", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 0, "dry run must not write");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_newest_import_request_replaces_a_preview_and_stop_rolls_back() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("lights");
    std::fs::create_dir_all(&images).unwrap();
    write_fits(
        &images.join("m45_l_0001.fits"),
        "M45",
        "L",
        "2026-03-01T02:00:00.000",
        56.75,
    );
    let state = state_with_management(dir.path());
    let empty_dir = dir.path().join("empty");
    std::fs::create_dir_all(&empty_dir).unwrap();
    let (_, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "Latest",
            "image_dirs": [empty_dir.to_string_lossy()],
            "backfill": false,
        })),
    )
    .await;
    let slug = body["data"]["database"]["id"].as_str().unwrap().to_string();
    let db_path = body["data"]["database"]["database_path"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for_import(&state, &slug).await;

    let import = |dry_run: bool| {
        let (state, slug, images) = (state.clone(), slug.clone(), images.clone());
        async move {
            let (status, body) = json_request(
                build_app(state),
                "POST",
                &format!("/api/db/{slug}/import"),
                Some(serde_json::json!({
                    "image_dirs": [images.to_string_lossy()],
                    "dry_run": dry_run,
                    "backfill": false,
                })),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["data"]["started"].as_bool().unwrap()
        }
    };
    // Hold the import lock, so each run waits where it can be replaced.
    let ctx = state.get_database(slug.as_str()).unwrap();
    let hold = ctx.jobs.image_import_mutex.clone().lock_owned().await;

    assert!(import(true).await);
    assert!(import(true).await, "a newer preview replaces the first");
    let previews = state.jobs.previews.running();
    assert_eq!(previews.len(), 1, "{previews:?}");
    assert!(import(false).await, "an import replaces the preview");
    let (_, body) = json_request(
        build_app(state.clone()),
        "GET",
        &format!("/api/db/{slug}/import"),
        None,
    )
    .await;
    let progress = &body["data"]["progress"];
    assert!(
        progress["running"] == true && progress["preview"] == false,
        "{progress}"
    );
    assert!(!import(true).await, "a preview never replaces an import");

    // Stop the import before it writes; the catalog stays as it was.
    let (_, body) = json_request(
        build_app(state.clone()),
        "POST",
        &format!("/api/db/{slug}/import/stop"),
        None,
    )
    .await;
    assert_eq!(body["data"], true);
    drop(hold);
    let progress = wait_for_import(&state, &slug).await;
    assert_eq!(progress["stage"], "error", "{progress}");
    assert_eq!(progress["preview"], false);
    // Stop reaches the run queued or under way, depending on whether its
    // runner has taken it; both messages say the import stopped.
    assert!(
        progress["error"].as_str().unwrap().contains("stopped"),
        "{progress}"
    );
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM acquiredimage", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn create_requires_management_flag() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("lights");
    std::fs::create_dir_all(&images).unwrap();

    let state = state_with_management(dir.path());
    state.access.set_database_management(false);

    let (status, _) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "Nope",
            "image_dirs": [images.to_string_lossy()],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn create_rejects_missing_image_dir() {
    let dir = tempdir().unwrap();
    let state = state_with_management(dir.path());

    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "Ghost",
            "image_dirs": [dir.path().join("does-not-exist").to_string_lossy()],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_import_is_refused_while_running() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("lights");
    std::fs::create_dir_all(&images).unwrap();
    for i in 0..40 {
        write_fits(
            &images.join(format!("m1_l_{i:04}.fits")),
            "M1",
            "L",
            &format!("2026-03-01T02:{:02}:00.000", i % 60),
            83.633,
        );
    }

    let state = state_with_management(dir.path());
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "Busy",
            "image_dirs": [images.to_string_lossy()],
            "backfill": false,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let slug = body["data"]["database"]["id"].as_str().unwrap().to_string();

    // Immediately try a second import; either the first is still running
    // (started=false) or it already finished (started=true). Both are valid —
    // what matters is that the DB never double-imports.
    let (status, _) = json_request(
        build_app(state.clone()),
        "POST",
        &format!("/api/db/{slug}/import"),
        Some(serde_json::json!({ "backfill": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    wait_for_import(&state, &slug).await;
    // Whatever interleaving happened, every frame exists exactly once.
    let (_, body) = json_request(
        build_app(state.clone()),
        "GET",
        &format!("/api/db/{slug}/import"),
        None,
    )
    .await;
    let db_path = {
        let (_, listing) =
            json_request(build_app(state.clone()), "GET", "/api/databases", None).await;
        listing["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["id"] == slug.as_str())
            .unwrap()["database_path"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let _ = body;
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM acquiredimage", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 40, "no duplicates from concurrent import attempts");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn project_scheduler_views_and_updates_plans() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("lights");
    std::fs::create_dir_all(&images).unwrap();
    write_fits(
        &images.join("m31_ha_0001.fits"),
        "M31",
        "Ha",
        "2026-01-15T04:00:00.000",
        10.6847,
    );
    let state = state_with_management(dir.path());
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "Scheduler",
            "image_dirs": [images.to_string_lossy()],
            "backfill": false,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let slug = body["data"]["database"]["id"].as_str().unwrap();
    let db_path = body["data"]["database"]["database_path"].as_str().unwrap();
    wait_for_import(&state, slug).await;

    let conn = rusqlite::Connection::open(db_path).unwrap();
    let (project_id, target_id): (i32, i32) = conn
        .query_row(
            "SELECT p.Id, t.Id FROM project p JOIN target t ON t.projectid = p.Id",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();

    let (status, body) = json_request(
        build_app(state.clone()),
        "GET",
        &format!("/api/db/{slug}/projects/{project_id}/scheduler"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "scheduler view failed: {body}");
    assert_eq!(body["data"]["targets"][0]["id"], target_id);
    assert_eq!(body["data"]["targets"][0]["epoch_code"], 2);
    assert_eq!(
        body["data"]["targets"][0]["exposure_plans"][0]["filter_name"],
        "Ha"
    );
    let imported_template = &body["data"]["exposure_templates"][0];
    assert_eq!(imported_template["filter_name"], "Ha");
    assert_eq!(imported_template["gain"], 100);
    assert_eq!(imported_template["offset"], 30);
    assert_eq!(imported_template["bin"], 1);
    assert_eq!(imported_template["readout_mode"], 2);
    assert_eq!(imported_template["default_exposure"], 300.0);
    assert_eq!(imported_template["plan_count"], 1);
    let imported_template_id = imported_template["id"].as_i64().unwrap();

    // A new plan can select the exact shared template instead of asking the
    // server to infer one from a duplicate set of capture fields.
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        &format!("/api/db/{slug}/targets/{target_id}/exposure-plans"),
        Some(serde_json::json!({
            "exposure_template_id": imported_template_id,
            "exposure": 120.0,
            "desired": 5,
            "enabled": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "template reuse failed: {body}");
    assert_eq!(body["data"]["exposure_template_id"], imported_template_id);

    let (status, body) = json_request(
        build_app(state.clone()),
        "PUT",
        &format!("/api/db/{slug}/projects/{project_id}"),
        Some(serde_json::json!({
            "description": "Winter broadband and narrowband",
            "state": 1,
            "priority": 2,
            "minimum_altitude": 35.0,
            "dither_every": 3,
            "enable_grader": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "project update failed: {body}");

    let (status, body) = json_request(
        build_app(state.clone()),
        "PUT",
        &format!("/api/db/{slug}/targets/{target_id}"),
        Some(serde_json::json!({
            "ra_hours": 0.712313,
            "dec_degrees": 41.2687,
            "rotation": 12.5,
            "roi": 85.0,
            "active": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "target update failed: {body}");

    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        &format!("/api/db/{slug}/targets/{target_id}/exposure-plans"),
        Some(serde_json::json!({
            "filter_name": "OIII",
            "exposure": 180.0,
            "desired": 24,
            "bin": 1,
            "enabled": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "plan create failed: {body}");
    let plan_id = body["data"]["id"].as_i64().unwrap();
    assert_eq!(body["data"]["acquired"], 0);
    assert_eq!(body["data"]["accepted"], 0);

    let (status, body) = json_request(
        build_app(state.clone()),
        "PUT",
        &format!("/api/db/{slug}/exposure-plans/{plan_id}"),
        Some(serde_json::json!({
            "exposure": 240.0,
            "desired": 30,
            "enabled": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "plan update failed: {body}");

    let (status, body) = json_request(
        build_app(state.clone()),
        "PUT",
        &format!("/api/db/{slug}/exposure-plans/{plan_id}"),
        Some(serde_json::json!({
            "exposure": -1.0,
            "desired": 30,
            "enabled": false
        })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "template-default exposure failed: {body}"
    );

    let project: (String, i32, i32, f64, i32, i32) = conn
        .query_row(
            "SELECT description, state, priority, minimumaltitude, ditherevery, enablegrader FROM project WHERE Id = ?",
            [project_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
        )
        .unwrap();
    assert_eq!(
        project,
        ("Winter broadband and narrowband".into(), 1, 2, 35.0, 3, 0)
    );
    let target: (f64, f64, f64, f64) = conn
        .query_row(
            "SELECT ra, dec, rotation, roi FROM target WHERE Id = ?",
            [target_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(target, (0.712313, 41.2687, 12.5, 85.0));
    let plan: (f64, i32, i32, i32, i32) = conn
        .query_row(
            "SELECT exposure, desired, acquired, accepted, enabled FROM exposureplan WHERE Id = ?",
            [plan_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(plan, (-1.0, 30, 0, 0, 0));
    let template: (f64, i32, i32, i32) = conn
        .query_row(
            "SELECT et.defaultexposure, et.gain, et.offset, et.readoutmode
             FROM exposuretemplate et
             JOIN exposureplan ep ON ep.exposureTemplateId = et.Id
             WHERE ep.Id = ?",
            [plan_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(template, (60.0, -1, -1, -1));
}

/// A background pass on its own connection, such as the calibration grading
/// pass an import starts, can hold the catalog's write lock when someone
/// saves a plan or a project. The save waits for the lock; it must not fail
/// with "database is locked".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scheduler_edits_wait_for_another_writer() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("lights");
    std::fs::create_dir_all(&images).unwrap();
    write_fits(
        &images.join("m31_ha_0001.fits"),
        "M31",
        "Ha",
        "2026-01-15T04:00:00.000",
        10.6847,
    );
    let state = state_with_management(dir.path());
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "Contended",
            "image_dirs": [images.to_string_lossy()],
            "backfill": false,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let slug = body["data"]["database"]["id"].as_str().unwrap().to_string();
    let db_path = body["data"]["database"]["database_path"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for_import(&state, &slug).await;

    let writer = rusqlite::Connection::open(&db_path).unwrap();
    let (project_id, target_id): (i32, i32) = writer
        .query_row(
            "SELECT p.Id, t.Id FROM project p JOIN target t ON t.projectid = p.Id",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();

    let edits = [
        (
            "POST",
            format!("/api/db/{slug}/targets/{target_id}/exposure-plans"),
            serde_json::json!({
                "filter_name": "OIII",
                "exposure": 180.0,
                "desired": 10,
                "enabled": true
            }),
        ),
        (
            "PUT",
            format!("/api/db/{slug}/projects/{project_id}"),
            serde_json::json!({ "priority": 2 }),
        ),
    ];
    for (method, uri, body) in edits {
        // What the other connection holds while it writes its results.
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let app = build_app(state.clone());
        let label = format!("{method} {uri}");
        let request =
            tokio::spawn(async move { json_request(app, method, &uri, Some(body)).await });
        tokio::time::sleep(Duration::from_millis(250)).await;
        if request.is_finished() {
            let (status, body) = request.await.unwrap();
            panic!("{label} answered while another connection wrote: {status} {body}");
        }
        writer.execute_batch("COMMIT").unwrap();
        let (status, body) = request.await.unwrap();
        assert_eq!(status, StatusCode::OK, "{label} failed: {body}");
    }
    let priority: i32 = writer
        .query_row(
            "SELECT priority FROM project WHERE Id = ?",
            [project_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(priority, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn organize_rename_move_and_merge() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("lights");
    std::fs::create_dir_all(&images).unwrap();
    // Two distinct targets become two projects by default.
    write_fits(
        &images.join("veil_ha_0001.fits"),
        "Veil East",
        "Ha",
        "2026-01-01T02:00:00.000",
        311.0,
    );
    write_fits(
        &images.join("veil_ha_0101.fits"),
        "Veil West",
        "Ha",
        "2026-03-02T02:00:00.000",
        311.0,
    );

    let state = state_with_management(dir.path());
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "Organize",
            "image_dirs": [images.to_string_lossy()],
            "backfill": false,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let slug = body["data"]["database"]["id"].as_str().unwrap().to_string();
    let db_path = body["data"]["database"]["database_path"]
        .as_str()
        .unwrap()
        .to_string();
    let progress = wait_for_import(&state, &slug).await;
    assert_eq!(progress["outcome"]["projects_created"], 2);

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let mut ids = conn
        .prepare("SELECT Id FROM project ORDER BY Id")
        .unwrap()
        .query_map([], |row| row.get::<_, i32>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(ids.len(), 2);
    let (p1, p2) = (ids.remove(0), ids.remove(0));

    // Rename project 1.
    let (status, _) = json_request(
        build_app(state.clone()),
        "PUT",
        &format!("/api/db/{slug}/projects/{p1}"),
        Some(serde_json::json!({ "name": "Veil Campaign" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let name: String = conn
        .query_row("SELECT name FROM project WHERE Id = ?", [p1], |r| r.get(0))
        .unwrap();
    assert_eq!(name, "Veil Campaign");

    // Rename + move project-2's target into project 1; its image follows.
    let t2: i32 = conn
        .query_row("SELECT Id FROM target WHERE projectid = ?", [p2], |r| {
            r.get(0)
        })
        .unwrap();
    // A project cannot hold two targets of one name: the move is refused
    // and points to Merge target.
    let (status, body) = json_request(
        build_app(state.clone()),
        "PUT",
        &format!("/api/db/{slug}/targets/{t2}"),
        Some(serde_json::json!({ "name": "Veil East", "project_id": p1 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("Merge target"),
        "{body}"
    );
    let (status, body) = json_request(
        build_app(state.clone()),
        "PUT",
        &format!("/api/db/{slug}/targets/{t2}"),
        Some(serde_json::json!({ "name": "Veil West field", "project_id": p1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "move failed: {body}");
    assert_eq!(body["data"]["images_moved"], 1);
    let (tgt_project, tgt_name): (i32, String) = conn
        .query_row(
            "SELECT projectid, name FROM target WHERE Id = ?",
            [t2],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((tgt_project, tgt_name.as_str()), (p1, "Veil West field"));
    let orphaned: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM acquiredimage WHERE projectId = ?",
            [p2],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(orphaned, 0, "images must follow the moved target");

    // Merge the (now empty) project 2 into project 1: it disappears.
    let (status, _) = json_request(
        build_app(state.clone()),
        "POST",
        &format!("/api/db/{slug}/projects/{p2}/merge"),
        Some(serde_json::json!({ "into_project_id": p1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let projects: i64 = conn
        .query_row("SELECT COUNT(*) FROM project", [], |r| r.get(0))
        .unwrap();
    assert_eq!(projects, 1);
    let stale_weights: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM ruleweight WHERE projectid = ?",
            [p2],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        stale_weights, 0,
        "merge must delete the source rule weights"
    );

    // Self-merge and merging into a missing project are rejected.
    let (status, _) = json_request(
        build_app(state.clone()),
        "POST",
        &format!("/api/db/{slug}/projects/{p1}/merge"),
        Some(serde_json::json!({ "into_project_id": p1 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = json_request(
        build_app(state.clone()),
        "PUT",
        &format!("/api/db/{slug}/targets/{t2}"),
        Some(serde_json::json!({ "project_id": 9999 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// Raw request helper for binary responses (the export zip).
async fn raw_request(app: Router, uri: &str) -> (StatusCode, Vec<u8>, String) {
    let req = Request::builder()
        .method("GET")
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(req).await.unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap_or_default().to_string())
        .unwrap_or_default();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, bytes.to_vec(), content_type)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn export_streams_zip_of_non_rejected_lights() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("lights");
    std::fs::create_dir_all(&images).unwrap();
    write_fits(
        &images.join("m81_l_0001.fits"),
        "M81",
        "L",
        "2026-04-01T02:00:00.000",
        148.888,
    );
    write_fits(
        &images.join("m81_l_0002.fits"),
        "M81",
        "L",
        "2026-04-01T02:06:00.000",
        148.889,
    );

    let state = state_with_management(dir.path());
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "ExportMe",
            "image_dirs": [images.to_string_lossy()],
            "backfill": false,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let slug = body["data"]["database"]["id"].as_str().unwrap().to_string();
    let db_path = body["data"]["database"]["database_path"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for_import(&state, &slug).await;

    // All frames are Pending: the accepted-only default has nothing to send.
    let (status, _, _) =
        raw_request(build_app(state.clone()), &format!("/api/db/{slug}/export")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Reject one frame, then export with pending included: only the
    // non-rejected frame is in the archive.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "UPDATE acquiredimage SET gradingStatus = 2 WHERE metadata LIKE '%m81_l_0002%'",
            [],
        )
        .unwrap();
    }
    let (status, bytes, content_type) = raw_request(
        build_app(state.clone()),
        &format!("/api/db/{slug}/export?include_pending=true"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type, "application/zip");
    assert_eq!(&bytes[..4], b"PK\x03\x04", "zip magic");
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(
        has(b"M81/LIGHT/L/m81_l_0001.fits"),
        "expected entry present"
    );
    assert!(
        !has(b"m81_l_0002.fits"),
        "rejected frame must not be exported"
    );

    // A referenced download is the runner scripts alone: run-wbpp.js names
    // the frame where it is, and no frame bytes travel.
    let (status, bytes, content_type) = raw_request(
        build_app(state.clone()),
        &format!(
            "/api/db/{slug}/export?include_pending=true&layout=wbpp&placement=reference&remote_root=P:%5C"
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type, "application/zip");
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(has(b"run-wbpp.js"), "the script is the download");
    assert!(
        has(b"var psfSourceRoot = \"P:\";"),
        "the PixInsight root is in the script"
    );
    assert!(
        has(b"{ path: \"m81_l_0001.fits\" }"),
        "the frame is named in the script"
    );
    assert!(
        !has(b"lights/M81/"),
        "no frame entry in a scripts-only download"
    );
    assert!(
        bytes.len() < 64 * 1024,
        "scripts only, not frames: {} bytes",
        bytes.len()
    );

    // Without the WBPP layout there is no runner to send.
    let (status, _, _) = raw_request(
        build_app(state.clone()),
        &format!("/api/db/{slug}/export?include_pending=true&placement=reference"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_export_places_files_and_respects_management_gate() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("lights");
    std::fs::create_dir_all(&images).unwrap();
    write_fits(
        &images.join("ic434_ha_0001.fits"),
        "IC434",
        "Ha",
        "2026-05-01T02:00:00.000",
        85.25,
    );

    let state = state_with_management(dir.path());
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "LocalExport",
            "image_dirs": [images.to_string_lossy()],
            "backfill": false,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let slug = body["data"]["database"]["id"].as_str().unwrap().to_string();
    wait_for_import(&state, &slug).await;

    // Local export (pending included; link mode falls back gracefully).
    let dest = dir.path().join("takeout");
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        &format!("/api/db/{slug}/export/local"),
        Some(serde_json::json!({
            "dest": dest.to_string_lossy(),
            "include_pending": true,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "local export failed: {body}");
    let summary = &body["data"];
    let placed = summary["copied"].as_u64().unwrap() + summary["linked"].as_u64().unwrap();
    assert_eq!(placed, 1, "summary: {summary}");
    assert!(dest.join("IC434/LIGHT/Ha/ic434_ha_0001.fits").is_file());

    // Second run is a no-op.
    let (_, body) = json_request(
        build_app(state.clone()),
        "POST",
        &format!("/api/db/{slug}/export/local"),
        Some(serde_json::json!({
            "dest": dest.to_string_lossy(),
            "include_pending": true,
        })),
    )
    .await;
    assert_eq!(body["data"]["skipped_existing"], 1);

    // Management gate: local export writes server-side files.
    state.access.set_database_management(false);
    let (status, _) = json_request(
        build_app(state.clone()),
        "POST",
        &format!("/api/db/{slug}/export/local"),
        Some(serde_json::json!({ "dest": dest.to_string_lossy() })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reimport_attaches_to_existing_targets_after_preview() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("lights");
    std::fs::create_dir_all(&images).unwrap();
    write_fits(
        &images.join("m31_ha_0001.fits"),
        "M31",
        "Ha",
        "2026-01-15T04:00:00.000",
        10.6847,
    );

    let state = state_with_management(dir.path());
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "MergeSafe",
            "image_dirs": [images.to_string_lossy()],
            "backfill": false,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let slug = body["data"]["database"]["id"].as_str().unwrap().to_string();
    let db_path = body["data"]["database"]["database_path"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for_import(&state, &slug).await;

    // A new night lands more M31 subs (different basenames, same object).
    write_fits(
        &images.join("m31_ha_0002.fits"),
        "M31",
        "Ha",
        "2026-01-16T04:00:00.000",
        10.6851,
    );

    // Step 1: PREVIEW (dry run) — reports the attach, writes nothing.
    let (status, _) = json_request(
        build_app(state.clone()),
        "POST",
        &format!("/api/db/{slug}/import"),
        Some(serde_json::json!({ "dry_run": true, "backfill": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let progress = wait_for_import(&state, &slug).await;
    let outcome = &progress["outcome"];
    assert_eq!(outcome["dry_run"], true);
    assert_eq!(outcome["attached"], 1, "outcome: {outcome}");
    assert_eq!(outcome["projects_created"], 0, "no duplicated structure");
    assert_eq!(outcome["attach_summaries"][0]["target"], "M31");
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM acquiredimage", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1, "preview must not write");
    }

    // Step 2: confirmed live import — attaches to the existing target.
    let (status, _) = json_request(
        build_app(state.clone()),
        "POST",
        &format!("/api/db/{slug}/import"),
        Some(serde_json::json!({ "backfill": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let progress = wait_for_import(&state, &slug).await;
    assert_eq!(progress["outcome"]["attached"], 1);

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let (projects, targets, images_n, distinct_targets): (i64, i64, i64, i64) = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM project), (SELECT COUNT(*) FROM target),
                    (SELECT COUNT(*) FROM acquiredimage),
                    (SELECT COUNT(DISTINCT targetId) FROM acquiredimage)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        (projects, targets, images_n, distinct_targets),
        (1, 1, 2, 1),
        "both frames on the one existing target"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn import_scans_xisf_frames_alongside_fits() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("lights");
    std::fs::create_dir_all(&images).unwrap();
    write_fits(
        &images.join("m31_ha_0001.fits"),
        "M31",
        "Ha",
        "2026-01-15T04:00:00.000",
        10.6847,
    );
    write_xisf(
        &images.join("m31_ha_0002.xisf"),
        "M31",
        "Ha",
        "2026-01-15T04:05:10.000",
        10.6851,
    );
    // PixInsight leaves these next to the frames; they are not frames.
    std::fs::write(images.join("m31_ha_0001.json"), "{}").unwrap();

    let state = state_with_management(dir.path());
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "XISF Rig",
            "image_dirs": [images.to_string_lossy()],
            "backfill": false,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create failed: {body}");
    let slug = body["data"]["database"]["id"].as_str().unwrap().to_string();

    let progress = wait_for_import(&state, &slug).await;
    assert_eq!(progress["stage"], "complete", "progress: {progress}");
    let outcome = &progress["outcome"];
    assert_eq!(outcome["scanned"], 2, "the sidecar must not be scanned");
    assert_eq!(outcome["unreadable"], 0);
    assert_eq!(outcome["imported"], 2);
    // Both frames carry the same target, filter, and equipment, so they land
    // on one target rather than splitting on container format.
    assert_eq!(outcome["targets_created"], 1);

    let db_path = body["data"]["database"]["database_path"]
        .as_str()
        .unwrap()
        .to_string();
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let mut statement = conn
        .prepare("SELECT metadata FROM acquiredimage ORDER BY acquireddate")
        .unwrap();
    let filenames: Vec<String> = statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(|metadata| {
            let value: Value = serde_json::from_str(&metadata.unwrap()).unwrap();
            value["FileName"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(filenames.len(), 2, "{filenames:?}");
    assert!(
        filenames.iter().any(|name| name.ends_with(".xisf")),
        "the XISF frame should be recorded with its own path: {filenames:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn create_applies_and_persists_scan_rules_before_the_first_import() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("images");
    for (folder, object) in [
        ("LIGHT", "Keep"),
        ("ignore/LIGHT", "Excluded"),
        ("OTHER", "NotIncluded"),
        ("held/LIGHT", "IgnoredFolder"),
    ] {
        let folder = images.join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        write_fits(
            &folder.join("light.fits"),
            object,
            "L",
            "2026-04-01T02:00:00.000",
            10.0,
        );
    }
    std::fs::write(images.join("held/.psfguardignore"), "").unwrap();
    let state = state_with_management(dir.path());
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "Filtered first import",
            "image_dirs": [images],
            "scan_rules": {
                "exclude": ["  **/ignore/**  ", ""],
                "include": ["LIGHT"],
                "lights_must_say_light": true,
                "require_object": true,
                "min_exposure_seconds": 200.0,
                "match_by_position": false
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let slug = body["data"]["database"]["id"].as_str().unwrap();
    let progress = wait_for_import(&state, slug).await;
    assert_eq!(progress["stage"], "complete", "{progress}");
    assert_eq!(progress["outcome"]["imported"], 1, "{progress}");
    let ctx = state.get_database(slug).unwrap();
    assert_eq!(ctx.settings.scan_rules.exclude, ["**/ignore/**"]);
    assert_eq!(ctx.settings.scan_rules.include, ["LIGHT"]);
    assert!(ctx.settings.scan_rules.lights_must_say_light);
    assert!(ctx.settings.scan_rules.require_object);
    assert_eq!(ctx.settings.scan_rules.min_exposure_seconds, Some(200.0));
    assert!(!ctx.settings.scan_rules.match_by_position);
    let saved: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("config.json")).unwrap()).unwrap();
    assert_eq!(
        saved["databases"][0]["scan_rules"],
        serde_json::to_value(&ctx.settings.scan_rules).unwrap()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn create_refuses_invalid_scan_rules_before_creating_any_database() {
    let dir = tempdir().unwrap();
    let images = dir.path().join("images");
    std::fs::create_dir_all(&images).unwrap();
    let database_path = dir.path().join("should-not-exist.sqlite");
    let state = state_with_management(dir.path());
    let (status, body) = json_request(
        build_app(state.clone()),
        "POST",
        "/api/databases/create",
        Some(serde_json::json!({
            "name": "Invalid rules",
            "image_dirs": [images],
            "db_path": database_path,
            "scan_rules": { "exclude": [images.join("Hocus Focus")] }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(!database_path.exists());
    assert!(!dir.path().join("config.json").exists());
}
