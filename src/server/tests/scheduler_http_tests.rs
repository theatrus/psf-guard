//! Exposure template edits through the server's HTTP API.
use crate::server::state::AppState;
use axum::{body::Body, http::Request, Router};
use psf_stacking::ids::ProjectId;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

fn rig() -> (tempfile::TempDir, std::path::PathBuf, Router) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rig.sqlite");
    let conn = rusqlite::Connection::open(&path).unwrap();
    psf_stacking::ts_schema::apply_schema(&conn).unwrap();
    conn.execute_batch(
        "INSERT INTO exposuretemplate (Id,profileId,name,filtername,gain,offset,bin,readoutmode,
            defaultexposure,twilightlevel,moonavoidanceenabled,moonavoidanceseparation,
            moonavoidancewidth,maximumhumidity,moonrelaxscale,moonrelaxmaxaltitude,
            moonrelaxminaltitude,moondownenabled,ditherevery,minutesOffset,guid)
         VALUES (1,'p','Ha 300','Ha',-1,-1,1,-1,300,0,0,60,7,0,0,5,-15,0,-1,0,'ha'),
                (2,'other','OIII','OIII',100,30,1,-1,300,0,0,60,7,0,0,5,-15,0,-1,0,'oiii');",
    )
    .unwrap();
    drop(conn);
    let catalog = crate::server::databases::database_context::DatabaseContext::new(
        "rig".into(),
        "Rig".into(),
        path.display().to_string(),
        crate::server::databases::database_context::DatabaseFolders::images(vec![dir
            .path()
            .display()
            .to_string()]),
        dir.path().join("cache"),
    )
    .unwrap();
    let state = AppState::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
    {
        let mut databases = state.databases.write().unwrap();
        databases.clear();
        databases.insert(catalog.id.clone(), Arc::new(catalog));
    }
    let app = Router::new().nest("/api", crate::server::api_router(Arc::new(state)));
    (dir, path, app)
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

fn edit() -> Value {
    json!({
        "name": " Ha 300 dark sky ", "gain": 139, "offset": 21, "bin": 2, "readout_mode": null,
        "default_exposure": 240.0, "twilight_level": 1, "minutes_offset": 15,
        "maximum_humidity": 85.0, "dither_every": 3,
        "moon_avoidance_enabled": true, "moon_avoidance_separation": 120.0,
        "moon_avoidance_width": 10, "moon_relax_scale": 2.0,
        "moon_relax_min_altitude": -10.0, "moon_relax_max_altitude": 10.0,
        "moon_down_enabled": true
    })
}

/// Smart exposure order reads and saves like the other project
/// settings, and a misspelt setting is refused by name.
#[tokio::test]
async fn a_project_saves_smart_exposure_order_and_refuses_unknown_settings() {
    let (_dir, path, app) = rig();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO project (Id, profileId, name, state, priority, createdate,
                minimumtime, minimumaltitude, usecustomhorizon, horizonoffset,
                meridianwindow, filterswitchfrequency, ditherevery, enablegrader,
                smartexposureorder, guid)
             VALUES (1, 'p', 'Veil', 1, 1, 0, 30, 0, 0, 0, 0, 0, 0, 1, 0, 'veil');",
        )
        .unwrap();
    let read = |body: &Value| body["data"]["smart_exposure_order"].clone();
    let (status, body) = send(&app, "GET", "/api/db/rig/projects/1/scheduler", Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(read(&body), json!(false));

    let (status, body) = send(
        &app,
        "PUT",
        "/api/db/rig/projects/1",
        json!({ "smart_exposure_order": true }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let (_, body) = send(&app, "GET", "/api/db/rig/projects/1/scheduler", Value::Null).await;
    assert_eq!(read(&body), json!(true));
    let flags = psf_guard_catalog::routes::scheduler::project_scheduling_flags(
        &rusqlite::Connection::open(&path).unwrap(),
    );
    assert_eq!(flags.unwrap().get(&ProjectId(1)), Some(&(0, true)));

    let request = Request::builder()
        .method("PUT")
        .uri("/api/db/rig/projects/1")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "smart_exposure_order": false, "smart_exposure": true }).to_string(),
        ))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert!(response.status().is_client_error());
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("unknown field `smart_exposure`"), "{text}");
    // Nothing changed.
    let (_, body) = send(&app, "GET", "/api/db/rig/projects/1/scheduler", Value::Null).await;
    assert_eq!(read(&body), json!(true));
}

