//! Comets: finding one in Seiza's minor-body catalog, the track a stack made
//! on one follows, and where the comet lies in the finished stack.
//!
//! A stack made on a comet registers each frame on its stars, then moves it
//! by the comet's motion since the reference frame (Seiza's
//! [`seiza_stacking::StackOptions::comet`]). The track comes from the
//! comet's orbit, seen from the site in the reference's headers, placed on
//! the reference's plate solution. Only differences along the track move
//! frames, so an orbit that is off by a steady amount still stacks well;
//! [`seiza_stacking::CometFrame::nucleus_offset`] reports how far each
//! frame's nucleus missed.

use seiza::minor_bodies::{MinorBody, MinorBodyCatalog, MinorBodyKind};
use seiza_fits::HeaderValue;
use seiza_stacking::{CometTrack, ObservingSite};
use serde::{Deserialize, Serialize};

/// Seconds that Terrestrial Time runs ahead of UTC, since 2017. The
/// catalog's orbits take Julian dates in TT.
const TT_MINUS_UTC_SECONDS: f64 = 69.184;
/// Unix seconds at Julian date 0 is this many days before 1970.
const UNIX_EPOCH_JULIAN_DATE: f64 = 2_440_587.5;
/// How far a track reaches before the first frame and after the last, in
/// days. The track keeps its end rates beyond it.
const TRACK_MARGIN_DAYS: f64 = 1.0 / 24.0;
/// A track spans at least this long, in days, around a session whose frames
/// carry no times of their own.
const TRACK_HALF_SPAN_DAYS: f64 = 0.5;
/// The most comets a search lists.
pub const SEARCH_LIMIT: usize = 20;

/// The headers that record where a comet lies in a stack made on it. Seiza's
/// `stack --comet` writes the same cards, so `seiza color comet` reads a
/// PSF Guard stack as it reads its own. Pixels count from 0.
pub const STACKED_COMET_CARDS: [&str; 6] = [
    "CMTNUCX", "CMTNUCY", "CMTPTHX1", "CMTPTHY1", "CMTPTHX2", "CMTPTHY2",
];

/// The headers PSF Guard adds for its color pictures: the comet's motion in
/// the stack's pixels an hour, and the moment the stack holds it, as a
/// Julian date in UTC. A stack without them still joins its own channel,
/// but cannot be moved to another channel's moment.
pub const STACKED_COMET_MOTION_CARDS: [&str; 3] = ["CMTRATEX", "CMTRATEY", "CMTJD"];

/// Fold a name for matching: letter case and spaces do not count, so
/// "c/2025a6" finds "C/2025 A6 (Lemmon)".
fn fold(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The comets whose names contain `query`, letter case and spaces aside:
/// an exact name first, then the rest in catalog order, at most `limit`.
pub fn search<'a>(catalog: &'a MinorBodyCatalog, query: &str, limit: usize) -> Vec<&'a MinorBody> {
    let wanted = fold(query);
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<&MinorBody> = catalog
        .bodies()
        .iter()
        .filter(|body| body.kind == MinorBodyKind::Comet && fold(&body.name).contains(&wanted))
        .collect();
    found.sort_by_key(|body| fold(&body.name) != wanted);
    found.truncate(limit);
    found
}

/// Whether `query` is `name` itself or its designation without the
/// discoverers ("C/2025 A6" for "C/2025 A6 (Lemmon)"), letter case and
/// spaces aside.
pub fn is_exactly(name: &str, query: &str) -> bool {
    let (name, query) = (fold(name), fold(query));
    name == query || designation(&name) == query
}

/// The comet named `name`: the one whose name matches it exactly, letter
/// case and spaces aside, or else the only comet whose name contains it.
pub fn find<'a>(catalog: &'a MinorBodyCatalog, name: &str) -> Result<&'a MinorBody, String> {
    let wanted = fold(name);
    let comets: Vec<&MinorBody> = catalog
        .bodies()
        .iter()
        .filter(|body| body.kind == MinorBodyKind::Comet && fold(&body.name).contains(&wanted))
        .collect();
    if let Some(body) = comets.iter().find(|body| fold(&body.name) == wanted) {
        return Ok(body);
    }
    match comets.as_slice() {
        [body] => Ok(body),
        [] => Err(format!(
            "The minor-body catalog has no comet named like \"{name}\". Update the catalog under Settings › Seiza catalogs, or choose the comet again."
        )),
        several => Err(format!(
            "\"{name}\" matches {} comets in the minor-body catalog: {}. Choose one.",
            several.len(),
            several
                .iter()
                .take(5)
                .map(|body| body.name.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        )),
    }
}

