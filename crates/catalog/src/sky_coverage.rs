//! Sky coverage: where a catalog's lights pointed, how long they looked, and
//! on which nights. One response per database; the Sky page merges them.
//!
//! Coordinates leave here in ICRS degrees. The Target Scheduler stores right
//! ascension in hours, and this is the boundary where that is converted.
//!
//! A target's footprint on the sky comes from the best source at hand: a
//! pixel-derived plate solution of one of its frames when the astrometry
//! cache holds one, else the sensor geometry read from one frame's header per
//! capture profile together with the planned rotation, else nothing but the
//! target's coordinates. The response says which.

use psf_stacking::ts_schema::has_column;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use axum::Json;
use rusqlite::Connection;
use serde::Serialize;

use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::sky_preview::SkyPreview;
use psf_guard_stack_preview::catalog::{RouteCatalog, StackCatalog};

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "SkyCoverage")]
pub struct SkyCoverageResponse {
    pub targets: Vec<SkyTarget>,
    /// One row per night, target, and filter, in capture order.
    pub nights: Vec<SkyNight>,
    /// Every filter name seen, in first-seen order.
    pub filters: Vec<String>,
    pub totals: SkyTotals,
}

#[derive(Debug, Clone, Serialize, Default, ts_rs::TS)]
pub struct SkyTotals {
    pub frames: i64,
    pub accepted_frames: i64,
    pub seconds: f64,
    pub accepted_seconds: f64,
    pub nights: i64,
    pub first_capture: Option<i64>,
    pub last_capture: Option<i64>,
    /// Seconds after 00:00 UTC at which this catalog's nights are split:
    /// the quietest hour of its day, found from its own capture times.
    pub night_starts_utc_seconds: i64,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct SkyTarget {
    pub id: psf_stacking::ids::TargetId,
    pub name: String,
    pub project_id: psf_stacking::ids::ProjectId,
    pub project_name: String,
    pub ra_deg: Option<f64>,
    pub dec_deg: Option<f64>,
    /// The rotation the scheduler planned for the camera, in degrees.
    pub rotation_deg: Option<f64>,
    pub footprint: Option<SkyFootprint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preview: Option<SkyPreview>,
    pub frames: i64,
    pub accepted_frames: i64,
    pub seconds: f64,
    pub accepted_seconds: f64,
    pub nights: i64,
    pub first_capture: Option<i64>,
    pub last_capture: Option<i64>,
    pub filters: Vec<SkyFilterTotal>,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct SkyFilterTotal {
    pub filter: String,
    pub frames: i64,
    pub accepted_frames: i64,
    pub seconds: f64,
    pub accepted_seconds: f64,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct SkyFootprint {
    pub width_deg: f64,
    pub height_deg: f64,
    /// Camera angle east of north, when known. A solved footprint carries
    /// its vertices instead.
    pub rotation_deg: Option<f64>,
    /// Sky per pixel, arcseconds, when the geometry is known.
    pub pixel_scale_arcsec: Option<f64>,
    /// `solved` from a plate solution, `header` from a frame's FITS geometry.
    #[ts(type = "'solved' | 'header'")]
    pub source: &'static str,
    /// ICRS vertices in boundary order, for a solved footprint.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub vertices: Option<Vec<[f64; 2]>>,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct SkyNight {
    /// The civil date the night began on, `YYYY-MM-DD`.
    pub night: String,
    pub target_id: psf_stacking::ids::TargetId,
    pub filter: String,
    pub frames: i64,
    pub accepted_frames: i64,
    pub seconds: f64,
    pub accepted_seconds: f64,
}

/// A light as the coverage pass needs it.
struct LightRow {
    id: psf_stacking::ids::ImageId,
    target_id: psf_stacking::ids::TargetId,
    captured_at: Option<i64>,
    filter: String,
    accepted: bool,
    seconds: f64,
    profile: Option<String>,
    file_name: Option<String>,
}

struct TargetRow {
    id: psf_stacking::ids::TargetId,
    name: String,
    project_id: psf_stacking::ids::ProjectId,
    project_name: String,
    ra_hours: Option<f64>,
    dec_deg: Option<f64>,
    rotation_deg: Option<f64>,
}

/// GET /api/db/{db}/sky/coverage
pub async fn get_sky_coverage(
    ctx: RouteCatalog,
) -> Result<Json<ApiResponse<SkyCoverageResponse>>, AppError> {
    let (targets, lights) = {
        let conn = ctx.catalog().db();
        let conn = conn.lock().map_err(AppError::db)?;
        (
            load_targets(&conn).map_err(AppError::db)?,
            load_lights(&conn).map_err(AppError::db)?,
        )
    };
    let context = ctx.0.clone();
    let response = tokio::task::spawn_blocking(move || {
        let footprints = footprints_for(&*context, &targets, &lights);
        let previews = previews_for(&*context);
        assemble(targets, lights, footprints, previews)
    })
    .await
    .map_err(|error| AppError::InternalError(format!("sky coverage task failed: {error}")))?;
    Ok(Json(ApiResponse::success(response)))
}

fn load_targets(conn: &Connection) -> rusqlite::Result<Vec<TargetRow>> {
    // `rotation` arrived with a later Target Scheduler schema; a catalog
    // without it has no planned rotation to report.
    let rotation = if has_column(conn, "target", "rotation") {
        "t.rotation"
    } else {
        "NULL"
    };
    let mut statement = conn.prepare(&format!(
        "SELECT t.Id, t.name, t.projectid, p.name, t.ra, t.dec, {rotation}
         FROM target t
         JOIN project p ON p.Id = t.projectid
         ORDER BY t.Id"
    ))?;
    let rows = statement.query_map([], |row| {
        Ok(TargetRow {
            id: row.get(0)?,
            name: row.get(1)?,
            project_id: row.get(2)?,
            project_name: row.get(3)?,
            ra_hours: row.get(4)?,
            dec_deg: row.get(5)?,
            rotation_deg: row.get(6)?,
        })
    })?;
    rows.collect()
}

fn load_lights(conn: &Connection) -> rusqlite::Result<Vec<LightRow>> {
    let profile_column = if has_column(conn, "acquiredimage", "profileId") {
        "profileId"
    } else {
        "NULL"
    };
    let mut statement = conn.prepare(&format!(
        "SELECT Id, targetId, acquireddate, filtername, gradingStatus, metadata, {profile_column}
         FROM acquiredimage
         ORDER BY acquireddate, Id"
    ))?;
    let rows = statement.query_map([], |row| {
        let metadata: String = row.get(5)?;
        let grading: i32 = row.get(4)?;
        Ok(LightRow {
            id: row.get(0)?,
            target_id: row.get(1)?,
            captured_at: row.get(2)?,
            filter: row.get(3)?,
            accepted: grading == 1,
            seconds: psf_guard_core::exposure_groups::exposure_seconds_from_metadata(&metadata)
                .unwrap_or(0.0),
            profile: row.get(6)?,
            file_name: psf_guard_quality::nina_metadata::filename_from_metadata(&metadata),
        })
    })?;
    rows.collect()
}

pub use psf_stacking::hosted::{catalog_night_boundary, night_boundary, night_of};

fn assemble(
    targets: Vec<TargetRow>,
    lights: Vec<LightRow>,
    footprints: HashMap<psf_stacking::ids::TargetId, SkyFootprint>,
    previews: HashMap<psf_stacking::ids::StackTarget, SkyPreview>,
) -> SkyCoverageResponse {
    #[derive(Default)]
    struct Tally {
        frames: i64,
        accepted_frames: i64,
        seconds: f64,
        accepted_seconds: f64,
    }
    impl Tally {
        fn add(&mut self, light: &LightRow) {
            self.frames += 1;
            self.seconds += light.seconds;
            if light.accepted {
                self.accepted_frames += 1;
                self.accepted_seconds += light.seconds;
            }
        }
    }

    let mut filters_seen: Vec<String> = Vec::new();
    let mut per_target: HashMap<psf_stacking::ids::TargetId, Tally> = HashMap::new();
    let mut per_target_filter: HashMap<psf_stacking::ids::TargetId, BTreeMap<String, Tally>> =
        HashMap::new();
    let mut per_target_nights: HashMap<psf_stacking::ids::TargetId, HashSet<String>> =
        HashMap::new();
    let mut per_target_span: HashMap<psf_stacking::ids::TargetId, (i64, i64)> = HashMap::new();
    let mut nights: BTreeMap<(String, psf_stacking::ids::TargetId, String), Tally> =
        BTreeMap::new();
    let boundary = night_boundary(lights.iter().filter_map(|light| light.captured_at));
    let mut totals = SkyTotals {
        night_starts_utc_seconds: boundary,
        ..SkyTotals::default()
    };
    let mut all_nights: HashSet<String> = HashSet::new();

    for light in &lights {
        if !filters_seen.contains(&light.filter) {
            filters_seen.push(light.filter.clone());
        }
        per_target.entry(light.target_id).or_default().add(light);
        per_target_filter
            .entry(light.target_id)
            .or_default()
            .entry(light.filter.clone())
            .or_default()
            .add(light);
        totals.frames += 1;
        totals.seconds += light.seconds;
        if light.accepted {
            totals.accepted_frames += 1;
            totals.accepted_seconds += light.seconds;
        }
        if let Some(at) = light.captured_at {
            let night = night_of(at, boundary);
            all_nights.insert(night.clone());
            per_target_nights
                .entry(light.target_id)
                .or_default()
                .insert(night.clone());
            nights
                .entry((night, light.target_id, light.filter.clone()))
                .or_default()
                .add(light);
            per_target_span
                .entry(light.target_id)
                .and_modify(|(first, last)| {
                    *first = (*first).min(at);
                    *last = (*last).max(at);
                })
                .or_insert((at, at));
            totals.first_capture = Some(totals.first_capture.map_or(at, |first| first.min(at)));
            totals.last_capture = Some(totals.last_capture.map_or(at, |last| last.max(at)));
        }
    }
    totals.nights = all_nights.len() as i64;

    let mut footprints = footprints;
    let mut previews = previews;
    let targets = targets
        .into_iter()
        .map(|target| {
            let tally = per_target.remove(&target.id).unwrap_or_default();
            let span = per_target_span.get(&target.id).copied();
            let (ra_deg, dec_deg) = match (target.ra_hours, target.dec_deg) {
                (Some(ra), Some(dec)) => {
                    psf_guard_quality::astrometry::target_scheduler_coordinates(ra, dec)
                        .map_or((None, None), |(ra, dec)| (Some(ra), Some(dec)))
                }
                _ => (None, None),
            };
            SkyTarget {
                id: target.id,
                name: target.name,
                project_id: target.project_id,
                project_name: target.project_name,
                ra_deg,
                dec_deg,
                rotation_deg: target.rotation_deg.filter(|value| value.is_finite()),
                footprint: footprints.remove(&target.id),
                preview: previews.remove(&psf_stacking::ids::StackTarget::from(target.id)),
                frames: tally.frames,
                accepted_frames: tally.accepted_frames,
                seconds: tally.seconds,
                accepted_seconds: tally.accepted_seconds,
                nights: per_target_nights
                    .get(&target.id)
                    .map_or(0, |nights| nights.len() as i64),
                first_capture: span.map(|(first, _)| first),
                last_capture: span.map(|(_, last)| last),
                filters: per_target_filter
                    .remove(&target.id)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(filter, tally)| SkyFilterTotal {
                        filter,
                        frames: tally.frames,
                        accepted_frames: tally.accepted_frames,
                        seconds: tally.seconds,
                        accepted_seconds: tally.accepted_seconds,
                    })
                    .collect(),
            }
        })
        .collect();

    SkyCoverageResponse {
        targets,
        nights: nights
            .into_iter()
            .map(|((night, target_id, filter), tally)| SkyNight {
                night,
                target_id,
                filter,
                frames: tally.frames,
                accepted_frames: tally.accepted_frames,
                seconds: tally.seconds,
                accepted_seconds: tally.accepted_seconds,
            })
            .collect(),
        filters: filters_seen,
        totals,
    }
}

/// Sensor geometry read once per frame file and kept for the process: the
/// same profile's frames share it, and headers on network storage are slow.
#[derive(Debug, Clone, Copy)]
struct HeaderGeometry {
    width_deg: f64,
    height_deg: f64,
    pixel_scale_arcsec: f64,
}

fn header_geometry_cache() -> &'static Mutex<HashMap<PathBuf, Option<HeaderGeometry>>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Option<HeaderGeometry>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn header_geometry(path: &Path) -> Option<HeaderGeometry> {
    if let Some(known) = header_geometry_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.get(path).copied())
    {
        return known;
    }
    let geometry = psf_stacking::astrometry_headers::FitsAstrometryHeaders::from_path(path)
        .ok()
        .and_then(|headers| {
            let scale = headers.pixel_scale_arcsec_per_pixel?.value;
            let width = f64::from(headers.width?.value);
            let height = f64::from(headers.height?.value);
            (scale.is_finite() && scale > 0.0 && width > 0.0 && height > 0.0).then(|| {
                HeaderGeometry {
                    width_deg: width * scale / 3600.0,
                    height_deg: height * scale / 3600.0,
                    pixel_scale_arcsec: scale,
                }
            })
        });
    if let Ok(mut cache) = header_geometry_cache().lock() {
        cache.insert(path.to_path_buf(), geometry);
    }
    geometry
}

