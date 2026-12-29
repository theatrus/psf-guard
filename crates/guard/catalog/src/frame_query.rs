//! Columns shared by light lists, view selections and the command line.
//! Never read a frame or start a solver to answer a query.
use ::frame_query::{ColumnSource, Field, Kind, Query, Value};
use psf_guard_quality::sequence_analysis::{ImageMetrics, ImageQualityResult};
use psf_stacking::{calibration::LightNights, ids::ImageId, models::AcquiredImage};
use std::collections::{HashMap, HashSet};
use Value::{Bool, Missing, Number, Time};

macro_rules! fields {
    ($( $provider:literal { $(
        $name:literal : $kind:ident $unit:literal $description:literal $(=> $alias:literal)*,
    )* } )*) => {
        pub static FIELDS: &[Field] = &[$($(
            Field {
                name: $name,
                kind: Kind::$kind,
                unit: $unit,
                provider: $provider,
                description: $description,
                aliases: &[$($alias),*],
            },
        )*)*];
    };
}

fields! {
    "catalog" {
        "id": Number "" "Image ID",
        "project_id": Number "" "Project ID",
        "target_id": Number "" "Target ID",
        "target": String "" "Target name" => "object",
        "project": String "" "Project name",
        "profile": String "" "Capture profile ID",
        "filter": String "" "Filter name" => "filter_name",
        "light": Bool "" "Light frame",
        "imagetyp": String "" "Frame type",
        "date": Time "UTC" "Capture time" => "date_obs",
        "night": String "" "Observing night, YYYY-MM-DD",
        "hour": Number "UTC" "Hour of capture, 0 through 23",
        "status": String "" "Grade",
        "accepted": Bool "" "Accepted grade",
        "pending": Bool "" "Pending grade",
        "rejected": Bool "" "Rejected grade",
        "reason": String "" "Reason for rejection",
    }
    "header" {
        "filename": String "" "File name without folders",
        "path": String "" "Recorded file path",
        "exptime": Number "s" "Exposure duration" => "exposure",
        "gain": Number "" "Camera gain",
        "offset": Number "" "Camera offset",
        "binning": String "" "Pixel binning, such as 1x1",
        "ccd_temp": Number "°C" "Camera temperature",
        "set_temp": Number "°C" "Camera temperature setting",
        "temp_delta": Number "°C" "Measured temperature minus setting",
        "focal": Number "mm" "Focal length",
        "width": Number "px" "Frame width",
        "height": Number "px" "Frame height",
        "bayer": String "" "Bayer pattern",
        "osc": Bool "" "Color filter array recorded",
        "mono": Bool "" "Single channel with no color filter array",
        "instrume": String "" "Camera" => "camera",
        "telescop": String "" "Telescope" => "telescope",
        "airmass": Number "" "Recorded airmass",
        "hfr": Number "px" "Stored half-flux radius",
        "stars": Number "" "Stored detected star count" => "star_count",
        "fwhm": Number "px" "Stored full width at half maximum",
        "eccentricity": Number "" "Stored eccentricity",
        "snr": Number "" "Stored signal-to-noise ratio",
        "background": Number "ADU" "Stored background level",
        "guiding_rms": Number "" "Recorded guiding RMS",
    }
    "spatial" {
        "analyzed": Bool "" "A current scan supplied star or spatial measurements",
        "scan_hfr": Number "px" "Quality scan half-flux radius",
        "scan_stars": Number "" "Quality scan detected stars",
        "dead_cell_fraction": Number "" "Fraction of cells without stars",
        "bg_cell_spread": Number "" "Spread of cell backgrounds",
        "transparency": Number "" "Measured transparency",
        "extinction_cell_fraction": Number "" "Fraction of cells with extinction",
        "bg_glow_max": Number "" "Strongest local glow",
    }
    "astrometry" {
        "pixel_scale": Number "arcsec/px" "Scale from a pixel solve or the camera geometry",
        "fwhm_arcsec": Number "arcsec" "Stored FWHM times the image scale",
        "wcs_scale": Number "arcsec/px" "Scale from a pixel solve",
        "fov_w": Number "deg" "Angular width from a solve or the camera geometry",
        "fov_h": Number "deg" "Angular height from a solve or the camera geometry",
        "altitude": Number "deg" "Estimated altitude at capture",
        "azimuth": Number "deg" "Estimated azimuth at capture",
        "moonalt": Number "deg" "Moon altitude at capture",
        "moonsep": Number "deg" "Separation from the Moon at capture",
        "moonillum": Number "fraction" "Illuminated fraction of the Moon",
        "ra": Number "deg" "Center RA from a pixel solve, otherwise the header",
        "dec": Number "deg" "Center declination from a pixel solve, otherwise the header",
        "solved": Bool "" "Fresh pixel solution",
        "solve_failed": Bool "" "Plate solution failed",
        "wcs_rotation": Number "deg" "Direction of north clockwise from image up",
        "mirrored": Bool "" "East and west are reversed",
        "coord_sep": Number "arcsec" "Separation from the intended target",
        "east_offset_arcsec": Number "arcsec" "East pointing offset",
        "north_offset_arcsec": Number "arcsec" "North pointing offset",
        "target_in_frame": Bool "" "Solved frame includes the target",
    }
    "sequence" {
        "quality": Number "" "Session quality score",
        "temporal_anomaly_score": Number "" "Temporal anomaly score",
        "drift_rate_arcsec_per_hour": Number "arcsec/h" "Pointing drift",
        "rotation_skew_deg": Number "deg" "Rotation relative to the framing segment",
        "flagged": Bool "" "Any sequence flag",
    }
    "flag" {
        "likely_clouds": Bool "" "Sequence flag for likely clouds",
        "possible_obstruction": Bool "" "Sequence flag for possible obstruction",
        "focus_drift": Bool "" "Sequence flag for focus drift",
        "tracking_error": Bool "" "Sequence flag for tracking error",
        "wind_shake": Bool "" "Sequence flag for wind shake",
        "sky_brightening": Bool "" "Sequence flag for sky brightening",
        "off_target": Bool "" "Sequence flag for off target",
        "stable_offset": Bool "" "Sequence flag for stable offset",
        "pointing_jump": Bool "" "Sequence flag for pointing jump",
        "pointing_drift": Bool "" "Sequence flag for pointing drift",
        "rotation_skew": Bool "" "Sequence flag for rotation skew",
        "plate_solve_failed": Bool "" "Sequence flag for plate solve failed",
        "satellite_trail_risk": Bool "" "Sequence flag for satellite trail risk",
        "no_stars_detected": Bool "" "Sequence flag for no stars detected",
        "hfr_above_limit": Bool "" "Sequence flag for hfr above limit",
        "soft_stars": Bool "" "Sequence flag for soft stars",
        "star_count_below_limit": Bool "" "Sequence flag for star count below limit",
        "sensor_temperature": Bool "" "Sequence flag for sensor temperature",
        "unknown_degradation": Bool "" "Sequence flag for unknown degradation",
    }
    "calibration" {
        "calibration": String "" "Worst calibration finding, poor or check",
        "calibration_codes": String "" "Comma-delimited calibration finding codes",
    }
    "flat" {
        "flat_group": String "" "Flat group key",
        "flat_flagged": Bool "" "Flat assignment needs review",
    }
}

