//! The canvas the stacks of a picture are placed on: a part of the sky and
//! its pixels, shared by every filter.
//!
//! Without one, each filter's stack is on the pixels of whichever telescope
//! it has the finest stack from, and the filters of one picture can differ
//! in scale by more than registration on stars allows.

use super::StackPart;
use psf_studio_core::calibration::StackSolution;
use serde::{Deserialize, Serialize};

/// Which part of the sky a picture from several telescopes covers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "SkyCover"))]
#[serde(rename_all = "snake_case")]
pub enum Cover {
    /// The frame of one telescope, the one with the finest pixels. Sky
    /// that only the others show is left out.
    #[default]
    OneFrame,
    /// Every telescope's frame.
    AllSky,
}

impl Cover {
    pub const ALL: [Self; 2] = [Self::OneFrame, Self::AllSky];

    /// The choice's label.
    pub fn label(self) -> &'static str {
        match self {
            Self::OneFrame => "One telescope's frame",
            Self::AllSky => "All the sky covered",
        }
    }

    /// What the choice does.
    pub fn help(self) -> &'static str {
        match self {
            Self::OneFrame => {
                "The picture covers the frame of the telescope with the finest pixels. Sky that only the others show is left out."
            }
            Self::AllSky => {
                "The picture covers every telescope's frame. Its pixels are those of the finest telescope that shows at least a quarter of that sky, or coarser when memory is short."
            }
        }
    }
}

/// A distortion polynomial of a [`Canvas`], as [`seiza::wcs::Sip`] has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Distortion {
    order: u8,
    a: Vec<f64>,
    b: Vec<f64>,
    ap: Vec<f64>,
    bp: Vec<f64>,
}

/// A part of the sky and its pixels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    /// Right ascension and declination of `crpix`, in ICRS degrees.
    crval: (f64, f64),
    /// The reference pixel, counted from 0.
    crpix: (f64, f64),
    cd: [[f64; 2]; 2],
    /// The distortion of the stack whose pixels the canvas has: that stack
    /// is then placed without being resampled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    distortion: Option<Distortion>,
}

impl Canvas {
    /// The frame of a stack: its own pixels.
    pub fn of(solution: &StackSolution) -> Self {
        let wcs = &solution.wcs;
        Self {
            width: solution.width,
            height: solution.height,
            crval: wcs.crval,
            crpix: wcs.crpix,
            cd: wcs.cd,
            distortion: wcs.sip.as_ref().map(|sip| Distortion {
                order: sip.order,
                a: sip.a.clone(),
                b: sip.b.clone(),
                ap: sip.ap.clone(),
                bp: sip.bp.clone(),
            }),
        }
    }

    pub fn wcs(&self) -> seiza::Wcs {
        seiza::Wcs {
            crval: self.crval,
            crpix: self.crpix,
            cd: self.cd,
            sip: self.distortion.as_ref().map(|distortion| seiza::wcs::Sip {
                order: distortion.order,
                a: distortion.a.clone(),
                b: distortion.b.clone(),
                ap: distortion.ap.clone(),
                bp: distortion.bp.clone(),
            }),
        }
    }

    pub fn scale_arcsec(&self) -> f64 {
        self.wcs().scale_arcsec_per_px()
    }

