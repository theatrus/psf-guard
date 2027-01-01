//! The continuum under an emission line, from the color at each place.
//!
//! One scale for the whole picture is right for stars of middling color. The
//! line sits to one side of the middle of its broadband filter, so a red star
//! gives the line another share of its broadband light than a blue one. One
//! scale leaves light at some stars and takes too much at others. In a
//! galaxy, one scale that clears the red core takes too much from the blue
//! arms, or the other way round. Here the scale follows the color.
//!
//! In magnitudes, the continuum in a line's filter is close to a straight
//! line in color (Ogle et al. 2026, doi:10.3847/1538-4357/ae733a):
//!
//! - H-alpha and SII lie inside R: `line - R = a + b (G - R)`.
//! - OIII lies between G and B: `line - G = a + b (B - G)`.
//!
//! The slope `b` has either sign. It depends on where in the filter the line
//! lies.
//!
//! For the field stars the same is written in fluxes, as a weight for each of
//! the two broadband images: `line = a R + b G`. The weight of the second may
//! be negative, which weights held at zero or above cannot stand in for. The
//! weights apply to the whole picture, and need no map of its color.
//!
//! Old and young stars in a galaxy do not follow the field stars' relation or
//! each other's. There the relation is fitted to the galaxy itself, split by
//! `B - R` into thirds. Photometric & Color Continuum Subtraction (Tim
//! Schaeffer, Deep Sky Collective) describes weights from star photometry for
//! nebulae, and three such fits for a galaxy. This is an implementation of
//! its own, which differs in four ways:
//!
//! - The stars' weights may be negative.
//! - The galaxy's colors are those of blocks of pixels. One pixel's color is
//!   noisy, and noise in the color flattens the fitted slope and ends up in
//!   the line. The brightness stays that of each pixel.
//! - Between the middles of two thirds, the two fits are blended, so the
//!   subtraction has no step where one third ends.
//! - The light needed to trust a color comes from the sky's measured noise.

use crate::color::{ColorContinuum, ContinuumColors, EmissionProcessing, StackColorRole};
use seiza_stacking::{
    aperture_photometry, ApertureGeometry, ApertureMaps, AperturePhotometryOptions,
    ContinuumDiagnostics, ContinuumSkipReason, LinearImage,
};

/// The version of the fits and the subtraction. Raise it when either gives
/// other pixels, so that PSF Guard subtracts again instead of using a kept
/// result.
pub const VERSION: u32 = 1;

/// The side of a block, in pixels.
const BLOCK: usize = 4;

/// The fewest blocks each third of the galaxy is fitted from.
const FEWEST_BLOCKS: usize = 40;

/// The fewest stars their weights are fitted from.
const FEWEST_STARS: usize = 12;

/// How many spreads from the fit a star stops counting at.
const STAR_CLIP: f64 = 4.685;

/// The share of the largest lit region another must have to count as galaxy
/// too, and the fewest blocks it must have. Field stars have less.
const REGION_SHARE: f64 = 0.05;
const REGION_BLOCKS: usize = 64;

/// How far above its noise the line's continuum must be expected for a block
/// to be fitted. It is the expected continuum that counts, not the line's own
/// sample, because choosing blocks by that sample would favor bright noise.
const LINE_SNR: f64 = 5.0;

/// How many spreads from the fitted line a block may lie. Blocks brighter in
/// the line than that have emission.
const CLIP: f64 = 2.5;

/// How many spreads from its third's middle color a fitted block may lie.
const COLOR_CLIP: f64 = 2.5;

/// The color spread, in magnitudes, below which a third has no slope to fit.
const LEAST_COLOR_SPREAD: f64 = 0.005;

/// The broadband image of which the line's continuum is a share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Basis {
    /// R, with the color `G - R`: H-alpha and SII.
    Red,
    /// G, with the color `B - G`: OIII.
    Green,
}

impl Basis {
    fn of(line: StackColorRole) -> Self {
        if line == StackColorRole::Oiii {
            Self::Green
        } else {
            Self::Red
        }
    }

    /// The image the line's continuum is a share of, and the one its color
    /// is measured against.
    fn images<'a>(self, broadband: &Broadband<'a>) -> Option<[&'a LinearImage; 2]> {
        Some(match self {
            Self::Red => [broadband.red?, broadband.green?],
            Self::Green => [broadband.green?, broadband.blue?],
        })
    }
}

