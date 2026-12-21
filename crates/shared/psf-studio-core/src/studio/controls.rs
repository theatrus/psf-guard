//! The controls a person sets without a canvas tool, in one place.
//!
//! PSF Studio's inspector and PSF Guard's web page for a picture both show
//! a step's sliders, choices, switches and expressions. This module is the one place
//! that says which controls a step has, each control's label and range,
//! and when a control is shown. [`step_controls`] lists the controls of an
//! operation, [`layer_controls`], [`picture_controls`] and
//! [`range_mask_controls`] those of a layer, of the picture and of a mask
//! by brightness.
//!
//! The tables PSF Studio's sliders read are here too ([`stretch_settings`],
//! [`amount_range`], [`BALANCE_CONTROLS`], [`DECONVOLUTION_SETTINGS`] and
//! the others), so a label or a range cannot differ between PSF Studio and
//! the web page. Where Seiza has a table of its own, this module reads
//! Seiza's and holds no copy.
//!
//! [`control_value`] gives the value a control shows and
//! [`set_control`] the settings after a control is set: validated against
//! the control, and held to its range.

use super::flow_operations as op;
use super::step_defaults::{
    core_compression, filled_settings, sky_floor, starting_balance, starting_settings,
    step_operations as own, BALANCE, CORE_COMPRESSION, SKY_FLOOR, STEP_OPERATIONS,
};
use super::stretch_defaults::{new_stretch, stretch_setting, FAINT_LIGHT};
use super::BlendMode;
use super::{pixel_math_is_split, PIXEL_MATH_CHANNELS, PIXEL_MATH_RGB};
use crate::background_method::{self, Method};
use crate::image_steps::Accepts;
use seiza_compose::curve::{ToneCurve, REGION_CONTROLS, SPLIT_GAP, SPLIT_RANGE};
use seiza_stretch::StretchModel;
use serde::Serialize;
use serde_json::{json, Value};

/// Seiza's stretches, as a person chooses between them: Seiza's name for
/// the stretch, and a label. The two layered stretches need the whole
/// image, so they are offered for an input's first Stretch step, and not
/// for a later one or an output stretch.
pub const STRETCHES: [(&str, &str); 12] = [
    ("auto-mtf", "Automatic midtones"),
    ("median-anchor", "Median anchor"),
    ("masked", "Masked"),
    ("ghs", "Generalized hyperbolic"),
    ("linear", "Linear"),
    ("asinh", "Asinh"),
    ("percentile-asinh", "Asinh, by percentiles"),
    ("mtf", "Midtones"),
    ("ht", "Histogram transformation"),
    ("identity", "None"),
    ("layered", "Layered"),
    ("layered-hdr", "Layered, HDR"),
];

/// Whether a stretch of this kind reads maps of the input as stacked.
pub fn is_layered_stretch(kind: &str) -> bool {
    matches!(kind, "layered" | "layered-hdr")
}

/// Whether a first Stretch step of this kind can have core compression in
/// front of it. A layered stretch reads maps of its own. A masked stretch
/// holds bright cores back itself, and works on the input up to its
/// brightest sample, which core compression would change.
pub fn takes_core_compression(kind: &str) -> bool {
    !is_layered_stretch(kind) && kind != "masked"
}

/// The number of passes of a masked stretch, as Seiza names the setting.
/// It is a whole number.
pub const MASKED_ITERATIONS: &str = "iterations";

/// Where a generalized hyperbolic stretch leaves its SDR shape for an HDR
/// picture's headroom, as Seiza names the setting: a brightness the stretch
/// receives, between its black point (0) and its white point (1).
pub const GHS_HEADROOM_START: &str = "headroom_start";

/// The share of the picture's headroom, in stops, that the brightest sample
/// of a generalized hyperbolic stretch reaches, as Seiza names the setting.
pub const GHS_HEADROOM_STRENGTH: &str = "headroom_strength";

/// Where the Star stretch's stars continue above SDR white: the stretched
/// stars' brightness, from 0.1 to 0.95, above which they rise into the
/// headroom. Lower, more and fainter stars do. Unset, it is the picture's
/// Knee. In an SDR picture the stars come back under white from here, with
/// each pixel's color kept.
pub const STAR_HEADROOM_FROM: &str = "headroom_from";

/// The share of the picture's headroom, in stops, that the Star stretch's
/// brightest star reaches, from 0 to 1. Unset, it is 0: the stars end at
/// SDR white, as they did before the setting. An SDR picture's stars rise
/// by this share of [`DEFAULT_HEADROOM`] and are then brought back under
/// white, the brightest of a pixel's channels along a roll-off and the
/// others scaled with it, so a star's channels end further apart than the
/// curve alone leaves them and the star has more color.
pub const STAR_HEADROOM_AMOUNT: &str = "headroom_amount";

/// How much the Star stretch holds its brightest stars back from white,
/// from 0 to 1. At 0 the curve is Seiza's star stretch alone, which draws
/// every star brighter than a few hundredths of the brightest as white in
/// every channel, so the cores have no color. Above 0 the curve rolls off
/// from a knee to white at the brightest star, and the cores keep their
/// brightness apart, channel by channel. The knee is at 0.95 of white at
/// the smallest setting and at 0.3 at 1. Unset, it is
/// [`STAR_PRESERVE_HIGHLIGHTS_DEFAULT`].
pub const STAR_PRESERVE_HIGHLIGHTS: &str = "preserve_highlights";

/// [`STAR_PRESERVE_HIGHLIGHTS`] of a Star stretch that does not give it.
pub const STAR_PRESERVE_HIGHLIGHTS_DEFAULT: f64 = 0.5;

/// [`STAR_PRESERVE_HIGHLIGHTS`] of `settings`, held to its slider's range.
pub fn star_preserve_highlights(settings: &Value) -> f64 {
    settings[STAR_PRESERVE_HIGHLIGHTS]
        .as_f64()
        .unwrap_or(STAR_PRESERVE_HIGHLIGHTS_DEFAULT)
        .clamp(0.0, 1.0)
}

/// Whether the Star stretch keeps each star's color. On, each star is
/// found and drawn in one color, measured from all of its light outside
/// the core, with its brightness from the curve of the brightest of its
/// channels at each pixel. Off, the curve is run on each channel, which
/// draws the channels of a bright star closer together the brighter it is,
/// until the core is white. Unset, it is off.
///
/// On, the stars are worked out again from the whole image when the Star
/// stretch's settings change, as they are with a Star reduction. Off, the
/// curve is drawn on the canvas as the slider moves.
pub const STAR_KEEP_COLOR: &str = "keep_color";

/// [`STAR_KEEP_COLOR`] of `settings`: off unless it is set to on.
pub fn star_keeps_color(settings: &Value) -> bool {
    settings[STAR_KEEP_COLOR].as_bool().unwrap_or(false)
}

/// The Star stretch's HDR settings ([`STAR_HEADROOM_FROM`] and
/// [`STAR_HEADROOM_AMOUNT`]) of `settings`, the first defaulting to the
/// picture's `knee`, each held to its slider's range.
pub fn star_hdr(settings: &Value, knee: f64) -> (f64, f64) {
    let from = settings[STAR_HEADROOM_FROM]
        .as_f64()
        .unwrap_or(knee)
        .clamp(0.1, 0.95);
    let amount = settings[STAR_HEADROOM_AMOUNT]
        .as_f64()
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
    (from, amount)
}

/// Whether `key` is one of a stretch's HDR settings, which have sliders
/// only on an input's first Stretch step and only while the picture is HDR.
pub fn is_hdr_setting(key: &str) -> bool {
    key == GHS_HEADROOM_START || key == GHS_HEADROOM_STRENGTH
}

/// The settings of one of Seiza's stretches that a slider sets: Seiza's
/// name for the setting, a label, and the range the slider covers.
pub fn stretch_settings(kind: &str) -> &'static [(&'static str, &'static str, f64, f64)] {
    match kind {
        "layered" => &[
            ("target_background", "Background", 0.05, 0.5),
            ("aggressiveness", "Black point", 0.0, 1.0),
            ("dynamic_range_compression", "Star cores", 0.0, 1.0),
            (FAINT_LIGHT, "Faint light", 0.0, 1.0),
            ("contrast_recovery", "Contrast", 0.0, 1.0),
            ("sky_floor", "Sky floor", 0.0, 0.5),
        ],
        "layered-hdr" => &[
            ("target_background", "Background", 0.05, 0.5),
            ("aggressiveness", "Black point", 0.0, 1.0),
            (FAINT_LIGHT, "Faint light", 0.0, 1.0),
            ("contrast_recovery", "Contrast", 0.0, 1.0),
            ("knee", "Knee", 0.5, 0.95),
            ("core_compression", "Core compression", 0.0, 1.0),
            ("core_threshold", "Core from, σ", 10.0, 500.0),
            ("core_scale", "Core size, px", 2.0, 64.0),
            ("sky_floor", "Sky floor", 0.0, 0.5),
        ],
        "auto-mtf" => &[
            ("target_median", "Background", 0.05, 0.5),
            ("shadows_clip", "Shadows clip", -5.0, 0.0),
        ],
        "median-anchor" => &[
            ("target_median", "Background", 0.05, 0.5),
            ("black_point_sigma", "Black point, σ", 0.5, 6.0),
            ("curves_boost", "Curves boost", 0.0, 0.9),
            ("hdr_amount", "Highlight compression", 0.0, 1.0),
            ("hdr_knee", "Compress from", 0.3, 0.95),
        ],
        // The black point's clipping fraction and the limits of what is
        // read as background stay at Seiza's values: their ranges are too
        // fine for a slider.
        "masked" => &[
            ("target_background", "Background", 0.05, 0.5),
            (MASKED_ITERATIONS, "Iterations", 10.0, 1000.0),
        ],
        "ghs" => &[
            ("stretch_factor", "Stretch factor", 0.0, 10.0),
            ("local_intensity", "Local intensity", -5.0, 15.0),
            ("symmetry_point", "Symmetry point", 0.0, 1.0),
            ("protect_shadows", "Protect below", 0.0, 1.0),
            ("protect_highlights", "Protect above", 0.0, 1.0),
            ("black", "Black point", 0.0, 0.5),
            ("white", "White point", 0.5, 1.0),
            // The HDR settings: see `is_hdr_setting`.
            (GHS_HEADROOM_START, "Headroom from", 0.0, 1.0),
            (GHS_HEADROOM_STRENGTH, "Headroom amount", 0.0, 1.0),
        ],
        "linear" => &[
            ("black", "Black point", 0.0, 0.5),
            ("white", "White point", 0.5, 1.0),
        ],
        "asinh" => &[
            ("black", "Black point", 0.0, 0.5),
            ("white", "White point", 0.5, 1.0),
            ("strength", "Strength", 1.0, 500.0),
        ],
        "percentile-asinh" => &[
            ("black_percentile", "Black percentile", 0.0, 0.2),
            ("white_percentile", "White percentile", 0.9, 1.0),
            ("strength", "Strength", 1.0, 500.0),
        ],
        "mtf" => &[
            ("shadows", "Shadows", 0.0, 0.5),
            ("midtone", "Midtone", 0.01, 0.99),
            ("highlights", "Highlights", 0.5, 1.0),
        ],
        "ht" => &[
            ("shadows", "Shadows", 0.0, 0.5),
            ("midtone", "Midtone", 0.01, 0.99),
            ("highlights", "Highlights", 0.5, 1.0),
        ],
        _ => &[],
    }
}

/// How an output stretch treats the channels: Seiza's name for the
/// treatment, and a label.
pub const COLOR_STRATEGIES: [(&str, &str); 3] = [
    ("linked", "Linked"),
    ("unlinked", "Each channel"),
    ("luminance-preserving", "Luminance"),
];

/// What a tone curve applies to: Seiza's name, and a label.
pub const CURVE_CHANNELS: [(&str, &str); 2] = [("luminance", "Luminance"), ("rgb", "RGB")];

/// The labels of a tone curve's splits, in order: where each region ends.
pub const SPLIT_LABELS: [&str; 3] = ["Shadows end", "Darks end", "Lights end"];

/// The highest sky floor, as the layered stretches' own goes.
pub const MAX_SKY_FLOOR: f64 = 0.5;

/// The core compression's threshold, from and to, in noise sigmas.
pub const CORE_THRESHOLD: (f64, f64) = (5.0, 1000.0);

/// The core compression's size, from and to, in pixels.
pub const CORE_SCALE: (f64, f64) = (1.0, 256.0);

/// The narrowband balance's settings a person moves: the key, its label,
/// and its range.
pub const BALANCE_CONTROLS: [(&str, &str, f64, f64); 3] = [
    ("shadow_protection", "Shadow protection", 0.0, 1.0),
    ("oiii_boost", "OIII boost", 0.25, 4.0),
    ("sii_boost", "SII boost", 0.25, 4.0),
];

/// A Deconvolution step's settings, as Seiza names them, each with a label
/// and the range its slider covers.
pub const DECONVOLUTION_SETTINGS: [(&str, &str, f64, f64); 5] = [
    ("psf_fwhm_pixels", "Star width", 0.5, 12.0),
    ("iterations", "Passes", 1.0, 30.0),
    ("amount", "Amount", 0.0, 1.0),
    ("noise_fraction", "Noise floor", 0.0, 0.02),
    ("max_correction", "Max change", 1.0, 5.0),
];