/// The comet a target's name gives, when the name is exactly a comet's
/// name in the catalog, or its designation, letter case and spaces aside:
/// "C/2025 A6 (Lemmon)" and "C/2025 A6" both give C/2025 A6 (Lemmon).
pub fn named_by<'a>(catalog: &'a MinorBodyCatalog, target_name: &str) -> Option<&'a MinorBody> {
    let wanted = fold(target_name);
    if wanted.len() < 3 {
        return None;
    }
    catalog.bodies().iter().find(|body| {
        body.kind == MinorBodyKind::Comet && {
            let name = fold(&body.name);
            name == wanted || designation(&name) == wanted
        }
    })
}

/// A folded comet name without its discoverers: "c/2025a6(lemmon)" gives
/// "c/2025a6".
fn designation(folded: &str) -> &str {
    folded.split('(').next().unwrap_or(folded)
}

/// The comet's right ascension and declination in degrees, its magnitude,
/// and its distance in astronomical units, at Unix time `unix_seconds`, seen
/// from Earth's centre.
pub fn position_at(body: &MinorBody, unix_seconds: f64) -> Option<(f64, f64, f64, f64)> {
    MinorBodyCatalog::position_at(
        body,
        julian_date(unix_seconds) + TT_MINUS_UTC_SECONDS / 86_400.0,
    )
}

/// The Julian date (UTC) of Unix time `unix_seconds`.
pub fn julian_date(unix_seconds: f64) -> f64 {
    UNIX_EPOCH_JULIAN_DATE + unix_seconds / 86_400.0
}

/// The middle of an exposure as a Julian date in UTC, from its headers:
/// `DATE-AVG`, or else `DATE-OBS` (or `DATE-BEG`) and half the exposure.
/// The same reading Seiza gives a frame it stacks.
pub fn mid_exposure_julian_date(headers: &[(String, HeaderValue)]) -> Option<f64> {
    let card = |key: &str| {
        headers
            .iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
            .map(|(_, value)| value)
    };
    let time = |key: &str| {
        card(key)
            .and_then(|value| match value {
                HeaderValue::String(text) | HeaderValue::Raw(text) => {
                    seiza::field_objects::capture_julian_date(text)
                }
                _ => None,
            })
            .filter(|julian_date| julian_date.is_finite())
    };
    time("DATE-AVG").or_else(|| {
        let start = time("DATE-OBS").or_else(|| time("DATE-BEG"))?;
        let exposure = ["EXPTIME", "EXPOSURE", "XPOSURE"]
            .iter()
            .find_map(|key| card(key).and_then(HeaderValue::as_f64))
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            .unwrap_or(0.0);
        Some(start + exposure / 2.0 / 86_400.0)
    })
}

/// A comet's track on the reference frame's grid.
#[derive(Debug, Clone)]
pub struct PlacedTrack {
    pub track: CometTrack,
    /// The reference's mid-exposure, as a Julian date in UTC.
    pub reference_julian_date: f64,
    /// Where the track puts the nucleus in the reference, in its pixels.
    pub nucleus: (f64, f64),
    /// How far the comet moves in an hour, in reference pixels.
    pub pixels_per_hour: (f64, f64),
    /// Whether the positions are as seen from the site in the reference's
    /// headers; from Earth's centre otherwise.
    pub from_site: bool,
}