/// The stacks the continuum is made from, on one grid with the line, all
/// with their stars or all without them. The field stars' colors need R and
/// G under H-alpha and SII, and G and B under OIII. A galaxy's need all
/// three.
#[derive(Clone, Copy)]
pub struct Broadband<'a> {
    pub red: Option<&'a LinearImage>,
    pub green: Option<&'a LinearImage>,
    pub blue: Option<&'a LinearImage>,
}

/// How the continuum in the line goes with color in one third of a galaxy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorFit {
    /// The line minus the broadband magnitude at a color of zero.
    pub intercept: f64,
    /// How much that changes for each magnitude of color.
    pub slope: f64,
    /// The standard error of the slope.
    pub slope_error: f64,
    /// The blocks the fit used.
    pub used: usize,
    /// The blocks left out because the line is brighter there.
    pub emission: usize,
    /// The middle color.
    center: f64,
    /// The third's middle `B - R`.
    population: f64,
    /// The range of color fitted. A color outside it is read as its end.
    colors: [f64; 2],
}

impl ColorFit {
    /// The continuum as a share of the broadband light at `color`.
    fn share(&self, color: f64) -> f64 {
        let color = color.clamp(self.colors[0], self.colors[1]);
        10.0_f64.powf(-0.4 * (self.intercept + self.slope * color))
    }

    /// The share at the middle color.
    fn middle_share(&self) -> f64 {
        self.share(self.center)
    }
}

/// The shares of two broadband images that make up the field stars' light in
/// a line: R and G under H-alpha and SII, G and B under OIII. The second may
/// be negative.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StarWeights {
    pub weights: [f64; 2],
    /// The stars the fit used.
    pub used: usize,
    /// The usual share of a star's light left in the line.
    pub left: f64,
    /// The usual star in the two images and the line.
    pub usual: UsualLight,
}

/// How a usual source of continuum compares in the line and the two images
/// of its weights. A display that adds the line to a broadband picture
/// scales it by this, because the continuum itself has no one scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsualLight {
    /// The light in the line, as a share of that in the first image.
    pub share: f64,
    /// The light in the second image, as a multiple of that in the first.
    pub other: f64,
}

/// A line with its continuum subtracted by color, and what the fits found.
#[derive(Debug)]
pub struct ColorLine {
    /// The line, which keeps its own sky level.
    pub image: LinearImage,
    /// What was found in the galaxy, when its colors were followed.
    pub galaxy: Option<GalaxyFit>,
    /// The usual star, or without star weights the galaxy's edge.
    pub usual: UsualLight,
    /// The shares of the two images subtracted outside a galaxy.
    around: [f64; 2],
    /// The sky of the two images, which is not subtracted.
    sky: [f64; 2],
}

impl ColorLine {
    /// The level, after the subtraction, of a place outside a galaxy where
    /// the line was at `line` and the two images of its weights at `images`.
    pub fn level(&self, line: f64, images: [f64; 2]) -> f64 {
        line - self.around[0] * (images[0] - self.sky[0])
            - self.around[1] * (images[1] - self.sky[1])
    }

    /// What was subtracted, in words for a run's report. `stars` are the
    /// weights the subtraction used.
    pub fn words(
        &self,
        role: StackColorRole,
        color: &ColorContinuum,
        stars: Option<&StarWeights>,
    ) -> String {
        let [first, second] = match Basis::of(role) {
            Basis::Red => ["R", "G"],
            Basis::Green => ["G", "B"],
        };
        let star_words = stars.map(|stars| {
            format!(
                "star colors: weights {first} {:.3}, {second} {:.3} from {} stars, {:.1}% of their light left",
                stars.weights[0],
                stars.weights[1],
                stars.used,
                stars.left * 100.0
            )
        });
        let mut words = match &self.galaxy {
            None => star_words.unwrap_or_default(),
            Some(galaxy) => {
                let [red, middle, blue] = galaxy.thirds.map(|fit| fit.slope);
                format!(
                    "galaxy colors: slopes {red:.2} in the reddest third, {middle:.2} in the middle and {blue:.2} in the bluest, over {:.1}% of the picture; around it {}",
                    galaxy.covered * 100.0,
                    star_words.unwrap_or_else(|| "the scale of the galaxy's edge".to_string())
                )
            }
        };
        if color.strength != 1.0 {
            words.push_str(&format!("; strength {:.0}%", color.strength * 100.0));
        }
        words
    }
}

