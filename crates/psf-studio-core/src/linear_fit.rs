//! A linear fit of one channel to another: the offset and gain that bring
//! the channel's levels to the reference's, so channels stacked from
//! different filters or nights combine without one tinting the picture.
//!
//! The fit is the straight line `reference = offset + gain * channel`
//! through the pixels the two share, found by least squares and then found
//! again without the pixels far from the line, so stars and other pixels
//! that differ between the channels do not pull it. It is the fit
//! PixInsight's LinearFit makes. PSF Guard's own for now: Seiza has none.

/// A channel's fit to a reference: `fitted = offset + gain * sample`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub offset: f32,
    pub gain: f32,
}

impl Fit {
    /// The channel's `samples` fitted to the reference.
    pub fn apply(&self, samples: &[f32]) -> Vec<f32> {
        samples
            .iter()
            .map(|sample| self.offset + self.gain * sample)
            .collect()
    }
}

/// How many pixel pairs the fit reads at most, spread evenly over the image.
const SAMPLES: usize = 400_000;

/// How many times the line is found again without the pixels far from it.
const PASSES: usize = 4;

/// How far from the line a pixel may be and still count, in standard
/// deviations of the pixels that counted in the pass before.
const REJECT_SIGMA: f64 = 3.0;

/// The side of the blocks of pixels the fit of two images reads the means
/// of ([`fit_images`]).
const BLOCK: usize = 8;

/// The fit of the image `channel` to the image `reference`, two planes of
/// one size, `width` pixels wide.
///
/// The line is found through the means of blocks of 8 by 8 pixels, not
/// through the pixels. Noise in the channel being fitted flattens a
/// least-squares line, which would dim the channel's signal; a block's
/// mean has an eighth of a pixel's noise and keeps what the fit is for,
/// the sky and the extended light. A block with a pixel that has no sample
/// is left out.
pub fn fit_images(channel: &[f32], reference: &[f32], width: usize) -> Option<Fit> {
    if channel.len() != reference.len() || width == 0 || !channel.len().is_multiple_of(width) {
        return None;
    }
    let height = channel.len() / width;
    let (across, down) = (width / BLOCK, height / BLOCK);
    // An image too small for blocks is fitted by its pixels.
    if across * down < 64 {
        return fit(channel, reference);
    }
    let means = |plane: &[f32]| -> Vec<f32> {
        let mut means = Vec::with_capacity(across * down);
        for by in 0..down {
            for bx in 0..across {
                let mut sum = 0.0_f64;
                for y in 0..BLOCK {
                    let row = (by * BLOCK + y) * width + bx * BLOCK;
                    for value in &plane[row..row + BLOCK] {
                        sum += f64::from(*value);
                    }
                }
                // A block with a pixel that has no sample has no mean.
                means.push((sum / (BLOCK * BLOCK) as f64) as f32);
            }
        }
        means
    };
    fit(&means(channel), &means(reference))
}

