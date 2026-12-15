//! Palettes: how a document's inputs become the layers of the picture.
//!
//! An input is a channel stack, such as Ha or R. A layer shows one input in
//! one color, and one input may feed several layers. A palette is a starting
//! set of layers for the inputs a document has: RGB, LRGB, SHO and so on.
//! After that every layer's color is the person's to change, to any hue and
//! saturation, not only to pure red, green or blue.

use super::InputName;
use super::{
    BlendMode, Document, LayerRecord, LayerSource, MaskRecord, PaletteUse, SharedMask, StepKind,
    StepRecord,
};
use std::collections::BTreeMap;

/// One layer a palette makes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaletteLayer {
    /// The slot the layer shows. A slot is named after the input it shows
    /// unless a person gives it another: PSF Guard's role name, such as
    /// `ha`.
    pub channel: &'static str,
    /// The layer's hue in degrees: 0 is red, 120 green, 240 blue.
    pub hue: f32,
    /// From 0, gray, to 1, the pure hue.
    pub saturation: f32,
    pub blend: BlendMode,
    /// Where the layer shows, when that follows the inputs' signal. `None`
    /// is everywhere.
    pub mask: Option<PaletteMask>,
    /// The black point the layer starts with, as a Black point step of its
    /// own: the layer's values at or beneath it are left out of the
    /// picture. 0 is none.
    pub black: f32,
    /// The contrast the layer starts with, as a Curves step of its own
    /// after the Black point: that step's amount. 0 is none.
    pub contrast: f32,
}

/// A palette layer's mask: the shared mask of these slots, computed at each
/// pixel as the power of inverted pixels of the product of the slots'
/// stretched samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaletteMask {
    /// The slots multiplied.
    pub inputs: &'static [&'static str],
    /// Whether the layer shows where the product is weak.
    pub inverted: bool,
}

/// A starting set of layers, bottom first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// The palette's name, as a person reads it.
    pub name: &'static str,
    pub layers: &'static [PaletteLayer],
}

const fn tint(channel: &'static str, hue: f32, saturation: f32) -> PaletteLayer {
    PaletteLayer {
        channel,
        hue,
        saturation,
        blend: BlendMode::Add,
        mask: None,
        black: 0.0,
        contrast: 0.0,
    }
}

/// A line added as light over the layers beneath it: screened in this hue,
/// and only where it is brighter than `black`, with more contrast above
/// that. The layers beneath keep their colors where the line is faint.
const fn light(channel: &'static str, hue: f32, saturation: f32, black: f32) -> PaletteLayer {
    PaletteLayer {
        channel,
        hue,
        saturation,
        blend: BlendMode::Screen,
        mask: None,
        black,
        contrast: ADDED_LINE_CONTRAST,
    }
}

/// The hue, saturation and black point a third line added as light starts
/// with. Gold sits between the red and the teal of the two lines beneath
/// it. A saturation under 1 keeps the line's brightest parts below a
/// clipped color. The black point is above where a stretch puts the sky
/// (0.15), so the line's sky adds no color to the picture's.
const ADDED_LINE: (f32, f32, f32) = (47.0, 0.8, 0.25);

/// The amount of the Curves step a line added as light starts with: the
/// amount a new Curves step has. It darkens the line's fainter parts and
/// brightens its ridges, so the added color stays on the line's brightest
/// structure and the layers beneath keep their colors around it.
const ADDED_LINE_CONTRAST: f32 = 0.5;

/// A tint that shows where the product of `inputs` is strong, or where it
/// is weak when `inverted`.
const fn where_strong(
    channel: &'static str,
    hue: f32,
    inputs: &'static [&'static str],
    inverted: bool,
) -> PaletteLayer {
    PaletteLayer {
        channel,
        hue,
        saturation: 1.0,
        blend: BlendMode::Add,
        mask: Some(PaletteMask { inputs, inverted }),
        black: 0.0,
        contrast: 0.0,
    }
}

const LUMINANCE: PaletteLayer = PaletteLayer {
    channel: "luminance",
    hue: 0.0,
    saturation: 0.0,
    blend: BlendMode::Luminance,
    mask: None,
    black: 0.0,
    contrast: 0.0,
};

/// The palette that takes green from both hydrogen and oxygen.
pub const STARS_FROM_LINES_PALETTE: &str = "HOO, green from both";

