//! The settings every step starts with, in one place.
//!
//! Three questions have one answer each here, for every operation a
//! document can hold:
//!
//! - [`starting_settings`]: the settings a new step is written with.
//! - [`filled_settings`]: a stored step's settings, with each setting the
//!   step leaves out given the value the step runs with.
//! - [`step_setting`]: the value a step runs with for one setting, which
//!   is the value its slider shows.
//!
//! Where Seiza defines a default, this module reads it from Seiza: it
//! builds Seiza's type, or reads the step's settings as Seiza's type, and
//! writes the type back as JSON. It holds no copy of those values. The
//! tables in this file hold only what Seiza has no default for, and each
//! says why it exists. Stretch models have their own module,
//! [`super::stretch_defaults`], which this one calls.
//!
//! Filling never changes a stored document. A document's cache records are
//! made from the settings as stored, so a step saved with settings left
//! out keeps its records.

use super::flow_operations as op;
use super::stretch_defaults::{filled_stretch, new_stretch, starting_stretch};
use crate::color::{EmissionProcessing, StackBackgroundExtraction};
use seiza_compose::curve::ToneCurve;
use seiza_compose::grade::{ColorGrading, ColorMixer};
use seiza_compose::multiscale::{Multiscale, MultiscaleMode};
use seiza_compose::tone::Tone;
use seiza_stretch::{ColorStrategy, CoreCompression};
use serde::Serialize;
use serde_json::{json, Map, Value};

/// The names of the steps PSF Studio adds that PSF Guard's color flow does
/// not have. The flow's own are in [`super::flow_operations`].
pub mod step_operations {
    /// Camera Raw's Basic controls for the finished picture.
    pub const TONE: &str = "Tone and color";
    /// Lightroom's Tone Curve: four regions and a point curve.
    pub const TONE_CURVE: &str = "Tone curve";
    /// Hue, saturation and luminance for each of eight ranges of hue.
    pub const COLOR_MIXER: &str = "Color mixer";
    /// A tint and a luminance for the shadows, midtones and highlights.
    pub const COLOR_GRADING: &str = "Color grading";
    /// The large-scale brightness compressed or lifted, with detail kept.
    pub const MULTISCALE_HDR: &str = "Multiscale HDR";
    /// An HDR picture's range above the knee brought under SDR white.
    pub const HDR_TO_SDR: &str = "HDR to SDR";
    /// Temperature and Tint, as gains of red, green and blue.
    pub const WHITE_BALANCE: &str = "White balance";
    /// A sharpening of the luminance by a Gaussian's difference.
    pub const UNSHARP_MASK: &str = "Unsharp mask";
    /// The picture's bright parts, blurred and added back as light.
    pub const GLOW: &str = "Glow";
    /// Colored speckle smoothed, each pixel keeping its brightness.
    pub const COLOR_NOISE: &str = "Color noise reduction";
    /// Contrast raised within a window around each pixel, up to a limit.
    pub const LOCAL_EQUALIZATION: &str = "Local histogram equalization";
    /// The range above a knee brought under a level a person chooses, each
    /// pixel keeping its color: Seiza's roll-off to a ceiling.
    pub const COMPRESS_HIGHLIGHTS: &str = "Compress highlights";
    /// The new red, green and blue as pixel math expressions of the
    /// picture beneath and of inputs by name.
    pub const PIXEL_MATH: &str = "Pixel math";
    /// The canvas's own adjustments, each with one amount.
    pub const EXPOSURE: &str = "Exposure";
    pub const CURVES: &str = "Curves";
    pub const SATURATION: &str = "Saturation";
    /// A raised black point: a value at or beneath the amount becomes
    /// black, and the values above it spread over the whole range. On one
    /// layer it leaves only the layer's bright parts in the picture.
    pub const BLACK_POINT: &str = "Black point";
}
use step_operations as own;

/// Where an operation's starting values come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A type of Seiza's, built or read and written back as JSON.
    Seiza,
    /// A type of this crate that PSF Guard's settings share, written back
    /// as JSON.
    SharedType,
    /// PSF Guard's default color setup, [`crate::DEFAULT_COLOR_SETTINGS`].
    DefaultSetup,
    /// A table in this file, for values Seiza has no default for.
    Table,
    /// The schema the tool's provider reports when PSF Studio lists the
    /// tools on this computer. The step stores only the settings a person
    /// changed.
    ProviderSchema,
    /// The operation has no settings with a default.
    NoSettings,
}

/// What a render does for a step of one operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawing {
    /// The scene draws the step from its settings, each time the picture
    /// is rendered.
    Drawn,
    /// A step of the Linear stage. Preparing the store runs it, and the
    /// store holds the input as the step left it. A render reads the
    /// store and runs nothing.
    Prepared,
    /// A processing tool. In the Linear stage the store holds its result,
    /// as for [`Drawing::Prepared`]. On a layer or on the picture, a
    /// render reads the result the tool left and lists the step as not
    /// drawn when the tool has not run on what the step reads now.
    LateTool,
    /// The step changes no pixel of a render, for the reason given.
    NotDrawn(&'static str),
}

/// One operation a document's step can have: its name, where a new step's
/// settings come from, and what a render does for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Operation {
    pub name: &'static str,
    pub source: Source,
    pub drawing: Drawing,
}

