//! How the quality scan finds and measures a frame's stars, which
//! `analyze-fits --scan` measures through too: which detector runs, the
//! aperture photometry on unsaturated stars, and the sky noise.

use std::collections::HashMap;

use seiza_stars::nina_star_detection::detect_stars_with_original;
use seiza_stretch::stretch_u16_to_u16;

use crate::image_analysis::FitsImage;
use crate::photometry::CatalogStar;
use crate::star_detection::DetectionSettings;

/// Detected stars whose raw peak reaches this fraction of the frame's
/// brightest pixel are treated as saturated: a clipped core loses light, and
/// how much it loses grows with the seeing.
const SATURATION_FRACTION: f64 = 0.8;
/// Brightest unsaturated stars measured per frame for photometry.
const PHOTOMETRY_STARS: usize = 80;
/// Aperture radius and sky annulus, in multiples of the frame's HFR. Five
/// HFR holds nearly all of a star's light whatever the seeing; a fixed-shape
/// PSF fit did not (on one target's frames a β = 4 Moffat caught 7% less
/// than the aperture on sharp stars and 5% more on soft ones).
pub(crate) const APERTURE_HFR: f64 = 5.0;
pub(crate) const ANNULUS_INNER_HFR: f64 = 6.0;
pub(crate) const ANNULUS_OUTER_HFR: f64 = 8.0;

/// Edge of the central square the sky noise is measured in. Pixel noise
/// varies little across a frame, and a crop keeps the scan's memory flat.
const NOISE_CROP_PX: usize = 1024;

/// The Target Scheduler database records star count and HFR from N.I.N.A.'s
/// fast detector. Rescans must use the same detector family so sequence
/// baselines do not mix incompatible measurements.
pub const QUALITY_DETECTOR: &str = "nina_fast";
/// Recorded when N.I.N.A. Fast found no stars and HocusFocus found some:
/// the frame's count and HFR are HocusFocus's, on its scale, not Fast's.
/// The frame still scores on them, and reads as poor, rather than having
/// its stars go unmeasured.
pub const FALLBACK_DETECTOR: &str = "hocusfocus";
/// Recorded when the rig's star detection setting chose Hocus Focus: the
/// rig's N.I.N.A. measured with it, so its count and HFR are on the scale
/// the catalog records, and score in full. Not to be confused with
/// [`FALLBACK_DETECTOR`], whose HFR is only shown.
pub const PRIMARY_HOCUS_FOCUS_DETECTOR: &str = "hocusfocus_primary";

/// Stars the second detector must find to overrule a scan that found none;
/// fewer agrees with it.
const SECOND_OPINION_STARS: usize = 20;

/// Brightest raw pixel within `radius` of a detected star.
///
/// The detector's own peak is read on the stretched detection image, where
/// nearly every star sits at full scale, so saturation has to be judged on the
/// raw pixels.
fn raw_peak(fits: &FitsImage, x: f64, y: f64, radius: usize) -> u16 {
    let (cx, cy) = (x.round().max(0.0) as usize, y.round().max(0.0) as usize);
    let mut peak = 0;
    for row in cy.saturating_sub(radius)..(cy + radius + 1).min(fits.height) {
        for column in cx.saturating_sub(radius)..(cx + radius + 1).min(fits.width) {
            peak = peak.max(fits.data[row * fits.width + column]);
        }
    }
    peak
}

/// A detected star as photometry needs it: where it is, its HFR, and its
/// detector's flux in stored units, which ranks the stars.
pub(crate) struct StarPoint {
    position: (f64, f64),
    hfr: f64,
    flux: f64,
}

impl From<&seiza_stars::nina_star_detection::DetectedStar> for StarPoint {
    fn from(star: &seiza_stars::nina_star_detection::DetectedStar) -> Self {
        Self {
            position: star.position,
            hfr: star.hfr,
            flux: star.flux,
        }
    }
}

impl From<&seiza_stars::hocus_focus_star_detection::HocusFocusStar> for StarPoint {
    fn from(star: &seiza_stars::hocus_focus_star_detection::HocusFocusStar) -> Self {
        Self {
            position: star.position,
            hfr: star.hfr,
            flux: star.flux,
        }
    }
}

