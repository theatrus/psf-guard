use super::{LevelForm, MaskSource, RegionReader, Step, StudioError};
use crate::image_steps::{Accepts, Block, Mask, Region};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Whether a stroke adds to a mask or takes away from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StrokeMode {
    /// The stroke selects what it covers.
    Add,
    /// The stroke clears what it covers.
    Subtract,
}

/// One brush stroke, stored as the path the brush took.
///
/// Points and the radius are in document pixels at full resolution, with a
/// pixel's centre on a whole number. A stroke is therefore a few numbers
/// whatever the image's size, and is drawn again for any region at any zoom.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    /// The brush's path. One point is a dab.
    pub points: Vec<[f32; 2]>,
    /// The brush's radius.
    pub radius: f32,
    /// The share of the radius that is fully covered, from 0 to 1. The rest
    /// falls off smoothly to the edge.
    pub hardness: f32,
    /// Whether the stroke adds or subtracts.
    pub mode: StrokeMode,
    /// How strongly the stroke paints, from 0 to 1: an adding stroke
    /// raises the mask to this level and lowers it nowhere, and a
    /// subtracting stroke lowers it to 1 less this level. `None` is a
    /// stroke made before strokes had a strength, and a heal's stroke:
    /// it moves the mask all the way, and its soft edge adds to what is
    /// beneath as it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
}

/// The document coordinate of a level pixel's centre.
fn document_coordinate(pixel: usize, level: u8) -> f32 {
    let scale = (1u32 << level) as f32;
    pixel as f32 * scale + (scale - 1.0) / 2.0
}

impl Stroke {
    /// The level pixels the stroke can touch, grown by `extra` document
    /// pixels, as inclusive first and exclusive last columns and rows. May
    /// reach outside the image.
    fn reach(&self, level: u8, extra: f32) -> Option<[i64; 4]> {
        let first = self.points.first()?;
        let (mut low, mut high) = (*first, *first);
        for point in &self.points {
            low = [low[0].min(point[0]), low[1].min(point[1])];
            high = [high[0].max(point[0]), high[1].max(point[1])];
        }
        let scale = (1u32 << level) as f32;
        let reach = self.radius.max(0.0) + extra;
        let to_level = |document: f32| (document - (scale - 1.0) / 2.0) / scale;
        Some([
            to_level(low[0] - reach).floor() as i64,
            to_level(low[1] - reach).floor() as i64,
            to_level(high[0] + reach).ceil() as i64 + 1,
            to_level(high[1] + reach).ceil() as i64 + 1,
        ])
    }

