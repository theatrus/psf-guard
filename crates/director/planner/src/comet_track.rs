//! Comet targets in Director programs.
//!
//! A plan target is a comet when the catalog says so: its name is a comet's
//! name in Seiza's minor-body catalog, or someone marked it as one on the
//! Stacks page (see `psf_guard::server::comets`). Its program carries the
//! comet's track over the program's span, so the Director plugin points at
//! the comet's position when it slews. Target Scheduler cannot follow a
//! moving target, so activation refuses a comet target on a rig that runs
//! Target Scheduler.
//!
//! Positions are as seen from Earth's centre. From a site the comet sits up
//! to about 18 arcseconds away for a comet half an astronomical unit off,
//! well inside what slew and center corrects.

use psf_guard_director_core::program::{Target, TrackPoint, MAS_PER_DEGREE, MAX_TRACK_POINTS};
use psf_guard_director_core::windows::Interval;
use rusqlite::{Connection, OptionalExtension};
use seiza::minor_bodies::{MinorBody, MinorBodyCatalog};
use std::sync::Arc;

/// The same tangent-plane displacement for activation and night previews.
pub fn panel_offset(
    origin: psf_guard_director_core::visibility::IcrsPosition,
    aim: psf_guard_director_core::visibility::IcrsPosition,
) -> Option<[i32; 2]> {
    let offset = psf_guard_director_core::framing::TangentPlane::at(origin)
        .ok()?
        .project(aim)?
        .map(|d| d * f64::from(MAS_PER_DEGREE));
    offset
        .iter()
        .all(|v| v.is_finite() && v.abs() <= f64::from(i32::MAX))
        .then(|| offset.map(|v| v.round() as i32))
}

/// How far apart a track's points are.
const TRACK_STEP_MS: u64 = 15 * 60 * 1000;

/// The minor-body catalog for comet targets, or why it could not be read.
#[derive(Clone)]
pub struct CometOrbits {
    catalog: Result<Arc<MinorBodyCatalog>, String>,
}

impl CometOrbits {
    pub fn load(astrometry: &psf_guard_quality::astrometry::AstrometryContext) -> Self {
        Self {
            catalog: astrometry.minor_body_catalog(),
        }
    }

