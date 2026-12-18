//! Signal to noise: how far a pixel of a stack is above the sky, in units
//! of the sky's noise.
//!
//! The noise is Seiza's measure of the stack's pixel-scale noise
//! ([`seiza_stacking::frame_noise`]), and the sky Seiza's level of the
//! darkest blocks ([`seiza_stretch::sky_level`]). Both are read from the
//! stack before any tool changed it: noise reduction lowers the noise that
//! can be measured and adds no light, so a ratio measured after it would
//! say more about the tool than about the stack.
//!
//! A bright pixel has more noise of its own than the sky has, which a
//! stack alone does not tell. Its true ratio is lower than the one given
//! here.

/// The level of a stack's sky and the noise of one pixel, as a standard
/// deviation, both in the stack's own units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyNoise {
    pub sky: f32,
    pub noise: f32,
}

impl SkyNoise {
    /// Measures a stack. `patches` are squares of it at full resolution,
    /// `side` pixels across, one after another; `blocks` is the whole
    /// stack reduced to the means of blocks of pixels, `blocks_width` to a
    /// row. `None` for a stack with too few samples, or with no noise.
    pub fn measure(
        patches: &[f32],
        side: usize,
        blocks: &[f32],
        blocks_width: usize,
    ) -> Option<Self> {
        if side == 0 {
            return None;
        }
        let mut noises: Vec<f32> = patches
            .chunks_exact(side * side)
            .filter_map(|patch| {
                let image = seiza_stacking::LinearImage::new(side, side, 1, patch.to_vec()).ok()?;
                seiza_stacking::frame_noise(&image)?.first().copied()
            })
            .filter(|noise| noise.is_finite() && *noise > 0.0)
            .collect();
        if noises.is_empty() {
            return None;
        }
        // The middle patch's: one full of stars, or at an empty edge, does
        // not move it.
        let middle = noises.len() / 2;
        let noise = *noises.select_nth_unstable_by(middle, f32::total_cmp).1;
        let sky = seiza_stretch::sky_level(blocks, blocks_width)? as f32;
        sky.is_finite().then_some(Self { sky, noise })
    }

    /// A sample's signal to noise. Below 0 for a sample darker than the
    /// sky.
    pub fn ratio(&self, sample: f32) -> f32 {
        (sample - self.sky) / self.noise
    }
}

/// The pixels across one block [`patch_sky`] averages.
const BLOCK: usize = 8;

/// The sky's red, green and blue in a picture, from squares of it at full
/// resolution, `side` pixels across, one after another: `rgb` is their
/// pixels, the channels interleaved. `None` for squares too few or too
/// small to find a sky in.
pub fn patch_sky(rgb: &[f32], side: usize) -> Option<[f32; 3]> {
    let blocks = side / BLOCK;
    if blocks == 0 {
        return None;
    }
    let mut means = [(); 3].map(|()| Vec::new());
    for patch in rgb.chunks_exact(side * side * 3) {
        for row in 0..blocks {
            for column in 0..blocks {
                let mut sum = [0.0_f32; 3];
                for y in row * BLOCK..(row + 1) * BLOCK {
                    let start = (y * side + column * BLOCK) * 3;
                    for pixel in patch[start..start + BLOCK * 3].as_chunks::<3>().0 {
                        for (sum, value) in sum.iter_mut().zip(pixel) {
                            *sum += value;
                        }
                    }
                }
                for (means, sum) in means.iter_mut().zip(sum) {
                    means.push(sum / (BLOCK * BLOCK) as f32);
                }
            }
        }
    }
    let mut sky = [0.0; 3];
    for (sky, means) in sky.iter_mut().zip(&means) {
        *sky = seiza_stretch::sky_level(means, blocks)? as f32;
    }
    Some(sky)
}

/// The sky of a picture in each channel: the median of its pixels, and
/// how widely they spread about it, as a standard deviation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkySpread {
    pub level: [f32; 3],
    pub spread: [f32; 3],
}

