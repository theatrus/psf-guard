//! Parts and recipes: how a picture is put together from its inputs.
//!
//! A *part* is a group of layers that does one job in the picture: the
//! nebula from narrowband inputs, the color from red, green and blue, the
//! luminance, the stars, or emission lines added to a color picture. A part
//! is an ordinary group, and nothing about it is fixed once it is made: a
//! person may add a layer that shows any input to any part, move layers
//! between parts, or change a part's palette. A *recipe* is a set of parts
//! to start from.
//!
//! Setup, the page that shows what goes where, reads [`Document::routes`]
//! and so shows the layers as they are, however they were made.

use super::step_operations;
use super::InputName;
use std::collections::BTreeMap;

use uuid::Uuid;

use super::document::{
    BlendMode, Document, LayerRecord, LayerSource, MaskRecord, MaskShape, SharedMask, StageKind,
    StepKind, StepRecord,
};
use super::flow::{flow_operations, stars_channel};
use super::palette::{band_layer, default_palette, Palette, PALETTES, STARS_FROM_LINES_PALETTE};
use super::step_target::{InHand, StepTarget};

/// The narrowband inputs PSF Guard knows, with the hue each gets when it is
/// added to a color picture.
pub(super) const LINES: [(&str, f32); 4] =
    [("ha", 0.0), ("nii", 12.0), ("sii", 350.0), ("oiii", 185.0)];

pub(super) const COLOR: [&str; 3] = ["red", "green", "blue"];

pub(super) const LUMINANCE: &str = "luminance";

/// A kind of part [`Document::add_part`] makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    /// The narrowband inputs through a palette.
    Nebula,
    /// Red, green and blue.
    Color,
    /// The luminance input, which replaces the lightness of what is
    /// beneath.
    Luminance,
    /// Hydrogen, which replaces the lightness of what is beneath at
    /// [`LINE_LUMINANCE_OPACITY`]: the luminance of a picture that has no
    /// luminance stack.
    LineLuminance,
    /// A synthetic luminance: the narrowband lines added together
    /// ([`Document::add_line_sum`]),
    /// which replace the lightness of what is beneath at
    /// [`LINE_LUMINANCE_OPACITY`]. Gas that shines in one line alone stays
    /// bright under it, where hydrogen alone would darken it.
    LineSumLuminance,
    /// A super luminance: luminance, red, green and blue added together
    /// ([`Document::add_sum`]), which replace the lightness of what is
    /// beneath. The sum has less noise than the luminance stack alone.
    SuperLuminance,
    /// A synthetic luminance for a picture with no luminance stack: red,
    /// green and blue added together ([`Document::add_sum`]), which
    /// replace the lightness of what is beneath, so the lightness takes
    /// steps of its own, apart from the color's.
    ColorSumLuminance,
    /// The stars the processing tools took out of one input, white,
    /// screened over the picture.
    Stars,
    /// The stars of red, green and blue, in color, screened over the
    /// picture.
    ColorStars,
    /// The stars of hydrogen and oxygen in color, screened over the
    /// picture: red from hydrogen, blue from oxygen, green from both.
    LineStars,
    /// Narrowband inputs screened over a color picture, each in its hue.
    Lines,
    /// Red, green and blue of the set of stacks made on a comet
    /// ([`Document::comet_set`]), without their stars.
    Comet,
    /// A group with nothing in it.
    Empty,
}

impl PartKind {
    pub const ALL: [PartKind; 13] = [
        PartKind::Nebula,
        PartKind::Color,
        PartKind::Luminance,
        PartKind::SuperLuminance,
        PartKind::ColorSumLuminance,
        PartKind::LineLuminance,
        PartKind::LineSumLuminance,
        PartKind::Stars,
        PartKind::ColorStars,
        PartKind::LineStars,
        PartKind::Lines,
        PartKind::Comet,
        PartKind::Empty,
    ];

    /// The part's name, as a person reads it.
    pub fn label(self) -> &'static str {
        match self {
            PartKind::Nebula => "Nebula",
            PartKind::Color => "Color",
            PartKind::Luminance => "Luminance",
            PartKind::LineLuminance => "Luminance from Ha",
            PartKind::LineSumLuminance => "Synthetic luminance",
            PartKind::SuperLuminance => "Super luminance",
            PartKind::ColorSumLuminance => "Synthetic luminance from RGB",
            PartKind::Stars => "Stars",
            PartKind::ColorStars => "RGB stars",
            PartKind::LineStars => "Stars from Ha and OIII",
            PartKind::Lines => "Emission lines",
            PartKind::Comet => "Comet",
            PartKind::Empty => "Empty part",
        }
    }

    /// What the part does, in a sentence.
    pub fn help(self) -> &'static str {
        match self {
            PartKind::Nebula => "Narrowband inputs through a palette such as SHO or Foraxx.",
            PartKind::Color => "Red, green and blue as a color picture.",
            PartKind::Luminance => "The luminance input sets the lightness of the layers beneath.",
            PartKind::LineLuminance => {
                "Hydrogen sets most of the lightness of the layers beneath. For a narrowband picture, which has no luminance stack."
            }
            PartKind::LineSumLuminance => {
                "Ha, OIII and SII added together set most of the lightness of the layers beneath, so gas that shines through one filter alone stays bright. For a narrowband picture, which has no luminance stack. It adds an input named Synthetic luminance, which is made when the tools run."
            }
            PartKind::SuperLuminance => {
                "Luminance, red, green and blue added together set the lightness of the layers beneath. The sum has less noise than the luminance stack alone. It adds an input named Super luminance, which is made when the tools run."
            }
            PartKind::ColorSumLuminance => {
                "Red, green and blue added together set the lightness of the layers beneath, so you can sharpen and denoise the lightness apart from the color. For a picture with no luminance stack. It adds an input named Synthetic luminance from RGB, which is made when the tools run."
            }
            PartKind::Stars => {
                "The stars the processing tools removed from one input, added back over the picture."
            }
            PartKind::ColorStars => {
                "The stars of red, green and blue, in their colors, over the picture."
            }
            PartKind::LineStars => {
                "The stars of hydrogen and oxygen in color, over the picture: red from hydrogen, blue from oxygen and green from both. For a picture with no red, green and blue stacks."
            }
            PartKind::Lines => "Narrowband inputs added over a color picture, each in its own hue.",
            PartKind::Comet => {
                "Red, green and blue stacked on the comet, without their stars."
            }
            PartKind::Empty => "A group to fill by hand.",
        }
    }

    /// Whether the document's inputs can fill the part. The Comet part
    /// also needs the document to have a set made on a comet: see
    /// [`Document::part_fits`].
    pub fn fits(self, inputs: &[String]) -> bool {
        let has = |name: &str| inputs.iter().any(|input| input == name);
        match self {
            PartKind::Nebula => default_palette(&narrowband(inputs)).is_some(),
            PartKind::Color | PartKind::ColorStars => COLOR.iter().all(|name| has(name)),
            PartKind::Luminance => has(LUMINANCE),
            PartKind::LineLuminance => has(LUMINANCE_LINE),
            PartKind::LineSumLuminance => {
                super::sum_inputs(&super::line_sum_input(1), inputs).is_some()
            }
            PartKind::SuperLuminance | PartKind::ColorSumLuminance => {
                self.sum().is_some_and(|sum| super::sum_inputs(&sum, inputs).is_some())
                    // The sum of the colors alone is for a picture with no
                    // luminance stack; one with a luminance stack takes
                    // the super luminance.
                    && (self == PartKind::SuperLuminance || !has(LUMINANCE))
            }
            PartKind::Stars => !inputs.is_empty(),
            PartKind::LineStars => STAR_LINES.iter().all(|name| has(name)),
            PartKind::Lines => !narrowband(inputs).is_empty(),
            PartKind::Comet => false,
            PartKind::Empty => true,
        }
    }
}