/// The continuum of a galaxy.
#[derive(Clone, Copy, Debug)]
pub struct GalaxyFit {
    /// The fits of the red, middle and blue thirds.
    pub thirds: [ColorFit; 3],
    /// The share of the picture the galaxy's colors were used in.
    pub covered: f64,
}

/// Fits the field stars for a subtraction by `color`. Seiza's checks, whose
/// findings are in `diagnostics`, choose the stars. Its own weights are not
/// used, because they cannot be negative.
///
/// `Ok(None)` when there are no weights to use. The error is why the stars'
/// colors cannot be followed, when `color` follows nothing else.
pub fn fit_field_stars(
    role: StackColorRole,
    line: &LinearImage,
    broadband: Broadband<'_>,
    diagnostics: Option<&ContinuumDiagnostics>,
    color: &ColorContinuum,
    config: &EmissionProcessing,
) -> Result<Option<StarWeights>, String> {
    let positions: Vec<[f64; 2]> = diagnostics
        .iter()
        .flat_map(|diagnostics| &diagnostics.stars)
        // A star Seiza left out as an outlier may only have a strong color.
        .filter(|star| matches!(star.rejection, None | Some(ContinuumSkipReason::Outlier)))
        .map(|star| [star.x, star.y])
        .collect();
    let photometry = &config.photometry;
    let geometry = ApertureGeometry::new(
        photometry.aperture_radius,
        photometry.annulus_inner,
        photometry.annulus_outer,
    );
    let Some(stars) = fit_stars(role, line, broadband, &positions, geometry) else {
        return Ok(None);
    };
    if stars.left <= config.fit.max_fractional_error {
        return Ok(Some(stars));
    }
    if color.colors == ContinuumColors::Galaxy {
        return Ok(None);
    }
    Err(format!(
        "the weights that fit the stars best leave {:.0}% of their light in the line",
        stars.left * 100.0
    ))
}

/// Fits the weights of the field stars at `positions` under the line `role`,
/// on stacks that still have their stars. `None` when a stack is missing or
/// too few stars can be measured.
pub fn fit_stars(
    role: StackColorRole,
    line: &LinearImage,
    broadband: Broadband<'_>,
    positions: &[[f64; 2]],
    geometry: ApertureGeometry,
) -> Option<StarWeights> {
    let [base, other] = Basis::of(role).images(&broadband)?;
    let options = AperturePhotometryOptions::new(geometry);
    let measure = |image: &LinearImage| {
        let stars =
            aperture_photometry(image, positions, &options, &ApertureMaps::default()).ok()?;
        Some(
            stars
                .iter()
                .map(|star| {
                    star.flux
                        .filter(|flux| *flux > 0.0 && !star.flags.missing_coverage)
                })
                .collect::<Vec<_>>(),
        )
    };
    let (line, base, other) = (measure(line)?, measure(base)?, measure(other)?);
    // Each star's light in the two images, as a share of its light in the
    // line, so that a bright star counts no more than a faint one.
    let stars: Vec<[f64; 2]> = line
        .iter()
        .zip(&base)
        .zip(&other)
        .filter_map(|((line, base), other)| {
            let line = (*line)?;
            Some([(*base)? / line, (*other)? / line])
        })
        .collect();
    weigh(&stars)
}