/// The palettes Studio offers. A document is offered those whose inputs it
/// has.
pub const PALETTES: [Palette; 18] = [
    Palette {
        name: "RGB",
        layers: &[
            tint("red", 0.0, 1.0),
            tint("green", 120.0, 1.0),
            tint("blue", 240.0, 1.0),
        ],
    },
    Palette {
        name: "LRGB",
        layers: &[
            tint("red", 0.0, 1.0),
            tint("green", 120.0, 1.0),
            tint("blue", 240.0, 1.0),
            LUMINANCE,
        ],
    },
    Palette {
        name: "SHO",
        layers: &[
            tint("sii", 0.0, 1.0),
            tint("ha", 120.0, 1.0),
            tint("oiii", 240.0, 1.0),
        ],
    },
    Palette {
        name: "SHO, gold and teal",
        layers: &[
            tint("sii", 18.0, 1.0),
            tint("ha", 45.0, 0.9),
            tint("oiii", 195.0, 1.0),
        ],
    },
    // Orange for the hydrogen and sulfur, blue for the oxygen: the other
    // common tinted look of SHO beside gold and teal.
    Palette {
        name: "SHO, orange and blue",
        layers: &[
            tint("sii", 12.0, 1.0),
            tint("ha", 35.0, 0.9),
            tint("oiii", 215.0, 1.0),
        ],
    },
    Palette {
        name: "HSO",
        layers: &[
            tint("ha", 0.0, 1.0),
            tint("sii", 120.0, 1.0),
            tint("oiii", 240.0, 1.0),
        ],
    },
    // The other orders of the three lines. A palette's name gives the
    // inputs shown as red, green and blue, in that order.
    Palette {
        name: "SOH",
        layers: &[
            tint("sii", 0.0, 1.0),
            tint("oiii", 120.0, 1.0),
            tint("ha", 240.0, 1.0),
        ],
    },
    Palette {
        name: "HOS",
        layers: &[
            tint("ha", 0.0, 1.0),
            tint("oiii", 120.0, 1.0),
            tint("sii", 240.0, 1.0),
        ],
    },
    Palette {
        name: "OSH",
        layers: &[
            tint("oiii", 0.0, 1.0),
            tint("sii", 120.0, 1.0),
            tint("ha", 240.0, 1.0),
        ],
    },
    Palette {
        name: "OHS",
        layers: &[
            tint("oiii", 0.0, 1.0),
            tint("ha", 120.0, 1.0),
            tint("sii", 240.0, 1.0),
        ],
    },
    Palette {
        name: "HOO",
        layers: &[tint("ha", 0.0, 1.0), tint("oiii", 180.0, 1.0)],
    },
    Palette {
        name: "HOO, red and teal",
        layers: &[tint("ha", 8.0, 1.0), tint("oiii", 190.0, 0.9)],
    },
    Palette {
        name: "HOO, orange and blue",
        layers: &[tint("ha", 22.0, 1.0), tint("oiii", 212.0, 0.95)],
    },
    // Red from hydrogen and blue from oxygen, with green from both: 0.3 of
    // hydrogen and 0.7 of oxygen. Where the two lines are equal the result
    // is white, so stars of two lines come out near the colors they have
    // in red, green and blue. The Stars from Ha and OIII part uses it.
    Palette {
        name: STARS_FROM_LINES_PALETTE,
        layers: &[tint("ha", 18.0, 1.0), tint("oiii", 198.0, 1.0)],
    },
    // The Foraxx palettes mix inputs by their signal at each pixel. Red of
    // SHO is SII where OIII is strong and Ha elsewhere; green is Ha where
    // both Ha and OIII are strong and OIII elsewhere; blue is OIII. They
    // are meant for stretched, starless inputs.
    Palette {
        name: "SHO, Foraxx",
        layers: &[
            where_strong("sii", 0.0, &["oiii"], false),
            where_strong("ha", 0.0, &["oiii"], true),
            where_strong("ha", 120.0, &["ha", "oiii"], false),
            where_strong("oiii", 120.0, &["ha", "oiii"], true),
            tint("oiii", 240.0, 1.0),
        ],
    },
    Palette {
        name: "HOO, Foraxx",
        layers: &[
            tint("ha", 0.0, 1.0),
            where_strong("ha", 120.0, &["ha", "oiii"], false),
            where_strong("oiii", 120.0, &["ha", "oiii"], true),
            tint("oiii", 240.0, 1.0),
        ],
    },
    // Two lines as a red and teal picture, and the third added over it as
    // gold light where the third is bright. Unlike Foraxx, the gold follows
    // the third line itself, and the two lines beneath keep their colors
    // everywhere else. No layer is green, so no green is left to reduce.
    // Neither of the two lines beneath has a black point. The recipes fit
    // oxygen to hydrogen, which brings the two skies to one level, and
    // link the two stretches, so red and teal add to a neutral sky and the
    // faint hydrogen around the object stays red above it.
    Palette {
        name: "HOO, SII in gold",
        layers: &[
            tint("ha", 0.0, 1.0),
            tint("oiii", 180.0, 1.0),
            light("sii", ADDED_LINE.0, ADDED_LINE.1, ADDED_LINE.2),
        ],
    },
    // The same with sulfur as the red: for a field where hydrogen is
    // everywhere and the sulfur has the structure worth showing in red.
    Palette {
        name: "SOO, Ha in gold",
        layers: &[
            tint("sii", 0.0, 1.0),
            tint("oiii", 180.0, 1.0),
            light("ha", ADDED_LINE.0, ADDED_LINE.1, ADDED_LINE.2),
        ],
    },
];