impl PartKind {
    /// The sum of stacks the part shows as the picture's luminance, for a
    /// part that shows one, in a picture's first set of stacks.
    pub fn sum(self) -> Option<String> {
        match self {
            PartKind::LineSumLuminance => Some(super::line_sum_input(1)),
            PartKind::SuperLuminance => Some(super::sum_input(super::SUPER_LUMINANCE_LEVEL, 1)),
            PartKind::ColorSumLuminance => Some(super::sum_input(super::COLOR_SUM_LEVEL, 1)),
            _ => None,
        }
    }
}

/// The narrowband inputs among `inputs`.
pub(super) fn narrowband(inputs: &[String]) -> Vec<String> {
    inputs
        .iter()
        .filter(|input| LINES.iter().any(|(line, _)| line == input))
        .cloned()
        .collect()
}

/// The steps a recipe changes, besides the layers it makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecipeSteps {
    /// None: every step stays as it is.
    Kept,
    /// The first Stretch step of luminance, red, green and blue becomes
    /// Masked at [`MASKED_RECIPE_BACKGROUND`], and a Curves layer goes on
    /// top of the picture.
    MaskedWithCurves,
    /// The Nebula part shows only where the color picture beneath is near
    /// white, through a mask made from red, green and blue
    /// ([`Document::show_nebula_in_bright_core`]).
    NebulaInBrightCore,
    /// The two lines under a third added as light are stretched as one
    /// image and their bright center is compressed:
    ///
    /// - the first Stretch steps of hydrogen and oxygen are linked
    ///   ([`Document::link_stretches`]), so hydrogen that fills the frame
    ///   stays brighter than oxygen's empty sky;
    /// - the Nebula part gets a Multiscale HDR step that starts at
    ///   [`CENTER_COMPRESSION_STARTS_AT`].
    LinkedBaseLines,
}

/// A set of parts to start a picture from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Recipe {
    pub name: &'static str,
    /// What the recipe makes, in plain words.
    pub help: &'static str,
    /// The parts, bottom first.
    pub parts: &'static [PartKind],
    /// The steps the recipe changes.
    pub steps: RecipeSteps,
    /// The palette the Nebula part starts with. `None` is the palette that
    /// uses the most of the picture's narrowband inputs.
    pub palette: Option<&'static str>,
}

/// The palette of the recipes that add sulfur in gold over hydrogen and
/// oxygen.
pub const GOLD_PALETTE: &str = "HOO, SII in gold";

/// Where the Multiscale HDR step of a part with a line added as light
/// starts to compress. The step's own start is 0.6; screening a third line
/// on top brightens the center, so this starts lower.
pub const CENTER_COMPRESSION_STARTS_AT: f64 = 0.5;

/// How far the Color mixer step of a part with a line added as light
/// turns its Aqua range toward blue, which is the range oxygen's teal is
/// in. Half way to blue: at 1 the brightest oxygen turns violet in
/// patches.
pub const OXYGEN_TOWARD_BLUE: f64 = 0.5;

/// The amount a Star stretch starts with for stars in color over a Nebula
/// part. A new Star stretch starts at 5, which suits the stars of a color
/// picture. A narrowband field is usually deep and in the Milky Way, and
/// at 5 its stars cover the nebula; at 3 the bright stars show and the
/// faint ones stay faint.
pub const STAR_STRETCH_OVER_NEBULA: f64 = 3.0;

/// The Background a Masked stretch gets from a recipe that puts a Curves
/// layer over the picture. A new Curves layer darkens the tones under mid
/// gray, and takes a sky of 0.2 to about 0.15, where the other kinds of
/// stretch start the sky.
pub const MASKED_RECIPE_BACKGROUND: f64 = 0.2;