/// The track of `body` across the grid of `wcs`, the reference frame's plate
/// solution, read with the reference's `headers`.
///
/// `frame_times` are the frames' capture times in Unix seconds. The track
/// spans them with an hour to spare at each end, or half a day either side
/// of the reference when no frame has a time. Positions are as seen from the
/// site the reference's headers give (`SITELAT` and `SITELONG`), so the
/// track follows the comet's parallax through the night.
pub fn track_on_reference(
    body: &MinorBody,
    wcs: &seiza::Wcs,
    headers: &[(String, HeaderValue)],
    frame_times: &[i64],
) -> Result<PlacedTrack, String> {
    let reference_julian_date = mid_exposure_julian_date(headers).ok_or_else(|| {
        "The reference frame has no DATE-OBS or DATE-AVG header. A comet stack places each frame by the time it was taken.".to_string()
    })?;
    let times = frame_times
        .iter()
        .map(|seconds| julian_date(*seconds as f64))
        .chain([reference_julian_date]);
    let (first, last) = times.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), time| {
        (low.min(time), high.max(time))
    });
    let (start, end) = if frame_times.is_empty() {
        (
            reference_julian_date - TRACK_HALF_SPAN_DAYS,
            reference_julian_date + TRACK_HALF_SPAN_DAYS,
        )
    } else {
        (first - TRACK_MARGIN_DAYS, last + TRACK_MARGIN_DAYS)
    };
    let site = ObservingSite::from_headers(headers);
    let track = CometTrack::from_ephemeris(body, wcs, site, start, end).map_err(|error| {
        format!(
            "Could not place {} on the reference frame: {error}",
            body.name
        )
    })?;
    let nucleus = track.position_at(reference_julian_date);
    let pixels_per_hour = track.shift(reference_julian_date + 1.0 / 24.0, reference_julian_date);
    Ok(PlacedTrack {
        track,
        reference_julian_date,
        nucleus,
        pixels_per_hour,
        from_site: site.is_some(),
    })
}

/// Where a comet stack holds its comet, and the line its nucleus drew among
/// the stars while the frames were taken, in the stack's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StackedComet {
    /// The nucleus in the comet stack, where the reference frame has it.
    pub nucleus: (f64, f64),
    /// The ends of the line the nucleus drew across a stack of the same
    /// frames made on the stars.
    pub path: [(f64, f64); 2],
    /// How far the comet moves in an hour, in the stack's pixels, and the
    /// moment the stack holds it (the reference frame's mid-exposure, as a
    /// Julian date in UTC). Absent from a stack Seiza made on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<CometMotion>,
}

/// A comet's motion across a stack, and the moment the stack holds it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CometMotion {
    pub pixels_per_hour: (f64, f64),
    pub julian_date: f64,
}

impl CometMotion {
    /// How far the comet moves between the stack's moment and
    /// `julian_date`, in the stack's pixels.
    pub fn shift_to(&self, julian_date: f64) -> (f64, f64) {
        let hours = (julian_date - self.julian_date) * 24.0;
        (
            self.pixels_per_hour.0 * hours,
            self.pixels_per_hour.1 * hours,
        )
    }
}

impl StackedComet {
    /// The comet of a stack whose reference has the nucleus at `nucleus` and
    /// whose frames were moved by `shifts` ([`seiza_stacking::CometFrame::shift`]). A frame
    /// moved by a shift had its nucleus that far back from the reference's.
    pub fn of(nucleus: (f64, f64), shifts: impl IntoIterator<Item = (f64, f64)>) -> Self {
        let mut points = vec![nucleus];
        points.extend(
            shifts
                .into_iter()
                .map(|shift| (nucleus.0 - shift.0, nucleus.1 - shift.1)),
        );
        Self {
            nucleus,
            path: farthest_pair(&points),
            motion: None,
        }
    }

    /// The same comet with its motion recorded.
    pub fn moving(self, motion: CometMotion) -> Self {
        Self {
            motion: Some(motion),
            ..self
        }
    }

    /// The same comet on a grid `scale` times as fine, such as a stack
    /// binned for a preview (a scale under 1) or drizzled (over 1).
    pub fn scaled(self, scale: f64) -> Self {
        let scaled = |(x, y): (f64, f64)| ((x + 0.5) * scale - 0.5, (y + 0.5) * scale - 0.5);
        Self {
            nucleus: scaled(self.nucleus),
            path: self.path.map(scaled),
            motion: self.motion.map(|motion| CometMotion {
                pixels_per_hour: (
                    motion.pixels_per_hour.0 * scale,
                    motion.pixels_per_hour.1 * scale,
                ),
                ..motion
            }),
        }
    }

