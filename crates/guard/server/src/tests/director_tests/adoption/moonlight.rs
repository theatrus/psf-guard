use super::activation::{activated, Activated};
use super::night_plans::{place, project};
use super::*;
use psf_guard_director_core::{
    moon::light::MoonlitSky,
    visibility::{IcrsPosition, Site},
};
use psf_stacking::ids::{DatabaseId, ImageId};

/// 2026-09-26 19:00 UTC, before the full Moon's night in Los Angeles.
const START_MS: u64 = 1_790_449_200_000;

async fn tonight(a: &Activated) -> Value {
    let (status, answer) = call(
        &a.f.app,
        "POST",
        &format!("/rigs/{}/moonlight", a.rig),
        json!({"position": {"ra_degrees": 38.2, "dec_degrees": 61.45}, "start_ms": START_MS}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer["data"].clone()
}

/// Two months of H-alpha and luminance frames through both halves of the
/// month, each with the noise a full scan would measure: a third more for
/// every dark sky's worth of moonlight.
fn take_frames(a: &Activated) -> Vec<(i32, String, f64)> {
    let project_id = project(a, "Sample", 25.0, 400, 0);
    let target: i64 =
        a.db.query_row(
            "SELECT Id FROM target WHERE projectid = ?1",
            [project_id],
            |row| row.get(0),
        )
        .unwrap();
    let site = Site {
        latitude_degrees: 34.2,
        longitude_degrees: -118.3,
        elevation_meters: 400.0,
    };
    let position = IcrsPosition {
        ra_degrees: 38.2,
        dec_degrees: 61.45,
    };
    // Two months from 2026-07-25, a frame every 20 minutes of the night.
    let mut noise = Vec::new();
    for n in 0..60 * 72_i64 {
        let start = 1_784_937_600 + n * 1200;
        let sky = MoonlitSky::at(site, position, (start as u64 + 150) * 1000).unwrap();
        let (Some(moonlight), Some(_)) = (sky.moonlight(), sky.dark_sky()) else {
            continue;
        };
        let name = format!("frame-{n}.fits");
        a.db.execute(
            "INSERT INTO acquiredimage (projectId, targetId, acquireddate, filtername, gradingStatus, metadata, exposureId, profileId)
             VALUES (?1, ?2, ?3, ?4, 1, ?5, 1, 'profile-a')",
            rusqlite::params![project_id, target, start, if n % 3 == 0 { "L" } else { "Ha" },
                json!({"FileName": name, "ExposureDuration": 300.0, "Gain": 100, "Offset": 30, "Binning": "1x1"}).to_string()],
        )
        .unwrap();
        let id = i32::try_from(a.db.last_insert_rowid()).unwrap();
        noise.push((id, name, 30.0 + 9.0 * moonlight));
    }
    noise
}

/// Save a scan of `noise`; `rename` measures other files than the rig has.
fn scan(a: &Activated, noise: &[(i32, String, f64)], rename: bool) {
    let context = a.f.state.databases.read().unwrap()[&DatabaseId::from("rig")].clone();
    let mut store = context.spatial_metrics.write().unwrap();
    for (id, name, variance) in noise {
        let entry = json!({
            "image_id": id, "filename": if rename { format!("old-{name}") } else { name.clone() },
            "star_count": 100, "avg_hfr": 2.0, "bg_cell_spread": 0.0, "bg_cell_max_dev": 0.0,
            "median_adu": 500.0, "sky_noise_adu": variance.sqrt(), "computed_at": 1 + i64::from(!rename),
        });
        store
            .metrics
            .insert(ImageId(*id), serde_json::from_value(entry).unwrap());
    }
}

/// The rig's scanned frames say what moonlight costs its H-alpha filter,
/// on the same time steps as the altitude chart. Frames the scan has not
/// reached, or measured from another file, say nothing.
#[tokio::test]
async fn a_rigs_scanned_frames_say_what_moonlight_costs() {
    let a = activated().await;
    let path = format!("/rigs/{}/moonlight", a.rig);
    let ask = json!({"position": {"ra_degrees": 38.2, "dec_degrees": 61.45}});
    let (status, unplaced) = call(&a.f.app, "POST", &path, ask, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{unplaced}");
    place(&a).await;
    let bad = json!({"position": {"ra_degrees": 38.2, "dec_degrees": 91.0}});
    let (status, _) = call(&a.f.app, "POST", &path, bad, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let noise = take_frames(&a);
    let before = tonight(&a).await;
    assert_eq!(before["filters"].as_array().unwrap().len(), 1, "{before}");
    assert_eq!(before["filters"][0]["filter_name"], "Ha");
    assert!(before["filters"][0]["response"].is_null(), "{before}");

    scan(&a, &noise, true);
    assert!(tonight(&a).await["filters"][0]["response"].is_null());
    scan(&a, &noise, false);
    let after = tonight(&a).await;
    let ha = &after["filters"][0];
    assert_eq!(ha["basis"], json!({"kind": "measured"}), "{ha}");
    let moonlight = ha["response"]["moonlight"].as_f64().unwrap();
    assert!((moonlight - 0.3).abs() < 0.02, "{moonlight}");
    assert!(
        ha["penalties"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_f64)
            .any(|penalty| penalty > 2.0),
        "{ha}"
    );

    // The strip is drawn under the chart's own samples.
    let (_, chart) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/feasibility", a.project),
        json!({"nights": 1, "start_ms": START_MS}),
        None,
    )
    .await;
    let samples = chart["data"]["rigs"][0]["curve"]["samples"]
        .as_array()
        .unwrap();
    assert_eq!(samples[0]["t_ms"], after["start_ms"]);
    assert_eq!(
        samples[1]["t_ms"].as_u64().unwrap() - samples[0]["t_ms"].as_u64().unwrap(),
        after["step_ms"].as_u64().unwrap()
    );
}

/// A template's moonlight limit reaches the rig's program with the rig's own
/// measurement, and only for a plugin that applies it. Any other is told to
/// update, and a rig without a limit keeps the program it had.
#[tokio::test]
async fn a_moonlight_limit_goes_only_to_a_plugin_that_applies_it() {
    let a = activated().await;
    place(&a).await;
    let noise = take_frames(&a);
    scan(&a, &noise, false);
    let service = a.f.state.director.as_ref().unwrap().clone();
    let instance = service.instance_id;
    let program: Value = serde_json::from_str(include_str!(
        "../../../../../../../crates/director/core/tests/fixtures/execution-program.json"
    ))
    .unwrap();
    let mut configuration = program["configuration"].clone();
    configuration["rig_id"] = json!(a.rig.to_string());
    configuration["filters"][0]["id"] = json!("filter-2");
    configuration["gain"] = json!({"support":"range","minimum":0,"maximum":700});
    configuration["offset"] = json!({"support":"range","minimum":0,"maximum":200});
    let report = json!({
        "coordinator_instance_id": instance, "catalog_id": a.rig, "configuration": configuration,
        "filter_names": {"filter-2":"Ha"}, "camera_defaults": {"gain": 100, "offset": 30},
        "optics": {"sensor_width_px": 6248, "sensor_height_px": 4176, "pixel_size_um": 3.76, "focal_length_mm": 250.0, "aperture_mm": 51.0, "rotation": {"mode":"rotator"}},
        "site": {"latitude_degrees": 34.2, "longitude_degrees": -118.3, "elevation_meters": 400.0},
        "horizon": null, "limits": null, "reported_at_ms": 1_700_000_000_000u64,
    });
    let path = format!("/rigs/{}/equipment", a.rig);
    let (status, reported) = call(&a.f.app, "PUT", &path, report, None).await;
    assert_eq!(status, StatusCode::OK, "{reported}");
    let pull = async |capabilities: &str| {
        let uri = format!(
            "/api/director/v1/rigs/{}/program?coordinator_instance_id={instance}&catalog_id={}",
            a.rig, a.rig
        );
        let request = Request::builder()
            .uri(uri)
            .header("x-psf-guard-plugin-capabilities", capabilities)
            .body(Body::empty())
            .unwrap();
        let response = a.f.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1_000_000).await.unwrap();
        (status, serde_json::from_slice::<Value>(&bytes).unwrap())
    };
    let activate = async || {
        let path = format!("/projects/{}/activation", a.project);
        let (status, preview) = call(
            &a.f.app,
            "POST",
            &format!("{path}/preview"),
            json!({}),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        let digest = json!({"preview_digest": preview["data"]["preview_digest"]});
        let (status, applied) =
            call(&a.f.app, "POST", &format!("{path}/apply"), digest, None).await;
        assert_eq!(status, StatusCode::OK, "{applied}");
    };
    activate().await;
    let (status, unlimited) = pull("").await;
    assert_eq!(status, StatusCode::OK, "{unlimited}");
    let recipe = &unlimited["data"]["program"]["recipes"][0];
    assert!(recipe.get("moonlight").is_none(), "{unlimited}");

    let estimate = async || {
        let (status, view) = call(
            &a.f.app,
            "POST",
            &format!("/projects/{}/feasibility", a.project),
            json!({"start_ms": START_MS}),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{view}");
        let night = &view["data"]["rigs"][0]["nights"][0]["targets"][0];
        night["hours_up_moon_allowed"].as_f64().unwrap()
    };
    let blocked = async || {
        let ask = json!({"rigs": [a.rig], "nights": 1, "start_ms": START_MS});
        let (status, plans) = call(&a.f.app, "POST", "/night-plans", ask, None).await;
        assert_eq!(status, StatusCode::OK, "{plans}");
        let night = &plans["data"]["rigs"][0]["nights"][0];
        night["targets"][0]["hours_moon_blocked"].as_f64().unwrap()
    };
    let whole = estimate().await;

    {
        let mut store = service.writer.lock().unwrap();
        let director = psf_guard_director_meta::profile::RigMode::Director;
        store.default_rig_mode(a.rig, director, 1).unwrap();
        let mut plan = store.plan_draft(a.project).unwrap().unwrap();
        for contribution in &mut plan.contributions {
            contribution.template.moonlight_limit = Some(3.0);
        }
        let revision = plan.revision;
        store.save_plan_draft(&plan, revision).unwrap();
    }
    activate().await;

    // Before a measurement the limit cannot be counted.
    assert_eq!(estimate().await, whole);
    assert_eq!(blocked().await, 0.0);

    // The pull starts the first measurement, which the program then carries.
    pull("director_moonlight_v1").await;
    let mut measured = None;
    for _ in 0..200 {
        measured = service.writer.lock().unwrap().rig_moonlight(a.rig).unwrap();
        if measured.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let measured = measured.expect("the rig was not measured");
    let limited = estimate().await;
    assert!(limited < whole - 1.0, "{limited} of {whole}");
    let blocked = blocked().await;
    assert!((blocked - (whole - limited)).abs() < 0.2, "{blocked}");
    let (status, refused) = pull("").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("Update the Director plugin"),
        "{refused}"
    );
    let (status, limited) = pull("director_moonlight_v1").await;
    assert_eq!(status, StatusCode::OK, "{limited}");
    let rule = &limited["data"]["program"]["recipes"][0]["moonlight"];
    assert_eq!(rule["limit"], json!(3.0), "{limited}");
    assert_eq!(
        rule["response"]["moonlight"].as_f64().unwrap(),
        measured.response("Ha").unwrap().moonlight
    );
    assert_ne!(limited["data"]["revision"], unlimited["data"]["revision"]);
}

/// The hours a plan's accepted frames are worth under a dark sky: what each
/// frame's own moment cost, by the rig's own measurement. Rejected and
/// broadband frames do not count, and progress itself stays as it was.
#[tokio::test]
async fn accepted_frames_are_worth_fewer_hours_in_moonlight() {
    let a = activated().await;
    place(&a).await;
    let activation = format!("/projects/{}/activation", a.project);
    let preview = format!("{activation}/preview");
    let (_, preview) = call(&a.f.app, "POST", &preview, json!({}), None).await;
    let digest = json!({"preview_digest": preview["data"]["preview_digest"]});
    let apply = format!("{activation}/apply");
    let (status, applied) = call(&a.f.app, "POST", &apply, digest, None).await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    let path = format!("/projects/{}/plan/dark-hours", a.project);
    let hours = async || {
        let (status, view) = call(&a.f.app, "GET", &path, Value::Null, None).await;
        assert_eq!(status, StatusCode::OK, "{view}");
        assert_eq!(view["data"]["rigs"][0]["rig_id"], a.rig.to_string());
        view["data"]["rigs"][0]["objectives"].clone()
    };
    assert_eq!(hours().await, json!([]));

    let noise = take_frames(&a);
    let (project, target, plan): (i64, i64, i64) =
        a.db.query_row(
            "SELECT t.projectid, t.Id, e.Id FROM exposureplan e JOIN target t ON t.Id = e.targetid
             WHERE e.guid IS NOT NULL ORDER BY e.Id LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    a.db.execute(
        "UPDATE acquiredimage SET projectId = ?1, targetId = ?2, exposureId = ?3",
        [project, target, plan],
    )
    .unwrap();
    // The newest frames are rejected.
    a.db.execute(
        "UPDATE acquiredimage SET gradingStatus = 2 WHERE Id > (SELECT max(Id) - 50 FROM acquiredimage)",
        [],
    )
    .unwrap();
    assert_eq!(hours().await, json!([]), "nothing is measured yet");
    scan(&a, &noise, false);
    let found = hours().await;
    assert_eq!(found.as_array().unwrap().len(), 1, "{found}");
    assert_eq!(found[0]["objective_id"], a.objective.to_string());
    assert_eq!(found[0]["frames_left_out"], 0);
    let response =
        serde_json::from_value::<psf_guard_director_core::moon::light::MoonlightResponse>(
            tonight(&a).await["filters"][0]["response"].clone(),
        )
        .unwrap();
    let site = Site {
        latitude_degrees: 34.2,
        longitude_degrees: -118.3,
        elevation_meters: 400.0,
    };
    let (ra_hours, dec_degrees): (f64, f64) =
        a.db.query_row(
            "SELECT ra, dec FROM target WHERE Id = ?1",
            [target],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let position = IcrsPosition {
        ra_degrees: ra_hours * 15.0,
        dec_degrees,
    };
    let mut frames =
        a.db.prepare(
            "SELECT acquireddate FROM acquiredimage WHERE gradingStatus = 1 AND filtername = 'Ha'",
        )
        .unwrap();
    let (mut accepted, mut dark) = (0.0, 0.0);
    for start in frames.query_map([], |row| row.get::<_, i64>(0)).unwrap() {
        let sky = MoonlitSky::at(site, position, (start.unwrap() as u64 + 150) * 1000).unwrap();
        accepted += 300.0 / 3600.0;
        dark += 300.0 / 3600.0 / response.penalty(&sky).unwrap_or(1.0);
    }
    let close = |field: &str, expected: f64| {
        let found = found[0][field].as_f64().unwrap();
        assert!(
            (found - expected).abs() < 1e-3,
            "{field}: {found}, {expected}"
        );
    };
    close("accepted_hours", accepted);
    close("dark_equivalent_hours", dark);
    assert!(dark < 0.95 * accepted, "{dark} of {accepted}");
}