pub type Metrics = HashMap<ImageId, ImageMetrics>;
pub type Light = (AcquiredImage, String, String);
#[derive(Default)]
pub struct Evidence {
    pub metrics: Metrics,
    pub scores: HashMap<ImageId, ImageQualityResult>,
    pub marks: HashMap<ImageId, (String, String)>,
    pub groups: HashMap<ImageId, (String, bool)>,
}
pub struct Selection {
    query: Query,
    providers: HashSet<&'static str>,
    projection: Vec<(String, &'static str)>,
}
impl Selection {
    pub fn parse(scope: &str, expression: &str, sort: &str) -> Result<Self, ::frame_query::Error> {
        let query = Query::parse(FIELDS, scope, expression, sort)?;
        let providers = FIELDS
            .iter()
            .filter(|f| query.fields().any(|name| name == f.name))
            .map(|f| f.provider)
            .collect();
        Ok(Self {
            query,
            providers,
            projection: Vec::new(),
        })
    }
    pub fn project(&mut self, fields: &str) -> Result<(), ::frame_query::Error> {
        let mut position = 1;
        for item in fields.split(',') {
            let key = item.trim();
            let (name, _) =
                ::frame_query::field(FIELDS, key).ok_or_else(|| ::frame_query::Error {
                    input: "fields",
                    position,
                    message: format!("Unknown field {key}"),
                })?;
            let provider = FIELDS.iter().find(|f| f.name == name).unwrap().provider;
            self.providers.insert(provider);
            if self.projection.len() >= FIELDS.len() {
                return Err(::frame_query::Error {
                    input: "fields",
                    position,
                    message: "Too many fields".into(),
                });
            }
            self.projection.push((key.to_owned(), name));
            position += item.chars().count() + 1;
        }
        Ok(())
    }
    pub fn needs(&self, provider: &str) -> bool {
        self.providers.contains(provider)
    }
    pub fn needs_analysis(&self) -> bool {
        ["sequence", "spatial", "astrometry", "flag"]
            .iter()
            .any(|p| self.needs(p))
    }
    pub fn active(&self) -> bool {
        !self.query.is_empty()
    }
    pub fn indices(
        &self,
        lights: &[Light],
        nights: &LightNights,
        evidence: &Evidence,
    ) -> Vec<usize> {
        self.query.select(&self.rows(lights, nights, evidence))
    }