/// Every operation a document's step can have, once: the one table a new
/// operation is added to. Its controls ([`super::step_controls`]) and its
/// starting settings ([`starting_settings`]) are asked by its name, and a
/// test fails when either has no answer for a listed operation.
pub const STEP_OPERATIONS: [Operation; 36] = [
    Operation {
        name: own::TONE,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::TONE_CURVE,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::COLOR_MIXER,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::COLOR_GRADING,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::MULTISCALE_HDR,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::HDR_TO_SDR,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::WHITE_BALANCE,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::UNSHARP_MASK,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::GLOW,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::COLOR_NOISE,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::LOCAL_EQUALIZATION,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::COMPRESS_HIGHLIGHTS,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::PIXEL_MATH,
        source: Source::Table,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::EXPOSURE,
        source: Source::Table,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::CURVES,
        source: Source::Table,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::SATURATION,
        source: Source::Table,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: op::GREEN_REDUCTION,
        source: Source::Table,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: own::BLACK_POINT,
        source: Source::Table,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: op::STAR_STRETCH,
        source: Source::Table,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: op::STRETCH,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: op::OUTPUT_STRETCH,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: op::DECONVOLUTION,
        source: Source::Seiza,
        drawing: Drawing::Prepared,
    },
    Operation {
        name: op::BACKGROUND,
        source: Source::DefaultSetup,
        drawing: Drawing::Prepared,
    },
    Operation {
        name: op::COLOR_CALIBRATION,
        source: Source::DefaultSetup,
        drawing: Drawing::Prepared,
    },
    Operation {
        name: op::EMISSION,
        source: Source::SharedType,
        drawing: Drawing::Prepared,
    },
    Operation {
        name: op::NARROWBAND,
        source: Source::Seiza,
        drawing: Drawing::Drawn,
    },
    Operation {
        name: op::SHARPENING,
        source: Source::ProviderSchema,
        drawing: Drawing::LateTool,
    },
    Operation {
        name: op::NOISE_REDUCTION,
        source: Source::ProviderSchema,
        drawing: Drawing::LateTool,
    },
    Operation {
        name: op::STAR_REMOVAL,
        source: Source::ProviderSchema,
        drawing: Drawing::LateTool,
    },
    Operation {
        name: op::PROCESSING_TOOL,
        source: Source::ProviderSchema,
        drawing: Drawing::LateTool,
    },
    Operation {
        name: op::CHANNEL_STACK,
        source: Source::Table,
        drawing: Drawing::NotDrawn("it is the source of an input, which the store holds"),
    },
    Operation {
        name: op::LINEAR_FIT,
        source: Source::NoSettings,
        drawing: Drawing::Prepared,
    },
    Operation {
        name: op::LINE_SUM,
        source: Source::Table,
        drawing: Drawing::Prepared,
    },
    Operation {
        name: op::FOLLOW_CHANNELS,
        source: Source::NoSettings,
        drawing: Drawing::NotDrawn(
            "it says where the inputs' Linear steps come from when the store is prepared",
        ),
    },
    Operation {
        name: op::RC_ASTRO_INPUT,
        source: Source::NoSettings,
        drawing: Drawing::NotDrawn("opening a document splits it into one tool step for each tool"),
    },
    Operation {
        name: op::OTHER,
        source: Source::NoSettings,
        drawing: Drawing::NotDrawn("it keeps settings this build does not know, and draws nothing"),
    },
];

/// The amount a step with one amount starts with. Seiza takes each of
/// these amounts as an argument and has no default for it: the canvas's
/// adjustments are PSF Studio's own, and the Star stretch's 5 is the
/// amount PSF Guard's RGB stars use.
const STARTING_AMOUNTS: [(&str, f64); 6] = [
    (own::BLACK_POINT, 0.1),
    (own::EXPOSURE, 0.5),
    (own::CURVES, 0.5),
    (own::SATURATION, 1.4),
    (op::GREEN_REDUCTION, 0.5),
    (op::STAR_STRETCH, 5.0),
];

/// The setting that holds a step's amount.
pub const AMOUNT: &str = "amount";

/// The star width, in pixels, a new Deconvolution step starts with: the
/// width PSF Guard starts a stack's deconvolution with. Seiza's
/// conservative settings take the width as an argument, because it is
/// measured from the image, and have a default for every other setting.
const STARTING_STAR_WIDTH: f32 = 3.1;

/// The kind of stretch an input's first Stretch step starts as: Layered,
/// HDR. Seiza has no default kind. In a picture with HDR off the stretch
/// reaches no headroom, so its curve rolls off to SDR white.
const STARTING_STRETCH_KIND: &str = "layered-hdr";

/// The kind an Output stretch step starts as, and a Stretch step added
/// after another stretch of the same input. A layered stretch reads maps
/// of the input as stacked, so it is drawn only as an input's first
/// stretch, and not as a stretch of the combined picture. A generalized
/// hyperbolic stretch needs no samples of the picture, so the canvas draws
/// it at once.
const STARTING_LATER_STRETCH_KIND: &str = "ghs";

/// The kind of stretch an input's first Stretch step starts as, which is
/// also the kind a new stretch starts as in PSF Guard's web UI.
pub fn starting_stretch_kind() -> &'static str {
    STARTING_STRETCH_KIND
}

/// The settings a Stretch step starts with when its input already has a
/// stretch before it, every setting written out.
pub fn starting_later_stretch_settings() -> Value {
    filled_settings(
        op::STRETCH,
        &json!({ "model": starting_stretch(STARTING_LATER_STRETCH_KIND) }),
    )
}

/// The step setting that holds the sky floor of a stretch with none of its
/// own, beside the stretch's model. PSF Studio's own setting: Seiza and
/// PSF Guard read past it.
pub const SKY_FLOOR: &str = "sky_floor";

/// The sky floor of a Stretch step that sets none: no floor. Seiza has no
/// default because the floor is a stage PSF Studio adds after the stretch.
const NO_SKY_FLOOR: f64 = 0.0;

/// The sky floor a Stretch step runs with and its slider shows: its own,
/// or none. The scene reads it for every stretch it draws, so this reads
/// the one setting and does not fill the rest.
pub fn sky_floor(settings: &Value) -> f64 {
    settings[SKY_FLOOR].as_f64().unwrap_or(NO_SKY_FLOOR)
}

/// The key of a Stretch step's core compression, kept beside its model.
pub const CORE_COMPRESSION: &str = "core_compression";

