//! The signal to noise of a picture's stacks: each stack's sky and noise,
//! the samples under the loupe, and a map of one stack's ratio drawn over
//! a pane in false color.
//!
//! The map is a Pixel math step of Seiza's compositor that reads the stack
//! straight from the store, so it is drawn with the pane it lies over: at
//! any zoom, crop or turn, and with nothing worked out beforehand. Only a
//! canvas adds it, to the picture it draws. A document, a histogram and an
//! export never have it.

use crate::canvas::working_color;
use crate::image_steps::Region;
use crate::store_tiles::{BandState, Bands, StoreTiles};
use crate::studio_model::InputName;
use psf_studio_core::signal_noise::SkyNoise;
use seiza_compose::picture::{FinishKind, FinishStep, InputRead, Transfer, TransferStage};
use seiza_compose::pixel_math::{Expression, PixelMath};
use std::sync::Arc;

/// The ratios the map's colors stand for, and the colors as sRGB: dark
/// where a pixel does not rise above the noise, then from purple through
/// blue and green to yellow. The ratios past 1 are half a power of ten
/// apart, and each color is brighter than the one before it, so the map
/// reads the same to a person who cannot tell some hues apart.
pub const COLORS: [(f32, [f32; 3]); 6] = [
    (0.0, [0.05, 0.05, 0.07]),
    (1.0, [0.28, 0.09, 0.42]),
    (3.0, [0.23, 0.32, 0.55]),
    (10.0, [0.13, 0.57, 0.55]),
    (30.0, [0.37, 0.79, 0.38]),
    (100.0, [0.99, 0.91, 0.15]),
];

/// The largest ratio the map tells from a larger one. Past the last of
/// [`COLORS`], so that color is reached.
const MOST: f32 = 1000.0;

/// One stack of a picture, with what its signal to noise is measured
/// against.
#[derive(Clone, Debug, PartialEq)]
pub struct StackNoise {
    /// The input's name, such as `ha` or `red`.
    pub input: String,
    /// The store's channel that holds the stack before any tool changed
    /// it: as stacked, or with its background extracted when that was the
    /// first thing done to it.
    pub plane: usize,
    pub measured: SkyNoise,
    /// How much of the picture has a ratio above 3 and above 10, from 0
    /// to 1. Each is counted on the means of blocks of pixels, so the
    /// noise of single pixels does not count as light.
    pub shares: [f32; 2],
}

/// Measures each stack of `bands`. A stack that cannot be read or has no
/// noise is left out, and so are inputs made from another, such as stars.
/// Luminance, red, green and blue come first, then the others as the store
/// has them.
pub fn stack_noise(bands: &Bands) -> Vec<StackNoise> {
    let Some(store) = bands.store.as_ref() else {
        return Vec::new();
    };
    let Some(level) = store.full_level() else {
        return Vec::new();
    };
    use crate::studio_model::RegionReader;
    let shape = level.shape();
    let side = 128.min(shape.width).min(shape.height);
    let mut stacks: Vec<StackNoise> = (0..bands.len())
        .filter(|band| bands.names[*band].is_stack() && !bands.is_display(*band))
        .filter_map(|band| {
            let first = bands.steps.get(band).and_then(|steps| steps.first());
            // Background extraction takes light off and leaves the noise.
            let corrected = first.filter(|step| step.correction);
            let state = BandState {
                state: usize::from(corrected.is_some()),
                background: if corrected.is_some() { 1.0 } else { 0.0 },
                link: 0,
            };
            let plane = corrected.map_or(bands.tile_band[band], |step| step.channel);
            let mut states = vec![BandState::default(); bands.len()];
            states[band] = state;
            let blocks = bands.quarter_in(band, &states)?;
            let mut patches = Vec::with_capacity(64 * side * side);
            for row in 0..8 {
                for column in 0..8 {
                    let x = (shape.width - side) * column / 7;
                    let y = (shape.height - side) * row / 7;
                    patches.extend(
                        level
                            .read_planes(Region::new(x, y, side, side), &[plane])
                            .ok()?,
                    );
                }
            }
            let measured = SkyNoise::measure(&patches, side, &blocks, bands.quarter_size().0)?;
            Some(StackNoise {
                input: bands.names[band].clone(),
                plane,
                measured,
                shares: [3.0, 10.0].map(|least| share_above(&blocks, &measured, least)),
            })
        })
        .collect();
    let first = ["luminance", "red", "green", "blue"];
    stacks.sort_by_key(|stack| {
        let role = stack.input.role();
        first
            .iter()
            .position(|first| *first == role)
            .unwrap_or(first.len())
    });
    stacks
}

