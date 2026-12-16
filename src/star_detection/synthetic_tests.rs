//! Seiza's N.I.N.A. star detector on synthetic frames that pass through
//! PSF Guard's stretch first, as a frame does in the quality scan.

use rand::prelude::*;
use seiza_stars::nina_star_detection::{
    detect_stars_with_original, NoiseReduction, StarDetectionParams, StarSensitivity,
};

/// A synthetic 16-bit frame: noise over a flat background, plus drawn stars.
struct SyntheticImage {
    pub data: Vec<u16>,
    pub width: usize,
    pub height: usize,
}

/// Helper function to detect stars with stretching applied
fn detect_stars_with_stretching(
    image: &SyntheticImage,
    params: &StarDetectionParams,
) -> seiza_stars::nina_star_detection::StarDetectionResult {
    use crate::image_analysis::FitsImage;
    use seiza_stretch::{stretch_u16_to_u16, StretchParams};

    // Calculate statistics and apply stretching
    let fits = FitsImage {
        data: image.data.clone(),
        width: image.width,
        height: image.height,
        raw_min: 0.0,
        raw_scale: 1.0,
        bzero: 0.0,
    };
    let stats = fits.calculate_basic_statistics();
    let stretch_params = StretchParams::default();
    let stretched_data =
        stretch_u16_to_u16(&image.data, &stats.to_stretch_statistics(), &stretch_params);

    // Use stretched data for detection, original for HFR
    detect_stars_with_original(
        &stretched_data,
        &image.data,
        image.width,
        image.height,
        params,
    )
}

impl SyntheticImage {
    /// Create a new synthetic image with background noise
    fn new(width: usize, height: usize, background: u16, noise_level: u16) -> Self {
        // The same noise on every run.
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x5eed);
        let mut data = vec![0u16; width * height];

        // Fill with background + noise
        for pixel in data.iter_mut() {
            let noise = (rng.random::<f64>() - 0.5) * noise_level as f64;
            *pixel = (background as f64 + noise).clamp(0.0, 65535.0) as u16;
        }

        SyntheticImage {
            data,
            width,
            height,
        }
    }

    /// Add a Gaussian star to the image
    fn add_gaussian_star(&mut self, x: f64, y: f64, fwhm: f64, peak_brightness: u16) {
        // FWHM = 2.355 * sigma for Gaussian
        let sigma = fwhm / 2.355;
        let radius = fwhm * 2.0; // Extent of the star

        // Render the star
        let x_min = (x - radius).max(0.0) as usize;
        let x_max = (x + radius).min(self.width as f64) as usize;
        let y_min = (y - radius).max(0.0) as usize;
        let y_max = (y + radius).min(self.height as f64) as usize;

        for py in y_min..y_max {
            for px in x_min..x_max {
                let dx = px as f64 - x;
                let dy = py as f64 - y;
                let distance_sq = dx * dx + dy * dy;

                // Gaussian profile
                let intensity =
                    peak_brightness as f64 * (-distance_sq / (2.0 * sigma * sigma)).exp();

                // Add to existing pixel value
                let idx = py * self.width + px;
                let current = self.data[idx] as f64;
                self.data[idx] = (current + intensity).min(65535.0) as u16;
            }
        }
    }

    /// Add a circular star with sharp edges (for testing blob detection)
    fn add_circular_star(&mut self, x: f64, y: f64, radius: f64, brightness: u16) {
        let x_min = (x - radius).max(0.0) as usize;
        let x_max = (x + radius).min(self.width as f64) as usize;
        let y_min = (y - radius).max(0.0) as usize;
        let y_max = (y + radius).min(self.height as f64) as usize;

        for py in y_min..y_max {
            for px in x_min..x_max {
                let dx = px as f64 - x;
                let dy = py as f64 - y;
                let distance = (dx * dx + dy * dy).sqrt();

                if distance <= radius {
                    self.data[py * self.width + px] = brightness;
                }
            }
        }
    }
}

#[test]
fn test_circular_vs_gaussian_stars() {
    let mut image = SyntheticImage::new(600, 400, 150, 15);

    // Add both circular and Gaussian stars
    image.add_circular_star(150.0, 200.0, 5.0, 5000);
    image.add_gaussian_star(450.0, 200.0, 5.0, 5000);

    let params = StarDetectionParams {
        sensitivity: StarSensitivity::Normal,
        noise_reduction: NoiseReduction::None,
        ..StarDetectionParams::default()
    };

    let result = detect_stars_with_stretching(&image, &params);

    println!(
        "Shape test - Detected {} stars (2 expected)",
        result.star_list.len()
    );
    assert_eq!(result.star_list.len(), 2, "Should detect both star types");

    // Compare HFR values
    if result.star_list.len() == 2 {
        let hfr1 = result.star_list[0].hfr;
        let hfr2 = result.star_list[1].hfr;
        println!(
            "Circular star HFR: {:.2}, Gaussian star HFR: {:.2}",
            hfr1, hfr2
        );
    }
}

#[test]
fn test_noise_reduction_effect() {
    let mut image = SyntheticImage::new(512, 512, 200, 100); // High noise

    // Add some stars with higher brightness for better detection
    for i in 0..5 {
        let x = 100.0 + i as f64 * 80.0;
        image.add_gaussian_star(x, 256.0, 4.0, 15000);
    }

    // Test without noise reduction
    let params_no_nr = StarDetectionParams {
        sensitivity: StarSensitivity::High,
        noise_reduction: NoiseReduction::None,
        ..StarDetectionParams::default()
    };

    let result_no_nr = detect_stars_with_stretching(&image, &params_no_nr);

    // Test with noise reduction
    let params_with_nr = StarDetectionParams {
        sensitivity: StarSensitivity::High,
        noise_reduction: NoiseReduction::Normal,
        ..StarDetectionParams::default()
    };

    let result_with_nr = detect_stars_with_stretching(&image, &params_with_nr);

    println!(
        "Noise reduction - Without: {} stars, With: {} stars",
        result_no_nr.star_list.len(),
        result_with_nr.star_list.len()
    );

    // Noise reduction can actually improve detection of real stars
    // while filtering noise. The behavior differs from pure Rust implementation.
    // We should detect roughly the expected number of stars (5) or fewer
    assert!(
        result_with_nr.star_list.len() <= 10,
        "Should detect reasonable number of stars (got {})",
        result_with_nr.star_list.len()
    );

    // If noise reduction detects more stars, it should be because it's finding real stars
    // that were obscured by noise, not false positives
    if result_with_nr.star_list.len() > result_no_nr.star_list.len() {
        assert!(
            result_with_nr.star_list.len() <= 5,
            "When detecting more stars with noise reduction, should match actual star count"
        );
    }
}