/// The palettes whose inputs are all among `channels`.
pub fn palettes_for(channels: &[String]) -> Vec<&'static Palette> {
    PALETTES
        .iter()
        .filter(|palette| {
            palette
                .layers
                .iter()
                .all(|layer| channels.iter().any(|channel| channel == layer.channel))
        })
        .collect()
}

impl Palette {
    /// The palette's slots: the inputs its layers show and its masks read,
    /// before a person gives a slot another input.
    pub fn slots(&self) -> Vec<&'static str> {
        let mut slots: Vec<&'static str> = self
            .layers
            .iter()
            .flat_map(|layer| {
                let masked = layer.mask.map_or(&[][..], |mask| mask.inputs);
                [layer.channel].into_iter().chain(masked.iter().copied())
            })
            .collect();
        slots.sort_unstable();
        slots.dedup();
        slots
    }
}

/// The palette a new document starts with: the one that uses the most of
/// its inputs, and the first of those in [`PALETTES`].
pub fn default_palette(channels: &[String]) -> Option<&'static Palette> {
    let offered = palettes_for(channels);
    let most = offered.iter().map(|palette| palette.slots().len()).max()?;
    offered
        .into_iter()
        .find(|palette| palette.slots().len() == most)
}

/// An input's name as a person reads it: `Ha` for `ha`, `R` for `red`.
/// A further stack of a channel has its number: "Ha 2". For a picture with
/// a set made on a comet, use [`Document::input_label`], which names that
/// set's stacks for the comet.
pub fn channel_label(channel: &str) -> String {
    input_label(channel, None)
}

/// An input's name as a person reads it, in a picture whose set made on a
/// comet is `comet_set` ([`Document::comet_set`]): "R comet" for that set's
/// red, "R comet stars" for the stars a star removal took out of it.
/// Another further stack of a channel has its number: "Ha 2".
pub fn input_label(channel: &str, comet_set: Option<u32>) -> String {
    // The stars a star removal took out of an input, or a part it kept
    // apart from them: "Ha stars", "Ha halos".
    if let Some((input, made)) = channel.made().filter(|(_, made)| made.is_taken_out()) {
        return format!("{} {}", input_label(input, comet_set), made.word());
    }
    // An emission line with the continuum under it subtracted.
    if let Some(input) = channel.line_of() {
        return format!("{} line", input_label(input, comet_set));
    }
    // A sum of a set's stacks, named for what it adds and numbered as
    // its set is.
    if channel.is_sum() {
        let (level, number) = channel.role_and_number();
        let name = match level {
            super::SUPER_LUMINANCE_LEVEL => "Super luminance",
            super::COLOR_SUM_LEVEL => "Synthetic luminance from RGB",
            _ => "Synthetic luminance",
        };
        return match number {
            1 => name.to_string(),
            number => format!("{name} {number}"),
        };
    }
    let (role, number) = channel.role_and_number();
    if number > 1 {
        let role = input_label(role, None);
        return if comet_set == Some(number) {
            format!("{role} comet")
        } else {
            format!("{role} {number}")
        };
    }
    match channel {
        "luminance" => "L".to_string(),
        "red" => "R".to_string(),
        "green" => "G".to_string(),
        "blue" => "B".to_string(),
        "ha" => "Ha".to_string(),
        "oiii" => "OIII".to_string(),
        "sii" => "SII".to_string(),
        "nii" => "NII".to_string(),
        other => other.to_string(),
    }
}

/// The name of the bottom row of an input's group in the tree: the input
/// before any step. For a channel stack that is "Stack"; for the stars or
/// the line a tool took out of an input, it says what was taken from which
/// input, such as "Stars from Ha". For a picture with a set made on a
/// comet, use [`Document::input_stack_label`].
pub fn stack_label(channel: &str) -> String {
    input_stack_label(channel, None)
}