    /// The same comet after `map` moves every point, such as the reprojection
    /// that turns a stack north up.
    pub fn mapped(self, map: impl Fn((f64, f64)) -> (f64, f64)) -> Self {
        let nucleus = map(self.nucleus);
        Self {
            nucleus,
            path: self.path.map(&map),
            // The motion is the move of a point an hour along from the
            // nucleus; the map is smooth enough that one hour stands for the
            // session.
            motion: self.motion.map(|motion| {
                let along = map((
                    self.nucleus.0 + motion.pixels_per_hour.0,
                    self.nucleus.1 + motion.pixels_per_hour.1,
                ));
                CometMotion {
                    pixels_per_hour: (along.0 - nucleus.0, along.1 - nucleus.1),
                    ..motion
                }
            }),
        }
    }

    /// The header cards that record it, in [`STACKED_COMET_CARDS`] order.
    pub fn cards(&self) -> Vec<(String, HeaderValue)> {
        let values = [
            self.nucleus.0,
            self.nucleus.1,
            self.path[0].0,
            self.path[0].1,
            self.path[1].0,
            self.path[1].1,
        ];
        let motion = self.motion.map(|motion| {
            [
                motion.pixels_per_hour.0,
                motion.pixels_per_hour.1,
                motion.julian_date,
            ]
        });
        STACKED_COMET_CARDS
            .iter()
            .zip(values)
            .chain(
                motion
                    .iter()
                    .flat_map(|values| STACKED_COMET_MOTION_CARDS.iter().zip(*values)),
            )
            .map(|(key, value)| ((*key).to_string(), HeaderValue::Float(value)))
            .collect()
    }

    /// The comet recorded in `headers`, when they carry every card.
    pub fn from_cards(headers: &[(String, HeaderValue)]) -> Option<Self> {
        let value = |key: &str| {
            headers
                .iter()
                .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
                .and_then(|(_, value)| value.as_f64())
                .filter(|value| value.is_finite())
        };
        let [nx, ny, x1, y1, x2, y2] = STACKED_COMET_CARDS.map(value);
        let [rate_x, rate_y, julian_date] = STACKED_COMET_MOTION_CARDS.map(value);
        Some(Self {
            nucleus: (nx?, ny?),
            path: [(x1?, y1?), (x2?, y2?)],
            motion: rate_x
                .zip(rate_y)
                .zip(julian_date)
                .map(|((x, y), julian_date)| CometMotion {
                    pixels_per_hour: (x, y),
                    julian_date,
                }),
        })
    }
}

