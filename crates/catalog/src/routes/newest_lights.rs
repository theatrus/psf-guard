//! A catalog's newest light frame and the frames of its night, for the rig
//! cards on **Rigs › Live**.
//!
//! The numbers come from each frame's Target Scheduler metadata, which
//! N.I.N.A. writes at capture and PSF Guard's quality scan may complete.
//! Nothing here is measured from pixels.

use crate::organized::RouteCatalog;
use axum::Json;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

/// The longest night the trend covers, before the newest frame.
const NIGHT_HOURS: i64 = 16;

/// A gap between two frames this long ends the night: the frames before it
/// belong to an earlier night.
const NIGHT_GAP_SECONDS: i64 = 6 * 3600;

/// At most this many frames are returned for the trend.
const NIGHT_FRAMES: usize = 500;

/// Values read from one frame's metadata. Each is `None` when the frame
/// does not record it.
#[derive(Debug, Default, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct FrameNumbers {
    pub hfr: Option<f64>,
    pub stars: Option<f64>,
    /// Total guiding RMS in arcseconds, as N.I.N.A. records it.
    pub guiding_rms_arcsec: Option<f64>,
    /// Total guiding RMS in guide-camera pixels, for frames that record no
    /// value in arcseconds.
    pub guiding_rms_pixels: Option<f64>,
    pub camera_temp_c: Option<f64>,
    pub camera_target_temp_c: Option<f64>,
    /// Airmass at the start of the exposure.
    pub airmass: Option<f64>,
    pub pier_side: Option<String>,
}

/// The catalog's newest light frame.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct NewestLight {
    pub id: i32,
    /// When the exposure started, from the catalog's capture date.
    pub captured_at_ms: i64,
    /// When the server received the file, for a frame a plugin uploaded.
    /// `None` for frames PSF Guard did not receive itself.
    pub received_at_ms: Option<i64>,
    pub project_id: psf_stacking::ids::ProjectId,
    pub target_id: psf_stacking::ids::TargetId,
    pub target_name: Option<String>,
    pub project_name: Option<String>,
    pub filter_name: String,
    pub exposure_seconds: Option<f64>,
    #[ts(type = "'pending' | 'accepted' | 'rejected'")]
    pub grading_status: &'static str,
    pub numbers: FrameNumbers,
}

/// One frame of the night, for the trend chart.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct NightFrame {
    pub id: i32,
    pub captured_at_ms: i64,
    pub filter_name: String,
    #[ts(type = "'pending' | 'accepted' | 'rejected'")]
    pub grading_status: &'static str,
    pub hfr: Option<f64>,
    pub stars: Option<f64>,
    pub guiding_rms_arcsec: Option<f64>,
    pub guiding_rms_pixels: Option<f64>,
}

/// A catalog's newest light and the frames captured in the same night,
/// oldest first. Both are empty for a catalog with no lights.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct NewestLights {
    pub newest: Option<NewestLight>,
    pub night: Vec<NightFrame>,
}

/// `GET /api/db/{db}/images/newest`: the newest light and its night.
pub async fn get_newest_lights(
    ctx: RouteCatalog,
) -> Result<Json<ApiResponse<NewestLights>>, AppError> {
    let conn = ctx.catalog().db();
    let conn = conn.lock().map_err(AppError::db)?;
    let lights = newest_lights(&conn).map_err(AppError::db)?;
    Ok(Json(ApiResponse::success(lights)))
}

fn grade_name(status: i32) -> &'static str {
    match status {
        1 => "accepted",
        2 => "rejected",
        _ => "pending",
    }
}

/// The value under the first of `keys` the object has, compared without
/// regard to case.
fn field<'a>(metadata: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    let object = metadata.as_object()?;
    keys.iter().find_map(|wanted| {
        object
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(wanted))
            .map(|(_, value)| value)
    })
}

/// A finite number, written as a number or as text.
fn number(metadata: &Value, keys: &[&str]) -> Option<f64> {
    let value = match field(metadata, keys)? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }?;
    value.is_finite().then_some(value)
}

fn text(metadata: &Value, keys: &[&str]) -> Option<String> {
    match field(metadata, keys)? {
        Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
        _ => None,
    }
}