/// [`stack_label`] in a picture whose set made on a comet is `comet_set`:
/// "Stars from R comet".
pub fn input_stack_label(channel: &str, comet_set: Option<u32>) -> String {
    if let Some((input, made)) = channel.made().filter(|(_, made)| made.is_taken_out()) {
        return format!("{} from {}", made.title(), input_label(input, comet_set));
    }
    if let Some(input) = channel.line_of() {
        return format!("Line from {}", input_label(input, comet_set));
    }
    if channel.is_sum() {
        return match channel.role_and_number().0 {
            super::SUPER_LUMINANCE_LEVEL => "Sum of the L, R, G and B stacks",
            super::COLOR_SUM_LEVEL => "Sum of the R, G and B stacks",
            _ => "Sum of the narrowband stacks",
        }
        .to_string();
    }
    "Stack".to_string()
}

/// The color with this hue in degrees, saturation and brightest component.
pub fn color_from_hue(hue: f32, saturation: f32, value: f32) -> [f32; 3] {
    let sector = hue.rem_euclid(360.0) / 60.0;
    let chroma = value * saturation.clamp(0.0, 1.0);
    let second = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let [r, g, b] = match sector as u32 {
        0 => [chroma, second, 0.0],
        1 => [second, chroma, 0.0],
        2 => [0.0, chroma, second],
        3 => [0.0, second, chroma],
        4 => [second, 0.0, chroma],
        _ => [chroma, 0.0, second],
    };
    let floor = value - chroma;
    [r + floor, g + floor, b + floor]
}

/// A color's hue in degrees, its saturation, and its brightest component.
/// A gray has hue 0.
pub fn hue_of(color: [f32; 3]) -> (f32, f32, f32) {
    let value = color.iter().copied().fold(0.0, f32::max);
    let least = color.iter().copied().fold(f32::INFINITY, f32::min);
    let chroma = value - least;
    if value <= 0.0 || chroma <= value * 1e-4 {
        return (0.0, 0.0, value.max(0.0));
    }
    let [r, g, b] = color;
    let sector = if value == r {
        ((g - b) / chroma).rem_euclid(6.0)
    } else if value == g {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    };
    (sector * 60.0, chroma / value, value)
}

/// The share of a color's brightest light by which a channel of it in
/// another space may fall below 0 and the color still count as inside that
/// space: rounding, not a color the space lacks.
const GAMUT_TOLERANCE: f32 = 1e-3;

/// Whether a layer's color, in the working space, lies outside `space`'s
/// gamut: a screen or a file in `space` shows it less saturated.
pub fn outside_gamut(color: [f32; 3], space: seiza_compose::space::OutputSpace) -> bool {
    let light = super::layer_color::light_in(color, space);
    let brightest = light.iter().copied().fold(0.0_f32, f32::max);
    light
        .iter()
        .any(|channel| *channel < -GAMUT_TOLERANCE * brightest.max(f32::MIN_POSITIVE))
}

/// A layer's color brought inside `space`'s gamut as a screen or a file in
/// `space` shows it: desaturated toward the gray of its own luminance until
/// no channel is negative, which keeps its luminance. This is Seiza's
/// mapping for every pixel on the canvas and in exported files
/// (`seiza_compose::space::within_gamut`), so a pixel lit by this layer
/// alone looks the same before and after. A pixel the layer shares with
/// others changes: the color gains the other primaries, which add to every
/// pixel the layer lights. A color inside stays as it is.
pub fn within_gamut(color: [f32; 3], space: seiza_compose::space::OutputSpace) -> [f32; 3] {
    use super::layer_color::{from_light_in, light_in};
    if !outside_gamut(color, space) {
        return color;
    }
    let mapped = seiza_compose::space::within_gamut(light_in(color, space), space.luma_weights());
    from_light_in(mapped, space)
}

/// The everyday word for a color, for a layer's name: by its hue as a
/// wide-gamut screen shows it, in Display P3, so Rec. 2020's red and P3's
/// are both red.
pub fn color_word(color: [f32; 3]) -> &'static str {
    let (hue, saturation, _) =
        super::layer_color::tone_in(color, seiza_compose::space::OutputSpace::DisplayP3);
    if saturation < 0.15 {
        return "gray";
    }
    match hue {
        hue if hue < 12.0 => "red",
        hue if hue < 35.0 => "orange",
        hue if hue < 52.0 => "gold",
        hue if hue < 70.0 => "yellow",
        hue if hue < 160.0 => "green",
        hue if hue < 200.0 => "teal",
        hue if hue < 255.0 => "blue",
        hue if hue < 290.0 => "violet",
        hue if hue < 345.0 => "magenta",
        _ => "red",
    }
}

/// The name a layer gets from what it shows: "Ha as gold", "L as
/// luminance".
pub fn layer_name(channel: &str, color: [f32; 3], blend: BlendMode) -> String {
    layer_name_of(&channel_label(channel), color, blend)
}