/// The weights with which the two images add up to 1 for each star, by least
/// squares in which a star counts for less the further it lies from the fit.
fn weigh(stars: &[[f64; 2]]) -> Option<StarWeights> {
    if stars.len() < FEWEST_STARS {
        return None;
    }
    let left =
        |weights: [f64; 2], star: &[f64; 2]| 1.0 - weights[0] * star[0] - weights[1] * star[1];
    // From the first image alone.
    let mut shares: Vec<f64> = stars.iter().map(|star| 1.0 / star[0]).collect();
    let mut weights = [median(&mut shares), 0.0];
    for _ in 0..100 {
        let mut distances: Vec<f64> = stars.iter().map(|star| left(weights, star).abs()).collect();
        // No limit narrower than rounding, for stars that all fit exactly.
        let limit = (STAR_CLIP * 1.4826 * median(&mut distances)).max(1e-9);
        let mut sums = [0.0; 5];
        for star in stars {
            let distance = left(weights, star) / limit;
            if distance.abs() >= 1.0 {
                continue;
            }
            let counts = (1.0 - distance * distance).powi(2);
            let [base, other] = *star;
            for (sum, term) in
                sums.iter_mut()
                    .zip([base * base, base * other, other * other, base, other])
            {
                *sum += counts * term;
            }
        }
        let [bb, bo, oo, b, o] = sums;
        let spread = bb * oo - bo * bo;
        let next = if spread > 1e-6 * bb * oo {
            [(b * oo - o * bo) / spread, (o * bb - b * bo) / spread]
        } else if bb > 0.0 {
            // The stars are all of one color, so one image does.
            [b / bb, 0.0]
        } else {
            return None;
        };
        let moved = (next[0] - weights[0])
            .abs()
            .max((next[1] - weights[1]).abs());
        weights = next;
        if moved < 1e-7 * weights[0].abs() {
            break;
        }
    }
    let mut distances: Vec<f64> = stars.iter().map(|star| left(weights, star).abs()).collect();
    let usual = median(&mut distances);
    let limit = (STAR_CLIP * 1.4826 * usual).max(1e-9);
    let used = distances.iter().filter(|left| **left < limit).count();
    if used < FEWEST_STARS || weights.iter().any(|weight| !weight.is_finite()) {
        return None;
    }
    let mut others: Vec<f64> = stars.iter().map(|[base, other]| other / base).collect();
    Some(StarWeights {
        weights,
        used,
        left: usual,
        usual: UsualLight {
            share: median(&mut shares),
            other: median(&mut others),
        },
    })
}

/// The mean light of each block in the line, R, G and B, above the sky. A
/// block with a missing sample in any of them has none.
struct Blocks {
    columns: usize,
    rows: usize,
    light: Vec<Option<[f64; 4]>>,
    sky: [f64; 4],
    noise: [f64; 4],
}

const LINE: usize = 0;
const RED: usize = 1;
const GREEN: usize = 2;
const BLUE: usize = 3;

/// Subtracts the continuum from `line`, the stack of `role`, by the colors
/// `settings` ask for. `stars` are the field stars' weights ([`fit_stars`]).
/// Without them, the light around a galaxy is subtracted at the scale of the
/// galaxy's edge.
///
/// The error is why there is nothing to subtract by, in words for the run's
/// report.
pub fn subtract(
    role: StackColorRole,
    line: &LinearImage,
    broadband: Broadband<'_>,
    settings: &ColorContinuum,
    stars: Option<&StarWeights>,
) -> Result<ColorLine, String> {
    settings.validate()?;
    let basis = Basis::of(role);
    let [base, other] = basis.images(&broadband).ok_or(match basis {
        Basis::Red => "star colors need the R and G stacks",
        Basis::Green => "star colors need the G and B stacks",
    })?;
    let follows_galaxy = settings.colors == ContinuumColors::Galaxy;
    let planes = match (broadband.red, broadband.green, broadband.blue) {
        (Some(red), Some(green), Some(blue)) => [line, red, green, blue],
        _ if follows_galaxy => {
            return Err("a galaxy's colors need the R, G and B stacks".into());
        }
        // The stars' weights need two images. One of them stands in for the
        // third.
        _ => match basis {
            Basis::Red => [line, base, other, other],
            Basis::Green => [line, base, base, other],
        },
    };
    if planes.iter().any(|plane| {
        plane.channels != 1 || plane.width != line.width || plane.height != line.height
    }) {
        return Err("the line and its broadband stacks must be on one grid".into());
    }
    let blocks = Blocks::measure(planes)?;
    let (base_sky, other_sky) = match basis {
        Basis::Red => (blocks.sky[RED], blocks.sky[GREEN]),
        Basis::Green => (blocks.sky[GREEN], blocks.sky[BLUE]),
    };
    let followed = follows_galaxy
        .then(|| follow_galaxy(&blocks, basis, settings))
        .transpose()?;
    let (around, usual) = match (stars, &followed) {
        (Some(stars), _) => (stars.weights, stars.usual),
        (None, Some(galaxy)) => ([galaxy.edge.share, 0.0], galaxy.edge),
        (None, None) => return Err("too few field stars to fit their colors".into()),
    };

    let mut output = Vec::with_capacity(line.data.len());
    for y in 0..line.height {
        let (top, bottom, down) = between(y, blocks.rows);
        for x in 0..line.width {
            let at = y * line.width + x;
            let light = f64::from(base.data[at]) - base_sky;
            let mut continuum =
                around[0] * light + around[1] * (f64::from(other.data[at]) - other_sky);
            if let Some(galaxy) = &followed {
                let (left, right, along) = between(x, blocks.columns);
                let read = |values: &[f32]| {
                    let row = |row: usize| {
                        let start = row * blocks.columns;
                        f64::from(values[start + left]) * (1.0 - along)
                            + f64::from(values[start + right]) * along
                    };
                    row(top) * (1.0 - down) + row(bottom) * down
                };
                continuum = read(&galaxy.share) * light + (1.0 - read(&galaxy.trust)) * continuum;
            }
            // A missing sample in any of the images stays missing.
            let value = f64::from(line.data[at]) - settings.strength * continuum;
            output.push(if value.is_finite() {
                value as f32
            } else {
                f32::NAN
            });
        }
    }
    Ok(ColorLine {
        image: LinearImage::new(line.width, line.height, 1, output)
            .map_err(|error| error.to_string())?,
        galaxy: followed.map(|galaxy| galaxy.fit),
        usual,
        around: around.map(|weight| weight * settings.strength),
        sky: [base_sky, other_sky],
    })
}