    pub fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    /// The affine closest to where the canvas puts the pixels of a stack
    /// solved as `solution`. `None` when the stack is not near the canvas.
    pub fn placing(&self, solution: &StackSolution) -> Option<seiza_stacking::AffineTransform> {
        const STEPS: u32 = 8;
        let wcs = self.wcs();
        let middle = (
            f64::from(solution.width - 1) / 2.0,
            f64::from(solution.height - 1) / 2.0,
        );
        // From the middle of the stack, over a grid that is even about it,
        // the terms of the least squares fit do not mix.
        let (mut squares, mut sum) = ((0.0, 0.0), (0.0, 0.0));
        let (mut along_x, mut along_y) = ((0.0, 0.0), (0.0, 0.0));
        for row in 0..=STEPS {
            for column in 0..=STEPS {
                let x = (f64::from(column) / f64::from(STEPS) * 2.0 - 1.0) * middle.0;
                let y = (f64::from(row) / f64::from(STEPS) * 2.0 - 1.0) * middle.1;
                let (ra, dec) = solution.wcs.pixel_to_world(middle.0 + x, middle.1 + y);
                let (to_x, to_y) = wcs.world_to_pixel(ra, dec)?;
                squares = (squares.0 + x * x, squares.1 + y * y);
                sum = (sum.0 + to_x, sum.1 + to_y);
                along_x = (along_x.0 + x * to_x, along_x.1 + x * to_y);
                along_y = (along_y.0 + y * to_x, along_y.1 + y * to_y);
            }
        }
        let points = f64::from((STEPS + 1) * (STEPS + 1));
        let matrix = [
            [along_x.0 / squares.0, along_y.0 / squares.1],
            [along_x.1 / squares.0, along_y.1 / squares.1],
        ];
        Some(seiza_stacking::AffineTransform {
            matrix,
            translation_x: sum.0 / points - matrix[0][0] * middle.0 - matrix[0][1] * middle.1,
            translation_y: sum.1 / points - matrix[1][0] * middle.0 - matrix[1][1] * middle.1,
        })
    }

    /// How much of the frame of `solution` lies on the canvas, 0 to 1.
    pub fn shows(&self, solution: &StackSolution) -> f64 {
        self.shares(&Self::of(solution))
    }

    /// How much of `frame` lies on the canvas, 0 to 1.
    pub fn shares(&self, frame: &Self) -> f64 {
        const STEPS: u32 = 40;
        let (wcs, frame_wcs) = (self.wcs(), frame.wcs());
        let at = |step: u32, size: u32| f64::from(step) / f64::from(STEPS) * f64::from(size - 1);
        let mut inside = 0;
        for row in 0..=STEPS {
            for column in 0..=STEPS {
                let (ra, dec) =
                    frame_wcs.pixel_to_world(at(column, frame.width), at(row, frame.height));
                inside += u32::from(wcs.world_to_pixel(ra, dec).is_some_and(|(x, y)| {
                    (-1.0..=f64::from(self.width)).contains(&x)
                        && (-1.0..=f64::from(self.height)).contains(&y)
                }));
            }
        }
        f64::from(inside) / f64::from((STEPS + 1) * (STEPS + 1))
    }

    /// A canvas that covers the frames of all of `solutions`, turned as
    /// `finest` is and with its pixel scale, or a coarser one when the
    /// canvas would have more than `most` pixels. `finest` is one of
    /// `solutions`. When its frame covers the others already, the canvas
    /// is that frame.
    fn around(
        solutions: &[&StackSolution],
        finest: &StackSolution,
        most: Option<u64>,
    ) -> Result<Self, String> {
        let own = Self::of(finest);
        if most.is_none_or(|most| own.pixels() <= most)
            && solutions.iter().all(|solution| own.shows(solution) >= 1.0)
        {
            return Ok(own);
        }
        // Each frame's edge, followed through its optics' distortion.
        let edges: Vec<(f64, f64)> = solutions
            .iter()
            .flat_map(|solution| edge_of(solution))
            .collect();
        let center = middle_of(&edges).ok_or_else(apart)?;
        let mut scale = finest.wcs.scale_arcsec_per_px();
        let mut canvas = Self::over(&edges, center, finest, scale)?;
        if let Some(most) = most
            && canvas.pixels() > most
        {
            // A little over, so that whole pixels do not pass the limit.
            scale *= (canvas.pixels() as f64 / most as f64).sqrt() * 1.001;
            canvas = Self::over(&edges, center, finest, scale)?;
        }
        Ok(canvas)
    }

