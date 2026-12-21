use super::{
    FileStamp, HealSurface, Junction, JunctionState, MaskGradient, PaintedMask, Stroke, StrokeMode,
    StudioError,
};
use crate::image_steps::{Accepts, Domain};
use crate::sky_objects::SkyObject;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use uuid::Uuid;

/// The version of the document format this build writes. Format 2 keeps
/// a layer's color in the working space, Rec. 2020; format 1 kept it in
/// Display P3 ([`Document::adopt_working_space_colors`]).
pub const DOCUMENT_VERSION: u32 = 2;

/// The name of the layer a picture edited in another app becomes when a
/// document written before file layers is opened.
pub const EDITED_LAYER_NAME: &str = "Edited in another app";

/// One stage of the workflow. A document has each stage once, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StageKind {
    /// Choosing stacks or masters, naming bands, registering and cropping.
    Sources,
    /// Work on linear samples: background, deconvolution, noise, stars,
    /// color calibration.
    Linear,
    /// From linear samples to display-referred ones.
    Stretch,
    /// Layers: each has its own color, mask, adjustments and blend. Editing
    /// that is specific to one band, to the stars, or to one region of one
    /// layer happens here.
    Combine,
    /// Adjustments to the combined image as a whole: curves, saturation,
    /// local contrast and retouching. A step here may still be masked, and
    /// it acts on every layer at once.
    Finish,
    /// Color space, renditions and the file written.
    Export,
}

impl StageKind {
    /// Every stage, in the order a document has them.
    pub const ALL: [StageKind; 6] = [
        StageKind::Sources,
        StageKind::Linear,
        StageKind::Stretch,
        StageKind::Combine,
        StageKind::Finish,
        StageKind::Export,
    ];

    /// The samples the stage's steps are given.
    pub fn works_on(self) -> Domain {
        match self {
            StageKind::Sources | StageKind::Linear | StageKind::Stretch => Domain::Linear,
            StageKind::Combine | StageKind::Finish | StageKind::Export => Domain::Display,
        }
    }

    /// Whether a person may paint masks and heal in this stage.
    pub fn allows_manual_edits(self) -> bool {
        !matches!(self, StageKind::Sources | StageKind::Export)
    }

    fn word(self) -> &'static str {
        match self {
            StageKind::Sources => "sources",
            StageKind::Linear => "linear",
            StageKind::Stretch => "stretch",
            StageKind::Combine => "combine",
            StageKind::Finish => "finish",
            StageKind::Export => "export",
        }
    }
}

impl fmt::Display for StageKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.word())
    }
}

impl FromStr for StageKind {
    type Err = StudioError;

    fn from_str(word: &str) -> Result<Self, Self::Err> {
        StageKind::ALL
            .into_iter()
            .find(|stage| stage.word() == word)
            .ok_or_else(|| StudioError::Document(format!("{word:?} is not a stage")))
    }
}

/// What a step does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum StepKind {
    /// A named operation with its settings, such as a background model or a
    /// curve.
    Operation {
        /// The operation's name.
        operation: String,
        /// The samples the operation works on.
        accepts: Accepts,
        /// The operation's settings, in its own format.
        settings: serde_json::Value,
    },
    /// One stroke of the heal brush.
    Heal {
        /// The area healed.
        stroke: Stroke,
        /// Where the replacement comes from, relative to each healed pixel,
        /// in document pixels.
        offset: [i64; 2],
        /// The brightness added to each channel of the copied samples,
        /// measured when the stroke was made.
        shift: Vec<f32>,
        /// What the heal adds beside `shift`, which varies along the
        /// stroke so the copy meets the place healed all along it:
        /// measured when the stroke was made. `None` for a heal that
        /// copies its source as it is, and in a document saved before
        /// heals were matched along the stroke.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        matched: Option<HealSurface>,
    },
}

impl StepKind {
    /// The step's name, as a person reads it.
    pub fn name(&self) -> &str {
        match self {
            StepKind::Operation { operation, .. } => operation,
            StepKind::Heal { .. } => "Heal",
        }
    }

    pub(super) fn accepts(&self) -> Accepts {
        match self {
            StepKind::Operation { accepts, .. } => *accepts,
            StepKind::Heal { .. } => Accepts::Either,
        }
    }

    fn is_manual_edit(&self) -> bool {
        matches!(self, StepKind::Heal { .. })
    }
}

/// Where a step takes effect.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum MaskRecord {
    /// A mask painted by hand.
    Painted(PaintedMask),
    /// A mask that selects pixels by value.
    Range {
        /// The lowest fully selected value.
        low: f32,
        /// The highest fully selected value.
        high: f32,
        /// How far outside `low` and `high` the mask reaches 0.
        feather: f32,
    },
    /// One of the document's shared masks, or its inverse. A shared mask is
    /// computed from inputs at each pixel, so it follows their signal; two
    /// layers that use a mask and its inverse share one color between them.
    Shared {
        /// The shared mask.
        mask: Uuid,
        /// Whether the layer shows where the mask is weak.
        inverted: bool,
    },
}

/// A mask computed from inputs, kept by the document so that several layers
/// can use it, or its inverse, and stay consistent when it is changed.
///
/// At each pixel the mask is the product of the inputs' stretched samples,
/// shaped and raised to `reach`. The result is smoothed, so the noise of
/// the inputs does not become speckle in the layers behind the mask, and
/// then touched up by hand.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SharedMask {
    /// The mask's identity.
    pub id: Uuid,
    /// The mask's name, as a person reads it.
    pub name: String,
    /// The inputs whose stretched samples are multiplied, by PSF Guard's
    /// role names: [`Self::MAX_INPUTS`] at most. The product of more than
    /// two is drawn as the pixel math that gives the same mask.
    pub inputs: Vec<String>,
    /// The mask as pixel math: an expression of the inputs' stretched
    /// samples, read by `seiza_compose::pixel_math`, whose value from 0 to
    /// 1 is the mask before `reach`. It takes the place of the product and
    /// `shape`. `inputs` then lists the inputs it names, in the order it
    /// first names them ([`Document::set_mask_expression`]). `None` is the
    /// product of `inputs`, shaped by `shape`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    /// How the product becomes the mask.
    pub shape: MaskShape,
    /// The power the shaped mask is raised to. 1 leaves it as it is; below
    /// 1 the mask reaches further into faint signal, above 1 less far.
    pub reach: f32,
    /// How far the mask is grown before it is smoothed, in document
    /// pixels: each pixel takes the greatest value within that radius, so
    /// a mask of stars covers their halos. Below 0 the mask is shrunk by
    /// that much. 0 is neither, and [`SharedMask::MOST_GROW`] either way
    /// is the most.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub grow: f32,
    /// How far the mask is smoothed: the standard deviation of a Gaussian
    /// blur, in document pixels. 0 leaves the mask as computed, noise and
    /// all.
    #[serde(default = "SharedMask::default_smoothing")]
    pub smoothing: f32,
    /// The range of color the mask selects, when its pixel math was
    /// written from one ([`Document::set_mask_color`]). Read it through
    /// [`SharedMask::color_range`], which gives none once the pixel math
    /// is no longer the range's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_color: Option<ColorRange>,
    /// Strokes painted over the computed mask: an adding stroke sets the
    /// mask to 1 under it, a subtracting stroke to 0.
    #[serde(default)]
    pub touch_ups: Vec<Stroke>,
    /// The palette slots the mask was made for, such as `oiii`. A palette
    /// remakes such a mask when its slots are given other inputs. Empty for
    /// a mask a person made.
    #[serde(default)]
    pub slots: Vec<String>,
    /// The group whose palette or recipe made the mask, when it was a
    /// group's. A recipe's mask has no `slots`, so a palette leaves it as
    /// it is, and it goes with its group when another recipe is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<Uuid>,
    /// For the mask of the stars whose cores saturated in one input's
    /// stack, which continuum subtraction leaves out: the input, and the
    /// stars the last run measured. The touch-ups add stars and take them
    /// away, and the run reads them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturated_stars: Option<SaturatedStarsMask>,
    /// For a mask of objects of the catalog, such as a galaxy: the
    /// objects and how they are covered. The touch-ups are painted over
    /// them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub objects: Option<ObjectMask>,
}

/// A range of color a mask selects: the pixels whose hue is near one hue,
/// whose saturation is between two values, and whose brightness is
/// between two values.
///
/// The brightness matters as much as the color. In dark sky the three
/// inputs differ only by their noise, so the hue and the saturation there
/// are random; a range that starts above the sky's brightness leaves the
/// sky out.
///
/// The color of a pixel is made of three inputs, each after its own
/// Stretch step, read as red, green and blue. It is the color of those
/// inputs and not of the finished picture: steps that change the
/// picture's color after the inputs are combined do not move the mask.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorRange {
    /// The inputs read as red, green and blue, by PSF Guard's role names.
    pub inputs: [String; 3],
    /// The hue in the middle of the range, in degrees on the color wheel:
    /// red at 0, yellow at 60, green at 120, cyan at 180, blue at 240 and
    /// magenta at 300.
    pub hue: f32,
    /// How many degrees of hue the range covers, half to each side of
    /// `hue`. 360 is every hue.
    pub width: f32,
    /// The least and the greatest saturation selected, from 0 for gray to
    /// 1 for a color with none of one primary.
    pub saturation: [f32; 2],
    /// The least and the greatest brightness selected, from 0 to 1: the
    /// brightness of a pixel is the greatest of its three inputs.
    pub brightness: [f32; 2],
    /// How gradually the mask ends past the range, from 0 for a hard edge
    /// to 1: the share of [`ColorRange::SOFTEST_HUE`] degrees of hue, of
    /// [`ColorRange::SOFTEST_SATURATION`] of saturation and of
    /// [`ColorRange::SOFTEST_BRIGHTNESS`] of brightness over which the
    /// mask falls to 0.
    pub softness: f32,
}

impl ColorRange {
    /// The degrees of hue over which the softest range ends.
    pub const SOFTEST_HUE: f32 = 60.0;
    /// The saturation over which the softest range ends.
    pub const SOFTEST_SATURATION: f32 = 0.3;
    /// The brightness over which the softest range ends.
    pub const SOFTEST_BRIGHTNESS: f32 = 0.2;

    /// The hues a person chooses by name, around the color wheel.
    pub const HUES: [(&'static str, f32); 7] = [
        ("Red", 0.0),
        ("Orange", 30.0),
        ("Yellow", 60.0),
        ("Green", 120.0),
        ("Cyan", 180.0),
        ("Blue", 240.0),
        ("Magenta", 300.0),
    ];

    /// The range a mask by color starts with: blues that are clearly not
    /// gray and brighter than a stretched sky usually is, with a soft
    /// edge.
    pub fn of(inputs: [String; 3]) -> Self {
        Self {
            inputs,
            hue: 240.0,
            width: 60.0,
            saturation: [0.15, 1.0],
            brightness: [0.25, 1.0],
            softness: 0.25,
        }
    }

    /// The range with every value within what the pixel math reads: the
    /// hue from 0 up to 360, the width from 1 to 360, the saturations
    /// and the brightnesses from 0 to 1 in order, and the softness from 0
    /// to 1.
    pub fn within_limits(mut self) -> Self {
        let number = |value: f32, otherwise: f32| if value.is_finite() { value } else { otherwise };
        let ordered = |[low, high]: [f32; 2]| {
            let (low, high) = (
                number(low, 0.0).clamp(0.0, 1.0),
                number(high, 1.0).clamp(0.0, 1.0),
            );
            [low.min(high), low.max(high)]
        };
        self.hue = number(self.hue, 0.0).rem_euclid(360.0);
        self.width = number(self.width, 360.0).clamp(1.0, 360.0);
        self.saturation = ordered(self.saturation);
        self.brightness = ordered(self.brightness);
        self.softness = number(self.softness, 0.0).clamp(0.0, 1.0);
        self
    }

    /// The name of the hue nearest to `hue` degrees: "Blue".
    pub fn hue_name(hue: f32) -> &'static str {
        let apart = |other: f32| ((hue - other + 180.0).rem_euclid(360.0) - 180.0).abs();
        Self::HUES
            .iter()
            .min_by(|a, b| apart(a.1).total_cmp(&apart(b.1)))
            .map_or("Red", |(name, _)| name)
    }

    /// The name a mask of this range gets: "Blue colors", or "Colors by
    /// saturation" for a range of every hue.
    pub fn name(&self) -> String {
        if self.width >= 360.0 {
            "Colors by saturation".to_string()
        } else {
            format!("{} colors", Self::hue_name(self.hue))
        }
    }

    /// The range as the pixel math a mask runs: how near each pixel's hue
    /// is to the range's, times how far its saturation is within the
    /// range's, times how far its brightness is. A range of every hue
    /// leaves the hue out.
    pub fn pixel_math(&self) -> String {
        let range = self.clone().within_limits();
        let [red, green, blue] = &range.inputs;
        let color = format!("{red}, {green}, {blue}");
        let rest = format!(
            "within(saturation({color}), {:.2}, {:.2}, {:.3}) * within(max({color}), {:.2}, {:.2}, {:.3})",
            range.saturation[0],
            range.saturation[1],
            range.softness * Self::SOFTEST_SATURATION,
            range.brightness[0],
            range.brightness[1],
            range.softness * Self::SOFTEST_BRIGHTNESS,
        );
        if range.width >= 360.0 {
            return rest;
        }
        format!(
            "near_hue(hue({color}), {}, {:.0}, {:.1}) * {rest}",
            super::layer_color::hue_in_math(range.hue),
            range.width,
            range.softness * Self::SOFTEST_HUE,
        )
    }
}

/// The stars of one input's stack whose cores saturated, as a mask
/// ([`SharedMask::saturated_stars`]). A run that subtracts continuum
/// measures them again from the stack ([`crate::saturated_stars`]), so the
/// stars here show what it measured; the mask's touch-ups are what a person
/// changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SaturatedStarsMask {
    /// The input whose stack the stars are of, by PSF Guard's role name.
    pub input: String,
    /// A disc for each star, as an adding stroke.
    pub stars: Vec<Stroke>,
}

/// Objects of the catalog as a mask ([`SharedMask::objects`]): galaxies,
/// nebulae and clusters, each covered by its ellipse or its outline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObjectMask {
    /// The objects covered.
    pub objects: Vec<SkyObject>,
    /// How much of each object is covered, as a share of the size the
    /// catalog gives it: below 1 its core alone, above 1 its halo too.
    pub size: f32,
    /// How softly the mask falls at an object's edge, from 0, a hard
    /// edge, to 1, falling all the way from its center.
    pub softness: f32,
    /// Whether the objects are the picture's depth planes, and not
    /// objects chosen from the catalog: the inspector then lists the
    /// planes, with their distances.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub depth_planes: bool,
}

impl ObjectMask {
    /// The least and the greatest [`ObjectMask::size`].
    pub const SIZES: [f32; 2] = [0.1, 3.0];

    /// A mask of these objects at their catalog size, with soft edges.
    pub fn of(objects: Vec<SkyObject>) -> Self {
        Self {
            objects,
            size: 1.0,
            softness: 0.5,
            depth_planes: false,
        }
    }

    /// The mask's name, from the objects it covers.
    pub fn name(&self) -> String {
        match self.objects.as_slice() {
            [] => "No objects".to_string(),
            [object] => object.label(),
            [first, rest @ ..] => format!("{} and {} more", first.name, rest.len()),
        }
    }

    /// Whether the mask covers the object `id`.
    pub fn covers(&self, id: &str) -> bool {
        self.objects.iter().any(|object| object.id == id)
    }

    /// The objects as parts of a mask, for Seiza's compositor. Each raises
    /// the mask to its own coverage, so objects that overlap are covered
    /// once. An edge is half covered at the size chosen.
    fn parts(&self) -> Vec<seiza_compose::picture::MaskPart> {
        use seiza_compose::picture::{MaskPart, RadialGradient, Segment, SegmentBlend};
        let size = if self.size.is_finite() {
            self.size.clamp(Self::SIZES[0], Self::SIZES[1])
        } else {
            1.0
        };
        let softness = if self.softness.is_finite() {
            self.softness.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let mut parts = Vec::new();
        for object in &self.objects {
            // A pixel's center is on a whole number here, and half a pixel
            // further along for Seiza.
            let center = object.center.map(|value| value + 0.5);
            let discs = &object.discs;
            if discs.is_empty() {
                let radii = object
                    .radii
                    .map(|radius| radius * size / (1.0 - softness / 2.0));
                parts.push(
                    RadialGradient {
                        rotation: object.rotation,
                        feather: softness,
                        blend: SegmentBlend::Raise,
                        ..RadialGradient::new(center, radii)
                    }
                    .into(),
                );
                continue;
            }
            // Discs cover the outline to its edge in full and fall beyond
            // it, so that the discs' own edges do not show inside.
            let broadest = discs.iter().map(|disc| disc[2]).fold(0.0_f32, f32::max);
            let fall = softness * broadest * size;
            parts.extend(discs.iter().map(|[x, y, radius]| {
                let at = [
                    center[0] + (x + 0.5 - center[0]) * size,
                    center[1] + (y + 0.5 - center[1]) * size,
                ];
                let inner = radius * size;
                MaskPart::from(Segment {
                    from: at,
                    to: at,
                    radius: inner + fall,
                    hardness: inner / (inner + fall),
                    value: 1.0,
                    blend: SegmentBlend::Raise,
                })
            }));
        }
        parts
    }
}

impl SharedMask {
    /// A new mask of these inputs, with no touch-ups.
    pub fn new(inputs: Vec<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: Self::name_for(&inputs),
            inputs,
            expression: None,
            shape: MaskShape::PowerOfInverse,
            reach: 1.0,
            grow: 0.0,
            smoothing: Self::default_smoothing(),
            by_color: None,
            touch_ups: Vec::new(),
            slots: Vec::new(),
            part: None,
            saturated_stars: None,
            objects: None,
        }
    }