/// Frame ids with a plate solution on disk, from one listing of the
/// astrometry cache rather than one probe per frame.
fn solved_image_ids(cache_dir: &Path) -> HashSet<psf_stacking::ids::ImageId> {
    let Ok(entries) = std::fs::read_dir(cache_dir.join("astrometry")) else {
        return HashSet::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            name.strip_suffix(".json")?.parse().ok()
        })
        .collect()
}

fn footprints_for(
    context: &dyn StackCatalog,
    targets: &[TargetRow],
    lights: &[LightRow],
) -> HashMap<psf_stacking::ids::TargetId, SkyFootprint> {
    let mut footprints = HashMap::new();
    let cache_dir = context.catalog().cache_dir_path.clone();
    let solved = solved_image_ids(&cache_dir);

    // Newest accepted frame with a solution, per target.
    if !solved.is_empty() {
        for target in targets {
            let candidate = lights
                .iter()
                .rev()
                .filter(|light| light.target_id == target.id && solved.contains(&light.id))
                .max_by_key(|light| (light.accepted, light.captured_at));
            let Some(light) = candidate else {
                continue;
            };
            let Some(analysis) =
                psf_guard_quality::astrometry::persisted_pixel_analysis(&cache_dir, light.id)
            else {
                continue;
            };
            let Some(solution) = analysis.solution else {
                continue;
            };
            if solution.footprint.len() < 3 {
                continue;
            }
            let scale = solution.pixel_scale_arcsec_per_pixel / 3600.0;
            footprints.insert(
                target.id,
                SkyFootprint {
                    width_deg: f64::from(solution.image_width) * scale,
                    height_deg: f64::from(solution.image_height) * scale,
                    rotation_deg: None,
                    pixel_scale_arcsec: Some(solution.pixel_scale_arcsec_per_pixel),
                    source: "solved",
                    vertices: Some(solution.footprint),
                },
            );
        }
    }

    // Header geometry for the rest, one file read per capture profile.
    let remaining: Vec<&TargetRow> = targets
        .iter()
        .filter(|target| !footprints.contains_key(&target.id))
        .collect();
    if remaining.is_empty() {
        return footprints;
    }
    let Ok(tree) = context.directory_tree() else {
        return footprints;
    };
    let mut by_profile: HashMap<Option<String>, Option<HeaderGeometry>> = HashMap::new();
    for target in remaining {
        // The profile most of this target's frames were shot under, and the
        // newest frame under it whose file can be found.
        let mut profile_counts: HashMap<Option<String>, usize> = HashMap::new();
        for light in lights.iter().filter(|light| light.target_id == target.id) {
            *profile_counts.entry(light.profile.clone()).or_default() += 1;
        }
        let Some((profile, _)) = profile_counts.into_iter().max_by_key(|(_, count)| *count) else {
            continue;
        };
        let geometry = *by_profile.entry(profile.clone()).or_insert_with(|| {
            lights
                .iter()
                .rev()
                .filter(|light| light.target_id == target.id && light.profile == profile)
                .filter_map(|light| light.file_name.as_deref())
                .filter_map(|name| tree.find_file_first(name).cloned())
                .take(3)
                .find_map(|path| header_geometry(&path))
        });
        if let Some(geometry) = geometry {
            footprints.insert(
                target.id,
                SkyFootprint {
                    width_deg: geometry.width_deg,
                    height_deg: geometry.height_deg,
                    rotation_deg: target.rotation_deg.filter(|value| value.is_finite()),
                    pixel_scale_arcsec: Some(geometry.pixel_scale_arcsec),
                    source: "header",
                    vertices: None,
                },
            );
        }
    }
    footprints
}