/// The fit of `channel` to `reference`, two planes of one size. `None` when
/// they are not the same size, share too few finite pixels, or the channel
/// is flat, so no line goes through them; and when the line would turn the
/// channel over or flatten it, which no pair of channels of one target
/// gives.
pub fn fit(channel: &[f32], reference: &[f32]) -> Option<Fit> {
    if channel.len() != reference.len() || channel.is_empty() {
        return None;
    }
    let step = (channel.len() / SAMPLES).max(1);
    let pairs: Vec<(f64, f64)> = channel
        .iter()
        .zip(reference)
        .step_by(step)
        .filter(|(x, y)| x.is_finite() && y.is_finite())
        .map(|(x, y)| (f64::from(*x), f64::from(*y)))
        .collect();
    let mut kept: Vec<bool> = vec![true; pairs.len()];
    let mut line: Option<(f64, f64)> = None;
    for _ in 0..PASSES {
        let (mut n, mut sx, mut sy, mut sxx, mut sxy) = (0.0_f64, 0.0, 0.0, 0.0, 0.0);
        for ((x, y), kept) in pairs.iter().zip(&kept) {
            if *kept {
                n += 1.0;
                sx += x;
                sy += y;
                sxx += x * x;
                sxy += x * y;
            }
        }
        if n < 16.0 {
            return None;
        }
        let spread = n * sxx - sx * sx;
        // A channel with one level, to within rounding, has no slope.
        if spread <= 1e-9 * (n * sxx).abs().max(f64::MIN_POSITIVE) {
            return None;
        }
        let gain = (n * sxy - sx * sy) / spread;
        let offset = (sy - gain * sx) / n;
        line = Some((offset, gain));
        // The pixels within reach of this line count in the next pass.
        let mut squares = 0.0_f64;
        for ((x, y), kept) in pairs.iter().zip(&kept) {
            if *kept {
                let off = y - (offset + gain * x);
                squares += off * off;
            }
        }
        let reach = REJECT_SIGMA * (squares / n).sqrt();
        if reach <= 0.0 {
            break;
        }
        let mut changed = false;
        for ((x, y), kept) in pairs.iter().zip(kept.iter_mut()) {
            let within = (y - (offset + gain * x)).abs() <= reach;
            changed |= within != *kept;
            *kept = within;
        }
        if !changed {
            break;
        }
    }
    let (offset, gain) = line?;
    (gain.is_finite() && offset.is_finite() && gain > 1e-6).then_some(Fit {
        offset: offset as f32,
        gain: gain as f32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A channel that is the reference scaled and offset is fitted back
    /// onto it, whatever stars only one of them has.
    #[test]
    fn a_scaled_and_offset_channel_is_fitted_to_its_reference() {
        let reference: Vec<f32> = (0..40_000)
            .map(|at| 0.05 + 0.4 * ((at % 197) as f32 / 197.0))
            .collect();
        let mut channel: Vec<f32> = reference.iter().map(|value| (value - 0.02) / 1.7).collect();
        // Stars the reference does not have, and a pixel with no sample.
        for at in (0..channel.len()).step_by(911) {
            channel[at] += 0.6;
        }
        channel[5] = f32::NAN;
        let found = fit(&channel, &reference).unwrap();
        assert!((found.gain - 1.7).abs() < 0.01, "{found:?}");
        assert!((found.offset - 0.02).abs() < 0.002, "{found:?}");
        let fitted = found.apply(&channel);
        assert!((fitted[1] - reference[1]).abs() < 0.002);
    }

    /// Noise in the channel being fitted flattens a line through its
    /// pixels; the line through block means keeps the gain.
    #[test]
    fn noise_in_the_channel_does_not_dim_the_fit_of_two_images() {
        let (width, height) = (256, 256);
        // A smooth sky with a bright patch, and noise that is larger than
        // the sky's range in the channel being fitted.
        let reference: Vec<f32> = (0..width * height)
            .map(|at| {
                let (x, y) = ((at % width) as f32, (at / width) as f32);
                let patch = (-((x - 128.0).powi(2) + (y - 128.0).powi(2)) / 1800.0).exp();
                0.05 + 0.3 * patch
            })
            .collect();
        let mut seed = 0x2545_f491_u32;
        let mut noise = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32 - 0.5) * 0.2
        };
        let channel: Vec<f32> = reference
            .iter()
            .map(|value| value / 2.0 + noise())
            .collect();
        let by_pixels = fit(&channel, &reference).unwrap();
        let by_blocks = fit_images(&channel, &reference, width).unwrap();
        assert!(by_pixels.gain < 1.5, "{by_pixels:?}");
        assert!((by_blocks.gain - 2.0).abs() < 0.15, "{by_blocks:?}");
    }

    #[test]
    fn channels_with_no_line_between_them_have_no_fit() {
        let flat = vec![0.2_f32; 1000];
        let ramp: Vec<f32> = (0..1000).map(|at| at as f32 / 1000.0).collect();
        assert_eq!(fit(&flat, &ramp), None);
        assert_eq!(fit(&ramp[..10], &ramp), None);
        let falling: Vec<f32> = ramp.iter().map(|value| 1.0 - value).collect();
        assert_eq!(fit(&falling, &ramp), None);
    }
}