/// What a Multiscale HDR step works on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MultiscaleOf {
    /// Bright areas, such as a core pressed against white.
    BrightAreas,
    /// What is darker than its surroundings, such as a dark nebula.
    DarkStructure,
}

impl MultiscaleOf {
    /// Seiza's word for it, which the step's settings hold.
    pub fn word(self) -> &'static str {
        match self {
            Self::BrightAreas => "hdr",
            Self::DarkStructure => "dark",
        }
    }

    /// What the step works on by its settings. A step that does not say
    /// works on bright areas, as every one did before it was a choice.
    pub fn of(settings: &Value) -> Self {
        if settings[MULTISCALE_MODE].as_str() == Some(Self::DarkStructure.word()) {
            Self::DarkStructure
        } else {
            Self::BrightAreas
        }
    }

    /// Whether the step reads the control `key` while it works on this.
    pub fn reads(self, key: &str) -> bool {
        match key {
            "amount" | "scale" => true,
            "protect_below" => self == Self::DarkStructure,
            _ => self == Self::BrightAreas,
        }
    }
}

/// The key of a Multiscale HDR step's setting that says what it works on,
/// its label, and what there is to choose, with labels.
pub const MULTISCALE_MODE: &str = "mode";
pub const MULTISCALE_MODE_LABEL: &str = "Areas";
pub const MULTISCALE_MODES: [(MultiscaleOf, &str); 2] = [
    (MultiscaleOf::BrightAreas, "Bright"),
    (MultiscaleOf::DarkStructure, "Dark structure"),
];

/// The settings an HDR to SDR step reads.
pub const HDR_TO_SDR_KEYS: [&str; 3] = ["starts_at", "scale", "detail"];

/// The settings of a Tone and color step that are a length in pixels.
pub const TONE_SCALES: [&str; 2] = ["texture_scale", "clarity_scale"];

/// The range of an operation's amount, for the operations with one.
pub fn amount_range(operation: &str) -> Option<(f32, f32)> {
    match operation {
        own::EXPOSURE => Some((-2.0, 2.0)),
        own::CURVES => Some((-1.0, 1.0)),
        own::SATURATION => Some((0.0, 2.0)),
        own::BLACK_POINT => Some((0.0, 0.9)),
        op::GREEN_REDUCTION => Some((0.0, 1.0)),
        op::BACKGROUND => Some((0.0, 1.0)),
        op::STAR_STRETCH => Some((0.0, 8.0)),
        _ => None,
    }
}

/// The setting that holds an operation's amount. Background extraction
/// keeps PSF Guard's settings, where the amount is `strength`.
pub fn amount_key(operation: &str) -> &'static str {
    if operation == op::BACKGROUND {
        "strength"
    } else {
        super::AMOUNT
    }
}

/// The color mixer's groups, one per range of hue, in Seiza's order: the
/// start of each group's keys in the settings, and its label.
pub const MIXER_GROUPS: [(&str, &str); 8] = [
    ("red", "Red"),
    ("orange", "Orange"),
    ("yellow", "Yellow"),
    ("green", "Green"),
    ("aqua", "Aqua"),
    ("blue", "Blue"),
    ("purple", "Purple"),
    ("magenta", "Magenta"),
];

/// The color grading's groups: the three tonal ranges, then every pixel.
pub const GRADING_GROUPS: [(&str, &str); 4] = [
    ("shadows", "Shadows"),
    ("midtones", "Midtones"),
    ("highlights", "Highlights"),
    ("global", "Whole picture"),
];

/// The picture's HDR headroom control: how far above SDR white an HDR
/// picture reaches, in stops. The least is half a stop: with none, an HDR
/// picture is an SDR one, which the HDR switch turned off says.
pub const HEADROOM: (&str, &str, f32, f32) = (
    "headroom",
    "Headroom",
    0.5,
    seiza_compose::tone::MAX_HEADROOM,
);

/// The picture's HDR knee control: where each stretch's continuation into
/// the headroom starts, as the stretch's output.
pub const HDR_KNEE: (&str, &str, f32, f32) = ("hdr_knee", "Knee", 0.3, 0.95);

/// The knee of the picture's roll-off above its peak: where the roll-off
/// starts, as a share of the peak. Seiza's range and default.
pub const ROLL_OFF_KNEE: (&str, &str, f32, f32) = (
    "roll_off",
    "Knee",
    seiza_compose::roll_off::KNEE.2,
    seiza_compose::roll_off::KNEE.3,
);

/// The knee a roll-off starts with when it is turned on.
pub const DEFAULT_ROLL_OFF_KNEE: f32 = seiza_compose::roll_off::DEFAULT_KNEE;

/// The HDR knee of a picture that sets none: three quarters of white.
pub const DEFAULT_HDR_KNEE: f32 = 0.75;

/// The headroom a picture has when HDR is first turned on: two stops, four
/// times SDR white's light.
pub const DEFAULT_HEADROOM: f32 = 2.0;

/// The high end of a range mask that selects up to the brightest, however
/// far above SDR white an HDR picture goes.
pub const RANGE_BRIGHTEST: f32 = 1.0e6;
/// Where the To slider means the brightest.
pub const RANGE_TOP_POSITION: f32 = 0.995;
/// The widest feather the Softness slider gives.
pub const RANGE_MAX_FEATHER: f32 = 0.5;

/// The controls of a Compress highlights step, by their keys in its
/// settings: the level the range above the knee is brought under, from a
/// quarter of SDR white to the brightest value the most headroom allows,
/// and the knee, where the compression starts, as a share of that level.
pub fn compress_controls() -> [(&'static str, &'static str, f32, f32); 2] {
    let most = seiza_stretch::extended_srgb_encode(seiza_compose::tone::MAX_HEADROOM.exp2());
    [
        ("ceiling", "Compress to", 0.25, most),
        ("knee", "Knee", 0.0, seiza_compose::roll_off::MAX_KNEE_SHARE),
    ]
}
/// What a new Compress highlights step's controls are at: SDR white, from
/// four fifths of it.
pub const COMPRESS_DEFAULTS: [f32; 2] = [1.0, seiza_compose::roll_off::DEFAULT_KNEE];
/// The least change a slider of a Compress highlights step makes.
pub const COMPRESS_STEPS: [f32; 2] = [0.01, 0.01];

/// The canvas's adjustments a person adds above a layer or on the picture.
pub const ADJUSTMENT_NAMES: [&str; 5] = [
    own::EXPOSURE,
    own::CURVES,
    own::SATURATION,
    op::GREEN_REDUCTION,
    own::BLACK_POINT,
];

/// The steps offered on the combined picture, each with the samples it
/// works on.
pub const PICTURE_STEPS: [(&str, Accepts); 16] = [
    (op::OUTPUT_STRETCH, Accepts::Display),
    (own::WHITE_BALANCE, Accepts::Display),
    (own::TONE, Accepts::Display),
    (own::TONE_CURVE, Accepts::Display),
    (own::COLOR_MIXER, Accepts::Display),
    (own::COLOR_GRADING, Accepts::Display),
    (own::MULTISCALE_HDR, Accepts::Display),
    (own::HDR_TO_SDR, Accepts::Display),
    (own::UNSHARP_MASK, Accepts::Display),
    (own::GLOW, Accepts::Display),
    (own::COLOR_NOISE, Accepts::Display),
    (own::LOCAL_EQUALIZATION, Accepts::Display),
    (own::COMPRESS_HIGHLIGHTS, Accepts::Display),
    (own::PIXEL_MATH, Accepts::Display),
    (own::CURVES, Accepts::Display),
    (own::SATURATION, Accepts::Display),
];

/// The steps a person can add to the picture without a canvas tool, as the
/// menus list them: in groups by what they change, each with its heading,
/// and in each group the step reached for most often first.
pub const PICTURE_STEP_GROUPS: [(&str, &[&str]); 4] = [
    (
        "Tone",
        &[
            own::EXPOSURE,
            own::BLACK_POINT,
            own::CURVES,
            own::TONE_CURVE,
            own::TONE,
            op::OUTPUT_STRETCH,
        ],
    ),
    (
        "Color",
        &[
            own::WHITE_BALANCE,
            own::SATURATION,
            own::COLOR_MIXER,
            own::COLOR_GRADING,
            op::GREEN_REDUCTION,
            own::COLOR_NOISE,
        ],
    ),
    (
        "HDR",
        &[
            own::COMPRESS_HIGHLIGHTS,
            own::MULTISCALE_HDR,
            own::HDR_TO_SDR,
        ],
    ),
    (
        "More",
        &[
            own::UNSHARP_MASK,
            own::LOCAL_EQUALIZATION,
            own::GLOW,
            own::PIXEL_MATH,
        ],
    ),
];

/// The steps a person can add to the picture without a canvas tool, in the
/// order PSF Studio's menu lists them ([`PICTURE_STEP_GROUPS`]). Each with
/// the samples it works on.
pub fn addable_picture_steps() -> Vec<(&'static str, Accepts)> {
    PICTURE_STEP_GROUPS
        .iter()
        .flat_map(|(_, names)| names.iter())
        .map(|name| {
            let accepts = PICTURE_STEPS
                .iter()
                .find(|(known, _)| known == name)
                .map_or(Accepts::Display, |(_, accepts)| *accepts);
            (*name, accepts)
        })
        .collect()
}

/// The steps PSF Guard's web page adds to a picture and removes from one:
/// those of [`addable_picture_steps`] whose settings are controls the page
/// draws.
pub fn web_picture_steps() -> Vec<(&'static str, Accepts)> {
    addable_picture_steps()
        .into_iter()
        .filter(|(name, _)| matches!(step_controls(name), StepControls::Controls(_)))
        .collect()
}

/// A 32-bit number of Seiza's as the number a person wrote: 0.95, not
/// 0.949999988079071.
fn plain(value: f32) -> f64 {
    value.to_string().parse().unwrap_or(f64::from(value))
}

/// One choice of a [`ControlKind::Choice`].
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "ControlChoice"))]
pub struct Choice {
    /// The value the settings hold.
    pub value: String,
    pub label: String,
    /// When the choice is offered. Always, when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub shown_when: Vec<Shown>,
}

/// What kind of control a setting has.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ControlKind {
    Slider {
        min: f64,
        max: f64,
        /// The least change the slider makes. A value is rounded to it.
        step: f64,
        /// The decimals a value is shown with.
        decimals: u8,
        /// What follows the number, such as `px`. Empty for none.
        #[serde(skip_serializing_if = "str::is_empty")]
        unit: &'static str,
        /// Whether a value above 0 is shown with a plus sign.
        signed: bool,
        /// Whether the slider moves the value by ratio, not by difference.
        by_ratio: bool,
        /// Whether the value is shown as a percentage: 0.4 as 40%.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        percent: bool,
    },
    Choice {
        choices: Vec<Choice>,
    },
    Switch,
    /// Pixel math a person writes: text, which may have several lines.
    Expression,
}

/// When a control, or a choice, is shown. Every condition of a list must
/// hold.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "ControlShown"))]
#[serde(tag = "when", rename_all = "snake_case")]
pub enum Shown {
    /// The control `id` of the same step has one of these values.
    ControlIs { id: String, any_of: Vec<String> },
    /// The control `id` of the same step has none of these values.
    ControlIsNot { id: String, any_of: Vec<String> },
    /// The slider `id` of the same step is above `value`.
    ControlAbove { id: String, value: f64 },
    /// The switch `id` of the same step is on.
    ControlOn { id: String },
    /// The picture is HDR.
    PictureHdr,
    /// The step is the first Stretch step of its input that is on: the
    /// one that reads the input as stacked.
    FirstStretch,
    /// The step is shown from a narrowband line's input, or for the whole
    /// picture.
    LineInput,
    /// The step is shown from a luminance, red, green or blue input, or for
    /// the whole picture.
    BroadbandInput,
    /// The step is for this group of stacks: `rgb` or `lines`.
    StackGroup { group: String },
    /// The step makes a sum named for a stack with one of these roles
    /// (`ha`, `luminance`, `red`), or the step's sum is not known.
    SumOf { any_of: Vec<String> },
}

/// One control: a setting a person sets without a canvas tool.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Control {
    /// The control's name among its step's controls.
    pub id: String,
    /// The keys down to the setting in the step's settings, joined by `/`,
    /// as [`super::step_setting`] takes them.
    pub path: String,
    pub label: String,
    /// The heading the control is listed under, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    #[serde(flatten)]
    pub kind: ControlKind,
    /// When the control is shown. Always, when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shown_when: Vec<Shown>,
}

/// The decimals a slider over `span` shows its value with.
fn decimals_for(span: f64) -> u8 {
    if span >= 100.0 {
        0
    } else if span >= 20.0 {
        1
    } else if span > 0.25 {
        2
    } else {
        4
    }
}

