//! The stars of a finished stack whose cores saturated, measured from its
//! pixels, for continuum subtraction to leave out.
//!
//! The fit of the continuum under a line compares each star's flux in the
//! line with its flux in the broadband stacks. A star whose core clipped in
//! any of them has lost light there, and pulls the fit. A stack from PSF
//! Guard has a clipping map that marks each pixel made from a clipped raw
//! pixel. A stack from another program has none, and its declared full
//! scale says little: normalization and flat-fielding move a clipped core
//! below it. So the stack's stars are measured instead.
//!
//! A star that did not clip keeps the same ratio of flux to peak at every
//! brightness: its profile is the field's, scaled. A clipped core keeps its
//! flux in the wings but loses its peak, so its ratio grows. A star whose
//! ratio is more than [`SPREAD_FACTOR`] times that of the field's middling
//! stars is taken as clipped. So are the stars near a ceiling: when several
//! of the brightest peaks pile up within a few hundredths of one another,
//! that level is where the stack clipped, and every star whose peak
//! reaches [`CEILING_FRACTION`] of it is left out, as Seiza leaves out a
//! star near a declared saturation level.
//!
//! The continuum fit needs only to leave such stars out, so a star taken
//! for clipped that was not costs one star of the hundreds the fit uses.

use crate::studio::{Stroke, StrokeMode};
use seiza_stacking::LinearImage;

/// What the measurement is, for the store's key: a new way of measuring
/// is a new key.
pub const MEASUREMENT: &str = "saturated-stars:1";

/// How many times the field's ratio of flux to peak a star's must be for
/// its core to count as clipped.
const SPREAD_FACTOR: f64 = 2.0;

/// How close to the brightest peak, as a share of it, the peaks that show
/// a ceiling lie.
const CEILING_SPREAD: f64 = 0.02;

/// How many peaks must lie that close for them to show a ceiling.
const CEILING_STARS: usize = 3;

/// The share of a ceiling a star's peak must reach to be left out: Seiza's
/// share of a declared saturation level.
const CEILING_FRACTION: f64 = 0.8;

/// The fewest stars whose ratios give the field's.
const FIELD_STARS: usize = 8;

/// The smallest disc a clipped star is masked with, in pixels: beyond the
/// continuum fit's photometry aperture.
const SMALLEST_RADIUS: f64 = 10.0;

/// The largest.
const LARGEST_RADIUS: f64 = 64.0;

/// A star whose core clipped, and the disc that masks it, in the stack's
/// pixels.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SaturatedStar {
    pub x: f64,
    pub y: f64,
    pub radius: f64,
}

impl SaturatedStar {
    /// The star's disc as a stroke of a mask: one hard dab.
    pub fn stroke(&self) -> Stroke {
        Stroke {
            points: vec![[self.x as f32, self.y as f32]],
            radius: self.radius as f32,
            hardness: 1.0,
            mode: StrokeMode::Add,
            opacity: Some(1.0),
        }
    }
}

/// The stars of `image`, a stack of one channel, whose cores clipped.
/// None for an image of several channels, or with too few stars to know
/// the field's profile.
pub fn measure(image: &LinearImage) -> Vec<SaturatedStar> {
    if image.channels != 1 {
        return Vec::new();
    }
    let (Ok(width), Ok(height)) = (u32::try_from(image.width), u32::try_from(image.height)) else {
        return Vec::new();
    };
    // As the continuum fit finds its stars.
    let found = seiza::detect_stars_luma_f32(
        &image.data,
        width,
        height,
        &seiza::DetectConfig {
            sigma: 5.0,
            max_stars: 4096,
            ..Default::default()
        },
    );
    let stars: Vec<Star> = found
        .iter()
        .filter(|star| star.peak > 0.0 && star.flux > 0.0)
        .map(|star| Star {
            x: star.x,
            y: star.y,
            spread: star.flux / f64::from(star.peak),
            peak: raw_peak(image, star.x, star.y),
            area: f64::from(star.area),
        })
        .collect();
    if stars.len() < FIELD_STARS {
        return Vec::new();
    }
    // The field's ratio: the median of the stars of middling peak, between
    // the quartiles, which leaves out the faintest, whose wings the
    // detection cuts short, and the brightest, which may have clipped.
    let mut by_peak: Vec<&Star> = stars.iter().collect();
    by_peak.sort_by(|a, b| a.peak.total_cmp(&b.peak));
    let middle = &by_peak[by_peak.len() / 4..by_peak.len() * 3 / 4];
    let mut spreads: Vec<f64> = middle.iter().map(|star| star.spread).collect();
    if spreads.len() < FIELD_STARS / 2 {
        return Vec::new();
    }
    spreads.sort_by(f64::total_cmp);
    let field = spreads[spreads.len() / 2];
    let median_peak = by_peak[by_peak.len() / 2].peak;
    let ceiling = ceiling(&by_peak);
    stars
        .iter()
        // Only a star brighter than the middle can have clipped: a faint
        // one with a wide spread is two stars run together.
        .filter(|star| {
            (star.peak >= median_peak && star.spread > SPREAD_FACTOR * field)
                || ceiling.is_some_and(|level| star.peak >= CEILING_FRACTION * level)
        })
        .map(|star| SaturatedStar {
            x: star.x,
            y: star.y,
            radius: (1.5 * (star.area / std::f64::consts::PI).sqrt() + 4.0)
                .clamp(SMALLEST_RADIUS, LARGEST_RADIUS),
        })
        .collect()
}