/// Measure the brightest unsaturated detected stars in a wide aperture with a
/// local sky annulus. Returns flux in ADU by index into `stars`.
///
/// A deep frame saturates hundreds of its brightest stars, so the measured
/// ones can come from far down the detection list. Stars whose annulus runs
/// off the frame are skipped.
pub(crate) fn measure_unsaturated_stars(
    fits: &FitsImage,
    stars: &[StarPoint],
    frame_max: f64,
    frame_hfr: f64,
) -> HashMap<usize, f64> {
    if !(frame_hfr.is_finite() && frame_hfr > 0.0) {
        return HashMap::new();
    }
    let guard = frame_max * SATURATION_FRACTION;
    let mut candidates: Vec<usize> = (0..stars.len())
        .filter(|&index| stars[index].flux > 0.0)
        .filter(|&index| {
            let (x, y) = stars[index].position;
            let radius = (stars[index].hfr * 1.5).ceil().max(2.0) as usize;
            f64::from(raw_peak(fits, x, y, radius)) < guard
        })
        .collect();
    candidates.sort_by(|&a, &b| stars[b].flux.total_cmp(&stars[a].flux));
    let aperture = (APERTURE_HFR * frame_hfr).max(4.0);
    let inner = (ANNULUS_INNER_HFR * frame_hfr).max(aperture + 1.0);
    let outer = (ANNULUS_OUTER_HFR * frame_hfr).max(inner + 2.0);
    candidates
        .into_iter()
        .take(PHOTOMETRY_STARS)
        .filter_map(|index| {
            let (x, y) = stars[index].position;
            let flux = aperture_flux(fits, x, y, aperture, inner, outer)? / fits.raw_scale;
            (flux.is_finite() && flux > 0.0).then_some((index, flux))
        })
        .collect()
}

/// Sum within `aperture` pixels of `(x, y)` minus the median of the
/// `inner..outer` annulus, in stored units. `None` near the frame edge.
pub(crate) fn aperture_flux(
    fits: &FitsImage,
    x: f64,
    y: f64,
    aperture: f64,
    inner: f64,
    outer: f64,
) -> Option<f64> {
    let reach = outer.ceil() as usize + 1;
    let (cx, cy) = (x.round(), y.round());
    if cx < reach as f64
        || cy < reach as f64
        || cx + reach as f64 >= fits.width as f64
        || cy + reach as f64 >= fits.height as f64
    {
        return None;
    }
    let (cx, cy) = (cx as usize, cy as usize);
    let mut sum = 0.0;
    let mut pixels = 0usize;
    let mut sky = Vec::new();
    for row in cy - reach..=cy + reach {
        for column in cx - reach..=cx + reach {
            let distance = (column as f64 - x).hypot(row as f64 - y);
            let value = f64::from(fits.data[row * fits.width + column]);
            if distance <= aperture {
                sum += value;
                pixels += 1;
            } else if distance > inner && distance <= outer {
                sky.push(value);
            }
        }
    }
    if sky.len() < 16 {
        return None;
    }
    sky.sort_by(f64::total_cmp);
    let background = sky[sky.len() / 2];
    Some(sum - background * pixels as f64)
}

/// Pixel-to-pixel sky noise in ADU, measured by Seiza on the central crop.
pub(crate) fn sky_noise_adu(fits: &FitsImage) -> Option<f64> {
    let width = fits.width.min(NOISE_CROP_PX);
    let height = fits.height.min(NOISE_CROP_PX);
    let (x0, y0) = ((fits.width - width) / 2, (fits.height - height) / 2);
    let mut samples = Vec::with_capacity(width * height);
    for row in y0..y0 + height {
        let start = row * fits.width + x0;
        samples.extend(
            fits.data[start..start + width]
                .iter()
                .map(|&value| (f64::from(value) / fits.raw_scale) as f32),
        );
    }
    let image = seiza_stacking::LinearImage::new(width, height, 1, samples).ok()?;
    let noise = f64::from(*seiza_stacking::frame_noise(&image)?.first()?);
    (noise.is_finite() && noise > 0.0).then_some(noise)
}

/// A frame's stars as the quality scan measures them, and the detector
/// whose name they are recorded under.
pub struct FrameStars {
    pub detector: &'static str,
    pub star_count: usize,
    pub avg_hfr: f64,
    pub positions: Vec<(f64, f64)>,
    /// Stars with a flux, unsorted.
    pub stars: Vec<CatalogStar>,
}

