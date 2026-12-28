//! Where a finished picture lies on the sky, found from its stars. A
//! finished picture says nothing about its pointing or scale, and is often
//! cropped, turned, resized or mirrored.

use super::AstrometryContext;
use image::DynamicImage;
use seiza::blind::BlindParams;
use seiza::detect::{detect_stars, DetectBackend, DetectConfig, DetectedStar};
use seiza::solve::{Solution, SolveHint, SolveLimits};
use std::borrow::Cow;

/// The longest side of the image that stars are looked for in first. A
/// large mosaic's bright stars are all there, and are found much sooner.
const REDUCED_SIDE: u32 = 4096;
/// The pixel scales tried, in arcseconds. The largest is that of a wide
/// field resized for a web page.
const SCALES: (f64, f64) = (0.1, 90.0);
/// The widths, in degrees, that a picture is tried at around a known
/// position, the likeliest first. Each covers a quarter more and less.
const WIDTHS: [f64; 9] = [1.0, 1.6, 0.6, 2.6, 0.38, 4.2, 0.24, 6.7, 10.0];

/// The sky that a picture is expected to show.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpectedSky {
    pub center: (f64, f64),
    /// How far from `center` the picture's own center may be, in degrees.
    pub radius_deg: f64,
}

/// Where a picture lies on the sky, on the zero-based pixel grid asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct PictureSolution {
    pub crval: (f64, f64),
    pub crpix: (f64, f64),
    pub cd: [[f64; 2]; 2],
    pub matched_stars: usize,
    pub rms_arcsec: f64,
}

/// Why a picture's place was not found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PictureUnsolved {
    /// The star catalog is not installed.
    NoStarCatalog,
    /// No solve matched its stars. What each solve reported is for the log.
    NotMatched { stars: usize, reasons: String },
}

impl AstrometryContext {
    /// Finds where `picture` lies on the sky from its stars alone: anywhere
    /// first, then around the `expected` sky at a range of scales. The
    /// second needs no blind index. The answer is for a copy of the picture
    /// of `grid` pixels, wide and high.
    pub fn solve_picture(
        &self,
        picture: &DynamicImage,
        grid: (u32, u32),
        expected: Option<ExpectedSky>,
        limits: &SolveLimits,
    ) -> Result<PictureSolution, PictureUnsolved> {
        let mut reasons = Vec::new();
        let mut most = 0;
        for (image, backend) in [
            (reduced(picture), DetectBackend::default()),
            (Cow::Borrowed(picture), DetectBackend::F32),
        ] {
            let stars = detect_stars(
                &image,
                &DetectConfig {
                    max_stars: 600,
                    backend,
                    ..Default::default()
                },
            );
            most = most.max(stars.len());
            let size = (image.width(), image.height());
            match self.match_picture(&stars, size, expected, limits) {
                Ok(solution) => return Ok(on_grid(&solution, size, grid)),
                Err(Unmatched::NoStarCatalog) => return Err(PictureUnsolved::NoStarCatalog),
                Err(Unmatched::Reasons(why)) => reasons.extend(why),
            }
            if limits.check().is_err() {
                break;
            }
        }
        Err(PictureUnsolved::NotMatched {
            stars: most,
            reasons: reasons.join("; "),
        })
    }