    /// The smallest frame over the sky positions `edges`, projected around
    /// `center` and turned as `like` is, with pixels of `scale` arcseconds.
    fn over(
        edges: &[(f64, f64)],
        center: (f64, f64),
        like: &StackSolution,
        scale: f64,
    ) -> Result<Self, String> {
        let wcs = turned_like(like, center, scale);
        let mut low = (f64::INFINITY, f64::INFINITY);
        let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(ra, dec) in edges {
            let (x, y) = wcs.world_to_pixel(ra, dec).ok_or_else(apart)?;
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        let low = (low.0.floor(), low.1.floor());
        let (width, height) = (high.0.ceil() - low.0 + 1.0, high.1.ceil() - low.1 + 1.0);
        if !(width < f64::from(u32::MAX) && height < f64::from(u32::MAX)) {
            return Err(apart());
        }
        Ok(Self {
            width: width as u32,
            height: height as u32,
            crval: center,
            crpix: (-low.0, -low.1),
            cd: wcs.cd,
            distortion: None,
        })
    }
}

fn apart() -> String {
    "The stacks show parts of the sky too far apart for one picture".to_string()
}

/// Sky positions along the edge of a stack's frame.
fn edge_of(solution: &StackSolution) -> Vec<(f64, f64)> {
    const STEPS: u32 = 16;
    let (right, bottom) = (
        f64::from(solution.width - 1),
        f64::from(solution.height - 1),
    );
    (0..=STEPS)
        .map(|step| f64::from(step) / f64::from(STEPS))
        .flat_map(|along| {
            [
                (along * right, 0.0),
                (along * right, bottom),
                (0.0, along * bottom),
                (right, along * bottom),
            ]
        })
        .map(|(x, y)| solution.wcs.pixel_to_world(x, y))
        .collect()
}

/// The mean direction of `positions`, right ascension and declination in
/// degrees. `None` when they have none, as positions all round the sky.
fn middle_of(positions: &[(f64, f64)]) -> Option<(f64, f64)> {
    let mut sum = [0.0_f64; 3];
    for &(ra, dec) in positions {
        let (ra, dec) = (ra.to_radians(), dec.to_radians());
        sum[0] += dec.cos() * ra.cos();
        sum[1] += dec.cos() * ra.sin();
        sum[2] += dec.sin();
    }
    let length = sum.iter().map(|part| part * part).sum::<f64>().sqrt();
    if length < 1e-6 * positions.len() as f64 || positions.is_empty() {
        return None;
    }
    let ra = sum[1].atan2(sum[0]).to_degrees().rem_euclid(360.0);
    Some((ra, (sum[2] / length).asin().to_degrees()))
}

/// A projection around `center` with pixels of `scale` arcseconds whose
/// axes run as those of `like` do in the middle of its frame, mirrored when
/// it is. North turns between two places on the sky, so the angle is
/// measured on the new projection and not copied.
fn turned_like(like: &StackSolution, center: (f64, f64), scale: f64) -> seiza::Wcs {
    let flipped = {
        // `from_center_scale_rotation` gives a positive determinant when
        // it does not mirror.
        let cd = like.wcs.cd;
        cd[0][0] * cd[1][1] - cd[0][1] * cd[1][0] < 0.0
    };
    let (x, y) = (f64::from(like.width) / 2.0, f64::from(like.height) / 2.0);
    let from = like.wcs.pixel_to_world(x, y);
    let to = like.wcs.pixel_to_world(x + f64::from(like.width) / 4.0, y);
    let turned = |rotation: f64| {
        seiza::Wcs::from_center_scale_rotation(center, (0.0, 0.0), scale, rotation, flipped)
    };
    // How far the frame's own horizontal axis is from this projection's.
    let off = |wcs: &seiza::Wcs| {
        let (Some(from), Some(to)) = (
            wcs.world_to_pixel(from.0, from.1),
            wcs.world_to_pixel(to.0, to.1),
        ) else {
            return 0.0;
        };
        (to.1 - from.1).atan2(to.0 - from.0).to_degrees()
    };
    let first = turned(like.wcs.rotation_degrees());
    let angle = off(&first);
    [angle, -angle]
        .map(|by| turned(like.wcs.rotation_degrees() + by))
        .into_iter()
        .chain([first])
        .min_by(|left, right| off(left).abs().total_cmp(&off(right).abs()))
        .expect("three are tried")
}

/// The canvas every filter of a picture is placed on, and how it was laid
/// out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedCanvas {
    pub cover: Cover,
    /// The telescope whose pixels the canvas has, or for all of the sky
    /// whose pixel scale and angle it has.
    pub telescope: String,
    /// That telescope's own pixel scale, in arcseconds. The canvas's is
    /// larger when memory did not allow it.
    pub telescope_scale_arcsec: f64,
    pub canvas: Canvas,
}