pub const RECIPES: [Recipe; 18] = [
    Recipe {
        name: "Narrowband",
        help: "A nebula from your narrowband filters, colored by a palette such as SHO.",
        parts: &[PartKind::Nebula],
        steps: RecipeSteps::Kept,
        palette: None,
    },
    Recipe {
        name: "Narrowband with RGB stars",
        help: "A narrowband nebula, with stars in their true colors from red, green and blue.",
        parts: &[PartKind::Nebula, PartKind::ColorStars],
        steps: RecipeSteps::Kept,
        palette: None,
    },
    Recipe {
        name: "Narrowband with its own stars",
        help: "A narrowband nebula. Its stars are taken out and put back on top, so you can adjust them separately.",
        parts: &[PartKind::Nebula, PartKind::Stars],
        steps: RecipeSteps::Kept,
        palette: None,
    },
    Recipe {
        name: "Narrowband with stars colored from Ha and OIII",
        help: "A narrowband nebula. Its stars are taken out and put back on top in color: red from hydrogen, blue from oxygen. Use it when you have no red, green and blue stacks.",
        parts: &[PartKind::Nebula, PartKind::LineStars],
        steps: RecipeSteps::Kept,
        palette: None,
    },
    Recipe {
        name: "Narrowband with sulfur in gold",
        help: "Hydrogen in red and oxygen in teal, with sulfur added on top in gold where it is bright. No green appears, so there is none to remove.",
        parts: &[PartKind::Nebula],
        steps: RecipeSteps::LinkedBaseLines,
        palette: Some(GOLD_PALETTE),
    },
    Recipe {
        name: "Narrowband with sulfur in gold and RGB stars",
        help: "Hydrogen in red, oxygen in teal and sulfur in gold where it is bright, with stars in their true colors from red, green and blue.",
        parts: &[PartKind::Nebula, PartKind::ColorStars],
        steps: RecipeSteps::LinkedBaseLines,
        palette: Some(GOLD_PALETTE),
    },
    Recipe {
        name: "Narrowband with hydrogen as luminance",
        help: "A narrowband nebula that takes most of its brightness and detail from hydrogen, usually the cleanest line. Use it when you have no luminance stack.",
        parts: &[PartKind::Nebula, PartKind::LineLuminance],
        steps: RecipeSteps::Kept,
        palette: None,
    },
    Recipe {
        name: "Narrowband with a synthetic luminance",
        help: "A narrowband nebula that takes most of its brightness and detail from Ha, OIII and SII added together. Gas that shines through one filter alone stays bright. Use it when you have no luminance stack.",
        parts: &[PartKind::Nebula, PartKind::LineSumLuminance],
        steps: RecipeSteps::Kept,
        palette: None,
    },
    Recipe {
        name: "Narrowband with a synthetic luminance and RGB stars",
        help: "A narrowband nebula that takes most of its brightness and detail from Ha, OIII and SII added together, with stars in their true colors from red, green and blue.",
        parts: &[
            PartKind::Nebula,
            PartKind::LineSumLuminance,
            PartKind::ColorStars,
        ],
        steps: RecipeSteps::Kept,
        palette: None,
    },
    Recipe {
        name: "RGB",
        help: "A color picture from red, green and blue.",
        parts: &[PartKind::Color],
        steps: RecipeSteps::Kept,
        palette: None,
    },
    Recipe {
        name: "RGB with RGB stars",
        help: "A color picture with its stars on their own layers, so you can stretch the stars and the rest separately.",
        parts: &[PartKind::Color, PartKind::ColorStars],
        steps: RecipeSteps::Kept,
        palette: None,
    },
    Recipe {
        name: "RGB with a synthetic luminance",
        help: "A color picture that takes its brightness and detail from red, green and blue added together. You can then sharpen and denoise the brightness apart from the color. Use it when you have no luminance stack.",
        parts: &[PartKind::Color, PartKind::ColorSumLuminance],
        steps: RecipeSteps::Kept,
        palette: None,
    },
    Recipe {
        name: "LRGB",
        help: "A color picture that takes its brightness and detail from luminance.",
        parts: &[PartKind::Color, PartKind::Luminance],
        steps: RecipeSteps::Kept,
        palette: None,
    },
    Recipe {
        name: "LRGB with a super luminance",
        help: "A color picture that takes its brightness and detail from luminance, red, green and blue added together. The sum has less noise than the luminance stack alone.",
        parts: &[PartKind::Color, PartKind::SuperLuminance],
        steps: RecipeSteps::Kept,
        palette: None,
    },
    Recipe {
        name: "LRGB with a Masked stretch",
        help: "LRGB that keeps the most star color. Bright stars and cores are held below white, so they keep color and detail. A Curves layer adds contrast.",
        parts: &[PartKind::Color, PartKind::Luminance],
        steps: RecipeSteps::MaskedWithCurves,
        palette: None,
    },
    Recipe {
        name: "RGB with emission lines",
        help: "A color picture with narrowband added on top, each filter in its own color.",
        parts: &[PartKind::Color, PartKind::Lines],
        steps: RecipeSteps::Kept,
        palette: None,
    },
    Recipe {
        name: "RGB with a narrowband core",
        help: "A color picture whose bright center has lost its detail. Hydrogen and oxygen fill in the center, where the color picture is near white, with RGB stars on top.",
        parts: &[PartKind::Color, PartKind::Nebula, PartKind::ColorStars],
        steps: RecipeSteps::NebulaInBrightCore,
        palette: Some(CORE_PALETTE),
    },
    Recipe {
        name: "LRGB with emission lines",
        help: "LRGB with narrowband added on top, each filter in its own color.",
        parts: &[PartKind::Color, PartKind::Lines, PartKind::Luminance],
        steps: RecipeSteps::Kept,
        palette: None,
    },
];

/// The recipe of a comet picture: the comet without its stars, and the
/// stars of the stacks made on the stars over it, each with a stretch of
/// its own.
pub const COMET_RECIPE: Recipe = Recipe {
    name: "Comet over its stars",
    help: "The comet from the stacks that follow it, with sharp stars on top from the stacks that follow the stars.",
    parts: &[PartKind::Comet, PartKind::ColorStars],
    steps: RecipeSteps::Kept,
    palette: None,
};

impl Recipe {
    /// Whether the document's inputs can fill every part.
    pub fn fits(&self, inputs: &[String]) -> bool {
        self.parts.iter().all(|part| part.fits(inputs)) && self.palette_fits(inputs)
    }

    /// The palette the recipe names for its Nebula part, if it names one.
    pub fn named_palette(&self) -> Option<&'static Palette> {
        let name = self.palette?;
        PALETTES.iter().find(|palette| palette.name == name)
    }

    /// Whether the inputs fill the palette the recipe names. A recipe that
    /// names none takes whichever palette the inputs fill.
    fn palette_fits(&self, inputs: &[String]) -> bool {
        self.named_palette().is_none_or(|palette| {
            palette
                .slots()
                .iter()
                .all(|slot| inputs.iter().any(|input| input == slot))
        })
    }

    /// What choosing the recipe changes besides the layers, as a sentence
    /// for the person choosing it. `None` when it changes no step.
    pub fn step_changes(&self) -> Option<&'static str> {
        match self.steps {
            RecipeSteps::Kept if self.parts.contains(&PartKind::LineSumLuminance) => Some(
                "It also adds an input named Synthetic luminance: the narrowband stacks the picture has of Ha, OIII and SII, added together, each at a weight PSF Studio measures. The input has a Stretch step of its own. It is made when the tools run, and the part that shows it is empty until then.",
            ),
            RecipeSteps::Kept if self.parts.contains(&PartKind::SuperLuminance) => Some(
                "It also adds an input named Super luminance: the stacks the picture has of luminance, red, green and blue, added together, each at a weight PSF Studio measures. The input has a Stretch step of its own. It is made when the tools run, and the part that shows it is empty until then.",
            ),
            RecipeSteps::Kept if self.parts.contains(&PartKind::ColorSumLuminance) => Some(
                "It also adds an input named Synthetic luminance from RGB: red, green and blue added together, each at a weight PSF Studio measures. The input has a Stretch step of its own. It is made when the tools run, and the part that shows it is empty until then.",
            ),
            RecipeSteps::Kept => None,
            RecipeSteps::MaskedWithCurves => Some(
                "It also changes the first Stretch step of luminance, red, green and blue to Masked, and adds a Curves layer on top.",
            ),
            RecipeSteps::NebulaInBrightCore => Some(
                "It also makes a mask named Bright core from red, green and blue, and puts the Nebula part behind it, so the narrowband shows only where the color picture is near white.",
            ),
            RecipeSteps::LinkedBaseLines => Some(
                "It also adds a Linear fit of the lines, which brings oxygen and sulfur to hydrogen's level, and links the first Stretch steps of Ha and OIII, so the two are stretched together: the Stretch step of OIII takes the settings of the Stretch step of Ha. The Nebula part gets a Multiscale HDR step, which darkens a bright center so its detail shows, and a Color mixer step, which turns oxygen's teal toward blue.",
            ),
        }
    }
}

/// The recipes the document's inputs can fill, the one that uses the most
/// inputs first.
pub fn recipes_for(inputs: &[String]) -> Vec<&'static Recipe> {
    let mut offered: Vec<&Recipe> = RECIPES
        .iter()
        .filter(|recipe| recipe.fits(inputs))
        .collect();
    offered.sort_by_key(|recipe| std::cmp::Reverse(recipe.parts.len()));
    offered
}