    pub fn projected(
        &self,
        lights: &[Light],
        nights: &LightNights,
        evidence: &Evidence,
        offset: usize,
        limit: usize,
    ) -> Vec<serde_json::Value> {
        let rows = self.rows(lights, nights, evidence);
        self.query
            .select(&rows)
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|i| {
                let mut record = serde_json::Map::new();
                for (key, field) in &self.projection {
                    let value = match rows.value(i, field) {
                        Missing => serde_json::Value::Null,
                        Number(x) if matches!(*field, "id" | "project_id" | "target_id") => {
                            (x as i64).into()
                        }
                        Number(x) => x.into(),
                        Bool(b) => b.into(),
                        Time(t) => t.into(),
                        Value::Text(s) => s.as_ref().into(),
                    };
                    record.insert(key.clone(), value);
                }
                serde_json::Value::Object(record)
            })
            .collect()
    }

    fn rows<'a>(
        &self,
        lights: &'a [Light],
        nights: &'a LightNights,
        evidence: &'a Evidence,
    ) -> Rows<'a> {
        let metadata = if self.needs("header") || self.needs("astrometry") {
            lights
                .iter()
                .map(|(l, _, _)| serde_json::from_str(&l.metadata).unwrap_or_default())
                .collect()
        } else {
            Vec::new()
        };
        let flags = if self.needs("flag") {
            evidence
                .scores
                .iter()
                .map(|(id, s)| (*id, serde_json::to_value(&s.flags).unwrap_or_default()))
                .collect()
        } else {
            HashMap::new()
        };
        Rows {
            lights,
            nights,
            evidence,
            metadata,
            flags,
        }
    }
}
struct Rows<'a> {
    lights: &'a [Light],
    nights: &'a LightNights,
    evidence: &'a Evidence,
    metadata: Vec<serde_json::Value>,
    flags: HashMap<ImageId, serde_json::Value>,
}