impl SharedCanvas {
    /// Lay out a canvas for `stacks`, the plate solved stacks of every
    /// filter. For one telescope's frame, that is the stack at `on`, or the
    /// one with the finest pixels. For all of the sky, the canvas has the
    /// scale and angle of the finest stack that sets its scale
    /// ([`sets_the_scale`]). `most` is the most pixels it may then have.
    pub fn lay_out(
        stacks: &[&StackPart],
        cover: Cover,
        on: Option<usize>,
        most: Option<u64>,
    ) -> Result<Self, String> {
        let solutions: Vec<&StackSolution> = stacks
            .iter()
            .map(|stack| {
                stack
                    .solution
                    .as_ref()
                    .ok_or_else(|| format!("The stack of {} is not plate solved", stack.label))
            })
            .collect::<Result<_, _>>()?;
        if solutions.is_empty() {
            return Err("There are no stacks to lay out".to_string());
        }
        let scales: Vec<f64> = solutions
            .iter()
            .map(|solution| solution.wcs.scale_arcsec_per_px())
            .collect();
        let at = match cover {
            Cover::OneFrame => on
                .filter(|on| *on < stacks.len())
                .unwrap_or_else(|| finest(&scales)),
            Cover::AllSky => sets_the_scale(&solutions, &scales)?,
        };
        let canvas = match cover {
            Cover::OneFrame => Canvas::of(solutions[at]),
            Cover::AllSky => Canvas::around(&solutions, solutions[at], most)?,
        };
        Ok(Self {
            cover,
            telescope: stacks[at].label.clone(),
            telescope_scale_arcsec: scales[at],
            canvas,
        })
    }

    /// The canvas a picture stays on when its one stack, solved as
    /// `stack`, gives way to the fused stacks of several telescopes: that
    /// stack's frame.
    pub fn of_stack(stack: &StackSolution, cover: Cover, name: &str) -> Self {
        Self {
            cover,
            telescope: name.to_string(),
            telescope_scale_arcsec: stack.wcs.scale_arcsec_per_px(),
            canvas: Canvas::of(stack),
        }
    }

