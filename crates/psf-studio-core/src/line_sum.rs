//! A luminance made from a picture's narrowband lines: one image that is
//! the lines added together while they are still linear, each at a weight.
//!
//! A narrowband picture has no luminance stack. The sum stands in for one:
//! it holds the light of every line, so gas that shines in one line alone
//! is not dark in it, and it is stretched on its own, apart from the
//! lines' colors.
//!
//! Each line is first brought to one level, hydrogen's: its sky is taken
//! off and its light is scaled so the brightest extended light is as
//! bright as hydrogen's. Equal weights then make the lines equally bright
//! in the sum, however faint a line was captured. The weights are then
//! either a person's, or measured: each line's signal over its noise, so a
//! clean line counts for more than a noisy one and every line adds the
//! same noise to the sum.
//!
//! The measurements read the medians of blocks of 8 by 8 pixels. A
//! block's median has far less noise than a pixel, and a star that covers
//! less than half of a block does not move it, so a field full of stars
//! measures as its sky and its extended light, not as its stars. PSF
//! Guard's own for now: Seiza has none.

use serde_json::Value;

/// The key of the Weighted sum step's setting that says where the weights come
/// from: [`MEASURED`] or [`MANUAL`].
pub const WEIGHTS_KEY: &str = "weights";

/// The weights are each line's signal over its noise, measured when the
/// picture is prepared.
pub const MEASURED: &str = "measured";

/// The weights are the step's own settings, one for each line by the
/// line's name (`ha`, `oiii`, `sii`).
pub const MANUAL: &str = "manual";

/// The lines a sum can hold, with the weight each starts at when a person
/// sets the weights: hydrogen and oxygen alike, and sulfur, usually the
/// noisiest, a little.
pub const LINES: [(&str, f64); 3] = [("ha", 0.45), ("oiii", 0.45), ("sii", 0.1)];

/// The side of the blocks of pixels the measurements read the medians of.
const BLOCK: usize = 8;

/// How many differences between neighboring pixels the noise is measured
/// from at most, spread evenly over the image.
const NOISE_SAMPLES: usize = 400_000;

/// The share of the blocks' medians that counts as sky: the darkest
/// twentieth are beneath it.
const SKY_QUANTILE: f64 = 0.05;

/// The share of the blocks' medians beneath the level that counts as the
/// line's bright extended light. The brightest hundredth, which bright
/// stars or a small core can fill, is above it.
const SIGNAL_QUANTILE: f64 = 0.99;

/// What one line measures as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    /// The line's sky level.
    pub sky: f32,
    /// How far above its sky the line's bright extended light is.
    pub signal: f32,
    /// The noise of one pixel, as a standard deviation.
    pub noise: f32,
}

impl Measured {
    /// The line's signal over its noise.
    pub fn signal_over_noise(&self) -> f32 {
        self.signal / self.noise
    }
}

/// The value a share `quantile` of `values` is beneath. `values` is
/// reordered.
fn quantile(values: &mut [f32], quantile: f64) -> f32 {
    let at = ((values.len() - 1) as f64 * quantile).round() as usize;
    *values.select_nth_unstable_by(at, f32::total_cmp).1
}

/// Measures one line: `samples`, an image `width` pixels wide. `None` for
/// an image with too few samples, with no light above its sky, or with no
/// noise to measure, such as a flat one.
pub fn measure(samples: &[f32], width: usize) -> Option<Measured> {
    if width == 0 || samples.is_empty() || !samples.len().is_multiple_of(width) {
        return None;
    }
    let height = samples.len() / width;
    let (across, down) = (width / BLOCK, height / BLOCK);
    // An image too small for blocks is measured by its pixels.
    let mut levels: Vec<f32> = if across * down < 64 {
        samples
            .iter()
            .copied()
            .filter(|sample| sample.is_finite())
            .collect()
    } else {
        let mut levels = Vec::with_capacity(across * down);
        let mut block = [0.0_f32; BLOCK * BLOCK];
        for by in 0..down {
            for bx in 0..across {
                for y in 0..BLOCK {
                    let row = (by * BLOCK + y) * width + bx * BLOCK;
                    block[y * BLOCK..(y + 1) * BLOCK].copy_from_slice(&samples[row..row + BLOCK]);
                }
                // A block with a pixel that has no sample is left out.
                if block.iter().all(|sample| sample.is_finite()) {
                    levels.push(quantile(&mut block, 0.5));
                }
            }
        }
        levels
    };
    if levels.len() < 16 {
        return None;
    }
    let sky = quantile(&mut levels, SKY_QUANTILE);
    let signal = quantile(&mut levels, SIGNAL_QUANTILE) - sky;

    // The noise, from the differences between neighbors in a row: the sky
    // and the extended light are nearly the same in two neighbors, so
    // their difference is noise, with twice one pixel's variance. The
    // median of the differences' sizes passes over the few that cross a
    // star's edge.
    let pairs = samples.len().saturating_sub(1);
    let step = (pairs / NOISE_SAMPLES).max(1);
    let mut differences: Vec<f32> = (0..pairs)
        .step_by(step)
        .filter(|at| (at + 1) % width != 0)
        .map(|at| (samples[at + 1] - samples[at]).abs())
        .filter(|difference| difference.is_finite())
        .collect();
    if differences.len() < 16 {
        return None;
    }
    // The median size of a difference of two samples with the same noise
    // is 0.6745 of the difference's standard deviation, which is the
    // square root of 2 times one sample's.
    let noise = quantile(&mut differences, 0.5) / (0.6745 * std::f32::consts::SQRT_2);
    (signal > 0.0 && noise > 0.0 && signal.is_finite() && noise.is_finite()).then_some(Measured {
        sky,
        signal,
        noise,
    })
}