impl Control {
    /// A slider from `min` to `max`, whose id is its path.
    fn slider(path: &str, label: &str, min: f64, max: f64) -> Self {
        let decimals = decimals_for(max - min);
        Self {
            id: path.to_string(),
            path: path.to_string(),
            label: label.to_string(),
            heading: None,
            kind: ControlKind::Slider {
                min,
                max,
                step: 10f64.powi(-i32::from(decimals)),
                decimals,
                unit: "",
                signed: min < 0.0,
                by_ratio: false,
                percent: false,
            },
            shown_when: Vec::new(),
        }
    }

    /// One of Seiza's controls: a key, a label and a 32-bit range.
    fn seiza((key, label, low, high): (&str, &str, f32, f32)) -> Self {
        Self::slider(key, label, plain(low), plain(high))
    }

    fn choice(path: &str, label: &str, choices: &[(&str, &str)]) -> Self {
        Self {
            id: path.to_string(),
            path: path.to_string(),
            label: label.to_string(),
            heading: None,
            kind: ControlKind::Choice {
                choices: choices
                    .iter()
                    .map(|(value, label)| Choice {
                        value: value.to_string(),
                        label: label.to_string(),
                        shown_when: Vec::new(),
                    })
                    .collect(),
            },
            shown_when: Vec::new(),
        }
    }

    fn switch(path: &str, label: &str) -> Self {
        Self {
            id: path.to_string(),
            path: path.to_string(),
            label: label.to_string(),
            heading: None,
            kind: ControlKind::Switch,
            shown_when: Vec::new(),
        }
    }

    fn expression(path: &str, label: &str) -> Self {
        Self {
            id: path.to_string(),
            path: path.to_string(),
            label: label.to_string(),
            heading: None,
            kind: ControlKind::Expression,
            shown_when: Vec::new(),
        }
    }

    fn id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    fn under(mut self, heading: &str) -> Self {
        self.heading = Some(heading.to_string());
        self
    }

    fn when(mut self, shown: Shown) -> Self {
        self.shown_when.push(shown);
        self
    }

    /// The slider with a unit after its number, shown with `decimals`.
    fn shown_as(mut self, decimals: u8, unit: &'static str) -> Self {
        if let ControlKind::Slider {
            decimals: shown,
            unit: after,
            step,
            ..
        } = &mut self.kind
        {
            *shown = decimals;
            *after = unit;
            *step = 10f64.powi(-i32::from(decimals));
        }
        self
    }

    /// The slider with its value shown as a percentage, to the percent.
    fn percent(mut self) -> Self {
        if let ControlKind::Slider { percent, .. } = &mut self.kind {
            *percent = true;
        }
        self.shown_as(2, "")
    }

    fn by_ratio(mut self) -> Self {
        if let ControlKind::Slider { by_ratio, .. } = &mut self.kind {
            *by_ratio = true;
        }
        self
    }

    /// The slider's range, when the control is one.
    pub fn range(&self) -> Option<(f64, f64)> {
        match self.kind {
            ControlKind::Slider { min, max, .. } => Some((min, max)),
            _ => None,
        }
    }
}