/// The two points of `points` farthest apart: the ends of a line the points
/// lie along. One point gives itself twice.
fn farthest_pair(points: &[(f64, f64)]) -> [(f64, f64); 2] {
    let mut best = [points[0], points[0]];
    let mut best_distance = 0.0;
    for (index, a) in points.iter().enumerate() {
        for b in &points[index + 1..] {
            let distance = (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2);
            if distance > best_distance {
                best_distance = distance;
                best = [*a, *b];
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comet(name: &str) -> MinorBody {
        MinorBody {
            kind: MinorBodyKind::Comet,
            name: name.into(),
            epoch_jd: 2_460_985.5,
            q_or_a: 0.53,
            eccentricity: 0.996,
            inclination_deg: 143.6,
            node_deg: 108.1,
            arg_perihelion_deg: 132.9,
            mean_anomaly_deg: 0.0,
            h_mag: 7.0,
            slope: 10.0,
        }
    }

    fn asteroid(name: &str) -> MinorBody {
        MinorBody {
            kind: MinorBodyKind::Asteroid,
            ..comet(name)
        }
    }

    fn catalog() -> MinorBodyCatalog {
        MinorBodyCatalog::new(vec![
            asteroid("(1) Ceres"),
            comet("C/2025 A6 (Lemmon)"),
            comet("349P/Lemmon"),
            comet("C/2025 R2 (SWAN)"),
        ])
    }

    #[test]
    fn a_full_name_or_its_designation_finds_one_comet() {
        let catalog = catalog();
        assert_eq!(
            find(&catalog, "c/2025 a6 (lemmon)").unwrap().name,
            "C/2025 A6 (Lemmon)"
        );
        assert_eq!(
            find(&catalog, "C/2025A6").unwrap().name,
            "C/2025 A6 (Lemmon)"
        );
        assert_eq!(find(&catalog, "SWAN").unwrap().name, "C/2025 R2 (SWAN)");
    }

    #[test]
    fn a_name_several_comets_share_lists_them() {
        let error = find(&catalog(), "Lemmon").unwrap_err();
        assert!(error.contains("matches 2 comets"), "{error}");
        assert!(error.contains("349P/Lemmon"), "{error}");
        assert!(find(&catalog(), "Ceres").unwrap_err().contains("no comet"));
    }

    #[test]
    fn a_search_lists_comets_only_with_an_exact_name_first() {
        let catalog = catalog();
        let names = |query: &str| {
            search(&catalog, query, SEARCH_LIMIT)
                .iter()
                .map(|body| body.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("lemmon"), ["C/2025 A6 (Lemmon)", "349P/Lemmon"]);
        assert_eq!(names("349p/lemmon"), ["349P/Lemmon"]);
        assert!(names("ceres").is_empty());
        assert!(names("  ").is_empty());
    }

    #[test]
    fn a_target_named_for_a_comet_gives_the_comet() {
        let catalog = catalog();
        assert_eq!(
            named_by(&catalog, "C/2025 A6 (Lemmon)").map(|body| body.name.as_str()),
            Some("C/2025 A6 (Lemmon)")
        );
        assert_eq!(
            named_by(&catalog, "c/2025 a6").map(|body| body.name.as_str()),
            Some("C/2025 A6 (Lemmon)")
        );
        assert!(named_by(&catalog, "Lemmon").is_none());
        assert!(named_by(&catalog, "M31").is_none());
    }

    #[test]
    fn mid_exposure_comes_from_date_avg_or_the_start_and_half_the_exposure() {
        let avg = [(
            "DATE-AVG".to_string(),
            HeaderValue::String("2025-10-12T12:22:31.667".into()),
        )];
        let start = [
            (
                "DATE-OBS".to_string(),
                HeaderValue::String("2025-10-12T12:22:16.667".into()),
            ),
            ("EXPTIME".to_string(), HeaderValue::Float(30.0)),
        ];
        let a = mid_exposure_julian_date(&avg).unwrap();
        let b = mid_exposure_julian_date(&start).unwrap();
        assert!((a - b).abs() * 86_400.0 < 0.01, "{a} {b}");
        assert!(mid_exposure_julian_date(&[]).is_none());
    }

    #[test]
    fn a_stacked_comet_spans_the_frames_and_round_trips_through_its_cards() {
        let stacked = StackedComet::of((100.0, 50.0), [(-4.0, 2.0), (6.0, -3.0)]);
        assert_eq!(stacked.nucleus, (100.0, 50.0));
        let mut ends = stacked.path.to_vec();
        ends.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(ends, [(94.0, 53.0), (104.0, 48.0)]);
        assert_eq!(StackedComet::from_cards(&stacked.cards()), Some(stacked));
        let half = stacked.scaled(0.5);
        assert_eq!(half.nucleus, (49.75, 24.75));
        assert!(StackedComet::from_cards(&stacked.cards()[..5]).is_none());

        // The motion rides along in cards of its own, scales with the grid
        // and turns with a map.
        let moving = stacked.moving(CometMotion {
            pixels_per_hour: (-176.0, 20.0),
            julian_date: 2_460_960.75,
        });
        assert_eq!(StackedComet::from_cards(&moving.cards()), Some(moving));
        assert_eq!(
            moving.scaled(0.5).motion.unwrap().pixels_per_hour,
            (-88.0, 10.0)
        );
        let turned = moving.mapped(|(x, y)| (-x, -y)).motion.unwrap();
        assert_eq!(turned.pixels_per_hour, (176.0, -20.0));
        assert_eq!(turned.julian_date, 2_460_960.75);
        let shift = moving.motion.unwrap().shift_to(2_460_960.75 + 0.5 / 24.0);
        assert!((shift.0 + 88.0).abs() < 1e-6 && (shift.1 - 10.0).abs() < 1e-6);
    }
}