    /// A mask of `object` of the catalog.
    pub fn of_object(object: &SkyObject) -> Self {
        Self {
            name: object.label(),
            expression: Some("0".to_string()),
            shape: MaskShape::Value,
            smoothing: 0.0,
            objects: Some(ObjectMask::of(vec![object.for_mask()])),
            ..Self::new(Vec::new())
        }
    }

    /// Covers `object` with a mask of objects, or leaves it out when the
    /// mask covers it. A name made from the objects follows them. Does
    /// nothing to another mask.
    pub fn toggle_object(&mut self, object: &SkyObject) {
        let Some(of) = self.objects.as_mut() else {
            return;
        };
        let named = of.name() == self.name;
        match of.objects.iter().position(|known| known.id == object.id) {
            Some(at) => {
                of.objects.remove(at);
            }
            None => of.objects.push(object.for_mask()),
        }
        if named {
            self.name = of.name();
        }
    }

    /// Whether the mask is made of what was measured or placed on the
    /// picture, and not computed from inputs.
    pub fn is_placed(&self) -> bool {
        self.saturated_stars.is_some() || self.objects.is_some()
    }

    /// The parts of the mask that add to it, for Seiza's compositor: the
    /// objects of the catalog, the stars measured as saturated, and the
    /// touch-ups that add.
    pub fn added_parts(&self) -> Vec<seiza_compose::picture::MaskPart> {
        let objects = self.objects.iter().flat_map(ObjectMask::parts);
        objects.chain(self.stroke_parts(StrokeMode::Add)).collect()
    }

    /// The parts of the mask that take away from it, after those that
    /// add: the touch-ups that subtract.
    pub fn removed_parts(&self) -> Vec<seiza_compose::picture::MaskPart> {
        self.stroke_parts(StrokeMode::Subtract).collect()
    }

    /// The strokes of `mode`, each segment at full coverage: whether the
    /// segments add or take away is the list they are in.
    fn stroke_parts(
        &self,
        mode: StrokeMode,
    ) -> impl Iterator<Item = seiza_compose::picture::MaskPart> + '_ {
        self.strokes()
            .filter(move |stroke| stroke.mode == mode)
            .flat_map(Stroke::segments)
            .map(|segment| {
                seiza_compose::picture::MaskPart::from(seiza_compose::picture::Segment {
                    value: 1.0,
                    ..segment
                })
            })
    }

    /// The mask of the stars of `input`'s stack whose cores saturated:
    /// none but `stars` and what a person paints over them.
    pub fn of_saturated_stars(input: &str, stars: Vec<Stroke>) -> Self {
        Self {
            name: format!("Saturated stars of {}", super::channel_label(input)),
            expression: Some("0".to_string()),
            shape: MaskShape::Value,
            smoothing: 0.0,
            saturated_stars: Some(SaturatedStarsMask {
                input: input.to_string(),
                stars,
            }),
            ..Self::new(Vec::new())
        }
    }

    /// The strokes painted into the mask, in order: the stars a run
    /// measured as saturated, for a mask of saturated stars, then the
    /// touch-ups.
    pub fn strokes(&self) -> impl Iterator<Item = &Stroke> {
        self.saturated_stars
            .iter()
            .flat_map(|of| of.stars.iter())
            .chain(&self.touch_ups)
    }

    /// The most inputs a mask written as pixel math reads: as many as
    /// Seiza's GPU compositor draws for one mask.
    pub const MAX_INPUTS: usize = 8;

    /// The most pixels a mask is grown or shrunk by: as far as Seiza's
    /// compositor grows one.
    pub const MOST_GROW: f32 = seiza_compose::grow::MOST_GROW;

    /// The range of color the mask selects, when its pixel math is still
    /// the one written from that range. Pixel math a person wrote, or
    /// inputs or a shape chosen since, take the range's place.
    pub fn color_range(&self) -> Option<&ColorRange> {
        self.by_color
            .as_ref()
            .filter(|range| self.expression.as_deref() == Some(range.pixel_math().as_str()))
    }

    /// The mask as pixel math: its expression, or the expression that
    /// gives the same mask as its inputs' product and its shape do.
    pub fn pixel_math(&self) -> String {
        if let Some(expression) = &self.expression {
            return expression.clone();
        }
        let labels: Vec<String> = self
            .inputs
            .iter()
            .map(|input| super::channel_label(input))
            .collect();
        // An input is written as a person reads it where that is its
        // role name in other capitals, as `OIII` is of `oiii`; `R` is not
        // `red`, so red is written by its role name.
        let names: Vec<&str> = labels
            .iter()
            .zip(&self.inputs)
            .map(|(label, input)| {
                if label.to_lowercase() == *input {
                    label.as_str()
                } else {
                    input.as_str()
                }
            })
            .collect();
        match self.shape {
            MaskShape::Value => names.join(" * "),
            MaskShape::PowerOfInverse => seiza_compose::pixel_math::power_of_inverse(&names),
        }
    }

    /// The smoothing a new mask has: enough to take the pixel noise of a
    /// stack out of the mask without softening the structures it follows.
    pub fn default_smoothing() -> f32 {
        4.0
    }

    /// The name a mask gets from its inputs: "OIII signal", "Ha × OIII
    /// signal".
    pub fn name_for(inputs: &[String]) -> String {
        let labels: Vec<String> = inputs
            .iter()
            .map(|input| super::channel_label(input))
            .collect();
        if labels.is_empty() {
            "Mask with no input".to_string()
        } else {
            format!("{} signal", labels.join(" × "))
        }
    }
}

/// The settings of a Pixel math step that are the expression of one
/// channel each, read when the step's `mode` is `split`.
pub const PIXEL_MATH_CHANNELS: [&str; 3] = ["red", "green", "blue"];

/// The setting of a Pixel math step that is one expression for all three
/// channels, read when the step's `mode` is `rgb`. In it `t` is the channel
/// being worked out, as the picture beneath has it.
pub const PIXEL_MATH_RGB: &str = "rgb";

/// A canned Pixel math step: expressions a person starts from, most of
/// them what another adjustment layer does, written out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelMathTemplate {
    /// The template's name, as a person reads it.
    pub name: &'static str,
    /// What it does, in a few words.
    pub does: &'static str,
    /// The expressions of red, green and blue, or the one expression for
    /// all three.
    pub expressions: TemplateExpressions,
    /// The inputs the expressions name, which a picture must have.
    pub needs: &'static [&'static str],
}

/// A template's expressions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateExpressions {
    /// One expression for red, green and blue.
    Rgb(&'static str),
    /// An expression for each of red, green and blue.
    Split([&'static str; 3]),
}

/// The canned Pixel math steps, in the order a menu lists them.
pub const PIXEL_MATH_TEMPLATES: [PixelMathTemplate; 12] = [
    PixelMathTemplate {
        name: "Exposure",
        does: "Brighten by half a stop",
        expressions: TemplateExpressions::Rgb("t * 2 ^ 0.5"),
        needs: &[],
    },
    PixelMathTemplate {
        name: "Midtones",
        does: "Brighten the midtones",
        expressions: TemplateExpressions::Rgb("mtf(0.4, t)"),
        needs: &[],
    },
    PixelMathTemplate {
        name: "Contrast curve",
        does: "Darker shadows, brighter highlights",
        expressions: TemplateExpressions::Rgb(
            "x = range(t, 0, 1); iif(x < 0.5, 2 * x ^ 2, 1 - 2 * (1 - x) ^ 2)",
        ),
        needs: &[],
    },
    PixelMathTemplate {
        name: "Deepen",
        does: "Multiply the picture by itself",
        expressions: TemplateExpressions::Rgb("x = range(t, 0, 1); t * (0.6 + 0.4 * x)"),
        needs: &[],
    },
    PixelMathTemplate {
        name: "Saturation",
        does: "Strengthen color",
        expressions: TemplateExpressions::Rgb("max(l + (t - l) * 1.4, 0)"),
        needs: &[],
    },
    PixelMathTemplate {
        name: "White balance",
        does: "Scale each channel",
        expressions: TemplateExpressions::Split(["r * 1.1", "g", "b * 0.9"]),
        needs: &[],
    },
    PixelMathTemplate {
        name: "Green reduction",
        does: "Remove a green cast",
        expressions: TemplateExpressions::Split(["r", "min(g, max(r, b))", "b"]),
        needs: &[],
    },
    PixelMathTemplate {
        name: "Invert",
        does: "Swap black and white",
        expressions: TemplateExpressions::Rgb("~t"),
        needs: &[],
    },
    PixelMathTemplate {
        name: "Foraxx, SHO",
        does: "Dynamic SHO palette",
        expressions: TemplateExpressions::Split([
            "m = OIII ^ ~OIII; m * SII + ~m * Ha",
            "p = Ha * OIII; m = p ^ ~p; m * Ha + ~m * OIII",
            "OIII",
        ]),
        needs: &["sii", "ha", "oiii"],
    },
    PixelMathTemplate {
        name: "Foraxx, HOO",
        does: "Dynamic HOO palette",
        expressions: TemplateExpressions::Split([
            "Ha",
            "p = Ha * OIII; m = p ^ ~p; m * Ha + ~m * OIII",
            "OIII",
        ]),
        needs: &["ha", "oiii"],
    },
    PixelMathTemplate {
        name: "Ha into red",
        does: "Add H-alpha to red",
        expressions: TemplateExpressions::Split(["max(r, Ha)", "g", "b"]),
        needs: &["ha"],
    },
    PixelMathTemplate {
        name: "OIII into green and blue",
        does: "Add OIII to green and blue",
        expressions: TemplateExpressions::Split(["r", "max(g, OIII)", "max(b, OIII)"]),
        needs: &["oiii"],
    },
];

/// Whether a Pixel math step with these settings rescales a result that
/// leaves the picture's range: its `result` is `rescale`. Otherwise the
/// result is left as computed, and what is above the picture's peak is cut
/// there when the picture ends.
pub fn pixel_math_rescales(settings: &serde_json::Value) -> bool {
    settings["result"].as_str() == Some("rescale")
}

/// Whether a Pixel math step with these settings, as the document holds
/// them, has an expression for each channel and not one for all three. A
/// step written before the choice existed has no `mode` and holds an
/// expression for each channel.
pub fn pixel_math_is_split(settings: &serde_json::Value) -> bool {
    match settings["mode"].as_str() {
        Some(mode) => mode == "split",
        None => PIXEL_MATH_CHANNELS
            .iter()
            .any(|channel| settings[*channel].is_string()),
    }
}

/// The expressions of red, green and blue a Pixel math step with these
/// settings runs: its three, or its one for each.
pub fn pixel_math_expressions(settings: &serde_json::Value) -> [String; 3] {
    let filled = super::filled_settings(super::step_operations::PIXEL_MATH, settings);
    let written = |key: &str| filled[key].as_str().unwrap_or_default().to_string();
    if pixel_math_is_split(settings) {
        PIXEL_MATH_CHANNELS.map(written)
    } else {
        [(); 3].map(|()| written(PIXEL_MATH_RGB))
    }
}

/// The palette a document's layers were made from, and the input each of
/// its slots shows. A slot is one of the palette's own names, such as `ha`;
/// giving a slot another input remakes the layers and the masks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaletteUse {
    /// The palette's name.
    pub name: String,
    /// The input each slot shows, by slot.
    pub inputs: std::collections::BTreeMap<String, String>,
}

/// How the product of a computed mask's inputs becomes the mask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MaskShape {
    /// The product itself.
    Value,
    /// The product raised to the power of 1 minus itself, which lifts
    /// faint signal: the "power of inverted pixels" of dynamic narrowband
    /// palettes.
    #[default]
    PowerOfInverse,
}

impl MaskShape {
    /// The mask for a product of stretched samples, from 0 to 1.
    pub fn apply(self, product: f32) -> f32 {
        let product = product.clamp(0.0, 1.0);
        match self {
            MaskShape::Value => product,
            MaskShape::PowerOfInverse => product.powf(1.0 - product),
        }
    }
}

/// One step of a stage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepRecord {
    /// The step's identity, which stays the same as its settings change.
    pub id: Uuid,
    /// Whether the step is applied. A step that is off stays in the
    /// document.
    pub enabled: bool,
    /// What the step does.
    #[serde(flatten)]
    pub kind: StepKind,
    /// Where the step takes effect. `None` is everywhere.
    pub mask: Option<MaskRecord>,
    /// The band the step applies to. `None` is every band.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<String>,
    /// How strongly the step applies, from 0 to 1.
    #[serde(default = "full", skip_serializing_if = "is_full")]
    pub opacity: f32,
    /// For an adjustment of a group of inputs: whether it works on the
    /// group's inputs combined into one image, where a group of layers
    /// shows them all ([`Document::inputs_shown_together`]). Off, which a
    /// new step is, it changes each input of the group on its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub combined: bool,
    /// For an input's first Stretch step: the inputs whose first stretches
    /// are resolved together with this one, this step's own input among
    /// them ([`Document::stretch_links`]). Empty for a stretch resolved
    /// from its own input alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_inputs: Vec<String>,
}

fn full() -> f32 {
    1.0
}

fn is_full(opacity: &f32) -> bool {
    *opacity == 1.0
}

impl StepRecord {
    /// A new step that is on and applies everywhere.
    pub fn new(kind: StepKind) -> Self {
        Self {
            id: Uuid::new_v4(),
            enabled: true,
            kind,
            mask: None,
            band: None,
            opacity: 1.0,
            combined: false,
            linked_inputs: Vec::new(),
        }
    }

    /// The step, applied to one band only.
    pub fn for_band(mut self, band: &str) -> Self {
        self.band = Some(band.to_string());
        self
    }
}

/// How a layer combines with the layers beneath it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BlendMode {
    /// The layer covers what is beneath it, by its opacity.
    #[default]
    Normal,
    /// Brightens, without clipping: how stars go back onto a starless image.
    Screen,
    /// Adds the layer's samples.
    Add,
    /// Multiplies by the layer's samples.
    Multiply,
    /// Keeps the brighter of the two at each sample.
    Lighten,
    /// Keeps the darker of the two at each sample.
    Darken,
    /// Takes the layer's brightness and keeps the color beneath it: how a
    /// luminance stack goes onto a color image.
    Luminance,
    /// Adds gentle contrast from the layer: the picture brightens where
    /// the layer is brighter than mid gray and darkens where it is darker.
    SoftLight,
    /// Adds strong contrast from the layer: multiplies where the picture
    /// beneath is darker than mid gray and screens where it is brighter.
    Overlay,
}

impl BlendMode {
    /// Every blend mode, in the order a list shows them.
    pub const ALL: [BlendMode; 9] = [
        BlendMode::Normal,
        BlendMode::Screen,
        BlendMode::Add,
        BlendMode::Multiply,
        BlendMode::Lighten,
        BlendMode::Darken,
        BlendMode::Luminance,
        BlendMode::SoftLight,
        BlendMode::Overlay,
    ];

    /// The mode's name as a menu shows it: its word, with a space where a
    /// file has a hyphen.
    pub fn label(self) -> &'static str {
        match self {
            BlendMode::SoftLight => "soft light",
            other => other.word(),
        }
    }

    /// The mode's word in a file and in a command.
    fn word(self) -> &'static str {
        match self {
            BlendMode::Normal => "normal",
            BlendMode::Screen => "screen",
            BlendMode::Add => "add",
            BlendMode::Multiply => "multiply",
            BlendMode::Lighten => "lighten",
            BlendMode::Darken => "darken",
            BlendMode::Luminance => "luminance",
            BlendMode::SoftLight => "soft-light",
            BlendMode::Overlay => "overlay",
        }
    }
}

impl fmt::Display for BlendMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.word())
    }
}

impl FromStr for BlendMode {
    type Err = StudioError;

    fn from_str(word: &str) -> Result<Self, Self::Err> {
        BlendMode::ALL
            .into_iter()
            .find(|mode| mode.word() == word || mode.label() == word)
            .ok_or_else(|| StudioError::Document(format!("{word:?} is not a blend mode")))
    }
}