/// The weights measured for lines that measure as `measured`: each line's
/// signal over its noise, as shares of 1.
pub fn measured_weights(measured: &[Measured]) -> Vec<f32> {
    let ratios: Vec<f32> = measured.iter().map(Measured::signal_over_noise).collect();
    let all: f32 = ratios.iter().sum();
    ratios.iter().map(|ratio| ratio / all).collect()
}

/// Whether a Weighted sum step with these `settings` takes a person's weights.
/// A step with no setting measures them.
pub fn is_manual(settings: &Value) -> bool {
    settings[WEIGHTS_KEY].as_str() == Some(MANUAL)
}

/// The weight a Weighted sum step with these `settings` gives the line
/// `line` (`ha`, `oiii` or `sii`) when a person sets the weights: the
/// step's own, or the one a new step starts with.
pub fn manual_weight(settings: &Value, line: &str) -> f64 {
    settings[line]
        .as_f64()
        .filter(|weight| weight.is_finite())
        .map(|weight| weight.max(0.0))
        .unwrap_or_else(|| {
            LINES
                .iter()
                .find(|(name, _)| *name == line)
                .map_or(0.0, |(_, weight)| *weight)
        })
}

/// `weights` as shares of 1, a weight beneath 0 as 0. `None` when none is
/// above 0, so there is nothing to add.
pub fn shares(weights: &[f64]) -> Option<Vec<f32>> {
    let weights: Vec<f64> = weights
        .iter()
        .map(|weight| {
            if weight.is_finite() {
                weight.max(0.0)
            } else {
                0.0
            }
        })
        .collect();
    let all: f64 = weights.iter().sum();
    (all > 0.0).then(|| weights.iter().map(|weight| (weight / all) as f32).collect())
}