impl ColumnSource for Rows<'_> {
    fn rows(&self) -> usize {
        self.lights.len()
    }
    fn value(&self, row: usize, name: &str) -> Value {
        let (l, project, target) = &self.lights[row];
        let m = self.metadata.get(row).unwrap_or(&serde_json::Value::Null);
        let number = |value: Option<f64>| value.map_or(Missing, Value::number);
        let text = |value: Option<&str>| value.map_or(Missing, Value::text);
        let num = |keys: &[&str]| keys.iter().find_map(|key| m[key].as_f64());
        let width = num(&["PsfGuardWidth", "ImageWidth"]);
        let height = num(&["PsfGuardHeight", "ImageHeight"]);

        let bayer = m["PsfGuardBayer"]
            .as_str()
            .or_else(|| m["BayerPattern"].as_str())
            .filter(|x| !x.is_empty());
        let color = bayer.is_some();
        let temp = num(&["CameraTemp", "Temperature"]);
        let set = num(&["CameraTargetTemp"]);
        let metrics = self.evidence.metrics.get(&l.id);
        let score = self.evidence.scores.get(&l.id);
        let scan = metrics.and_then(|s| s.scan_stars);
        let spatial = metrics.is_some_and(|s| {
            s.dead_cell_fraction.is_some() || s.extinction_cell_fraction.is_some()
        });
        let solution = metrics.and_then(|s| s.astrometry.as_ref());
        let solved = solution.filter(|s| s.pixel_solved);
        let geometry = solved.and_then(|s| s.solved_geometry);
        let scale = geometry
            .map(|g| g.0)
            .or_else(|| num(&["PsfGuardScale", "ImageScale"]));
        let pointing = score.and_then(|s| s.pointing.as_ref());
        let path = m["FileName"].as_str();
        match name {
            "id" => Number(l.id.0.into()),
            "project_id" => Number(l.project_id.0.into()),
            "target_id" => Number(l.target_id.0.into()),
            "target" => Value::text(target),
            "project" => Value::text(project),
            "profile" => text(l.profile_id.as_deref()),
            "filter" => Value::text(&l.filter_name),
            "light" => Bool(true),
            "imagetyp" => Value::text("light"),
            "date" => l.acquired_date.map_or(Missing, Time),
            "night" => l.acquired_date.map_or(Missing, |at| {
                Value::text(&self.nights.night_of(l.profile_id.as_deref(), at))
            }),
            "hour" => l
                .acquired_date
                .map_or(Missing, |at| Number((at.rem_euclid(86400) / 3600) as f64)),
            "status" => Value::text(match l.grading_status {
                0 => "pending",
                1 => "accepted",
                2 => "rejected",
                _ => return Missing,
            }),
            "pending" => Bool(l.grading_status == 0),
            "accepted" => Bool(l.grading_status == 1),
            "rejected" => Bool(l.grading_status == 2),
            "reason" => text(l.reject_reason.as_deref()),
            "path" => text(path),
            "filename" => text(path.and_then(|s| s.rsplit(['/', '\\']).next())),
            "exptime" => number(num(&["ExposureDuration"])),
            "gain" => number(num(&["Gain"])),
            "offset" => number(num(&["Offset"])),
            "binning" => text(m["Binning"].as_str()),
            "ccd_temp" => number(temp),
            "set_temp" => number(set),
            "temp_delta" => number(temp.zip(set).map(|(a, b)| a - b)),
            "focal" => number(num(&["PsfGuardFocalMm", "FocalLength"])),
            "width" => number(width),
            "height" => number(height),
            "pixel_scale" => number(scale),
            "wcs_scale" => number(geometry.map(|g| g.0)),
            "altitude" | "azimuth" | "moonalt" | "moonsep" | "moonillum" => {
                let ra = solved
                    .and_then(|s| s.solved_center_ra_deg)
                    .or_else(|| num(&["PsfGuardRaDeg"]));
                let dec = solved
                    .and_then(|s| s.solved_center_dec_deg)
                    .or_else(|| num(&["PsfGuardDecDeg"]));
                number(sky(name, l.acquired_date, ra.zip(dec), m))
            }
            "bayer" => text(bayer),
            "osc" if color => Bool(true),
            "mono" if color => Bool(false),
            "mono" | "osc" => m["PsfGuardChannels"]
                .as_i64()
                .map_or(Missing, |n| Bool(name == "mono" && n == 1)),
            "instrume" => text(
                m["PsfGuardCamera"]
                    .as_str()
                    .or_else(|| m["Camera"].as_str()),
            ),
            "telescop" => text(
                m["PsfGuardTelescope"]
                    .as_str()
                    .or_else(|| m["Telescope"].as_str()),
            ),
            "airmass" => number(num(&["Airmass"])),
            "hfr" => number(num(&["HFR"])),
            "stars" => number(num(&["DetectedStars"])),
            "fwhm" => number(num(&["FWHM"])),
            "fwhm_arcsec" => number(num(&["FWHM"]).zip(scale).map(|(w, s)| w * s)),
            "eccentricity" => number(num(&["Eccentricity"])),
            "snr" => number(num(&["SNR"])),
            "background" => number(num(&["Background", "Median"])),
            "guiding_rms" => number(num(&["GuidingRMS"])),
            "analyzed" => Bool(scan.is_some() || spatial),
            "scan_hfr" => number(scan.and_then(|s| s.hfr)),
            "scan_stars" => number(scan.and_then(|s| s.star_count)),
            "dead_cell_fraction" => number(metrics.and_then(|s| s.dead_cell_fraction)),
            "bg_cell_spread" => number(metrics.and_then(|s| s.bg_cell_spread)),
            "transparency" => number(metrics.and_then(|s| s.transparency)),
            "extinction_cell_fraction" => number(metrics.and_then(|s| s.extinction_cell_fraction)),
            "bg_glow_max" => number(metrics.and_then(|s| s.bg_glow_max)),
            "quality" => number(score.map(|s| s.quality_score)),
            "temporal_anomaly_score" => number(score.map(|s| s.temporal_anomaly_score)),
            "flagged" => score.map_or(Missing, |s| Bool(!s.flags.is_empty())),
            "solved" => solution.map_or(Missing, |s| Bool(s.pixel_solved)),
            "solve_failed" => solution.map_or(Missing, |s| Bool(s.solve_failed)),
            "ra" => number(
                solved
                    .and_then(|s| s.solved_center_ra_deg)
                    .or_else(|| num(&["PsfGuardRaDeg"])),
            ),
            "dec" => number(
                solved
                    .and_then(|s| s.solved_center_dec_deg)
                    .or_else(|| num(&["PsfGuardDecDeg"])),
            ),
            "wcs_rotation" => number(solved.and_then(|s| s.field_rotation_deg)),
            "mirrored" => solved.and_then(|s| s.field_mirrored).map_or(Missing, Bool),
            "coord_sep" => number(solved.and_then(|s| s.separation_arcsec)),
            "east_offset_arcsec" => number(solved.and_then(|s| s.east_offset_arcsec)),
            "north_offset_arcsec" => number(solved.and_then(|s| s.north_offset_arcsec)),
            "target_in_frame" => solved.and_then(|s| s.target_in_frame).map_or(Missing, Bool),
            "drift_rate_arcsec_per_hour" => {
                number(pointing.and_then(|p| p.drift_rate_arcsec_per_hour))
            }
            "rotation_skew_deg" => number(pointing.and_then(|p| p.rotation_skew_deg)),
            "fov_w" | "fov_h" => number(
                scale
                    .zip(if name == "fov_w" {
                        geometry.map(|g| f64::from(g.1)).or(width)
                    } else {
                        geometry.map(|g| f64::from(g.2)).or(height)
                    })
                    .map(|(s, n)| s * n / 3600.),
            ),
            "calibration" => text(self.evidence.marks.get(&l.id).map(|m| m.0.as_str())),
            "calibration_codes" => text(self.evidence.marks.get(&l.id).map(|m| m.1.as_str())),
            "flat_group" => text(self.evidence.groups.get(&l.id).map(|g| g.0.as_str())),
            "flat_flagged" => self
                .evidence
                .groups
                .get(&l.id)
                .map_or(Missing, |g| Bool(g.1)),
            _ => self
                .flags
                .get(&l.id)
                .and_then(|v| v.as_array())
                .map_or(Missing, |flags| {
                    if flags.iter().any(|f| f == name) {
                        return Bool(true);
                    }
                    // A missing measurement cannot clear a flag that depends on it.
                    match name {
                        "possible_obstruction" if !spatial => Missing,
                        "off_target" | "stable_offset" | "pointing_jump" | "pointing_drift"
                        | "rotation_skew"
                            if solved.is_none() =>
                        {
                            Missing
                        }
                        "plate_solve_failed" if solution.is_none() => Missing,
                        _ => Bool(false),
                    }
                }),
        }
    }
}

