//! The histogram of the finished picture, as Camera Raw shows one: red,
//! green, blue and luminance, and how much of the picture is clipped.

/// The bins of each channel, across 0 to 1, as the inspector's small chart
/// draws them.
pub const BINS: usize = 128;
/// The bins of the larger chart: four to each of the small chart's.
pub const FINE_BINS: usize = BINS * 4;

/// A value at or past this is clipped to white; at or below its distance
/// from 0, to black.
pub const CLIPPED: f32 = 1.0 / 1024.0;

/// A pixel with a channel above this, and none at white, is counted as
/// bright ([`Histogram::bright`]). Above about 0.8 a pixel has little room
/// left for color: every channel is close to the others once one is near
/// white.
pub const BRIGHT: f32 = 0.8;

/// How a pixel is clipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clipping {
    /// A channel is at the picture's peak.
    White,
    /// Every channel is at black.
    Black,
}

/// Whether `pixel`, red, green and blue in the working space, is clipped
/// in a picture whose brightest value is `peak`: 1 for SDR, more for HDR.
/// The histogram, the Clipping view and the loupe count a pixel the same
/// way.
pub fn clipping(pixel: [f32; 3], peak: f32) -> Option<Clipping> {
    let peak = peak.max(1.0);
    if pixel.iter().any(|value| *value >= peak * (1.0 - CLIPPED)) {
        Some(Clipping::White)
    } else if pixel.iter().all(|value| *value <= CLIPPED) {
        Some(Clipping::Black)
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Histogram {
    /// Per bin: the pixels in red, green, blue and luminance.
    pub bins: [[u32; BINS]; 4],
    /// The same counts in four times as many bins, for the larger chart.
    pub fine: Box<[[u32; FINE_BINS]; 4]>,
    /// The mean luminance of the pixels counted, held within the range.
    pub mean: f32,
    /// The value the last bin ends at: 1, SDR white, or an HDR picture's
    /// peak, so its highlights above white are on the chart.
    pub range: f32,
    pub pixels: u32,
    /// The share of pixels with a channel at white.
    pub white: f32,
    /// The share of pixels with every channel at black.
    pub black: f32,
    /// Whether the histogram is of a masked step's area alone.
    pub masked: bool,
    /// Whether the counts were smoothed along the scale ([`Self::smooth`]).
    pub smoothed: bool,
    /// Whether the picture counted is gray: one input, or one input's
    /// layer on its own. Its chart draws the luminance alone, with no
    /// colors: such a picture goes through three channels whose values
    /// differ in the last bit, so their bars would not coincide.
    pub gray: bool,
    /// The share of pixels with a channel above SDR white: an HDR
    /// picture's highlights, below its peak.
    pub above: f32,
    /// The share of pixels with a channel above [`BRIGHT`] and none above
    /// SDR white or clipped: where color starts to fade toward white.
    pub bright: f32,
}

impl Histogram {
    /// The histogram of `rgb`, red, green and blue interleaved, from every
    /// `every`th pixel, of a picture whose brightest value is `peak`: 1 for
    /// SDR, more for HDR. A pixel at its peak is clipped to white; one
    /// above SDR white and below the peak is counted apart.
    pub fn of(rgb: &[f32], every: usize, peak: f32) -> Self {
        let peak = peak.max(1.0);
        let mut fine = Box::new([[0_u32; FINE_BINS]; 4]);
        let (mut pixels, mut white, mut black, mut above) = (0_u32, 0_u32, 0_u32, 0_u32);
        let mut bright = 0_u32;
        let mut sum = 0.0_f64;
        // The bins cover 0 to the picture's peak.
        let range = peak;
        let bin = |value: f32| {
            (((value / range).clamp(0.0, 1.0)) * FINE_BINS as f32).min(FINE_BINS as f32 - 1.0)
                as usize
        };
        for pixel in rgb.as_chunks::<3>().0.iter().step_by(every.max(1)) {
            if pixel.iter().any(|value| !value.is_finite()) {
                continue;
            }
            pixels += 1;
            for (channel, value) in pixel.iter().enumerate() {
                fine[channel][bin(*value)] += 1;
            }
            // The samples are in the canvas's working space, so luminance
            // is weighed as Seiza weighs it there.
            let luminance = crate::canvas::WORKING_SPACE.luma(*pixel);
            fine[3][bin(luminance)] += 1;
            sum += f64::from(luminance.clamp(0.0, range));
            match clipping(*pixel, peak) {
                Some(Clipping::White) => white += 1,
                Some(Clipping::Black) => black += 1,
                None if pixel.iter().any(|value| *value > 1.0) => above += 1,
                None if pixel.iter().any(|value| *value > BRIGHT) => bright += 1,
                None => {}
            }
        }
        let share = |count: u32| count as f32 / pixels.max(1) as f32;
        // The small chart's bins are the fine ones, four at a time.
        let mut bins = [[0_u32; BINS]; 4];
        for (coarse, fine) in bins.iter_mut().zip(fine.iter()) {
            for (bin, group) in coarse.iter_mut().zip(fine.as_chunks::<4>().0) {
                *bin = group.iter().sum();
            }
        }
        Self {
            bins,
            fine,
            mean: (sum / f64::from(pixels.max(1))) as f32,
            range,
            pixels,
            white: share(white),
            black: share(black),
            masked: false,
            gray: false,
            smoothed: false,
            above: share(above),
            bright: share(bright),
        }
    }

    /// Smooths the counts along the scale, for a canvas that holds 16-bit
    /// samples: a steep stretch leaves steps between their levels, and a
    /// bin that catches one level more than its neighbors stands up as a
    /// spike in a regular pattern. Each fine bin takes a weighted mean of
    /// itself and its neighbors, several times over. The two end bins are left as they
    /// are, since they hold what is clipped, and the totals stay the same
    /// within rounding.
    pub fn smooth(&mut self) {
        const WEIGHTS: [u64; 7] = [1, 6, 15, 20, 15, 6, 1];
        // The comb's teeth are up to eight bins apart, so one pass leaves
        // lumps; six passes spread a count over about three bins either
        // side, under a hundredth of the scale.
        const PASSES: usize = 6;
        for pass in 0..PASSES * self.fine.len() {
            let channel = &mut self.fine[pass / PASSES];
            let counts = *channel;
            for (bin, smoothed) in channel.iter_mut().enumerate().take(FINE_BINS - 1).skip(1) {
                let (mut sum, mut weight) = (0_u64, 0_u64);
                for (offset, share) in WEIGHTS.iter().enumerate() {
                    let at = bin as i64 + offset as i64 - 3;
                    // Only bins inside the two end bins take part.
                    if at >= 1 && at < FINE_BINS as i64 - 1 {
                        sum += u64::from(counts[at as usize]) * share;
                        weight += share;
                    }
                }
                *smoothed = ((sum + weight / 2) / weight.max(1)) as u32;
            }
        }
        for (coarse, fine) in self.bins.iter_mut().zip(self.fine.iter()) {
            for (bin, group) in coarse.iter_mut().zip(fine.as_chunks::<4>().0) {
                *bin = group.iter().sum();
            }
        }
        self.smoothed = true;
    }

    /// The channels a chart draws, in order, each with its color: the
    /// luminance in gray and red, green and blue over it, or the luminance
    /// alone for a gray picture.
    pub fn drawn(&self) -> &'static [(usize, u32)] {
        if self.gray {
            &[(3, 0xb4b8beff)]
        } else {
            &[
                (3, 0x9a9a9aff),
                (0, 0xe0505080),
                (1, 0x50d05080),
                (2, 0x5080f080),
            ]
        }
    }

    /// The largest fine bin of any channel, leaving out the two end bins.
    pub fn fine_peak(&self) -> u32 {
        self.fine
            .iter()
            .flat_map(|channel| channel[1..FINE_BINS - 1].iter().copied())
            .max()
            .unwrap_or(0)
            .max(1)
    }

    /// Where SDR white is along the chart, from 0 to 1, for a picture
    /// whose range goes above it; `None` for a chart that ends at white.
    pub fn white_at(&self) -> Option<f32> {
        (self.range > 1.0).then(|| 1.0 / self.range)
    }

    /// One channel's counts over 0 to SDR white alone, in the small
    /// chart's bins, whatever the range: for a reader that works within
    /// white, such as a curve's backdrop.
    pub fn sdr_bins(&self, channel: usize) -> Vec<u32> {
        let mut bins = vec![0_u32; BINS];
        for (index, count) in self.fine[channel].iter().enumerate() {
            let value = (index as f32 + 0.5) / FINE_BINS as f32 * self.range;
            if value < 1.0 {
                bins[((value * BINS as f32) as usize).min(BINS - 1)] += count;
            }
        }
        bins
    }

    /// The luminance half the pixels counted are at or below.
    pub fn median(&self) -> f32 {
        let half = u64::from(self.pixels).div_ceil(2);
        let mut seen = 0_u64;
        for (index, count) in self.fine[3].iter().enumerate() {
            seen += u64::from(*count);
            if seen >= half && seen > 0 {
                return (index as f32 + 0.5) / FINE_BINS as f32 * self.range;
            }
        }
        0.0
    }

    /// The largest bin of any channel, leaving out the two end bins, so a
    /// clipped picture's spike at black or white does not flatten the rest.
    pub fn peak(&self) -> u32 {
        self.bins
            .iter()
            .flat_map(|channel| channel[1..BINS - 1].iter().copied())
            .max()
            .unwrap_or(0)
            .max(1)
    }
}

/// How tall a bar of `count` is, from 0 to 1, when the tallest bar counts
/// `peak`. With `log`, by the logarithm of the count, so a bar of a few
/// pixels shows beside one of thousands.
pub fn bar_height(count: f32, peak: f32, log: bool) -> f32 {
    if !(count > 0.0 && peak > 0.0) {
        return 0.0;
    }
    let share = if log {
        (1.0 + count).ln() / (1.0 + peak).ln()
    } else {
        count / peak
    };
    share.min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_land_in_their_bins_and_clipping_is_counted() {
        let rgb = [
            0.0, 0.0, 0.0, // black
            1.0, 0.5, 0.5, // red clipped
            0.25, 0.25, 0.25, // gray
            0.25, 0.25, 0.25,
        ];
        let histogram = Histogram::of(&rgb, 1, 1.0);
        assert_eq!(histogram.pixels, 4);
        assert_eq!(histogram.black, 0.25);
        assert_eq!(histogram.white, 0.25);
        assert_eq!(histogram.bins[0][BINS - 1], 1);
        assert_eq!(histogram.bins[1][BINS / 4], 2);
        assert_eq!(histogram.bins[1][BINS / 2], 1);
        assert_eq!(histogram.peak(), 2);
    }

    #[test]
    fn the_fine_bins_sum_to_the_small_chart_s_and_give_the_median() {
        // A gray ramp of 1,000 pixels from 0 to just under 1.
        let rgb: Vec<f32> = (0..1000).flat_map(|at| [at as f32 / 1000.0; 3]).collect();
        let histogram = Histogram::of(&rgb, 1, 1.0);
        for channel in 0..4 {
            let fine: u32 = histogram.fine[channel].iter().sum();
            let coarse: u32 = histogram.bins[channel].iter().sum();
            assert_eq!((fine, coarse), (1000, 1000));
            assert_eq!(
                histogram.bins[channel][5],
                histogram.fine[channel][20..24].iter().sum::<u32>()
            );
        }
        assert!(
            (histogram.median() - 0.5).abs() < 0.01,
            "{}",
            histogram.median()
        );
        assert!(
            (histogram.mean - 0.4995).abs() < 0.005,
            "{}",
            histogram.mean
        );
        // No pixels: a median of 0, not a division by nothing.
        assert_eq!(Histogram::of(&[], 1, 1.0).median(), 0.0);
    }

    #[test]
    fn an_hdr_picture_s_chart_reaches_its_peak() {
        // Gray pixels at 0.5, 1.5 and 2.5 in a picture whose peak is 3.
        let rgb: Vec<f32> = [0.5_f32, 1.5, 2.5].iter().flat_map(|v| [*v; 3]).collect();
        let histogram = Histogram::of(&rgb, 1, 3.0);
        assert_eq!(histogram.range, 3.0);
        assert!((histogram.white_at().unwrap() - 1.0 / 3.0).abs() < 1e-6);
        // Each pixel has a bin of its own along the range.
        let filled: Vec<usize> = histogram.fine[3]
            .iter()
            .enumerate()
            .filter(|(_, count)| **count > 0)
            .map(|(bin, _)| bin)
            .collect();
        assert_eq!(filled.len(), 3);
        assert!(filled[2] > FINE_BINS * 4 / 5, "{filled:?}");
        assert!((histogram.median() - 1.5).abs() < 0.01);
        assert!((histogram.mean - 1.5).abs() < 1e-5);
        // Within white there is one pixel, in the middle bin.
        let within = histogram.sdr_bins(3);
        assert_eq!(within.iter().sum::<u32>(), 1);
        assert_eq!(within[BINS / 2], 1);
        // An SDR picture's chart ends at white.
        let sdr = Histogram::of(&rgb, 1, 1.0);
        assert_eq!((sdr.range, sdr.white_at()), (1.0, None));
    }

    #[test]
    fn a_gray_picture_s_chart_has_no_colors() {
        let ramp: Vec<f32> = (0..300).flat_map(|at| [at as f32 / 300.0; 3]).collect();
        let mut histogram = Histogram::of(&ramp, 1, 1.0);
        // A picture with color draws the luminance and the three channels.
        let channels: Vec<usize> = histogram
            .drawn()
            .iter()
            .map(|(channel, _)| *channel)
            .collect();
        assert_eq!(channels, [3, 0, 1, 2]);
        // One marked as gray draws the luminance alone.
        histogram.gray = true;
        assert_eq!(histogram.drawn().len(), 1);
        assert_eq!(histogram.drawn()[0].0, 3);
    }

    #[test]
    fn smoothing_levels_a_comb_and_keeps_the_clipped_ends() {
        let mut histogram = Histogram::of(&[], 1, 1.0);
        // Every third bin holds a level more: a comb.
        for channel in histogram.fine.iter_mut() {
            for (bin, count) in channel.iter_mut().enumerate() {
                *count = if bin % 3 == 0 { 2000 } else { 1000 };
            }
            channel[0] = 50_000;
            channel[FINE_BINS - 1] = 70_000;
        }
        let before: u64 = histogram.fine[0][1..FINE_BINS - 1]
            .iter()
            .map(|count| u64::from(*count))
            .sum();
        histogram.smooth();
        assert!(histogram.smoothed);
        let middle = &histogram.fine[0][8..FINE_BINS - 8];
        let (low, high) = (middle.iter().min().unwrap(), middle.iter().max().unwrap());
        // The comb was 1,000 against 2,000; what is left is within 3%.
        assert!(*high as f32 / *low as f32 <= 1.03, "{low} to {high}");
        // The clipped ends are as they were, and the total is kept.
        assert_eq!(histogram.fine[0][0], 50_000);
        assert_eq!(histogram.fine[0][FINE_BINS - 1], 70_000);
        let after: u64 = histogram.fine[0][1..FINE_BINS - 1]
            .iter()
            .map(|count| u64::from(*count))
            .sum();
        assert!((after as f64 / before as f64 - 1.0).abs() < 0.005);
        // The small chart's bins follow the smoothed ones.
        assert_eq!(
            histogram.bins[0][5],
            histogram.fine[0][20..24].iter().sum::<u32>()
        );
    }

    #[test]
    fn a_log_bar_shows_a_few_pixels_beside_thousands() {
        // Linear: a bar of 10 beside one of 100,000 is not a pixel tall.
        assert!(bar_height(10.0, 100_000.0, false) < 0.001);
        // Log: it is a fifth of the chart.
        let log = bar_height(10.0, 100_000.0, true);
        assert!(log > 0.2 && log < 0.25, "{log}");
        // The tallest bar fills the chart either way, a bar above it is
        // held there, and an empty bar draws nothing.
        assert_eq!(bar_height(100_000.0, 100_000.0, true), 1.0);
        assert_eq!(bar_height(100_000.0, 100_000.0, false), 1.0);
        assert_eq!(bar_height(200_000.0, 100_000.0, true), 1.0);
        assert_eq!(bar_height(0.0, 100_000.0, true), 0.0);
        assert_eq!(bar_height(5.0, 0.0, false), 0.0);
    }

    #[test]
    fn luminance_is_weighed_in_the_working_space() {
        // Blue at full: Rec. 2020 gives it 0.0593 of white, Rec. 709 0.0722.
        let histogram = Histogram::of(&[0.0, 0.0, 1.0], 1, 1.0);
        let bin = histogram.bins[3]
            .iter()
            .position(|count| *count == 1)
            .unwrap();
        assert_eq!(bin, (0.0593 * BINS as f32) as usize);
    }

    #[test]
    fn every_nth_pixel_is_read() {
        let rgb = vec![0.5; 3 * 100];
        assert_eq!(Histogram::of(&rgb, 4, 1.0).pixels, 25);
    }

    #[test]
    fn an_hdr_picture_is_clipped_at_its_peak() {
        // At SDR white, two stops above it, and at a peak of four.
        let rgb = [1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 4.0, 4.0, 4.0, 0.5, 0.5, 0.5];
        let sdr = Histogram::of(&rgb, 1, 1.0);
        assert_eq!((sdr.white, sdr.above), (0.75, 0.0));
        let hdr = Histogram::of(&rgb, 1, 4.0);
        assert_eq!((hdr.white, hdr.above), (0.25, 0.25));
    }

    #[test]
    fn a_pixel_with_a_channel_above_0_8_and_none_at_white_is_bright() {
        // Sky; a colored pixel with one channel above 0.8; a pixel at
        // white; a pixel just under 0.8.
        let rgb = [
            0.15, 0.15, 0.15, 0.85, 0.4, 0.2, 1.0, 0.9, 0.9, 0.79, 0.79, 0.79,
        ];
        let sdr = Histogram::of(&rgb, 1, 1.0);
        assert_eq!((sdr.bright, sdr.white), (0.25, 0.25));
        // In an HDR picture SDR white is not clipped, and counts as
        // bright; what is above it is counted apart.
        let rgb = [
            0.15, 0.15, 0.15, 1.0, 0.9, 0.9, 2.0, 0.9, 0.9, 4.0, 4.0, 4.0,
        ];
        let hdr = Histogram::of(&rgb, 1, 4.0);
        assert_eq!((hdr.bright, hdr.above, hdr.white), (0.25, 0.25, 0.25));
    }
}