/// The recipe a new picture starts from when its inputs call for one: a
/// picture with red, green and blue and with narrowband lines a palette
/// fits starts as the narrowband nebula with the stars of red, green and
/// blue over it. `None` for any other inputs, which start from the palette
/// that uses the most of them.
pub fn starting_recipe(inputs: &[String]) -> Option<&'static Recipe> {
    let has_color = COLOR
        .iter()
        .all(|name| inputs.iter().any(|input| input == name));
    let has_lines = default_palette(&narrowband(inputs)).is_some();
    (has_color && has_lines).then(|| {
        RECIPES
            .iter()
            .find(|recipe| {
                recipe.palette.is_none() && recipe.parts == [PartKind::Nebula, PartKind::ColorStars]
            })
            .expect("the recipe of a narrowband nebula with RGB stars is in the table")
    })
}

/// One layer that shows an input: where the input goes in the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    /// The input, such as `ha`.
    pub input: String,
    /// What the layer shows: the input as prepared, or a state of it such
    /// as `ha@stars`.
    pub shows: String,
    pub layer: Uuid,
    /// The group the layer is in, if any.
    pub part: Option<Uuid>,
    /// The palette slot the layer fills, when a palette made it.
    pub slot: Option<String>,
}

impl Document {
    /// The inputs of the set of stacks made on a comet that show its red,
    /// green and blue, such as `red.2`, when the document has the set and
    /// `inputs` has all three.
    pub fn comet_inputs(&self, inputs: &[String]) -> Option<BTreeMap<String, String>> {
        let set = self.comet_set?;
        COLOR
            .iter()
            .map(|name| {
                let input = super::numbered(name, set);
                inputs.contains(&input).then(|| (name.to_string(), input))
            })
            .collect()
    }

    /// Whether `inputs`, this document's, can fill a part of `kind`.
    pub fn part_fits(&self, kind: PartKind, inputs: &[String]) -> bool {
        match kind {
            PartKind::Comet => self.comet_inputs(inputs).is_some(),
            _ => kind.fits(inputs),
        }
    }

    /// Whether `inputs`, this document's, can fill every part of `recipe`.
    pub fn recipe_fits(&self, recipe: &Recipe, inputs: &[String]) -> bool {
        recipe.palette_fits(inputs)
            && recipe
                .parts
                .iter()
                .all(|kind| self.part_fits(*kind, inputs))
    }