    /// How much of a document point the stroke covers, from 0 to 1.
    fn coverage(&self, x: f32, y: f32) -> f32 {
        let mut nearest = f32::INFINITY;
        let mut previous = self.points[0];
        for point in &self.points {
            let (dx, dy) = (point[0] - previous[0], point[1] - previous[1]);
            let length = dx * dx + dy * dy;
            let along = if length > 0.0 {
                (((x - previous[0]) * dx + (y - previous[1]) * dy) / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (nx, ny) = (previous[0] + dx * along - x, previous[1] + dy * along - y);
            nearest = nearest.min(nx * nx + ny * ny);
            previous = *point;
        }
        let distance = nearest.sqrt();
        let inner = self.radius * self.hardness.clamp(0.0, 1.0);
        if distance <= inner {
            1.0
        } else if distance >= self.radius {
            0.0
        } else {
            let t = 1.0 - (distance - inner) / (self.radius - inner);
            t * t * (3.0 - 2.0 * t)
        }
    }

    /// Draws the stroke onto mask values for `region` at `level`.
    fn draw(&self, values: &mut [f32], region: Region, level: u8) {
        let Some(reach) = self.reach(level, 0.0) else {
            return;
        };
        let x0 = reach[0].max(region.x as i64);
        let y0 = reach[1].max(region.y as i64);
        let x1 = reach[2].min(region.right() as i64);
        let y1 = reach[3].min(region.bottom() as i64);
        for y in y0..y1 {
            let document_y = document_coordinate(y as usize, level);
            for x in x0..x1 {
                let covered = self.coverage(document_coordinate(x as usize, level), document_y);
                if covered == 0.0 {
                    continue;
                }
                let index = (y as usize - region.y) * region.width + (x as usize - region.x);
                let value = values[index];
                values[index] = match (self.mode, self.opacity) {
                    (StrokeMode::Add, None) => value + (1.0 - value) * covered,
                    (StrokeMode::Subtract, None) => value * (1.0 - covered),
                    (StrokeMode::Add, Some(opacity)) => {
                        value.max(opacity.clamp(0.0, 1.0) * covered)
                    }
                    (StrokeMode::Subtract, Some(opacity)) => {
                        value.min(1.0 - opacity.clamp(0.0, 1.0) * covered)
                    }
                };
            }
        }
    }
}

/// The shape of a gradient of a painted mask.
///
/// Points and lengths are in document pixels at full resolution, as a
/// stroke's are.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "kebab-case")]
pub enum GradientShape {
    /// The gradient covers nothing before the line through `start`,
    /// everything past the line through `end`, and rises between them.
    /// Both lines are at right angles to the segment from `start` to `end`.
    Linear { start: [f32; 2], end: [f32; 2] },
    /// The gradient covers the inside of an ellipse in full and falls to
    /// nothing at its edge.
    Radial {
        center: [f32; 2],
        /// The ellipse's half-widths along its first and second axis.
        radii: [f32; 2],
        /// The angle of the first axis from the x axis, in radians,
        /// turning from x toward y.
        #[serde(default)]
        rotation: f32,
        /// The share of each radius the coverage falls over, from 0 (a
        /// hard edge) to 1 (falling all the way from the center).
        feather: f32,
        /// Whether the gradient covers outside the ellipse, not inside it.
        #[serde(default)]
        inverted: bool,
    },
}

/// A gradient of a painted mask: a shape, and whether it adds to the mask
/// or takes away from it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaskGradient {
    #[serde(flatten)]
    pub shape: GradientShape,
    /// Whether the gradient adds or subtracts.
    pub mode: StrokeMode,
    /// How strongly the gradient applies, from 0 to 1.
    pub opacity: f32,
}

impl MaskGradient {
    /// A linear gradient from `start` to `end` that adds at full strength.
    pub fn linear(start: [f32; 2], end: [f32; 2]) -> Self {
        Self {
            shape: GradientShape::Linear { start, end },
            mode: StrokeMode::Add,
            opacity: 1.0,
        }
    }

    /// A radial gradient inside the ellipse of `radii` around `center`,
    /// falling over half of each radius, that adds at full strength.
    pub fn radial(center: [f32; 2], radii: [f32; 2]) -> Self {
        Self {
            shape: GradientShape::Radial {
                center,
                radii,
                rotation: 0.0,
                feather: 0.5,
                inverted: false,
            },
            mode: StrokeMode::Add,
            opacity: 1.0,
        }
    }

    /// The gradient as the part of a mask Seiza draws: the shape with a
    /// smooth rise. At full strength, with the coverage `c`, it adds to a
    /// mask `m` as `1 - (1 - m)(1 - c)` or takes away as `m (1 - c)`. At
    /// a lower strength it raises the mask to the strength times `c`, or
    /// lowers it to 1 less that, as a stroke with a strength does.
    pub fn part(&self) -> seiza_compose::picture::MaskPart {
        use seiza_compose::picture::{
            GradientEasing, LinearGradient, RadialGradient, SegmentBlend,
        };
        let opacity = if self.opacity.is_finite() {
            self.opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let (value, blend) = match self.mode {
            StrokeMode::Add if opacity >= 1.0 => (1.0, SegmentBlend::Toward),
            StrokeMode::Subtract if opacity >= 1.0 => (0.0, SegmentBlend::Toward),
            StrokeMode::Add => (opacity, SegmentBlend::Raise),
            StrokeMode::Subtract => (1.0 - opacity, SegmentBlend::Lower),
        };
        let easing = GradientEasing::Smooth;
        match self.shape {
            GradientShape::Linear { start, end } => LinearGradient {
                start,
                end,
                easing,
                value,
                blend,
            }
            .into(),
            GradientShape::Radial {
                center,
                radii,
                rotation,
                feather,
                inverted,
            } => RadialGradient {
                center,
                radii,
                rotation,
                feather,
                inverted,
                easing,
                value,
                blend,
            }
            .into(),
        }
    }

    /// Draws the gradient onto mask values for `region` at `level`.
    fn draw(&self, values: &mut [f32], region: Region, level: u8) {
        let part = self.part();
        for y in 0..region.height {
            // Seiza's points have the pixel (x, y) centered on
            // (x + 0.5, y + 0.5).
            let document_y = document_coordinate(region.y + y, level) + 0.5;
            for x in 0..region.width {
                let at = [document_coordinate(region.x + x, level) + 0.5, document_y];
                let index = y * region.width + x;
                values[index] = part.painted(values[index], part.coverage(at));
            }
        }
    }
}

/// A mask painted by hand: gradients, then strokes applied in order over
/// them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PaintedMask {
    /// The gradients, oldest first. They are drawn before the strokes, so
    /// a stroke adds to a gradient or erases part of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gradients: Vec<MaskGradient>,
    /// The strokes, oldest first.
    pub strokes: Vec<Stroke>,
    /// How far each stroke's edge is softened, in document pixels: the
    /// mask's blur. 0 leaves the strokes as painted.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub blur: f32,
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

impl PaintedMask {
    /// Whether the mask has neither a gradient nor a stroke.
    pub fn is_empty(&self) -> bool {
        self.gradients.is_empty() && self.strokes.is_empty()
    }

