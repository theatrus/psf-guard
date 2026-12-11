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
//!
//! # A sum of luminance, red, green and blue
//!
//! The same step adds a picture's broadband stacks: luminance, red, green
//! and blue as a super luminance, or red, green and blue alone as a
//! synthetic luminance for a picture with no luminance stack. The stacks
//! show the same light, so the sum has less noise than any one of them.
//!
//! These stacks are brought together another way than the lines. Each is
//! fitted to the stack the sum is named for ([`crate::linear_fit`]), so
//! every structure in it, its stars included, is as bright as in that
//! stack and its sky is at that stack's level. The measured weights are
//! then one over each fitted stack's noise squared, which gives the sum
//! the least noise the stacks allow.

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

/// The broadband stacks a sum can hold, with the weight each starts at
/// when a person sets the weights: luminance, usually the deepest, the
/// most.
pub const BROADBAND: [(&str, f64); 4] = [
    ("luminance", 0.4),
    ("red", 0.2),
    ("green", 0.2),
    ("blue", 0.2),
];

/// Every input a sum can hold, with the weight it starts at when a person
/// sets the weights: the lines, then the broadband stacks.
pub fn inputs() -> impl Iterator<Item = (&'static str, f64)> {
    LINES.into_iter().chain(BROADBAND)
}

/// How a sum brings its inputs together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Narrowband lines: each is brought to the brightness of the line the
    /// sum is named for, and weighted by its signal over its noise.
    Lines,
    /// Luminance, red, green and blue: each is fitted to the stack the sum
    /// is named for, and weighted by one over its noise squared.
    Broadband,
}

impl Kind {
    /// The kind of the sum named for the input with this role (`ha`,
    /// `luminance`, `red`). `None` for a role no sum is named for.
    pub fn of(level: &str) -> Option<Self> {
        match level {
            "ha" => Some(Kind::Lines),
            "luminance" | "red" => Some(Kind::Broadband),
            _ => None,
        }
    }
}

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
    let noise = noise(samples, width)?;
    (signal > 0.0 && signal.is_finite()).then_some(Measured { sky, signal, noise })
}

/// The noise of one pixel of `samples`, an image `width` pixels wide, as a
/// standard deviation. `None` for an image with too few samples or with no
/// noise to measure, such as a flat one.
///
/// It is read from the differences between neighbors in a row: the sky and
/// the extended light are nearly the same in two neighbors, so their
/// difference is noise, with twice one pixel's variance. The median of the
/// differences' sizes passes over the few that cross a star's edge.
pub fn noise(samples: &[f32], width: usize) -> Option<f32> {
    if width == 0 || samples.is_empty() || !samples.len().is_multiple_of(width) {
        return None;
    }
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
    (noise > 0.0 && noise.is_finite()).then_some(noise)
}

/// A broadband stack fitted to the stack its sum is named for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fitted {
    /// What the stack's samples are multiplied by.
    pub gain: f32,
    /// What is then added, which brings the stack's sky to the other's.
    pub offset: f32,
    /// The noise of one pixel after the fit, as a standard deviation.
    pub noise: f32,
}

/// The side of the tiles a gain reads the local sky of
/// ([`bright_light_fit`]): wider than a star's light, and far narrower
/// than a gradient of the sky.
const SKY_TILE: usize = 64;

/// How far above its tile's sky a pixel of the stack a sum is named for
/// must be for its light to count toward a gain, in standard deviations
/// of that stack's noise.
const BRIGHT_SIGMAS: f32 = 20.0;

/// The share of a stack's brightest light above which a pixel is left
/// out of a gain. A saturated pixel has less light than the sky sent,
/// and a stack of many frames is dimmed well below its brightest sample
/// where only some frames were saturated.
const UNSATURATED_SHARE: f64 = 0.25;

/// The fewest pixels a gain is read from ([`bright_light_fit`]).
const BRIGHT_PIXELS: usize = 2_000;

/// Fits `stack` to `level`, two images `width` pixels wide of one field:
/// the gain and offset that make `stack` as bright as `level` and put its
/// sky at `level`'s, and the noise it then has. Pass `None` for `stack`
/// to measure `level` itself, which needs no fit. `None` when the stack
/// has no noise to measure, or does not grow brighter where `level` does.
///
/// The gain is read from the bright light the two stacks share
/// ([`bright_light_fit`]). A field with too little bright light is fitted
/// through its sky and faint light instead
/// ([`crate::linear_fit::fit_images`]).
pub fn fitted(stack: Option<&[f32]>, level: &[f32], width: usize) -> Option<Fitted> {
    let Some(stack) = stack else {
        return Some(Fitted {
            gain: 1.0,
            offset: 0.0,
            noise: noise(level, width)?,
        });
    };
    let (gain, offset) = bright_light_fit(stack, level, width).or_else(|| {
        let fit = crate::linear_fit::fit_images(stack, level, width)?;
        Some((fit.gain, fit.offset))
    })?;
    (gain > 0.0 && gain.is_finite() && offset.is_finite()).then_some(Fitted {
        gain,
        offset,
        noise: gain * noise(stack, width)?,
    })
}