    /// The recipes this document's `inputs` can fill, as [`recipes_for`]
    /// gives them, with the comet recipe first for a comet picture.
    pub fn recipes_for(&self, inputs: &[String]) -> Vec<&'static Recipe> {
        let mut offered = recipes_for(inputs);
        if self.recipe_fits(&COMET_RECIPE, inputs) {
            offered.insert(0, &COMET_RECIPE);
        }
        offered
    }

    /// Makes the picture a comet's: set `set` of its stacks was made on
    /// the comet. Preparing the store then places the set by the first
    /// set's stacks, made on the stars from the same frames. A new picture
    /// starts from [`COMET_RECIPE`]; `start` says whether this is one.
    /// Returns whether anything changed.
    pub fn follow_comet(&mut self, set: u32, start: bool) -> bool {
        if set < 2 || self.comet_set == Some(set) {
            return false;
        }
        self.comet_set = Some(set);
        let inputs = self.channels();
        if start && self.recipe_fits(&COMET_RECIPE, &inputs) {
            self.use_recipe(&COMET_RECIPE, &inputs);
        }
        true
    }

    /// Adds a Star removal step for the color group `band`, with
    /// StarXTerminator, unless the document has one for it.
    fn add_star_removal(&mut self, band: &str) {
        let has = self.stage(StageKind::Linear).steps.iter().any(|step| {
            step.kind.name() == flow_operations::STAR_REMOVAL && step.band.as_deref() == Some(band)
        });
        if has {
            return;
        }
        let step = super::flow::tool_step(serde_json::json!({ "provider": "sxt" })).for_band(band);
        let at = super::flow::new_tool_step_index(self, band, flow_operations::STAR_REMOVAL);
        // A step the stage refuses leaves the stars in; the comet part
        // shows them until a person adds a star removal.
        let _ = self.insert_step(StageKind::Linear, at, step);
    }

    /// The groups, bottom first. Each is a part of the picture.
    pub fn parts(&self) -> Vec<&LayerRecord> {
        self.layers()
            .iter()
            .filter(|layer| layer.source == LayerSource::Group)
            .collect()
    }

    /// Where each input goes: one route for every layer that shows an
    /// input, bottom layer first. An input with no route is not in the
    /// picture.
    pub fn routes(&self) -> Vec<Route> {
        self.layers()
            .iter()
            .filter_map(|layer| {
                let LayerSource::Band { band } = &layer.source else {
                    return None;
                };
                let input = band.stack().to_string();
                Some(Route {
                    input,
                    shows: band.clone(),
                    layer: layer.id,
                    part: layer.group,
                    slot: layer.slot.clone(),
                })
            })
            .collect()
    }

    /// Removes a part: its layers, the group, and the masks its palette
    /// made. Returns whether `part` was a group.
    pub fn remove_part(&mut self, part: Uuid) -> bool {
        if !self
            .layers()
            .iter()
            .any(|layer| layer.id == part && layer.source == LayerSource::Group)
        {
            return false;
        }
        let members: Vec<Uuid> = self.group_members(part).map(|layer| layer.id).collect();
        for layer in members {
            self.remove_layer(layer);
        }
        self.remove_layer(part);
        let masks: Vec<Uuid> = self
            .masks()
            .iter()
            .filter(|mask| mask.part == Some(part))
            .map(|mask| mask.id)
            .collect();
        for mask in masks {
            self.remove_mask(mask);
        }
        true
    }

    /// Adds an empty group on top of the layers and returns its id.
    pub fn add_group(&mut self, name: &str, blend: BlendMode) -> Uuid {
        let mut group = LayerRecord::new(name, LayerSource::Group);
        group.blend = blend;
        let id = group.id;
        self.insert_layer(usize::MAX, group)
            .expect("an empty group is a valid layer");
        id
    }

    /// Adds a layer that shows `shows` (an input, or a state of one such as
    /// `ha@stars`) on top of a part's layers, or on top of every layer when
    /// `part` is `None`. Nothing else in the document changes, so this is
    /// how an input joins a picture that is already set up.
    pub fn add_layer_showing(
        &mut self,
        shows: &str,
        part: Option<Uuid>,
        hue: f32,
        saturation: f32,
        blend: BlendMode,
    ) -> Uuid {
        let mut layer = band_layer(shows, hue, saturation, blend, self.new_layer_space());
        layer.name = self.input_layer_name(shows, layer.color.unwrap_or([1.0; 3]), blend);
        let id = layer.id;
        self.insert_layer(usize::MAX, layer)
            .expect("a layer that shows an input is valid");
        if let Some(group) = part {
            // A group's members are directly beneath it, so the group's own
            // place is the top of its members.
            if let Some(at) = self.layers().iter().position(|layer| layer.id == group) {
                self.place_layer(id, at, Some(group));
            }
        }
        id
    }

    /// The hue and blend a new layer for `shows` gets by default: a
    /// narrowband input in its line's hue, screened; red, green and blue,
    /// and what a tool made from them, in their colors; anything else, a
    /// sum of stacks included, white.
    pub fn default_tone(shows: &str) -> (f32, f32, BlendMode) {
        if shows.is_sum() {
            return (0.0, 0.0, BlendMode::Screen);
        }
        let input = shows.stack();
        match LINES.iter().find(|(line, _)| *line == input) {
            Some((_, hue)) if shows.is_stack() || shows.is_line() => (*hue, 1.0, BlendMode::Screen),
            _ => match COLOR.iter().position(|name| *name == input) {
                Some(at) => (at as f32 * 120.0, 1.0, BlendMode::Screen),
                None => (0.0, 0.0, BlendMode::Screen),
            },
        }
    }

    /// Adds a part of one kind on top of the layers, filled from `inputs`,
    /// and returns its group. `None` when the inputs cannot fill it.
    ///
    /// The first part of a document replaces what is beneath it, as the
    /// bottom of a stack does. A later Nebula or Color part does too, so a
    /// person sets its opacity or blend to mix it with what is beneath;
    /// Stars and Emission lines are screened, and Luminance sets lightness.
    pub fn add_part(&mut self, kind: PartKind, inputs: &[String]) -> Option<Uuid> {
        self.add_part_with(kind, inputs, None)
    }

    /// [`Document::add_part`], with the palette a Nebula part starts with:
    /// `None` is the palette that uses the most of the narrowband inputs.
    pub(super) fn add_part_with(
        &mut self,
        kind: PartKind,
        inputs: &[String],
        palette: Option<&'static Palette>,
    ) -> Option<Uuid> {
        if !self.part_fits(kind, inputs) {
            return None;
        }
        let group = match kind {
            PartKind::Nebula => {
                let palette = match palette {
                    Some(palette) => palette,
                    None => default_palette(&narrowband(inputs))?,
                };
                let group = self.add_group(kind.label(), BlendMode::Normal);
                self.apply_palette_in(Some(group), palette, &BTreeMap::new());
                group
            }
            PartKind::Color => {
                let group = self.add_group(kind.label(), BlendMode::Normal);
                self.apply_palette_in(Some(group), rgb(), &BTreeMap::new());
                group
            }
            PartKind::Luminance => {
                let group = self.add_group(kind.label(), BlendMode::Luminance);
                self.add_layer_showing(LUMINANCE, Some(group), 0.0, 0.0, BlendMode::Normal);
                group
            }
            PartKind::LineLuminance => {
                let group = self.add_group(kind.label(), BlendMode::Luminance);
                if let Some(layer) = self.layer_mut(group) {
                    layer.opacity = LINE_LUMINANCE_OPACITY;
                }
                self.add_layer_showing(LUMINANCE_LINE, Some(group), 0.0, 0.0, BlendMode::Normal);
                group
            }
            PartKind::LineSumLuminance => {
                let sum = self.add_line_sum(1)?;
                let group = self.add_group(kind.label(), BlendMode::Luminance);
                if let Some(layer) = self.layer_mut(group) {
                    layer.opacity = LINE_LUMINANCE_OPACITY;
                }
                self.add_layer_showing(&sum, Some(group), 0.0, 0.0, BlendMode::Normal);
                group
            }
            PartKind::SuperLuminance | PartKind::ColorSumLuminance => {
                let sum = self.add_sum(&kind.sum()?)?;
                let group = self.add_group(kind.label(), BlendMode::Luminance);
                self.add_layer_showing(&sum, Some(group), 0.0, 0.0, BlendMode::Normal);
                group
            }
            PartKind::Stars => {
                let group = self.add_group(kind.label(), BlendMode::Screen);
                // The stars of the first narrowband input, or of the first
                // input when none is narrowband. A person may change which.
                let first = narrowband(inputs)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| inputs[0].clone());
                self.add_layer_showing(
                    &stars_channel(&first),
                    Some(group),
                    0.0,
                    0.0,
                    BlendMode::Normal,
                );
                group
            }
            PartKind::ColorStars => {
                let group = self.add_group(kind.label(), BlendMode::Screen);
                let stars: BTreeMap<String, String> = COLOR
                    .iter()
                    .map(|name| (name.to_string(), stars_channel(name)))
                    .collect();
                self.apply_palette_in(Some(group), rgb(), &stars);
                // The stars of the color inputs, stretched together.
                self.add_star_stretch(&star_band(COLOR[0]));
                group
            }
            PartKind::LineStars => {
                let group = self.add_group(kind.label(), BlendMode::Screen);
                let stars: BTreeMap<String, String> = STAR_LINES
                    .iter()
                    .map(|name| (name.to_string(), stars_channel(name)))
                    .collect();
                let palette = PALETTES
                    .iter()
                    .find(|palette| palette.name == STARS_FROM_LINES_PALETTE)
                    .expect("the palette is in the table");
                self.apply_palette_in(Some(group), palette, &stars);
                // The two lines' stars, stretched together, so a star
                // keeps the ratio of its two lines, which is its color.
                self.add_star_stretch(&star_band(STAR_LINES[0]));
                group
            }
            PartKind::Lines => {
                let group = self.add_group(kind.label(), BlendMode::Screen);
                // Lines added over a color picture at full strength wash it
                // out; half is a start a person tunes from.
                if let Some(layer) = self.layer_mut(group) {
                    layer.opacity = 0.5;
                }
                let channels = self.channels();
                for input in narrowband(inputs) {
                    let (hue, saturation, blend) = Self::default_tone(&input);
                    // The line with its continuum subtracted, when the store
                    // has it: what adds only the line's own light.
                    let line = super::made_input(&input, super::Made::Line);
                    let shows = if channels.contains(&line) {
                        line
                    } else {
                        input
                    };
                    self.add_layer_showing(&shows, Some(group), hue, saturation, blend);
                }
                group
            }
            PartKind::Comet => {
                let comet = self.comet_inputs(inputs)?;
                let set = self.comet_set?;
                // The comet's stars are trails: both sets lose their
                // stars, and the stars of the set made on the stars go
                // over the comet.
                self.add_star_removal(&super::numbered("rgb", set));
                self.add_star_removal("rgb");
                let group = self.add_group(kind.label(), BlendMode::Normal);
                self.apply_palette_in(Some(group), rgb(), &comet);
                group
            }
            PartKind::Empty => self.add_group("Part", BlendMode::Normal),
        };
        Some(group)
    }

    /// Whether a part of the picture shows narrowband stacks through a
    /// palette, as a Nebula part does.
    pub(super) fn has_nebula_part(&self) -> bool {
        self.parts().iter().any(|part| {
            part.palette.as_ref().is_some_and(|used| {
                used.inputs
                    .values()
                    .any(|input| input.is_stack() && LINES.iter().any(|(line, _)| line == input))
            })
        })
    }

    /// Adds a Star stretch step for `band`, the stars of one input or of a
    /// group such as `rgb@stars`, unless the document has one for that
    /// band. It starts at the amount a new one starts with
    /// ([`super::starting_settings`]), or at [`STAR_STRETCH_OVER_NEBULA`]
    /// when the picture has a Nebula part. With it a group's stars are one
    /// linked display layer, as PSF Guard's RGB stars are.
    pub fn add_star_stretch(&mut self, band: &str) {
        let has = self.stage(StageKind::Stretch).steps.iter().any(|step| {
            step.kind.name() == flow_operations::STAR_STRETCH && step.band.as_deref() == Some(band)
        });
        if has {
            return;
        }
        let mut settings = super::starting_settings(flow_operations::STAR_STRETCH);
        if self.has_nebula_part() {
            settings[super::AMOUNT] = serde_json::json!(STAR_STRETCH_OVER_NEBULA);
        }
        let mut step = StepRecord::new(StepKind::Operation {
            operation: flow_operations::STAR_STRETCH.to_string(),
            accepts: crate::image_steps::Accepts::Linear,
            settings,
        });
        step.band = Some(band.to_string());
        // A step the stage refuses leaves the stars with their inputs'
        // stretch, which is what they had.
        let _ = self.insert_step(StageKind::Stretch, usize::MAX, step);
    }

    /// Replaces the layers that show inputs, and every group, with a
    /// recipe's parts. Adjustment layers stay, in no group, above the new
    /// parts. Returns whether the inputs can fill the recipe; when they
    /// cannot, nothing changes.
    pub fn use_recipe(&mut self, recipe: &Recipe, inputs: &[String]) -> bool {
        if !self.recipe_fits(recipe, inputs) {
            return false;
        }
        let gone: Vec<Uuid> = self
            .layers()
            .iter()
            .filter(|layer| matches!(layer.source, LayerSource::Band { .. } | LayerSource::Group))
            .map(|layer| layer.id)
            .collect();
        for id in gone {
            self.remove_layer(id);
        }
        // The masks a palette or a recipe made for a part go with the
        // parts.
        let palette_masks: Vec<Uuid> = self
            .masks()
            .iter()
            .filter(|mask| !mask.slots.is_empty() || mask.part.is_some())
            .map(|mask| mask.id)
            .collect();
        for id in palette_masks {
            self.remove_mask(id);
        }
        self.palette = None;
        // The link a recipe made between hydrogen and oxygen goes with
        // that recipe. A link a person changed since, such as one that
        // takes in sulfur, is the person's and stays.
        let linked_before = self
            .recipe
            .as_deref()
            .and_then(|name| RECIPES.iter().find(|known| known.name == name))
            .is_some_and(|before| before.steps == RecipeSteps::LinkedBaseLines);
        if linked_before
            && recipe.steps != RecipeSteps::LinkedBaseLines
            && self.stretch_links() == [BASE_LINES.map(str::to_string).to_vec()]
        {
            self.unlink_stretch(BASE_LINES[1]);
        }
        self.recipe = Some(recipe.name.to_string());
        // A Star stretch belongs to a part of stars in color: the RGB
        // stars part, or the Stars from Ha and OIII part. One whose part
        // the recipe does not make goes.
        let adds_color_stars = recipe.parts.contains(&PartKind::ColorStars)
            || (recipe.parts.contains(&PartKind::Color)
                && ["red", "green", "blue"]
                    .iter()
                    .all(|name| self.channels().contains(&stars_channel(name))));
        let mut kept_bands = Vec::new();
        if adds_color_stars {
            kept_bands.push(star_band(COLOR[0]));
        }
        if recipe.parts.contains(&PartKind::LineStars) {
            kept_bands.push(star_band(STAR_LINES[0]));
        }
        let star_stretch: Vec<Uuid> = self
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .filter(|step| {
                step.kind.name() == flow_operations::STAR_STRETCH
                    && !step
                        .band
                        .as_ref()
                        .is_some_and(|band| kept_bands.contains(band))
            })
            .map(|step| step.id)
            .collect();
        for id in star_stretch {
            self.remove_step(id);
        }
        // A color picture whose inputs lost their stars to a star removal
        // gets them back: the stars of red, green and blue on top.
        let channels = self.channels();
        let color_stars = ["red", "green", "blue"]
            .iter()
            .all(|name| channels.contains(&stars_channel(name)));
        let mut parts = recipe.parts.to_vec();
        if parts.contains(&PartKind::Color) && !parts.contains(&PartKind::ColorStars) && color_stars
        {
            parts.push(PartKind::ColorStars);
        }
        let kept = self.layers().len();
        let mut made = 0;
        let mut nebula = None;
        for kind in &parts {
            let Some(group) = self.add_part_with(*kind, inputs, recipe.named_palette()) else {
                continue;
            };
            if *kind == PartKind::Nebula {
                nebula = Some(group);
            }
            // The part goes beneath the adjustment layers that stayed.
            let members = self.group_members(group).count();
            self.place_layer(group, made, None);
            made += members + 1;
        }
        debug_assert_eq!(self.layers().len(), kept + made);
        // A sum of stacks belongs to the part that shows it. One that no
        // layer shows after the recipe goes, with its steps.
        for sum in PartKind::ALL.into_iter().filter_map(PartKind::sum) {
            let shown = self
                .layers()
                .iter()
                .any(|layer| matches!(&layer.source, LayerSource::Band { band } if *band == sum));
            if !shown {
                self.remove_sum(&sum);
            }
        }
        match recipe.steps {
            RecipeSteps::Kept => {}
            RecipeSteps::MaskedWithCurves => {
                self.use_masked_stretches();
            }
            RecipeSteps::LinkedBaseLines => self.link_base_lines(nebula),
            RecipeSteps::NebulaInBrightCore => self.show_nebula_in_bright_core(nebula),
        }
        true
    }

    /// Puts `part`, the Nebula part a recipe just made, behind a new mask
    /// of where the color picture is near white.
    ///
    /// The mask is the product of the stretched red, green and blue, so it
    /// is near 1 only where all three are bright: 0.73 where each is 0.9,
    /// 0.13 where each is 0.5, and next to nothing in the sky. It is
    /// smoothed as far as the Smoothing slider goes, so the part's edge
    /// does not show. A person changes its Reach, or paints on it.
    fn show_nebula_in_bright_core(&mut self, part: Option<Uuid>) {
        let Some(part) = part else { return };
        let mask = self.add_mask(SharedMask {
            name: BRIGHT_CORE_MASK.to_string(),
            shape: MaskShape::Value,
            smoothing: BRIGHT_CORE_SMOOTHING,
            part: Some(part),
            ..SharedMask::new(COLOR.iter().map(|name| name.to_string()).collect())
        });
        if let Some(group) = self.layer_mut(part) {
            group.mask = Some(MaskRecord::Shared {
                mask,
                inverted: false,
            });
        }
    }

    /// Fits the lines to hydrogen and links the first Stretch steps of
    /// hydrogen and oxygen, so oxygen takes hydrogen's stretch settings and
    /// the two are stretched as one image.
    ///
    /// The fit comes first because the link alone leaves oxygen as much
    /// fainter than hydrogen as it was captured: the picture is red, with
    /// no teal. Fitted, the two are at one level before the one stretch,
    /// and oxygen shows where it is the stronger line.
    ///
    /// A group that has a Linear fit keeps it, and two inputs that are
    /// linked with each other already stay as they are, so choosing the
    /// recipe twice changes nothing the second time.
    ///
    /// `part`, the Nebula part the recipe just made, gets a Multiscale HDR
    /// step for its bright center and a Color mixer step that turns
    /// oxygen's teal toward blue. The hue is moved after the layers are
    /// combined: a bluer oxygen layer adds to violet where hydrogen's red
    /// is bright too.
    fn link_base_lines(&mut self, part: Option<Uuid>) {
        let base = BASE_LINES.map(str::to_string);
        self.add_linear_fit(&base[0]);
        if !self.stretch_linked_with(&base[0]).contains(&base[1]) {
            self.link_stretches(&base);
        }
        let Some(part) = part else { return };
        let Some(group) = self.layer_mut(part) else {
            return;
        };
        let has = |group: &LayerRecord, operation: &str| {
            group.steps.iter().any(|step| step.kind.name() == operation)
        };
        let mut added = Vec::new();
        if !has(group, step_operations::MULTISCALE_HDR) {
            let mut settings = super::starting_settings(step_operations::MULTISCALE_HDR);
            settings["starts_at"] = serde_json::json!(CENTER_COMPRESSION_STARTS_AT);
            added.push((step_operations::MULTISCALE_HDR, settings));
        }
        if !has(group, step_operations::COLOR_MIXER) {
            let mut settings = super::starting_settings(step_operations::COLOR_MIXER);
            settings["aqua_hue"] = serde_json::json!(OXYGEN_TOWARD_BLUE);
            added.push((step_operations::COLOR_MIXER, settings));
        }
        for (operation, settings) in added {
            group.steps.push(StepRecord::new(StepKind::Operation {
                operation: operation.to_string(),
                accepts: crate::image_steps::Accepts::Display,
                settings,
            }));
        }
    }

    /// Adds a Linear fit step that fits the group of stacks `input` is in
    /// to `input`, unless the group has a Linear fit or the picture has
    /// fewer than two of the group's stacks.
    fn add_linear_fit(&mut self, input: &str) {
        let Some((group, _)) = super::input_group_of(input) else {
            return;
        };
        let mut settings = super::starting_settings(flow_operations::LINEAR_FIT);
        settings[super::FIT_REFERENCE_KEY] = serde_json::json!(input);
        let fits =
            super::fit_reference(&group, &settings, &self.channels()).as_deref() == Some(input);
        let has = self.stage(StageKind::Linear).steps.iter().any(|step| {
            step.kind.name() == flow_operations::LINEAR_FIT
                && step.band.as_deref() == Some(group.as_str())
        });
        if !fits || has {
            return;
        }
        let step = StepRecord::new(StepKind::Operation {
            operation: flow_operations::LINEAR_FIT.to_string(),
            accepts: crate::image_steps::Accepts::Linear,
            settings,
        });
        // A document that refuses the step keeps the link, and the person
        // adds the fit.
        let _ = self.add_step(&StepTarget::InputGroup(group), step, &InHand::default());
    }

    /// Makes the first Stretch step of luminance, red, green and blue a
    /// Masked stretch at [`MASKED_RECIPE_BACKGROUND`], and puts a Curves
    /// layer on top of the picture. A sum of those stacks that the picture
    /// has as an input, such as a super luminance, gets the same stretch.
    /// Returns the inputs whose stretch changed and whether a Curves layer
    /// was added.
    ///
    /// A first stretch that is Masked already keeps its settings, an input
    /// with no Stretch step gets none, and a picture that has a Curves
    /// layer in no group gets no second one. So choosing the recipe twice
    /// changes nothing the second time.
    pub(super) fn use_masked_stretches(&mut self) -> (Vec<String>, bool) {
        let mut masked = super::starting_stretch("masked");
        masked["target_background"] = serde_json::json!(MASKED_RECIPE_BACKGROUND);
        let mut changed = Vec::new();
        for band in masked_stretch_inputs() {
            let first = self
                .stage(StageKind::Stretch)
                .steps
                .iter()
                .find(|step| {
                    step.kind.name() == flow_operations::STRETCH
                        && step.band.as_deref() == Some(band.as_str())
                })
                .and_then(|step| match &step.kind {
                    StepKind::Operation { settings, .. } => Some((step.id, settings.clone())),
                    _ => None,
                });
            if let Some((id, mut settings)) = first
                && settings["model"]["type"] != "masked"
            {
                settings["model"] = masked.clone();
                self.set_step_settings(id, settings);
                changed.push(band);
            }
        }
        let has_curves = self.has_curves_on_top();
        if !has_curves {
            let curves = super::step_operations::CURVES;
            let step = StepRecord::new(StepKind::Operation {
                operation: curves.to_string(),
                accepts: crate::image_steps::Accepts::Display,
                settings: super::starting_settings(curves),
            });
            // On top of every layer, where it adds contrast to the whole
            // picture. A document that refuses the layer keeps the
            // stretches, and the person adds the contrast.
            let _ = self.add_step(&StepTarget::Beneath(None), step, &InHand::default());
        }
        (changed, !has_curves && self.has_curves_on_top())
    }

    /// Whether the picture has a Curves layer in no group.
    pub(super) fn has_curves_on_top(&self) -> bool {
        let curves = super::step_operations::CURVES;
        self.layers().iter().any(|layer| {
            layer.group.is_none()
                && matches!(&layer.source, LayerSource::Adjust { step } if step.kind.name() == curves)
        })
    }
}