    /// The mask as Seiza's compositor draws it: its gradients, then its
    /// strokes with the mask's blur, in order.
    pub fn parts(&self) -> Vec<seiza_compose::picture::MaskPart> {
        self.gradients
            .iter()
            .map(|gradient| gradient.part())
            .chain(
                self.drawn_strokes()
                    .flat_map(|stroke| stroke.segments())
                    .map(seiza_compose::picture::MaskPart::from),
            )
            .collect()
    }

    /// The strokes as they are drawn: with the mask's blur.
    pub fn drawn_strokes(&self) -> impl Iterator<Item = Stroke> + '_ {
        self.strokes.iter().map(|stroke| stroke.blurred(self.blur))
    }
}

impl Stroke {
    /// The stroke with its edge softened by `blur` document pixels: the
    /// fully covered core keeps its size, and the fall-off to the edge
    /// widens by `blur`.
    pub fn blurred(&self, blur: f32) -> Stroke {
        let blur = blur.max(0.0);
        if blur == 0.0 {
            return self.clone();
        }
        let core = self.radius.max(0.0) * self.hardness.clamp(0.0, 1.0);
        let radius = self.radius.max(0.0) + blur;
        Stroke {
            radius,
            hardness: if radius > 0.0 { core / radius } else { 0.0 },
            ..self.clone()
        }
    }
}

impl MaskSource for PaintedMask {
    fn mask(&self, region: Region, level: u8) -> Result<Mask, StudioError> {
        let mut values = vec![0.0; region.width * region.height];
        for gradient in &self.gradients {
            gradient.draw(&mut values, region, level);
        }
        for stroke in self.drawn_strokes() {
            stroke.draw(&mut values, region, level);
        }
        Ok(Mask::new(region.width, region.height, values)?)
    }
}

/// What a heal adds to the pixels it copies so they meet the place healed:
/// a surface over the stroke, as `seiza_compose::heal::HealMatch` holds
/// it, in a form a document stores.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HealSurface {
    /// Where the surface's long axis starts, in document pixels.
    pub origin: [f32; 2],
    /// The axis's direction, of length 1.
    pub axis: [f32; 2],
    /// The axis's length, in document pixels.
    pub length: f32,
    /// How far each side is from the axis, in document pixels.
    pub half_width: f32,
    /// The red, green and blue added at places evenly along the axis, on
    /// its left side.
    pub left: Vec<[f32; 3]>,
    /// The same on its right side.
    pub right: Vec<[f32; 3]>,
}

impl HealSurface {
    /// The surface as the compositor reads it. A side with fewer or more
    /// values than the compositor holds is read at the compositor's places
    /// along it, so a surface from another version still applies.
    pub fn to_match(&self) -> seiza_compose::heal::HealMatch {
        use seiza_compose::heal::{HealMatch, KNOTS};
        let side = |values: &[[f32; 3]]| -> [[f32; 3]; KNOTS] {
            std::array::from_fn(|knot| match values {
                [] => [0.0; 3],
                [only] => *only,
                values => {
                    let place = knot as f32 / (KNOTS - 1) as f32 * (values.len() - 1) as f32;
                    let first = (place.floor() as usize).min(values.len() - 2);
                    let part = place - first as f32;
                    std::array::from_fn(|channel| {
                        values[first][channel]
                            + (values[first + 1][channel] - values[first][channel]) * part
                    })
                }
            })
        };
        HealMatch {
            origin: self.origin,
            axis: self.axis,
            length: self.length,
            half_width: self.half_width,
            sides: Box::new([side(&self.left), side(&self.right)]),
        }
    }
}

