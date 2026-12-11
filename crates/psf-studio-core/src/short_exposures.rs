//! Short exposures for a saturated core: a stack of short exposures takes
//! the place of a stack of long ones where the long one is saturated,
//! while both are still linear.
//!
//! The short stack is brought to the long one's brightness by the light
//! the two share below saturation ([`matched`]). It then replaces
//! the long stack's brightest pixels, gradually, so no step shows between
//! the two. The joined stack holds light brighter than the long stack
//! could.

/// Where the short stack starts to replace the long one, and where the
/// short stack is all there is, as shares of the long stack's brightest
/// light above its sky. A stack of many frames is dimmed well below its
/// brightest sample where only some frames were saturated, so the join
/// starts early; that far above the sky the short stack's own noise does
/// not show.
const FROM: f64 = 0.25;
const TO: f64 = 0.5;

/// How much brighter than the long stack's brightest sample the short
/// stack must reach, brought to the long stack's brightness, to be worth
/// joining.
const BRIGHTER: f64 = 1.05;

/// How many samples reach a stack's brightest light ([`brightest`]).
const FEW: usize = 16;

/// The side of a square whose mean is matched, in pixels.
const SQUARE: usize = 8;

/// The share of the long stack's brightest light below which a sample is
/// taken not to be saturated.
const UNSATURATED: f64 = 0.8;

/// The steps of brightness the squares are sorted into; the fewest squares
/// a step is read from, the most a step counts as in the fit, and the
/// fewest steps a line is fitted through.
const STEPS: usize = 40;
const STEP_SQUARES: usize = 5;
const MOST_WEIGHT: usize = 100;
const FEWEST_STEPS: usize = 5;

/// The sky is the level one square in this many is darker than.
const SKY: usize = 20;

/// How far above the sky the brightest square must be, as a multiple of
/// the sky's noise, for the two stacks to share light.
const ABOVE_NOISE: f64 = 30.0;

/// How far the steps may lie from the line, as a share of their spread
/// along it.
const ON_A_LINE: f64 = 0.1;

/// How two stacks were joined.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Joined {
    /// What the short stack's samples were multiplied by.
    pub gain: f32,
    /// The share of the long stack's pixels the short stack changed.
    pub share: f64,
    /// The brightest light the joined stack holds over the brightest the
    /// long stack held.
    pub range: f64,
}

/// Why two stacks were not joined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotJoined {
    /// They share too little light to bring one to the other's brightness.
    NotMatched,
    /// The short stack holds no light the long one does not, so it was not
    /// made of shorter exposures.
    NotShorter,
}

/// Joins `short` into `long`, two images `width` pixels wide whose pixels
/// are the same places in the sky. `long` is not changed when the two
/// cannot be joined.
pub fn join(long: &mut [f32], short: &[f32], width: usize) -> Result<Joined, NotJoined> {
    let top = brightest(long).ok_or(NotJoined::NotMatched)?;
    let reaches = brightest(short).ok_or(NotJoined::NotMatched)?;
    let Match { gain, offset, sky } = matched((short, reaches), (long, top), width)?;
    let was = top - sky;
    let reaches = gain * reaches + offset - sky;
    if was <= 0.0 || reaches < BRIGHTER * was {
        return Err(NotJoined::NotShorter);
    }
    let (from, to) = (sky + FROM * was, sky + TO * was);
    let mut changed = 0_usize;
    for (sample, short) in long.iter_mut().zip(short) {
        let at = (f64::from(*sample) - from) / (to - from);
        if at <= 0.0 || !at.is_finite() || !short.is_finite() {
            continue;
        }
        let at = at.min(1.0);
        let share = (at * at * (3.0 - 2.0 * at)) as f32;
        *sample += share * ((gain * f64::from(*short) + offset) as f32 - *sample);
        changed += 1;
    }
    Ok(Joined {
        gain: gain as f32,
        share: changed as f64 / long.len().max(1) as f64,
        range: (brightest(long).unwrap_or(top) - sky) / was,
    })
}