/// How much of `blocks` has a ratio above `least`, from 0 to 1, of those
/// that hold a sample.
fn share_above(blocks: &[f32], measured: &SkyNoise, least: f32) -> f32 {
    let covered = blocks.iter().filter(|block| block.is_finite());
    let above = covered
        .clone()
        .filter(|block| measured.ratio(**block) > least)
        .count();
    above as f32 / covered.count().max(1) as f32
}

/// The samples of one stack over a small square of the picture.
#[derive(Clone, Debug, PartialEq)]
pub struct StackSquare {
    pub stack: StackNoise,
    /// Row after row. A pixel the stack does not cover is not a number.
    pub samples: Vec<f32>,
}

impl StackSquare {
    /// The mean of the samples that `counts` keeps, by their place in the
    /// square. `None` when it keeps none the stack covers.
    pub fn mean(&self, counts: impl Fn(usize) -> bool) -> Option<f32> {
        let (sum, count) = self
            .samples
            .iter()
            .enumerate()
            .filter(|(at, sample)| sample.is_finite() && counts(*at))
            .fold((0.0_f64, 0_u32), |(sum, count), (_, sample)| {
                (sum + f64::from(*sample), count + 1)
            });
        (count > 0).then(|| (sum / f64::from(count)) as f32)
    }
}

/// The samples of each of `stacks` over the square `size` across whose top
/// left corner is at `origin`. Empty when the store cannot be read there.
pub fn read_squares(
    store: &StoreTiles,
    stacks: &[StackNoise],
    origin: [u32; 2],
    size: u32,
) -> Vec<StackSquare> {
    let planes: Vec<usize> = stacks.iter().map(|stack| stack.plane).collect();
    let region = Region::new(
        origin[0] as usize,
        origin[1] as usize,
        size as usize,
        size as usize,
    );
    let Some(samples) = store
        .full_level()
        .and_then(|level| level.read_planes(region, &planes).ok())
    else {
        return Vec::new();
    };
    stacks
        .iter()
        .enumerate()
        .map(|(at, stack)| StackSquare {
            stack: stack.clone(),
            samples: samples
                .iter()
                .skip(at)
                .step_by(planes.len())
                .copied()
                .collect(),
        })
        .collect()
}

/// Where a ratio is along [`COLORS`]: 0 at the first, 1 at the second and
/// so on.
fn place(ratio: f32) -> f32 {
    let place = if ratio < 1.0 {
        ratio.max(0.0)
    } else {
        1.0 + 2.0 * ratio.log10()
    };
    place.min((COLORS.len() - 1) as f32)
}

/// The map's color, as sRGB, at `share` of the way along its scale, from 0
/// to 1: for a legend.
pub fn color_along(share: f32) -> [f32; 3] {
    let place = share.clamp(0.0, 1.0) * (COLORS.len() - 1) as f32;
    let at = (place as usize).min(COLORS.len() - 2);
    let part = place - at as f32;
    std::array::from_fn(|channel| {
        let (from, to) = (COLORS[at].1[channel], COLORS[at + 1].1[channel]);
        from + (to - from) * part
    })
}

/// The map's color for a ratio, as sRGB.
pub fn color_of(ratio: f32) -> [f32; 3] {
    color_along(place(ratio) / (COLORS.len() - 1) as f32)
}