/// Where a layer's pixels come from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "kebab-case")]
pub enum LayerSource {
    /// A band's stretched result.
    Band {
        /// The band's name, such as "Ha" or "OIII".
        band: String,
    },
    /// The result of an earlier step: the starless image before noise
    /// reduction, the stars from star separation, a band before sharpening.
    Step {
        /// The step whose result the layer shows.
        step: Uuid,
        /// Whether the layer keeps the pixels as they were when it was made.
        /// A layer that is not frozen follows later changes to that step.
        frozen: bool,
    },
    /// No pixels of its own: a change to the layers beneath it, in its group
    /// or in the whole stack. Its step holds what it does and its settings:
    /// exposure, curves or saturation, an output stretch, Tone and color, a
    /// heal, or a processing tool that runs on the picture beneath it. The
    /// layer's visibility, opacity and mask say where and how strongly it
    /// applies, so a step's own are not used. What the Finish stage held is
    /// such layers at the top of the stack.
    Adjust { step: StepRecord },
    /// How documents written before [`Self::Adjust`] kept an adjustment.
    /// Opening one makes it an [`Self::Adjust`] layer.
    Adjustment {
        /// The adjustment's name, as a person reads it.
        operation: String,
        /// The adjustment's settings.
        settings: serde_json::Value,
    },
    /// No pixels of its own: the layers beneath it that name it as their
    /// group, blended together on their own first. The group's opacity,
    /// blend, mask and own steps then apply to that result as they would to
    /// one layer.
    Group,
    /// An image file: a picture retouched in another editor, or any TIFF,
    /// PNG, FITS or XISF file of the picture's size or of its crop's. The
    /// file's samples are read as display values in the working space.
    File {
        /// The file the layer shows.
        file: LayerFile,
    },
}

/// The file a file layer shows.
///
/// The picture keeps its own copy of the file, named by the SHA-256 of its
/// content, in the folder beside the document (`Iris.json` has
/// `Iris.files`), so the picture does not depend on where the file was.
/// While the file the copy was made from is still there, the layer follows
/// it: when that file changes, Studio copies it again and the layer shows
/// the new content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerFile {
    /// The file's name with its extension, as a person reads it. The
    /// extension says how the file is read.
    pub name: String,
    /// The content the layer shows: its size and SHA-256, and the
    /// modification time of the followed file when it was copied.
    pub stamp: FileStamp,
    /// The file the layer follows: where it was added from, or where
    /// Studio wrote it for an editor. `None` when the picture has only its
    /// own copy, as on another computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follows: Option<PathBuf>,
    /// For a file smaller than the picture: where its first pixel is in
    /// the picture, as x and y. A file that is the picture's crop, such
    /// as an export, is placed at the crop's corner, and keeps that place
    /// when the crop changes later. `None` is a file of the picture's
    /// whole frame, or one not placed yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<[u32; 2]>,
}

impl LayerFile {
    /// The name of the picture's own copy in its files folder: the
    /// content's SHA-256 with the file's extension in lowercase.
    pub fn stored_name(&self) -> String {
        stored_file_name(&self.stamp.sha256, &self.name)
    }
}

/// The name a file with the content hash `sha256` is kept under in a
/// picture's files folder, with the extension of `name` in lowercase.
pub fn stored_file_name(sha256: &str, name: &str) -> String {
    let extension = Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| {
            !extension.is_empty()
                && extension
                    .chars()
                    .all(|letter| letter.is_ascii_alphanumeric())
        });
    match extension {
        Some(extension) => format!("{sha256}.{}", extension.to_ascii_lowercase()),
        None => sha256.to_string(),
    }
}

/// The folder beside a document that holds the files its file layers
/// show: `Iris.json` has `Iris.files`.
pub fn layer_files_folder(document: &Path) -> PathBuf {
    document.with_extension("files")
}

impl LayerSource {
    /// Whether a layer with this source shows pixels of its own: a band,
    /// a step's result or a file, and not an adjustment or a group.
    pub fn shows_pixels(&self) -> bool {
        matches!(
            self,
            LayerSource::Band { .. } | LayerSource::Step { .. } | LayerSource::File { .. }
        )
    }

    /// The file a file layer shows.
    pub fn file(&self) -> Option<&LayerFile> {
        match self {
            LayerSource::File { file } => Some(file),
            _ => None,
        }
    }

    /// Whether the layer adjusts what is beneath it.
    pub fn is_adjustment(&self) -> bool {
        matches!(
            self,
            LayerSource::Adjust { .. } | LayerSource::Adjustment { .. }
        )
    }

    /// An adjustment layer's step.
    pub fn adjustment_step(&self) -> Option<&StepRecord> {
        match self {
            LayerSource::Adjust { step } => Some(step),
            _ => None,
        }
    }

    fn adjustment_step_mut(&mut self) -> Option<&mut StepRecord> {
        match self {
            LayerSource::Adjust { step } => Some(step),
            _ => None,
        }
    }
}

/// An id made from `from`, the same each time a document is opened: for a
/// layer made from a step, or a step made from a layer, as documents are
/// brought up to date.
fn derived_id(from: Uuid, salt: u8) -> Uuid {
    let mut bytes = *from.as_bytes();
    bytes[13] ^= salt;
    bytes[14] ^= 0x5a;
    Uuid::from_bytes(bytes)
}

/// How deep groups nest: a layer inside this many groups at most. Seiza's
/// compositor draws one deeper, which PSF Studio uses for a group of its
/// own around a layer whose tool is mixed with it.
pub const MAX_GROUP_DEPTH: usize = 4;

/// One layer of the Combine stage: a source with its own color, mask and
/// adjustments, combined with the layers beneath it.
///
/// A layer's steps and mask apply to that layer alone. This is where very
/// specific editing happens: one band's highlights, the stars only, one
/// region of one layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerRecord {
    /// The layer's identity.
    pub id: Uuid,
    /// The layer's name, as a person reads it.
    pub name: String,
    /// Where the layer's pixels come from.
    pub source: LayerSource,
    /// Whether the layer is shown.
    pub visible: bool,
    /// How strongly the layer applies, from 0 to 1.
    pub opacity: f32,
    /// How the layer combines with the layers beneath it.
    pub blend: BlendMode,
    /// The color a mono layer is given, in the working space: Rec. 2020's
    /// primaries, multiplying the layer's stretched samples. `None` keeps
    /// the source's own color.
    pub color: Option<[f32; 3]>,
    /// Adjustments to this layer alone, in order.
    pub steps: Vec<StepRecord>,
    /// Where this layer shows. `None` is everywhere.
    pub mask: Option<MaskRecord>,
    /// A painted mask that limits a layer behind a shared mask as well:
    /// where the shared mask follows the inputs, this is painted by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub painted_too: Option<super::PaintedMask>,
    /// The group the layer is a member of. A group's members, groups among
    /// them, are directly beneath it in the stack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Uuid>,
    /// For a group: whether its layers pass through, each blending straight
    /// onto the layers beneath rather than together first. The group's
    /// opacity and masks still limit each of them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pass_through: bool,
    /// Whether the layer is clipped to the layer beneath it: it shows only
    /// inside that layer's mask, and not at all while that layer is hidden.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clipped: bool,
    /// For a layer that shows an input, or a group of such layers: whether
    /// the layer shows each input as it is before the input's Stretch
    /// steps, while the layer or the group has an Output stretch of its
    /// own that is on. That stretch is then the only one the layer is
    /// drawn with, so one input can be stretched two ways and the two
    /// joined under a mask. The input's steps after its stretch do not
    /// apply to the layer either. Off, or with no stretch of its own, the
    /// layer shows the input after its Stretch steps.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub before_stretch: bool,
    /// The palette slot the layer fills, when a palette made it. A palette
    /// replaces only such layers, so one a person added beside them stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,
    /// For a group: the palette its layers were made from, if any, and the
    /// input each of its slots shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<PaletteUse>,
    /// How much the stars a layer shows are made smaller, from 0 to 1: each
    /// star blended toward a one-pixel erosion of itself. On a group, the
    /// stars of its layers are reduced together, so their colors keep. A
    /// layer's own amount, when above 0, is used in place of its group's.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub star_reduction: f32,
    /// How strongly a layer that shows the stars of one input draws each
    /// star in the color the Gaia catalog measured for it, from 0 to
    /// [`STAR_CATALOG_COLOR_MOST`]. At 0 the stars keep the layer's color.
    /// At 1 each star is multiplied by the color a camera with red, green
    /// and blue filters, calibrated to draw a star like the Sun white,
    /// records of a star of its Gaia BP − RP. Above 1 the colors are
    /// stronger. The stars of one input have one channel and so no color
    /// of their own: stars taken from an H-alpha stack, for example.
    ///
    /// The colors need the plate solve the picture's sources folder keeps
    /// and the Gaia photometry catalog. A star the catalog does not list,
    /// one fainter than its limit, takes the typical color of the stars it
    /// does list.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub star_catalog_color: f32,
    /// What [`LayerRecord::star_catalog_color`] changes: each star's hue
    /// alone, or its brightness too.
    #[serde(default, skip_serializing_if = "StarCatalogChange::is_hue")]
    pub star_catalog_change: StarCatalogChange,
}

/// The most [`LayerRecord::star_catalog_color`] goes to.
pub const STAR_CATALOG_COLOR_MOST: f32 = 2.0;

/// What a layer's Catalog color changes about each star.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StarCatalogChange {
    /// The hue alone: a star keeps its brightness, and its brightest
    /// channel rises above its value.
    #[default]
    Hue,
    /// The hue and the brightness: a star keeps its brightest channel and
    /// loses some of the others' light, so a red or blue star is darker
    /// than a white one.
    HueAndBrightness,
}

impl StarCatalogChange {
    fn is_hue(&self) -> bool {
        *self == Self::Hue
    }

    /// The choice's label, as the inspector shows it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Hue => "Hue",
            Self::HueAndBrightness => "Hue and brightness",
        }
    }
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

impl LayerRecord {
    /// A new visible layer at full opacity with the normal blend.
    pub fn new(name: &str, source: LayerSource) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.to_string(),
            source,
            visible: true,
            opacity: 1.0,
            blend: BlendMode::Normal,
            color: None,
            steps: Vec::new(),
            mask: None,
            painted_too: None,
            group: None,
            pass_through: false,
            before_stretch: false,
            clipped: false,
            slot: None,
            palette: None,
            star_reduction: 0.0,
            star_catalog_color: 0.0,
            star_catalog_change: StarCatalogChange::Hue,
        }
    }
}

/// One stage: its steps in order, and the junction at its end.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stage {
    /// Which stage this is.
    pub kind: StageKind,
    /// The stage's steps, in the order they are applied.
    pub steps: Vec<StepRecord>,
    /// The Combine stage's layers, bottom first. Empty in every other stage.
    #[serde(default)]
    pub layers: Vec<LayerRecord>,
    /// The end of the stage, where its result may be replaced by an edited
    /// file.
    #[serde(default)]
    pub junction: Junction,
}

/// Whether reading a document changed it from what its file holds
/// ([`Document::upgraded`]). It says how the document was read, not what it
/// holds, so two documents are equal whatever each one's is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Upgraded(pub bool);

impl PartialEq for Upgraded {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// A processing attempt: six stages in a fixed order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    /// The format version the document was written with.
    pub version: u32,
    /// Whether reading the document changed it from what its file holds:
    /// a step of an older build took the form this build writes
    /// ([`Self::from_json`]). PSF Studio saves such a document as soon as
    /// it opens, so the file is upgraded without an edit. Not saved.
    #[serde(skip)]
    pub upgraded: Upgraded,
    /// The document's name.
    pub name: String,
    stages: Vec<Stage>,
    /// The masks layers share, in the order they were made.
    #[serde(default)]
    masks: Vec<SharedMask>,
    /// The palette the layers were made from, if any.
    #[serde(default)]
    pub palette: Option<PaletteUse>,
    /// The recipe the layers were made from last, by its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<String>,
    /// The number of the set of stacks made on a comet, when the picture
    /// has one: its inputs are numbered with it, such as `red.2`. The
    /// set is placed by the first set's stacks, made on the stars from the
    /// same frames, and the comet recipe shows it under their stars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comet_set: Option<u32>,
    /// The names a person gave the picture's stacks, by input, such as
    /// "R comet" for `red.2`. A stack with no name here reads as
    /// [`super::input_label`] names it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    input_names: BTreeMap<String, String>,
    /// What tells each of a channel's several stacks from the others, by
    /// input: "300 s" for `ha.2` and "60 s" for `ha`, when the two were
    /// stacked from frames of those exposure lengths
    /// ([`Self::set_stack_notes`]). A stack with a note reads as its
    /// channel and the note, "Ha 300 s", where it would read by its
    /// number, "Ha 2".
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    stack_notes: BTreeMap<String, String>,
    /// What part of the image the picture keeps.
    #[serde(default, skip_serializing_if = "CropRecord::is_automatic")]
    pub crop: CropRecord,
    /// How far above SDR white the picture reaches, in stops, when it is
    /// HDR: every stage of it, from the stretches on, may be brighter than
    /// white up to there. `None` is an SDR picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headroom: Option<f32>,
    /// In an HDR picture, where each stretch's continuation into the
    /// headroom starts, as the stretch's output, from 0.3 to 0.95. A lower
    /// knee gives the bright core more of the headroom, and more contrast
    /// there. `None` is three quarters. An HDR layered stretch keeps its
    /// own knee.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr_knee: Option<f32>,
    /// What the finished picture does with values above its peak, SDR
    /// white or the top of the headroom. `None` clips each channel there.
    /// A number is the knee of a roll-off, as a share of the peak: values
    /// above it are brought under the peak with each pixel's color kept,
    /// after every layer and step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roll_off: Option<f32>,
    /// The color space every exported file of the picture is written in, by
    /// PSF Studio and by PSF Guard's server alike. `None` is Display P3. An
    /// HDR AVIF is tagged Rec. 2020 with the PQ curve, with every color
    /// brought inside this space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_space: Option<seiza_compose::space::OutputSpace>,
    /// How a color outside [`Self::output_space`] is brought inside it in
    /// an exported file. `None` is relative colorimetric.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_intent: Option<seiza_compose::space::Intent>,
    /// The nebulae and dust clouds found nearer or farther than the
    /// picture's main nebula, each with its distance. `None` until they
    /// are looked for. They change no pixel: a mask made from one does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<super::depth::DepthPlanes>,
    /// The picture's fly-through video: the camera's stops and how the
    /// video is drawn. `None` until a person opens the video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<super::video::ParallaxVideo>,
    /// The picture's steps video: the key frames that show the picture
    /// up to each step of its processing. `None` until a person changes
    /// the video planned from the picture's steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps_video: Option<super::steps_video::StepsVideo>,
}

/// What part of the image a picture keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CropRecord {
    /// The largest rectangle every input covers, which the store records
    /// when it is prepared. The empty edges registration leaves are cut.
    #[default]
    Automatic,
    /// The whole image, empty edges included.
    Whole,
    /// The smallest rectangle that holds every pixel all inputs cover,
    /// which the store records when it is prepared. The rows and columns
    /// with no such pixel are cut. An edge that is not straight stays, so
    /// the picture keeps pixels that some input does not reach.
    Trimmed,
    /// A rectangle a person set with the Crop tool, in document pixels.
    ///
    /// `x` and `y` are the rectangle's top-left corner before the picture
    /// is turned. They can be negative for a rotated crop, whose rectangle
    /// is inside the picture only once it is turned.
    Region {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        /// How far the picture is turned under the rectangle, in degrees
        /// clockwise as the canvas shows it. The rectangle keeps its
        /// centre and its size, so the cropped picture is `width` by
        /// `height` at any angle, and the part of the document it shows is
        /// the rectangle turned the other way about its centre. A document
        /// saved before the crop could be rotated has no angle, which is 0.
        #[serde(default, skip_serializing_if = "is_no_angle")]
        angle: f32,
    },
}

/// Whether a crop's angle is 0, which a document does not write.
fn is_no_angle(angle: &f32) -> bool {
    *angle == 0.0
}

impl CropRecord {
    /// How many quarter turns clockwise the picture is turned by: 0 for an
    /// upright picture, and for a crop rotated by any other angle.
    pub fn quarter_turns(&self) -> i32 {
        match *self {
            CropRecord::Region { angle, .. } if angle % 90.0 == 0.0 => {
                ((angle / 90.0) as i32).rem_euclid(4)
            }
            _ => 0,
        }
    }

    pub fn is_automatic(&self) -> bool {
        *self == CropRecord::Automatic
    }

    /// The rectangle a person drew from one corner to another, inside an
    /// image of `size`. `None` when it is less than 8 pixels across, too
    /// small to be meant.
    pub fn from_corners(a: [f64; 2], b: [f64; 2], size: (u32, u32)) -> Option<CropRecord> {
        let clamp = |value: f64, limit: u32| value.round().clamp(0.0, f64::from(limit)) as u32;
        let (x0, x1) = (clamp(a[0].min(b[0]), size.0), clamp(a[0].max(b[0]), size.0));
        let (y0, y1) = (clamp(a[1].min(b[1]), size.1), clamp(a[1].max(b[1]), size.1));
        (x1 - x0 >= 8 && y1 - y0 >= 8).then_some(CropRecord::Region {
            x: x0 as i32,
            y: y0 as i32,
            width: x1 - x0,
            height: y1 - y0,
            angle: 0.0,
        })
    }

    /// The crop's angle in degrees: 0 for any crop but a rotated rectangle.
    pub fn angle(&self) -> f32 {
        match self {
            CropRecord::Region { angle, .. } => *angle,
            CropRecord::Automatic | CropRecord::Whole | CropRecord::Trimmed => 0.0,
        }
    }
}