/// The controls of a step's operation, or why it has none.
#[derive(Clone, Debug, PartialEq)]
pub enum StepControls {
    Controls(Vec<Control>),
    /// The operation has no control here, and why.
    NoControls(&'static str),
}

impl StepControls {
    /// The controls, none for an operation without any.
    pub fn list(self) -> Vec<Control> {
        match self {
            Self::Controls(controls) => controls,
            Self::NoControls(_) => Vec::new(),
        }
    }
}

const NO_SETTINGS: &str = "The step has no settings. Turn it on or off.";
const TOOL_SETTINGS: &str =
    "A tool's settings come from the tool's provider on the computer that runs it. Set them in PSF Studio.";

/// The id of a stretch's kind.
const STRETCH_KIND: &str = "model/type";
/// The id of a Background extraction step's method.
const BACKGROUND_METHOD: &str = "method";
/// The id of the core compression's amount.
const CORE_AMOUNT: &str = "core_compression/amount";

fn layered_kinds() -> Vec<String> {
    vec!["layered".to_string(), "layered-hdr".to_string()]
}

/// The kinds a first Stretch step has no core compression with; see
/// [`takes_core_compression`].
fn kinds_without_core_compression() -> Vec<String> {
    STRETCHES
        .iter()
        .map(|(kind, _)| *kind)
        .filter(|kind| !takes_core_compression(kind))
        .map(str::to_string)
        .collect()
}

/// The settings of Seiza's stretches that are set finely: the points of a
/// stretch of linear data, where a black point of 0.003 and one of 0.01 are
/// different pictures. PSF Studio places them to any digit with a fine
/// drag or a typed value, so their sliders step by [`FINE_DECIMALS`]
/// decimals, and not by the two that [`decimals_for`] gives their range.
const FINE_STRETCH_SETTINGS: [&str; 8] = [
    "black",
    "white",
    "shadows",
    "midtone",
    "highlights",
    "symmetry_point",
    "protect_shadows",
    "protect_highlights",
];

/// The decimals a finely set slider steps by and shows: as many as PSF
/// Studio shows of a value.
const FINE_DECIMALS: u8 = 4;

/// The controls of a Stretch or an Output stretch step.
fn stretch_controls(output: bool) -> Vec<Control> {
    let mut kind = Control::choice(STRETCH_KIND, "Stretch", &STRETCHES);
    if let ControlKind::Choice { choices } = &mut kind.kind {
        for choice in choices.iter_mut() {
            if is_layered_stretch(&choice.value) {
                choice.shown_when.push(Shown::FirstStretch);
            }
        }
        // A layered stretch of the whole picture is not drawn.
        if output {
            choices.retain(|choice| !is_layered_stretch(&choice.value));
        }
    }
    let mut controls = vec![kind];
    if output {
        controls.push(Control::choice(
            "color_strategy",
            "Channels",
            &COLOR_STRATEGIES,
        ));
    }
    for (name, _) in STRETCHES {
        if output && is_layered_stretch(name) {
            continue;
        }
        for (key, label, low, high) in stretch_settings(name) {
            let hdr = is_hdr_setting(key);
            // An output stretch reaches no headroom of its own.
            if hdr && output {
                continue;
            }
            let mut control = Control::slider(&format!("model/{key}"), label, *low, *high)
                .id(format!("{name}/{key}"))
                .when(Shown::ControlIs {
                    id: STRETCH_KIND.to_string(),
                    any_of: vec![name.to_string()],
                });
            if FINE_STRETCH_SETTINGS.contains(key) {
                control = control.shown_as(FINE_DECIMALS, "");
            }
            if name == "masked" && *key == MASKED_ITERATIONS {
                control = control.shown_as(0, "").by_ratio();
            }
            if hdr {
                control = control
                    .under("HDR")
                    .when(Shown::PictureHdr)
                    .when(Shown::FirstStretch);
            }
            controls.push(control);
        }
    }
    if !output {
        let not_layered = || Shown::ControlIsNot {
            id: STRETCH_KIND.to_string(),
            any_of: layered_kinds(),
        };
        controls.push(
            Control::slider(SKY_FLOOR, "Sky floor", 0.0, MAX_SKY_FLOOR)
                .shown_as(FINE_DECIMALS, "")
                .when(not_layered()),
        );
        let core = |key: &str, label: &str, low: f64, high: f64| {
            Control::slider(&format!("{CORE_COMPRESSION}/{key}"), label, low, high)
                .under("Core compression")
                .when(Shown::ControlIsNot {
                    id: STRETCH_KIND.to_string(),
                    any_of: kinds_without_core_compression(),
                })
                .when(Shown::FirstStretch)
        };
        let above = || Shown::ControlAbove {
            id: CORE_AMOUNT.to_string(),
            value: 0.0,
        };
        controls.push(core("amount", "Amount", 0.0, 1.0));
        controls.push(
            core("threshold", "Threshold", CORE_THRESHOLD.0, CORE_THRESHOLD.1)
                .shown_as(0, "σ")
                .by_ratio()
                .when(above()),
        );
        controls.push(
            core("scale", "Size", CORE_SCALE.0, CORE_SCALE.1)
                .shown_as(0, "px")
                .by_ratio()
                .when(above()),
        );
    }
    controls
}

/// The controls of a Color mixer or a Color grading step: each group's
/// three, under the group's label, then a grading's Blending and Balance.
fn color_controls(grading: bool) -> Vec<Control> {
    use seiza_compose::grade::{
        BALANCE as GRADE_BALANCE, BLENDING, GRADE_CONTROLS, MIXER_CONTROLS,
    };
    let (groups, each): (&[(&str, &str)], _) = if grading {
        (&GRADING_GROUPS, GRADE_CONTROLS)
    } else {
        (&MIXER_GROUPS, MIXER_CONTROLS)
    };
    let mut controls = Vec::new();
    for (group, heading) in groups {
        for (key, label, low, high) in each {
            let control =
                Control::slider(&format!("{group}_{key}"), label, plain(low), plain(high))
                    .under(heading);
            // A hue in degrees around the color wheel, to a tenth.
            controls.push(if high > 2.0 {
                control.shown_as(1, "°")
            } else {
                control
            });
        }
    }
    if grading {
        controls.push(Control::seiza(BLENDING));
        controls.push(Control::seiza(GRADE_BALANCE));
    }
    controls
}

/// The controls of a Multiscale HDR or an HDR to SDR step: what Multiscale
/// HDR applies to, then Seiza's sliders, of which HDR to SDR has
/// [`HDR_TO_SDR_KEYS`].
fn multiscale_controls(to_sdr: bool) -> Vec<Control> {
    let mode = (!to_sdr).then(|| {
        Control::choice(
            MULTISCALE_MODE,
            MULTISCALE_MODE_LABEL,
            &MULTISCALE_MODES.map(|(mode, label)| (mode.word(), label)),
        )
    });
    let sliders = seiza_compose::multiscale::CONTROLS
        .iter()
        .filter(|(key, ..)| !to_sdr || HDR_TO_SDR_KEYS.contains(key))
        .map(|control| {
            let key = control.0;
            let slider = Control::seiza(*control);
            let slider = if key == "scale" {
                slider.shown_as(0, "px")
            } else {
                slider.shown_as(2, "")
            };
            // A control only one of the two modes reads is shown for it.
            let readers: Vec<String> = MULTISCALE_MODES
                .into_iter()
                .filter(|(mode, _)| mode.reads(key))
                .map(|(mode, _)| mode.word().to_string())
                .collect();
            if to_sdr || readers.len() == MULTISCALE_MODES.len() {
                slider
            } else {
                slider.when(Shown::ControlIs {
                    id: MULTISCALE_MODE.to_string(),
                    any_of: readers,
                })
            }
        });
    mode.into_iter().chain(sliders).collect()
}

/// The controls of a Tone curve step: its regions, where they meet, and
/// what it applies to. The curve's points are drawn on the canvas.
fn curve_controls() -> Vec<Control> {
    let mut controls: Vec<Control> = REGION_CONTROLS
        .iter()
        .map(|control| Control::seiza(*control).under("Regions"))
        .collect();
    for (at, label) in SPLIT_LABELS.iter().enumerate() {
        controls.push(
            Control::slider(
                &format!("splits/{at}"),
                label,
                plain(SPLIT_RANGE.0),
                plain(SPLIT_RANGE.1),
            )
            .under("Where the regions meet"),
        );
    }
    controls.push(Control::choice("channels", "Applies to", &CURVE_CHANNELS));
    controls
}

/// The controls of a Background extraction step: its amount, its method,
/// and the method's settings. A reference image is chosen in PSF Studio.
fn background_controls() -> Vec<Control> {
    let (low, high) = amount_range(op::BACKGROUND).unwrap_or((0.0, 1.0));
    let methods: Vec<(&str, &str)> = Method::ALL
        .iter()
        .map(|method| (method.label(), method.label()))
        .collect();
    let is = |method: Method| Shown::ControlIs {
        id: BACKGROUND_METHOD.to_string(),
        any_of: vec![method.label().to_string()],
    };
    let mut controls = vec![
        Control::slider(
            amount_key(op::BACKGROUND),
            "Amount",
            plain(low),
            plain(high),
        ),
        Control::choice(BACKGROUND_METHOD, "Method", &methods),
    ];
    for setting in background_method::SETTINGS {
        let mut control = Control::slider(
            &format!("config/model/{}", setting.key),
            setting.label,
            setting.low,
            setting.high,
        )
        .when(is(Method::Multiscale));
        if setting.by_ratio {
            control = control.by_ratio();
        }
        controls.push(control);
    }
    let smoothing = background_method::GRAXPERT_SMOOTHING;
    controls.push(
        Control::slider(
            &format!(
                "{}/parameters/{}",
                background_method::TOOL_KEY,
                smoothing.key
            ),
            smoothing.label,
            smoothing.low,
            smoothing.high,
        )
        .when(is(Method::GraXpert)),
    );
    controls
}

/// The controls of a step of `operation`: every control a person sets
/// without a canvas tool, or why the operation has none. A test fails when
/// an operation of [`STEP_OPERATIONS`] is not answered here.
pub fn step_controls(operation: &str) -> StepControls {
    use StepControls::{Controls, NoControls};
    if operation == op::STAR_STRETCH {
        let (low, high) = amount_range(operation).unwrap_or((0.0, 8.0));
        return Controls(vec![
            Control::slider(amount_key(operation), "Amount", plain(low), plain(high)),
            Control::slider(STAR_PRESERVE_HIGHLIGHTS, "Preserve highlights", 0.0, 1.0),
            Control::switch(STAR_KEEP_COLOR, "Keep star color"),
            Control::slider(STAR_HEADROOM_FROM, "Headroom from", 0.1, 0.95).under("Headroom"),
            Control::slider(STAR_HEADROOM_AMOUNT, "Headroom amount", 0.0, 1.0).under("Headroom"),
        ]);
    }
    if let Some((low, high)) = amount_range(operation).filter(|_| operation != op::BACKGROUND) {
        return Controls(vec![Control::slider(
            amount_key(operation),
            "Amount",
            plain(low),
            plain(high),
        )]);
    }
    match operation {
        own::TONE => Controls(
            seiza_compose::tone::CONTROLS
                .iter()
                .enumerate()
                .map(|(at, control)| {
                    let mut slider = Control::seiza(*control);
                    if TONE_SCALES.contains(&control.0) {
                        slider = slider.shown_as(0, "px");
                    }
                    // Camera Raw's Presence group: Texture, Clarity and
                    // Dehaze, then Vibrance and Saturation. Texture and
                    // Clarity are each followed by their scale.
                    if at >= 6 {
                        slider.under("Presence")
                    } else {
                        slider
                    }
                })
                .collect(),
        ),
        own::PIXEL_MATH => Controls(pixel_math_controls()),
        own::TONE_CURVE => Controls(curve_controls()),
        own::COLOR_MIXER => Controls(color_controls(false)),
        own::COLOR_GRADING => Controls(color_controls(true)),
        own::MULTISCALE_HDR => Controls(multiscale_controls(false)),
        own::HDR_TO_SDR => Controls(multiscale_controls(true)),
        own::WHITE_BALANCE => Controls(
            seiza_compose::white_balance::CONTROLS
                .iter()
                .map(|control| Control::seiza(*control))
                .collect(),
        ),
        own::COMPRESS_HIGHLIGHTS => Controls(
            compress_controls()
                .iter()
                .map(|control| Control::seiza(*control).shown_as(2, ""))
                .collect(),
        ),
        own::UNSHARP_MASK => Controls(seiza_sliders(
            &seiza_compose::sharpen::CONTROLS,
            &seiza_compose::sharpen::CONTROL_STEPS,
        )),
        own::GLOW => Controls(seiza_sliders(
            &seiza_compose::glow::CONTROLS,
            &seiza_compose::glow::CONTROL_STEPS,
        )),
        own::COLOR_NOISE => Controls(seiza_sliders(
            &seiza_compose::color_noise::CONTROLS,
            &seiza_compose::color_noise::CONTROL_STEPS,
        )),
        own::LOCAL_EQUALIZATION => Controls(seiza_sliders(
            &seiza_compose::equalize::CONTROLS,
            &seiza_compose::equalize::CONTROL_STEPS,
        )),
        op::STRETCH => Controls(stretch_controls(false)),
        op::OUTPUT_STRETCH => Controls(stretch_controls(true)),
        op::DECONVOLUTION => Controls(
            DECONVOLUTION_SETTINGS
                .iter()
                .map(|(key, label, low, high)| {
                    let slider = Control::slider(key, label, *low, *high);
                    match *key {
                        "psf_fwhm_pixels" => slider.shown_as(1, "px"),
                        "iterations" => slider.shown_as(0, ""),
                        "noise_fraction" => slider.shown_as(4, ""),
                        _ => slider.shown_as(2, ""),
                    }
                })
                .collect(),
        ),
        op::BACKGROUND => Controls(background_controls()),
        op::NARROWBAND => {
            let mut controls = vec![Control::switch(BALANCE, "Balance")];
            for (key, label, low, high) in BALANCE_CONTROLS {
                controls.push(
                    Control::slider(&format!("{BALANCE}/{key}"), label, low, high)
                        .shown_as(2, "")
                        .under("Balance")
                        .when(Shown::ControlOn {
                            id: BALANCE.to_string(),
                        }),
                );
            }
            Controls(controls)
        }
        op::COLOR_CALIBRATION => Controls(color_calibration_controls()),
        op::EMISSION => NoControls(
            "Continuum subtraction is chosen for Ha, OIII and SII together in PSF Studio, which adds each line as an input.",
        ),
        op::SHARPENING | op::NOISE_REDUCTION | op::STAR_REMOVAL | op::PROCESSING_TOOL => {
            NoControls(TOOL_SETTINGS)
        }
        op::CHANNEL_STACK => Controls(channel_stack_controls()),
        op::FOLLOW_CHANNELS | op::RC_ASTRO_INPUT | op::OTHER => NoControls(NO_SETTINGS),
        op::LINEAR_FIT => Controls(linear_fit_controls()),
        op::LINE_SUM => Controls(line_sum_controls()),
        _ => NoControls("PSF Studio has no controls for this step."),
    }
}

/// A slider for each of a Seiza step's `controls`, shown with the
/// decimals of its entry in `steps`, the least change a slider makes. A
/// Radius is in pixels.
/// The setting of a Pixel math step that chooses between one expression
/// for red, green and blue (`rgb`) and one for each (`split`).
pub const PIXEL_MATH_MODE: &str = "mode";

/// What a person can enter in a Pixel math expression, for a page that
/// shows the expressions. PSF Studio's inspector has its own longer text.
pub const PIXEL_MATH_HELP: &str = "r, g and b are the red, green and blue of the picture beneath this layer, and l is its luminance. In one expression for all three channels, t is the current channel. An input name, such as Ha or OIII, is that input after its own Stretch step. ~x means 1 - x, and ^ raises a value to a power. You can use min, max, mean, iif(condition, then, otherwise), rescale(x, low, high) and mtf(midtones, x). To reuse part of an expression, name it on a line of its own, such as m = OIII ^ ~OIII, and enter the name on a later line.";

/// A Pixel math step's controls: one expression for red, green and blue
/// or one for each, the expressions, and what happens to a result outside
/// the picture's range. The labels are the ones PSF Studio's inspector
/// has.
fn pixel_math_controls() -> Vec<Control> {
    let mode_is = |mode: &str| Shown::ControlIs {
        id: PIXEL_MATH_MODE.to_string(),
        any_of: vec![mode.to_string()],
    };
    let mut controls = vec![
        Control::choice(
            PIXEL_MATH_MODE,
            "Expressions",
            &[("rgb", "One for RGB"), ("split", "Split")],
        ),
        Control::expression(PIXEL_MATH_RGB, "Red, green and blue").when(mode_is("rgb")),
    ];
    controls.extend(
        PIXEL_MATH_CHANNELS
            .iter()
            .zip(["Red", "Green", "Blue"])
            .map(|(channel, label)| Control::expression(channel, label).when(mode_is("split"))),
    );
    controls.push(Control::choice(
        "result",
        "Result",
        &[("computed", "As computed"), ("rescale", "Rescale")],
    ));
    controls
}

fn seiza_sliders(
    controls: &[(&'static str, &'static str, f32, f32)],
    steps: &[f32],
) -> Vec<Control> {
    controls
        .iter()
        .zip(steps)
        .map(|(control, step)| {
            let decimals = (-step.log10()).round().max(0.0) as u8;
            let slider = Control::seiza(*control);
            slider.shown_as(decimals, if control.0 == "radius" { "px" } else { "" })
        })
        .collect()
}

/// The Linear fit step's one control, **Fit to**: the input the group's
/// others are brought to the levels of. A step shows the inputs of its own
/// group of stacks. Unset, it shows the group's usual reference, green or
/// H-alpha, which is what the step then fits to.
fn linear_fit_controls() -> Vec<Control> {
    let mut control = Control::choice(super::FIT_REFERENCE_KEY, "Fit to", &[]);
    if let ControlKind::Choice { choices } = &mut control.kind {
        for (group, members) in super::stack_groups() {
            for member in members {
                choices.push(Choice {
                    value: member.to_string(),
                    label: super::input_label(member, None),
                    shown_when: vec![Shown::StackGroup {
                        group: group.to_string(),
                    }],
                });
            }
        }
    }
    vec![control]
}

/// The Weighted sum step's controls: **Weights**, which says whether each
/// line's weight is measured or set by hand, and a weight for each line,
/// shown while they are set by hand. A weight for a line the picture lacks
/// is not read.
/// The Channel stack step's control: what preparing the picture does
/// with the stack's empty edges ([`crate::empty_edges`]).
fn channel_stack_controls() -> Vec<Control> {
    use super::{EMPTY_EDGES_KEPT, EMPTY_EDGES_KEY, EMPTY_EDGES_LEFT_OUT};
    vec![Control::choice(
        EMPTY_EDGES_KEY,
        "Empty edges",
        &[
            (EMPTY_EDGES_LEFT_OUT, "Left out"),
            (EMPTY_EDGES_KEPT, "Kept"),
        ],
    )]
}

fn line_sum_controls() -> Vec<Control> {
    use crate::line_sum::{BROADBAND, LINES, MANUAL, MEASURED, WEIGHTS_KEY};
    let mut controls = vec![Control::choice(
        WEIGHTS_KEY,
        "Weights",
        &[(MEASURED, "Measured"), (MANUAL, "Set by hand")],
    )];
    // A weight for each input a sum can add, shown for the sums that add
    // it: the lines for a sum of lines, luminance for a super luminance,
    // and red, green and blue for either sum of broadband stacks.
    let lines = LINES.map(|(line, _)| (line, vec![super::LINE_SUM_LEVEL]));
    let broadband = BROADBAND.map(|(stack, _)| {
        let mut sums = vec![super::SUPER_LUMINANCE_LEVEL];
        if stack != super::SUPER_LUMINANCE_LEVEL {
            sums.push(super::COLOR_SUM_LEVEL);
        }
        (stack, sums)
    });
    for (input, sums) in lines.into_iter().chain(broadband) {
        let mut weight = Control::slider(input, &super::input_label(input, None), 0.0, 1.0);
        weight.shown_when = vec![
            Shown::ControlIs {
                id: WEIGHTS_KEY.to_string(),
                any_of: vec![MANUAL.to_string()],
            },
            Shown::SumOf {
                any_of: sums.into_iter().map(String::from).collect(),
            },
        ];
        controls.push(weight);
    }
    controls
}

/// The Color calibration step's setting for the narrowband filters, which
/// may be another maker's than the LRGB filters; `none` calibrates no line.
/// Unset, it shows the LRGB filters' maker's narrowband filters when the
/// old Narrowband switch is on, which calibration then uses, and `none`
/// otherwise.
const NARROWBAND_FILTERS: &str = "narrowband_filters";

/// The narrowband filters of the maker of the LRGB filters `filters`, as
/// calibration uses them when no narrowband filters are chosen.
fn makers_narrowband_filters(filters: &str) -> Option<&'static str> {
    match filters {
        "chroma" => Some("chroma_3nm"),
        "antlia" => Some("antlia_3nm_pro"),
        "astronomik" => Some("astronomik_maxfr_6nm"),
        "baader" => Some("baader_ultra_3_5nm"),
        _ => None,
    }
}

/// The Color calibration step's controls: the filters and sensor whose
/// curves predict the stars' colors, and whether the narrowband lines are
/// calibrated too.
fn color_calibration_controls() -> Vec<Control> {
    vec![
        Control::choice(
            "filters",
            "LRGB filters",
            &[
                ("none", "None"),
                ("chroma", "Chroma LRGB"),
                ("antlia", "Antlia LRGB-V Pro"),
                ("astronomik", "Astronomik Deep-Sky RGB"),
                ("baader", "Baader LRGB CMOS"),
                ("chroma_sloan", "Chroma Sloan"),
            ],
        )
        .when(Shown::BroadbandInput),
        Control::choice(
            "sensor",
            "Sensor",
            &[
                ("auto", "From camera"),
                ("sony_imx571", "IMX571 mono"),
                ("sony_imx455", "IMX455 mono"),
                ("sony_imx585", "IMX585 mono"),
                ("sony_imx533", "IMX533 mono"),
                ("sony_imx571_color", "IMX571 color"),
                ("sony_imx455_color", "IMX455 color"),
                ("sony_imx585_color", "IMX585 color"),
                ("sony_imx533_color", "IMX533 color"),
                ("sony_imx294_color", "IMX294 color"),
            ],
        ),
        Control::choice(
            NARROWBAND_FILTERS,
            "Narrowband filters",
            &[
                ("none", "None"),
                ("chroma_3nm", "Chroma 3 nm"),
                ("chroma_5nm", "Chroma 5 nm"),
                ("chroma_8nm", "Chroma 8 nm"),
                ("antlia_3nm_pro", "Antlia 3 nm Pro"),
                ("antlia_4_5nm_edge", "Antlia 4.5 nm Edge"),
                ("astronomik_maxfr_6nm", "Astronomik MaxFR 6 nm"),
                ("astronomik_maxfr_12nm", "Astronomik MaxFR 12 nm"),
                ("baader_ultra_3_5nm", "Baader Ultra-Narrowband 3.5 nm"),
                ("baader_cmos_6_5nm", "Baader CMOS 6.5 nm"),
            ],
        )
        .when(Shown::LineInput),
        Control::switch("neutralize_background", "Neutral sky").when(Shown::BroadbandInput),
    ]
}