/// The key of the narrowband step's balance, which is on while the key
/// holds an object.
pub const BALANCE: &str = "balance";

/// The settings of the narrowband balance that PSF Studio writes. Seiza's
/// options have more, which a run sets from the picture.
pub const BALANCE_SETTINGS: [&str; 3] = ["shadow_protection", "oiii_boost", "sii_boost"];

/// Whether a tool step runs its tool a second time on the input shifted
/// by half a tile ([`super::SHIFTED_PASS_KEY`]): off unless the step turns
/// it on. PSF Studio's own setting, which no provider's schema has.
pub fn shifted_pass(tool: &Value) -> bool {
    tool[super::SHIFTED_PASS_KEY].as_bool().unwrap_or(false)
}

/// Whether a star removal step adds the stars it took out back right
/// after it ([`super::STARS_SHOWN_KEY`]): on unless the step turns it off.
/// PSF Studio's own setting, which no provider's schema has.
pub fn stars_shown(tool: &Value) -> bool {
    tool[super::STARS_SHOWN_KEY].as_bool().unwrap_or(true)
}

/// The setting of a star removal tool that keeps `made` apart from the
/// stars, as an input of its own: `separate_halos`. The Seiza star removal
/// model has one for each of [`super::Made::PARTS`].
pub fn separate_setting(made: super::Made) -> String {
    format!("separate_{}", made.word())
}

/// The parts a star removal tool step keeps apart from the stars, as its
/// settings ask: each of [`super::Made::PARTS`] whose setting is on. A
/// tool with no such setting keeps none apart.
pub fn separated_parts(tool: &Value) -> Vec<super::Made> {
    super::Made::PARTS
        .into_iter()
        .filter(|made| {
            tool["parameters"][separate_setting(*made).as_str()]
                .as_bool()
                .unwrap_or(false)
        })
        .collect()
}

/// A number as a person wrote it. Seiza holds many settings as 32-bit
/// numbers, which JSON widens: 0.35 becomes 0.3499999940395355. A number
/// that is exactly a 32-bit one is written with that number's shortest
/// decimal form.
fn tidy(value: Value) -> Value {
    match value {
        Value::Number(number) => {
            let Some(wide) = number.as_f64().filter(|_| number.is_f64()) else {
                return Value::Number(number);
            };
            let narrow = wide as f32;
            if f64::from(narrow) == wide
                && let Ok(short) = narrow.to_string().parse::<f64>()
            {
                return short.into();
            }
            Value::Number(number)
        }
        Value::Array(list) => Value::Array(list.into_iter().map(tidy).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| (key, tidy(value)))
                .collect(),
        ),
        other => other,
    }
}

/// A type as JSON, with its numbers as a person wrote them.
pub(super) fn written(settings: impl Serialize) -> Value {
    tidy(serde_json::to_value(settings).unwrap_or(Value::Null))
}

/// `settings` with only the keys in `keys`.
fn only(settings: Value, keys: &[&str]) -> Value {
    match settings {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(key, _)| keys.contains(&key.as_str()))
                .collect(),
        ),
        other => other,
    }
}

/// An object of groups of settings as one object, each setting keyed by
/// its group and its name: `{"green": {"hue": 0}}` becomes
/// `{"green_hue": 0}`. A setting outside a group keeps its key.
fn by_group_and_name(settings: Value) -> Value {
    let Value::Object(map) = settings else {
        return settings;
    };
    let mut flat = Map::new();
    for (group, value) in map {
        match value {
            Value::Object(members) => {
                for (name, value) in members {
                    flat.insert(format!("{group}_{name}"), value);
                }
            }
            value => {
                flat.insert(group, value);
            }
        }
    }
    Value::Object(flat)
}

/// The controls of a multiscale step: Seiza's settings without the peak,
/// which the picture sets when it draws the step. Multiscale HDR's mode
/// says whether it works on bright areas or on dark structure; HDR to SDR
/// has one mode, which the step's name gives, and reads
/// [`super::controls::HDR_TO_SDR_KEYS`] alone.
fn multiscale_controls(step: Multiscale) -> Value {
    let hdr = step.mode == MultiscaleMode::Hdr;
    let keys: Vec<&str> = seiza_compose::multiscale::CONTROLS
        .iter()
        .map(|(key, ..)| *key)
        .filter(|key| hdr || super::controls::HDR_TO_SDR_KEYS.contains(key))
        .chain(hdr.then_some(super::controls::MULTISCALE_MODE))
        .collect();
    only(written(step), &keys)
}

/// The controls of a Tone and color step: Seiza's settings without the
/// measured noise and the picture's HDR switch and headroom, which belong
/// to the document.
fn tone_controls() -> Value {
    let keys: Vec<&str> = seiza_compose::tone::CONTROLS
        .iter()
        .map(|(key, ..)| *key)
        .collect();
    only(written(Tone::default()), &keys)
}

/// PSF Guard's default color setup, as JSON.
fn default_setup() -> Value {
    serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS).unwrap_or(Value::Null)
}

/// Seiza's narrowband balance settings that PSF Studio writes, at Seiza's
/// defaults: what the balance starts with when a person turns it on.
pub fn starting_balance() -> Value {
    only(
        written(seiza_compose::NarrowbandBalanceOptions::default()),
        &BALANCE_SETTINGS,
    )
}

/// Seiza's multiscale background model at its defaults.
pub fn starting_multiscale_background() -> Value {
    serde_json::from_value::<seiza_background::ModelConfig>(json!({ "kind": "multiscale" }))
        .map(written)
        .unwrap_or_else(|_| json!({ "kind": "multiscale" }))
}

/// The surface model PSF Guard's default color setup starts a background
/// extraction with.
pub fn starting_surface_background() -> Value {
    let model = default_setup()["background_extraction"]["config"]["model"].clone();
    if model.is_object() {
        model
    } else {
        json!({ "kind": "automatic" })
    }
}