    /// No catalog: every target is a fixed target, and a target marked as a
    /// comet cannot be followed.
    #[cfg(any(test, feature = "test-support"))]
    pub fn none() -> Self {
        Self {
            catalog: Err("no minor-body catalog".into()),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn from_catalog(catalog: MinorBodyCatalog) -> Self {
        Self {
            catalog: Ok(Arc::new(catalog)),
        }
    }

    /// The comet the catalog target with `guid` is, by its mark or its
    /// name; `None` for a fixed target.
    pub fn comet_of(&self, connection: &Connection, guid: &str) -> Result<Option<String>, String> {
        let id: Option<i32> = connection
            .query_row("SELECT Id FROM target WHERE guid = ?1", [guid], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|error| error.to_string())?;
        let Some(id) = id else {
            return Ok(None);
        };
        let catalog = self.catalog.as_deref().map_err(String::as_str);
        psf_guard_frames::comet_targets::target_comet(
            connection,
            catalog,
            psf_stacking::ids::TargetId(id),
        )
        .map(|comet| comet.comet)
        .map_err(|error| error.to_string())
    }

    /// The comet a plan target named `name` is, when its name is a comet's.
    pub fn named_comet(&self, name: &str) -> Option<String> {
        let catalog = self.catalog.as_deref().ok()?;
        psf_stacking::comet::named_by(catalog, name).map(|body| body.name.clone())
    }

    fn body(&self, comet: &str) -> Result<&MinorBody, String> {
        let catalog = self.catalog.as_deref().map_err(|error| {
            format!("{comet} cannot be followed: the minor-body catalog is not available ({error}). Install it under Settings › Seiza catalogs.")
        })?;
        psf_stacking::comet::find(catalog, comet)
    }

    /// Give `target` the track of `comet` over `span`, one point every
    /// quarter hour and one at each end, and the comet's position at the
    /// span's middle as its fixed position.
    pub fn follow(
        &self,
        target: &mut Target,
        comet: &str,
        span: Interval,
        offset_mas: [i32; 2],
    ) -> Result<(), String> {
        let body = self.body(comet)?;
        // Keep the live cadence for short tracks. Longer multi-night previews
        // spread the point budget over all nights, including the last endpoint.
        let step = TRACK_STEP_MS.max(
            span.end_ms
                .saturating_sub(span.start_ms)
                .div_ceil((MAX_TRACK_POINTS - 1) as u64),
        );
        let mut times: Vec<u64> = (span.start_ms..span.end_ms)
            .step_by(step as usize)
            .collect();
        times.push(span.end_ms.max(span.start_ms + 1));
        let point = |at_ms: u64| -> Result<TrackPoint, String> {
            let (ra, dec, _, _) = psf_stacking::comet::position_at(body, at_ms as f64 / 1000.0)
                .ok_or_else(|| format!("The orbit of {comet} could not be propagated."))?;
            // The track is the camera aim. Apply the saved panel offset at
            // every sample, so planning, centering and capture use one path.
            let center = psf_guard_director_core::framing::TangentPlane::at(
                psf_guard_director_core::visibility::IcrsPosition {
                    ra_degrees: ra.rem_euclid(360.0),
                    dec_degrees: dec,
                },
            )
            .map_err(|_| format!("Invalid position for {comet}."))?
            .deproject(offset_mas.map(|v| f64::from(v) / f64::from(MAS_PER_DEGREE)));
            let (ra, dec) = (center.ra_degrees, center.dec_degrees);
            Ok(TrackPoint {
                at_ms,
                icrs_ra_mas: (ra.rem_euclid(360.0) * f64::from(MAS_PER_DEGREE)).round() as u32
                    % (360 * MAS_PER_DEGREE),
                icrs_dec_mas: (dec * f64::from(MAS_PER_DEGREE)).round() as i32,
            })
        };
        let track = times
            .into_iter()
            .map(point)
            .collect::<Result<Vec<_>, _>>()?;
        let middle = point(span.start_ms + (span.end_ms.saturating_sub(span.start_ms)) / 2)?;
        target.icrs_ra_mas = middle.icrs_ra_mas;
        target.icrs_dec_mas = middle.icrs_dec_mas;
        target.track = Some(track);
        Ok(())
    }

    /// Where `comet` is at `at_ms`, seen from Earth's centre.
    #[cfg(any(test, feature = "test-support"))]
    pub fn position_at(
        &self,
        comet: &str,
        at_ms: u64,
    ) -> Result<psf_guard_director_core::visibility::IcrsPosition, String> {
        let body = self.body(comet)?;
        let (ra, dec, _, _) = psf_stacking::comet::position_at(body, at_ms as f64 / 1000.0)
            .ok_or_else(|| format!("The orbit of {comet} could not be propagated."))?;
        Ok(psf_guard_director_core::visibility::IcrsPosition {
            ra_degrees: ra.rem_euclid(360.0),
            dec_degrees: dec,
        })
    }

    /// How fast `comet` moves across the sky at `at_ms`, in arcseconds an
    /// hour.
    pub fn arcseconds_per_hour(&self, comet: &str, at_ms: u64) -> Result<f64, String> {
        let body = self.body(comet)?;
        let at = |ms: u64| {
            psf_stacking::comet::position_at(body, ms as f64 / 1000.0)
                .ok_or_else(|| format!("The orbit of {comet} could not be propagated."))
        };
        let (ra0, dec0, _, _) = at(at_ms)?;
        let (ra1, dec1, _, _) = at(at_ms + 3_600_000)?;
        Ok(separation_degrees(ra0, dec0, ra1, dec1) * 3600.0)
    }

    /// What the comet's motion does to an exposure of `exposure_seconds`
    /// on a rig with `pixel_scale_arcsec`, when the comet moves a pixel or
    /// more during it: frames stacked on the comet then show the nucleus as
    /// a short streak.
    pub fn trail_warning(
        &self,
        comet: &str,
        at_ms: u64,
        exposure_seconds: f64,
        pixel_scale_arcsec: Option<f64>,
    ) -> Option<String> {
        let rate = self.arcseconds_per_hour(comet, at_ms).ok()?;
        let scale = pixel_scale_arcsec.filter(|scale| *scale > 0.0)?;
        let pixels = rate * exposure_seconds / 3600.0 / scale;
        if pixels < 1.0 {
            return None;
        }
        let within_a_pixel = (3600.0 * scale / rate).floor();
        Some(format!(
            "{comet} moves about {pixels:.1} pixels during a {exposure_seconds:.0} s exposure on this rig. The nucleus streaks in each frame; exposures of {within_a_pixel:.0} s or shorter keep it within a pixel."
        ))
    }
}

fn separation_degrees(ra0: f64, dec0: f64, ra1: f64, dec1: f64) -> f64 {
    let (ra0, dec0, ra1, dec1) = (
        ra0.to_radians(),
        dec0.to_radians(),
        ra1.to_radians(),
        dec1.to_radians(),
    );
    let half = ((dec1 - dec0) / 2.0).sin().powi(2)
        + dec0.cos() * dec1.cos() * ((ra1 - ra0) / 2.0).sin().powi(2);
    (2.0 * half.sqrt().min(1.0).asin()).to_degrees()
}

#[cfg(test)]
mod tests {
    use super::*;
    use seiza::minor_bodies::MinorBodyKind;

    /// C/2025 A6 (Lemmon)'s orbit, near enough for a track.
    fn lemmon() -> CometOrbits {
        CometOrbits::from_catalog(MinorBodyCatalog::new(vec![MinorBody {
            kind: MinorBodyKind::Comet,
            name: "C/2025 A6 (Lemmon)".into(),
            epoch_jd: 2_460_985.5,
            q_or_a: 0.53,
            eccentricity: 0.996,
            inclination_deg: 143.6,
            node_deg: 108.1,
            arg_perihelion_deg: 132.9,
            mean_anomaly_deg: 0.0,
            h_mag: 7.0,
            slope: 10.0,
        }]))
    }

    fn fixed() -> Target {
        Target {
            id: "target-1".into(),
            name: "C/2025 A6 (Lemmon)".into(),
            icrs_ra_mas: 0,
            icrs_dec_mas: 0,
            position_angle_mas: None,
            track: None,
        }
    }

    #[test]
    fn a_comet_target_carries_its_track_over_the_program() {
        // 2025-10-12, a day.
        let span = Interval {
            start_ms: 1_760_230_000_000,
            end_ms: 1_760_230_000_000 + 86_400_000,
        };
        let mut target = fixed();
        lemmon()
            .follow(&mut target, "C/2025 A6 (Lemmon)", span, [0, 0])
            .unwrap();
        let track = target.track.as_deref().unwrap();
        assert_eq!(track.first().unwrap().at_ms, span.start_ms);
        assert_eq!(track.last().unwrap().at_ms, span.end_ms);
        assert_eq!(track.len(), 97);
        assert!(track.windows(2).all(|pair| pair[0].at_ms < pair[1].at_ms));
        // The fixed position is the track's middle, and the program accepts
        // the track.
        let middle = target.position_at(span.start_ms + 43_200_000);
        assert!((target.position().ra_degrees - middle.ra_degrees).abs() < 1e-6);
        psf_guard_director_core::program::validate_target(&target).unwrap();
        // The comet moved over the day.
        let (first, last) = (track[0], track[track.len() - 1]);
        assert_ne!(
            (first.icrs_ra_mas, first.icrs_dec_mas),
            (last.icrs_ra_mas, last.icrs_dec_mas)
        );
    }

    #[test]
    fn a_month_of_preview_follows_the_comet_through_the_last_night() {
        let span = Interval {
            start_ms: 1_760_230_000_000,
            end_ms: 1_760_230_000_000 + 31 * 86_400_000,
        };
        let mut target = fixed();
        let orbits = lemmon();
        let name = "C/2025 A6 (Lemmon)";
        orbits.follow(&mut target, name, span, [0, 0]).unwrap();
        let track = target.track.as_ref().unwrap();
        assert!(track.len() <= MAX_TRACK_POINTS);
        assert_eq!(track.last().unwrap().at_ms, span.end_ms);
        let last = orbits.position_at(name, span.end_ms).unwrap();
        assert!((target.position_at(span.end_ms).ra_degrees - last.ra_degrees).abs() < 1e-6);
    }

    #[test]
    fn every_sample_preserves_the_off_center_panel_on_the_moving_sky() {
        let span = Interval {
            start_ms: 1_760_230_000_000,
            end_ms: 1_760_230_000_000 + 86_400_000,
        };
        let mut nucleus = fixed();
        let mut panel = fixed();
        let orbits = lemmon();
        orbits
            .follow(&mut nucleus, "C/2025 A6 (Lemmon)", span, [0, 0])
            .unwrap();
        orbits
            .follow(
                &mut panel,
                "C/2025 A6 (Lemmon)",
                span,
                [1_800_000, -900_000],
            )
            .unwrap();
        for sample in nucleus.track.as_ref().unwrap() {
            let origin = nucleus.position_at(sample.at_ms);
            let measured = panel_offset(origin, panel.position_at(sample.at_ms)).unwrap();
            assert!((measured[0] - 1_800_000).abs() <= 2);
            assert!((measured[1] + 900_000).abs() <= 2);
            let offset = psf_guard_director_core::framing::TangentPlane::at(origin)
                .unwrap()
                .project(panel.position_at(sample.at_ms))
                .unwrap();
            assert!((offset[0] - 0.5).abs() < 1e-6 && (offset[1] + 0.25).abs() < 1e-6);
        }
    }

    #[test]
    fn a_comet_is_named_and_its_rate_measured() {
        let orbits = lemmon();
        assert_eq!(
            orbits.named_comet("C/2025 A6").as_deref(),
            Some("C/2025 A6 (Lemmon)")
        );
        assert_eq!(orbits.named_comet("M 31"), None);
        let rate = orbits
            .arcseconds_per_hour("C/2025 A6 (Lemmon)", 1_760_230_000_000)
            .unwrap();
        assert!(rate > 1.0 && rate < 3600.0, "{rate}");
    }

    #[test]
    fn a_long_exposure_on_a_fast_comet_is_warned_about() {
        let orbits = lemmon();
        let at = 1_760_230_000_000;
        let rate = orbits
            .arcseconds_per_hour("C/2025 A6 (Lemmon)", at)
            .unwrap();
        // One pixel of motion takes this long at 2 arcseconds a pixel.
        let one_pixel = 3600.0 * 2.0 / rate;
        let warning = orbits
            .trail_warning("C/2025 A6 (Lemmon)", at, one_pixel * 3.0, Some(2.0))
            .unwrap();
        assert!(warning.contains("moves about 3.0 pixels"), "{warning}");
        assert_eq!(
            orbits.trail_warning("C/2025 A6 (Lemmon)", at, one_pixel * 0.5, Some(2.0)),
            None
        );
        // Without the rig's optics there is no pixel to measure against.
        assert_eq!(
            orbits.trail_warning("C/2025 A6 (Lemmon)", at, 600.0, None),
            None
        );
    }

    #[test]
    fn without_the_catalog_a_comet_cannot_be_followed() {
        let error = CometOrbits::none()
            .follow(
                &mut fixed(),
                "C/2025 A6 (Lemmon)",
                Interval {
                    start_ms: 0,
                    end_ms: 1,
                },
                [0, 0],
            )
            .unwrap_err();
        assert!(error.contains("Settings › Seiza catalogs"), "{error}");
        assert_eq!(CometOrbits::none().named_comet("C/2025 A6 (Lemmon)"), None);
    }
}
