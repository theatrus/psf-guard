//! The histogram of the finished picture, as Camera Raw shows one: red,
//! green, blue and luminance, and how much of the picture is clipped.

/// The bins of each channel, across 0 to 1.
pub const BINS: usize = 128;

/// A value at or past this is clipped to white; at or below its distance
/// from 0, to black.
pub const CLIPPED: f32 = 1.0 / 1024.0;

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
    pub pixels: u32,
    /// The share of pixels with a channel at white.
    pub white: f32,
    /// The share of pixels with every channel at black.
    pub black: f32,
    /// Whether the histogram is of a masked step's area alone.
    pub masked: bool,
    /// The share of pixels with a channel above SDR white: an HDR
    /// picture's highlights, below its peak.
    pub above: f32,
}

impl Histogram {
    /// The histogram of `rgb`, red, green and blue interleaved, from every
    /// `every`th pixel, of a picture whose brightest value is `peak`: 1 for
    /// SDR, more for HDR. A pixel at its peak is clipped to white; one
    /// above SDR white and below the peak is counted apart.
    pub fn of(rgb: &[f32], every: usize, peak: f32) -> Self {
        let peak = peak.max(1.0);
        let mut bins = [[0_u32; BINS]; 4];
        let (mut pixels, mut white, mut black, mut above) = (0_u32, 0_u32, 0_u32, 0_u32);
        let bin = |value: f32| ((value.clamp(0.0, 1.0) * BINS as f32) as usize).min(BINS - 1);
        for pixel in rgb.as_chunks::<3>().0.iter().step_by(every.max(1)) {
            if pixel.iter().any(|value| !value.is_finite()) {
                continue;
            }
            pixels += 1;
            for (channel, value) in pixel.iter().enumerate() {
                bins[channel][bin(*value)] += 1;
            }
            // The samples are in the canvas's working space, so luminance
            // is weighed as Seiza weighs it there.
            let luminance = crate::canvas::WORKING_SPACE.luma(*pixel);
            bins[3][bin(luminance)] += 1;
            match clipping(*pixel, peak) {
                Some(Clipping::White) => white += 1,
                Some(Clipping::Black) => black += 1,
                None if pixel.iter().any(|value| *value > 1.0) => above += 1,
                None => {}
            }
        }
        let share = |count: u32| count as f32 / pixels.max(1) as f32;
        Self {
            bins,
            pixels,
            white: share(white),
            black: share(black),
            masked: false,
            above: share(above),
        }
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
}