/// A layer's controls: its opacity and how it blends.
pub fn layer_controls() -> Vec<Control> {
    let blends: Vec<(String, String)> = BlendMode::ALL
        .iter()
        .map(|mode| (mode.to_string(), mode.label().to_string()))
        .collect();
    let blends: Vec<(&str, &str)> = blends
        .iter()
        .map(|(value, label)| (value.as_str(), label.as_str()))
        .collect();
    vec![
        opacity_control(),
        Control::choice("blend", "Blend", &blends),
    ]
}

/// The opacity of a layer, or of a step of a layer or of the picture.
pub fn opacity_control() -> Control {
    Control::slider("opacity", "Opacity", 0.0, 1.0).percent()
}

/// The label of the control `id` of a step of `operation`: the words PSF
/// Studio's inspector and the web page both show. Empty for a control the
/// operation does not have.
pub fn step_control_label(operation: &str, id: &str) -> String {
    step_controls(operation)
        .list()
        .into_iter()
        .find(|control| control.id == id)
        .map(|control| control.label)
        .unwrap_or_default()
}

/// The label of the control `id` among `controls`. Empty when it is not
/// there.
pub fn control_label(controls: &[Control], id: &str) -> String {
    controls
        .iter()
        .find(|control| control.id == id)
        .map(|control| control.label.clone())
        .unwrap_or_default()
}

/// The picture's controls: whether it is HDR, its headroom and its knee.
pub fn picture_controls() -> Vec<Control> {
    let on = || Shown::ControlOn {
        id: "hdr".to_string(),
    };
    vec![
        Control::switch("hdr", "HDR"),
        Control::seiza(HEADROOM).shown_as(1, "stops").when(on()),
        Control::seiza(HDR_KNEE).when(on()),
    ]
}

/// The numbers of a mask by brightness: From, To and Softness.
pub fn range_mask_controls() -> Vec<Control> {
    vec![
        Control::slider("low", "From", 0.0, 1.0),
        Control::slider("high", "To", 0.0, 1.0),
        Control::slider("feather", "Softness", 0.0, plain(RANGE_MAX_FEATHER)),
    ]
}

/// What a step's controls need to know of the picture around the step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlContext {
    /// Whether the picture is HDR.
    pub picture_hdr: bool,
    /// The picture's HDR knee.
    pub knee: f64,
    /// Whether the step is its input's first Stretch step that is on.
    pub first_stretch: bool,
    /// For a step shared by every input, such as Color calibration, the
    /// kind of input it is shown from: `Some(true)` for a narrowband line
    /// (H-alpha, OIII, SII), `Some(false)` for luminance, red, green or
    /// blue, and `None` when it is shown for the whole picture.
    pub line_input: Option<bool>,
    /// The group of stacks a step is for, `rgb` or `lines`, when its band
    /// is one, a further set such as `rgb.2` among them.
    pub stack_group: Option<&'static str>,
    /// For a step whose band is a sum of stacks, the role of the stack the
    /// sum is named for: `ha`, `luminance` or `red`.
    pub sum_level: Option<&'static str>,
}

impl Default for ControlContext {
    fn default() -> Self {
        Self {
            picture_hdr: false,
            knee: f64::from(DEFAULT_HDR_KNEE),
            first_stretch: true,
            line_input: None,
            stack_group: None,
            sum_level: None,
        }
    }
}

/// The value at `path` in `settings`. A key that is a whole number reads
/// that item of a list.
pub(super) fn at_path<'a>(settings: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('/')
        .try_fold(settings, |value, key| match value {
            Value::Array(list) => list.get(key.parse::<usize>().ok()?),
            _ => value.get(key),
        })
}

/// The value the slider of a generalized hyperbolic stretch's HDR setting
/// `key` shows. A stretch with no **Headroom from** of its own leaves
/// its SDR shape at the picture's `knee`, so the slider shows the
/// brightness where the stretch's curve reaches that knee. **Headroom
/// strength** is 1 until it is set.
pub fn ghs_hdr_value(model: &Value, key: &str, knee: f64) -> f64 {
    if let Some(value) = model[key].as_f64() {
        return value;
    }
    if key == GHS_HEADROOM_STRENGTH {
        return 1.0;
    }
    let curve = serde_json::from_value::<StretchModel>(model.clone())
        .ok()
        .and_then(|model| {
            seiza_stretch::StretchConfig {
                model,
                color_strategy: Default::default(),
                max_analysis_samples: 1,
            }
            .resolve_explicit(1)
            .ok()
        })
        .map(|plan| plan.curves()[0]);
    match curve {
        Some(seiza_stretch::ResolvedCurve::Ghs(ghs)) => ghs.input_at(knee),
        // With no stretch factor the curve is linear between the black and
        // white points, and reaches the knee at the knee.
        _ => knee,
    }
}

/// Keeps a stretch's `model` one Seiza reads after its setting `changed`
/// moved. A generalized hyperbolic stretch stays in the order Seiza asks
/// for: shadow protection at or below the symmetry point, and highlight
/// protection at or above it. A masked stretch's passes are a whole number
/// from 1 through Seiza's most.
pub fn keep_stretch_valid(model: &mut Value, changed: &str) {
    // Seiza reads a masked stretch's passes as a whole number.
    if model["type"] == "masked" {
        if let Some(passes) = model[MASKED_ITERATIONS].as_f64() {
            let most = f64::from(seiza_stretch::MASKED_MAX_ITERATIONS);
            model[MASKED_ITERATIONS] = (passes.round().clamp(1.0, most) as u64).into();
        }
        return;
    }
    if model["type"] != "ghs" {
        return;
    }
    let value = |model: &Value, key: &str| stretch_setting(model, key).unwrap_or(0.0);
    let symmetry = value(model, "symmetry_point");
    match changed {
        "protect_shadows" => model["protect_shadows"] = value(model, changed).min(symmetry).into(),
        "protect_highlights" => {
            model["protect_highlights"] = value(model, changed).max(symmetry).into()
        }
        _ => {
            model["protect_shadows"] = value(model, "protect_shadows").min(symmetry).into();
            model["protect_highlights"] = value(model, "protect_highlights").max(symmetry).into();
        }
    }
}

/// The tone curve a step's settings hold, held to what a curve can draw.
fn curve_of(settings: &Value) -> ToneCurve {
    serde_json::from_value::<ToneCurve>(filled_settings(own::TONE_CURVE, settings))
        .unwrap_or_default()
        .held()
}

/// The value `control` shows for a step of `operation` with `settings`:
/// the step's own, or the one the step runs with when it leaves the
/// setting out. A number for a slider, a word for a choice, true or
/// false for a switch, and the text of an expression.
pub fn control_value(
    operation: &str,
    settings: &Value,
    control: &Control,
    context: &ControlContext,
) -> Value {
    let stretch = operation == op::STRETCH || operation == op::OUTPUT_STRETCH;
    let filled = || filled_settings(operation, settings);
    match &control.kind {
        ControlKind::Switch => {
            // The narrowband balance is on while its key holds an object.
            let value = at_path(settings, &control.path);
            json!(value.is_some_and(|value| value.is_object() || value.as_bool() == Some(true)))
        }
        ControlKind::Expression => at_path(settings, &control.path)
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                at_path(&filled(), &control.path)
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .map_or(Value::Null, Value::String),
        ControlKind::Choice { .. } => {
            if operation == op::BACKGROUND && control.id == BACKGROUND_METHOD {
                return json!(background_method::method(settings).label());
            }
            if operation == own::PIXEL_MATH && control.path == PIXEL_MATH_MODE {
                // A step written before the choice existed has an
                // expression for each channel and no mode.
                return json!(if pixel_math_is_split(settings) {
                    "split"
                } else {
                    "rgb"
                });
            }
            if operation == own::TONE_CURVE {
                return json!(curve_of(settings).channels.to_string());
            }
            if operation == op::COLOR_CALIBRATION
                && control.path == NARROWBAND_FILTERS
                && settings[NARROWBAND_FILTERS].as_str().is_none()
            {
                // Unset, the old Narrowband switch decides, through the
                // LRGB filters' maker's narrowband filters.
                let maker = settings["filters"]
                    .as_str()
                    .and_then(makers_narrowband_filters)
                    .filter(|_| settings["narrowband"] == true);
                return json!(maker.unwrap_or("none"));
            }
            if operation == op::LINEAR_FIT && settings[&control.path].as_str().is_none() {
                // Unset, the step fits to its group's usual reference.
                let usual = context.stack_group.and_then(super::usual_fit_reference);
                return usual.map_or(Value::Null, |input| json!(input));
            }
            at_path(settings, &control.path)
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    at_path(&filled(), &control.path)
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .map_or(Value::Null, Value::String)
        }
        ControlKind::Slider { min, .. } => {
            let number = if stretch && control.path.starts_with("core_compression/") {
                let core = core_compression(settings);
                match control.path.as_str() {
                    CORE_AMOUNT => Some(core.amount),
                    "core_compression/threshold" => Some(core.threshold),
                    _ => Some(core.scale),
                }
            } else if operation == op::STAR_STRETCH && control.path == STAR_PRESERVE_HIGHLIGHTS {
                Some(star_preserve_highlights(settings))
            } else if operation == op::STAR_STRETCH
                && (control.path == STAR_HEADROOM_FROM || control.path == STAR_HEADROOM_AMOUNT)
            {
                let (from, amount) = star_hdr(settings, context.knee);
                Some(if control.path == STAR_HEADROOM_FROM {
                    from
                } else {
                    amount
                })
            } else if stretch && control.path == SKY_FLOOR {
                Some(sky_floor(settings))
            } else if let Some(key) = control.path.strip_prefix("model/").filter(|_| stretch) {
                if is_hdr_setting(key) {
                    Some(ghs_hdr_value(&settings["model"], key, context.knee))
                } else {
                    stretch_setting(&settings["model"], key)
                }
            } else if operation == op::BACKGROUND && control.path.starts_with("config/model/") {
                background_method::SETTINGS
                    .iter()
                    .find(|setting| control.path.ends_with(setting.key))
                    .map(|setting| background_method::value(settings, setting))
            } else if operation == op::BACKGROUND
                && control.path.starts_with(background_method::TOOL_KEY)
            {
                Some(background_method::smoothing(settings))
            } else if operation == own::TONE_CURVE {
                serde_json::to_value(curve_of(settings))
                    .ok()
                    .and_then(|curve| at_path(&curve, &control.path).and_then(Value::as_f64))
            } else {
                at_path(settings, &control.path)
                    .and_then(Value::as_f64)
                    .or_else(|| at_path(&filled(), &control.path).and_then(Value::as_f64))
            };
            json!(number.unwrap_or(*min))
        }
    }
}

/// Whether every condition of `shown` holds for a step.
fn holds(
    operation: &str,
    settings: &Value,
    all: &[Control],
    shown: &[Shown],
    context: &ControlContext,
) -> bool {
    let value_of = |id: &str| {
        all.iter()
            .find(|control| control.id == id)
            .map(|control| control_value(operation, settings, control, context))
    };
    shown.iter().all(|condition| match condition {
        Shown::ControlIs { id, any_of } => value_of(id)
            .and_then(|value| {
                value
                    .as_str()
                    .map(|word| any_of.iter().any(|one| one == word))
            })
            .unwrap_or(false),
        Shown::ControlIsNot { id, any_of } => value_of(id)
            .and_then(|value| {
                value
                    .as_str()
                    .map(|word| any_of.iter().all(|one| one != word))
            })
            .unwrap_or(true),
        Shown::ControlAbove { id, value } => value_of(id)
            .and_then(|shown| shown.as_f64())
            .is_some_and(|shown| shown > *value),
        Shown::ControlOn { id } => value_of(id) == Some(Value::Bool(true)),
        Shown::PictureHdr => context.picture_hdr,
        Shown::FirstStretch => context.first_stretch,
        Shown::LineInput => context.line_input != Some(false),
        Shown::BroadbandInput => context.line_input != Some(true),
        Shown::StackGroup { group } => context.stack_group == Some(group.as_str()),
        Shown::SumOf { any_of } => context
            .sum_level
            .is_none_or(|level| any_of.iter().any(|sum| sum == level)),
    })
}

/// The controls of a step of `operation` that are shown for `settings`, in
/// order, each choice with only the choices offered. The kind a stretch
/// has now stays among its choices, so the control shows it.
pub fn shown_controls(operation: &str, settings: &Value, context: &ControlContext) -> Vec<Control> {
    let all = step_controls(operation).list();
    all.iter()
        .filter(|control| holds(operation, settings, &all, &control.shown_when, context))
        .cloned()
        .map(|mut control| {
            let current = control_value(operation, settings, &control, context);
            if let ControlKind::Choice { choices } = &mut control.kind {
                choices.retain(|choice| {
                    current.as_str() == Some(choice.value.as_str())
                        || holds(operation, settings, &all, &choice.shown_when, context)
                });
            }
            control
        })
        .collect()
}