/// [`layer_name`] for an input that reads as `label`, such as a name a
/// person gave it ([`Document::input_label`]).
pub fn layer_name_of(label: &str, color: [f32; 3], blend: BlendMode) -> String {
    if blend == BlendMode::Luminance {
        format!("{label} as luminance")
    } else {
        format!("{label} as {}", color_word(color))
    }
}

/// A new layer that shows `channel` in the color of this hue and saturation.
/// A red, green or blue input in its own pure hue gets `primaries`' primary
/// ([`super::layer_color::primaries_in`]), so red, green and blue together
/// stay inside that space and add up to white. See
/// [`Document::new_layer_space`].
pub fn band_layer(
    channel: &str,
    hue: f32,
    saturation: f32,
    blend: BlendMode,
    primaries: seiza_compose::space::OutputSpace,
) -> LayerRecord {
    let own = ["red", "green", "blue"]
        .iter()
        .position(|role| channel.role() == *role)
        .filter(|at| {
            saturation >= 1.0 && (hue.rem_euclid(360.0) - 120.0 * *at as f32).abs() < 1e-3
        });
    let color = match own {
        Some(at) => super::layer_color::primaries_in(primaries)[at],
        None => color_from_hue(hue, saturation, 1.0),
    };
    let mut layer = LayerRecord::new(
        &layer_name(channel, color, blend),
        LayerSource::Band {
            band: channel.to_string(),
        },
    );
    layer.blend = blend;
    layer.color = Some(color);
    layer
}

/// Whether a layer of `color` showing `band` shows red, green or blue in
/// its own primary: a red input's layer of pure red, and so on.
fn is_own_primary(band: &str, color: [f32; 3]) -> bool {
    let Some(channel) = ["red", "green", "blue"]
        .iter()
        .position(|role| band.role() == *role)
    else {
        return false;
    };
    let own = color[channel];
    own > 0.0
        && (0..3)
            .filter(|other| *other != channel)
            .all(|other| color[other].abs() <= own * 1e-4)
}

/// Whether a layer shows an input as prepared, not a state of one such
/// as its stars.
fn shows_an_input(layer: &LayerRecord) -> bool {
    matches!(&layer.source, LayerSource::Band { band } if band.is_stack())
}

impl Document {
    /// The space whose primaries red, green and blue layers made now get:
    /// the picture's Color space or Rec. 2020, as
    /// [`super::layer_color::new_layer_colors`] says.
    pub fn new_layer_space(&self) -> seiza_compose::space::OutputSpace {
        super::layer_color::new_layer_colors().space(self.output_space())
    }

    /// Carries the layers' colors of a document from before format 2 from
    /// Display P3, the space they were kept in, into the working space,
    /// Rec. 2020, so the picture keeps its look. A color P3 has and Rec.
    /// 2020 lacks, a hair beyond Rec. 2020's red, is clipped as rendering
    /// it always was.
    ///
    /// A red, green or blue input's layer of its own pure primary keeps
    /// that primary, now Rec. 2020's: color calibration through filters'
    /// curves carries red, green and blue into Rec. 2020, and those layers
    /// show the result as the eye would see it.
    pub fn adopt_working_space_colors(&mut self) {
        let matrix = seiza_compose::space::WorkingSpace::DisplayP3
            .matrix_to(seiza_compose::space::WorkingSpace::Rec2020);
        let ids: Vec<uuid::Uuid> = self.layers().iter().map(|layer| layer.id).collect();
        for id in ids {
            let Some(layer) = self.layer_mut(id) else {
                continue;
            };
            let Some(color) = layer.color else {
                continue;
            };
            let keeps = match &layer.source {
                LayerSource::Band { band } => is_own_primary(band.as_str(), color),
                _ => false,
            };
            if !keeps {
                layer.color = Some(matrix.map(|row| {
                    (row[0] * color[0] + row[1] * color[1] + row[2] * color[2]).max(0.0)
                }));
            }
        }
    }

    /// Replaces the top-level layers that show an input with the palette's,
    /// each slot showing the input of the same name. Every other layer
    /// keeps its place above them. See [`Self::apply_palette_in`].
    pub fn apply_palette(&mut self, palette: &Palette) {
        self.apply_palette_in(None, palette, &BTreeMap::new());
    }

    /// Gives one slot of the top-level palette another input. See
    /// [`Self::set_palette_input_in`].
    pub fn set_palette_input(&mut self, slot: &str, input: &str) -> bool {
        self.set_palette_input_in(None, slot, input)
    }

    /// Whether the top-level layers were made from this palette and are
    /// still as many as it makes.
    pub fn uses_palette(&self, palette: &Palette) -> bool {
        self.uses_palette_in(None, palette)
    }

