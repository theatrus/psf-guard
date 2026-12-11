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