/// The numbers one frame's metadata records. N.I.N.A. writes zero for a
/// guiding RMS when no guider ran, and `NaN` or nothing for a measurement
/// it did not make; neither is a measurement, so both read as `None`.
pub(crate) fn frame_numbers(metadata: &str) -> FrameNumbers {
    let metadata: Value = serde_json::from_str(metadata).unwrap_or(Value::Null);
    let positive = |keys: &[&str]| number(&metadata, keys).filter(|value| *value > 0.0);
    FrameNumbers {
        hfr: positive(&["HFR"]),
        stars: number(&metadata, &["DetectedStars"]).filter(|value| *value >= 0.0),
        guiding_rms_arcsec: positive(&["GuidingRMSArcSec"]),
        guiding_rms_pixels: positive(&["GuidingRMS"]),
        camera_temp_c: number(&metadata, &["CameraTemp"]),
        camera_target_temp_c: number(&metadata, &["CameraTargetTemp"]),
        airmass: number(&metadata, &["Airmass"]).filter(|value| *value >= 1.0),
        pier_side: text(&metadata, &["PierSide"]),
    }
}

struct Row {
    id: i32,
    captured_at: i64,
    filter_name: String,
    grading_status: i32,
    metadata: String,
    project_id: psf_stacking::ids::ProjectId,
    target_id: psf_stacking::ids::TargetId,
    target_name: Option<String>,
    project_name: Option<String>,
}