/// The name a picture gets when nothing better names it.
pub const UNTITLED_PICTURE: &str = "Untitled picture";

/// Whether `name` was made from a file's hash rather than chosen: 16 or more
/// hexadecimal digits, perhaps followed by " (copy)". PSF Guard stores stack
/// files under their hash, so a picture made from them without an OBJECT
/// header used to take that as its name.
pub fn is_generated_name(name: &str) -> bool {
    let mut name = name.trim();
    while let Some(rest) = name.strip_suffix(" (copy)") {
        name = rest.trim_end();
    }
    name.len() >= 16 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// A picture's name for a person: its own, or "Untitled picture" for one
/// made from a hash.
pub fn shown_name(name: &str) -> &str {
    if is_generated_name(name) || name.trim().is_empty() {
        UNTITLED_PICTURE
    } else {
        name
    }
}

impl Document {
    /// An empty document with every stage.
    pub fn new(name: &str) -> Self {
        Self {
            version: DOCUMENT_VERSION,
            upgraded: Upgraded(false),
            name: name.to_string(),
            stages: StageKind::ALL
                .into_iter()
                .map(|kind| Stage {
                    kind,
                    steps: Vec::new(),
                    layers: Vec::new(),
                    junction: Junction::default(),
                })
                .collect(),
            masks: Vec::new(),
            palette: None,
            recipe: None,
            comet_set: None,
            input_names: BTreeMap::new(),
            stack_notes: BTreeMap::new(),
            crop: CropRecord::Automatic,
            headroom: None,
            hdr_knee: None,
            roll_off: None,
            output_space: None,
            output_intent: None,
            depth: None,
            video: None,
            steps_video: None,
        }
    }

    /// The masks layers share, in the order they were made.
    pub fn masks(&self) -> &[SharedMask] {
        &self.masks
    }

    /// What a person painted over the stars measured as saturated, by
    /// input: the touch-ups of each mask of saturated stars
    /// ([`SharedMask::saturated_stars`]). Continuum subtraction reads them
    /// with the stars it measures.
    pub fn saturated_star_touch_ups(&self) -> BTreeMap<String, Vec<Stroke>> {
        self.masks
            .iter()
            .filter_map(|mask| {
                let of = mask.saturated_stars.as_ref()?;
                (!mask.touch_ups.is_empty()).then(|| (of.input.clone(), mask.touch_ups.clone()))
            })
            .collect()
    }

    /// Shows the stars a run measured as saturated, by input, each input's
    /// as its mask of saturated stars: a new mask for an input with none,
    /// unless the run found none in it, and new stars for one that has
    /// one, which keeps its touch-ups. Returns whether anything changed.
    pub fn show_saturated_stars(&mut self, measured: &BTreeMap<String, Vec<Stroke>>) -> bool {
        let mut changed = false;
        for (input, stars) in measured {
            let known = self.masks.iter_mut().find(|mask| {
                mask.saturated_stars
                    .as_ref()
                    .is_some_and(|of| &of.input == input)
            });
            match known {
                Some(mask) => {
                    let of = mask.saturated_stars.as_mut().expect("found by it");
                    if &of.stars != stars {
                        of.stars = stars.clone();
                        changed = true;
                    }
                }
                None if stars.is_empty() => {}
                None => {
                    let mut mask = SharedMask::of_saturated_stars(input, stars.clone());
                    mask.name = format!("Saturated stars of {}", self.input_label(input));
                    self.masks.push(mask);
                    changed = true;
                }
            }
        }
        changed
    }

    /// One shared mask.
    pub fn mask(&self, id: Uuid) -> Option<&SharedMask> {
        self.masks.iter().find(|mask| mask.id == id)
    }

    /// The brightest value the picture's stages hold after their
    /// stretches: 1, SDR white, or for an HDR picture the value its
    /// headroom reaches, in the extended sRGB encoding a stretched picture
    /// is in.
    pub fn peak(&self) -> f32 {
        self.headroom.map_or(1.0, |stops| {
            seiza_stretch::extended_srgb_encode(stops.max(0.0).exp2())
        })
    }

    /// One shared mask, to change it.
    pub fn mask_mut(&mut self, id: Uuid) -> Option<&mut SharedMask> {
        self.masks.iter_mut().find(|mask| mask.id == id)
    }

    /// Writes the shared mask `id` as pixel math: `source`, an expression
    /// of the document's inputs by name, in any case. The mask then reads
    /// the inputs the expression names. Refused, with what is wrong, when
    /// the expression does not read, names something that is not an input,
    /// or names more than [`SharedMask::MAX_INPUTS`].
    pub fn set_mask_expression(&mut self, id: Uuid, source: &str) -> Result<(), String> {
        let expression = seiza_compose::pixel_math::Expression::parse(source)
            .map_err(|error| error.to_string())?;
        let channels = self.channels();
        // A name is an input's role name, or the label a person reads for
        // it: `Ha stars` has a space, so its role name `ha@stars` is the
        // one to write.
        let inputs: Vec<String> = expression.inputs().to_vec();
        for input in &inputs {
            if !channels.contains(input) {
                let known: Vec<&str> = channels.iter().map(String::as_str).collect();
                return Err(format!(
                    "There is no input `{input}`. The inputs are {}.",
                    known.join(", ")
                ));
            }
        }
        if inputs.len() > SharedMask::MAX_INPUTS {
            return Err(format!(
                "A mask reads {} inputs at most, and this names {}.",
                SharedMask::MAX_INPUTS,
                inputs.len()
            ));
        }
        let Some(mask) = self.mask_mut(id) else {
            return Err("The picture has no such mask.".to_string());
        };
        // A name made from the inputs, or from a range of color, follows
        // the inputs.
        let named_for_color = mask
            .by_color
            .as_ref()
            .is_some_and(|range| range.name() == mask.name);
        if named_for_color || mask.name == SharedMask::name_for(&mask.inputs) {
            mask.name = SharedMask::name_for(&inputs);
        }
        mask.expression = Some(source.trim().to_string());
        mask.inputs = inputs;
        mask.by_color = None;
        // A mask a person changed is theirs: a palette no longer remakes it.
        mask.slots.clear();
        Ok(())
    }

    /// The range of color a mask by color starts with in this document:
    /// its red, green and blue inputs when it has them; otherwise its
    /// SII, Ha and OIII, as the SHO palette colors them; otherwise Ha
    /// as red and OIII as green and blue; otherwise its first three
    /// inputs. None for a document with fewer than two inputs, which has
    /// no color to select.
    pub fn starting_color_range(&self) -> Option<ColorRange> {
        let channels = self.channels();
        let all = |names: [&str; 3]| {
            names
                .iter()
                .all(|name| channels.iter().any(|channel| channel == name))
                .then(|| names.map(str::to_string))
        };
        let inputs = all(["red", "green", "blue"])
            .or_else(|| all(["sii", "ha", "oiii"]))
            .or_else(|| all(["ha", "oiii", "oiii"]))
            .or_else(|| match channels.as_slice() {
                [first, second] => Some([first.clone(), second.clone(), second.clone()]),
                [first, second, third, ..] => Some([first.clone(), second.clone(), third.clone()]),
                _ => None,
            })?;
        Some(ColorRange::of(inputs))
    }

    /// Makes the shared mask `id` a mask by color: it selects `range`,
    /// and its pixel math is written from the range. Refused, with what
    /// is wrong, when the range names something that is not an input.
    pub fn set_mask_color(&mut self, id: Uuid, range: ColorRange) -> Result<(), String> {
        let range = range.within_limits();
        let named = self.mask(id).is_some_and(|mask| {
            mask.name == SharedMask::name_for(&mask.inputs)
                || mask
                    .by_color
                    .as_ref()
                    .is_some_and(|range| range.name() == mask.name)
        });
        self.set_mask_expression(id, &range.pixel_math())?;
        let mask = self.mask_mut(id).expect("the mask was just written");
        if named || mask.name == SharedMask::name_for(&mask.inputs) {
            mask.name = range.name();
        }
        mask.by_color = Some(range);
        Ok(())
    }

    /// Writes an expression of the Pixel math step `step`: `channel` is
    /// `rgb`, the one expression for all three channels, or `red`, `green`
    /// or `blue`. `source` is an expression of `r`, `g` and `b`, the
    /// picture beneath the step, of `t`, the channel being worked out, and
    /// of the document's inputs by name. Refused, with what is wrong, when
    /// the expression does not read, names something that is none of
    /// those, or the expressions the step runs would name more than
    /// [`SharedMask::MAX_INPUTS`] inputs.
    pub fn set_pixel_math(
        &mut self,
        step: Uuid,
        channel: &str,
        source: &str,
    ) -> Result<(), String> {
        if channel != PIXEL_MATH_RGB && !PIXEL_MATH_CHANNELS.contains(&channel) {
            return Err(format!("A picture has no channel `{channel}`."));
        }
        seiza_compose::pixel_math::Expression::parse(source).map_err(|error| error.to_string())?;
        let mut settings = self.pixel_math_settings(step)?;
        settings[channel] = source.trim().into();
        self.check_pixel_math(&settings)?;
        self.set_step_settings(step, settings);
        Ok(())
    }

    /// Chooses whether the Pixel math step `step` has an expression for
    /// each channel (`split`) or one for all three. Each keeps what was
    /// written in it. Refused as [`Self::set_pixel_math`] refuses when the
    /// expressions the step would then run cannot be.
    pub fn set_pixel_math_split(&mut self, step: Uuid, split: bool) -> Result<(), String> {
        let mut settings = self.pixel_math_settings(step)?;
        settings["mode"] = if split { "split" } else { "rgb" }.into();
        self.check_pixel_math(&settings)?;
        self.set_step_settings(step, settings);
        Ok(())
    }

    /// The canned Pixel math steps this document's inputs can fill: those
    /// of [`PIXEL_MATH_TEMPLATES`] whose inputs it has.
    pub fn pixel_math_templates(&self) -> Vec<&'static PixelMathTemplate> {
        let channels = self.channels();
        PIXEL_MATH_TEMPLATES
            .iter()
            .filter(|template| {
                template
                    .needs
                    .iter()
                    .all(|input| channels.iter().any(|channel| channel == input))
            })
            .collect()
    }

    /// Writes the template `name` into the Pixel math step `step`: its
    /// expressions, as one for all three channels or one for each. What
    /// the step's other expressions hold is kept. Refused when there is no
    /// such template or the document lacks an input it names.
    pub fn use_pixel_math_template(&mut self, step: Uuid, name: &str) -> Result<(), String> {
        let Some(template) = PIXEL_MATH_TEMPLATES
            .iter()
            .find(|template| template.name == name)
        else {
            return Err(format!("There is no pixel math template `{name}`."));
        };
        let mut settings = self.pixel_math_settings(step)?;
        match template.expressions {
            TemplateExpressions::Rgb(expression) => {
                settings["mode"] = "rgb".into();
                settings[PIXEL_MATH_RGB] = expression.into();
            }
            TemplateExpressions::Split(expressions) => {
                settings["mode"] = "split".into();
                for (channel, expression) in PIXEL_MATH_CHANNELS.iter().zip(expressions) {
                    settings[*channel] = expression.into();
                }
            }
        }
        self.check_pixel_math(&settings)?;
        self.set_step_settings(step, settings);
        Ok(())
    }

    /// Chooses what the Pixel math step `step` does with a result that
    /// leaves the picture's range, 0 to its peak: rescales it into the
    /// range, in proportion, from its lowest and highest value over the
    /// whole picture, or leaves it as computed.
    pub fn set_pixel_math_rescale(&mut self, step: Uuid, rescale: bool) -> Result<(), String> {
        let mut settings = self.pixel_math_settings(step)?;
        settings["result"] = if rescale { "rescale" } else { "computed" }.into();
        self.set_step_settings(step, settings);
        Ok(())
    }

    /// The settings of the Pixel math step `step`, with its mode written
    /// out and every expression it does not hold filled in.
    fn pixel_math_settings(&self, step: Uuid) -> Result<serde_json::Value, String> {
        let Some((_, record)) = self.step(step) else {
            return Err("The picture has no such step.".to_string());
        };
        match &record.kind {
            StepKind::Operation {
                operation,
                settings,
                ..
            } if operation == super::step_operations::PIXEL_MATH => {
                let mut filled = super::filled_settings(operation, settings);
                filled["mode"] = if pixel_math_is_split(settings) {
                    "split"
                } else {
                    "rgb"
                }
                .into();
                Ok(filled)
            }
            _ => Err("That step is not pixel math.".to_string()),
        }
    }

    /// Whether the expressions a Pixel math step with `settings` runs name
    /// only the picture beneath and inputs of the document, and no more
    /// inputs than a step reads.
    pub(super) fn check_pixel_math(&self, settings: &serde_json::Value) -> Result<(), String> {
        use seiza_compose::pixel_math::{Expression, BENEATH, LUMINANCE, THIS_CHANNEL};
        let channels = self.channels();
        let mut named: Vec<String> = Vec::new();
        for written in pixel_math_expressions(settings) {
            let expression = Expression::parse(&written).map_err(|error| error.to_string())?;
            for name in expression.inputs() {
                if BENEATH.contains(&name.as_str())
                    || name == THIS_CHANNEL
                    || name == LUMINANCE
                    || named.contains(name)
                {
                    continue;
                }
                if !channels.contains(name) {
                    let known: Vec<&str> = channels.iter().map(String::as_str).collect();
                    return Err(format!(
                        "There is no input `{name}`. Enter r, g or b for the picture beneath, t for the current channel, l for the luminance beneath, or one of the inputs: {}.",
                        known.join(", ")
                    ));
                }
                named.push(name.clone());
            }
        }
        if named.len() > SharedMask::MAX_INPUTS {
            return Err(format!(
                "A pixel math step reads {} inputs at most, and its expressions name {}.",
                SharedMask::MAX_INPUTS,
                named.len()
            ));
        }
        Ok(())
    }

    /// Adds a shared mask and returns its id.
    pub fn add_mask(&mut self, mask: SharedMask) -> Uuid {
        let id = mask.id;
        self.masks.push(mask);
        id
    }

    /// The layers that use a shared mask, or its inverse.
    pub fn layers_using_mask(&self, id: Uuid) -> impl Iterator<Item = &LayerRecord> {
        let uses = move |record: &Option<MaskRecord>| matches!(record, Some(MaskRecord::Shared { mask, .. }) if *mask == id);
        // A layer uses the mask itself, or through one of its own steps.
        self.layers().iter().filter(move |layer| {
            uses(&layer.mask) || layer.steps.iter().any(|step| uses(&step.mask))
        })
    }

    /// Whether anything uses a shared mask: a layer, a layer's own step, or
    /// a step of a stage.
    pub fn mask_in_use(&self, id: Uuid) -> bool {
        let uses = |record: &Option<MaskRecord>| matches!(record, Some(MaskRecord::Shared { mask, .. }) if *mask == id);
        self.layers_using_mask(id).next().is_some()
            || self
                .stages
                .iter()
                .flat_map(|stage| &stage.steps)
                .any(|step| uses(&step.mask))
    }

    /// Takes a shared mask out of the document. The layers that used it
    /// then show everywhere, or where a mask painted on them as well shows.
    pub fn remove_mask(&mut self, id: Uuid) -> Option<SharedMask> {
        let at = self.masks.iter().position(|mask| mask.id == id)?;
        let clear = |record: &mut Option<MaskRecord>| {
            if matches!(record, Some(MaskRecord::Shared { mask, .. }) if *mask == id) {
                *record = None;
            }
        };
        for stage in &mut self.stages {
            for step in &mut stage.steps {
                clear(&mut step.mask);
            }
            for layer in &mut stage.layers {
                // A painted mask kept behind the shared one becomes the
                // layer's mask, as it does when the layer leaves the mask.
                if matches!(&layer.mask, Some(MaskRecord::Shared { mask, .. }) if *mask == id) {
                    layer.mask = layer.painted_too.take().map(MaskRecord::Painted);
                }
                for step in &mut layer.steps {
                    clear(&mut step.mask);
                }
            }
        }
        Some(self.masks.remove(at))
    }

    /// Adds a stroke to a shared mask's touch-ups. Returns whether the
    /// document has the mask.
    pub fn touch_up_mask(&mut self, id: Uuid, stroke: Stroke) -> bool {
        self.mask_mut(id)
            .map(|mask| mask.touch_ups.push(stroke))
            .is_some()
    }

    /// The stages, in order.
    pub fn stages(&self) -> &[Stage] {
        &self.stages
    }

    /// One stage.
    pub fn stage(&self, kind: StageKind) -> &Stage {
        &self.stages[kind as usize]
    }

    /// Adds the input `name`, a further stack of a channel the document
    /// has the first stack of, such as `ha.2`, with the steps the first
    /// stack has, so it starts out prepared and stretched as the first is:
    ///
    /// - a copy of each step that is the first stack's own;
    /// - for the first input of its set in a group, a copy of each step
    ///   for the first set's group, or for what a tool made from that
    ///   group, for its own set's: the star removal on `rgb` is copied for
    ///   `rgb.2`, and the Star stretch on `rgb@stars` for `rgb.2@stars`.
    ///
    /// The copies are the input's and its set's from then on, so short
    /// exposures can be stretched another way than long ones. The input
    /// gets no layer: a person adds one where the picture is to use it.
    /// Returns whether the input was added: not when the document has it,
    /// or has no first stack of its channel.
    pub fn add_numbered_input(&mut self, name: &str) -> bool {
        use super::InputName;
        let (role, number) = name.role_and_number();
        let inputs = self.channels();
        if number < 2
            || !name.is_stack()
            || inputs.iter().any(|input| input == name)
            || !inputs.iter().any(|input| input == role)
        {
            return false;
        }
        // The set's group steps are copied with the set's first input in
        // the group.
        let group = super::stack_groups().find(|(_, members)| members.contains(&role));
        let first_of_set_in_group = group.is_some_and(|(_, members)| {
            !inputs.iter().any(|input| {
                let (other, of_set) = input.role_and_number();
                input.is_stack() && of_set == number && members.contains(&other)
            })
        });
        if let (Some((group, _)), true) = (group, first_of_set_in_group) {
            for stage in &mut self.stages {
                let steps = &mut stage.steps;
                let mut at = 0;
                while at < steps.len() {
                    let of_group = steps[at].band.as_deref().and_then(|band| {
                        (band.role_and_number() == (group, 1)).then(|| {
                            let rest = &band[band.stack().len()..];
                            format!("{}{rest}", super::numbered(group, number))
                        })
                    });
                    if let Some(band) = of_group {
                        let mut copy = steps[at].clone();
                        copy.id = Uuid::new_v4();
                        copy.band = Some(band);
                        steps.insert(at + 1, copy);
                        at += 1;
                    }
                    at += 1;
                }
            }
        }
        for kind in [StageKind::Sources, StageKind::Linear, StageKind::Stretch] {
            let steps = &mut self.stages[kind as usize].steps;
            // After the first stack's steps, and after those of the
            // stacks numbered before this one.
            let mut at = 0;
            while at < steps.len() {
                if steps[at].band.as_deref() == Some(role) {
                    let mut copy = steps[at].clone();
                    copy.id = Uuid::new_v4();
                    copy.band = Some(name.to_string());
                    let mut after = at + 1;
                    while steps.get(after).is_some_and(|next| {
                        next.band
                            .as_deref()
                            .is_some_and(|band| band.is_stack() && band.role() == role)
                            && next.kind == copy.kind
                    }) {
                        after += 1;
                    }
                    steps.insert(after, copy);
                    at = after;
                }
                at += 1;
            }
        }
        true
    }

    /// The document as set `number` of the picture's stacks is prepared
    /// from it: the steps for that set, by the plain names its stacks go
    /// by while it is prepared ([`super::band_in_set`]). `own` are the
    /// roles whose stack in the set is the set's own. The layers are left
    /// as they are; preparing a store does not read them by input.
    pub fn for_stack_set(&self, number: u32, own: &[&str]) -> Document {
        let mut set = self.clone();
        for stage in &mut set.stages {
            stage.steps.retain_mut(|step| {
                let Some(band) = step.band.as_deref() else {
                    return true;
                };
                match super::band_in_set(band, number, own) {
                    Some(band) => {
                        step.band = Some(band);
                        true
                    }
                    None => false,
                }
            });
        }
        // A mask of saturated stars is the set's under the name the set
        // reads its stack by, and no set's when the stack is not in it.
        for mask in &mut set.masks {
            let Some(of) = mask.saturated_stars.as_mut() else {
                continue;
            };
            match super::band_in_set(&of.input, number, own) {
                Some(input) => of.input = input,
                None => mask.saturated_stars = None,
            }
        }
        set
    }

    /// One stage's junction, to record an export or an edit.
    pub fn junction_mut(&mut self, kind: StageKind) -> &mut Junction {
        &mut self.stages[kind as usize].junction
    }

    /// Puts a step into a stage at `index`, or at the end when `index` is
    /// past it.
    ///
    /// Refuses a step that does not work on the stage's samples, a manual
    /// edit in a stage that does not take them, and a mask on a step in such
    /// a stage.
    pub fn insert_step(
        &mut self,
        stage: StageKind,
        index: usize,
        step: StepRecord,
    ) -> Result<(), StudioError> {
        // A step on the picture is a layer. The Finish stage is read from
        // documents an earlier build wrote, whose steps become layers as
        // the document opens, and takes no step.
        if stage == StageKind::Finish {
            return Err(StudioError::Document(
                "a step on the picture is a layer: add it with add_picture_step".to_string(),
            ));
        }
        // An input's steps in the Stretch stage follow its stretch, so one
        // that works on display values belongs there too: an adjustment of
        // one input, of a group's inputs, or of every input, drawn after
        // each one's stretch.
        let input_display_step =
            stage == StageKind::Stretch && step.kind.accepts() == Accepts::Display;
        if !input_display_step {
            step.kind
                .accepts()
                .check(step.kind.name(), stage.works_on())?;
        }
        let manual =
            step.kind.is_manual_edit() || matches!(step.mask, Some(MaskRecord::Painted(_)));
        if manual && !stage.allows_manual_edits() {
            return Err(StudioError::Document(format!(
                "manual edits are not allowed in the {stage} stage"
            )));
        }
        let steps = &mut self.stages[stage as usize].steps;
        steps.insert(index.min(steps.len()), step);
        Ok(())
    }

    /// Moves a step to `index` in its own stage, counted among the stage's
    /// other steps; past the end puts it last. Returns whether the step was
    /// found in a stage. A layer's own steps are not moved.
    pub fn move_step(&mut self, id: Uuid, index: usize) -> bool {
        for stage in &mut self.stages {
            if let Some(at) = stage.steps.iter().position(|step| step.id == id) {
                let step = stage.steps.remove(at);
                let index = index.min(stage.steps.len());
                stage.steps.insert(index, step);
                return true;
            }
        }
        false
    }

    /// An input's name as a person reads it: the name a person gave its
    /// stack ([`Self::rename_input`]), else the name the picture gives it
    /// ([`Self::automatic_input_label`]), such as "R comet" for the comet
    /// set's red or "Ha 300 s" for a second H-alpha stack of 300 s frames.
    /// The stars, a part kept apart from them, or the line a tool took out
    /// of a stack read with the stack's name: "R comet stars", "Ha halos".
    pub fn input_label(&self, input: &str) -> String {
        use super::InputName;
        if let Some((stack, made)) = input.made().filter(|(_, made)| made.is_taken_out()) {
            return format!("{} {}", self.input_label(stack), made.word());
        }
        if let Some(stack) = input.line_of() {
            return format!("{} line", self.input_label(stack));
        }
        self.input_names
            .get(input)
            .cloned()
            .unwrap_or_else(|| self.automatic_input_label(input))
    }

    /// The name the picture gives an input no person has named. A stack
    /// with a note ([`Self::set_stack_notes`]) reads as its channel and
    /// the note: "Ha 300 s". The comet set's stacks are named for the
    /// comet, and any other input reads as [`super::input_label`] names
    /// it: "Ha", "Ha 2".
    pub fn automatic_input_label(&self, input: &str) -> String {
        use super::InputName;
        let (role, number) = input.role_and_number();
        match self.stack_notes.get(input) {
            Some(note) if input.is_stack() && self.comet_set != Some(number) => {
                format!("{} {note}", super::input_label(role, None))
            }
            _ => super::input_label(input, self.comet_set),
        }
    }

    /// What tells the stack `input` from the other stacks of its channel,
    /// such as "300 s", when the picture has a note for it.
    pub fn stack_note(&self, input: &str) -> Option<&str> {
        self.stack_notes.get(input).map(String::as_str)
    }

    /// Sets what tells each of a channel's several stacks from the others,
    /// by input, such as "300 s" for `ha.2`. A note for an input the
    /// picture does not have is left out, and so is the note of a stack
    /// that is the only one of its channel left with a note: it has no
    /// other stack to be told from. The layers that show a stack, or
    /// what was taken out of it, under the name they were given from it
    /// take the name it has now, as in [`Self::rename_input`]; a layer a
    /// person named keeps its name. Returns whether anything changed.
    pub fn set_stack_notes(&mut self, notes: BTreeMap<String, String>) -> bool {
        use super::InputName;
        let inputs = self.channels();
        let mut notes: BTreeMap<String, String> = notes
            .into_iter()
            .map(|(input, note)| (input, note.trim().to_string()))
            .filter(|(input, note)| {
                !note.is_empty() && input.is_stack() && inputs.iter().any(|have| have == input)
            })
            .collect();
        let noted_of = |notes: &BTreeMap<String, String>, role: &str| {
            let of_role = |input: &&String| input.role_and_number().0 == role;
            notes.keys().filter(of_role).count()
        };
        let alone: Vec<String> = notes
            .keys()
            .filter(|input| noted_of(&notes, input.role_and_number().0) < 2)
            .cloned()
            .collect();
        for input in alone {
            notes.remove(&input);
        }
        if notes == self.stack_notes {
            return false;
        }
        let named = self.layers_named_for_their_input(|_| true);
        self.stack_notes = notes;
        self.name_layers_for_their_input(named);
        true
    }

    /// The layers that have the name they were given from the input they
    /// show, with that input, among the layers whose input's stack
    /// `of_stack` accepts.
    fn layers_named_for_their_input(&self, of_stack: impl Fn(&str) -> bool) -> Vec<(Uuid, String)> {
        use super::InputName;
        self.layers()
            .iter()
            .filter_map(|layer| {
                let LayerSource::Band { band } = &layer.source else {
                    return None;
                };
                let color = layer.color?;
                let given = self.input_layer_name(band, color, layer.blend);
                (of_stack(band.stack()) && layer.name == given).then(|| (layer.id, band.clone()))
            })
            .collect()
    }

    /// Gives each of `named`, a layer with the input it shows, the name
    /// its input gives it now.
    fn name_layers_for_their_input(&mut self, named: Vec<(Uuid, String)>) {
        for (id, band) in named {
            let label = self.input_label(&band);
            if let Some(layer) = self.layer_mut(id)
                && let Some(color) = layer.color
            {
                layer.name = super::layer_name_of(&label, color, layer.blend);
            }
        }
    }

    /// The name of the bottom row of an input's group in the tree, as
    /// [`super::stack_label`] says it, with the stacks named as in
    /// [`Self::input_label`]: "Stars from R comet".
    pub fn input_stack_label(&self, input: &str) -> String {
        use super::InputName;
        if let Some((stack, made)) = input.made().filter(|(_, made)| made.is_taken_out()) {
            return format!("{} from {}", made.title(), self.input_label(stack));
        }
        if let Some(stack) = input.line_of() {
            return format!("Line from {}", self.input_label(stack));
        }
        "Stack".to_string()
    }

    /// The name a layer that shows `input` in `color` with `blend` gets,
    /// as [`super::layer_name`] makes it, with the input named as in
    /// [`Self::input_label`]: "R comet as red".
    pub fn input_layer_name(&self, input: &str, color: [f32; 3], blend: BlendMode) -> String {
        super::layer_name_of(&self.input_label(input), color, blend)
    }

    /// The name a person gave the stack `input`, if any.
    pub fn input_name(&self, input: &str) -> Option<&str> {
        self.input_names.get(input).map(String::as_str)
    }

    /// The stacks a person has named, each with the name they gave it.
    pub fn input_names(&self) -> impl Iterator<Item = (&str, &str)> {
        self.input_names
            .iter()
            .map(|(input, name)| (input.as_str(), name.as_str()))
    }

    /// Names the picture's stack `input`, such as "R comet" for `red.2`:
    /// every place that shows the input shows the name, and the stars or
    /// line taken out of it read with it. An empty name gives the input
    /// back the name the picture gives it
    /// ([`Self::automatic_input_label`]). The layers that show
    /// the input or what was taken out of it, under the name they were
    /// given from the input, take the new one. The input's own name in the
    /// document, such as `red.2`, stays. Returns whether `input` is one of
    /// the picture's stacks.
    pub fn rename_input(&mut self, input: &str, name: &str) -> bool {
        use super::InputName;
        if !input.is_stack() || !self.channels().iter().any(|channel| channel == input) {
            return false;
        }
        let name: String = name.chars().filter(|letter| !letter.is_control()).collect();
        let name = name.trim();
        // The layers named for the input before, with what each shows.
        let named = self.layers_named_for_their_input(|stack| stack == input);
        if name.is_empty() || name == self.automatic_input_label(input) {
            self.input_names.remove(input);
        } else {
            self.input_names.insert(input.to_string(), name.to_string());
        }
        self.name_layers_for_their_input(named);
        true
    }

    /// From before the comet set's stacks were named for the comet: a layer
    /// that still has the automatic name it was given then, such as
    /// "R 2 as red", takes the name it is given now, "R comet as red".
    fn name_comet_layers(&mut self) {
        use super::InputName;
        let Some(comet) = self.comet_set else {
            return;
        };
        let renamed: Vec<(Uuid, String)> = self
            .layers()
            .iter()
            .filter_map(|layer| {
                let LayerSource::Band { band } = &layer.source else {
                    return None;
                };
                let color = layer.color?;
                let before =
                    super::layer_name_of(&super::input_label(band, None), color, layer.blend);
                (band.role_and_number().1 == comet && layer.name == before)
                    .then(|| (layer.id, self.input_layer_name(band, color, layer.blend)))
            })
            .collect();
        for (id, name) in renamed {
            if let Some(layer) = self.layer_mut(id) {
                layer.name = name;
            }
        }
    }

    /// The Combine stage's layers, bottom first.
    pub fn layers(&self) -> &[LayerRecord] {
        &self.stages[StageKind::Combine as usize].layers
    }

    /// One layer, to change its settings. Use [`Self::insert_layer_step`]
    /// to add a step to it.
    pub fn layer_mut(&mut self, id: Uuid) -> Option<&mut LayerRecord> {
        self.stages[StageKind::Combine as usize]
            .layers
            .iter_mut()
            .find(|layer| layer.id == id)
    }

    /// Puts a layer into the Combine stage at `index`, counted from the
    /// bottom, or on top when `index` is past the last layer.
    ///
    /// Refuses an opacity outside 0 to 1, and a layer step that does not
    /// work on display samples.
    pub fn insert_layer(&mut self, index: usize, layer: LayerRecord) -> Result<(), StudioError> {
        if !(0.0..=1.0).contains(&layer.opacity) {
            return Err(StudioError::Document(format!(
                "a layer's opacity is from 0 to 1, not {}",
                layer.opacity
            )));
        }
        for step in &layer.steps {
            step.kind
                .accepts()
                .check(step.kind.name(), StageKind::Combine.works_on())?;
        }
        let layers = &mut self.stages[StageKind::Combine as usize].layers;
        layers.insert(index.min(layers.len()), layer);
        self.keep_groups_together();
        Ok(())
    }

    /// Puts a layer right above `target`, in the group `target` is in: a
    /// member's group, or for a group the group around it. With no target,
    /// or one that is gone, the layer goes on top of the stack, in no group.
    pub fn insert_layer_above(
        &mut self,
        target: Option<Uuid>,
        mut layer: LayerRecord,
    ) -> Result<(), StudioError> {
        let layers = self.layers();
        let found = target.and_then(|id| layers.iter().position(|other| other.id == id));
        let index = found.map_or(layers.len(), |at| at + 1);
        layer.group = found.and_then(|at| layers[at].group);
        self.insert_layer(index, layer)
    }

    /// Restores the rules of groups after the stack changed: a group's
    /// members, groups among them, are directly beneath it, in their order;
    /// a layer whose group is gone, or that would hold itself, is a member
    /// of none.
    fn keep_groups_together(&mut self) {
        let layers = &mut self.stages[StageKind::Combine as usize].layers;
        let groups: std::collections::HashSet<Uuid> = layers
            .iter()
            .filter(|layer| layer.source == LayerSource::Group)
            .map(|layer| layer.id)
            .collect();
        for layer in layers.iter_mut() {
            if layer.group.is_some_and(|group| !groups.contains(&group)) {
                layer.group = None;
            }
        }
        // A group inside itself, however deep, leaves its group.
        let parent: std::collections::HashMap<Uuid, Option<Uuid>> =
            layers.iter().map(|layer| (layer.id, layer.group)).collect();
        for layer in layers.iter_mut() {
            let mut at = layer.group;
            for _ in 0..parent.len() {
                match at {
                    Some(group) if group == layer.id => {
                        layer.group = None;
                        break;
                    }
                    Some(group) => at = parent.get(&group).copied().flatten(),
                    None => break,
                }
            }
        }
        // Each group's members, then the group, from the top level down,
        // siblings in the order they were in.
        let mut children: std::collections::HashMap<Option<Uuid>, Vec<usize>> =
            std::collections::HashMap::new();
        for (at, layer) in layers.iter().enumerate() {
            children.entry(layer.group).or_default().push(at);
        }
        fn emit(
            at: usize,
            layers: &[LayerRecord],
            children: &std::collections::HashMap<Option<Uuid>, Vec<usize>>,
            order: &mut Vec<usize>,
        ) {
            if layers[at].source == LayerSource::Group {
                for child in children.get(&Some(layers[at].id)).into_iter().flatten() {
                    emit(*child, layers, children, order);
                }
            }
            order.push(at);
        }
        let mut order = Vec::with_capacity(layers.len());
        for at in children.get(&None).into_iter().flatten() {
            emit(*at, layers, &children, &mut order);
        }
        let mut taken: Vec<Option<LayerRecord>> =
            std::mem::take(layers).into_iter().map(Some).collect();
        *layers = order
            .into_iter()
            .filter_map(|at| taken[at].take())
            .collect();
    }

    /// The groups a layer is in, outermost first.
    pub fn ancestors(&self, id: Uuid) -> Vec<Uuid> {
        let layers = self.layers();
        let mut chain = Vec::new();
        let mut at = layers
            .iter()
            .find(|layer| layer.id == id)
            .and_then(|layer| layer.group);
        while let Some(group) = at {
            if chain.contains(&group) || chain.len() > layers.len() {
                break;
            }
            chain.push(group);
            at = layers
                .iter()
                .find(|layer| layer.id == group)
                .and_then(|layer| layer.group);
        }
        chain.reverse();
        chain
    }

    /// How deep the deepest member of the stack sits: 0 when no layer is in
    /// a group.
    pub fn group_depth(&self) -> usize {
        self.layers()
            .iter()
            .map(|layer| self.ancestors(layer.id).len())
            .max()
            .unwrap_or(0)
    }

    /// The places a layer takes in the stack with what moves with it,
    /// bottom first: a group with every layer inside it, however deep, and
    /// any other layer alone. `None` when the document has no such layer.
    pub fn block_of(&self, id: Uuid) -> Option<std::ops::RangeInclusive<usize>> {
        let layers = self.layers();
        let at = layers.iter().position(|layer| layer.id == id)?;
        if layers[at].source != LayerSource::Group {
            return Some(at..=at);
        }
        let low = layers[..at]
            .iter()
            .rposition(|layer| !self.ancestors(layer.id).contains(&id))
            .map_or(0, |other| other + 1);
        Some(low..=at)
    }

    /// The members of a group, bottom first.
    pub fn group_members(&self, group: Uuid) -> impl Iterator<Item = &LayerRecord> {
        self.layers()
            .iter()
            .filter(move |layer| layer.group == Some(group))
    }

    /// Puts a layer, or a group with its members, into a new group of its
    /// own, right where it is, in the group it was in, and returns the new
    /// group's id. Other layers join by being moved into it. The group takes
    /// the layer's blend mode.
    ///
    /// Refuses a layer that would sit deeper than [`MAX_GROUP_DEPTH`].
    pub fn group_layer(&mut self, id: Uuid) -> Result<Uuid, StudioError> {
        let refuse = |why: &str| StudioError::Document(why.to_string());
        let before = self.stages[StageKind::Combine as usize].layers.clone();
        let layers = &mut self.stages[StageKind::Combine as usize].layers;
        let at = layers
            .iter()
            .position(|layer| layer.id == id)
            .ok_or_else(|| refuse("the layer is not in the document"))?;
        // The group blends as the layer did, so grouping one layer does not
        // change the picture.
        let mut group = LayerRecord::new("Group", LayerSource::Group);
        group.blend = layers[at].blend;
        group.group = layers[at].group;
        let group_id = group.id;
        layers[at].group = Some(group_id);
        // The layer leaves the part whose palette made it.
        layers[at].slot = None;
        layers.insert(at + 1, group);
        if self.group_depth() > MAX_GROUP_DEPTH {
            self.stages[StageKind::Combine as usize].layers = before;
            return Err(refuse(&format!("groups go {MAX_GROUP_DEPTH} deep at most")));
        }
        Ok(group_id)
    }

    /// Dissolves a group: its members stay where they are, as members of no
    /// group. The group's own mask and steps go with it. Returns whether
    /// the document had the group.
    pub fn ungroup(&mut self, group: Uuid) -> bool {
        let is_group = self
            .layers()
            .iter()
            .any(|layer| layer.id == group && layer.source == LayerSource::Group);
        if !is_group {
            return false;
        }
        // The members are no palette's from here on, and the masks the
        // group's palette made are theirs alone. They join the group it was
        // in.
        let outer = self
            .layers()
            .iter()
            .find(|layer| layer.id == group)
            .and_then(|layer| layer.group);
        for layer in &mut self.stages[StageKind::Combine as usize].layers {
            if layer.group == Some(group) {
                layer.slot = None;
                layer.group = outer;
            }
        }
        for mask in &mut self.masks {
            if mask.part == Some(group) {
                mask.part = None;
                mask.slots.clear();
            }
        }
        self.remove_layer(group).is_some()
    }

    /// Lists the layers a palette made in the palette's order from the top,
    /// as palettes now stack them. A document saved before stacks them in
    /// the palette's order from the bottom, so R, G and B read B, G, R in
    /// the layer list. Only such a run is turned over: a part's palette
    /// layers still in that order, next to each other, all added and none
    /// clipped, with no clipped layer above them. Adding is the same in any
    /// order, so the picture does not change. Returns whether a run moved.
    pub fn list_palette_layers_top_down(&mut self) -> bool {
        let parts: Vec<(Option<Uuid>, String)> = std::iter::once(None)
            .chain(
                self.layers()
                    .iter()
                    .filter(|layer| layer.source == LayerSource::Group)
                    .map(|layer| Some(layer.id)),
            )
            .filter_map(|part| Some((part, self.palette_in(part)?.name.clone())))
            .collect();
        let mut moved = false;
        for (part, name) in parts {
            let Some(palette) = super::palette::PALETTES
                .iter()
                .find(|palette| palette.name == name)
            else {
                continue;
            };
            let layers = &mut self.stages[StageKind::Combine as usize].layers;
            let members: Vec<usize> = layers
                .iter()
                .enumerate()
                .filter(|(_, layer)| layer.group == part && layer.slot.is_some())
                .map(|(at, _)| at)
                .collect();
            let (Some(&first), Some(&last)) = (members.first(), members.last()) else {
                continue;
            };
            let slots: Vec<&str> = members
                .iter()
                .filter_map(|at| layers[*at].slot.as_deref())
                .collect();
            let old_order: Vec<&str> = palette.layers.iter().map(|layer| layer.channel).collect();
            let turnable = members.len() > 1
                && last - first + 1 == members.len()
                && slots == old_order
                && members
                    .iter()
                    .all(|at| layers[*at].blend == BlendMode::Add && !layers[*at].clipped)
                && layers
                    .get(last + 1)
                    .is_none_or(|above| !above.clipped || above.group != part);
            if turnable {
                layers[first..=last].reverse();
                moved = true;
            }
        }
        moved
    }

    /// Moves a layer so that it lands under the layer that is at `position`
    /// now, counted from the bottom, as a member of `group` or of none. A
    /// group moves with its members.
    ///
    /// Returns `false`, and changes nothing, when the document has no such
    /// layer, when `group` is the layer itself or inside it, or when groups
    /// would nest deeper than [`MAX_GROUP_DEPTH`].
    pub fn place_layer(&mut self, id: Uuid, position: usize, group: Option<Uuid>) -> bool {
        let Some(block) = self.block_of(id) else {
            return false;
        };
        // A group joins a group only outside itself. A place inside itself,
        // such as among its own members, is refused: the group stays where
        // it is, in the group it was in.
        if group.is_some_and(|group| group == id || self.ancestors(group).contains(&id)) {
            return false;
        }
        // A layer joins a group no deeper than groups go.
        let joins = group.filter(|group| {
            self.layers()
                .iter()
                .any(|layer| layer.id == *group && layer.source == LayerSource::Group)
        });
        let before = self.stages[StageKind::Combine as usize].layers.clone();
        let layers = &mut self.stages[StageKind::Combine as usize].layers;
        let (low, at) = (*block.start(), *block.end());
        {
            // A layer that leaves its part is no longer one its palette
            // made: the palette of the part it joins must not replace it.
            if layers[at].group != joins {
                layers[at].slot = None;
            }
            layers[at].group = joins;
        }
        // A place inside the block that moves is where the block is.
        if !(low..=at + 1).contains(&position) {
            let block: Vec<LayerRecord> = layers.drain(low..=at).collect();
            let to = if position > at {
                position - block.len()
            } else {
                position
            };
            let to = to.min(layers.len());
            layers.splice(to..to, block);
        }
        self.keep_groups_together();
        if self.group_depth() > MAX_GROUP_DEPTH {
            self.stages[StageKind::Combine as usize].layers = before;
            return false;
        }
        true
    }

    pub fn insert_layer_step(&mut self, layer: Uuid, step: StepRecord) -> Result<(), StudioError> {
        step.kind
            .accepts()
            .check(step.kind.name(), StageKind::Combine.works_on())?;
        let layer = self
            .layer_mut(layer)
            .ok_or_else(|| StudioError::Document("the layer is not in the document".to_string()))?;
        layer.steps.push(step);
        Ok(())
    }

    /// Moves a layer one place toward the top (`up`) or the bottom, past
    /// its neighbour: a group's member past the next member of its group,
    /// and a layer or a group at the top level past the next layer or
    /// whole group there. A group moves with its members. Returns whether it
    /// moved: an end of its group or of the stack stops it.
    pub fn step_layer(&mut self, id: Uuid, up: bool) -> bool {
        let Some(own) = self.block_of(id) else {
            return false;
        };
        let layers = &self.stages[StageKind::Combine as usize].layers;
        let at = *own.end();
        let container = layers[at].group;
        // The block a layer moves as, bottom first: a group with every layer
        // inside it, any other layer alone.
        let block = |head: usize| self.block_of(layers[head].id).unwrap_or(head..=head);
        let neighbour = if up {
            // Above, the next sibling: the layer there, or the group whose
            // bottom member it is, however deep.
            let next = own.end() + 1;
            layers.get(next).and_then(|first| {
                let mut chain = self.ancestors(first.id);
                chain.push(first.id);
                let depth = container.map_or(0, |group| self.ancestors(group).len() + 1);
                // The member must be inside this layer's group.
                if container.is_some_and(|group| !chain.contains(&group)) {
                    return None;
                }
                let sibling = *chain.get(depth)?;
                let head = layers.iter().position(|layer| layer.id == sibling)?;
                Some(block(head))
            })
        } else {
            own.start()
                .checked_sub(1)
                .filter(|before| layers[*before].group == container)
                .map(block)
        };
        let Some(neighbour) = neighbour else {
            return false;
        };
        let (low, high) = if up {
            (*own.start(), *neighbour.end())
        } else {
            (*neighbour.start(), *own.end())
        };
        let moved = if up {
            own.end() - own.start() + 1
        } else {
            neighbour.end() - neighbour.start() + 1
        };
        let layers = &mut self.stages[StageKind::Combine as usize].layers;
        layers[low..=high].rotate_left(moved);
        self.keep_groups_together();
        true
    }

    /// Moves one layer to `index`, counted from the bottom. Use
    /// [`Self::place_layer`] to move a layer into or out of a group, or to
    /// move a group with its members.
    pub fn move_layer(&mut self, id: Uuid, index: usize) -> bool {
        let layers = &mut self.stages[StageKind::Combine as usize].layers;
        let Some(from) = layers.iter().position(|layer| layer.id == id) else {
            return false;
        };
        let layer = layers.remove(from);
        layers.insert(index.min(layers.len()), layer);
        self.keep_groups_together();
        true
    }

    /// Takes a layer out of the document and returns it.
    pub fn remove_layer(&mut self, id: Uuid) -> Option<LayerRecord> {
        let layers = &mut self.stages[StageKind::Combine as usize].layers;
        let index = layers.iter().position(|layer| layer.id == id)?;
        let removed = layers.remove(index);
        self.keep_groups_together();
        Some(removed)
    }

    /// A step of any stage, and the stage it is in. A step that belongs to
    /// one layer is in the Combine stage.
    pub fn step(&self, id: Uuid) -> Option<(StageKind, &StepRecord)> {
        self.stages.iter().find_map(|stage| {
            let step = stage
                .steps
                .iter()
                .chain(stage.layers.iter().flat_map(|layer| &layer.steps))
                .chain(
                    stage
                        .layers
                        .iter()
                        .filter_map(|layer| layer.source.adjustment_step()),
                )
                .find(|step| step.id == id)?;
            Some((stage.kind, step))
        })
    }

    pub(super) fn step_mut(&mut self, id: Uuid) -> Option<(StageKind, &mut StepRecord)> {
        self.stages.iter_mut().find_map(|stage| {
            let kind = stage.kind;
            let step = stage
                .steps
                .iter_mut()
                .chain(stage.layers.iter_mut().flat_map(|layer| {
                    let LayerRecord { steps, source, .. } = layer;
                    steps.iter_mut().chain(source.adjustment_step_mut())
                }))
                .find(|step| step.id == id)?;
            Some((kind, step))
        })
    }

    /// The adjustment layer whose step `step` is.
    pub fn layer_of_adjustment(&self, step: Uuid) -> Option<Uuid> {
        self.layers()
            .iter()
            .find(|layer| {
                layer
                    .source
                    .adjustment_step()
                    .is_some_and(|own| own.id == step)
            })
            .map(|layer| layer.id)
    }

    /// Adds `step` on top of every layer, as an adjustment layer of its
    /// own whose mask is the step's. A star removal also gets a layer of
    /// the stars it took out, above it. Returns the adjustment layer's id.
    pub fn add_picture_step(&mut self, mut step: StepRecord) -> Uuid {
        let stars = (step.kind.name() == super::flow::flow_operations::STAR_REMOVAL)
            .then(|| super::flow::stars_layer(step.id));
        let mask = step.mask.take();
        let mut layer = super::flow::adjustment_layer(step);
        layer.mask = mask;
        let id = layer.id;
        let layers = &mut self.stages[StageKind::Combine as usize].layers;
        layers.push(layer);
        layers.extend(stars);
        id
    }

    /// The steps that change every layer beneath them, in the order they
    /// apply: each adjustment layer's, bottom layer first.
    pub fn picture_steps(&self) -> impl Iterator<Item = &StepRecord> {
        self.layers()
            .iter()
            .filter_map(|layer| layer.source.adjustment_step())
    }

    /// Where among its layer's own steps `step` goes when dropped beside
    /// `target`, another of that layer's own steps: right after `target`
    /// in the order the steps run when `after`, else right before it. The
    /// tree lists the last step to run on top, so `after` is a drop in the
    /// gap above `target`'s row. The index is the place in the layer's
    /// steps once `step` is taken out.
    ///
    /// `None` when the drop is refused or would change nothing: the steps
    /// must be two of one layer's own, and `step` not already there.
    pub fn layer_step_drop_index(&self, step: Uuid, target: Uuid, after: bool) -> Option<usize> {
        if step == target {
            return None;
        }
        let layer = self.layers().iter().find(|layer| {
            layer.steps.iter().any(|own| own.id == step)
                && layer.steps.iter().any(|own| own.id == target)
        })?;
        let place = |id: Uuid| layer.steps.iter().position(|own| own.id == id);
        let (here, there) = (place(step)?, place(target)?);
        if (after && here == there + 1) || (!after && here + 1 == there) {
            return None;
        }
        Some(there - usize::from(here < there) + usize::from(after))
    }

    /// Moves one of a layer's own steps beside another of them, as a drop
    /// in the gap above or below `target`'s row does. See
    /// [`Self::layer_step_drop_index`]. Returns whether the step moved.
    pub fn move_layer_step_beside(&mut self, step: Uuid, target: Uuid, after: bool) -> bool {
        let Some(index) = self.layer_step_drop_index(step, target, after) else {
            return false;
        };
        let Some(layer) = self
            .layer_of_step(step)
            .and_then(|layer| self.layer_mut(layer))
        else {
            return false;
        };
        let Some(from) = layer.steps.iter().position(|own| own.id == step) else {
            return false;
        };
        let moved = layer.steps.remove(from);
        layer.steps.insert(index.min(layer.steps.len()), moved);
        true
    }

    /// The layer a step belongs to, when it is one layer's own step.
    pub fn layer_of_step(&self, id: Uuid) -> Option<Uuid> {
        self.layers()
            .iter()
            .find(|layer| layer.steps.iter().any(|step| step.id == id))
            .map(|layer| layer.id)
    }

    /// Makes an adjustment layer one layer's own: the adjustment then
    /// changes that layer alone, and moves with it. Returns the id of the
    /// layer's new step.
    ///
    /// The adjustment keeps its settings, its mask and its opacity.
    ///
    /// Refuses a layer that is not an adjustment, and a target that is one.
    pub fn attach_adjustment(&mut self, adjustment: Uuid, to: Uuid) -> Result<Uuid, StudioError> {
        let refuse = |why: &str| StudioError::Document(why.to_string());
        let target = self
            .layers()
            .iter()
            .find(|layer| layer.id == to)
            .ok_or_else(|| refuse("the layer is not in the document"))?;
        if target.source.is_adjustment() {
            return Err(refuse("an adjustment has no pixels of its own to adjust"));
        }
        let own_kind = can_be_own;
        // A layer kept the older way is brought up to date first.
        if let Some(layer) = self.layer_mut(adjustment)
            && let LayerSource::Adjustment {
                operation,
                settings,
            } = &layer.source
        {
            let step = StepRecord::new(StepKind::Operation {
                operation: operation.clone(),
                accepts: Accepts::Display,
                settings: settings.clone(),
            });
            layer.source = LayerSource::Adjust { step };
        }
        let fits = self.layers().iter().any(|layer| {
            layer.id == adjustment && layer.source.adjustment_step().is_some_and(own_kind)
        });
        if !fits {
            return Err(refuse("a heal cannot be given to another layer"));
        }
        let layer = self.remove_layer(adjustment).expect("the layer was found");
        let LayerSource::Adjust { mut step } = layer.source else {
            unreachable!("checked above");
        };
        step.enabled = layer.visible;
        step.mask = layer.mask;
        step.opacity = layer.opacity;
        let id = step.id;
        self.insert_layer_step(to, step)?;
        Ok(id)
    }

    /// Makes one layer's own adjustment a layer of the stack, placed right
    /// above the layer it belonged to, so it changes every layer beneath
    /// it. Returns the new layer's id.
    ///
    /// Refuses a step that is not an operation, such as a heal.
    pub fn detach_adjustment(&mut self, step: Uuid) -> Result<Uuid, StudioError> {
        let refuse = |why: &str| StudioError::Document(why.to_string());
        let layers = &mut self.stages[StageKind::Combine as usize].layers;
        let at = layers
            .iter()
            .position(|layer| layer.steps.iter().any(|own| own.id == step))
            .ok_or_else(|| refuse("the step does not belong to a layer"))?;
        let index = layers[at]
            .steps
            .iter()
            .position(|own| own.id == step)
            .expect("the step was found");
        if !matches!(layers[at].steps[index].kind, StepKind::Operation { .. }) {
            return Err(refuse("only an adjustment can become a layer"));
        }
        let mut own = layers[at].steps.remove(index);
        let (visible, mask, opacity) = (own.enabled, own.mask.take(), own.opacity.clamp(0.0, 1.0));
        own.enabled = true;
        own.opacity = 1.0;
        let name = own.kind.name().to_string();
        let mut layer = LayerRecord::new(&name, LayerSource::Adjust { step: own });
        layer.visible = visible;
        layer.mask = mask;
        layer.opacity = opacity;
        // Right above its owner, in the group the owner is in: a group's
        // own step becomes a layer above the group, in the group around it
        // if it has one, and a member's stays in the member's group.
        layer.group = layers[at].group;
        let id = layer.id;
        layers.insert(at + 1, layer);
        self.keep_groups_together();
        Ok(id)
    }

    /// Where the adjustment or tool `step` applies now: one layer's own
    /// step (a group's own step changes all of the group), or a layer of
    /// the stack in a group or in none. `None` when no layer has the step.
    pub(crate) fn step_scope(&self, step: Uuid) -> Option<StepScope> {
        self.layers().iter().find_map(|layer| {
            if layer.steps.iter().any(|own| own.id == step) {
                Some(StepScope::Own(layer.id))
            } else if layer
                .source
                .adjustment_step()
                .is_some_and(|own| own.id == step)
            {
                Some(StepScope::Beneath(layer.group))
            } else {
                None
            }
        })
    }

    /// Moves the adjustment or tool `step` to apply to `scope`:
    ///
    /// - [`StepScope::Own`] makes it the own step of that layer, or of that
    ///   group, which it then changes alone ([`Self::attach_adjustment`]);
    /// - [`StepScope::Beneath`] with a group makes it a layer at the top of
    ///   that group's members beneath it, or right above the layer it
    ///   belonged to when that layer is in the group;
    /// - [`StepScope::Beneath`] with no group makes it a layer of the stack
    ///   in no group, right above the group it was in, which changes every
    ///   layer beneath it.
    ///
    /// The step keeps its id, settings, mask and opacity. Refuses a step a
    /// layer cannot have as its own ([`can_be_own`]) for an own place.
    /// Returns where the step is now: the layer it belongs to, or the
    /// adjustment layer that holds it.
    pub(crate) fn set_step_scope(
        &mut self,
        step: Uuid,
        scope: StepScope,
    ) -> Result<Uuid, StudioError> {
        let refuse = |why: &str| StudioError::Document(why.to_string());
        let now = self
            .step_scope(step)
            .ok_or_else(|| refuse("the step does not belong to a layer"))?;
        if now == scope {
            return match now {
                StepScope::Own(layer) => Ok(layer),
                StepScope::Beneath(_) => self
                    .holder_of(step)
                    .ok_or_else(|| refuse("the step does not belong to a layer")),
            };
        }
        let target = match scope {
            StepScope::Own(layer) | StepScope::Beneath(Some(layer)) => Some(layer),
            StepScope::Beneath(None) => None,
        };
        if let Some(target) = target
            && !self.layers().iter().any(|layer| layer.id == target)
        {
            return Err(refuse("the layer is not in the document"));
        }
        if let StepScope::Beneath(Some(group)) = scope
            && !self
                .layers()
                .iter()
                .any(|layer| layer.id == group && layer.source == LayerSource::Group)
        {
            return Err(refuse("only a group has members to adjust"));
        }
        if let StepScope::Own(_) = scope {
            let own = self
                .step(step)
                .map(|(_, record)| record.clone())
                .ok_or_else(|| refuse("the step does not belong to a layer"))?;
            if !can_be_own(&own) {
                return Err(refuse(
                    "only an adjustment, such as an exposure or a black point, or a tool can be one layer's own",
                ));
            }
        }
        // Where it was: the layer it belonged to.
        let owner = match now {
            StepScope::Own(layer) => Some(layer),
            StepScope::Beneath(_) => None,
        };
        let holder = match now {
            StepScope::Own(_) => self.detach_adjustment(step)?,
            StepScope::Beneath(_) => self
                .holder_of(step)
                .ok_or_else(|| refuse("the step does not belong to a layer"))?,
        };
        match scope {
            StepScope::Own(target) => {
                self.attach_adjustment(holder, target)?;
                Ok(target)
            }
            StepScope::Beneath(group) => {
                let layers = &mut self.stages[StageKind::Combine as usize].layers;
                let at = layers
                    .iter()
                    .position(|layer| layer.id == holder)
                    .expect("the holder was found");
                let mut layer = layers.remove(at);
                // Whether it belonged to a member of `group`, above which
                // the detached layer already is.
                let beside_owner = group.is_some()
                    && owner.is_some_and(|owner| {
                        layers
                            .iter()
                            .any(|other| other.id == owner && other.group == group)
                    });
                let index = match group {
                    _ if beside_owner => at,
                    // At the top of the group's members: right beneath the
                    // group's own record.
                    Some(group) => layers
                        .iter()
                        .position(|other| other.id == group)
                        .unwrap_or(at),
                    // Right above the outermost group it was in.
                    None => outermost_group(layers, layer.group)
                        .and_then(|group| layers.iter().position(|other| other.id == group))
                        .map_or(at, |group| group + 1),
                };
                layer.group = group;
                layers.insert(index.min(layers.len()), layer);
                self.keep_groups_together();
                Ok(holder)
            }
        }
    }

    /// The adjustment layer that holds `step`.
    fn holder_of(&self, step: Uuid) -> Option<Uuid> {
        self.layers()
            .iter()
            .find(|layer| {
                layer
                    .source
                    .adjustment_step()
                    .is_some_and(|own| own.id == step)
            })
            .map(|layer| layer.id)
    }

    /// Replaces an operation's settings. Returns whether the document has
    /// such an operation.
    pub fn set_step_settings(&mut self, id: Uuid, new: serde_json::Value) -> bool {
        match self.step_mut(id) {
            Some((
                _,
                StepRecord {
                    kind: StepKind::Operation { settings, .. },
                    ..
                },
            )) => {
                *settings = new;
                self.follow_linked_stretch(id);
                true
            }
            _ => false,
        }
    }

    /// Changes where a heal copies from and what it adds to its copy:
    /// `offset`, relative to each healed pixel, and `matched`, which
    /// replaces the heal's shift and its match. `None` has the heal copy
    /// its source as it is. Returns whether `id` is a heal.
    pub fn set_heal(&mut self, id: Uuid, offset: [i64; 2], matched: Option<HealSurface>) -> bool {
        match self.step_mut(id) {
            Some((
                _,
                StepRecord {
                    kind:
                        StepKind::Heal {
                            offset: from,
                            shift,
                            matched: surface,
                            ..
                        },
                    ..
                },
            )) => {
                *from = offset;
                shift.clear();
                *surface = matched;
                true
            }
            _ => false,
        }
    }

    /// Turns a step on or off. Returns whether the document has the step.
    pub fn set_step_enabled(&mut self, id: Uuid, enabled: bool) -> bool {
        // An adjustment layer's step is on while its layer is shown.
        if let Some(layer) = self.layer_of_adjustment(id) {
            return self
                .layer_mut(layer)
                .map(|layer| layer.visible = enabled)
                .is_some();
        }
        self.step_mut(id)
            .map(|(_, step)| step.enabled = enabled)
            .is_some()
    }

    /// Sets whether an adjustment of a group of inputs works on the group's
    /// inputs combined ([`StepRecord::combined`]). Returns whether the
    /// document has the step.
    pub fn set_step_combined(&mut self, id: Uuid, combined: bool) -> bool {
        self.step_mut(id)
            .map(|(_, step)| step.combined = combined)
            .is_some()
    }

    /// Removes the newest stroke from a painted mask: of a layer, of a step
    /// (an input's, a layer's own, or a Finish step's), or the newest
    /// touch-up of a shared mask. `id` names the layer, the step or the
    /// shared mask. Returns whether a stroke was removed.
    pub fn remove_last_stroke(&mut self, id: Uuid) -> bool {
        if let Some(mask) = self.masks.iter_mut().find(|mask| mask.id == id) {
            return mask.touch_ups.pop().is_some();
        }
        let pop = |record: &mut Option<MaskRecord>| match record {
            Some(MaskRecord::Painted(mask)) => {
                let removed = mask.strokes.pop().is_some();
                if mask.is_empty() {
                    *record = None;
                }
                removed
            }
            _ => false,
        };
        for stage in &mut self.stages {
            for step in &mut stage.steps {
                if step.id == id {
                    return pop(&mut step.mask);
                }
            }
            for layer in &mut stage.layers {
                if layer.id == id {
                    // The strokes painted behind a shared mask go first.
                    if let Some(too) = &mut layer.painted_too {
                        let removed = too.strokes.pop().is_some();
                        if too.is_empty() {
                            layer.painted_too = None;
                        }
                        return removed;
                    }
                    return pop(&mut layer.mask);
                }
                for step in &mut layer.steps {
                    if step.id == id {
                        return pop(&mut step.mask);
                    }
                }
            }
        }
        false
    }

    /// How many strokes the painted mask of the layer or the step `id` has,
    /// or the touch-ups of the shared mask `id`.
    pub fn stroke_count(&self, id: Uuid) -> usize {
        if let Some(mask) = self.masks.iter().find(|mask| mask.id == id) {
            return mask.touch_ups.len();
        }
        let count = |record: &Option<MaskRecord>| match record {
            Some(MaskRecord::Painted(mask)) => mask.strokes.len(),
            _ => 0,
        };
        for stage in &self.stages {
            for step in &stage.steps {
                if step.id == id {
                    return count(&step.mask);
                }
            }
            for layer in &stage.layers {
                if layer.id == id {
                    return count(&layer.mask)
                        + layer
                            .painted_too
                            .as_ref()
                            .map_or(0, |mask| mask.strokes.len());
                }
                for step in &layer.steps {
                    if step.id == id {
                        return count(&step.mask);
                    }
                }
            }
        }
        0
    }

    /// Sets how far a painted mask's strokes are softened: of the layer or
    /// the step `id`. Returns whether it has a painted mask.
    pub fn set_mask_blur(&mut self, id: Uuid, blur: f32) -> bool {
        let set = |record: &mut Option<MaskRecord>| match record {
            Some(MaskRecord::Painted(mask)) => {
                mask.blur = blur.max(0.0);
                true
            }
            _ => false,
        };
        for stage in &mut self.stages {
            for step in &mut stage.steps {
                if step.id == id {
                    return set(&mut step.mask);
                }
            }
            for layer in &mut stage.layers {
                if layer.id == id {
                    if let Some(too) = &mut layer.painted_too {
                        too.blur = blur.max(0.0);
                        return true;
                    }
                    return set(&mut layer.mask);
                }
                for step in &mut layer.steps {
                    if step.id == id {
                        return set(&mut step.mask);
                    }
                }
            }
        }
        false
    }

    /// Adds a stroke to a step's painted mask, starting the mask if the step
    /// has none. A mask of another kind is refused.
    ///
    /// Refuses a step in a stage that allows no manual edits.
    /// An erasing stroke on a step with no mask is refused: the step applies
    /// everywhere, and a new mask would start empty and hide it.
    pub fn paint_step_mask(&mut self, id: Uuid, stroke: Stroke) -> Result<(), StudioError> {
        let (stage, step) = self
            .step_mut(id)
            .ok_or_else(|| StudioError::Document("the step is not in the document".to_string()))?;
        if !stage.allows_manual_edits() {
            return Err(StudioError::Document(format!(
                "manual edits are not allowed in the {stage} stage"
            )));
        }
        match &mut step.mask {
            Some(MaskRecord::Painted(mask)) => mask.strokes.push(stroke),
            mask @ None => {
                if stroke.mode == StrokeMode::Subtract {
                    return Err(StudioError::Document(
                        "the step has no mask to erase from".to_string(),
                    ));
                }
                *mask = Some(MaskRecord::Painted(PaintedMask {
                    strokes: vec![stroke],
                    blur: 0.0,
                    gradients: Vec::new(),
                }));
            }
            Some(_) => {
                return Err(StudioError::Document(
                    "the step has another kind of mask; remove it before painting one".to_string(),
                ))
            }
        }
        Ok(())
    }

    /// The step `id` as it applies: its record with the switch, the opacity
    /// and the mask that are in force for it. For a step an adjustment
    /// layer holds those are the layer's, which is what
    /// [`Self::set_step_enabled`], [`Self::set_step_opacity`] and
    /// [`Self::step_mask_mut`] change; for any other step they are its
    /// own. Whoever shows or draws a step reads it here, so no caller
    /// needs to know which of the two keeps them.
    pub fn step_as_applied(&self, id: Uuid) -> Option<(StageKind, StepRecord)> {
        let (stage, step) = self.step(id)?;
        let mut step = step.clone();
        if let Some(holder) = self
            .layer_of_adjustment(id)
            .and_then(|layer| self.layers().iter().find(|other| other.id == layer))
        {
            step.enabled = holder.visible;
            step.opacity = holder.opacity;
            step.mask = holder.mask.clone();
        }
        Some((stage, step))
    }

    /// Sets how strongly a step applies, from 0 to 1. Returns whether the
    /// document has the step.
    pub fn set_step_opacity(&mut self, id: Uuid, opacity: f32) -> bool {
        // An adjustment layer's step applies at its layer's opacity.
        if let Some(layer) = self.layer_of_adjustment(id) {
            return self
                .layer_mut(layer)
                .map(|layer| layer.opacity = opacity.clamp(0.0, 1.0))
                .is_some();
        }
        self.step_mut(id)
            .map(|(_, step)| step.opacity = opacity.clamp(0.0, 1.0))
            .is_some()
    }

    /// Removes a step's mask, so the step applies everywhere. Returns
    /// whether the document has the step.
    /// The mask that limits a step: its own, or for an adjustment layer's
    /// step, its layer's, within which the step applies.
    pub fn step_mask_mut(&mut self, id: Uuid) -> Option<&mut Option<MaskRecord>> {
        if let Some(layer) = self.layer_of_adjustment(id) {
            return self.layer_mut(layer).map(|layer| &mut layer.mask);
        }
        self.step_mut(id).map(|(_, step)| &mut step.mask)
    }

    pub fn clear_step_mask(&mut self, id: Uuid) -> bool {
        // An adjustment layer's step applies within its layer's mask.
        if let Some(layer) = self.layer_of_adjustment(id) {
            return self
                .layer_mut(layer)
                .map(|layer| layer.mask = None)
                .is_some();
        }
        self.step_mut(id)
            .map(|(_, step)| step.mask = None)
            .is_some()
    }

    /// Adds a stroke to a layer's painted mask. A layer with no mask gets a
    /// painted one. A layer behind a shared or computed mask is refused:
    /// painting over it would discard it. A shared mask is touched up with
    /// [`Self::touch_up_mask`].
    /// Puts a layer behind a shared mask, or its inverse, or takes it from
    /// behind one with `None`. A painted mask stays: behind a shared mask it
    /// limits the layer as well. Returns whether the document has the layer.
    pub fn set_layer_shared_mask(&mut self, id: Uuid, shared: Option<(Uuid, bool)>) -> bool {
        let Some(layer) = self.layer_mut(id) else {
            return false;
        };
        let painted = match layer.mask.take() {
            Some(MaskRecord::Painted(painted)) => Some(painted),
            Some(MaskRecord::Shared { .. }) => layer.painted_too.take(),
            other => {
                layer.mask = other;
                None
            }
        };
        match shared {
            Some((mask, inverted)) => {
                layer.mask = Some(MaskRecord::Shared { mask, inverted });
                layer.painted_too = painted;
            }
            None => {
                if layer.mask.is_none() {
                    layer.mask = painted.map(MaskRecord::Painted);
                }
                layer.painted_too = None;
            }
        }
        true
    }

    pub fn paint_layer_mask(&mut self, id: Uuid, stroke: Stroke) -> Result<(), StudioError> {
        let layer = self
            .layer_mut(id)
            .ok_or_else(|| StudioError::Document("the layer is not in the document".to_string()))?;
        match &mut layer.mask {
            Some(MaskRecord::Painted(mask)) => mask.strokes.push(stroke),
            // Behind a shared mask, the strokes limit the layer as well.
            Some(MaskRecord::Shared { .. }) => match &mut layer.painted_too {
                Some(mask) => mask.strokes.push(stroke),
                None if stroke.mode == StrokeMode::Subtract => {
                    return Err(StudioError::Document(
                        "the layer has no painted mask to erase from".to_string(),
                    ));
                }
                too @ None => {
                    *too = Some(PaintedMask {
                        strokes: vec![stroke],
                        blur: 0.0,
                        gradients: Vec::new(),
                    });
                }
            },
            Some(_) => {
                return Err(StudioError::Document(
                    "the layer has a range mask; remove it before painting one".to_string(),
                ));
            }
            mask @ None => {
                if stroke.mode == StrokeMode::Subtract {
                    return Err(StudioError::Document(
                        "the layer has no mask to erase from".to_string(),
                    ));
                }
                *mask = Some(MaskRecord::Painted(PaintedMask {
                    strokes: vec![stroke],
                    blur: 0.0,
                    gradients: Vec::new(),
                }));
            }
        }
        Ok(())
    }

    /// Changes the painted mask of the layer or the step `id` and returns
    /// what `edit` returns. With `start`, a layer or a step with no mask
    /// gets an empty painted mask first. A mask left with neither a
    /// gradient nor a stroke is removed. Behind a layer's shared mask, the
    /// mask changed is the one painted as well.
    fn edit_painted_mask<R>(
        &mut self,
        id: Uuid,
        start: bool,
        edit: impl FnOnce(&mut PaintedMask) -> R,
    ) -> Result<R, StudioError> {
        fn in_record<R>(
            record: &mut Option<MaskRecord>,
            start: bool,
            what: &str,
            edit: impl FnOnce(&mut PaintedMask) -> R,
        ) -> Result<R, StudioError> {
            if record.is_none() && start {
                *record = Some(MaskRecord::Painted(PaintedMask::default()));
            }
            let result = match record {
                Some(MaskRecord::Painted(mask)) => {
                    let result = edit(mask);
                    (result, mask.is_empty())
                }
                None => {
                    return Err(StudioError::Document(format!(
                        "the {what} has no painted mask"
                    )))
                }
                Some(_) => {
                    return Err(StudioError::Document(format!(
                        "the {what} has another kind of mask; remove it before adding a gradient"
                    )))
                }
            };
            if result.1 {
                *record = None;
            }
            Ok(result.0)
        }
        if let Some(layer) = self.layer_mut(id) {
            if !matches!(layer.mask, Some(MaskRecord::Shared { .. })) {
                return in_record(&mut layer.mask, start, "layer", edit);
            }
            if layer.painted_too.is_none() && !start {
                return Err(StudioError::Document(
                    "the layer has no painted mask".to_string(),
                ));
            }
            let mask = layer.painted_too.get_or_insert_with(PaintedMask::default);
            let result = edit(mask);
            if mask.is_empty() {
                layer.painted_too = None;
            }
            return Ok(result);
        }
        let (stage, step) = self.step_mut(id).ok_or_else(|| {
            StudioError::Document("the layer or the step is not in the document".to_string())
        })?;
        if !stage.allows_manual_edits() {
            return Err(StudioError::Document(format!(
                "manual edits are not allowed in the {stage} stage"
            )));
        }
        if matches!(step.kind, StepKind::Heal { .. }) {
            return Err(StudioError::Document(
                "a heal is limited by its own stroke and takes no gradient".to_string(),
            ));
        }
        in_record(&mut step.mask, start, "step", edit)
    }

    /// Adds a gradient to the painted mask of the layer or the step `id`,
    /// starting the mask if there is none, and returns the gradient's
    /// place among the mask's gradients. A range mask is refused. A
    /// gradient that subtracts is refused where there is no mask: the
    /// layer or the step applies everywhere, and a new mask would start
    /// empty and hide it.
    pub fn add_mask_gradient(
        &mut self,
        id: Uuid,
        gradient: MaskGradient,
    ) -> Result<usize, StudioError> {
        if gradient.mode == StrokeMode::Subtract && self.mask_gradients(id).is_none() {
            return Err(StudioError::Document(
                "there is no painted mask to take a gradient away from".to_string(),
            ));
        }
        self.edit_painted_mask(id, true, |mask| {
            mask.gradients.push(gradient);
            mask.gradients.len() - 1
        })
    }

    /// Replaces the gradient at `index` of the painted mask of the layer or
    /// the step `id`.
    pub fn set_mask_gradient(
        &mut self,
        id: Uuid,
        index: usize,
        gradient: MaskGradient,
    ) -> Result<(), StudioError> {
        self.edit_painted_mask(id, false, |mask| {
            mask.gradients
                .get_mut(index)
                .map(|held| *held = gradient)
                .ok_or_else(|| StudioError::Document("the mask has no such gradient".to_string()))
        })?
    }

    /// Removes the gradient at `index` of the painted mask of the layer or
    /// the step `id`, and the mask with it when nothing else is painted.
    pub fn remove_mask_gradient(&mut self, id: Uuid, index: usize) -> Result<(), StudioError> {
        self.edit_painted_mask(id, false, |mask| {
            if index < mask.gradients.len() {
                mask.gradients.remove(index);
                Ok(())
            } else {
                Err(StudioError::Document(
                    "the mask has no such gradient".to_string(),
                ))
            }
        })?
    }

    /// The gradients of the painted mask of the layer or the step `id`.
    /// `None` when it has no painted mask.
    pub fn mask_gradients(&self, id: Uuid) -> Option<&[MaskGradient]> {
        if let Some(layer) = self.layers().iter().find(|layer| layer.id == id) {
            return match (&layer.mask, &layer.painted_too) {
                (Some(MaskRecord::Painted(mask)), _) => Some(&mask.gradients),
                (Some(MaskRecord::Shared { .. }), Some(mask)) => Some(&mask.gradients),
                _ => None,
            };
        }
        match &self.step(id)?.1.mask {
            Some(MaskRecord::Painted(mask)) => Some(&mask.gradients),
            _ => None,
        }
    }

    /// Takes a step out of the document and returns it. An adjustment
    /// layer's step goes with its layer.
    pub fn remove_step(&mut self, id: Uuid) -> Option<StepRecord> {
        if let Some(layer) = self.layer_of_adjustment(id) {
            return match self.remove_layer(layer)?.source {
                LayerSource::Adjust { step } => Some(step),
                _ => None,
            };
        }
        self.stages.iter_mut().find_map(|stage| {
            if let Some(index) = stage.steps.iter().position(|step| step.id == id) {
                return Some(stage.steps.remove(index));
            }
            stage.layers.iter_mut().find_map(|layer| {
                let index = layer.steps.iter().position(|step| step.id == id)?;
                Some(layer.steps.remove(index))
            })
        })
    }

    /// Brings a document written before adjustment layers held steps up to
    /// date: each older adjustment layer holds its operation as a step, and
    /// each Finish step becomes an adjustment layer at the top of the stack,
    /// in order, with the step's mask and opacity, shown when it was on. A
    /// star removal there gets a layer of the stars it takes out right above
    /// it, screened, shown when its stars were. The ids made are the same
    /// each time the document opens.
    pub fn adopt_adjustment_layers(&mut self) {
        for layer in &mut self.stages[StageKind::Combine as usize].layers {
            if let LayerSource::Adjustment {
                operation,
                settings,
            } = &layer.source
            {
                let mut step = StepRecord::new(StepKind::Operation {
                    operation: operation.clone(),
                    accepts: Accepts::Display,
                    settings: settings.clone(),
                });
                step.id = derived_id(layer.id, 1);
                layer.source = LayerSource::Adjust { step };
            }
        }
        let finish = std::mem::take(&mut self.stages[StageKind::Finish as usize].steps);
        for step in finish {
            let (visible, opacity, mask) = (
                step.enabled,
                step.opacity.clamp(0.0, 1.0),
                step.mask.clone(),
            );
            let stars =
                (step.kind.name() == super::flow::flow_operations::STAR_REMOVAL).then(|| {
                    let shown = super::flow::tool_of(&step).is_none_or(super::stars_shown);
                    let mut stars = super::flow::stars_layer(step.id);
                    stars.id = derived_id(step.id, 3);
                    stars.visible = shown;
                    stars
                });
            let name = step.kind.name().to_string();
            let mut own = step;
            own.enabled = true;
            own.opacity = 1.0;
            own.mask = None;
            let mut layer = LayerRecord::new(&name, LayerSource::Adjust { step: own });
            layer.id = derived_id(layer.source.adjustment_step().expect("an adjustment").id, 2);
            layer.visible = visible;
            layer.opacity = opacity;
            layer.mask = mask;
            let layers = &mut self.stages[StageKind::Combine as usize].layers;
            layers.push(layer);
            layers.extend(stars);
        }
    }

    /// Adds a layer that shows `file` on top of every layer, and returns
    /// its id.
    pub fn add_file_layer(&mut self, name: &str, file: LayerFile) -> Uuid {
        let layer = LayerRecord::new(name, LayerSource::File { file });
        let id = layer.id;
        self.stages[StageKind::Combine as usize].layers.push(layer);
        id
    }

    /// The file layers, bottom first, each with its file.
    pub fn file_layers(&self) -> impl Iterator<Item = (&LayerRecord, &LayerFile)> {
        self.layers()
            .iter()
            .filter_map(|layer| Some((layer, layer.source.file()?)))
    }

    /// Every file the picture keeps a copy of in its files folder, each
    /// with what reads it, in words: the file of each file layer, and the
    /// reference image of each Background extraction step that has one.
    /// A step that is off keeps its file too.
    pub fn kept_files(&self) -> Vec<(String, LayerFile)> {
        let layers = self
            .file_layers()
            .map(|(layer, file)| (format!("the layer {}", layer.name), file.clone()));
        let references = self
            .stages
            .iter()
            .flat_map(|stage| &stage.steps)
            .filter_map(|step| match &step.kind {
                StepKind::Operation { settings, .. }
                    if step.kind.name() == super::flow_operations::BACKGROUND =>
                {
                    crate::background_method::reference(settings)
                }
                _ => None,
            })
            .map(|file| ("a background extraction".to_string(), file));
        layers.chain(references).collect()
    }

    /// Records the content a file layer shows now, as its followed file
    /// was copied again. Returns whether the layer is a file layer whose
    /// content changed.
    pub fn set_layer_file_stamp(&mut self, id: Uuid, stamp: FileStamp) -> bool {
        match self.layer_mut(id).map(|layer| &mut layer.source) {
            Some(LayerSource::File { file }) if file.stamp != stamp => {
                file.stamp = stamp;
                true
            }
            _ => false,
        }
    }

    /// Records where a file layer's file is placed in the picture. Returns
    /// whether the layer is a file layer whose place changed.
    pub fn set_layer_file_origin(&mut self, id: Uuid, origin: Option<[u32; 2]>) -> bool {
        match self.layer_mut(id).map(|layer| &mut layer.source) {
            Some(LayerSource::File { file }) if file.origin != origin => {
                file.origin = origin;
                true
            }
            _ => false,
        }
    }

    /// Makes every file layer show only the picture's own copy of its
    /// file: for a picture brought to another computer, where the files
    /// the layers followed are not.
    pub fn stop_following_files(&mut self) {
        for layer in &mut self.stages[StageKind::Combine as usize].layers {
            if let LayerSource::File { file } = &mut layer.source {
                file.follows = None;
            }
        }
    }

    /// Brings a document written before file layers up to date. Such a
    /// document kept a picture edited in another app at the Finish stage's
    /// junction, where the edited file stood for the whole picture. The
    /// edit becomes a file layer on top of every layer, which draws the
    /// same picture, and the junction reads Studio's own result again. A
    /// file that was written for an editor and never saved there held
    /// Studio's own picture, so it leaves no layer.
    ///
    /// The layer's id is made from the file's hash, so opening the same
    /// document twice makes the same layer.
    pub fn adopt_edited_file(&mut self) {
        let junction = &mut self.stages[StageKind::Finish as usize].junction;
        let state = std::mem::take(&mut junction.state);
        let JunctionState::Edited { path, edited, .. } = state else {
            return;
        };
        let mut id = [0_u8; 16];
        for (at, byte) in id.iter_mut().enumerate() {
            *byte = edited
                .sha256
                .get(at * 2..at * 2 + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .unwrap_or(at as u8);
        }
        let name = path.file_name().map_or_else(
            || "edited.tif".to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let mut layer = LayerRecord::new(
            EDITED_LAYER_NAME,
            LayerSource::File {
                file: LayerFile {
                    name,
                    stamp: edited,
                    follows: Some(path),
                    origin: None,
                },
            },
        );
        layer.id = Uuid::from_bytes(id);
        self.stages[StageKind::Combine as usize].layers.push(layer);
    }

    /// Gives a Star stretch step with no band the band it had by rule, for
    /// a document from before the step said whose stars it stretches: the
    /// stars of red, green and blue.
    fn name_star_stretch_stars(&mut self) {
        for step in &mut self.stages[StageKind::Stretch as usize].steps {
            if step.kind.name() == super::flow_operations::STAR_STRETCH && step.band.is_none() {
                step.band = Some("rgb@stars".to_string());
            }
        }
    }

    /// The document as JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("a document is always valid JSON")
    }

    /// Reads a document from JSON. Refuses a document from a newer build,
    /// and one whose stages are missing or out of order.
    pub fn from_json(text: &str) -> Result<Self, StudioError> {
        let mut document: Document =
            serde_json::from_str(text).map_err(|error| StudioError::Document(error.to_string()))?;
        if document.version > DOCUMENT_VERSION {
            return Err(StudioError::Document(format!(
                "it was written by a newer version (format {}; this build reads up to {})",
                document.version, DOCUMENT_VERSION
            )));
        }
        let kinds: Vec<StageKind> = document.stages.iter().map(|stage| stage.kind).collect();
        if kinds != StageKind::ALL {
            return Err(StudioError::Document(
                "its stages are missing or out of order".to_string(),
            ));
        }
        // Each change below takes what an older build wrote to the form
        // this build writes. A document any of them changed says so, and is
        // saved in the new form when it opens.
        let read = document.clone();
        // A document from before each tool was a step of its own.
        super::flow::split_tool_chains(&mut document);
        // And from before the Finish stage was adjustment layers.
        document.adopt_adjustment_layers();
        // And from before a picture edited in another app was a file layer.
        document.adopt_edited_file();
        // And from before a Star stretch said whose stars it stretches.
        document.name_star_stretch_stars();
        // And from before the comet set's stacks were named for the comet.
        document.name_comet_layers();
        // And from before layers' colors were in the working space.
        if document.version < 2 {
            document.adopt_working_space_colors();
        }
        document.version = DOCUMENT_VERSION;
        document.upgraded = Upgraded(document != read);
        Ok(document)
    }
}

/// Where an adjustment or a tool in the layer stack applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepScope {
    /// One layer's own step: it changes that layer alone, or for a group
    /// the group's members blended together.
    Own(Uuid),
    /// A layer of the stack: it changes every layer beneath it in this
    /// group, or with none every layer beneath it in the stack.
    Beneath(Option<Uuid>),
}