    /// A stable name for the canvas: canvases that differ in any pixel's
    /// place have different ones.
    pub fn id(&self) -> String {
        use sha2::{Digest, Sha256};
        let written = serde_json::to_vec(&self.canvas).expect("a canvas is numbers");
        Sha256::digest(&written)
            .iter()
            .take(16)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// Where a stack on the canvas is, as the end of a sentence.
    pub(super) fn place(&self) -> String {
        match self.cover {
            Cover::OneFrame => format!("on the pixels of {}", self.telescope),
            Cover::AllSky => {
                let scale = self.canvas.scale_arcsec();
                let coarser = if scale > 1.005 * self.telescope_scale_arcsec {
                    format!(
                        ", coarser than the {:.2} of {} so that it fits in memory",
                        self.telescope_scale_arcsec, self.telescope
                    )
                } else {
                    String::new()
                };
                format!(
                    "on a canvas that covers every telescope's frame, at {scale:.2} arcseconds \
                     per pixel{coarser}"
                )
            }
        }
    }

    /// Whether a stack with pixels of `scale` arcseconds can stay on its own
    /// pixels: the canvas is one telescope's frame with that pixel scale, so
    /// registration on stars lines the stack up with the others.
    pub fn leaves(&self, scale: f64) -> bool {
        const SAME_SCALE: f64 = 0.02;
        self.cover == Cover::OneFrame
            && (scale / self.canvas.scale_arcsec() - 1.0).abs() <= SAME_SCALE
    }
}

/// The place of the smallest of `scales`. Of those within 1% of it, which
/// are one telescope's stacks solved on their own, the first.
pub(super) fn finest(scales: &[f64]) -> usize {
    let smallest = scales.iter().copied().fold(f64::INFINITY, f64::min);
    scales
        .iter()
        .position(|scale| *scale <= 1.01 * smallest)
        .unwrap_or(0)
}

/// How much of the sky covered must be shown at a pixel scale, or a finer
/// one, for a canvas over all of it to have that scale. The canvas then has
/// no more than about four times the pixels that show sky at its scale.
const SHOWN_AT_SCALE: f64 = 0.25;

/// The place of the stack whose pixel scale a canvas over all of
/// `solutions` has: the finest that, with the stacks finer still, shows
/// [`SHOWN_AT_SCALE`] of the sky they cover. A close-up in a wide mosaic
/// does not set the scale of the whole.
fn sets_the_scale(solutions: &[&StackSolution], scales: &[f64]) -> Result<usize, String> {
    const STEPS: u32 = 64;
    let finest_of_all = finest(scales);
    // The shape of the canvas is the same at any scale.
    let edges: Vec<(f64, f64)> = solutions
        .iter()
        .flat_map(|solution| edge_of(solution))
        .collect();
    let center = middle_of(&edges).ok_or_else(apart)?;
    let whole = Canvas::over(
        &edges,
        center,
        solutions[finest_of_all],
        scales[finest_of_all],
    )?;
    let wcs = whole.wcs();
    let at =
        |step: u32, size: u32| (f64::from(step) + 0.5) / f64::from(STEPS) * f64::from(size) - 0.5;
    // The finest scale at each place that any stack shows.
    let mut shown: Vec<f64> = (0..STEPS * STEPS)
        .filter_map(|step| {
            let (ra, dec) = wcs.pixel_to_world(
                at(step % STEPS, whole.width),
                at(step / STEPS, whole.height),
            );
            solutions
                .iter()
                .zip(scales)
                .filter(|(solution, _)| {
                    solution.wcs.world_to_pixel(ra, dec).is_some_and(|(x, y)| {
                        (-0.5..f64::from(solution.width) - 0.5).contains(&x)
                            && (-0.5..f64::from(solution.height) - 0.5).contains(&y)
                    })
                })
                .map(|(_, scale)| *scale)
                .min_by(f64::total_cmp)
        })
        .collect();
    if shown.is_empty() {
        return Ok(finest_of_all);
    }
    shown.sort_by(f64::total_cmp);
    let scale = shown[((shown.len() as f64 * SHOWN_AT_SCALE) as usize).min(shown.len() - 1)];
    // Of one telescope's stacks solved on their own, the first.
    Ok(scales
        .iter()
        .position(|own| (own / scale - 1.0).abs() <= 0.01)
        .unwrap_or(finest_of_all))
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_studio_core::calibration::PointingHint;

    fn solution(
        center: (f64, f64),
        size: (u32, u32),
        scale: f64,
        rotation: f64,
        flipped: bool,
    ) -> StackSolution {
        let middle = (f64::from(size.0 - 1) / 2.0, f64::from(size.1 - 1) / 2.0);
        StackSolution {
            wcs: seiza::Wcs::from_center_scale_rotation(center, middle, scale, rotation, flipped),
            width: size.0,
            height: size.1,
        }
    }

    fn part(label: &str, solution: StackSolution) -> StackPart {
        StackPart {
            lights: Default::default(),
            path: format!("{label}.fits").into(),
            label: label.to_string(),
            hint: PointingHint::default(),
            solution: Some(solution),
        }
    }

    #[test]
    fn one_telescope_s_frame_is_the_finest_stack_s_own_pixels() {
        let wide = part("Wide", solution((341.0, 58.0), (900, 600), 4.0, 0.0, false));
        let narrow = part(
            "Narrow",
            solution((341.2, 58.1), (800, 500), 1.0, 20.0, false),
        );
        let laid = SharedCanvas::lay_out(&[&wide, &narrow], Cover::OneFrame, None, None).unwrap();
        assert_eq!(laid.telescope, "Narrow");
        assert_eq!(laid.canvas, Canvas::of(narrow.solution.as_ref().unwrap()));
        assert_eq!(
            laid.canvas.wcs(),
            narrow.solution.as_ref().unwrap().wcs,
            "the stack is placed without being resampled"
        );
        assert_eq!(laid.place(), "on the pixels of Narrow");
        assert!(laid.leaves(1.005));
        assert!(!laid.leaves(4.0));
        // A picture that is open keeps the frame it has.
        let kept = SharedCanvas::lay_out(&[&wide, &narrow], Cover::OneFrame, Some(0), None);
        assert_eq!(kept.unwrap().telescope, "Wide");
    }

    /// The canvas for all of the sky has every frame on it and little else,
    /// at the finest scale and turned as that telescope's camera is, for
    /// either parity and near the pole, where north turns quickly.
    #[test]
    fn all_the_sky_is_every_frame_at_the_finest_scale() {
        for (dec, flipped) in [(58.0, false), (58.0, true), (-20.0, false), (85.0, true)] {
            let wide = part("Wide", solution((341.0, dec), (900, 600), 2.0, 35.0, false));
            let narrow = part(
                "Narrow",
                solution((343.0, dec + 0.4), (1200, 800), 1.0, 33.0, flipped),
            );
            let laid = SharedCanvas::lay_out(&[&wide, &narrow], Cover::AllSky, None, None).unwrap();
            let canvas = &laid.canvas;
            for stack in [&wide, &narrow] {
                let shown = canvas.shows(stack.solution.as_ref().unwrap());
                assert_eq!(shown, 1.0, "{} at {dec}", stack.label);
            }
            assert!((canvas.scale_arcsec() - 1.0).abs() < 1e-9);
            // Every side is touched by a frame.
            let wcs = canvas.wcs();
            let on: Vec<(f64, f64)> = [&wide, &narrow]
                .iter()
                .flat_map(|stack| edge_of(stack.solution.as_ref().unwrap()))
                .map(|(ra, dec)| wcs.world_to_pixel(ra, dec).unwrap())
                .collect();
            let least = |of: &dyn Fn(&(f64, f64)) -> f64| on.iter().map(of).fold(1e9, f64::min);
            assert!((0.0..2.0).contains(&least(&|at| at.0)));
            assert!((0.0..2.0).contains(&least(&|at| at.1)));
            assert!((0.0..2.0).contains(&least(&|at| f64::from(canvas.width - 1) - at.0)));
            assert!((0.0..2.0).contains(&least(&|at| f64::from(canvas.height - 1) - at.1)));
            // The narrow stack's rows run along the canvas's.
            let own = narrow.solution.as_ref().unwrap();
            let along = |x: f64| {
                let (ra, dec) = own.wcs.pixel_to_world(x, 250.0);
                wcs.world_to_pixel(ra, dec).unwrap()
            };
            let (left, right) = (along(300.0), along(500.0));
            assert!((right.0 - left.0 - 200.0).abs() < 1.0, "{left:?} {right:?}");
            assert!((right.1 - left.1).abs() < 1.0, "{left:?} {right:?}");
        }
    }

    /// The affine that places a stack puts its pixels where the sky says,
    /// for a stack that is turned, mirrored, coarser and off to one side.
    #[test]
    fn a_stack_is_placed_by_an_affine() {
        let canvas = Canvas::of(&solution((341.0, 58.0), (2000, 1500), 1.0, 10.0, false));
        for flipped in [false, true] {
            let stack = solution((341.3, 58.1), (600, 400), 2.5, 75.0, flipped);
            let placing = canvas.placing(&stack).unwrap();
            for (x, y) in [(0.0, 0.0), (599.0, 0.0), (300.0, 200.0), (20.0, 399.0)] {
                let (ra, dec) = stack.wcs.pixel_to_world(x, y);
                let (to_x, to_y) = canvas.wcs().world_to_pixel(ra, dec).unwrap();
                let (on_x, on_y) = placing.apply(x, y);
                assert!(
                    (on_x - to_x).abs() < 0.1 && (on_y - to_y).abs() < 0.1,
                    "({x}, {y}): {on_x}, {on_y} for {to_x}, {to_y}"
                );
            }
        }
    }

    #[test]
    fn a_canvas_that_would_not_fit_has_coarser_pixels() {
        let wide = part(
            "Wide",
            solution((341.0, 58.0), (1800, 1200), 2.0, 0.0, false),
        );
        let narrow = part(
            "Narrow",
            solution((341.0, 58.0), (2400, 1600), 1.0, 0.0, false),
        );
        let full = SharedCanvas::lay_out(&[&wide, &narrow], Cover::AllSky, None, None).unwrap();
        let most = full.canvas.pixels() / 4;
        let laid =
            SharedCanvas::lay_out(&[&wide, &narrow], Cover::AllSky, None, Some(most)).unwrap();
        assert!(laid.canvas.pixels() <= most);
        assert!((laid.canvas.scale_arcsec() - 2.0).abs() < 0.02);
        assert_eq!(laid.canvas.shows(wide.solution.as_ref().unwrap()), 1.0);
        assert_eq!(
            laid.place(),
            "on a canvas that covers every telescope's frame, at 2.00 arcseconds per pixel, \
             coarser than the 1.00 of Narrow so that it fits in memory"
        );
        assert_ne!(laid.id(), full.id());
    }

    /// A close-up in a wide mosaic leaves the mosaic's scale, also with
    /// stacks of several filters, and sets it when it shows a quarter of
    /// the sky.
    #[test]
    fn a_close_up_does_not_set_the_scale_of_a_mosaic() {
        let mosaic = || {
            part(
                "Mosaic",
                solution((36.0, 61.0), (2000, 1500), 4.0, 0.0, false),
            )
        };
        let close = |size| part("Close-up", solution((36.2, 61.1), size, 1.0, 95.0, false));
        let (one, other) = (close((1600, 1000)), close((1600, 1000)));
        let wide = mosaic();
        let laid =
            SharedCanvas::lay_out(&[&one, &wide, &other], Cover::AllSky, None, None).unwrap();
        assert_eq!(laid.telescope, "Mosaic");
        assert_eq!(laid.canvas, Canvas::of(wide.solution.as_ref().unwrap()));
        assert!(laid.place().ends_with("at 4.00 arcseconds per pixel"));
        let large = close((5000, 3000));
        let laid = SharedCanvas::lay_out(&[&wide, &large], Cover::AllSky, None, None).unwrap();
        assert_eq!(laid.telescope, "Close-up");
        assert!((laid.canvas.scale_arcsec() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_frame_that_covers_the_others_is_the_canvas() {
        let large = part("Large", solution((10.0, 5.0), (900, 600), 1.0, 0.0, false));
        let small = part("Small", solution((10.0, 5.0), (300, 200), 1.5, 40.0, false));
        let laid = SharedCanvas::lay_out(&[&small, &large], Cover::AllSky, None, None).unwrap();
        assert_eq!(laid.canvas, Canvas::of(large.solution.as_ref().unwrap()));
    }

    #[test]
    fn stacks_on_opposite_sides_of_the_sky_are_refused() {
        let one = part("One", solution((0.0, 0.0), (900, 600), 1.0, 0.0, false));
        let other = part("Other", solution((180.0, 0.0), (900, 600), 1.0, 0.0, false));
        let refused = SharedCanvas::lay_out(&[&one, &other], Cover::AllSky, None, None);
        assert!(refused.unwrap_err().contains("too far apart"));
    }

    #[test]
    fn a_canvas_reads_back_as_it_was_written() {
        let mut solved = solution((341.0, 58.0), (900, 600), 1.0, 12.0, false);
        solved.wcs.sip = Some(seiza::wcs::Sip {
            order: 2,
            a: vec![1e-7, 0.3e-7, 2.0 / 3.0 * 1e-7],
            b: vec![0.0; 3],
            ap: vec![1e-7; 6],
            bp: vec![0.0; 6],
        });
        let canvas = Canvas::of(&solved);
        let read: Canvas = serde_json::from_str(&serde_json::to_string(&canvas).unwrap()).unwrap();
        assert_eq!(read, canvas);
        assert_eq!(read.wcs(), solved.wcs);
    }

    #[test]
    fn the_first_stack_of_the_finest_telescope_is_chosen() {
        assert_eq!(finest(&[2.0, 0.8, 1.4]), 1);
        assert_eq!(finest(&[1.0, 1.0]), 0);
        assert_eq!(finest(&[1.5, 1.0003, 1.0]), 1);
    }
}