/// The stack preview to draw for each target: the newest finished colour
/// stack when there is one, else the mono stack with the most integration.
pub fn previews_for(
    context: &dyn StackCatalog,
) -> HashMap<psf_stacking::ids::StackTarget, SkyPreview> {
    psf_guard_stack_preview::sky::stacks_for(context)
        .into_iter()
        .filter_map(|(target, stacks)| stacks.into_iter().next().map(|best| (target, best)))
        .collect()
}

/// Each target's stacks with the rank they are ordered by.
#[cfg(test)]
mod tests {
    use super::*;
    use psf_guard_core::exposure_groups::{cached_light_nights, cached_night_boundary};

    /// The image list's lights' nights are kept until the catalog or the
    /// settings change, and a view's override is kept apart.
    #[test]
    fn light_nights_are_kept_until_the_catalog_or_the_settings_change() {
        use psf_stacking::calibration::rules::{set_test_rule_book, RuleBook};
        use psf_stacking::calibration::{LightNightSplit, NightSource};
        use std::sync::Arc;
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        psf_stacking::calibration::ensure_schema(&conn).unwrap();
        let light = psf_stacking::frame_headers::FrameMeta {
            camera: Some("ASI2600MM".into()),
            telescope: Some("C925".into()),
            width: Some(6248),
            height: Some(4176),
            timestamp: Some(1_705_352_400),
            site_longitude: Some(-121.163),
            site_latitude: Some(38.66),
            ..Default::default()
        };
        psf_stacking::calibration::note_light_rig(&conn, Some("home"), &light).unwrap();
        let ctx = psf_guard_stack_preview::test_host::TestCatalog::new_for_test(conn);
        let shared = ctx.db();
        let conn = shared.lock().unwrap();

        let first = cached_light_nights(&ctx.exposure_groups_cache, &conn, None).unwrap();
        assert_eq!(first.of_profile(Some("home")).source, NightSource::Site);
        assert!(Arc::ptr_eq(
            &first,
            &cached_light_nights(&ctx.exposure_groups_cache, &conn, None).unwrap()
        ));
        let by_catalog = cached_light_nights(
            &ctx.exposure_groups_cache,
            &conn,
            Some(LightNightSplit::Catalog),
        )
        .unwrap();
        assert_eq!(
            by_catalog.of_profile(Some("home")).source,
            NightSource::Catalog
        );

        // A setting saved: the next list reads it.
        set_test_rule_book(Some(RuleBook::new(
            std::collections::BTreeMap::from([(
                "light_nights".to_string(),
                serde_json::json!("catalog"),
            )]),
            std::collections::BTreeMap::new(),
        )));
        let changed = cached_light_nights(&ctx.exposure_groups_cache, &conn, None).unwrap();
        set_test_rule_book(None);
        assert!(!Arc::ptr_eq(&first, &changed));
        assert_eq!(
            changed.of_profile(Some("home")).source,
            NightSource::Catalog
        );

        // A write to the catalog, such as a rig bound to another profile.
        let before = cached_light_nights(&ctx.exposure_groups_cache, &conn, None).unwrap();
        conn.execute(
            "INSERT INTO psf_guard_rig_binding (binding_uuid, rig_uuid, profile_id, created_at)
             SELECT 'b2', rig_uuid, 'away', 0 FROM psf_guard_rig_binding LIMIT 1",
            [],
        )
        .unwrap();
        let after = cached_light_nights(&ctx.exposure_groups_cache, &conn, None).unwrap();
        assert!(!Arc::ptr_eq(&before, &after));
        assert_eq!(after.of_profile(Some("away")).source, NightSource::Site);
    }