    /// The palette the layers of `part` were made from, with the input each
    /// slot shows. `None` for `part` is the layers in no group.
    pub fn palette_in(&self, part: Option<uuid::Uuid>) -> Option<&PaletteUse> {
        match part {
            None => self.palette.as_ref(),
            Some(id) => self
                .layers()
                .iter()
                .find(|layer| layer.id == id)?
                .palette
                .as_ref(),
        }
    }

    /// Gives one slot of a part's palette another input, and remakes the
    /// layers and the masks that show or read that slot. Each layer keeps
    /// its color, opacity, own steps and place; each shared mask keeps its
    /// reach, smoothing and touch-ups.
    ///
    /// Returns whether the part has a palette with that slot.
    pub fn set_palette_input_in(
        &mut self,
        part: Option<uuid::Uuid>,
        slot: &str,
        input: &str,
    ) -> bool {
        let Some(used) = self.palette_in(part).cloned() else {
            return false;
        };
        let Some(palette) = PALETTES.iter().find(|palette| palette.name == used.name) else {
            return false;
        };
        if !palette.slots().contains(&slot) {
            return false;
        }
        let mut inputs = used.inputs;
        inputs.insert(slot.to_string(), input.to_string());
        self.apply_palette_in(part, palette, &inputs);
        true
    }

    /// Replaces the layers of one part that show an input with the
    /// palette's. `part` is a group, or `None` for the layers in no group.
    /// `inputs` says which input each slot shows; a slot it leaves out
    /// shows the input of its own name.
    ///
    /// Only that part's layers are touched, so a document may hold several
    /// parts with a palette each, and layers a person added by hand beside
    /// them. Within the part:
    ///
    /// - The same palette again, with other inputs, keeps each layer as it
    ///   was (color, opacity, own steps, painted mask), showing its slot's
    ///   input as it is now.
    /// - Another palette gives each new layer the painted mask and own
    ///   steps of the first replaced layer that showed the same input.
    /// - Layers no palette made, such as adjustments, stars and an input a
    ///   person added, stay above the new layers in their order.
    /// - A shared mask the palette made before is kept, with its reach,
    ///   smoothing and touch-ups, and reads its slots' inputs as they are
    ///   now. One no layer uses any more goes.
    pub fn apply_palette_in(
        &mut self,
        part: Option<uuid::Uuid>,
        palette: &Palette,
        inputs: &BTreeMap<String, String>,
    ) {
        let input_of = |slot: &str| {
            inputs
                .get(slot)
                .cloned()
                .unwrap_or_else(|| slot.to_string())
        };
        let remade = self
            .palette_in(part)
            .is_some_and(|used| used.name == palette.name);
        // The palette these layers were made from, when it is another one.
        let before: Option<&'static Palette> = self
            .palette_in(part)
            .filter(|_| !remade)
            .and_then(|used| PALETTES.iter().find(|known| known.name == used.name));
        let mut replaced: Vec<LayerRecord> =
            self.palette_layers(part).into_iter().cloned().collect();
        // Where each replaced layer is in the stack, so a layer the palette
        // keeps goes back to the same place.
        let places: Vec<(uuid::Uuid, usize)> = replaced
            .iter()
            .filter_map(|layer| {
                let at = self
                    .layers()
                    .iter()
                    .position(|other| other.id == layer.id)?;
                Some((layer.id, at))
            })
            .collect();
        for layer in &replaced {
            self.remove_layer(layer.id);
        }
        // The same palette again keeps each layer it made: the layer that
        // fills the same slot, wherever a person has moved it in the part.
        // Two entries of one slot, as Foraxx has, pair in order.
        let kept: Option<Vec<LayerRecord>> = remade
            .then(|| {
                let mut left = replaced.clone();
                palette
                    .layers
                    .iter()
                    .map(|entry| {
                        let at = left
                            .iter()
                            .position(|layer| layer.slot.as_deref() == Some(entry.channel))?;
                        Some(left.remove(at))
                    })
                    .collect::<Option<Vec<_>>>()
                    .filter(|_| left.is_empty())
            })
            .flatten();
        let by_place = kept.is_some();

        // The palette's masks: one per set of slots, for this part.
        let mut masks: Vec<(&'static [&'static str], uuid::Uuid)> = Vec::new();
        for needed in palette.layers.iter().filter_map(|layer| layer.mask) {
            if masks.iter().any(|(slots, _)| *slots == needed.inputs) {
                continue;
            }
            let slots: Vec<String> = needed.inputs.iter().map(|slot| slot.to_string()).collect();
            let read: Vec<String> = needed.inputs.iter().map(|slot| input_of(slot)).collect();
            let known = self
                .masks()
                .iter()
                .find(|mask| mask.slots == slots && mask.part == part)
                .map(|mask| mask.id);
            let id = match known {
                Some(id) => {
                    let mask = self.mask_mut(id).expect("the mask was just found");
                    mask.name = SharedMask::name_for(&read);
                    mask.inputs = read;
                    // An expression names its inputs, which these replace.
                    mask.expression = None;
                    id
                }
                None => self.add_mask(SharedMask {
                    slots,
                    part,
                    ..SharedMask::new(read)
                }),
            };
            masks.push((needed.inputs, id));
        }