/// The inputs whose first Stretch step a Masked recipe changes: luminance,
/// red, green and blue, and the sums named for luminance and for red.
pub(super) fn masked_stretch_inputs() -> Vec<String> {
    std::iter::once(LUMINANCE)
        .chain(COLOR)
        .map(str::to_string)
        .chain([
            super::sum_input(super::SUPER_LUMINANCE_LEVEL, 1),
            super::sum_input(super::COLOR_SUM_LEVEL, 1),
        ])
        .collect()
}

/// The two lines a gold recipe links: the lines under the one added as
/// light.
const BASE_LINES: [&str; 2] = ["ha", "oiii"];

/// The line the Luminance from Ha part shows.
pub(super) const LUMINANCE_LINE: &str = "ha";

/// The opacity of the Luminance from Ha part and of the Synthetic
/// luminance part. At 1 the picture's lightness is hydrogen's alone, or the
/// sum's, and gas that shines only in another line goes dark under
/// hydrogen; under 1 some of the colors' own lightness stays.
pub const LINE_LUMINANCE_OPACITY: f32 = 0.7;

/// The name of the mask of where the color picture is near white.
pub const BRIGHT_CORE_MASK: &str = "Bright core";

/// How far the Bright core mask is smoothed, in pixels: as far as the
/// Smoothing slider goes.
const BRIGHT_CORE_SMOOTHING: f32 = 32.0;