    #[test]
    fn a_night_is_keyed_by_the_evening_it_began_on() {
        // A Texas rig captures from about 02:00 to 11:00 UTC, so its quiet
        // stretch runs 12:00 to 02:00 and the split lands at 19:00 UTC.
        let texas: Vec<i64> = (0..10)
            .map(|hour| 1_788_912_000 + (2 + hour) * 3_600)
            .collect();
        let boundary = night_boundary(texas.iter().copied());
        assert_eq!(boundary, 19 * 3_600);
        // 2026-09-09 05:44 UTC is 22:44 the evening before, and 10:50 UTC
        // is 03:50 the same night.
        assert_eq!(night_of(1_788_932_675, boundary), "2026-09-08");
        assert_eq!(night_of(1_788_951_022, boundary), "2026-09-08");
        // 20:00 UTC, past the split, already belongs to that date's night;
        // 17:40 UTC, before it, still counts as the night before.
        assert_eq!(night_of(1_788_984_000, boundary), "2026-09-09");
        assert_eq!(night_of(1_788_975_600, boundary), "2026-09-08");
    }

    #[test]
    fn a_night_that_straddles_noon_utc_stays_one_night() {
        // A rig far east of Greenwich captures from 10:00 to 21:00 UTC. A
        // fixed noon split cut every one of its nights in two; the quiet
        // stretch 22:00 to 10:00 puts the split at 04:00 UTC instead.
        let east: Vec<i64> = (0..12)
            .map(|hour| 1_762_128_000 + (10 + hour) * 3_600)
            .collect();
        let boundary = night_boundary(east.iter().copied());
        assert_eq!(boundary, 4 * 3_600);
        // 2025-11-03 12:03 UTC and 2025-11-04 02:00 UTC are one night.
        assert_eq!(night_of(1_762_171_380, boundary), "2025-11-03");
        assert_eq!(night_of(1_762_221_600, boundary), "2025-11-03");
        // With nothing captured, or something in every hour, noon UTC it is.
        assert_eq!(night_boundary(std::iter::empty()), 12 * 3_600);
        assert_eq!(night_boundary((0..24).map(|hour| hour * 3_600)), 12 * 3_600);
    }