        let mut layers: Vec<LayerRecord> = Vec::new();
        for (at, entry) in palette.layers.iter().enumerate() {
            let input = input_of(entry.channel);
            let mut layer = band_layer(
                &input,
                entry.hue,
                entry.saturation,
                entry.blend,
                self.new_layer_space(),
            );
            layer.name =
                self.input_layer_name(&input, layer.color.unwrap_or([1.0; 3]), layer.blend);
            if by_place {
                let was = kept.as_ref().expect("checked just above")[at].clone();
                let color = was.color.unwrap_or([1.0; 3]);
                layer = LayerRecord {
                    name: self.input_layer_name(&input, color, was.blend),
                    source: layer.source,
                    ..was
                };
            } else {
                let earlier = replaced.iter().position(
                    |old| matches!(&old.source, LayerSource::Band { band } if *band == input),
                );
                if let Some(earlier) = earlier {
                    let old = replaced.remove(earlier);
                    layer.steps = old.steps;
                    layer.clipped = old.clipped;
                    layer.mask = old.mask;
                    // A black point or a contrast the palette before this
                    // one gave the layer's slot belongs to that palette.
                    let gave = before.and_then(|before| entry_of(before, old.slot.as_deref()));
                    if gave.is_some_and(|gave| gave.black > 0.0) {
                        layer.steps.retain(|step| step.kind.name() != BLACK_POINT);
                    }
                    if gave.is_some_and(|gave| gave.contrast > 0.0) {
                        layer.steps.retain(|step| step.kind.name() != CURVES);
                    }
                }
                for (operation, amount) in [(BLACK_POINT, entry.black), (CURVES, entry.contrast)] {
                    if amount > 0.0 && !layer.steps.iter().any(|step| step.kind.name() == operation)
                    {
                        layer.steps.push(amount_step(operation, amount));
                    }
                }
            }
            // A painted mask, or a shared mask a person chose, is the
            // person's work and is kept. A mask this part's palette made
            // belongs to the palette.
            if let Some(MaskRecord::Shared { mask, .. }) = layer.mask {
                let made_here = self
                    .mask(mask)
                    .is_some_and(|mask| mask.part == part && !mask.slots.is_empty());
                if made_here || self.mask(mask).is_none() {
                    layer.mask = None;
                }
            }
            if let Some(needed) = entry.mask {
                let (_, mask) = masks
                    .iter()
                    .find(|(slots, _)| *slots == needed.inputs)
                    .expect("every palette mask was made above");
                layer.mask = Some(MaskRecord::Shared {
                    mask: *mask,
                    inverted: needed.inverted,
                });
            }
            layer.group = part;
            layer.slot = Some(entry.channel.to_string());
            layers.push(layer);
        }
        if !by_place {
            balance_colors(&mut layers);
            reverse_additive_runs(&mut layers);
        }
        if by_place {
            // Each kept layer goes back where it was. Put back from the
            // lowest place up, the places are those of the stack before.
            let mut back: Vec<(usize, LayerRecord)> = layers
                .into_iter()
                .map(|layer| {
                    let at = places
                        .iter()
                        .find(|(id, _)| *id == layer.id)
                        .map_or(usize::MAX, |(_, at)| *at);
                    (at, layer)
                })
                .collect();
            back.sort_by_key(|(at, _)| *at);
            for (at, layer) in back {
                self.insert_layer(at, layer)
                    .expect("a palette's layers are valid");
            }
            layers = Vec::new();
        }
        // The new layers go at the bottom of their part, in order, so what
        // else the part holds stays above them.
        for (at, layer) in layers.into_iter().enumerate() {
            let id = layer.id;
            self.insert_layer(usize::MAX, layer)
                .expect("a palette's layers are valid");
            let bottom = match part {
                None => 0,
                Some(group) => {
                    let stack = self.layers();
                    stack
                        .iter()
                        .position(|other| other.id != id && other.group == Some(group))
                        .or_else(|| stack.iter().position(|other| other.id == group))
                        .unwrap_or(0)
                }
            };
            // At the top level the palette's layers go beneath everything.
            let position = match part {
                None => at,
                Some(_) => bottom + at,
            };
            self.place_layer(id, position, part);
        }
        // A mask this part's palette made before, which no layer uses now,
        // goes.
        let unused: Vec<uuid::Uuid> = self
            .masks()
            .iter()
            .filter(|mask| !mask.slots.is_empty() && mask.part == part)
            .filter(|mask| !self.mask_in_use(mask.id))
            .map(|mask| mask.id)
            .collect();
        for id in unused {
            self.remove_mask(id);
        }
        let used = PaletteUse {
            name: palette.name.to_string(),
            inputs: palette
                .slots()
                .into_iter()
                .map(|slot| (slot.to_string(), input_of(slot)))
                .collect(),
        };
        match part {
            None => self.palette = Some(used),
            Some(id) => {
                if let Some(group) = self.layer_mut(id) {
                    group.palette = Some(used);
                }
            }
        }
    }

    /// The layers of a part that a palette replaces when it is applied
    /// there: those a palette made. In a part no palette has made layers
    /// for, they are the layers that show an input as prepared, so a first
    /// palette takes over the layers a document starts with.
    fn palette_layers(&self, part: Option<uuid::Uuid>) -> Vec<&LayerRecord> {
        let in_part = || {
            self.layers()
                .iter()
                .filter(move |layer| layer.group == part)
        };
        // A layer is the part's palette's when it fills one of that
        // palette's slots.
        let slots: Vec<&str> = self
            .palette_in(part)
            .map(|used| used.inputs.keys().map(String::as_str).collect())
            .unwrap_or_default();
        let made = |layer: &&LayerRecord| {
            layer
                .slot
                .as_deref()
                .is_some_and(|slot| slots.contains(&slot))
        };
        if in_part().any(|layer| made(&layer)) {
            in_part().filter(made).collect()
        } else {
            in_part().filter(|layer| shows_an_input(layer)).collect()
        }
    }

    /// Whether a part's layers were made from this palette and are still as
    /// many as it makes.
    pub fn uses_palette_in(&self, part: Option<uuid::Uuid>, palette: &Palette) -> bool {
        let shown = self.palette_layers(part).len();
        self.palette_in(part)
            .is_some_and(|used| used.name == palette.name)
            && shown == palette.layers.len()
    }
}