/// The palette of a narrowband core in a color picture: hydrogen toward
/// red and oxygen toward blue-green, near the colors the same gas has in
/// red, green and blue.
const CORE_PALETTE: &str = "HOO, red and teal";

/// The two lines whose stars the Stars from Ha and OIII part colors.
pub(super) const STAR_LINES: [&str; 2] = ["ha", "oiii"];

/// The band of a Star stretch for the stars of `input`: the stars of the
/// group of stacks `input` is in, such as `rgb@stars`, so the group's
/// stars are stretched together; the input's own stars when it is in no
/// group.
pub(super) fn star_band(input: &str) -> String {
    let stars = stars_channel(input);
    super::input_group_of(&stars).map_or(stars, |(band, _)| band)
}

fn rgb() -> &'static Palette {
    PALETTES
        .iter()
        .find(|palette| palette.name == "RGB")
        .expect("the RGB palette is in the table")
}

/// How far the comet set's GHS stretches, as a first stretch's stretch
/// factor, and how strongly it brings up the sky near its symmetry point.
const COMET_STRETCH_FACTOR: f64 = 7.0;
const COMET_LOCAL_INTENSITY: f64 = 2.0;

/// Where the comet set's GHS turns straight, as a share of its white: the
/// head above it keeps its gradient to the nucleus.
const COMET_PROTECT_HIGHLIGHTS: f64 = 0.08;