    /// A catalog of one night's lights every half hour from 19:30 to 05:00
    /// local time, at `offset_hours` from UTC, on the evening of 2026-10-12.
    fn one_local_night(offset_hours: i64) -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE acquiredimage (acquireddate INTEGER)")
            .unwrap();
        let evening = local(offset_hours, 12, 19, 30);
        for step in 0..20 {
            conn.execute(
                "INSERT INTO acquiredimage (acquireddate) VALUES (?1)",
                [evening + step * 1_800],
            )
            .unwrap();
        }
        conn
    }

    /// 2026-10-`day` `hour`:`minute` local time at `offset_hours` from UTC.
    fn local(offset_hours: i64, day: u32, hour: u32, minute: u32) -> i64 {
        chrono::NaiveDate::from_ymd_opt(2026, 10, day)
            .unwrap()
            .and_hms_opt(hour, minute, 0)
            .unwrap()
            .and_utc()
            .timestamp()
            - offset_hours * 3_600
    }

    #[test]
    fn the_catalog_boundary_keeps_a_local_night_together_west_and_east() {
        for offset in [-7, 9] {
            let boundary = catalog_night_boundary(&one_local_night(offset)).unwrap();
            // 23:30 and 01:30 local are one night, the evening's date, even
            // where the UTC date turns over between them.
            assert_eq!(night_of(local(offset, 12, 23, 30), boundary), "2026-10-12");
            assert_eq!(night_of(local(offset, 13, 1, 30), boundary), "2026-10-12");
            // The boundary itself starts the next night; a second earlier is
            // still the night before.
            let split = local(0, 13, 0, 0) + boundary;
            assert_eq!(night_of(split, boundary), "2026-10-13", "UTC{offset:+}");
            assert_eq!(night_of(split - 1, boundary), "2026-10-12", "UTC{offset:+}");
        }
        // West of Greenwich the quiet hours centre on 19:30 UTC (12:30
        // local); east, on 03:30 UTC (12:30 local).
        assert_eq!(
            catalog_night_boundary(&one_local_night(-7)).unwrap(),
            19 * 3_600 + 1_800
        );
        assert_eq!(
            catalog_night_boundary(&one_local_night(9)).unwrap(),
            3 * 3_600 + 1_800
        );
    }

    #[test]
    fn the_cached_boundary_moves_when_a_writer_adds_frames() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalog.sqlite");
        let writer = rusqlite::Connection::open(&path).unwrap();
        writer
            .execute_batch("CREATE TABLE acquiredimage (acquireddate INTEGER)")
            .unwrap();
        // A UTC-7 night, 02:00 to 11:30 UTC.
        let evening = local(-7, 12, 19, 0);
        for step in 0..20 {
            writer
                .execute(
                    "INSERT INTO acquiredimage (acquireddate) VALUES (?1)",
                    [evening + step * 1_800],
                )
                .unwrap();
        }
        let ctx = psf_guard_stack_preview::test_host::TestCatalog::new_for_test(
            rusqlite::Connection::open(&path).unwrap(),
        );
        let db = ctx.db();
        let conn = db.lock().unwrap();
        let first = cached_night_boundary(&ctx.exposure_groups_cache, &conn).unwrap();
        assert_eq!(first, catalog_night_boundary(&conn).unwrap());
        assert_eq!(
            cached_night_boundary(&ctx.exposure_groups_cache, &conn).unwrap(),
            first
        );
        // A frame in the quiet afternoon (20:00 UTC) moves the split.
        writer
            .execute(
                "INSERT INTO acquiredimage (acquireddate) VALUES (?1)",
                [local(0, 13, 20, 0)],
            )
            .unwrap();
        let moved = cached_night_boundary(&ctx.exposure_groups_cache, &conn).unwrap();
        assert_ne!(moved, first);
        assert_eq!(moved, catalog_night_boundary(&conn).unwrap());
    }

    #[test]
    fn assembly_totals_frames_and_seconds_per_target_filter_and_night() {
        let targets = vec![
            TargetRow {
                id: psf_stacking::ids::TargetId(1),
                name: "M 31".into(),
                project_id: psf_stacking::ids::ProjectId(1),
                project_name: "Autumn".into(),
                ra_hours: Some(0.712),
                dec_deg: Some(41.27),
                rotation_deg: Some(12.0),
            },
            TargetRow {
                id: psf_stacking::ids::TargetId(2),
                name: "Nothing yet".into(),
                project_id: psf_stacking::ids::ProjectId(1),
                project_name: "Autumn".into(),
                ra_hours: None,
                dec_deg: None,
                rotation_deg: None,
            },
        ];
        let light = |id, at, filter: &str, accepted, seconds| LightRow {
            id,
            target_id: psf_stacking::ids::TargetId(1),
            captured_at: Some(at),
            filter: filter.into(),
            accepted,
            seconds,
            profile: None,
            file_name: None,
        };
        let night_one = 1_788_932_675; // 2026-09-08 night
        let night_two = night_one + 86_400;
        let lights = vec![
            light(psf_stacking::ids::ImageId(1), night_one, "L", true, 300.0),
            light(
                psf_stacking::ids::ImageId(2),
                night_one + 310,
                "L",
                false,
                300.0,
            ),
            light(
                psf_stacking::ids::ImageId(3),
                night_one + 620,
                "Ha",
                true,
                600.0,
            ),
            light(psf_stacking::ids::ImageId(4), night_two, "L", true, 300.0),
        ];
        let response = assemble(targets, lights, HashMap::new(), HashMap::new());

        assert_eq!(response.filters, vec!["L", "Ha"]);
        assert_eq!(response.totals.frames, 4);
        assert_eq!(response.totals.accepted_frames, 3);
        assert_eq!(response.totals.seconds, 1500.0);
        assert_eq!(response.totals.accepted_seconds, 1200.0);
        assert_eq!(response.totals.nights, 2);
        // Everything was shot in the 05:00 UTC hour, so the split sits opposite it.
        assert_eq!(response.totals.night_starts_utc_seconds, 17 * 3_600 + 1_800);

        let m31 = &response.targets[0];
        assert_eq!((m31.ra_deg.unwrap() * 100.0).round() / 100.0, 10.68);
        assert_eq!(m31.dec_deg, Some(41.27));
        assert_eq!(m31.rotation_deg, Some(12.0));
        assert_eq!(m31.frames, 4);
        assert_eq!(m31.nights, 2);
        assert_eq!(m31.first_capture, Some(night_one));
        assert_eq!(m31.last_capture, Some(night_two));
        let luminance = m31.filters.iter().find(|f| f.filter == "L").unwrap();
        assert_eq!(luminance.frames, 3);
        assert_eq!(luminance.accepted_seconds, 600.0);

        let empty = &response.targets[1];
        assert_eq!(empty.frames, 0);
        assert_eq!(empty.ra_deg, None);
        assert!(empty.filters.is_empty());

        assert_eq!(
            response.nights.len(),
            3,
            "L and Ha on night one, L on night two"
        );
        let first = &response.nights[0];
        assert_eq!(first.night, "2026-09-08");
        assert_eq!(
            (first.target_id, first.filter.as_str()),
            (psf_stacking::ids::TargetId(1), "Ha")
        );
        let second = &response.nights[1];
        assert_eq!(
            (
                second.filter.as_str(),
                second.frames,
                second.accepted_frames
            ),
            ("L", 2, 1)
        );
    }
}