/// The brightest light a stack holds: what [`FEW`] of its samples reach,
/// so a hot pixel is not taken for it. `None` for a stack of fewer.
fn brightest(samples: &[f32]) -> Option<f64> {
    let mut finite: Vec<f32> = samples
        .iter()
        .copied()
        .filter(|sample| sample.is_finite())
        .collect();
    if finite.len() < FEW {
        return None;
    }
    let at = finite.len() - FEW;
    Some(f64::from(
        *finite.select_nth_unstable_by(at, f32::total_cmp).1,
    ))
}

/// How a short stack's samples are brought to a long one's, and the long
/// stack's sky.
struct Match {
    gain: f64,
    offset: f64,
    sky: f64,
}

/// Matches `short` to `long`, each with its brightest light, on the light
/// both show below saturation.
///
/// The means of small squares are sorted into steps of brightness by the
/// long stack, the less noisy of the two, and a line is fitted through the
/// steps' medians. Nearly every square is sky, so a fit of the squares
/// themselves would follow the noise of the sky.
fn matched(
    (short, short_top): (&[f32], f64),
    (long, long_top): (&[f32], f64),
    width: usize,
) -> Result<Match, NotJoined> {
    let height = long.len().checked_div(width).unwrap_or(0);
    let mut squares: Vec<(f64, f64)> = Vec::new();
    // How far apart neighboring samples are, for the noise.
    let mut apart: Vec<f64> = Vec::new();
    for y in (0..height / SQUARE).map(|row| row * SQUARE) {
        'square: for x in (0..width / SQUARE).map(|column| column * SQUARE) {
            let (mut of_long, mut of_short) = (0.0, 0.0);
            for row in y..y + SQUARE {
                for at in row * width + x..row * width + x + SQUARE {
                    let (long, short) = (f64::from(long[at]), f64::from(short[at]));
                    if !long.is_finite()
                        || !short.is_finite()
                        || long > UNSATURATED * long_top
                        || short > UNSATURATED * short_top
                    {
                        continue 'square;
                    }
                    of_long += long;
                    of_short += short;
                }
            }
            let samples = (SQUARE * SQUARE) as f64;
            squares.push((of_long / samples, of_short / samples));
            let at = y * width + x;
            apart.push(f64::from(long[at + 1] - long[at]).abs());
        }
    }
    let median = |values: &mut Vec<f64>| -> Option<f64> {
        let middle = values.len() / 2;
        (!values.is_empty()).then(|| *values.select_nth_unstable_by(middle, f64::total_cmp).1)
    };
    // Each square's noise, from samples side by side: half of the
    // differences between them are less than 0.95 of a sample's noise.
    let noise = median(&mut apart).unwrap_or(0.0) / 0.95 / SQUARE as f64;
    let mut levels: Vec<f64> = squares.iter().map(|(long, _)| *long).collect();
    levels.sort_unstable_by(f64::total_cmp);
    // An object may fill most of the picture, so the sky is the level few
    // squares are darker than.
    let sky = *levels
        .get(levels.len() / SKY)
        .ok_or(NotJoined::NotMatched)?;
    let most = levels.last().copied().unwrap_or(sky);
    if most - sky <= ABOVE_NOISE * noise || most <= sky {
        return Err(NotJoined::NotMatched);
    }
    let mut steps: Vec<(Vec<f64>, Vec<f64>)> = vec![Default::default(); STEPS];
    for (long, short) in &squares {
        let at = ((long - sky) / (most - sky) * STEPS as f64).clamp(0.0, (STEPS - 1) as f64);
        let step = &mut steps[at as usize];
        step.0.push(*long);
        step.1.push(*short);
    }
    // Each step's median, with the number of squares it is of.
    let points: Vec<(f64, f64, f64)> = steps
        .iter_mut()
        .filter(|(long, _)| long.len() >= STEP_SQUARES)
        .filter_map(|(long, short)| {
            let count = long.len().min(MOST_WEIGHT) as f64;
            Some((median(long)?, median(short)?, count))
        })
        .collect();
    if points.len() < FEWEST_STEPS {
        return Err(NotJoined::NotMatched);
    }
    // The short stack as a line of the long one, which has less noise.
    let total: f64 = points.iter().map(|(_, _, count)| count).sum();
    let mean = |of: &dyn Fn(&(f64, f64, f64)) -> f64| -> f64 {
        points.iter().map(|point| of(point) * point.2).sum::<f64>() / total
    };
    let (long, short) = (mean(&|point| point.0), mean(&|point| point.1));
    let spread = mean(&|point| (point.0 - long).powi(2));
    let slope = mean(&|point| (point.0 - long) * (point.1 - short)) / spread;
    let off = mean(&|point| (point.1 - short - slope * (point.0 - long)).powi(2)).sqrt();
    let span = slope * spread.sqrt();
    if !slope.is_finite() || slope <= 0.0 || off > ON_A_LINE * span {
        return Err(NotJoined::NotMatched);
    }
    Ok(Match {
        gain: 1.0 / slope,
        offset: long - short / slope,
        sky,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 512;

    /// A field of stars over a sky, with a wide bright core, as a stack
    /// of exposures of `time` sees it: light above 1 is lost.
    fn stack(time: f32, seed: u32) -> Vec<f32> {
        let mut state = seed;
        let mut noise = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1 << 24) as f32 - 0.5
        };
        let mut samples = vec![0.0; WIDTH * WIDTH];
        for y in 0..WIDTH {
            for x in 0..WIDTH {
                let core = ((x as f32 - 256.0).powi(2) + (y as f32 - 256.0).powi(2)) / 1800.0;
                let mut light = 4.0 * (-core).exp();
                let star = ((x % 32) as f32 - 16.0).powi(2) + ((y % 32) as f32 - 16.0).powi(2);
                light += 0.15 * (-star / 6.0).exp();
                samples[y * WIDTH + x] = (time * (0.01 + light)).min(1.0) + 0.0004 * noise();
            }
        }
        samples
    }

    #[test]
    fn a_saturated_core_is_filled_from_shorter_exposures() {
        let long = stack(1.0, 1);
        let short = stack(0.1, 2);
        let mut joined = long.clone();
        let words = join(&mut joined, &short, WIDTH).unwrap();
        assert!((words.gain - 10.0).abs() < 0.05, "{words:?}");
        assert!(words.range > 3.5, "{words:?}");
        assert!(words.share > 0.005 && words.share < 0.1, "{words:?}");
        // The core is as bright as the sky sent, and keeps its shape.
        let at = |samples: &[f32], x: usize| samples[256 * WIDTH + x];
        assert_eq!(at(&long, 256), at(&long, 256).min(1.001));
        for x in [256, 270, 285, 300, 320] {
            let truth = 0.01
                + 4.0 * (-((x as f32 - 256.0).powi(2)) / 1800.0).exp()
                + 0.15 * (-(((x % 32) as f32 - 16.0).powi(2) + 256.0) / 6.0).exp();
            assert!(
                (at(&joined, x) / truth - 1.0).abs() < 0.04,
                "{x}: {} for {truth}",
                at(&joined, x)
            );
        }
        // The sky and the faint light are the long stack's own.
        assert_eq!(at(&joined, 20), at(&long, 20));
    }

    #[test]
    fn a_stack_no_shorter_is_not_joined() {
        let long = stack(0.1, 1);
        let mut kept = long.clone();
        assert_eq!(
            join(&mut kept, &stack(1.0, 2), WIDTH),
            Err(NotJoined::NotShorter)
        );
        assert_eq!(kept, long);
        // A stack that shows little but the noise of the sky shares no
        // light to match, and is not joined at a wrong brightness.
        let mut faint: Vec<f32> = stack(1.0, 1)
            .iter()
            .map(|light| light.min(0.0104))
            .collect();
        let was = faint.clone();
        assert_eq!(
            join(&mut faint, &stack(0.1, 2), WIDTH),
            Err(NotJoined::NotMatched)
        );
        assert_eq!(faint, was);
        let dark = vec![0.0; long.len()];
        assert_eq!(join(&mut kept, &dark, WIDTH), Err(NotJoined::NotMatched));
        assert_eq!(kept, long);
    }

    #[test]
    fn a_pixel_the_short_exposures_do_not_cover_keeps_its_sample() {
        let long = stack(1.0, 1);
        let mut short = stack(0.1, 2);
        short[256 * WIDTH + 256] = f32::NAN;
        let mut joined = long.clone();
        join(&mut joined, &short, WIDTH).unwrap();
        assert_eq!(joined[256 * WIDTH + 256], long[256 * WIDTH + 256]);
    }
}