/// The sum of `lines`, images of one size, each at its weight among
/// `weights`, shares of 1. Each line is brought to the level of the line
/// `level` first: its sky is taken off, and its light is scaled so its
/// bright extended light is as bright as that line's. The sum keeps that
/// line's sky, so it reads as a stack of that line does. A pixel with no
/// sample in a line that counts has none in the sum.
pub fn sum(lines: &[&[f32]], measured: &[Measured], weights: &[f32], level: usize) -> Vec<f32> {
    let to = measured[level];
    // Each line's gain, with its weight in it, and the level its sky is at.
    let terms: Vec<(&[f32], f32, f32)> = lines
        .iter()
        .zip(measured)
        .zip(weights)
        .filter(|(_, weight)| **weight > 0.0)
        .map(|((line, measured), weight)| {
            (*line, weight * to.signal / measured.signal, measured.sky)
        })
        .collect();
    (0..lines[level].len())
        .map(|at| {
            to.sky
                + terms
                    .iter()
                    .map(|(line, gain, sky)| gain * (line[at] - sky))
                    .sum::<f32>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 256;
    const HEIGHT: usize = 192;

    /// A line: a sky at `sky`, a soft blob `light` bright at its center,
    /// and noise of standard deviation `noise`.
    fn line(sky: f32, light: f32, center: (f32, f32), noise: f32, seed: u64) -> Vec<f32> {
        let mut state = seed;
        let mut uniform = move || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 40) as f32 + 0.5) / (1u64 << 24) as f32
        };
        (0..WIDTH * HEIGHT)
            .map(|at| {
                let (x, y) = ((at % WIDTH) as f32, (at / WIDTH) as f32);
                let far = ((x - center.0).powi(2) + (y - center.1).powi(2)) / (2.0 * 30.0 * 30.0);
                // A normal sample from two uniform ones.
                let normal =
                    (-2.0 * uniform().ln()).sqrt() * (2.0 * std::f32::consts::PI * uniform()).cos();
                sky + light * (-far).exp() + noise * normal
            })
            .collect()
    }

    #[test]
    fn a_line_measures_as_its_sky_its_light_and_its_noise() {
        let samples = line(0.02, 0.5, (128.0, 96.0), 0.01, 7);
        let measured = measure(&samples, WIDTH).unwrap();
        assert!((measured.sky - 0.02).abs() < 0.005, "{measured:?}");
        // The level a hundredth of the blocks are above is most of the way
        // up the blob.
        assert!(
            measured.signal > 0.3 && measured.signal < 0.5,
            "{measured:?}"
        );
        assert!((measured.noise - 0.01).abs() < 0.001, "{measured:?}");
        // A flat image has no light and no noise to measure.
        assert_eq!(measure(&vec![0.1; WIDTH * HEIGHT], WIDTH), None);
        assert_eq!(measure(&[], WIDTH), None);
    }

    /// A field full of small stars measures as its sky and its extended
    /// light: the stars do not count as signal, so a line is not scaled
    /// or weighted by how bright its stars are.
    #[test]
    fn stars_do_not_count_as_a_line_s_signal() {
        let plain = line(0.02, 0.1, (128.0, 96.0), 0.002, 7);
        let mut starry = plain.clone();
        // A star every 12 pixels each way, five times the blob's light.
        for cy in (6..HEIGHT).step_by(12) {
            for cx in (6..WIDTH).step_by(12) {
                for (dx, dy, share) in [(0, 0, 1.0), (1, 0, 0.5), (0, 1, 0.5), (1, 1, 0.3)] {
                    starry[(cy + dy) * WIDTH + cx + dx] += 0.5 * share;
                }
            }
        }
        let (plain, starry) = (
            measure(&plain, WIDTH).unwrap(),
            measure(&starry, WIDTH).unwrap(),
        );
        assert!(
            (starry.signal / plain.signal - 1.0).abs() < 0.05,
            "{starry:?} against {plain:?}"
        );
        assert!((starry.sky - plain.sky).abs() < 0.002);
        assert!((starry.noise / plain.noise - 1.0).abs() < 0.25);
    }

    #[test]
    fn a_cleaner_line_gets_the_larger_measured_weight() {
        let clean = measure(&line(0.02, 0.5, (128.0, 96.0), 0.005, 1), WIDTH).unwrap();
        let noisy = measure(&line(0.02, 0.5, (128.0, 96.0), 0.02, 2), WIDTH).unwrap();
        let weights = measured_weights(&[clean, noisy]);
        assert!((weights.iter().sum::<f32>() - 1.0).abs() < 1e-6);
        // Four times the noise at the same light: a quarter of the weight.
        assert!((weights[0] / weights[1] - 4.0).abs() < 0.4, "{weights:?}");
    }

    #[test]
    fn a_faint_line_is_as_bright_in_the_sum_as_a_bright_one() {
        // Hydrogen bright on the left, oxygen a tenth as bright on the
        // right, over another sky.
        let ha = line(0.02, 0.5, (64.0, 96.0), 0.002, 3);
        let oiii = line(0.005, 0.05, (192.0, 96.0), 0.0002, 4);
        let measured = [measure(&ha, WIDTH).unwrap(), measure(&oiii, WIDTH).unwrap()];
        let summed = sum(&[&ha, &oiii], &measured, &[0.5, 0.5], 0);
        let at = |x: usize, y: usize| summed[y * WIDTH + x];
        // Each blob's center is half as bright as hydrogen's alone, and
        // the sky is hydrogen's.
        assert!((at(64, 96) - (0.02 + 0.25)).abs() < 0.03, "{}", at(64, 96));
        assert!(
            (at(192, 96) - (0.02 + 0.25)).abs() < 0.03,
            "{}",
            at(192, 96)
        );
        assert!((at(128, 10) - 0.02).abs() < 0.01, "{}", at(128, 10));
    }

    #[test]
    fn a_line_at_no_weight_is_left_out_of_the_sum() {
        let ha = line(0.02, 0.5, (64.0, 96.0), 0.002, 5);
        let mut oiii = line(0.005, 0.05, (192.0, 96.0), 0.0002, 6);
        let measured = [measure(&ha, WIDTH).unwrap(), measure(&oiii, WIDTH).unwrap()];
        // A pixel oxygen has no sample of.
        oiii[10] = f32::NAN;
        let alone = sum(&[&ha, &oiii], &measured, &[1.0, 0.0], 0);
        assert!(alone
            .iter()
            .zip(&ha)
            .all(|(sum, ha)| (sum - ha).abs() < 1e-6));
        let both = sum(&[&ha, &oiii], &measured, &[0.5, 0.5], 0);
        assert!(both[10].is_nan() && both[11].is_finite());
    }

    #[test]
    fn a_step_s_weights_are_measured_unless_it_asks_for_a_person_s() {
        assert!(!is_manual(&Value::Null));
        assert!(!is_manual(&serde_json::json!({ "weights": "measured" })));
        let manual = serde_json::json!({ "weights": "manual", "oiii": 0.2, "sii": -1.0 });
        assert!(is_manual(&manual));
        // A weight the step leaves out is the one a new step starts with,
        // and one beneath 0 is 0.
        assert_eq!(manual_weight(&manual, "ha"), 0.45);
        assert_eq!(manual_weight(&manual, "oiii"), 0.2);
        assert_eq!(manual_weight(&manual, "sii"), 0.0);
        assert_eq!(shares(&[0.45, 0.45, 0.1]).unwrap(), [0.45, 0.45, 0.1]);
        assert_eq!(shares(&[2.0, 2.0]).unwrap(), [0.5, 0.5]);
        assert_eq!(shares(&[0.0, -1.0]), None);
    }
}