/// Scales the colors of the layers that add together, so that their sum is
/// full scale in its brightest component.
///
/// A layer behind a shared mask is left out and keeps its color: such
/// layers share a color between them by their masks, so they do not add
/// together everywhere.
/// Puts each run of additive layers in reverse, so a palette's layers are
/// stacked bottom first yet read top down in the palette's order, as the
/// rest of the flow does: R, G, B from the top. Adding is the same in any
/// order, so the picture does not change; a layer of another blend, such as
/// a luminance layer, keeps its place.
pub(super) fn reverse_additive_runs(layers: &mut [LayerRecord]) {
    let mut start = 0;
    while start < layers.len() {
        if layers[start].blend != BlendMode::Add || layers[start].clipped {
            start += 1;
            continue;
        }
        let end = layers[start..]
            .iter()
            .position(|layer| layer.blend != BlendMode::Add || layer.clipped)
            .map_or(layers.len(), |run| start + run);
        layers[start..end].reverse();
        start = end;
    }
}

const BLACK_POINT: &str = super::step_operations::BLACK_POINT;

const CURVES: &str = super::step_operations::CURVES;

/// The entry of `palette` that fills `slot` and gives its layer a step: a
/// black point or a contrast. With two entries for one slot, the first
/// that gives one.
fn entry_of<'a>(palette: &'a Palette, slot: Option<&str>) -> Option<&'a PaletteLayer> {
    palette
        .layers
        .iter()
        .find(|layer| Some(layer.channel) == slot && (layer.black > 0.0 || layer.contrast > 0.0))
}

/// A step of `operation`, Black point or Curves, at `amount`, for one
/// layer.
fn amount_step(operation: &str, amount: f32) -> StepRecord {
    let mut settings = super::starting_settings(operation);
    settings[super::AMOUNT] = serde_json::json!((f64::from(amount) * 1e4).round() / 1e4);
    StepRecord::new(StepKind::Operation {
        operation: operation.to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings,
    })
}

pub fn balance_colors(layers: &mut [LayerRecord]) {
    let adds = |layer: &LayerRecord| {
        layer.blend == BlendMode::Add
            && layer.color.is_some()
            && !matches!(layer.mask, Some(MaskRecord::Shared { .. }))
    };
    let brightest = (0..3)
        .map(|component| {
            layers
                .iter()
                .filter(|layer| adds(layer))
                .map(|layer| layer.color.expect("checked by adds")[component])
                .sum::<f32>()
        })
        .fold(0.0, f32::max);
    if brightest <= 0.0 {
        return;
    }
    for layer in layers.iter_mut().filter(|layer| adds(layer)) {
        layer.color = layer
            .color
            .map(|color| color.map(|component| component / brightest));
    }
}