#[tokio::test]
async fn a_template_lists_for_every_profile_and_saves_its_moon_settings() {
    let (_dir, path, app) = rig();
    let (status, body) = send(&app, "GET", "/api/db/rig/exposure-templates", Value::Null).await;
    assert_eq!(status, 200, "{body}");
    let names: Vec<_> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|template| template["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["Ha 300", "OIII"]);

    let (status, body) = send(&app, "PUT", "/api/db/rig/exposure-templates/1", edit()).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["name"], "Ha 300 dark sky");
    assert_eq!(body["data"]["moon_avoidance_separation"], 120.0);
    assert_eq!(body["data"]["filter_name"], "Ha");

    let row: String = rusqlite::Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT json_array(name, gain, bin, readoutmode, defaultexposure, twilightlevel,
                    maximumhumidity, moonavoidanceenabled, moonavoidancewidth,
                    moonrelaxscale, moonrelaxminaltitude, moondownenabled,
                    ditherevery, minutesOffset, filtername)
             FROM exposuretemplate WHERE Id = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&row).unwrap(),
        json!([
            "Ha 300 dark sky",
            139,
            2,
            -1,
            240.0,
            1,
            85.0,
            1,
            10,
            2.0,
            -10.0,
            1,
            3,
            15,
            "Ha"
        ])
    );
}

#[tokio::test]
async fn a_template_edit_is_refused_out_of_range() {
    let (_dir, _path, app) = rig();
    let mut bad = edit();
    bad["moon_relax_min_altitude"] = json!(20.0);
    let (status, body) = send(&app, "PUT", "/api/db/rig/exposure-templates/1", bad).await;
    assert_eq!(status, 400, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("lower Moon altitude below the upper one"),
        "{body}"
    );

    let mut filter = edit();
    filter["filter_name"] = json!("OIII");
    let (status, _) = send(&app, "PUT", "/api/db/rig/exposure-templates/1", filter).await;
    assert_eq!(status, 422, "the filter is not editable");

    let (status, _) = send(&app, "PUT", "/api/db/rig/exposure-templates/9", edit()).await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn moon_values_count_only_with_avoidance_on() {
    let (_dir, path, app) = rig();
    let mut off = edit();
    off["moon_avoidance_enabled"] = json!(false);
    off["moon_relax_min_altitude"] = json!(20.0);
    let (status, body) = send(&app, "PUT", "/api/db/rig/exposure-templates/1", off).await;
    assert_eq!(status, 200, "{body}");
    let stored: f64 = rusqlite::Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT moonrelaxminaltitude FROM exposuretemplate WHERE Id = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        stored, 20.0,
        "values Target Scheduler ignores are kept as sent"
    );
}

#[tokio::test]
async fn an_older_schema_lists_templates_and_refuses_only_settings_it_cannot_store() {
    let (_dir, path, app) = rig();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("ALTER TABLE exposuretemplate DROP COLUMN minutesOffset")
        .unwrap();
    let (status, body) = send(&app, "GET", "/api/db/rig/exposure-templates", Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"][0]["minutes_offset"], 0);

    let (status, body) = send(&app, "PUT", "/api/db/rig/exposure-templates/1", edit()).await;
    assert_eq!(status, 400);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("no twilight offset setting"),
        "{body}"
    );

    let mut plain = edit();
    plain["minutes_offset"] = json!(0);
    let (status, body) = send(&app, "PUT", "/api/db/rig/exposure-templates/1", plain).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["gain"], 139);
}

#[tokio::test]
async fn deletes_an_unused_template_and_refuses_one_a_plan_uses() {
    let (_dir, path, app) = rig();
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "INSERT INTO project (Id, profileId, name, state, guid) VALUES (1, 'p', 'M31', 1, 'pg');
         INSERT INTO target (Id, name, active, epochcode, projectid, guid) VALUES (10, 'M31', 1, 0, 1, 'tg');
         INSERT INTO exposureplan (Id, profileId, exposure, desired, acquired, accepted, targetid, exposureTemplateId, guid)
           VALUES (100, 'p', 300, 10, 0, 0, 10, 1, 'eg');
         UPDATE exposuretemplate SET guid = '33333333-3333-4333-8333-333333333333' WHERE Id = 2;",
    )
    .unwrap();

    let (status, body) = send(
        &app,
        "DELETE",
        "/api/db/rig/exposure-templates/1",
        Value::Null,
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(
        body["error"],
        "Ha 300 is used by 1 exposure plan; change or delete that plan first"
    );

    let (status, body) = send(
        &app,
        "DELETE",
        "/api/db/rig/exposure-templates/2",
        Value::Null,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["data"],
        json!({ "id": 2, "name": "OIII", "synced": true })
    );
    let recorded: String = conn
        .query_row(
            "SELECT template_guid FROM psf_guard_removed_template",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(recorded, "33333333-3333-4333-8333-333333333333");

    let (status, _) = send(
        &app,
        "DELETE",
        "/api/db/rig/exposure-templates/2",
        Value::Null,
    )
    .await;
    assert_eq!(status, 404);
    let (_, body) = send(&app, "GET", "/api/db/rig/exposure-templates", Value::Null).await;
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    // Its GUID is not a UUID: no sync can match it elsewhere.
    assert_eq!(body["data"][0]["syncable"], false);
}