/// The background model of `kind` a person starts with when they choose
/// the kind: the default setup's surface model for `automatic`, and
/// Seiza's defaults for the others. Seiza requires a polynomial's degree
/// and ridge, so a polynomial starts at the highest degree and the ridge
/// the `automatic` model tries. `Null` for a kind Seiza does not have.
pub fn starting_background_model(kind: &str) -> Value {
    let seiza = |model: Value| {
        serde_json::from_value::<seiza_background::ModelConfig>(model)
            .map(written)
            .unwrap_or(Value::Null)
    };
    match kind {
        "automatic" => starting_surface_background(),
        "polynomial" => {
            let automatic = starting_surface_background();
            seiza(json!({
                "kind": kind,
                "degree": automatic["max_degree"],
                "ridge": automatic["ridge"],
            }))
        }
        _ => seiza(json!({ "kind": kind })),
    }
}

/// The core compression a Stretch step runs with and its sliders show: the
/// step's own, with Seiza's value for each setting it leaves out. A step
/// with no core compression compresses nothing, so its Amount is 0, beside
/// Seiza's threshold and size.
pub fn core_compression(settings: &Value) -> CoreCompression {
    settings
        .get(CORE_COMPRESSION)
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or(CoreCompression {
            amount: 0.0,
            ..CoreCompression::default()
        })
}

/// The settings of a stretch step that `settings` leave out: Seiza's value
/// for each setting of the model, Seiza's treatment of color, and, for an
/// input's stretch with no sky floor of its own, no sky floor.
fn stretch_fill(operation: &str, settings: &Value) -> Value {
    let mut fill = Map::new();
    let model = &settings["model"];
    if model.is_object() {
        let layered = model["type"]
            .as_str()
            .is_some_and(|kind| kind.starts_with("layered"));
        fill.insert("model".to_string(), filled_stretch(model));
        if operation == op::STRETCH && !layered {
            fill.insert(SKY_FLOOR.to_string(), NO_SKY_FLOOR.into());
        }
    }
    fill.insert(
        "color_strategy".to_string(),
        written(ColorStrategy::default()),
    );
    Value::Object(fill)
}

/// The value of every setting a step of `operation` runs with when its
/// stored `settings` leave the setting out.
fn fill_for(operation: &str, settings: &Value) -> Value {
    if let Some((_, amount)) = STARTING_AMOUNTS.iter().find(|(name, _)| *name == operation) {
        return json!({ AMOUNT: amount });
    }
    match operation {
        own::TONE => tone_controls(),
        own::TONE_CURVE => written(ToneCurve::default()),
        own::COLOR_MIXER => by_group_and_name(written(ColorMixer::default())),
        own::COLOR_GRADING => by_group_and_name(written(ColorGrading::default())),
        own::MULTISCALE_HDR => multiscale_controls(Multiscale::hdr()),
        own::HDR_TO_SDR => multiscale_controls(Multiscale::to_sdr()),
        own::WHITE_BALANCE => written(seiza_compose::white_balance::WhiteBalance::default()),
        own::UNSHARP_MASK => written(seiza_compose::sharpen::UnsharpMask::default()),
        own::GLOW => written(seiza_compose::glow::Glow::default()),
        own::COLOR_NOISE => written(seiza_compose::color_noise::ColorNoise::default()),
        own::LOCAL_EQUALIZATION => written(seiza_compose::equalize::LocalEqualization::default()),
        // Brought under SDR white from four fifths of it: an HDR
        // picture's headroom compressed, until a person sets the level.
        own::COMPRESS_HIGHLIGHTS => json!({
            "ceiling": super::controls::COMPRESS_DEFAULTS[0],
            "knee": super::controls::COMPRESS_DEFAULTS[1],
        }),
        // Each channel as the picture beneath has it: a step that changes
        // nothing until a person writes it.
        // `t` is each channel as the picture beneath has it.
        own::PIXEL_MATH => json!({
            "mode": "rgb", "rgb": "t", "red": "r", "green": "g", "blue": "b",
            "result": "computed",
        }),
        op::STRETCH | op::OUTPUT_STRETCH => stretch_fill(operation, settings),
        op::DECONVOLUTION => written(seiza_deconvolution::DeconvolutionConfig::conservative(
            STARTING_STAR_WIDTH,
        )),
        // The settings as the run reads them, which fills in Seiza's value
        // for each setting of the model and of the sampling. Settings the
        // run cannot read start again from PSF Guard's default setup.
        op::BACKGROUND => serde_json::from_value::<StackBackgroundExtraction>(settings.clone())
            .map(written)
            .unwrap_or_else(|_| default_setup()["background_extraction"].clone()),
        // The setup leaves out what calibrates as before: no filter curves,
        // so a saved setup reads as it was written. A step shows them.
        op::COLOR_CALIBRATION => laid_over(
            json!({ "filters": "none", "sensor": "auto", "narrowband": false }),
            &default_setup()["color_calibration"],
        ),
        op::EMISSION => serde_json::from_value::<EmissionProcessing>(settings.clone())
            .map(written)
            .unwrap_or_else(|_| written(EmissionProcessing::default())),
        op::NARROWBAND if settings[BALANCE].is_object() => json!({ BALANCE: starting_balance() }),
        // A stack's empty edges are left out until a person keeps them.
        op::CHANNEL_STACK => json!({ super::EMPTY_EDGES_KEY: super::EMPTY_EDGES_LEFT_OUT }),
        // Measured weights, and the weights a person starts from.
        op::LINE_SUM => {
            let mut fill = json!({ crate::line_sum::WEIGHTS_KEY: crate::line_sum::MEASURED });
            for (input, weight) in crate::line_sum::inputs() {
                fill[input] = json!(weight);
            }
            fill
        }
        _ => Value::Null,
    }
}