/// The continuum in a galaxy, block by block.
struct Followed {
    fit: GalaxyFit,
    /// How far each block's color is trusted, from 0 to 1.
    trust: Vec<f32>,
    /// The continuum's share of the broadband light, times the trust.
    share: Vec<f32>,
    /// The light at the galaxy's faint edge.
    edge: UsualLight,
}

fn follow_galaxy(
    blocks: &Blocks,
    basis: Basis,
    settings: &ColorContinuum,
) -> Result<Followed, String> {
    let inside = blocks.regions(settings.edge / 2.0);
    let thirds = fit_thirds(blocks, &inside, basis, settings.edge)?;
    let mut trust = vec![0.0_f32; blocks.light.len()];
    let mut share = vec![0.0_f32; blocks.light.len()];
    let (mut edge_shares, mut edge_others) = (Vec::new(), Vec::new());
    let [base, other] = match basis {
        Basis::Red => [RED, GREEN],
        Basis::Green => [GREEN, BLUE],
    };
    for (at, light) in blocks.light.iter().enumerate() {
        let Some(light) = light.filter(|_| inside[at]) else {
            continue;
        };
        // Fully at the cutoff's light, and not at all at half of it.
        let trusted = smoothstep((blocks.broadband_snr(&light) / settings.edge).log2() + 1.0);
        if trusted <= 0.0 {
            continue;
        }
        let (by_color, core) = blended_share(&thirds, &light, basis);
        if trusted < 1.0 {
            edge_shares.push(by_color);
            edge_others.push(light[other] / light[base]);
        }
        let core = 1.0 + (settings.core_strength - 1.0) * core;
        trust[at] = trusted as f32;
        share[at] = (trusted * by_color * core) as f32;
    }
    let covered = trust.iter().map(|value| f64::from(*value)).sum::<f64>()
        / blocks.light.iter().flatten().count().max(1) as f64;
    let edge = if edge_shares.is_empty() {
        UsualLight {
            share: thirds[2].middle_share(),
            other: 10.0_f64.powf(-0.4 * thirds[2].center),
        }
    } else {
        UsualLight {
            share: median(&mut edge_shares),
            other: median(&mut edge_others),
        }
    };
    Ok(Followed {
        fit: GalaxyFit { thirds, covered },
        trust,
        share,
        edge,
    })
}