/// A star as found, with its ratio of flux to peak.
struct Star {
    x: f64,
    y: f64,
    /// Flux over the peak above the sky: the profile's area.
    spread: f64,
    /// The brightest sample near the star, sky and all: what clipped.
    peak: f64,
    /// The pixels the detection gave the star.
    area: f64,
}

/// The brightest sample within two pixels of `(x, y)`.
fn raw_peak(image: &LinearImage, x: f64, y: f64) -> f64 {
    let (cx, cy) = (x.round() as i64, y.round() as i64);
    let mut peak = f32::MIN;
    for dy in -2..=2_i64 {
        for dx in -2..=2_i64 {
            let (px, py) = (cx + dx, cy + dy);
            if px < 0 || py < 0 || px >= image.width as i64 || py >= image.height as i64 {
                continue;
            }
            let value = image.data[py as usize * image.width + px as usize];
            if value.is_finite() {
                peak = peak.max(value);
            }
        }
    }
    f64::from(peak)
}

/// The level the brightest stars of `by_peak`, faintest first, clipped at:
/// the brightest peak, when [`CEILING_STARS`] peaks lie within
/// [`CEILING_SPREAD`] of it.
fn ceiling(by_peak: &[&Star]) -> Option<f64> {
    let top = by_peak.last()?.peak;
    if !(top.is_finite() && top > 0.0) {
        return None;
    }
    let near = by_peak
        .iter()
        .rev()
        .take_while(|star| star.peak >= (1.0 - CEILING_SPREAD) * top)
        .count();
    (near >= CEILING_STARS).then_some(top)
}