/// `own` laid over `fill`: every setting `own` has is kept as it is, and a
/// group of settings is filled setting by setting.
fn laid_over(fill: Value, own: &Value) -> Value {
    match (fill, own) {
        (Value::Object(mut fill), Value::Object(own)) => {
            for (key, value) in own {
                let beneath = fill.remove(key).unwrap_or(Value::Null);
                fill.insert(key.clone(), laid_over(beneath, value));
            }
            Value::Object(fill)
        }
        (fill, Value::Null) => fill,
        (_, own) => own.clone(),
    }
}

/// The settings a new step of `operation` is written with, every setting
/// written out. `Null` for an operation with no settings of its own, and
/// for a tool step, whose settings start from its provider's schema.
pub fn starting_settings(operation: &str) -> Value {
    let seed = match operation {
        op::STRETCH => json!({ "model": new_stretch(STARTING_STRETCH_KIND) }),
        op::OUTPUT_STRETCH => {
            json!({ "model": starting_stretch(STARTING_LATER_STRETCH_KIND) })
        }
        // PSF Guard's default setup, read as the run reads it, so the step
        // also holds the settings the setup leaves to Seiza.
        op::BACKGROUND => default_setup()["background_extraction"].clone(),
        _ => Value::Null,
    };
    filled_settings(operation, &seed)
}

/// What was measured of the picture where a new step goes, for the
/// starting values [`measured_settings`] takes from it. Each part is
/// `None` when it could not be measured.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Evidence {
    /// The sky of the step's input, in display values.
    pub sky: Option<crate::signal_noise::SkySpread>,
}

/// How many standard deviations of the sky's pixels a measured Black
/// point sits below the sky: the black point Seiza's Median anchor
/// stretch starts with. A few of every thousand pixels of the sky are at
/// or below it.
pub const BLACK_POINT_SPREADS: f32 = 2.7;

/// The settings a new step of `operation` starts with when `evidence`
/// measures what it should be, every setting written out. `None` when
/// nothing measured applies to the step: it then starts with
/// [`starting_settings`].
///
/// A Black point starts below the sky of its input by
/// [`BLACK_POINT_SPREADS`] of the sky's spread, in the channel where that
/// is lowest, so it darkens the sky and leaves its pixels above black. A
/// fixed amount turns most of the sky black when a stretch has already
/// put it low.
pub fn measured_settings(operation: &str, evidence: &Evidence) -> Option<Value> {
    match operation {
        own::BLACK_POINT => {
            let sky = evidence.sky?;
            let black = sky
                .level
                .iter()
                .zip(sky.spread)
                .map(|(level, spread)| level - BLACK_POINT_SPREADS * spread)
                .fold(f32::INFINITY, f32::min);
            black.is_finite().then(|| {
                filled_settings(
                    operation,
                    &json!({ AMOUNT: f64::from(black.clamp(0.0, MOST_BLACK_POINT)) }),
                )
            })
        }
        _ => None,
    }
}

/// The settings a new step of `operation` has while what reaches it is
/// measured for [`measured_settings`]: ones that change nothing, so a
/// sampling of the step's place is a sampling of its input. `None` for an
/// operation whose starting values are not measured.
pub fn settings_while_measured(operation: &str) -> Option<Value> {
    match operation {
        own::BLACK_POINT => Some(filled_settings(operation, &json!({ AMOUNT: 0.0 }))),
        _ => None,
    }
}

/// The highest Black point its control sets, and the canvas applies.
const MOST_BLACK_POINT: f32 = 0.9;

/// `settings` with each setting they leave out given the value a step of
/// `operation` runs with. The settings they have are kept as they are,
/// and so are settings this module does not know.
pub fn filled_settings(operation: &str, settings: &Value) -> Value {
    laid_over(fill_for(operation, settings), settings)
}

/// The value a step of `operation` runs with for one setting: its own, or
/// the one [`filled_settings`] gives. `path` is the setting's key, or the
/// keys down to it joined by `/`, such as `config/model/scale`. `None` for
/// a setting with no number.
pub fn step_setting(operation: &str, settings: &Value, path: &str) -> Option<f64> {
    let at = |value: &Value| {
        path.split('/')
            .try_fold(value, |value, key| value.get(key))
            .and_then(Value::as_f64)
    };
    at(settings).or_else(|| at(&fill_for(operation, settings)))
}