/// Read the newest light and the frames of its night. The night is every
/// frame in the [`NIGHT_HOURS`] before the newest, cut at the latest gap of
/// [`NIGHT_GAP_SECONDS`] or more.
pub(crate) fn newest_lights(conn: &Connection) -> rusqlite::Result<NewestLights> {
    let Some(newest_at) = conn
        .query_row("SELECT MAX(acquireddate) FROM acquiredimage", [], |row| {
            row.get::<_, Option<i64>>(0)
        })
        .optional()?
        .flatten()
    else {
        return Ok(NewestLights {
            newest: None,
            night: Vec::new(),
        });
    };
    let mut statement = conn.prepare(
        "SELECT ai.Id, ai.acquireddate, ai.filtername, ai.gradingStatus, ai.metadata,
                ai.projectId, ai.targetId, t.name, p.name
         FROM acquiredimage ai
         LEFT JOIN target t ON t.Id = ai.targetId
         LEFT JOIN project p ON p.Id = ai.projectId
         WHERE ai.acquireddate >= ?1
         ORDER BY ai.acquireddate DESC, ai.Id DESC
         LIMIT ?2",
    )?;
    let rows = statement
        .query_map(
            rusqlite::params![newest_at - NIGHT_HOURS * 3600, NIGHT_FRAMES as i64],
            |row| {
                Ok(Row {
                    id: row.get(0)?,
                    captured_at: row.get(1)?,
                    filter_name: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    grading_status: row.get::<_, Option<i32>>(3)?.unwrap_or(0),
                    metadata: row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    project_id: row
                        .get::<_, Option<psf_stacking::ids::ProjectId>>(5)?
                        .unwrap_or_default(),
                    target_id: row
                        .get::<_, Option<psf_stacking::ids::TargetId>>(6)?
                        .unwrap_or_default(),
                    target_name: row.get(7)?,
                    project_name: row.get(8)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    // Newest first: keep frames until the first long gap.
    let mut night = Vec::with_capacity(rows.len());
    let mut later = None;
    for row in &rows {
        if later.is_some_and(|later: i64| later - row.captured_at >= NIGHT_GAP_SECONDS) {
            break;
        }
        later = Some(row.captured_at);
        let numbers = frame_numbers(&row.metadata);
        night.push(NightFrame {
            id: row.id,
            captured_at_ms: row.captured_at * 1000,
            filter_name: row.filter_name.clone(),
            grading_status: grade_name(row.grading_status),
            hfr: numbers.hfr,
            stars: numbers.stars,
            guiding_rms_arcsec: numbers.guiding_rms_arcsec,
            guiding_rms_pixels: numbers.guiding_rms_pixels,
        });
    }
    night.reverse();

    let newest = match rows.into_iter().next() {
        Some(row) => {
            let metadata: Value = serde_json::from_str(&row.metadata).unwrap_or(Value::Null);
            Some(NewestLight {
                id: row.id,
                captured_at_ms: row.captured_at * 1000,
                received_at_ms: received_at(conn, row.id)?,
                project_id: row.project_id,
                target_id: row.target_id,
                target_name: row.target_name,
                project_name: row.project_name,
                filter_name: row.filter_name,
                exposure_seconds: number(&metadata, &["ExposureDuration", "ExposureTime"])
                    .filter(|seconds| *seconds > 0.0),
                grading_status: grade_name(row.grading_status),
                numbers: frame_numbers(&row.metadata),
            })
        }
        None => None,
    };
    Ok(NewestLights { newest, night })
}

/// When a plugin's upload of the frame reached the server, if one did.
fn received_at(conn: &Connection, id: i32) -> rusqlite::Result<Option<i64>> {
    if !psf_stacking::ts_schema::table_exists(conn, "psf_guard_remote_image_file") {
        return Ok(None);
    }
    let seconds = conn
        .query_row(
            "SELECT updated_at FROM psf_guard_remote_image_file WHERE acquiredimage_id = ?1",
            [id],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;
    Ok(seconds.map(|seconds| seconds * 1000))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE project (Id INTEGER PRIMARY KEY, name TEXT);
             CREATE TABLE target (Id INTEGER PRIMARY KEY, name TEXT, projectid INTEGER);
             CREATE TABLE acquiredimage (Id INTEGER PRIMARY KEY, projectId INTEGER,
                 targetId INTEGER, acquireddate INTEGER, filtername TEXT,
                 gradingStatus INTEGER, metadata TEXT);
             INSERT INTO project VALUES (1, 'Test project');
             INSERT INTO target VALUES (1, 'Test target', 1);",
        )
        .unwrap();
        conn
    }

    fn add(conn: &Connection, id: i32, at: i64, metadata: &str) {
        conn.execute(
            "INSERT INTO acquiredimage VALUES (?1, 1, 1, ?2, 'Ha', 1, ?3)",
            rusqlite::params![id, at, metadata],
        )
        .unwrap();
    }

    #[test]
    fn an_empty_catalog_has_no_newest_light() {
        let lights = newest_lights(&catalog()).unwrap();
        assert!(lights.newest.is_none());
        assert!(lights.night.is_empty());
    }

    #[test]
    fn the_night_stops_at_a_long_gap_and_runs_oldest_first() {
        let conn = catalog();
        let night = 1_800_000_000;
        // The night before, eight hours earlier.
        add(&conn, 1, night - 8 * 3600, r#"{"HFR":3.0}"#);
        add(&conn, 2, night, r#"{"HFR":2.0}"#);
        add(&conn, 3, night + 600, r#"{"HFR":2.1}"#);
        add(
            &conn,
            4,
            night + 1200,
            r#"{"HFR":2.2,"DetectedStars":812,"GuidingRMSArcSec":0.61,"GuidingRMS":0.4,
               "CameraTemp":-9.8,"CameraTargetTemp":-10,"Airmass":1.25,"PierSide":"West",
               "ExposureDuration":300.0}"#,
        );
        let lights = newest_lights(&conn).unwrap();
        let ids: Vec<_> = lights.night.iter().map(|frame| frame.id).collect();
        assert_eq!(ids, vec![2, 3, 4]);
        let newest = lights.newest.unwrap();
        assert_eq!(newest.id, 4);
        assert_eq!(newest.captured_at_ms, (night + 1200) * 1000);
        assert_eq!(newest.received_at_ms, None);
        assert_eq!(newest.target_name.as_deref(), Some("Test target"));
        assert_eq!(newest.exposure_seconds, Some(300.0));
        assert_eq!(newest.grading_status, "accepted");
        assert_eq!(
            newest.numbers,
            FrameNumbers {
                hfr: Some(2.2),
                stars: Some(812.0),
                guiding_rms_arcsec: Some(0.61),
                guiding_rms_pixels: Some(0.4),
                camera_temp_c: Some(-9.8),
                camera_target_temp_c: Some(-10.0),
                airmass: Some(1.25),
                pier_side: Some("West".into()),
            }
        );
    }

    #[test]
    fn an_uploaded_frame_carries_its_receipt_time() {
        let conn = catalog();
        add(&conn, 7, 1_800_000_000, "{}");
        conn.execute_batch(
            "CREATE TABLE psf_guard_remote_image_file (acquiredimage_id INTEGER PRIMARY KEY,
                 updated_at INTEGER NOT NULL);
             INSERT INTO psf_guard_remote_image_file VALUES (7, 1800000090);",
        )
        .unwrap();
        let newest = newest_lights(&conn).unwrap().newest.unwrap();
        assert_eq!(newest.received_at_ms, Some(1_800_000_090_000));
    }

    #[test]
    fn values_that_are_not_measurements_are_left_out() {
        // No guider ran, and the star detector did not run.
        let numbers =
            frame_numbers(r#"{"GuidingRMS":0,"GuidingRMSArcSec":0,"HFR":"NaN","Airmass":0.5}"#);
        assert_eq!(numbers, FrameNumbers::default());
        assert_eq!(frame_numbers("not json"), FrameNumbers::default());
        assert_eq!(frame_numbers(r#"{"hfr":" 2.5 "}"#).hfr, Some(2.5));
    }
}