/// The expression of one channel of the map: the color of the ratio that
/// `snr` is as a share of [`MOST`], in the working space.
fn channel_expression(channel: usize) -> String {
    use std::fmt::Write;
    let colors = COLORS.map(|(_, color)| working_color(color)[channel]);
    // As `place` gives it.
    let mut written = format!(
        "s = snr * {MOST:.1}; p = iif(s < 1, s, 1 + 2 * log(max(s, 1))); {:.6}",
        colors[0]
    );
    for (at, pair) in colors.windows(2).enumerate() {
        let _ = write!(
            written,
            " + ({:.6}) * range(p - {at}, 0, 1)",
            pair[1] - pair[0]
        );
    }
    written
}

/// The step that draws the map of `stack` over a picture, as the last of
/// its Finish steps. `strength` is how much of the picture the map covers,
/// from 0 to 1.
pub fn map_step(stack: &StackNoise, strength: f32) -> Option<FinishStep> {
    let SkyNoise { sky, noise } = stack.measured;
    let read = InputRead::new(
        stack.plane,
        Transfer::of([TransferStage::Normalize {
            black: sky,
            reciprocal_range: 1.0 / (noise * MOST),
        }]),
    );
    let channels = [0, 1, 2].map(|channel| Expression::parse(&channel_expression(channel)).ok());
    let [Some(red), Some(green), Some(blue)] = channels else {
        return None;
    };
    let step = PixelMath::new([red, green, blue], |_| Some(read.clone())).ok()?;
    Some(FinishStep {
        kind: FinishKind::PixelMath(Arc::new(step)),
        opacity: strength.clamp(0.0, 1.0),
        mask: None,
        range: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack() -> StackNoise {
        StackNoise {
            input: "ha".to_string(),
            plane: 2,
            measured: SkyNoise {
                sky: 0.02,
                noise: 0.001,
            },
            shares: [0.0; 2],
        }
    }

    #[test]
    fn the_map_draws_each_ratio_in_its_color() {
        let step = map_step(&stack(), 1.0).expect("a step");
        let FinishKind::PixelMath(math) = &step.kind else {
            panic!("not pixel math");
        };
        assert_eq!(math.reads.len(), 1);
        assert_eq!(math.reads[0].input, 2);
        let drawn = |ratio: f32| {
            let mut sample = [0.02 + 0.001 * ratio];
            math.reads[0].transfer.apply(&mut sample);
            math.apply([0.5; 3], &sample, &mut Vec::new(), &mut Vec::new())
        };
        for ratio in [0.0, 0.5, 1.0, 2.0, 10.0, 40.0, 100.0, 900.0] {
            let (drawn, color) = (drawn(ratio), working_color(color_of(ratio)));
            for (drawn, color) in drawn.iter().zip(color) {
                assert!((drawn - color).abs() < 0.004, "{ratio}: {drawn} {color}");
            }
        }
        // Darker than the sky is drawn as the sky is, and past the last
        // color as it is.
        assert_eq!(drawn(-5.0), drawn(0.0));
        assert_eq!(drawn(500.0), drawn(5000.0));
    }

    #[test]
    fn the_map_s_colors_grow_brighter() {
        let light = |at: usize| {
            let color = color_along(at as f32 / 100.0);
            0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2]
        };
        assert!((1..=100).all(|at| light(at) > light(at - 1)));
        for (at, (ratio, color)) in COLORS.iter().enumerate() {
            let place = at as f32 / (COLORS.len() - 1) as f32;
            for (drawn, color) in color_along(place).iter().zip(color) {
                assert!((drawn - color).abs() < 1e-5, "{ratio}");
            }
        }
    }

    #[test]
    fn the_share_above_a_ratio_is_of_what_the_stack_covers() {
        let blocks = [0.02, f32::NAN, 0.0225, 0.0235, 0.04];
        let measured = stack().measured;
        assert_eq!(share_above(&blocks, &measured, 3.0), 0.5);
        assert_eq!(share_above(&blocks, &measured, 10.0), 0.25);
        assert_eq!(share_above(&[], &measured, 3.0), 0.0);
    }

    #[test]
    fn a_square_s_mean_leaves_out_what_the_stack_does_not_cover() {
        let square = StackSquare {
            stack: stack(),
            samples: vec![0.1, f32::NAN, 0.3, 0.9],
        };
        assert_eq!(square.mean(|at| at < 3), Some(0.2));
        assert_eq!(square.mean(|at| at == 1), None);
    }
}