impl Blocks {
    fn measure(planes: [&LinearImage; 4]) -> Result<Self, String> {
        let (width, height) = (planes[0].width, planes[0].height);
        let (columns, rows) = (width / BLOCK, height / BLOCK);
        if columns < 2 || rows < 2 {
            return Err("the picture is too small".into());
        }
        let mut light = Vec::with_capacity(columns * rows);
        for row in 0..rows {
            for column in 0..columns {
                let mut means = [0.0_f64; 4];
                for (mean, plane) in means.iter_mut().zip(planes) {
                    for y in row * BLOCK..(row + 1) * BLOCK {
                        let start = y * width + column * BLOCK;
                        *mean += plane.data[start..start + BLOCK]
                            .iter()
                            .map(|value| f64::from(*value))
                            .sum::<f64>();
                    }
                    *mean /= (BLOCK * BLOCK) as f64;
                }
                light.push(means.iter().all(|mean| mean.is_finite()).then_some(means));
            }
        }

        // The sky: what is left in G once the brighter blocks are taken out.
        // The spread comes from the faint side, which neither stars nor a
        // galaxy widen.
        let mut lowest: Vec<f64> = light.iter().flatten().map(|block| block[GREEN]).collect();
        if lowest.len() < FEWEST_BLOCKS * 3 {
            return Err("the stacks overlap in too small an area".into());
        }
        let (mut level, mut spread) = faint_side(&mut lowest);
        for _ in 0..20 {
            let limit = level + 3.0 * spread;
            let before = lowest.len();
            lowest.retain(|value| *value <= limit);
            if lowest.len() == before || lowest.len() < FEWEST_BLOCKS {
                break;
            }
            (level, spread) = faint_side(&mut lowest);
        }
        let limit = level + 3.0 * spread;
        let mut sky = [0.0; 4];
        let mut noise = [0.0; 4];
        for plane in 0..4 {
            let mut values: Vec<f64> = light
                .iter()
                .flatten()
                .filter(|block| block[GREEN] <= limit)
                .map(|block| block[plane])
                .collect();
            (sky[plane], noise[plane]) = faint_side(&mut values);
        }
        if noise
            .iter()
            .any(|noise| !noise.is_finite() || *noise <= 0.0)
        {
            return Err("the sky has no noise to measure the light against".into());
        }
        for block in light.iter_mut().flatten() {
            for (value, sky) in block.iter_mut().zip(sky) {
                *value -= sky;
            }
        }
        Ok(Self {
            columns,
            rows,
            light,
            sky,
            noise,
        })
    }

    /// How far the faintest of R, G and B lies above its noise.
    fn broadband_snr(&self, light: &[f64; 4]) -> f64 {
        (RED..=BLUE)
            .map(|plane| light[plane] / self.noise[plane])
            .fold(f64::INFINITY, f64::min)
    }

    /// The blocks of the galaxy and its companions: the large connected
    /// regions in which R, G and B all lie `least` above their noise.
    fn regions(&self, least: f64) -> Vec<bool> {
        let lit: Vec<bool> = self
            .light
            .iter()
            .map(|light| light.is_some_and(|light| self.broadband_snr(&light) > least))
            .collect();
        let mut region = vec![0_usize; lit.len()];
        let mut sizes = vec![0_usize];
        let mut open = Vec::new();
        for start in 0..lit.len() {
            if !lit[start] || region[start] != 0 {
                continue;
            }
            let name = sizes.len();
            sizes.push(0);
            region[start] = name;
            open.push(start);
            while let Some(at) = open.pop() {
                sizes[name] += 1;
                let (column, row) = (at % self.columns, at / self.columns);
                for next_row in row.saturating_sub(1)..(row + 2).min(self.rows) {
                    for next_column in column.saturating_sub(1)..(column + 2).min(self.columns) {
                        let next = next_row * self.columns + next_column;
                        if lit[next] && region[next] == 0 {
                            region[next] = name;
                            open.push(next);
                        }
                    }
                }
            }
        }
        let largest = sizes.iter().copied().max().unwrap_or(0);
        let least = ((largest as f64 * REGION_SHARE) as usize).max(REGION_BLOCKS);
        region
            .iter()
            .map(|name| *name != 0 && sizes[*name] >= least)
            .collect()
    }
}

/// The color the line is fitted against, and the galaxy's `B - R`.
fn colors(light: &[f64; 4], basis: Basis) -> (f64, f64) {
    let magnitudes = |one: usize, other: usize| -2.5 * (light[one] / light[other]).log10();
    let color = match basis {
        Basis::Red => magnitudes(GREEN, RED),
        Basis::Green => magnitudes(BLUE, GREEN),
    };
    (color, magnitudes(BLUE, RED))
}