/// The gain and offset that bring `stack` to `level`, read from their
/// bright light. The gain is the light above the local sky in `level`
/// over the light above the local sky in `stack`, added up over the
/// pixels where `level` is far above its noise and neither stack is near
/// saturation. The local sky is the median of the [`SKY_TILE`] tile a
/// pixel is in, so the sky's gradient is not counted as light. The offset
/// brings the sky of `stack` to the sky of `level`.
///
/// Stars are most of a field's bright light, and a line through every
/// pixel does not measure them: a line found by least squares leaves
/// stars out as pixels far from it, and what remains in a field of stars
/// and empty sky is the sky's gradient. A gain read from a gradient made
/// the sum of one such field a quarter fainter than its luminance stack.
///
/// `None` when the images have no sky to read or fewer than
/// [`BRIGHT_PIXELS`] such pixels, as stacks with their stars removed
/// have.
fn bright_light_fit(stack: &[f32], level: &[f32], width: usize) -> Option<(f32, f32)> {
    let (stack_sky, level_sky) = crate::linear_fit::sky_levels(stack, level, width)?;
    let least = BRIGHT_SIGMAS * noise(level, width)?;
    // How far above its sky a stack's pixel may be and still count.
    let most = |plane: &[f32], sky: f64| {
        let brightest = plane
            .iter()
            .copied()
            .filter(|sample| sample.is_finite())
            .fold(f32::NEG_INFINITY, f32::max);
        (sky + UNSATURATED_SHARE * (f64::from(brightest) - sky)) as f32
    };
    let (stack_most, level_most) = (most(stack, stack_sky), most(level, level_sky));
    let height = level.len() / width;
    let (mut of_level, mut of_stack, mut pixels) = (0.0_f64, 0.0_f64, 0_usize);
    let mut tile: Vec<(f32, f32)> = Vec::with_capacity(SKY_TILE * SKY_TILE);
    let mut samples: Vec<f32> = Vec::with_capacity(SKY_TILE * SKY_TILE);
    for top in (0..height).step_by(SKY_TILE) {
        for left in (0..width).step_by(SKY_TILE) {
            tile.clear();
            for y in top..(top + SKY_TILE).min(height) {
                let row = y * width;
                let across = row + left..row + (left + SKY_TILE).min(width);
                tile.extend(
                    stack[across.clone()]
                        .iter()
                        .zip(&level[across])
                        .filter(|(stack, level)| stack.is_finite() && level.is_finite())
                        .map(|(stack, level)| (*stack, *level)),
                );
            }
            // A tile at the image's edge, or with few samples, has too
            // few pixels for a sky.
            if tile.len() < SKY_TILE * SKY_TILE / 2 {
                continue;
            }
            let mut median = |of: fn(&(f32, f32)) -> f32| {
                samples.clear();
                samples.extend(tile.iter().map(of));
                quantile(&mut samples, 0.5)
            };
            let (stack_local, level_local) = (median(|pair| pair.0), median(|pair| pair.1));
            for (stack, level) in &tile {
                if level - level_local > least && *level < level_most && *stack < stack_most {
                    of_level += f64::from(level - level_local);
                    of_stack += f64::from(stack - stack_local);
                    pixels += 1;
                }
            }
        }
    }
    if pixels < BRIGHT_PIXELS || of_stack <= 0.0 {
        return None;
    }
    let gain = of_level / of_stack;
    Some((gain as f32, (level_sky - gain * stack_sky) as f32))
}

/// Holds `sum` at or under the brightest sample of `level`, the stack the
/// sum is named for. Where that stack is saturated and another is not,
/// the other's light, brought to the stack's brightness, is above
/// anything the stack holds; a step that reads the sum as it reads the
/// stack takes the stack's brightest sample as white.
pub fn hold_under_brightest(sum: &mut [f32], level: &[f32]) {
    let brightest = level
        .iter()
        .copied()
        .filter(|sample| sample.is_finite())
        .fold(f32::NEG_INFINITY, f32::max);
    if !brightest.is_finite() {
        return;
    }
    for sample in sum {
        if *sample > brightest {
            *sample = brightest;
        }
    }
}

