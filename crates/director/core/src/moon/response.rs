//! Measure how a rig's filter responds to moonlight, from the background
//! noise of frames it already took.
//!
//! The noise of each frame, as a variance, is fitted as
//!
//! ```text
//! noise = target's own level + air × dark sky + response × moonlight
//! ```
//!
//! Nebulosity and the camera are in the target's own level, so neither reads
//! as moonlight, and a target shot only in moonlight still adds evidence. The
//! fit gives outliers such as frames taken through cloud less weight.

use super::light::MoonlightResponse;
use std::collections::{BTreeMap, BTreeSet};

/// One frame's background noise and the sky it was taken under.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observation {
    /// Tells targets apart; each has a level of its own.
    pub target: i64,
    /// Tells nights apart, so that one odd night is not a measurement.
    pub night: i64,
    /// [`super::light::MoonlitSky::moonlight`] at the frame.
    pub moonlight: f64,
    /// [`super::light::MoonlitSky::dark_sky`] at the frame.
    pub dark_sky: f64,
    /// The background's variance, in any unit the frames share.
    pub noise_variance: f64,
}

/// A frame counts as moonlit from this much moonlight.
const MOONLIT: f64 = 0.5;
pub const MIN_MOONLIT_FRAMES: usize = 20;
/// Moonlight this bright is about a third of a full Moon's, a quarter of the
/// sky away from it. A fit to fainter moonlight alone would be stretched
/// many times over to predict a full Moon.
const BRIGHT: f64 = 3.0;
pub const MIN_BRIGHT_NIGHTS: usize = 3;
pub const MIN_FRAMES: usize = 40;
/// Frames a target needs before its level counts.
const MIN_TARGET_FRAMES: usize = 5;
/// The moonlight term must be this many times its own uncertainty.
const MIN_SIGNIFICANCE: f64 = 4.0;
/// The level of a field without much nebulosity: this far up the targets'
/// levels, so that one wrong target does not set it.
const QUIET_TARGET: f64 = 0.2;

/// What the frames of one filter show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    pub frames: usize,
    pub moonlit_frames: usize,
    /// Nights with a frame in bright moonlight.
    pub bright_nights: usize,
    /// The variance of a frame taken overhead in a dark sky, on a target
    /// without much nebulosity, in the observations' unit.
    pub dark_variance: f64,
    /// The part of it that is sky.
    pub sky_share: f64,
    /// The variance that moonlight as bright as a dark sky adds, when enough
    /// frames were moonlit to tell.
    pub moonlight_variance: Option<f64>,
}