/// Why a control could not be set.
fn refused(operation: &str, reason: impl std::fmt::Display) -> super::StudioError {
    super::StudioError::Step {
        step: operation.to_string(),
        reason: reason.to_string(),
    }
}

/// A slider's value from `value`: a number, held to the slider's range and
/// rounded to its step. `current` is the value the setting has now.
///
/// A slider shows `current` rounded to its step, and a page sends that
/// rounded number back when a person leaves the slider where it is. So a
/// `value` that rounds to the step `current` rounds to changes nothing:
/// `current` is kept with every digit it has, such as one typed in PSF
/// Studio.
fn slider_number(control: &Control, value: &Value, current: Option<f64>) -> Option<f64> {
    let ControlKind::Slider { min, max, step, .. } = control.kind else {
        return None;
    };
    let number = value.as_f64().filter(|number| number.is_finite())?;
    let on_step = |number: f64| {
        let held = number.clamp(min, max);
        let rounded = if step > 0.0 {
            (held / step).round() * step
        } else {
            held
        };
        // Rounding to a step leaves a tail such as 0.30000000000000004.
        let tidy = format!("{rounded:.6}").parse().unwrap_or(rounded);
        f64::clamp(tidy, min, max)
    };
    let rounded = on_step(number);
    let unchanged = current
        .filter(|current| current.is_finite() && (min..=max).contains(current))
        .filter(|current| on_step(*current) == rounded);
    Some(unchanged.unwrap_or(rounded))
}

/// `settings` with the value at `path` set to `value`. Each key on the way
/// that holds no object becomes one.
fn set_at_path(settings: &mut Value, path: &str, value: Value) {
    let mut at = settings;
    for key in path.split('/') {
        if !at.is_object() {
            *at = json!({});
        }
        at = &mut at[key];
    }
    *at = value;
}

/// The settings of a step of `operation` after the control at `path` is set
/// to `value`: the step's `settings` with the one change, as PSF Studio's
/// own controls write it. The control must be one the step shows for
/// `settings`; a number is held to the slider's range, a word must be
/// one of the choices offered, and an expression must read as pixel math.
/// Anything else is refused, with the reason. An expression's names are
/// not checked here, where no document says which inputs there are:
/// [`super::Document::check_pixel_math`] checks them.
pub fn set_control(
    operation: &str,
    settings: &Value,
    path: &str,
    value: &Value,
    context: &ControlContext,
) -> Result<Value, super::StudioError> {
    let shown = shown_controls(operation, settings, context);
    let Some(control) = shown.iter().find(|control| control.path == path) else {
        let listed = step_controls(operation)
            .list()
            .iter()
            .any(|control| control.path == path);
        return Err(refused(
            operation,
            if listed {
                format!("the setting `{path}` does not apply to this step as it is set now")
            } else {
                format!("`{path}` is not a setting this step has a control for")
            },
        ));
    };
    let stretch = operation == op::STRETCH || operation == op::OUTPUT_STRETCH;
    // A step with no settings starts as a new one.
    let mut changed = if settings.is_object() {
        settings.clone()
    } else {
        match starting_settings(operation) {
            Value::Null => json!({}),
            starting => starting,
        }
    };
    match &control.kind {
        ControlKind::Expression => {
            let Some(written) = value.as_str() else {
                return Err(refused(
                    operation,
                    format!("`{path}` takes an expression as text, and was given {value}"),
                ));
            };
            seiza_compose::pixel_math::Expression::parse(written)
                .map_err(|error| refused(operation, error))?;
            set_at_path(&mut changed, path, written.trim().into());
        }
        ControlKind::Switch => {
            let Some(on) = value.as_bool() else {
                return Err(refused(
                    operation,
                    format!("`{path}` takes true (on) or false (off), and was given {value}"),
                ));
            };
            if operation == op::NARROWBAND && path == BALANCE {
                let is_on = changed[BALANCE].is_object();
                if on != is_on {
                    changed[BALANCE] = if on { starting_balance() } else { Value::Null };
                }
            } else {
                set_at_path(&mut changed, path, on.into());
            }
        }
        ControlKind::Choice { choices } => {
            let Some(word) = value
                .as_str()
                .filter(|word| choices.iter().any(|choice| choice.value == *word))
            else {
                let offered: Vec<&str> =
                    choices.iter().map(|choice| choice.value.as_str()).collect();
                return Err(refused(
                    operation,
                    format!(
                        "`{path}` takes one of {}, and was given {value}",
                        offered.join(", ")
                    ),
                ));
            };
            if stretch && path == STRETCH_KIND {
                // A stretch of another kind starts with that kind's values.
                if changed["model"]["type"] != word {
                    changed["model"] = new_stretch(word);
                }
            } else if operation == op::BACKGROUND && path == BACKGROUND_METHOD {
                if let Some(method) = Method::ALL
                    .into_iter()
                    .find(|method| method.label() == word)
                {
                    background_method::set_method(&mut changed, method);
                }
            } else if operation == own::TONE_CURVE {
                let mut curve = serde_json::to_value(curve_of(settings)).unwrap_or(Value::Null);
                set_at_path(&mut curve, path, word.into());
                changed = written_curve(curve, settings);
            } else {
                set_at_path(&mut changed, path, word.into());
            }
        }
        ControlKind::Slider { .. } => {
            let current = control_value(operation, settings, control, context).as_f64();
            let Some(number) = slider_number(control, value, current) else {
                return Err(refused(
                    operation,
                    format!("`{path}` takes a number, and was given {value}"),
                ));
            };
            if stretch && path.starts_with("core_compression/") {
                // The compression the sliders show, so setting one leaves
                // the others where they are.
                let mut core = core_compression(settings);
                match path {
                    CORE_AMOUNT => core.amount = number,
                    "core_compression/threshold" => core.threshold = number,
                    _ => core.scale = number,
                }
                changed[CORE_COMPRESSION] = serde_json::to_value(core).unwrap_or(Value::Null);
            } else if let Some(key) = path.strip_prefix("model/").filter(|_| stretch) {
                changed["model"][key] = number.into();
                keep_stretch_valid(&mut changed["model"], key);
            } else if operation == op::DECONVOLUTION {
                // Every setting written out: Seiza refuses a step that
                // leaves one out. The number of passes is whole.
                changed = filled_settings(operation, &changed);
                changed[path] = if path == "iterations" {
                    (number.round() as u64).into()
                } else {
                    number.into()
                };
            } else if operation == op::NARROWBAND {
                // The step holds every balance setting once one is set.
                changed = filled_settings(operation, &changed);
                set_at_path(&mut changed, path, number.into());
            } else if operation == op::BACKGROUND && path.starts_with("config/model/") {
                if let Some(setting) = background_method::SETTINGS
                    .iter()
                    .find(|setting| path.ends_with(setting.key))
                {
                    background_method::set_value(&mut changed, setting, number);
                }
            } else if operation == op::BACKGROUND && path.starts_with(background_method::TOOL_KEY) {
                background_method::set_smoothing(&mut changed, number);
            } else if operation == own::TONE_CURVE {
                let mut curve = curve_of(settings);
                match path
                    .strip_prefix("splits/")
                    .and_then(|at| at.parse::<usize>().ok())
                {
                    // A split stops short of the splits beside it, so
                    // setting one leaves the others where they are.
                    Some(at) if at < curve.splits.len() => {
                        let low = if at == 0 {
                            SPLIT_RANGE.0
                        } else {
                            curve.splits[at - 1] + SPLIT_GAP
                        };
                        let high = if at + 1 == curve.splits.len() {
                            SPLIT_RANGE.1
                        } else {
                            curve.splits[at + 1] - SPLIT_GAP
                        };
                        curve.splits[at] = (number as f32).clamp(low, high.max(low));
                        changed = written_curve(
                            serde_json::to_value(curve).unwrap_or(Value::Null),
                            settings,
                        );
                    }
                    _ => {
                        let mut curve = serde_json::to_value(curve).unwrap_or(Value::Null);
                        set_at_path(&mut curve, path, number.into());
                        changed = written_curve(curve, settings);
                    }
                }
            } else {
                set_at_path(&mut changed, path, number.into());
            }
        }
    }
    Ok(changed)
}

/// A tone curve as a step's settings hold it: the curve Seiza reads from
/// `curve`, held to what a curve can draw, with its numbers as a person
/// wrote them. `before` is kept when Seiza cannot read `curve`.
fn written_curve(curve: Value, before: &Value) -> Value {
    match serde_json::from_value::<ToneCurve>(curve) {
        Ok(curve) => filled_settings(
            own::TONE_CURVE,
            &super::step_defaults::written(curve.held()),
        ),
        Err(_) => before.clone(),
    }
}

/// One operation's entry in [`control_schema`].
fn schema_entry(operation: &str) -> Value {
    match step_controls(operation) {
        StepControls::Controls(controls) => json!({ "controls": controls }),
        StepControls::NoControls(reason) => json!({ "no_controls": reason }),
    }
}

