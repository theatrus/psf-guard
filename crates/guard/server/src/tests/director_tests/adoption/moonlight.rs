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

    let project_id = project(&a, "Sample", 25.0, 400, 0);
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
    let before = tonight(&a).await;
    assert_eq!(before["filters"].as_array().unwrap().len(), 1, "{before}");
    assert_eq!(before["filters"][0]["filter_name"], "Ha");
    assert!(before["filters"][0]["response"].is_null(), "{before}");

    let scan = |rename: bool| {
        let context = a.f.state.databases.read().unwrap()[&DatabaseId::from("rig")].clone();
        let mut store = context.spatial_metrics.write().unwrap();
        for (id, name, variance) in &noise {
            let entry = json!({
                "image_id": id, "filename": if rename { format!("old-{name}") } else { name.clone() },
                "star_count": 100, "avg_hfr": 2.0, "bg_cell_spread": 0.0, "bg_cell_max_dev": 0.0,
                "median_adu": 500.0, "sky_noise_adu": variance.sqrt(), "computed_at": 1 + i64::from(!rename),
            });
            store
                .metrics
                .insert(ImageId(*id), serde_json::from_value(entry).unwrap());
        }
    };
    scan(true);
    assert!(tonight(&a).await["filters"][0]["response"].is_null());
    scan(false);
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