impl Measured {
    /// The response, with `moonlight_variance` measured here or taken from
    /// another filter of the rig.
    pub fn response(&self, moonlight_variance: f64) -> Option<MoonlightResponse> {
        let response = MoonlightResponse {
            moonlight: moonlight_variance / self.dark_variance,
            sky: self.sky_share,
        };
        response.is_valid().then_some(response)
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    match values.len() {
        0 => 0.0,
        n if n % 2 == 1 => values[n / 2],
        n => (values[n / 2 - 1] + values[n / 2]) / 2.0,
    }
}

/// One weighted pass: the moonlight and dark-sky terms, and each target's
/// level, with the targets' levels taken out first.
struct Pass {
    moonlight: f64,
    dark_sky: f64,
    levels: BTreeMap<i64, f64>,
    /// The moonlight term's inverse variance per unit of residual variance.
    information: f64,
}

fn pass(observations: &[&Observation], weights: &[f64], with_sky: bool) -> Option<Pass> {
    let mut means: BTreeMap<i64, [f64; 4]> = BTreeMap::new();
    for (o, w) in observations.iter().zip(weights) {
        let sums = means.entry(o.target).or_default();
        sums[0] += w;
        sums[1] += w * o.moonlight;
        sums[2] += w * o.dark_sky;
        sums[3] += w * o.noise_variance;
    }
    for sums in means.values_mut() {
        let total = sums[0];
        sums[1..].iter_mut().for_each(|sum| *sum /= total);
    }
    let (mut mm, mut ss, mut ms, mut my, mut sy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (o, w) in observations.iter().zip(weights) {
        let [_, moon_mean, sky_mean, noise_mean] = means[&o.target];
        let (m, s, y) = (
            o.moonlight - moon_mean,
            o.dark_sky - sky_mean,
            o.noise_variance - noise_mean,
        );
        mm += w * m * m;
        ss += w * s * s;
        ms += w * m * s;
        my += w * m * y;
        sy += w * s * y;
    }
    // Without moonlit frames, or with every frame at one altitude, a term
    // has nothing to be told from and is left at zero.
    let has_moon = mm > 1e-9;
    let has_sky = with_sky && ss > 1e-9;
    let determinant = mm * ss - ms * ms;
    let (moonlight, dark_sky, information) = match (has_moon, has_sky) {
        (true, true) if determinant > 1e-9 * mm * ss => (
            (my * ss - sy * ms) / determinant,
            (sy * mm - my * ms) / determinant,
            determinant / ss,
        ),
        (true, _) => (my / mm, 0.0, mm),
        (false, true) => (0.0, sy / ss, 0.0),
        (false, false) => (0.0, 0.0, 0.0),
    };
    if with_sky && dark_sky < 0.0 {
        // A sky that darkens toward the horizon is chance, or cloud.
        return pass(observations, weights, false);
    }
    let levels = means
        .iter()
        .map(|(target, [_, m, s, y])| (*target, y - moonlight * m - dark_sky * s))
        .collect();
    (moonlight.is_finite() && dark_sky.is_finite()).then_some(Pass {
        moonlight,
        dark_sky,
        levels,
        information,
    })
}

/// Fit the frames of one filter, taken with the same exposure, gain, offset
/// and binning. `None` when there are too few, or nothing to compare.
pub fn measure(observations: &[Observation]) -> Option<Measured> {
    let mut counts: BTreeMap<i64, usize> = BTreeMap::new();
    let usable = |o: &&Observation| {
        o.noise_variance.is_finite()
            && o.noise_variance > 0.0
            && o.moonlight.is_finite()
            && o.moonlight >= 0.0
            && o.dark_sky.is_finite()
    };
    for o in observations.iter().filter(usable) {
        *counts.entry(o.target).or_default() += 1;
    }
    let observations: Vec<&Observation> = observations
        .iter()
        .filter(usable)
        .filter(|o| counts[&o.target] >= MIN_TARGET_FRAMES)
        .collect();
    if observations.len() < MIN_FRAMES {
        return None;
    }
    let mut weights = vec![1.0; observations.len()];
    let mut fitted = pass(&observations, &weights, true)?;
    let mut scale = 0.0;
    for _ in 0..40 {
        let residuals: Vec<f64> = observations
            .iter()
            .map(|o| {
                o.noise_variance
                    - fitted.levels[&o.target]
                    - fitted.dark_sky * o.dark_sky
                    - fitted.moonlight * o.moonlight
            })
            .collect();
        let mut sizes: Vec<f64> = residuals.iter().map(|r| r.abs()).collect();
        scale = 1.4826 * median(&mut sizes);
        if scale <= 1e-12 {
            break;
        }
        // Huber weights: full inside 1.5 deviations, less beyond.
        for (weight, residual) in weights.iter_mut().zip(&residuals) {
            *weight = (1.5 * scale / residual.abs()).min(1.0);
        }
        let next = pass(&observations, &weights, true)?;
        let moved = (next.moonlight - fitted.moonlight).abs();
        fitted = next;
        if moved <= 1e-6 * fitted.moonlight.abs() {
            break;
        }
    }
    let mut levels: Vec<f64> = fitted
        .levels
        .values()
        .map(|level| level + fitted.dark_sky)
        .collect();
    levels.sort_by(f64::total_cmp);
    let dark_variance = levels[((levels.len() - 1) as f64 * QUIET_TARGET).round() as usize];
    if !dark_variance.is_finite() || dark_variance <= 0.0 {
        return None;
    }
    let moonlit: Vec<_> = observations
        .iter()
        .filter(|o| o.moonlight >= MOONLIT)
        .collect();
    let bright_nights = moonlit
        .iter()
        .filter(|o| o.moonlight >= BRIGHT)
        .map(|o| o.night)
        .collect::<BTreeSet<_>>()
        .len();
    let significant = fitted.moonlight > 0.0
        && fitted.moonlight * fitted.information.sqrt() >= MIN_SIGNIFICANCE * scale;
    Some(Measured {
        frames: observations.len(),
        moonlit_frames: moonlit.len(),
        bright_nights,
        dark_variance,
        sky_share: (fitted.dark_sky / dark_variance).clamp(0.0, 1.0),
        moonlight_variance: (significant
            && moonlit.len() >= MIN_MOONLIT_FRAMES
            && bright_nights >= MIN_BRIGHT_NIGHTS)
            .then_some(fitted.moonlight),
    })
}