/// A block that is fitted.
#[derive(Clone, Copy)]
struct Sample {
    /// The line minus the broadband magnitude.
    line: f64,
    color: f64,
    /// `B - R`.
    population: f64,
}

/// Fits the red, middle and blue thirds of the galaxy.
fn fit_thirds(
    blocks: &Blocks,
    galaxy: &[bool],
    basis: Basis,
    edge: f64,
) -> Result<[ColorFit; 3], String> {
    let base = match basis {
        Basis::Red => RED,
        Basis::Green => GREEN,
    };
    let bright: Vec<[f64; 4]> = blocks
        .light
        .iter()
        .zip(galaxy)
        .filter(|(_, galaxy)| **galaxy)
        .filter_map(|(light, _)| *light)
        .filter(|light| blocks.broadband_snr(light) >= edge)
        .collect();
    let too_few = || {
        "no galaxy bright enough to fit its colors; lower Color cutoff, or choose Stars".to_string()
    };
    if bright.len() < FEWEST_BLOCKS * 3 {
        return Err(too_few());
    }
    let mut ratios: Vec<f64> = bright
        .iter()
        .map(|light| light[LINE] / light[base])
        .collect();
    let usual = median(&mut ratios);
    if !(usual.is_finite() && usual > 0.0) {
        return Err("the line has no light where the galaxy is".into());
    }
    let mut samples: Vec<Sample> = bright
        .iter()
        .filter(|light| usual * light[base] >= LINE_SNR * blocks.noise[LINE] && light[LINE] > 0.0)
        .map(|light| {
            let (color, population) = colors(light, basis);
            Sample {
                line: -2.5 * (light[LINE] / light[base]).log10(),
                color,
                population,
            }
        })
        .collect();
    if samples.len() < FEWEST_BLOCKS * 3 {
        return Err(
            "the line's stack is too shallow to show the galaxy's continuum; choose Stars".into(),
        );
    }
    // The reddest first.
    samples.sort_by(|a, b| b.population.total_cmp(&a.population));
    let third = samples.len() / 3;
    let fit = |samples: &[Sample]| fit_line(samples).ok_or_else(too_few);
    Ok([
        fit(&samples[..third])?,
        fit(&samples[third..samples.len() - third])?,
        fit(&samples[samples.len() - third..])?,
    ])
}

/// Fits the line's continuum against color in one third of the galaxy,
/// leaving out the blocks with emission.
fn fit_line(samples: &[Sample]) -> Option<ColorFit> {
    let fewest = FEWEST_BLOCKS / 2;
    let mut populations: Vec<f64> = samples.iter().map(|sample| sample.population).collect();
    let population = median(&mut populations);
    let mut by_color: Vec<f64> = samples.iter().map(|sample| sample.color).collect();
    let center = median(&mut by_color);
    let mut distances: Vec<f64> = by_color
        .iter()
        .map(|color| (color - center).abs())
        .collect();
    let spread = 1.4826 * median(&mut distances);
    let near: Vec<Sample> = samples
        .iter()
        .copied()
        .filter(|sample| (sample.color - center).abs() <= COLOR_CLIP * spread)
        .collect();
    let sloped = spread >= LEAST_COLOR_SPREAD;
    // The line starts flat through the middle. Each round leaves out
    // what lies too far from it and fits again. The spread is that of the
    // blocks fainter in the line than the fit, which emission does not widen.
    let mut lines: Vec<f64> = near.iter().map(|sample| sample.line).collect();
    let mut fitted = (median(&mut lines), 0.0);
    let mut used = near.clone();
    for _ in 0..50 {
        let residual =
            |sample: &Sample| sample.line - fitted.0 - fitted.1 * (sample.color - center);
        let mut fainter: Vec<f64> = near
            .iter()
            .map(residual)
            .filter(|value| *value > 0.0)
            .collect();
        let limit = CLIP * 1.4826 * median(&mut fainter);
        if !(limit.is_finite() && limit > 0.0) {
            break;
        }
        let kept: Vec<Sample> = near
            .iter()
            .copied()
            .filter(|sample| residual(sample).abs() <= limit)
            .collect();
        if kept.len() < fewest {
            return None;
        }
        let next = least_squares(&kept, center, sloped);
        let moved = (next.0 - fitted.0).abs() + (next.1 - fitted.1).abs() * spread;
        fitted = next;
        used = kept;
        if moved < 1e-5 {
            break;
        }
    }
    if used.len() < fewest {
        return None;
    }
    let (level, slope) = fitted;
    let scatter = used
        .iter()
        .map(|sample| (sample.line - level - slope * (sample.color - center)).powi(2))
        .sum::<f64>()
        / (used.len() - 2) as f64;
    let reach = used
        .iter()
        .map(|sample| (sample.color - center).powi(2))
        .sum::<f64>();
    let emission = near
        .iter()
        .filter(|sample| {
            sample.line - level - slope * (sample.color - center) < -CLIP * scatter.sqrt()
        })
        .count();
    let ends = used
        .iter()
        .fold([f64::INFINITY, f64::NEG_INFINITY], |ends, sample| {
            [ends[0].min(sample.color), ends[1].max(sample.color)]
        });
    Some(ColorFit {
        intercept: level - slope * center,
        slope,
        slope_error: if sloped {
            (scatter / reach).sqrt()
        } else {
            0.0
        },
        used: used.len(),
        emission,
        center,
        population,
        colors: ends,
    })
}