/// A GHS stretch for a comet's head: its white point at the input's
/// brightest sample, `brightest`, and its symmetry point at the sky, `sky`,
/// both where the input's stretch range's white is 1. A range set by a
/// percentile of a starless sky ends just above the sky, and a stretch to
/// that white draws the whole head at or near one value.
pub fn comet_head_stretch(brightest: f64, sky: f64) -> Option<serde_json::Value> {
    if !(brightest.is_finite() && sky.is_finite() && brightest > 1.0) {
        return None;
    }
    let symmetry = (sky.max(0.0) / brightest).clamp(0.0, 0.5);
    Some(serde_json::json!({
        "model": {
            "type": "ghs",
            "stretch_factor": COMET_STRETCH_FACTOR,
            "local_intensity": COMET_LOCAL_INTENSITY,
            "symmetry_point": symmetry,
            "protect_shadows": 0.0,
            "protect_highlights": COMET_PROTECT_HIGHLIGHTS.max(2.0 * symmetry),
            "black": 0.0,
            "white": brightest,
        },
        "color_strategy": "linked",
    }))
}

impl Document {
    /// Gives every input of the comet set one stretch,
    /// [`comet_head_stretch`]'s, from `reach`: each input's brightest
    /// sample and sky in its stretch range, by input. The stretch reaches
    /// the brightest of them all, from their average sky. One curve for
    /// every channel keeps the colors color calibration gave them; a white
    /// point at each channel's own brightest would tint the comet and its
    /// sky with the channel whose head is faintest. The input's first
    /// Stretch step takes it, or a new one when it has none. Returns whether
    /// anything changed.
    pub fn stretch_comet_heads(&mut self, reach: &BTreeMap<String, (f64, f64)>) -> bool {
        let Some(comet) = self.comet_inputs(&self.channels()) else {
            return false;
        };
        let reached: Vec<(f64, f64)> = comet
            .values()
            .filter_map(|input| reach.get(input).copied())
            .collect();
        if reached.is_empty() {
            return false;
        }
        let brightest = reached
            .iter()
            .map(|(brightest, _)| *brightest)
            .fold(f64::NEG_INFINITY, f64::max);
        let sky = reached.iter().map(|(_, sky)| sky).sum::<f64>() / reached.len() as f64;
        let Some(settings) = comet_head_stretch(brightest, sky) else {
            return false;
        };
        let mut changed = false;
        for input in comet.values() {
            if !reach.contains_key(input) {
                continue;
            }
            let settings = settings.clone();
            let first = self
                .stage(StageKind::Stretch)
                .steps
                .iter()
                .find(|step| {
                    step.enabled
                        && step.kind.name() == flow_operations::STRETCH
                        && step.band.as_deref() == Some(input.as_str())
                })
                .map(|step| step.id);
            match first {
                Some(id) => {
                    self.set_step_settings(id, settings);
                    changed = true;
                }
                None => {
                    let mut step = StepRecord::new(StepKind::Operation {
                        operation: flow_operations::STRETCH.to_string(),
                        accepts: crate::image_steps::Accepts::Linear,
                        settings,
                    });
                    step.band = Some(input.clone());
                    changed |= self.insert_step(StageKind::Stretch, 0, step).is_ok();
                }
            }
        }
        changed
    }

    /// Masks the stars over a comet where they hold pieces of the comet:
    /// along each path its nucleus drew across the stacks made on the
    /// stars, and around the nucleus, where a star removal takes parts of
    /// the coma for stars. Each is cleared within its radius and eases back
    /// in over half as far again, as Seiza's own comet composite does. The
    /// group that shows the stars of red, green and blue takes the mask,
    /// unless it has one. Returns whether it took the mask.
    pub fn mask_comet_paths(&mut self, marks: &crate::stacked_comet::CometMarks) -> bool {
        let stars: Vec<String> = COLOR.iter().map(|name| stars_channel(name)).collect();
        let Some(group) = self
            .layers()
            .iter()
            .find(|layer| {
                layer.source == LayerSource::Group
                    && layer.mask.is_none()
                    && layer.palette.as_ref().is_some_and(|palette| {
                        stars
                            .iter()
                            .all(|input| palette.inputs.values().any(|shown| shown == input))
                    })
            })
            .map(|layer| layer.id)
        else {
            return false;
        };
        // Cleared within the radius, then easing back over half as far
        // again: a brush of 1.5 times the radius, two thirds of it hard.
        let clear = |points: Vec<[f32; 2]>, radius: f64| super::Stroke {
            points,
            radius: (1.5 * radius) as f32,
            hardness: 2.0 / 3.0,
            mode: super::StrokeMode::Subtract,
            opacity: Some(1.0),
        };
        let point = |(x, y): (f64, f64)| [x as f32, y as f32];
        let mut strokes: Vec<super::Stroke> = marks
            .paths
            .iter()
            .filter(|path| !path.is_empty())
            .map(|path| clear(path.iter().copied().map(point).collect(), marks.path_radius))
            .collect();
        strokes.push(clear(vec![point(marks.nucleus)], marks.head_radius));
        let mask = super::document::MaskRecord::Painted(super::PaintedMask {
            // Everything past a line left of the picture: the whole picture.
            gradients: vec![super::MaskGradient::linear([-2.0, 0.0], [-1.0, 0.0])],
            strokes,
            blur: 0.0,
        });
        let Some(layer) = self.layer_mut(group) else {
            return false;
        };
        layer.mask = Some(mask);
        true
    }
}