/// Whether a layer or a group can have `step` as its own: any operation.
/// An adjustment changes the layer a pixel at a time; a tool runs on it;
/// a step that reads more than a pixel, such as white balance, Tone or an
/// output stretch, is drawn over the layer alone, as a group of its own.
/// A heal stays where it was painted.
pub fn can_be_own(step: &StepRecord) -> bool {
    matches!(step.kind, StepKind::Operation { .. })
}

/// The outermost of the groups around `group`, `group` among them, in
/// `layers`. `None` for no group.
fn outermost_group(layers: &[LayerRecord], group: Option<Uuid>) -> Option<Uuid> {
    let mut at = group?;
    for _ in 0..layers.len() {
        match layers
            .iter()
            .find(|layer| layer.id == at)
            .and_then(|layer| layer.group)
        {
            Some(parent) => at = parent,
            None => break,
        }
    }
    Some(at)
}

#[cfg(test)]
mod name_tests {
    use super::*;

    #[test]
    fn a_hash_is_not_a_name_a_person_chose() {
        let hash = "bc917211e5bbacc60c11aae57b7763e558e3800024eeb56fb9f3ac23319192fb";
        assert!(is_generated_name(hash));
        assert!(is_generated_name(&format!("{hash} (copy) (copy)")));
        assert!(!is_generated_name("NGC 7023"));
        assert!(!is_generated_name("cafe"));
        assert_eq!(shown_name(hash), UNTITLED_PICTURE);
        assert_eq!(shown_name("Iris"), "Iris");
        assert_eq!(shown_name("  "), UNTITLED_PICTURE);
    }
}