    fn match_picture(
        &self,
        stars: &[DetectedStar],
        size: (u32, u32),
        expected: Option<ExpectedSky>,
        limits: &SolveLimits,
    ) -> Result<Solution, Unmatched> {
        let catalog = self
            .load_star_catalog()
            .map_err(|_| Unmatched::NoStarCatalog)?;
        let mut reasons = Vec::new();
        match self.load_blind_index() {
            Ok(index) => {
                let params = BlindParams {
                    min_scale_arcsec_px: SCALES.0,
                    max_scale_arcsec_px: SCALES.1,
                    index_mag_limit: index.value.index_mag_limit(),
                    max_pattern_deg: index.value.max_pattern_deg(),
                    ..Default::default()
                };
                match seiza::blind::solve_blind_with_limits(
                    stars,
                    &*catalog.value,
                    &index.value,
                    &params,
                    size,
                    limits,
                ) {
                    Ok(solution) => return Ok(solution),
                    Err(error) => reasons.push(format!("anywhere: {error}")),
                }
            }
            Err(error) => reasons.push(format!("no blind index: {error}")),
        }
        let Some(expected) = expected else {
            return Err(Unmatched::Reasons(reasons));
        };
        let side = f64::from(size.0.max(size.1).max(1));
        for width in WIDTHS {
            let hint = SolveHint {
                center: expected.center,
                radius_deg: expected.radius_deg,
                scale_arcsec_px: width * 3600.0 / side,
                scale_tolerance: 0.27,
                sip_order: 0,
            };
            match seiza::solve::solve_with_limits(stars, &*catalog.value, &hint, size, limits) {
                Ok(solution) => return Ok(solution),
                Err(error) => reasons.push(format!("{width}° wide: {error}")),
            }
            if limits.check().is_err() {
                break;
            }
        }
        Err(Unmatched::Reasons(reasons))
    }
}

enum Unmatched {
    NoStarCatalog,
    Reasons(Vec<String>),
}

/// `picture` at no more than [`REDUCED_SIDE`] pixels a side.
fn reduced(picture: &DynamicImage) -> Cow<'_, DynamicImage> {
    if picture.width().max(picture.height()) <= REDUCED_SIDE {
        return Cow::Borrowed(picture);
    }
    Cow::Owned(picture.resize(
        REDUCED_SIDE,
        REDUCED_SIDE,
        image::imageops::FilterType::Triangle,
    ))
}

/// A solution of a copy of `solved` pixels, for one of `grid` pixels. Pixel
/// centers are whole numbers on both.
fn on_grid(solution: &Solution, solved: (u32, u32), grid: (u32, u32)) -> PictureSolution {
    let wcs = &solution.wcs;
    let x = f64::from(solved.0) / f64::from(grid.0);
    let y = f64::from(solved.1) / f64::from(grid.1);
    PictureSolution {
        crval: wcs.crval,
        crpix: ((wcs.crpix.0 + 0.5) / x - 0.5, (wcs.crpix.1 + 0.5) / y - 0.5),
        cd: wcs.cd.map(|[a, b]| [a * x, b * y]),
        matched_stars: solution.matched_stars,
        rms_arcsec: solution.rms_arcsec,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_solution_of_a_smaller_copy_gives_the_same_sky_on_the_full_grid() {
        for mirrored in [false, true] {
            let small = seiza::Wcs::from_center_scale_rotation(
                (83.0, 22.0),
                (499.5, 249.5),
                8.0,
                30.0,
                mirrored,
            );
            let solution = Solution {
                wcs: small.clone(),
                matched_stars: 40,
                rms_arcsec: 0.5,
                false_match_probability: 0.0,
                sip_rejected: None,
            };
            let full = on_grid(&solution, (1000, 500), (4000, 2000));
            let full = seiza::Wcs {
                crval: full.crval,
                crpix: full.crpix,
                cd: full.cd,
                sip: None,
            };
            assert!((full.scale_arcsec_per_px() - 2.0).abs() < 1e-9);
            // The corners of the picture, half a pixel outside its corner
            // pixels' centers.
            for (at_small, at_full) in [
                ((-0.5, -0.5), (-0.5, -0.5)),
                ((999.5, 499.5), (3999.5, 1999.5)),
            ] {
                let a = small.pixel_to_world(at_small.0, at_small.1);
                let b = full.pixel_to_world(at_full.0, at_full.1);
                assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn a_picture_without_a_star_catalog_says_so() {
        let folder = tempfile::tempdir().unwrap();
        let context = AstrometryContext::new(super::super::AstrometryConfig {
            data_dir: Some(folder.path().to_string_lossy().into_owned()),
            ..Default::default()
        });
        assert_eq!(
            context.solve_picture(
                &DynamicImage::new_rgb8(64, 48),
                (64, 48),
                None,
                &SolveLimits::default()
            ),
            Err(PictureUnsolved::NoStarCatalog)
        );
    }
}