impl From<&seiza_compose::heal::HealMatch> for HealSurface {
    fn from(matched: &seiza_compose::heal::HealMatch) -> Self {
        Self {
            origin: matched.origin,
            axis: matched.axis,
            length: matched.length,
            half_width: matched.half_width,
            left: matched.sides[0].to_vec(),
            right: matched.sides[1].to_vec(),
        }
    }
}

/// One stroke of the heal brush: the stroke's area is replaced by the area
/// `offset` away, shifted in brightness so the patch meets its surroundings.
pub struct Heal {
    stroke: Stroke,
    /// Where the replacement comes from, relative to each healed pixel, in
    /// pixels of this step's level.
    offset: [i64; 2],
    /// Added to each channel of the copied samples. Measured once from the
    /// whole image, so a crop and the whole image heal alike.
    shift: Vec<f32>,
    level: u8,
}

impl Heal {
    /// Makes a heal stroke over `reader`'s image, copying from `offset`
    /// document pixels away.
    ///
    /// The brightness shift is the difference between the surroundings of
    /// the stroke and the surroundings of the area it copies from. Only
    /// those two areas are read.
    pub fn resolve(
        reader: &dyn RegionReader,
        stroke: Stroke,
        offset: [i64; 2],
    ) -> Result<Self, StudioError> {
        let shape = reader.shape();
        let mut heal = Heal {
            stroke,
            offset,
            shift: vec![0.0; shape.channels],
            level: 0,
        };
        // The surroundings: a band from the stroke's edge to half a radius
        // beyond it.
        let band = heal.stroke.radius * 0.5 + 2.0;
        let Some(reach) = heal.stroke.reach(0, band) else {
            return Ok(heal);
        };
        // Keep only pixels whose source also lies inside the image.
        let clamp = |value: i64, limit: usize| value.clamp(0, limit as i64) as usize;
        let x0 = clamp(reach[0].max(-offset[0]), shape.width);
        let y0 = clamp(reach[1].max(-offset[1]), shape.height);
        let x1 = clamp(reach[2].min(shape.width as i64 - offset[0]), shape.width);
        let y1 = clamp(reach[3].min(shape.height as i64 - offset[1]), shape.height);
        if x0 >= x1 || y0 >= y1 {
            return Ok(heal);
        }
        let target = Region::new(x0, y0, x1 - x0, y1 - y0);
        let source = Region::new(
            (x0 as i64 + offset[0]) as usize,
            (y0 as i64 + offset[1]) as usize,
            target.width,
            target.height,
        );
        let wide = Stroke {
            radius: heal.stroke.radius + band,
            mode: StrokeMode::Add,
            opacity: None,
            ..heal.stroke.clone()
        };
        let inner = Stroke {
            hardness: 1.0,
            mode: StrokeMode::Add,
            opacity: None,
            ..heal.stroke.clone()
        };
        let target_samples = reader.read(target)?;
        let source_samples = reader.read(source)?;
        let mut sums = vec![0f64; shape.channels];
        let mut weight_sum = 0f64;
        for y in 0..target.height {
            let document_y = (target.y + y) as f32;
            for x in 0..target.width {
                let document_x = (target.x + x) as f32;
                let weight = f64::from(
                    (wide.coverage(document_x, document_y)
                        - inner.coverage(document_x, document_y))
                    .max(0.0),
                );
                if weight == 0.0 {
                    continue;
                }
                let index = (y * target.width + x) * shape.channels;
                let pixel = index..index + shape.channels;
                let finite = target_samples[pixel.clone()]
                    .iter()
                    .chain(&source_samples[pixel.clone()])
                    .all(|sample| sample.is_finite());
                if !finite {
                    continue;
                }
                for (channel, sum) in sums.iter_mut().enumerate() {
                    *sum += weight
                        * f64::from(
                            target_samples[index + channel] - source_samples[index + channel],
                        );
                }
                weight_sum += weight;
            }
        }
        if weight_sum > 0.0 {
            heal.shift = sums.iter().map(|sum| (sum / weight_sum) as f32).collect();
        }
        Ok(heal)
    }