/// The amount of a step with one amount: its own, or the one it starts
/// with. `None` for an operation with no amount.
pub fn step_amount(operation: &str, settings: &Value) -> Option<f64> {
    STARTING_AMOUNTS
        .iter()
        .any(|(name, _)| *name == operation)
        .then(|| step_setting(operation, settings, AMOUNT))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::StackStretchRequest;
    use seiza_deconvolution::DeconvolutionConfig;

    fn source_of(operation: &str) -> Option<Source> {
        STEP_OPERATIONS
            .iter()
            .find(|listed| listed.name == operation)
            .map(|listed| listed.source)
    }

    /// Every operation the flow names, and every operation of PSF Studio's
    /// own, is listed with where its starting values come from. The
    /// operations whose values are a type's or a table's start with
    /// settings, and the others with none.
    #[test]
    fn every_operation_is_listed_with_its_source() {
        let flow = [
            op::CHANNEL_STACK,
            op::BACKGROUND,
            op::FOLLOW_CHANNELS,
            op::DECONVOLUTION,
            op::SHARPENING,
            op::NOISE_REDUCTION,
            op::STAR_REMOVAL,
            op::PROCESSING_TOOL,
            op::RC_ASTRO_INPUT,
            op::EMISSION,
            op::COLOR_CALIBRATION,
            op::LINEAR_FIT,
            op::LINE_SUM,
            op::STRETCH,
            op::STAR_STRETCH,
            op::NARROWBAND,
            op::GREEN_REDUCTION,
            op::OUTPUT_STRETCH,
            op::OTHER,
        ];
        for operation in flow {
            assert!(source_of(operation).is_some(), "{operation} is not listed");
        }
        for (_, operation) in super::super::flow::TOOL_PROVIDERS {
            assert!(source_of(operation).is_some(), "{operation} is not listed");
        }
        for (operation, source) in
            STEP_OPERATIONS.map(|operation| (operation.name, operation.source))
        {
            let starting = starting_settings(operation);
            match source {
                Source::ProviderSchema | Source::NoSettings => {
                    assert!(starting.is_null(), "{operation}: {starting}")
                }
                // The narrowband step's settings are PSF Guard's; only its
                // balance, once on, has starting values here.
                _ if operation == op::NARROWBAND => assert!(starting.is_null()),
                _ => assert!(starting.is_object(), "{operation}: {starting}"),
            }
            // A new step holds every value it runs with.
            assert_eq!(
                filled_settings(operation, &starting),
                starting,
                "{operation}"
            );
        }
        // Each name is listed once.
        let mut names: Vec<&str> = STEP_OPERATIONS
            .iter()
            .map(|operation| operation.name)
            .collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), STEP_OPERATIONS.len());
    }

    /// Seiza reads a new step's settings and settings that leave
    /// everything out to the same step.
    #[test]
    fn seiza_reads_starting_settings_as_it_reads_none() {
        let read = |value: &Value| serde_json::from_value::<Tone>(value.clone()).unwrap();
        assert_eq!(
            read(&starting_settings(own::TONE)),
            read(&json!({})),
            "{}",
            starting_settings(own::TONE)
        );
        // The document's HDR switch is not a step's setting.
        assert!(starting_settings(own::TONE).get("hdr").is_none());
        assert_eq!(
            serde_json::from_value::<ToneCurve>(starting_settings(own::TONE_CURVE)).unwrap(),
            ToneCurve::default()
        );
        assert_eq!(
            serde_json::from_value::<Multiscale>(starting_settings(own::MULTISCALE_HDR)).unwrap(),
            Multiscale::hdr()
        );
        // HDR to SDR has neither Amount nor Into headroom.
        let to_sdr = starting_settings(own::HDR_TO_SDR);
        let mut keys: Vec<&String> = to_sdr.as_object().unwrap().keys().collect();
        keys.sort_unstable();
        assert_eq!(keys, ["detail", "scale", "starts_at"]);
        assert_eq!(to_sdr["starts_at"], 0.8);
        // Numbers are written as a person reads them.
        assert_eq!(starting_settings(own::MULTISCALE_HDR)["starts_at"], 0.6);
    }

    #[test]
    fn mixer_and_grading_settings_are_keyed_by_group_and_name() {
        let mixer = starting_settings(own::COLOR_MIXER);
        assert_eq!(mixer.as_object().unwrap().len(), 24, "{mixer}");
        assert_eq!(mixer["green_hue"], 0.0);
        let grading = starting_settings(own::COLOR_GRADING);
        assert_eq!(grading.as_object().unwrap().len(), 14, "{grading}");
        assert_eq!(
            grading["blending"],
            f64::from(ColorGrading::DEFAULT_BLENDING)
        );
        assert_eq!(
            step_setting(own::COLOR_GRADING, &json!({}), "blending"),
            Some(0.5)
        );
        // A setting the step has is the one it runs with.
        assert_eq!(
            step_setting(own::COLOR_GRADING, &json!({ "blending": 0.2 }), "blending"),
            Some(0.2)
        );
    }

    /// A step with one amount shows and runs with the amount a new one is
    /// written with, when it stores none.
    #[test]
    fn a_step_with_no_amount_runs_with_the_starting_amount() {
        for (operation, amount) in STARTING_AMOUNTS {
            assert_eq!(starting_settings(operation), json!({ "amount": amount }));
            for stored in [Value::Null, json!({}), json!({ "other": 1 })] {
                assert_eq!(step_amount(operation, &stored), Some(amount), "{operation}");
            }
            assert_eq!(
                step_amount(operation, &json!({ "amount": 0.25 })),
                Some(0.25)
            );
        }
        assert_eq!(step_amount(own::TONE, &json!({})), None);
        // Settings beside the amount are kept.
        assert_eq!(
            filled_settings(op::STAR_STRETCH, &json!({ "other": 1 })),
            json!({ "amount": 5.0, "other": 1 })
        );
    }

    /// A new Deconvolution step is Seiza's conservative settings, and
    /// Seiza reads it. Seiza refuses a step that leaves a setting out, so
    /// the fill is what the sliders show for such a step.
    #[test]
    fn a_new_deconvolution_is_seizas_conservative_settings() {
        let starting = starting_settings(op::DECONVOLUTION);
        let read: DeconvolutionConfig = serde_json::from_value(starting.clone()).unwrap();
        assert_eq!(read, DeconvolutionConfig::conservative(STARTING_STAR_WIDTH));
        assert_eq!(starting["psf_fwhm_pixels"], 3.1);
        assert_eq!(starting["amount"], 0.35);
        assert!(read.validate().is_ok());
        let partial = json!({ "amount": 0.6 });
        assert!(serde_json::from_value::<DeconvolutionConfig>(partial.clone()).is_err());
        let filled: DeconvolutionConfig =
            serde_json::from_value(filled_settings(op::DECONVOLUTION, &partial)).unwrap();
        assert_eq!(filled.amount, 0.6);
        assert_eq!(filled.iterations, 4);
        assert_eq!(
            step_setting(op::DECONVOLUTION, &partial, "iterations"),
            Some(4.0)
        );
    }

    /// A stretch step runs with the same stretch from its stored settings
    /// and from its settings filled.
    #[test]
    fn a_stretch_step_is_filled_to_the_stretch_it_runs_with() {
        let read = |value: &Value| {
            let request: StackStretchRequest = serde_json::from_value(value.clone()).unwrap();
            serde_json::to_value(request).unwrap()
        };
        let bare = json!({ "model": { "type": "layered" } });
        let filled = filled_settings(op::STRETCH, &bare);
        assert_eq!(read(&bare), read(&filled));
        assert_eq!(filled["color_strategy"], "linked");
        // A layered stretch has a sky floor of its own, in its model.
        assert!(filled.get(SKY_FLOOR).is_none());
        assert_eq!(
            step_setting(op::STRETCH, &bare, "model/aggressiveness"),
            Some(0.5)
        );
        // Any other stretch of an input has none until a person sets one.
        let mtf =
            json!({ "model": { "type": "auto-mtf", "target_median": 0.2, "shadows_clip": -2.8 } });
        assert_eq!(step_setting(op::STRETCH, &mtf, SKY_FLOOR), Some(0.0));
        assert_eq!(sky_floor(&mtf), 0.0);
        assert_eq!(sky_floor(&json!({ "sky_floor": 0.1 })), 0.1);
        assert_eq!(step_setting(op::OUTPUT_STRETCH, &mtf, SKY_FLOOR), None);
        // A new step holds its whole model. An input's first stretch is
        // Layered, HDR, with Seiza's value for every setting but Faint
        // light.
        let first = starting_settings(op::STRETCH);
        assert_eq!(starting_stretch_kind(), "layered-hdr");
        assert_eq!(first["model"], new_stretch("layered-hdr"));
        let mut seiza =
            serde_json::to_value(seiza_stretch::StretchModel::LayeredHdr(Default::default()))
                .unwrap();
        seiza["faint_light"] = 0.5.into();
        assert_eq!(first["model"], seiza);
        for key in [
            "target_background",
            "aggressiveness",
            "contrast_recovery",
            "knee",
            "core_compression",
            "core_threshold",
            "core_scale",
            "sky_floor",
            "headroom",
        ] {
            assert!(first["model"][key].is_number(), "{key}: {first}");
        }
        assert_eq!(first["color_strategy"], "linked");
        // A layered stretch has a sky floor of its own, in its model.
        assert!(first.get(SKY_FLOOR).is_none());
        // An output stretch, and a stretch after another of the same
        // input, start as a kind that is drawn from samples.
        let later = starting_later_stretch_settings();
        let output = starting_settings(op::OUTPUT_STRETCH);
        for starting in [&later, &output] {
            assert_eq!(starting["model"], starting_stretch("ghs"));
            assert_eq!(read(starting)["color_strategy"], "linked");
        }
        assert_eq!(later[SKY_FLOOR], 0.0);
        assert!(output.get(SKY_FLOOR).is_none());
        // A treatment of color the step has is kept.
        let unlinked = json!({ "model": { "type": "layered" }, "color_strategy": "unlinked" });
        assert_eq!(
            filled_settings(op::STRETCH, &unlinked)["color_strategy"],
            "unlinked"
        );
    }

    #[test]
    fn a_step_with_no_core_compression_shows_none() {
        let none = core_compression(&json!({}));
        assert_eq!(none.amount, 0.0);
        assert_eq!(none.threshold, CoreCompression::default().threshold);
        // Seiza reads a core compression that leaves its amount out at
        // Seiza's amount, and the slider shows that.
        let partial = core_compression(&json!({ "core_compression": { "threshold": 50.0 } }));
        assert_eq!(partial.amount, CoreCompression::default().amount);
        assert_eq!(partial.threshold, 50.0);
    }

    /// The run reads a Background extraction step's stored settings and
    /// its filled settings to the same extraction.
    #[test]
    fn a_background_step_is_filled_to_the_extraction_it_runs_with() {
        let read = |value: &Value| {
            let extraction: StackBackgroundExtraction =
                serde_json::from_value(value.clone()).unwrap();
            serde_json::to_value(extraction).unwrap()
        };
        let starting = starting_settings(op::BACKGROUND);
        assert_eq!(starting["strength"], 1.0);
        assert_eq!(starting["config"]["model"]["kind"], "automatic");
        assert_eq!(
            read(&starting),
            read(&default_setup()["background_extraction"])
        );
        let bare =
            json!({ "config": { "model": { "kind": "multiscale" } }, "tool": { "provider": "x" } });
        let filled = filled_settings(op::BACKGROUND, &bare);
        assert_eq!(read(&bare), read(&filled));
        assert_eq!(filled["strength"], 1.0);
        // PSF Studio's own keys beside PSF Guard's settings are kept.
        assert_eq!(filled["tool"]["provider"], "x");
        let multiscale = starting_multiscale_background();
        for key in ["scale", "smoothness", "protection"] {
            assert_eq!(
                step_setting(op::BACKGROUND, &bare, &format!("config/model/{key}")),
                multiscale[key].as_f64(),
                "{key}"
            );
            assert!(multiscale[key].is_number(), "{key}");
        }
        assert_eq!(
            starting_surface_background(),
            starting["config"]["model"].clone()
        );
    }

    /// Each kind of background model starts as a model Seiza reads. The
    /// radial basis and multiscale models start at Seiza's values.
    #[test]
    fn every_kind_of_background_model_starts_as_seiza_reads_it() {
        let read = |model: &Value| {
            serde_json::from_value::<seiza_background::ModelConfig>(model.clone()).unwrap()
        };
        for kind in ["automatic", "polynomial", "radial_basis", "multiscale"] {
            let model = starting_background_model(kind);
            assert_eq!(model["kind"], kind, "{model}");
            assert_eq!(written(read(&model)), model);
        }
        // The default setup's automatic model is PSF Guard's own.
        for kind in ["radial_basis", "multiscale"] {
            assert_eq!(
                read(&starting_background_model(kind)),
                read(&json!({ "kind": kind })),
                "{kind}"
            );
        }
        let automatic = starting_background_model("automatic");
        let polynomial = starting_background_model("polynomial");
        assert_eq!(polynomial["degree"], automatic["max_degree"]);
        assert_eq!(polynomial["ridge"], automatic["ridge"]);
        assert_eq!(
            starting_background_model("multiscale"),
            starting_multiscale_background()
        );
        assert!(starting_background_model("no such kind").is_null());
    }

    #[test]
    fn continuum_subtraction_starts_as_the_run_reads_no_settings() {
        let read = |value: &Value| {
            let emission: EmissionProcessing = serde_json::from_value(value.clone()).unwrap();
            serde_json::to_value(emission).unwrap()
        };
        let starting = starting_settings(op::EMISSION);
        assert_eq!(read(&starting), read(&json!({})));
        assert_eq!(starting["mode"], "automatic");
    }

    #[test]
    fn the_balance_starts_at_seizas_values_once_it_is_on() {
        let balance = starting_balance();
        assert_eq!(balance.as_object().unwrap().len(), BALANCE_SETTINGS.len());
        // Off: the step has no balance to fill.
        let off = json!({ "star_masks": true });
        assert_eq!(filled_settings(op::NARROWBAND, &off), off);
        assert_eq!(
            step_setting(op::NARROWBAND, &off, "balance/oiii_boost"),
            None
        );
        let on = json!({ "balance": { "oiii_boost": 2.0 } });
        let filled = filled_settings(op::NARROWBAND, &on);
        assert_eq!(filled["balance"]["oiii_boost"], 2.0);
        assert_eq!(filled["balance"]["sii_boost"], balance["sii_boost"]);
        let read = |value: &Value| {
            serde_json::from_value::<seiza_compose::NarrowbandBalanceOptions>(value.clone())
                .unwrap()
        };
        assert_eq!(read(&on["balance"]), read(&filled["balance"]));
    }

    #[cfg(feature = "calibration")]
    #[test]
    fn color_calibration_starts_as_the_run_reads_no_settings() {
        use crate::calibration::StackColorCalibration;
        let starting: StackColorCalibration =
            serde_json::from_value(starting_settings(op::COLOR_CALIBRATION)).unwrap();
        assert_eq!(starting, serde_json::from_value(json!({})).unwrap());
        let partial: StackColorCalibration = serde_json::from_value(filled_settings(
            op::COLOR_CALIBRATION,
            &json!({ "enabled": false }),
        ))
        .unwrap();
        assert_eq!(
            partial,
            serde_json::from_value(json!({ "enabled": false })).unwrap()
        );
    }

    #[test]
    fn a_tool_step_s_own_switches_are_off_and_on_until_set() {
        let tool = json!({ "provider": "sxt", "parameters": {} });
        assert!(!shifted_pass(&tool));
        assert!(stars_shown(&tool));
        assert!(shifted_pass(&json!({ "shifted_pass": true })));
        assert!(!stars_shown(&json!({ "stars_shown": false })));
    }

    /// Every step of a new picture's document is of a listed operation.
    /// A Black point starts below the sky by 2.7 spreads, in the channel
    /// where that is lowest, never below 0; with no sky measured it has no
    /// measured start, and other steps have none.
    #[test]
    fn a_black_point_starts_below_the_sky_it_measures() {
        use crate::signal_noise::SkySpread;
        let sky = |level: [f32; 3], spread: [f32; 3]| Evidence {
            sky: Some(SkySpread { level, spread }),
        };
        let amount = |evidence: &Evidence| {
            measured_settings(own::BLACK_POINT, evidence).expect("measured")[AMOUNT]
                .as_f64()
                .expect("an amount")
        };
        let black = amount(&sky([0.12, 0.10, 0.14], [0.01, 0.01, 0.02]));
        assert!((black - 0.073).abs() < 1e-6, "{black}");
        // A sky the stretch put at black already is left there.
        assert_eq!(amount(&sky([0.02, 0.02, 0.02], [0.01, 0.01, 0.01])), 0.0);
        assert_eq!(
            measured_settings(own::BLACK_POINT, &Evidence::default()),
            None
        );
        assert_eq!(
            measured_settings(own::CURVES, &sky([0.1; 3], [0.01; 3])),
            None
        );
        // Until it is measured it changes nothing.
        assert_eq!(
            settings_while_measured(own::BLACK_POINT).expect("measured")[AMOUNT],
            0.0
        );
        assert_eq!(settings_while_measured(own::CURVES), None);
    }

    #[test]
    fn a_new_documents_steps_are_all_listed() {
        let setup = default_setup();
        let channels = ["luminance", "red", "green", "blue", "ha", "oiii", "sii"];
        let mut document =
            super::super::document_from_color_setup("New", &setup, &channels).unwrap();
        document.use_starting_stretch();
        document.add_star_stretch("rgb@stars");
        let layers = document
            .layers()
            .iter()
            .filter_map(|layer| layer.source.adjustment_step());
        let steps = document
            .stages()
            .iter()
            .flat_map(|stage| &stage.steps)
            .chain(layers);
        let mut seen = 0;
        for step in steps {
            let name = step.kind.name();
            assert!(source_of(name).is_some(), "{name} is not listed");
            seen += 1;
        }
        assert!(seen > channels.len(), "{seen}");
    }

    #[test]
    fn numbers_seiza_holds_narrow_are_written_short() {
        assert_eq!(tidy(json!(f64::from(0.35_f32))), json!(0.35));
        assert_eq!(tidy(json!(0.2)), json!(0.2));
        assert_eq!(tidy(json!(4)), json!(4));
        assert_eq!(tidy(json!(1e-8)), json!(1e-8));
        assert_eq!(tidy(json!([f64::from(0.1_f32)])), json!([0.1]));
    }
}