/// The weights measured for stacks fitted as `fitted`: one over each
/// stack's noise squared, as shares of 1. A sum at these weights has the
/// least noise the stacks allow.
pub fn least_noise_weights(fitted: &[Fitted]) -> Vec<f32> {
    let inverse: Vec<f64> = fitted
        .iter()
        .map(|stack| 1.0 / f64::from(stack.noise).powi(2))
        .collect();
    let all: f64 = inverse.iter().sum();
    inverse.iter().map(|share| (share / all) as f32).collect()
}

/// The noise of one pixel of the sum of stacks fitted as `fitted`, each at
/// its weight among `weights`, shares of 1.
pub fn noise_of_sum(fitted: &[Fitted], weights: &[f32]) -> f32 {
    fitted
        .iter()
        .zip(weights)
        .map(|(stack, weight)| (f64::from(*weight) * f64::from(stack.noise)).powi(2))
        .sum::<f64>()
        .sqrt() as f32
}

/// The sum of `stacks`, images of one size, each fitted as `fitted` says
/// and added at its weight among `weights`, shares of 1. A pixel with no
/// sample in a stack that counts has none in the sum.
pub fn sum_fitted(stacks: &[&[f32]], fitted: &[Fitted], weights: &[f32]) -> Vec<f32> {
    // Each stack's gain with its weight in it, and what the offsets add.
    let terms: Vec<(&[f32], f32)> = stacks
        .iter()
        .zip(fitted)
        .zip(weights)
        .filter(|(_, weight)| **weight > 0.0)
        .map(|((stack, fitted), weight)| (*stack, weight * fitted.gain))
        .collect();
    let offset: f32 = fitted
        .iter()
        .zip(weights)
        .map(|(fitted, weight)| weight * fitted.offset)
        .sum();
    (0..stacks.first().map_or(0, |stack| stack.len()))
        .map(|at| {
            offset
                + terms
                    .iter()
                    .map(|(stack, gain)| gain * stack[at])
                    .sum::<f32>()
        })
        .collect()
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

/// The weight a Weighted sum step with these `settings` gives the input
/// `input` (`ha`, `oiii`, `sii`, `luminance`, `red`, `green` or `blue`)
/// when a person sets the weights: the step's own, or the one a new step
/// starts with.
pub fn manual_weight(settings: &Value, input: &str) -> f64 {
    settings[input]
        .as_f64()
        .filter(|weight| weight.is_finite())
        .map(|weight| weight.max(0.0))
        .unwrap_or_else(|| {
            inputs()
                .find(|(name, _)| *name == input)
                .map_or(0.0, |(_, weight)| weight)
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

    /// Red is the same light as luminance at a third of the brightness,
    /// over another sky. Fitted, it is as bright as luminance, and its
    /// noise has grown by the same factor.
    #[test]
    fn a_broadband_stack_is_fitted_to_the_stack_its_sum_is_named_for() {
        let luminance = line(0.02, 0.6, (128.0, 96.0), 0.002, 11);
        let red = line(0.008, 0.2, (128.0, 96.0), 0.002, 12);
        let own = fitted(None, &luminance, WIDTH).unwrap();
        assert_eq!((own.gain, own.offset), (1.0, 0.0));
        // The blob's slope adds a little to the differences the noise is
        // read from.
        assert!((own.noise - 0.002).abs() < 0.001, "{own:?}");
        let fit = fitted(Some(&red), &luminance, WIDTH).unwrap();
        assert!((fit.gain - 3.0).abs() < 0.1, "{fit:?}");
        let before = noise(&red, WIDTH).unwrap();
        assert!((fit.noise / before - fit.gain).abs() < 1e-3, "{fit:?}");
        // The fitted sky is luminance's.
        assert!(
            (fit.gain * 0.008 + fit.offset - 0.02).abs() < 0.003,
            "{fit:?}"
        );
        // An image that is flat has no noise, and nothing to fit.
        assert_eq!(
            fitted(Some(&vec![0.1; WIDTH * HEIGHT]), &luminance, WIDTH),
            None
        );
    }

    /// The sum of luminance and a noisier red has less noise than
    /// luminance alone, the same light and the same sky.
    #[test]
    fn a_sum_of_broadband_stacks_has_less_noise_than_its_best_stack() {
        let luminance = line(0.02, 0.6, (128.0, 96.0), 0.004, 13);
        let red = line(0.008, 0.2, (128.0, 96.0), 0.002, 14);
        let stacks = [
            fitted(None, &luminance, WIDTH).unwrap(),
            fitted(Some(&red), &luminance, WIDTH).unwrap(),
        ];
        let weights = least_noise_weights(&stacks);
        assert!((weights.iter().sum::<f32>() - 1.0).abs() < 1e-6);
        // Luminance has noise 0.004 and fitted red 0.006: the weights are
        // as 9 to 4.
        assert!((weights[0] / weights[1] - 2.25).abs() < 0.4, "{weights:?}");
        let expected = noise_of_sum(&stacks, &weights);
        assert!(expected < stacks[0].noise * 0.9, "{expected} {stacks:?}");
        let summed = sum_fitted(&[&luminance, &red], &stacks, &weights);
        let measured = noise(&summed, WIDTH).unwrap();
        assert!(
            (measured / expected - 1.0).abs() < 0.1,
            "{measured} {expected}"
        );
        let at = |x: usize, y: usize| summed[y * WIDTH + x];
        assert!((at(128, 96) - 0.62).abs() < 0.03, "{}", at(128, 96));
        assert!((at(8, 8) - 0.02).abs() < 0.01, "{}", at(8, 8));
        // A stack at no weight is left out, and a pixel a counted stack
        // has no sample of has none in the sum.
        let alone = sum_fitted(&[&luminance, &red], &stacks, &[1.0, 0.0]);
        assert!(alone
            .iter()
            .zip(&luminance)
            .all(|(sum, own)| (sum - own).abs() < 1e-6));
        let mut holed = red.clone();
        holed[10] = f32::NAN;
        let both = sum_fitted(&[&luminance, &holed], &stacks, &weights);
        assert!(both[10].is_nan() && both[11].is_finite());
    }

    /// A field of stars over a sky that slopes: the stack is matched to
    /// the other by the stars' light. A line through every pixel leaves
    /// stars out and reads the slope, which is not the same in two
    /// filters.
    #[test]
    fn a_field_of_stars_is_matched_by_its_stars_and_not_by_its_sky() {
        let (width, height) = (512_usize, 384_usize);
        // Stars on a grid, each a few pixels wide; one of them saturates
        // the brighter stack.
        let star = |x: usize, y: usize| -> f32 {
            let (dx, dy) = ((x % 32) as f32 - 16.0, (y % 32) as f32 - 16.0);
            let peak = if (x / 32, y / 32) == (5, 5) { 4.0 } else { 0.3 };
            peak * (-(dx * dx + dy * dy) / 6.0).exp()
        };
        let image = |light: f32, slope: f32, seed: u32| -> Vec<f32> {
            let mut state = seed;
            (0..width * height)
                .map(|at| {
                    let (x, y) = (at % width, at / width);
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let noise = (state >> 8) as f32 / (1 << 24) as f32 - 0.5;
                    let sky = 0.05 + slope * x as f32 / width as f32;
                    (sky + light * star(x, y) + 0.002 * noise).min(1.0)
                })
                .collect()
        };
        // Luminance has four times red's star light, and a sky that
        // slopes the other way.
        let (luminance, red) = (image(1.0, 0.02, 7), image(0.25, -0.01, 11));
        let fitted = fitted(Some(&red), &luminance, width).unwrap();
        assert!((fitted.gain - 4.0).abs() < 0.2, "{fitted:?}");
        let through_every_pixel = crate::linear_fit::fit_images(&red, &luminance, width);
        assert!(
            through_every_pixel.is_none_or(|fit| (fit.gain - 4.0).abs() > 1.0),
            "{through_every_pixel:?}"
        );

        // Where luminance is saturated and red is not, red at luminance's
        // brightness is above anything luminance holds. The sum is held
        // at luminance's brightest sample.
        let fits = [super::fitted(None, &luminance, width).unwrap(), fitted];
        let mut sum = sum_fitted(&[&luminance, &red], &fits, &[0.5, 0.5]);
        let core = (5 * 32 + 16) * width + 5 * 32 + 16;
        assert_eq!(luminance[core], 1.0);
        assert!(sum[core] > 1.5, "{}", sum[core]);
        hold_under_brightest(&mut sum, &luminance);
        assert_eq!(sum[core], 1.0);
        // An unsaturated star is as bright in the sum as in luminance.
        let other = (2 * 32 + 16) * width + 2 * 32 + 16;
        assert!(
            (sum[other] / luminance[other] - 1.0).abs() < 0.05,
            "{} against {}",
            sum[other],
            luminance[other]
        );
    }

    #[test]
    fn a_sum_s_kind_follows_the_input_it_is_named_for() {
        assert_eq!(Kind::of("ha"), Some(Kind::Lines));
        assert_eq!(Kind::of("luminance"), Some(Kind::Broadband));
        assert_eq!(Kind::of("red"), Some(Kind::Broadband));
        assert_eq!(Kind::of("oiii"), None);
        assert_eq!(manual_weight(&Value::Null, "luminance"), 0.4);
        assert_eq!(manual_weight(&Value::Null, "blue"), 0.2);
        assert_eq!(inputs().count(), 7);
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