/// A median absolute deviation to a standard deviation, for normal noise.
const NORMAL_MAD_SCALE: f32 = 1.4826;

/// The fewest blocks [`patch_sky_spread`] finds a sky in: as many as
/// [`seiza_stretch::sky_level`] needs.
const SKY_BLOCKS: usize = 64;

/// The share of a channel's blocks, the darkest first, whose pixels
/// [`patch_sky_spread`] measures the spread of.
const SPREAD_SHARE: f64 = 0.1;

/// The sky's level and spread in each channel of a picture, from the same
/// squares [`patch_sky`] reads: the median of the pixels in the darkest
/// tenth of the blocks, and their median absolute deviation as a standard
/// deviation. Stars and nebulosity raise a block's mean, so their pixels
/// are left out. The spread includes what the sky's pixels share with
/// their neighbours, as after a stack's registration, which a difference
/// of neighbours leaves out.
///
/// A block entirely at 0 is left out, as an empty edge of a stack may be.
/// When half the darkest pixels are at 0 or below, the sky is already at
/// black, and its level and spread are 0. `None` for squares too few or
/// too small to find a sky in, or a sky above black with no spread.
pub fn patch_sky_spread(rgb: &[f32], side: usize) -> Option<SkySpread> {
    let blocks = side / BLOCK;
    if blocks == 0 {
        return None;
    }
    let (mut level, mut spread) = ([0.0_f32; 3], [0.0_f32; 3]);
    for channel in 0..3 {
        // Each block's mean, and where its pixels start.
        let mut means = Vec::new();
        for (patch, square) in rgb.chunks_exact(side * side * 3).enumerate() {
            for row in 0..blocks {
                for column in 0..blocks {
                    let mut sum = 0.0_f32;
                    for y in row * BLOCK..(row + 1) * BLOCK {
                        let start = (y * side + column * BLOCK) * 3;
                        sum += square[start..start + BLOCK * 3]
                            .iter()
                            .skip(channel)
                            .step_by(3)
                            .sum::<f32>();
                    }
                    let mean = sum / (BLOCK * BLOCK) as f32;
                    if mean.is_finite() && mean != 0.0 {
                        means.push((mean, patch, row, column));
                    }
                }
            }
        }
        if means.len() < SKY_BLOCKS {
            return None;
        }
        let at = ((means.len() - 1) as f64 * SPREAD_SHARE) as usize;
        means.select_nth_unstable_by(at, |a, b| a.0.total_cmp(&b.0));
        let mut pixels = Vec::with_capacity((at + 1) * BLOCK * BLOCK);
        for (_, patch, row, column) in &means[..=at] {
            let square = &rgb[patch * side * side * 3..(patch + 1) * side * side * 3];
            for y in row * BLOCK..(row + 1) * BLOCK {
                let start = (y * side + column * BLOCK) * 3;
                pixels.extend(
                    square[start..start + BLOCK * 3]
                        .iter()
                        .skip(channel)
                        .step_by(3),
                );
            }
        }
        let middle = pixels.len() / 2;
        let median = *pixels.select_nth_unstable_by(middle, f32::total_cmp).1;
        let mut deviations: Vec<f32> = pixels.iter().map(|pixel| (pixel - median).abs()).collect();
        let deviation = *deviations.select_nth_unstable_by(middle, f32::total_cmp).1;
        level[channel] = median.max(0.0);
        spread[channel] = deviation * NORMAL_MAD_SCALE;
        if spread[channel] <= 0.0 && level[channel] > 0.0 {
            return None;
        }
    }
    Some(SkySpread { level, spread })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noise of deviation `noise` about `level`.
    fn noisy(count: usize, level: f32, noise: f32, seed: u64) -> Vec<f32> {
        let mut state = seed;
        let mut uniform = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 33) as f32 + 0.5) / (1_u64 << 31) as f32
        };
        (0..count)
            .map(|_| {
                let radius = (-2.0 * uniform().ln()).sqrt();
                level + noise * radius * (std::f32::consts::TAU * uniform()).cos()
            })
            .collect()
    }

    #[test]
    fn a_sky_measures_as_its_level_and_its_noise() {
        let side = 64;
        let patches = noisy(side * side * 9, 0.2, 0.01, 7);
        let blocks = noisy(40 * 40, 0.2, 0.0025, 11);
        let measured = SkyNoise::measure(&patches, side, &blocks, 40).expect("measured");
        assert!((measured.noise - 0.01).abs() < 0.0005, "{measured:?}");
        assert!((measured.sky - 0.2).abs() < 0.002, "{measured:?}");
        assert!((measured.ratio(0.3) - 10.0).abs() < 0.7, "{measured:?}");
        assert!(measured.ratio(0.1) < 0.0);
    }

    #[test]
    fn a_picture_s_sky_is_its_darkest_part_in_each_channel() {
        let side = 64;
        let mut rgb = Vec::new();
        // Four squares: one of sky, three of a nebula over it.
        for patch in 0..4 {
            let light = if patch == 0 { 0.0 } else { 0.4 };
            let noise = noisy(side * side * 3, 0.0, 0.01, 5 + patch);
            rgb.extend(
                noise
                    .iter()
                    .enumerate()
                    .map(|(at, noise)| [0.08, 0.1, 0.13][at % 3] + light + noise),
            );
        }
        let sky = patch_sky(&rgb, side).expect("a sky");
        for (found, set) in sky.iter().zip([0.08, 0.1, 0.13]) {
            assert!((found - set).abs() < 0.004, "{sky:?}");
        }
        assert_eq!(patch_sky(&rgb, 4), None);
        assert_eq!(patch_sky(&[], side), None);
    }

    /// The sky's level and spread come from the darkest blocks in each
    /// channel, whatever stars or nebulosity cover the rest.
    #[test]
    fn a_picture_s_sky_spread_is_that_of_its_darkest_blocks() {
        let side = 64;
        let mut rgb = Vec::new();
        // Eight squares: two of sky, six of a nebula over it, each with a
        // bright star in its last pixels.
        for patch in 0..8 {
            let light = if patch < 2 { 0.0 } else { 0.4 };
            let noise = noisy(side * side * 3, 0.0, 0.01, 21 + patch);
            let start = rgb.len();
            rgb.extend(
                noise
                    .iter()
                    .enumerate()
                    .map(|(at, noise)| [0.08, 0.1, 0.13][at % 3] + light + noise),
            );
            for value in &mut rgb[start + (side * side - 4) * 3..] {
                *value = 0.95;
            }
        }
        let sky = patch_sky_spread(&rgb, side).expect("a sky");
        for channel in 0..3 {
            let level = [0.08, 0.1, 0.13][channel];
            assert!((sky.level[channel] - level).abs() < 0.003, "{sky:?}");
            assert!((sky.spread[channel] - 0.01).abs() < 0.0015, "{sky:?}");
        }
        assert_eq!(patch_sky_spread(&rgb, 4), None);
        assert_eq!(patch_sky_spread(&[], side), None);
        // A flat picture has no spread to measure. A sky a stretch has
        // mostly put at black is at 0, with no spread.
        assert_eq!(
            patch_sky_spread(&vec![0.1; side * side * 3 * 8], side),
            None
        );
        let black: Vec<f32> = rgb
            .iter()
            .enumerate()
            .map(|(at, value)| (value - [0.085, 0.105, 0.135][at % 3]).max(0.0))
            .collect();
        assert_eq!(
            patch_sky_spread(&black, side),
            Some(SkySpread {
                level: [0.0; 3],
                spread: [0.0; 3]
            })
        );
    }

    #[test]
    fn a_stack_with_no_noise_has_no_ratio() {
        assert_eq!(
            SkyNoise::measure(&[0.2; 64 * 64], 64, &[0.2; 400], 20),
            None
        );
        assert_eq!(SkyNoise::measure(&[], 64, &[0.2; 400], 20), None);
        assert_eq!(SkyNoise::measure(&[0.2; 64], 0, &[0.2; 400], 20), None);
    }
}