    /// The brightness added to each channel of the copied samples.
    pub fn shift(&self) -> &[f32] {
        &self.shift
    }
}

impl Step for Heal {
    fn name(&self) -> &str {
        "Heal"
    }

    fn accepts(&self) -> Accepts {
        Accepts::Either
    }

    fn padding(&self) -> usize {
        self.offset[0]
            .unsigned_abs()
            .max(self.offset[1].unsigned_abs()) as usize
    }

    fn working_copies(&self) -> usize {
        1
    }

    fn at_level(&self, level: u8) -> LevelForm {
        let scale = 1i64 << level;
        // Round away from zero, so a small offset does not become "copy from
        // the same place".
        let scaled = |value: i64| {
            if value == 0 {
                0
            } else {
                value.signum() * ((value.abs() + scale - 1) / scale)
            }
        };
        LevelForm::Scaled(Arc::new(Heal {
            stroke: self.stroke.clone(),
            offset: [scaled(self.offset[0]), scaled(self.offset[1])],
            shift: self.shift.clone(),
            level,
        }))
    }

    fn apply(&self, block: Block<'_>) -> Result<Vec<f32>, StudioError> {
        let shape = block.shape();
        let mut out = block.samples.to_vec();
        let Some(reach) = self.stroke.reach(self.level, 0.0) else {
            return Ok(out);
        };
        let region = block.region;
        let x0 = reach[0].max(region.x as i64);
        let y0 = reach[1].max(region.y as i64);
        let x1 = reach[2].min(region.right() as i64);
        let y1 = reach[3].min(region.bottom() as i64);
        for y in y0..y1 {
            let document_y = document_coordinate(y as usize, self.level);
            for x in x0..x1 {
                let weight = self
                    .stroke
                    .coverage(document_coordinate(x as usize, self.level), document_y);
                if weight == 0.0 {
                    continue;
                }
                // The source must lie in this block. Outside the image there
                // is nothing to copy. Outside the block but inside the image
                // only happens in the block's padding, which is discarded.
                let (source_x, source_y) = (x + self.offset[0], y + self.offset[1]);
                let inside = source_x >= region.x as i64
                    && source_x < region.right() as i64
                    && source_y >= region.y as i64
                    && source_y < region.bottom() as i64;
                if !inside {
                    continue;
                }
                let target = ((y as usize - region.y) * shape.width + (x as usize - region.x))
                    * shape.channels;
                let source = ((source_y as usize - region.y) * shape.width
                    + (source_x as usize - region.x))
                    * shape.channels;
                for channel in 0..shape.channels {
                    let from = block.samples[target + channel];
                    let to = block.samples[source + channel] + self.shift[channel];
                    if !from.is_finite() || !to.is_finite() {
                        continue;
                    }
                    out[target + channel] = if weight == 1.0 {
                        to
                    } else {
                        from * (1.0 - weight) + to * weight
                    };
                }
            }
        }
        Ok(out)
    }
}

impl Stroke {
    /// The stroke as the segments Seiza's compositor draws.
    ///
    /// A stroke with a strength raises the mask to it, or lowers the mask
    /// by it, once along its whole length. One without moves the mask all
    /// the way, its soft edge adding to what is beneath, as strokes made
    /// before strokes had a strength always did.
    pub fn segments(&self) -> Vec<seiza_compose::picture::Segment> {
        use seiza_compose::picture::{Segment, SegmentBlend};
        let (value, blend) = match (self.mode, self.opacity) {
            (StrokeMode::Add, None) => (1.0, SegmentBlend::Toward),
            (StrokeMode::Subtract, None) => (0.0, SegmentBlend::Toward),
            (StrokeMode::Add, Some(opacity)) => (opacity.clamp(0.0, 1.0), SegmentBlend::Raise),
            (StrokeMode::Subtract, Some(opacity)) => {
                (1.0 - opacity.clamp(0.0, 1.0), SegmentBlend::Lower)
            }
        };
        let segment = |from: [f32; 2], to: [f32; 2]| Segment {
            from,
            to,
            radius: self.radius,
            hardness: self.hardness,
            value,
            blend,
        };
        match self.points.as_slice() {
            [] => Vec::new(),
            [only] => vec![segment(*only, *only)],
            points => points
                .windows(2)
                .map(|pair| segment(pair[0], pair[1]))
                .collect(),
        }
    }
}