/// The level at the color `center`, and the slope, that fit `samples` best.
fn least_squares(samples: &[Sample], center: f64, sloped: bool) -> (f64, f64) {
    let count = samples.len() as f64;
    let color = samples
        .iter()
        .map(|sample| sample.color - center)
        .sum::<f64>()
        / count;
    let line = samples.iter().map(|sample| sample.line).sum::<f64>() / count;
    let (mut both, mut reach) = (0.0, 0.0);
    for sample in samples {
        let along = sample.color - center - color;
        both += along * (sample.line - line);
        reach += along * along;
    }
    let slope = if sloped && reach > 0.0 {
        both / reach
    } else {
        0.0
    };
    (line - slope * color, slope)
}

/// The continuum's share of the broadband light in a block, blended between
/// the two thirds whose middle colors its own lies between, and how much of
/// it comes from the red third.
fn blended_share(fits: &[ColorFit; 3], light: &[f64; 4], basis: Basis) -> (f64, f64) {
    let (color, population) = colors(light, basis);
    let [red, middle, blue] = fits;
    let toward = |from: &ColorFit, to: &ColorFit| {
        let across = from.population - to.population;
        if across > 0.0 {
            ((from.population - population) / across).clamp(0.0, 1.0)
        } else {
            1.0
        }
    };
    if population >= middle.population {
        let along = toward(red, middle);
        (
            red.share(color) * (1.0 - along) + middle.share(color) * along,
            1.0 - along,
        )
    } else {
        let along = toward(middle, blue);
        (
            middle.share(color) * (1.0 - along) + blue.share(color) * along,
            0.0,
        )
    }
}

/// The two blocks whose middles lie around pixel `at`, and how far along it
/// is from the first to the second. Beyond the last middle, the last block.
fn between(at: usize, blocks: usize) -> (usize, usize, f64) {
    let place = ((at as f64 + 0.5) / BLOCK as f64 - 0.5).clamp(0.0, (blocks - 1) as f64);
    let first = place.floor() as usize;
    (first, (first + 1).min(blocks - 1), place - first as f64)
}

/// 0 at 0 and below, 1 at 1 and above, smooth between.
fn smoothstep(at: f64) -> f64 {
    let at = at.clamp(0.0, 1.0);
    at * at * (3.0 - 2.0 * at)
}

/// The middle of `values`, in any order. Not a number when there are none.
fn median(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let at = values.len() / 2;
    *values.select_nth_unstable_by(at, f64::total_cmp).1
}

/// The middle of `values`, and the spread of the fainter half about it.
fn faint_side(values: &mut [f64]) -> (f64, f64) {
    let level = median(values);
    let mut below: Vec<f64> = values
        .iter()
        .filter(|value| **value < level)
        .map(|value| level - value)
        .collect();
    (level, 1.4826 * median(&mut below))
}

#[cfg(test)]
mod tests;