/// The mask the continuum fit reads for a stack `width` × `height`: 1
/// under each of `stars` and where `touch_ups` add, 0 where they take
/// away. The touch-ups are drawn over the stars in order, as the canvas
/// draws a mask's strokes.
pub fn mask(width: usize, height: usize, stars: &[SaturatedStar], touch_ups: &[Stroke]) -> Vec<u8> {
    let mut mask = vec![0.0_f32; width * height];
    let strokes = stars
        .iter()
        .map(SaturatedStar::stroke)
        .chain(touch_ups.iter().cloned());
    for stroke in strokes {
        for segment in stroke.segments() {
            let reach = segment.radius.max(0.0) + 1.0;
            let (low_x, high_x) = (
                segment.from[0].min(segment.to[0]) - reach,
                segment.from[0].max(segment.to[0]) + reach,
            );
            let (low_y, high_y) = (
                segment.from[1].min(segment.to[1]) - reach,
                segment.from[1].max(segment.to[1]) + reach,
            );
            let columns =
                (low_x.floor().max(0.0) as usize)..((high_x.ceil().max(0.0) as usize).min(width));
            let rows =
                (low_y.floor().max(0.0) as usize)..((high_y.ceil().max(0.0) as usize).min(height));
            for y in rows {
                for x in columns.clone() {
                    let coverage = segment.coverage([x as f32, y as f32]);
                    if coverage > 0.0 {
                        let at = y * width + x;
                        mask[at] = segment.painted(mask[at], coverage);
                    }
                }
            }
        }
    }
    mask.iter().map(|value| u8::from(*value >= 0.5)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 512 x 384 field of 80 stars of one profile, of peaks from 0.02 to
    /// 0.6 over a sky of 0.05, with `bright` more, of peaks from 3 to 8,
    /// each clipped at its level of `clips` (the sky included), as a stack
    /// of frames normalized apart leaves its clipped cores at several
    /// levels. Each star's light is clipped alone.
    fn field(bright: &[(f64, f64)], clips: &[f64]) -> LinearImage {
        let (width, height) = (512, 384);
        let mut place = 3_u32;
        let mut uniform = move || {
            place = place.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(place >> 8) / f64::from(1_u32 << 24)
        };
        let mut stars: Vec<(f64, f64, f64, f64)> = (0..80)
            .map(|_| {
                (
                    20.0 + 472.0 * uniform(),
                    20.0 + 344.0 * uniform(),
                    0.02 + 0.58 * uniform(),
                    f64::MAX,
                )
            })
            .collect();
        stars.extend(
            bright
                .iter()
                .zip(clips)
                .enumerate()
                .map(|(at, (&(x, y), &clip))| (x, y, 3.0 + 1.25 * at as f64, clip - 0.05)),
        );
        let mut noise = 9_u32;
        let data = (0..width * height)
            .map(|at| {
                let (x, y) = ((at % width) as f64, (at / width) as f64);
                let light: f64 = stars
                    .iter()
                    .map(|(cx, cy, peak, clip)| {
                        (peak * (-((x - cx).powi(2) + (y - cy).powi(2)) / 4.5).exp()).min(*clip)
                    })
                    .sum();
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let grain = f64::from(noise >> 8) / f64::from(1_u32 << 24) - 0.5;
                (0.05 + 0.001 * grain + light) as f32
            })
            .collect();
        LinearImage::new(width, height, 1, data).unwrap()
    }

    const BRIGHT: [(f64, f64); 5] = [
        (60.0, 60.0),
        (450.0, 70.0),
        (250.0, 200.0),
        (80.0, 320.0),
        (430.0, 330.0),
    ];

    /// Each of `BRIGHT` is in `found`, masked with a disc wider than its
    /// core, and nothing else is.
    fn assert_found(found: &[SaturatedStar]) {
        assert_eq!(found.len(), BRIGHT.len(), "{found:?}");
        for (x, y) in BRIGHT {
            let star = found
                .iter()
                .find(|star| (star.x - x).hypot(star.y - y) < 1.5)
                .unwrap_or_else(|| panic!("no star at ({x}, {y}) in {found:?}"));
            assert!(star.radius >= SMALLEST_RADIUS, "{star:?}");
        }
    }

    /// Five stars clipped at one level are found, and none of the stars
    /// that did not clip.
    #[test]
    fn stars_clipped_at_one_level_are_found() {
        assert_found(&measure(&field(&BRIGHT, &[1.0; 5])));
    }

    /// Stars clipped at levels apart, from 0.6 to 2.5, show no ceiling, and
    /// are found by their spread alone.
    #[test]
    fn stars_clipped_at_levels_apart_are_found() {
        assert_found(&measure(&field(&BRIGHT, &[0.6, 0.9, 1.4, 1.9, 2.5])));
    }

    /// The same bright stars, not clipped, are not taken for clipped.
    #[test]
    fn stars_that_did_not_clip_are_left_alone() {
        assert_eq!(measure(&field(&BRIGHT, &[f64::MAX; 5])), Vec::new());
    }

    /// The mask covers each star's disc, and a touch-up that takes away
    /// clears one star while one that adds marks another place.
    #[test]
    fn the_mask_is_the_stars_with_their_touch_ups() {
        let stars = [
            SaturatedStar {
                x: 20.0,
                y: 20.0,
                radius: 10.0,
            },
            SaturatedStar {
                x: 80.0,
                y: 20.0,
                radius: 10.0,
            },
        ];
        let clear = Stroke {
            points: vec![[80.0, 20.0]],
            radius: 14.0,
            hardness: 1.0,
            mode: StrokeMode::Subtract,
            opacity: Some(1.0),
        };
        let add = Stroke {
            points: vec![[50.0, 50.0]],
            radius: 5.0,
            hardness: 1.0,
            mode: StrokeMode::Add,
            opacity: Some(1.0),
        };
        let mask = mask(100, 64, &stars, &[clear, add]);
        let at = |x: usize, y: usize| mask[y * 100 + x];
        assert_eq!((at(20, 20), at(28, 20), at(32, 20)), (1, 1, 0));
        assert_eq!(at(80, 20), 0, "the star taken away");
        assert_eq!((at(50, 50), at(50, 58)), (1, 0), "the place added");
    }
}