/// Detect and measure a frame's stars with `detection`: Hocus Focus as the
/// rig's detector, or N.I.N.A.'s, with Hocus Focus standing in where
/// N.I.N.A.'s finds none. The quality scan and `analyze-fits --scan` both
/// measure through here.
pub fn measure_frame_stars(
    fits: &FitsImage,
    stats: &crate::image_analysis::ImageStatistics,
    detection: &DetectionSettings,
    image_scale_arcsec: Option<f64>,
) -> FrameStars {
    // Stars from Hocus Focus, as the rig's primary detector or as the
    // stand-in where N.I.N.A.'s found none, under the detector name given.
    // As the rig's detector, its stars are measured in an aperture for the
    // zero point, as N.I.N.A.'s are. As the stand-in, they are not.
    let hocus_focus_stars =
        |found: &seiza_stars::hocus_focus_star_detection::HocusFocusDetectionResult,
         detector: &'static str| {
            let positions: Vec<(f64, f64)> = found.stars.iter().map(|s| s.position).collect();
            let aperture_fluxes = if detector == PRIMARY_HOCUS_FOCUS_DETECTOR {
                let points: Vec<StarPoint> = found.stars.iter().map(StarPoint::from).collect();
                measure_unsaturated_stars(fits, &points, stats.max, found.average_hfr)
            } else {
                HashMap::new()
            };
            // HocusFocus fluxes are background-subtracted sums in stored
            // units.
            let stars: Vec<CatalogStar> = found
                .stars
                .iter()
                .enumerate()
                .filter(|(_, s)| s.flux > 0.0)
                .map(|(index, s)| CatalogStar {
                    x: s.position.0,
                    y: s.position.1,
                    flux: s.flux / fits.raw_scale,
                    aperture_flux: aperture_fluxes.get(&index).copied(),
                })
                .collect();
            (
                detector,
                found.stars.len(),
                found.average_hfr,
                positions,
                stars,
            )
        };
    let (detector, star_count, avg_hfr, positions, stars) = if let Some(params) =
        detection.hocus_focus_params(image_scale_arcsec)
    {
        let found = seiza_stars::hocus_focus_star_detection::detect_stars_hocus_focus(
            &fits.data,
            fits.width,
            fits.height,
            &params,
        );
        hocus_focus_stars(&found, PRIMARY_HOCUS_FOCUS_DETECTOR)
    } else {
        let params = detection
            .nina_params(image_scale_arcsec)
            .unwrap_or_default();
        let stretch_params = detection.stretch_params();
        let stretched =
            stretch_u16_to_u16(&fits.data, &stats.to_stretch_statistics(), &stretch_params);
        let result =
            detect_stars_with_original(&stretched, &fits.data, fits.width, fits.height, &params);
        // No stars is a strong verdict that condemns a frame. Ask the second
        // detector before recording it: when that one finds stars, Fast
        // missed them, and the frame is poor rather than starless. Its count
        // and HFR are recorded under its own name, on its own scale.
        let fallback = if result.star_list.is_empty() {
            // Hocus Focus 3's preset for the rig class the image scale gives,
            // as before; no second header read.
            let second = DetectionSettings::HocusFocus {
                version: crate::star_detection::HocusFocusVersion::V3,
                knobs: None,
            }
            .hocus_focus_params(image_scale_arcsec)
            .expect("Hocus Focus settings give Hocus Focus parameters");
            let found = seiza_stars::hocus_focus_star_detection::detect_stars_hocus_focus(
                &fits.data,
                fits.width,
                fits.height,
                &second,
            );
            (found.stars.len() >= SECOND_OPINION_STARS).then_some(found)
        } else {
            None
        };
        match &fallback {
            Some(found) => {
                tracing::info!(
                    stars = found.stars.len(),
                    "N.I.N.A. Fast found no stars; recording HocusFocus's measurement instead"
                );
                hocus_focus_stars(found, FALLBACK_DETECTOR)
            }
            None => {
                let positions: Vec<(f64, f64)> =
                    result.star_list.iter().map(|s| s.position).collect();
                // N.I.N.A. measures each accepted star on the full-resolution
                // original. Convert its background-subtracted aperture flux
                // from stored units to physical ADU for cross-frame
                // photometry.
                let points: Vec<StarPoint> = result.star_list.iter().map(StarPoint::from).collect();
                let aperture_fluxes =
                    measure_unsaturated_stars(fits, &points, stats.max, result.average_hfr);
                let stars: Vec<CatalogStar> = result
                    .star_list
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.flux > 0.0)
                    .map(|(index, s)| CatalogStar {
                        x: s.position.0,
                        y: s.position.1,
                        flux: s.flux / fits.raw_scale,
                        aperture_flux: aperture_fluxes.get(&index).copied(),
                    })
                    .collect();
                (
                    QUALITY_DETECTOR,
                    result.star_list.len(),
                    result.average_hfr,
                    positions,
                    stars,
                )
            }
        }
    };
    FrameStars {
        detector,
        star_count,
        avg_hfr,
        positions,
        stars,
    }
}
