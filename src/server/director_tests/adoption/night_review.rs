use super::activation::activated;
use super::night_plans::{place, project};
use super::*;

/// Seconds since the epoch of a UTC time.
fn at(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .unwrap()
        .timestamp()
}

/// A night planned before it begins keeps its forecast. Afterwards its
/// review puts the forecast beside the frames captured, by target and
/// filter and by grade, and measures the time between exposures; a long
/// break is a pause, not part of that time, and a frame without a start
/// time is counted but left out of it.
#[tokio::test]
async fn a_nights_review_puts_its_saved_forecast_beside_what_was_captured() {
    let a = activated().await;
    place(&a).await;
    let project_id = project(&a, "Sample", 25.0, 400, 0);
    let (target_id, plan_id): (i64, i64) = a
        .db
        .query_row(
            "SELECT t.Id, e.Id FROM target t JOIN exposureplan e ON e.targetid = t.Id WHERE t.projectid = ?1",
            [project_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let review = |date: &'static str| {
        let app = a.f.app.clone();
        let rig = a.rig;
        async move {
            let (status, review) = call(
                &app,
                "GET",
                &format!("/rigs/{rig}/night-review/{date}"),
                Value::Null,
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{review}");
            review["data"].clone()
        }
    };
    // Nothing was planned for this night ahead of it.
    let unplanned = review("2027-09-24").await;
    assert!(unplanned["forecast"].is_null(), "{unplanned}");
    assert_eq!(unplanned["rows"], json!([]));

    // A night that has ended saves no forecast; one still to come does.
    for first_night in ["2026-09-24", "2027-09-24"] {
        let (status, planned) = call(
            &a.f.app,
            "POST",
            "/night-plans",
            json!({"nights": 1, "schedule_nights": 1, "first_night": first_night}),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{planned}");
    }
    assert!(review("2026-09-24").await["forecast"].is_null());
    let planned = review("2027-09-24").await;
    let forecast = &planned["forecast"];
    assert_eq!(forecast["date"], "2027-09-24");
    assert_eq!(forecast["timing"]["download_seconds"], 15.0);
    let rows = forecast["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{forecast}");
    assert_eq!(rows[0]["filter"], "Ha");
    assert_eq!(rows[0]["project_id"], project_id);
    let planned_frames = rows[0]["frames"].as_u64().unwrap();
    assert!(planned_frames > 0);

    let frame = |start: Option<&str>, saved: &str, filter: &str, grade: i64| {
        let metadata = match start {
            Some(start) => json!({"ExposureStartTime": start, "ExposureDuration": 300.0}),
            None => json!({}),
        };
        a.db.execute(
            "INSERT INTO acquiredimage (projectId, targetId, acquireddate, filtername, gradingStatus, metadata, exposureId, profileId)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'profile-a')",
            rusqlite::params![project_id, target_id, at(saved), filter, grade, metadata.to_string(), plan_id],
        )
        .unwrap();
    };
    // Three H-alpha frames 30 s apart: accepted, rejected and not graded.
    frame(
        Some("2027-09-25T05:00:00Z"),
        "2027-09-25T05:05:05Z",
        "Ha",
        1,
    );
    frame(
        Some("2027-09-25T05:05:30Z"),
        "2027-09-25T05:10:35Z",
        "Ha",
        2,
    );
    frame(
        Some("2027-09-25T05:11:00Z"),
        "2027-09-25T05:16:05Z",
        "Ha",
        0,
    );
    // One without a start time.
    frame(None, "2027-09-25T05:30:00Z", "Ha", 1);
    // After a 44-minute break, a filter the forecast did not plan.
    frame(
        Some("2027-09-25T06:00:00Z"),
        "2027-09-25T06:05:05Z",
        "OIII",
        1,
    );
    // The next night's frame belongs to the next night.
    frame(
        Some("2027-09-26T05:00:00Z"),
        "2027-09-26T05:05:05Z",
        "Ha",
        1,
    );

    let night = review("2027-09-24").await;
    let rows = night["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{night}");
    let ha = rows.iter().find(|row| row["filter"] == "Ha").unwrap();
    assert_eq!(ha["planned_frames"], planned_frames);
    assert_eq!(ha["captured"], 4);
    assert_eq!(ha["accepted"], 2);
    assert_eq!(ha["rejected"], 1);
    assert_eq!(ha["pending"], 1);
    // The frame without metadata has no exposure length to add.
    assert_eq!(ha["captured_seconds"], 900.0);
    let oiii = rows.iter().find(|row| row["filter"] == "OIII").unwrap();
    assert_eq!(oiii["planned_frames"], 0);
    assert_eq!(oiii["captured"], 1);
    assert_eq!(night["totals"]["captured"], 5);

    let between = &night["between"];
    assert_eq!(between["count"], 2);
    assert_eq!(between["total_seconds"], 60.0);
    assert_eq!(between["median_seconds"], 30.0);
    assert_eq!(between["longest_seconds"], 30.0);
    assert_eq!(between["frames_without_start"], 1);
    let pauses = night["pauses"].as_array().unwrap();
    assert_eq!(pauses.len(), 1);
    assert_eq!(pauses[0]["start_ms"], at("2027-09-25T05:16:00Z") * 1000);
    assert_eq!(pauses[0]["end_ms"], at("2027-09-25T06:00:00Z") * 1000);
    // A Target Scheduler rig reports no steps, so nothing is explained.
    assert_eq!(night["runtime"], "target_scheduler");
    assert!(night["steps"].is_null());
    assert!(between["unexplained_seconds"].is_null());
    // The review reads the rig's database and writes nothing to it.
    let count: i64 =
        a.db.query_row("SELECT COUNT(*) FROM acquiredimage", [], |row| row.get(0))
            .unwrap();
    assert_eq!(count, 6);

    let (status, _) = call(
        &a.f.app,
        "GET",
        &format!("/rigs/{}/night-review/2027-13-01", a.rig),
        Value::Null,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &a.f.app,
        "GET",
        &format!("/rigs/{}/night-review/2027-09-24", Uuid::new_v4()),
        Value::Null,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