/// Score a read-only catalog using its own cache directory when supplied.
/// The caller can select a database file without a running server.
pub fn offline_evidence(
    conn: &rusqlite::Connection,
    lights: &[Light],
    cache: Option<&std::path::Path>,
    roots: &[std::path::PathBuf],
) -> anyhow::Result<Evidence> {
    use crate::routes::sequence::{score, Sources};
    let store: psf_guard_quality::spatial_scan::SharedSpatialStore = Default::default();
    let astrometry = Default::default();
    let mut resolver = psf_guard_quality::acquisition_context::FramingResolver::new(conn)?;
    let mut expected_by_image = HashMap::new();
    let mut planned_rotation_by_image = HashMap::new();
    for (l, _, _) in lights {
        expected_by_image.insert(l.id, resolver.expected_for_grading(conn, l)?);
        planned_rotation_by_image.insert(
            l.id,
            resolver
                .expected_framing(conn, l)?
                .and_then(|f| f.rotation_deg),
        );
    }
    let mapped_sources = psf_guard_frames::remote_mappings::mapped_light_sources(
        conn,
        roots,
        lights.iter().map(|l| &l.0),
    )?;
    if let Some(dir) = cache {
        psf_guard_quality::spatial_scan::ensure_loaded(&store, dir)
    }
    let (sequences, _, metrics) = score(
        lights,
        Sources {
            spatial_store: &store,
            astrometry_cache_dir: cache,
            astrometry_evidence: &astrometry,
            expected_by_image,
            planned_rotation_by_image,
            mapped_sources,
        },
        Default::default(),
        true,
    );
    let scores = sequences
        .into_iter()
        .flat_map(|s| s.images)
        .map(|s| (s.image_id, s))
        .collect();
    Ok(Evidence {
        metrics,
        scores,
        ..Default::default()
    })
}