/// Every control, as JSON: each operation's under `steps`, a layer's, a
/// step's opacity, the picture's and a mask by brightness's, and the steps
/// a person can add to the picture. PSF Guard's web page reads this from a
/// file written from here.
pub fn control_schema() -> Value {
    let steps: serde_json::Map<String, Value> = STEP_OPERATIONS
        .iter()
        .map(|operation| (operation.name.to_string(), schema_entry(operation.name)))
        .collect();
    let addable: Vec<&str> = web_picture_steps()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    json!({
        "steps": steps,
        "layer": layer_controls(),
        "step_opacity": opacity_control(),
        "picture": picture_controls(),
        "range_mask": range_mask_controls(),
        "range_brightest": RANGE_BRIGHTEST,
        "picture_steps": addable,
        "pixel_math_help": PIXEL_MATH_HELP,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Color calibration shown from a narrowband line offers its narrowband
    /// filters, and from luminance, red, green or blue its LRGB filters;
    /// for the whole picture, both. No switch turns the lines on: choosing
    /// their filters does.
    /// A Linear fit offers the inputs of its own group to fit to, shows
    /// the group's usual reference while none is chosen, and refuses an
    /// input of another group.
    #[test]
    fn a_linear_fit_offers_the_inputs_of_its_group_to_fit_to() {
        let offered = |group: &'static str, settings: &Value| -> (Vec<String>, Value) {
            let context = ControlContext {
                stack_group: Some(group),
                ..ControlContext::default()
            };
            let shown = shown_controls(op::LINEAR_FIT, settings, &context);
            assert_eq!(shown.len(), 1);
            assert_eq!(shown[0].label, "Fit to");
            let ControlKind::Choice { choices } = &shown[0].kind else {
                panic!("Fit to is a choice");
            };
            (
                choices.iter().map(|choice| choice.label.clone()).collect(),
                control_value(op::LINEAR_FIT, settings, &shown[0], &context),
            )
        };
        let unset = json!({});
        assert_eq!(
            offered("lines", &unset),
            (
                vec!["SII".to_string(), "Ha".to_string(), "OIII".to_string()],
                json!("ha")
            )
        );
        assert_eq!(
            offered("rgb", &unset),
            (
                vec!["R".to_string(), "G".to_string(), "B".to_string()],
                json!("green")
            )
        );
        let lines = ControlContext {
            stack_group: Some("lines"),
            ..ControlContext::default()
        };
        let path = crate::studio::FIT_REFERENCE_KEY;
        let chosen = set_control(op::LINEAR_FIT, &unset, path, &json!("oiii"), &lines).unwrap();
        assert_eq!(chosen, json!({ "reference": "oiii" }));
        assert_eq!(offered("lines", &chosen).1, json!("oiii"));
        assert!(set_control(op::LINEAR_FIT, &unset, path, &json!("green"), &lines).is_err());
    }

    #[test]
    fn color_calibration_offers_the_filters_of_the_input_it_is_shown_from() {
        let settings = starting_settings(op::COLOR_CALIBRATION);
        let ids = |line_input: Option<bool>| -> Vec<String> {
            let context = ControlContext {
                line_input,
                ..ControlContext::default()
            };
            shown_controls(op::COLOR_CALIBRATION, &settings, &context)
                .into_iter()
                .map(|control| control.id)
                .collect()
        };
        assert_eq!(ids(Some(true)), ["sensor", "narrowband_filters"]);
        assert_eq!(
            ids(Some(false)),
            ["filters", "sensor", "neutralize_background"]
        );
        assert_eq!(
            ids(None),
            [
                "filters",
                "sensor",
                "narrowband_filters",
                "neutralize_background"
            ]
        );
        let narrowband = shown_controls(
            op::COLOR_CALIBRATION,
            &settings,
            &ControlContext {
                line_input: Some(true),
                ..ControlContext::default()
            },
        )
        .into_iter()
        .find(|control| control.id == "narrowband_filters")
        .unwrap();
        assert_eq!(
            control_value(
                op::COLOR_CALIBRATION,
                &settings,
                &narrowband,
                &ControlContext::default()
            ),
            json!("none")
        );
        // A picture that calibrated its lines with the old switch shows the
        // filters it used.
        let mut old = settings.clone();
        old["filters"] = json!("antlia");
        old["narrowband"] = json!(true);
        assert_eq!(
            control_value(
                op::COLOR_CALIBRATION,
                &old,
                &narrowband,
                &ControlContext::default()
            ),
            json!("antlia_3nm_pro")
        );
    }

    fn controls(operation: &str) -> Vec<Control> {
        step_controls(operation).list()
    }

    /// Every operation a document's step can have has controls, or says
    /// why it has none.
    /// A Weighted sum offers a weight for each input its sum adds once the
    /// weights are set by hand: the lines for a sum of lines, luminance
    /// and the colors for a super luminance, the colors for their own sum.
    #[test]
    fn a_weighted_sum_offers_the_weights_of_the_inputs_its_sum_adds() {
        let shown = |sum: Option<&'static str>, settings: &Value| -> Vec<String> {
            let context = ControlContext {
                sum_level: sum,
                ..ControlContext::default()
            };
            shown_controls(op::LINE_SUM, settings, &context)
                .into_iter()
                .map(|control| control.id)
                .collect()
        };
        let measured = json!({ "weights": "measured" });
        let manual = json!({ "weights": "manual" });
        assert_eq!(shown(Some("luminance"), &measured), ["weights"]);
        assert_eq!(shown(Some("ha"), &manual), ["weights", "ha", "oiii", "sii"]);
        assert_eq!(
            shown(Some("luminance"), &manual),
            ["weights", "luminance", "red", "green", "blue"]
        );
        assert_eq!(
            shown(Some("red"), &manual),
            ["weights", "red", "green", "blue"]
        );
        // Without a sum to go by, every weight is listed.
        assert_eq!(shown(None, &manual).len(), 8);
    }

    #[test]
    fn every_operation_has_controls_or_a_reason_for_none() {
        for operation in STEP_OPERATIONS.map(|operation| operation.name) {
            match step_controls(operation) {
                StepControls::Controls(controls) => {
                    assert!(!controls.is_empty(), "{operation}");
                    // An id names one control of the step.
                    let mut ids: Vec<&str> =
                        controls.iter().map(|control| control.id.as_str()).collect();
                    ids.sort_unstable();
                    ids.dedup();
                    assert_eq!(ids.len(), controls.len(), "{operation}");
                    for control in &controls {
                        assert!(!control.label.is_empty(), "{operation} {}", control.id);
                        if let Some((min, max)) = control.range() {
                            assert!(min < max, "{operation} {}", control.id);
                        }
                    }
                }
                StepControls::NoControls(reason) => {
                    assert!(reason.len() > 20, "{operation}: {reason}");
                    assert_ne!(
                        reason, "PSF Studio has no controls for this step.",
                        "{operation} is not answered"
                    );
                }
            }
        }
        // An operation this build does not know has none.
        assert_eq!(controls("No such step"), Vec::new());
    }

    /// A new step's value for every slider it shows is within the slider's
    /// range, so a slider never starts off its track.
    #[test]
    fn a_new_step_s_values_are_within_their_sliders() {
        let context = ControlContext {
            picture_hdr: true,
            ..ControlContext::default()
        };
        for operation in STEP_OPERATIONS.map(|operation| operation.name) {
            let settings = starting_settings(operation);
            for control in shown_controls(operation, &settings, &context) {
                let Some((min, max)) = control.range() else {
                    continue;
                };
                let value = control_value(operation, &settings, &control, &context)
                    .as_f64()
                    .unwrap();
                assert!(
                    (min..=max).contains(&value),
                    "{operation} {}: {value} is outside {min} to {max}",
                    control.id
                );
            }
        }
    }

    #[test]
    fn a_stretch_shows_its_kind_s_sliders() {
        let context = ControlContext::default();
        let settings = starting_settings(op::STRETCH);
        let shown = shown_controls(op::STRETCH, &settings, &context);
        let labels: Vec<&str> = shown.iter().map(|control| control.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Stretch",
                "Background",
                "Black point",
                "Faint light",
                "Contrast",
                "Knee",
                "Core compression",
                "Core from, σ",
                "Core size, px",
                "Sky floor",
            ]
        );
        // Every kind is offered for an input's first stretch.
        let ControlKind::Choice { choices } = &shown[0].kind else {
            panic!("the kind is a choice");
        };
        assert_eq!(choices.len(), STRETCHES.len());

        // A later stretch is offered no layered kind, and has no core
        // compression.
        let later = ControlContext {
            first_stretch: false,
            ..context
        };
        let settings = super::super::starting_later_stretch_settings();
        let shown = shown_controls(op::STRETCH, &settings, &later);
        let ControlKind::Choice { choices } = &shown[0].kind else {
            panic!("the kind is a choice");
        };
        assert!(choices
            .iter()
            .all(|choice| !is_layered_stretch(&choice.value)));
        assert!(shown.iter().any(|control| control.path == SKY_FLOOR));
        assert!(shown.iter().all(|control| control.path != CORE_AMOUNT));
        // The HDR sliders need an HDR picture and the first stretch.
        assert!(shown
            .iter()
            .all(|control| !control.path.contains("headroom")));
        let hdr = ControlContext {
            picture_hdr: true,
            ..context
        };
        let shown = shown_controls(op::STRETCH, &settings, &hdr);
        assert_eq!(
            shown
                .iter()
                .filter(|control| control.heading.as_deref() == Some("HDR"))
                .count(),
            2
        );
    }

    #[test]
    fn an_output_stretch_has_channels_and_no_layered_kind() {
        let settings = starting_settings(op::OUTPUT_STRETCH);
        let shown = shown_controls(op::OUTPUT_STRETCH, &settings, &ControlContext::default());
        assert_eq!(shown[1].label, "Channels");
        assert_eq!(
            control_value(
                op::OUTPUT_STRETCH,
                &settings,
                &shown[1],
                &ControlContext::default()
            ),
            "linked"
        );
        let ControlKind::Choice { choices } = &shown[0].kind else {
            panic!("the kind is a choice");
        };
        assert_eq!(choices.len(), STRETCHES.len() - 2);
        assert!(shown.iter().all(|control| control.path != SKY_FLOOR));
    }

    #[test]
    fn a_slider_is_held_to_its_range_and_rounded() {
        let context = ControlContext::default();
        let settings = starting_settings(own::TONE);
        let set = |value: Value| set_control(own::TONE, &settings, "exposure", &value, &context);
        assert_eq!(set(json!(0.5)).unwrap()["exposure"], 0.5);
        assert_eq!(set(json!(99)).unwrap()["exposure"], 3.0);
        assert_eq!(set(json!(-99)).unwrap()["exposure"], -3.0);
        assert_eq!(set(json!(0.123456)).unwrap()["exposure"], 0.12);
        // The other settings stay.
        assert_eq!(set(json!(1)).unwrap()["contrast"], settings["contrast"]);
        assert!(set(json!("bright")).is_err());
        assert!(set(Value::Null).is_err());
        let unknown = set_control(own::TONE, &settings, "no_such", &json!(1), &context);
        assert!(unknown.unwrap_err().to_string().contains("no_such"));
        // A refusal says what the setting takes and what it was given.
        let words = set(json!("bright")).unwrap_err().to_string();
        assert!(
            words.contains("takes a number") && words.contains("\"bright\""),
            "{words}"
        );
    }

    /// A black point set in PSF Studio to 0.003 is a value the page's
    /// slider can show and move by a little, and a value the page sends
    /// back as its slider shows it is left with the digits it had.
    #[test]
    fn a_fine_value_is_not_rounded_to_a_coarse_step() {
        let context = ControlContext::default();
        let step_of = |operation: &str, id: &str| {
            let control = step_controls(operation)
                .list()
                .into_iter()
                .find(|control| control.id == id)
                .unwrap_or_else(|| panic!("no control {id}"));
            match control.kind {
                ControlKind::Slider { step, decimals, .. } => (step, decimals),
                _ => panic!("{id} is not a slider"),
            }
        };
        for id in [
            "linear/black",
            "linear/white",
            "asinh/black",
            "ghs/black",
            "ghs/symmetry_point",
            "mtf/shadows",
            "mtf/midtone",
            "ht/highlights",
            SKY_FLOOR,
        ] {
            assert_eq!(step_of(op::STRETCH, id), (0.0001, 4), "{id}");
        }
        assert_eq!(step_of(op::OUTPUT_STRETCH, "linear/black"), (0.0001, 4));

        let linear = |black: f64| {
            let mut settings = starting_settings(op::STRETCH);
            settings["model"] = json!({ "type": "linear", "black": black, "white": 1.0 });
            settings
        };
        let set = |settings: &Value, path: &str, value: f64| {
            set_control(op::STRETCH, settings, path, &json!(value), &context).unwrap()
        };
        // Moved by one step of the slider.
        let nudged = set(&linear(0.003), "model/black", 0.0031);
        assert_eq!(nudged["model"]["black"], 0.0031);
        // Sent back as the slider shows it: the digits beyond its step stay.
        let typed = linear(0.00304);
        let same = set(&typed, "model/black", 0.003);
        assert_eq!(same["model"]["black"], 0.00304);
        // A slider of two decimals keeps a value it did not move, too.
        let mut tone = starting_settings(own::TONE);
        tone["exposure"] = json!(0.123);
        let kept = set_control(own::TONE, &tone, "exposure", &json!(0.12), &context).unwrap();
        assert_eq!(kept["exposure"], 0.123);
        let moved = set_control(own::TONE, &tone, "exposure", &json!(0.13), &context).unwrap();
        assert_eq!(moved["exposure"], 0.13);
    }

    #[test]
    fn a_stretch_s_kind_starts_with_that_kind_s_values() {
        let context = ControlContext::default();
        let settings = starting_settings(op::STRETCH);
        let ghs = set_control(
            op::STRETCH,
            &settings,
            STRETCH_KIND,
            &json!("ghs"),
            &context,
        )
        .unwrap();
        assert_eq!(ghs["model"], new_stretch("ghs"));
        assert_eq!(ghs["color_strategy"], settings["color_strategy"]);
        // A setting of another kind is refused.
        let refused = set_control(
            op::STRETCH,
            &ghs,
            "model/aggressiveness",
            &json!(0.2),
            &context,
        );
        assert!(refused.is_err());
        // A generalized hyperbolic stretch stays in the order Seiza asks.
        let moved = set_control(
            op::STRETCH,
            &ghs,
            "model/symmetry_point",
            &json!(0.6),
            &context,
        )
        .unwrap();
        assert_eq!(moved["model"]["symmetry_point"], 0.6);
        assert_eq!(moved["model"]["protect_highlights"], 1.0);
        let low = set_control(
            op::STRETCH,
            &moved,
            "model/protect_highlights",
            &json!(0.1),
            &context,
        )
        .unwrap();
        assert_eq!(low["model"]["protect_highlights"], 0.6);
        assert!(serde_json::from_value::<StretchModel>(low["model"].clone()).is_ok());
        // A layered kind is refused after another stretch.
        let later = ControlContext {
            first_stretch: false,
            ..context
        };
        assert!(set_control(op::STRETCH, &ghs, STRETCH_KIND, &json!("layered"), &later).is_err());
        assert!(set_control(op::STRETCH, &ghs, STRETCH_KIND, &json!("warp"), &context).is_err());
    }

    /// A masked stretch has Seiza's settings for the background it aims
    /// at and its passes. Seiza reads the passes as a whole number, so the
    /// slider writes one. The stretch holds bright cores back itself, so
    /// it has no core compression.
    #[test]
    fn a_masked_stretch_has_two_sliders_and_no_core_compression() {
        let context = ControlContext::default();
        let settings = starting_settings(op::STRETCH);
        let masked = set_control(
            op::STRETCH,
            &settings,
            STRETCH_KIND,
            &json!("masked"),
            &context,
        )
        .unwrap();
        assert_eq!(masked["model"], new_stretch("masked"));
        assert_eq!(masked["model"]["target_background"], 0.125);
        assert_eq!(masked["model"]["iterations"], 100);
        let labels: Vec<String> = shown_controls(op::STRETCH, &masked, &context)
            .into_iter()
            .map(|control| control.label)
            .collect();
        assert_eq!(labels, ["Stretch", "Background", "Iterations", "Sky floor"]);
        assert!(!takes_core_compression("masked"));
        assert!(takes_core_compression("ghs") && !takes_core_compression("layered-hdr"));
        let set = |path: &str, value: Value| {
            set_control(op::STRETCH, &masked, path, &value, &context).unwrap()
        };
        let passes = set("model/iterations", json!(249.6));
        assert!(passes["model"]["iterations"].is_u64());
        assert_eq!(passes["model"]["iterations"], 250);
        assert!(serde_json::from_value::<StretchModel>(passes["model"].clone()).is_ok());
        // The slider stays within what Seiza takes.
        assert_eq!(
            set("model/iterations", json!(5000))["model"]["iterations"],
            1000
        );
        // A program that writes a model itself calls this after it.
        let mut written = json!({ "type": "masked", "iterations": 12.4 });
        keep_stretch_valid(&mut written, MASKED_ITERATIONS);
        assert_eq!(written["iterations"], 12);
        assert!(written["iterations"].is_u64());
        // It is offered for a later Stretch step and an output stretch too.
        let later = ControlContext {
            first_stretch: false,
            ..context
        };
        assert!(set_control(
            op::STRETCH,
            &settings,
            STRETCH_KIND,
            &json!("masked"),
            &later
        )
        .is_ok());
        let output = starting_settings(op::OUTPUT_STRETCH);
        assert!(set_control(
            op::OUTPUT_STRETCH,
            &output,
            STRETCH_KIND,
            &json!("masked"),
            &context
        )
        .is_ok());
    }

    #[test]
    fn core_compression_and_the_sky_floor_are_set_beside_the_model() {
        let context = ControlContext::default();
        let ghs = json!({ "model": new_stretch("ghs") });
        let floor = set_control(op::STRETCH, &ghs, SKY_FLOOR, &json!(0.9), &context).unwrap();
        assert_eq!(floor[SKY_FLOOR], MAX_SKY_FLOOR);
        // The threshold is shown once the amount is above 0.
        assert!(set_control(
            op::STRETCH,
            &ghs,
            "core_compression/threshold",
            &json!(50),
            &context
        )
        .is_err());
        let on = set_control(op::STRETCH, &ghs, CORE_AMOUNT, &json!(0.4), &context).unwrap();
        assert_eq!(on[CORE_COMPRESSION]["amount"], 0.4);
        let threshold = set_control(
            op::STRETCH,
            &on,
            "core_compression/threshold",
            &json!(50),
            &context,
        )
        .unwrap();
        assert_eq!(threshold[CORE_COMPRESSION]["threshold"], 50.0);
        assert_eq!(threshold[CORE_COMPRESSION]["amount"], 0.4);
        assert_eq!(core_compression(&threshold).threshold, 50.0);
    }

    #[test]
    fn a_deconvolution_step_is_written_whole_with_whole_passes() {
        let context = ControlContext::default();
        let partial = json!({ "amount": 0.6 });
        let set = set_control(
            op::DECONVOLUTION,
            &partial,
            "iterations",
            &json!(7.4),
            &context,
        )
        .unwrap();
        assert_eq!(set["iterations"], 7);
        assert!(set["iterations"].is_u64());
        assert_eq!(set["amount"], 0.6);
        assert!(serde_json::from_value::<seiza_deconvolution::DeconvolutionConfig>(set).is_ok());
    }

    #[test]
    fn the_narrowband_balance_turns_on_with_its_starting_values() {
        let context = ControlContext::default();
        let off = json!({ "palette": "sho" });
        assert!(set_control(
            op::NARROWBAND,
            &off,
            "balance/oiii_boost",
            &json!(2),
            &context
        )
        .is_err());
        let on = set_control(op::NARROWBAND, &off, BALANCE, &json!(true), &context).unwrap();
        assert_eq!(on[BALANCE], starting_balance());
        assert_eq!(on["palette"], "sho");
        let boosted = set_control(
            op::NARROWBAND,
            &on,
            "balance/oiii_boost",
            &json!(9),
            &context,
        )
        .unwrap();
        assert_eq!(boosted[BALANCE]["oiii_boost"], 4.0);
        let back = set_control(op::NARROWBAND, &boosted, BALANCE, &json!(false), &context).unwrap();
        assert!(back[BALANCE].is_null());
        assert!(set_control(op::NARROWBAND, &on, BALANCE, &json!("yes"), &context).is_err());
    }

    #[test]
    fn a_background_step_s_method_and_its_settings() {
        let context = ControlContext::default();
        let settings = starting_settings(op::BACKGROUND);
        let shown = shown_controls(op::BACKGROUND, &settings, &context);
        let labels: Vec<&str> = shown.iter().map(|control| control.label.as_str()).collect();
        assert_eq!(labels, ["Amount", "Method"]);
        let multiscale = set_control(
            op::BACKGROUND,
            &settings,
            BACKGROUND_METHOD,
            &json!("Multiscale"),
            &context,
        )
        .unwrap();
        assert_eq!(multiscale["config"]["model"]["kind"], "multiscale");
        let shown = shown_controls(op::BACKGROUND, &multiscale, &context);
        assert_eq!(shown.len(), 5);
        let scale = set_control(
            op::BACKGROUND,
            &multiscale,
            "config/model/scale",
            &json!(9),
            &context,
        )
        .unwrap();
        assert_eq!(scale["config"]["model"]["scale"], 0.5);
        let amount = set_control(
            op::BACKGROUND,
            &settings,
            "strength",
            &json!(0.25),
            &context,
        )
        .unwrap();
        assert_eq!(amount["strength"], 0.25);
        assert_eq!(amount["config"], settings["config"]);
    }

    #[test]
    fn a_tone_curve_s_regions_and_splits_keep_its_points() {
        let context = ControlContext::default();
        let mut settings = starting_settings(own::TONE_CURVE);
        settings["points"] = json!([[0.25, 0.3], [0.75, 0.8]]);
        let lifted =
            set_control(own::TONE_CURVE, &settings, "shadows", &json!(0.4), &context).unwrap();
        assert_eq!(lifted["shadows"], 0.4);
        assert_eq!(lifted["points"], settings["points"]);
        // A split stops short of the one after it.
        let split =
            set_control(own::TONE_CURVE, &lifted, "splits/0", &json!(0.9), &context).unwrap();
        let splits: Vec<f64> = split["splits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|split| split.as_f64().unwrap())
            .collect();
        assert!(splits[0] < splits[1] && splits[1] < splits[2], "{splits:?}");
        assert_eq!(splits[1], settings["splits"][1].as_f64().unwrap());
        let rgb =
            set_control(own::TONE_CURVE, &split, "channels", &json!("rgb"), &context).unwrap();
        assert_eq!(rgb["channels"], "rgb");
        assert_eq!(rgb["points"], settings["points"]);
        assert!(set_control(own::TONE_CURVE, &split, "points", &json!([]), &context).is_err());
    }

    #[test]
    fn color_steps_have_a_slider_for_each_group_s_setting() {
        assert_eq!(controls(own::COLOR_MIXER).len(), 24);
        let grading = controls(own::COLOR_GRADING);
        assert_eq!(grading.len(), 14);
        assert_eq!(grading[0].id, "shadows_hue");
        assert_eq!(grading[0].range(), Some((0.0, 360.0)));
        assert_eq!(grading[0].heading.as_deref(), Some("Shadows"));
        assert_eq!(grading[9].heading.as_deref(), Some("Whole picture"));
        assert_eq!(grading[13].label, "Balance");
        // Every control's value comes from the step's starting settings.
        let starting = starting_settings(own::COLOR_GRADING);
        for control in &grading {
            assert!(
                starting[control.path.as_str()].is_number(),
                "{}",
                control.id
            );
        }
        assert_eq!(controls(own::HDR_TO_SDR).len(), 3);
        assert_eq!(controls(own::MULTISCALE_HDR).len(), 7);
        let tone = controls(own::TONE);
        assert_eq!(tone.len(), 13);
        assert_eq!(tone[6].heading.as_deref(), Some("Presence"));
        assert_eq!(
            (tone[7].label.as_str(), tone[9].label.as_str()),
            ("Texture scale", "Clarity scale")
        );
        assert_eq!(tone[9].range(), Some((8.0, 256.0)));
    }

    /// Multiscale HDR shows the controls of what it applies to, and a step
    /// that does not say applies to bright areas.
    #[test]
    fn multiscale_hdr_shows_the_controls_of_what_it_applies_to() {
        let context = ControlContext::default();
        let shown = |settings: &Value| -> Vec<String> {
            shown_controls(own::MULTISCALE_HDR, settings, &context)
                .into_iter()
                .map(|control| control.label)
                .collect()
        };
        let bright = [
            "Areas",
            "Amount",
            "Starts at",
            "Scale",
            "Detail",
            "Into headroom",
        ];
        assert_eq!(shown(&json!({ "amount": 0.4 })), bright);
        let settings = starting_settings(own::MULTISCALE_HDR);
        assert_eq!(shown(&settings), bright);
        // A new step works on bright areas: dark structure is chosen.
        assert_eq!(MultiscaleOf::of(&settings), MultiscaleOf::BrightAreas);
        assert_eq!(MultiscaleOf::of(&json!({})), MultiscaleOf::BrightAreas);
        let dark = set_control(
            own::MULTISCALE_HDR,
            &settings,
            MULTISCALE_MODE,
            &json!("dark"),
            &context,
        )
        .unwrap();
        assert_eq!(MultiscaleOf::of(&dark), MultiscaleOf::DarkStructure);
        assert_eq!(shown(&dark), ["Areas", "Amount", "Scale", "Protect below"]);
        // HDR to SDR is not one of them.
        assert!(set_control(
            own::MULTISCALE_HDR,
            &settings,
            MULTISCALE_MODE,
            &json!("to_sdr"),
            &context,
        )
        .is_err());
        // Seiza reads each word as what it stands for.
        let mode = |settings: &Value| {
            serde_json::from_value::<seiza_compose::multiscale::Multiscale>(settings.clone())
                .unwrap()
                .mode
        };
        use seiza_compose::multiscale::MultiscaleMode;
        assert_eq!(mode(&settings), MultiscaleMode::Hdr);
        assert_eq!(mode(&dark), MultiscaleMode::Dark);
    }

    #[test]
    fn the_schema_lists_every_operation_and_the_steps_to_add() {
        let schema = control_schema();
        for operation in STEP_OPERATIONS.map(|operation| operation.name) {
            let entry = &schema["steps"][operation];
            assert!(
                entry["controls"].is_array() || entry["no_controls"].is_string(),
                "{operation}: {entry}"
            );
        }
        assert_eq!(schema["layer"][0]["label"], "Opacity");
        assert_eq!(schema["layer"][1]["choices"][0]["value"], "normal");
        assert_eq!(schema["picture"][1]["unit"], "stops");
        assert_eq!(schema["picture"][1]["max"], 4.0);
        assert_eq!(schema["range_mask"][2]["max"], 0.5);
        let steps = schema["picture_steps"].as_array().unwrap();
        assert_eq!(steps.len(), 19);
        assert_eq!(steps[0], "Exposure");
        assert_eq!(steps[1], "Black point");
        assert_eq!(steps[5], "Output stretch");
        assert_eq!(steps[6], "White balance");
        assert_eq!(steps[11], "Color noise reduction");
        assert_eq!(steps[12], "Compress highlights");
        assert_eq!(steps[15], "Unsharp mask");
        assert_eq!(steps[16], "Local histogram equalization");
        assert_eq!(steps[17], "Glow");
        assert_eq!(steps[18], "Pixel math");
        let math = &schema["steps"]["Pixel math"]["controls"];
        assert_eq!(math[1]["kind"], "expression");
        assert_eq!(math[1]["label"], "Red, green and blue");
        assert!(schema["pixel_math_help"]
            .as_str()
            .unwrap()
            .contains("r, g and b"));
        let equalized = &schema["steps"]["Local histogram equalization"]["controls"];
        assert_eq!(equalized[1]["label"], "Contrast limit");
        assert_eq!(equalized[2]["unit"], "px");
        let glow = &schema["steps"]["Glow"]["controls"];
        assert_eq!(glow[0]["label"], "Amount");
        assert_eq!(glow[1]["label"], "Radius");
        assert_eq!(glow[1]["unit"], "px");
        assert_eq!(glow[1]["max"], 64.0);
        assert_eq!(glow[2]["label"], "Black point");
        let compress = &schema["steps"]["Compress highlights"]["controls"];
        assert_eq!(compress[0]["label"], "Compress to");
        assert_eq!(compress[1]["label"], "Knee");
        // Each step a person can add has controls.
        for step in steps {
            assert!(
                schema["steps"][step.as_str().unwrap()]["controls"].is_array(),
                "{step}"
            );
        }
        // A slider that moves by ratio says so, and a unit follows a number.
        let stretch = schema["steps"]["Stretch"]["controls"].as_array().unwrap();
        let threshold = stretch
            .iter()
            .find(|control| control["id"] == "core_compression/threshold")
            .unwrap();
        assert_eq!(threshold["by_ratio"], true);
        assert_eq!(threshold["unit"], "σ");
        assert_eq!(threshold["shown_when"][2]["when"], "control_above");
    }

    /// The menus list every step a person can add once, in a group.
    #[test]
    fn every_step_to_add_is_in_one_group() {
        let grouped: Vec<&str> = PICTURE_STEP_GROUPS
            .iter()
            .flat_map(|(_, names)| names.iter().copied())
            .collect();
        for name in ADJUSTMENT_NAMES
            .iter()
            .chain(PICTURE_STEPS.iter().map(|(name, _)| name))
        {
            assert_eq!(
                grouped.iter().filter(|known| *known == name).count(),
                1,
                "{name}"
            );
        }
        let mut known: Vec<&str> = ADJUSTMENT_NAMES.to_vec();
        known.extend(PICTURE_STEPS.iter().map(|(name, _)| *name));
        assert!(grouped.iter().all(|name| known.contains(name)));
        let listed: Vec<&str> = addable_picture_steps()
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(listed, grouped);
        assert!(PICTURE_STEP_GROUPS
            .iter()
            .all(|(heading, names)| !heading.is_empty() && !names.is_empty()));
    }
}