fn sky(
    name: &str,
    date: Option<i64>,
    center: Option<(f64, f64)>,
    m: &serde_json::Value,
) -> Option<f64> {
    use psf_guard_director_core::{
        ephemeris,
        night::planning_orientation,
        visibility::{observe, IcrsPosition, Site},
    };
    let ms = u64::try_from(date?).ok()?.checked_mul(1000)?;
    // Stay within the planning ephemeris's useful date range.
    if ms > 4_102_444_800_000 {
        return None;
    }
    if name == "moonillum" {
        return ephemeris::moon_illumination(ms);
    }
    let site = Site {
        latitude_degrees: m["PsfGuardSiteLatitude"].as_f64()?,
        longitude_degrees: m["PsfGuardSiteLongitude"].as_f64()?,
        elevation_meters: 0.,
    };
    if site.latitude_degrees == 0. && site.longitude_degrees == 0. {
        return None;
    }
    let position = center.map(|(ra_degrees, dec_degrees)| IcrsPosition {
        ra_degrees,
        dec_degrees,
    });
    let point = match name {
        "moonalt" => ephemeris::moon_at_site(ms, site)?,
        "moonsep" => {
            return Some(ephemeris::separation_degrees(
                position?,
                ephemeris::moon_at_site(ms, site)?,
            ))
        }
        _ => position?,
    };
    let observed = observe(point, site, planning_orientation(ms, ms), ms).ok()?;
    Some(if name == "azimuth" {
        observed.azimuth_degrees
    } else {
        observed.altitude_degrees
    })
}
