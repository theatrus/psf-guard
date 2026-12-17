//! Seiza's learned models on this computer: the noise model, which
//! reduces noise, the sharpen model, which sharpens, and the star removal
//! model, which takes an image's stars out and returns them as an image of
//! their own.
//!
//! `seiza-model` links nothing native. It runs a model through ONNX
//! Runtime, which is opened at run time from a library on disk. Neither PSF
//! Guard nor PSF Studio fetches the library or a model by itself: a
//! person downloads them, or gives the path of an ONNX Runtime they
//! installed. A model is not offered until its files and ONNX Runtime are
//! both present.
//!
//! PSF Guard runs a model as a step of its processing chains, on its
//! server and its workers; PSF Studio runs it in its own process. Both use
//! this module, so both find the same downloads, plan a run with the same
//! [`Identity`] and write the same pixels. PSF Guard runs the noise model
//! and the sharpen model ([`Model::IN_PSF_GUARD`]); the star removal model
//! runs in PSF Studio only.
//!
//! - [`Model`] is which of the three a step runs.
//! - [`Config`] says where the downloads are and what a model may use.
//! - [`SeizaEngine`] is the models through `seiza-model`; [`Engine`] is
//!   what a caller runs, so tests can stand in for it.
//! - [`ModelTool`] is one model as a processing tool for a host with no
//!   job system of its own: its schema, or why it cannot run here, and a
//!   run on a pool of its own threads.

#[cfg(feature = "downloads")]
pub mod install;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use seiza_stacking::{
    ExternalParameterKind, ExternalParameterValue, ExternalToolParameter, ExternalToolRequest,
    ExternalToolSchema, LinearImage,
};
use serde::{Deserialize, Serialize};

/// The noise model's key in a processing chain, and its `--work` choice.
pub const TOOL: &str = "noise-model";
/// The noise model's name, as the processing controls show it.
pub const NAME: &str = "Seiza noise model";
/// The sharpen model's key in a processing chain, and its `--work` choice.
pub const SHARPEN_TOOL: &str = "sharpen-model";
/// The sharpen model's name, as the processing controls show it.
pub const SHARPEN_NAME: &str = "Seiza sharpen model";
/// The star removal model's key in a processing chain.
pub const STARLESS_TOOL: &str = "starless-model";
/// The star removal model's name, as the processing controls show it.
pub const STARLESS_NAME: &str = "Seiza star removal model";

/// Which of Seiza's models a step runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Model {
    /// Reduces noise: a provider of the denoise category.
    Noise,
    /// Sharpens stars and detail: a provider of the sharpen category.
    Sharpen,
    /// Takes the stars out and returns them as an image of their own: a
    /// provider of the star removal category.
    Starless,
}

impl Model {
    pub const ALL: [Model; 3] = [Model::Noise, Model::Sharpen, Model::Starless];

    /// The models PSF Guard's server and workers install, offer and run.
    /// The star removal model reads the image's plate solution and returns
    /// two images, which a worker's task does not carry yet, so it runs in
    /// PSF Studio only.
    pub const IN_PSF_GUARD: [Model; 2] = [Model::Noise, Model::Sharpen];

    /// The model whose step has this key.
    pub fn from_tool(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|model| model.tool() == key)
    }

    /// The model's key in a processing chain, and its `--work` choice.
    pub fn tool(self) -> &'static str {
        match self {
            Self::Noise => TOOL,
            Self::Sharpen => SHARPEN_TOOL,
            Self::Starless => STARLESS_TOOL,
        }
    }

    /// The model's name, as the processing controls show it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Noise => NAME,
            Self::Sharpen => SHARPEN_NAME,
            Self::Starless => STARLESS_NAME,
        }
    }

    /// The model in the middle of a sentence: "noise model".
    pub fn noun(self) -> &'static str {
        match self {
            Self::Noise => "noise model",
            Self::Sharpen => "sharpen model",
            Self::Starless => "star removal model",
        }
    }

    /// What a machine without the model's files reports.
    pub fn missing(self) -> &'static str {
        match self {
            Self::Noise => MODEL_MISSING,
            Self::Sharpen => SHARPEN_MODEL_MISSING,
            Self::Starless => STARLESS_MODEL_MISSING,
        }
    }

    /// The category the model's tool belongs to, as a list of processing
    /// tools gives it: PSF Guard's `Category`.
    pub fn category(self) -> &'static str {
        match self {
            Self::Noise => "denoise",
            Self::Sharpen => "sharpen",
            Self::Starless => "star_removal",
        }
    }

    /// What Seiza calls the model's work, in a card and in its manifest.
    pub fn task(self) -> seiza_model::Task {
        match self {
            Self::Noise => seiza_model::Task::Denoise,
            Self::Sharpen => seiza_model::Task::Sharpen,
            Self::Starless => seiza_model::Task::Starless,
        }
    }
}

/// The share of the pixel-scale grain the step removes.
pub const GRAIN: &str = "grain";
/// The share of the wider mottle the step removes.
pub const MOTTLE: &str = "mottle";
/// Seiza's defaults for `seiza model denoise`.
const DEFAULT_GRAIN: f64 = 0.7;
const DEFAULT_MOTTLE: f64 = 0.9;
/// The Gaussian scale, in pixels, that divides the grain from the mottle.
/// Seiza's default; part of the noise model's [`Identity::version`], so a
/// change makes new cache identities.
const BAND_SCALE_PX: f32 = 5.0;

/// The share of its width the sharpen model brings each star to.
pub const STARS: &str = "stars";
/// The share of its width the sharpen model brings everything else to.
pub const REST: &str = "rest";
/// How hard the sharpen model's finest changes are held back under noise.
pub const ROLLOFF: &str = "rolloff";
/// How hard the sharpen model's broad changes are held back under noise.
pub const HOLD_NOISE: &str = "hold_noise";
/// The most either hold may be: Seiza takes any amount from 0 up, and a
/// control needs an end.
const MOST_HOLD: f64 = 4.0;

/// Whether a star removal step saves the stars it takes out. A chain turns
/// it on for every star removal ([`crate::tools::chain::keep_linear_stars`]),
/// and the model returns the stars whether or not a step asks.
pub const KEEP_STARS: &str = "stars";
/// The share of the bright stars' halos the star removal model leaves in
/// the starless image.
pub const HALOS: &str = "halos";
/// Whether a star removal step keeps the halos that leave the starless
/// image as an input of their own, apart from the stars.
pub const SEPARATE_HALOS: &str = "separate_halos";
/// Whether a star removal step keeps the stars' diffraction spikes as an
/// input of their own, apart from the stars.
pub const SEPARATE_SPIKES: &str = "separate_spikes";
/// Whether a star removal step takes the galaxies out of the starless
/// image, as an input of their own.
pub const SEPARATE_GALAXIES: &str = "separate_galaxies";
/// The three settings that keep a part apart, each with its part.
pub const SEPARATE: [(&str, crate::studio::Made); 3] = [
    (SEPARATE_HALOS, crate::studio::Made::Halos),
    (SEPARATE_SPIKES, crate::studio::Made::Spikes),
    (SEPARATE_GALAXIES, crate::studio::Made::Galaxies),
];

/// What a machine with no ONNX Runtime reports.
pub const RUNTIME_MISSING: &str = "ONNX Runtime is not installed";
/// What a machine with no noise model reports.
pub const MODEL_MISSING: &str = "The noise model is not installed";
/// What a machine with no sharpen model reports.
pub const SHARPEN_MODEL_MISSING: &str = "The sharpen model is not installed";
/// What a machine with no star removal model reports.
pub const STARLESS_MODEL_MISSING: &str = "The star removal model is not installed";

/// Marks the model's card hash in [`Identity::version`].
const CARD_MARK: &str = ", card ";

/// The file name of ONNX Runtime's library on this platform.
#[cfg(target_os = "macos")]
pub const LIBRARY_FILE: &str = "libonnxruntime.dylib";
#[cfg(target_os = "windows")]
pub const LIBRARY_FILE: &str = "onnxruntime.dll";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const LIBRARY_FILE: &str = "libonnxruntime.so";

/// Gives the folder for the downloads, in place of PSF Guard's data folder.
pub const FOLDER_VARIABLE: &str = "PSF_GUARD_NOISE_MODEL_DIR";

/// What a sharpen model's card gives a run: the shares it was trained to
/// be asked for. They are the defaults and the ranges of the step's
/// settings, and the card's hash covers them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "SharpenModelCard"))]
pub struct SharpenCard {
    /// The share of its width each star is brought to when a step leaves
    /// the setting out.
    pub stars: f64,
    /// The share everything that is not a star is brought to when a step
    /// leaves the setting out.
    pub rest: f64,
    /// The sharpest share the model was trained to be asked for.
    pub sharpest: f64,
}

/// What a star removal model's card gives a run: the share of the halos it
/// keeps in the starless image when a step leaves the setting out.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "StarlessModelCard"))]
pub struct StarlessCard {
    /// The share of the bright stars' halos left in the starless image,
    /// from 0 to 1. The rest leaves with the stars.
    pub halos: f64,
}

/// Everything that decides a run's pixels besides the image and the
/// step's settings: the model, by its card's hash, Seiza's output version,
/// the backend and the graph's precision. A worker offers it, a task
/// demands it, and a result's cache identity includes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "NoiseModelIdentity"))]
pub struct Identity {
    /// The model's name, such as `noise-v1-d33` or `sharpen-v1-s102`.
    pub model: String,
    /// The SHA-256 of the model's card, which covers its graphs.
    pub card_sha256: String,
    /// `seiza_model::OUTPUT_VERSION` of the build that runs it.
    pub output_version: String,
    /// The backend, as Seiza spells it: `cpu`, `coreml-gpu`, and so on.
    pub backend: String,
    /// The graph's precision: `f32` or `f16`.
    pub precision: String,
    /// The version of the ONNX Runtime that runs it, such as `1.31.1`.
    /// Another release can round differently, so its results are not this
    /// one's.
    pub runtime: String,
    /// What the card of a sharpen model gives a run. Absent for the other
    /// models.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub sharpen: Option<SharpenCard>,
    /// What the card of a star removal model gives a run. Absent for the
    /// other models. An identity with neither card is the noise model's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub starless: Option<StarlessCard>,
    /// The star catalog and the object catalog a star removal reads, each
    /// by its file's name, size and the time it was written, or `none`.
    /// A run lists the image's stars and galaxies from them, so another
    /// catalog, or none, gives other pixels. Absent for the other models.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub catalogs: Option<String>,
}

impl Identity {
    /// Which model the identity is of.
    pub fn kind(&self) -> Model {
        match (self.sharpen, self.starless) {
            (Some(_), _) => Model::Sharpen,
            (None, Some(_)) => Model::Starless,
            (None, None) => Model::Noise,
        }
    }

    /// The identity as one line. It is the step's schema version, so the
    /// chain's cache identity and the task's demand both include every part.
    pub fn version(&self) -> String {
        // The noise model's line has the scale its two amounts divide at,
        // which the other models do not use.
        let bands = match self.kind() {
            Model::Noise => format!(", band scale {BAND_SCALE_PX}"),
            Model::Sharpen | Model::Starless => String::new(),
        };
        // The catalogs come after the card's hash, which a person is not
        // shown ([`display_version`]).
        let catalogs = self
            .catalogs
            .as_ref()
            .map(|catalogs| format!(", catalogs {catalogs}"))
            .unwrap_or_default();
        format!(
            "{} {} {}, seiza-model {}{bands}, ONNX Runtime {}{CARD_MARK}{}{catalogs}",
            self.model,
            self.backend,
            self.precision,
            self.output_version,
            self.runtime,
            self.card_sha256
        )
    }

    /// The step's schema, in the shape the RC-Astro tools' schemas have, so
    /// one chain validates, hashes and runs every provider.
    pub fn schema(&self) -> ExternalToolSchema {
        let model = self.kind();
        ExternalToolSchema {
            schema_version: 1,
            cli_version: self.version(),
            key: model.tool().into(),
            name: model.name().into(),
            ml_version: None,
            licensed: true,
            license_message: None,
            parameters: self.parameters(),
        }
    }

    /// The step's settings, with the range and the default of each.
    fn parameters(&self) -> Vec<ExternalToolParameter> {
        let number =
            |name: &str, label: &str, description: &str, default: f64, range: (f64, f64)| {
                ExternalToolParameter {
                    name: name.into(),
                    flag: Some(format!("--{}", name.replace('_', "-"))),
                    label: label.into(),
                    description: description.into(),
                    kind: ExternalParameterKind::Float {
                        default,
                        min: range.0,
                        max: range.1,
                    },
                }
            };
        let apart = |name: &str, label: &str, description: &str| ExternalToolParameter {
            name: name.into(),
            flag: Some(format!("--{}", name.replace('_', "-"))),
            label: label.into(),
            description: description.into(),
            kind: ExternalParameterKind::Bool { default: false },
        };
        if let Some(card) = self.starless {
            return vec![
                ExternalToolParameter {
                    name: KEEP_STARS.into(),
                    flag: Some(format!("--{KEEP_STARS}")),
                    label: "Keep the stars".into(),
                    description: "Save the stars the model takes out as an image of their own"
                        .into(),
                    kind: ExternalParameterKind::Bool { default: true },
                },
                number(
                    HALOS,
                    "Halos kept",
                    "The share of each bright star's halo left in the starless image, from 0 \
                     to 1. The rest leaves with the star",
                    card.halos,
                    (0.0, 1.0),
                ),
                apart(
                    SEPARATE_HALOS,
                    "Separate halos",
                    "Keep the halos that leave the starless image as an input of their own, \
                     apart from the stars",
                ),
                apart(
                    SEPARATE_SPIKES,
                    "Separate spikes",
                    "Keep the stars' diffraction spikes as an input of their own, apart from \
                     the stars",
                ),
                apart(
                    SEPARATE_GALAXIES,
                    "Separate galaxies",
                    "Take the galaxies out of the starless image, as an input of their own",
                ),
            ];
        }
        let Some(card) = self.sharpen else {
            return vec![
                number(
                    GRAIN,
                    "Grain",
                    "The share of the pixel-scale grain removed, from 0 to 1",
                    DEFAULT_GRAIN,
                    (0.0, 1.0),
                ),
                number(
                    MOTTLE,
                    "Mottle",
                    "The share of the wider mottle removed, from 0 to 1",
                    DEFAULT_MOTTLE,
                    (0.0, 1.0),
                ),
            ];
        };
        let shares = card.shares();
        vec![
            number(
                STARS,
                "Stars",
                "The share of its width each star is brought to. 1 leaves the stars as they \
                 are; a smaller share sharpens them more",
                card.stars,
                shares,
            ),
            number(
                REST,
                "Detail",
                "The share of its width everything that is not a star is brought to. 1 leaves \
                 it as it is; a smaller share sharpens it more",
                card.rest,
                shares,
            ),
            number(
                ROLLOFF,
                "Hold back fine noise",
                "How hard the finest changes, under 2 pixels, are held back where they are \
                 below the image's noise. 0 keeps every change",
                0.0,
                (0.0, MOST_HOLD),
            ),
            number(
                HOLD_NOISE,
                "Hold back broad noise",
                "How hard the changes between 4 and 16 pixels are held back where they are \
                 below the image's noise. 0 keeps every change",
                0.0,
                (0.0, MOST_HOLD),
            ),
        ]
    }
}

impl SharpenCard {
    /// The range a share may be asked in: from the sharpest the model was
    /// trained for to 1, which changes nothing.
    fn shares(self) -> (f64, f64) {
        (self.sharpest, 1.0)
    }

    /// The card a sharpen model's schema was made from, read back from the
    /// defaults and the range of its two shares.
    fn of_schema(schema: &ExternalToolSchema) -> Option<Self> {
        let share = |name: &str| {
            let parameter = schema.parameters.iter().find(|found| found.name == name)?;
            match parameter.kind {
                ExternalParameterKind::Float { default, min, .. } => Some((default, min)),
                _ => None,
            }
        };
        let (stars, sharpest) = share(STARS)?;
        let (rest, _) = share(REST)?;
        Some(Self {
            stars,
            rest,
            sharpest,
        })
    }
}

/// A schema version without the card's hash, for a person to read:
/// `noise-v1-d33 cpu f32, seiza-model 0.1.0, band scale 5, ONNX Runtime 1.31.1`.
pub fn display_version(version: &str) -> &str {
    version.split(CARD_MARK).next().unwrap_or(version)
}

/// How much of the noise the model finds is removed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Amounts {
    pub grain: f32,
    pub mottle: f32,
}

/// A number a chain step asks for by `name`, or `default` when the step
/// leaves it out. One outside `range` is refused, as is a switch.
fn number_of(
    request: &ExternalToolRequest,
    model: Model,
    name: &str,
    default: f64,
    range: (f64, f64),
) -> Result<f32, String> {
    let tool = model.name();
    let value = match request.parameters.iter().find(|(key, _)| key == name) {
        None => default,
        Some((_, ExternalParameterValue::Float(value))) => *value,
        Some((_, ExternalParameterValue::Int(value))) => *value as f64,
        Some((_, ExternalParameterValue::Bool(_))) => {
            return Err(format!("{tool}: {name} must be a number"));
        }
    };
    if !(range.0..=range.1).contains(&value) {
        return Err(format!(
            "{tool}: {name} = {value} is outside [{}, {}]",
            range.0, range.1
        ));
    }
    Ok(value as f32)
}

/// An on/off setting of `request`, off when the request leaves it out.
fn switch_of(request: &ExternalToolRequest, model: Model, name: &str) -> Result<bool, String> {
    match request.parameters.iter().find(|(key, _)| key == name) {
        None => Ok(false),
        Some((_, ExternalParameterValue::Bool(on))) => Ok(*on),
        Some(_) => Err(format!("{}: {name} must be on or off", model.name())),
    }
}

impl Amounts {
    /// The amounts a chain step asks for; a parameter it leaves out keeps
    /// the schema's default.
    pub fn from_request(request: &ExternalToolRequest) -> Result<Self, String> {
        let amount =
            |name: &str, default: f64| number_of(request, Model::Noise, name, default, (0.0, 1.0));
        Ok(Self {
            grain: amount(GRAIN, DEFAULT_GRAIN)?,
            mottle: amount(MOTTLE, DEFAULT_MOTTLE)?,
        })
    }

    fn bands(self) -> seiza_model::NoiseBands {
        seiza_model::NoiseBands {
            high: self.grain,
            low: self.mottle,
            scale_px: BAND_SCALE_PX,
        }
    }
}

/// How far the sharpen model sharpens, and how much of its change is held
/// back under noise.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Sharpening {
    /// The share of its width each star is brought to.
    pub stars: f32,
    /// The share of its width everything that is not a star is brought to.
    pub rest: f32,
    /// How hard the finest changes are held back under noise; 0 keeps all.
    pub rolloff: f32,
    /// How hard the broad changes are held back under noise; 0 keeps all.
    pub hold_noise: f32,
}

impl Sharpening {
    /// What a chain step asks for; a parameter it leaves out keeps the
    /// default of the model's `card`.
    pub fn from_request(request: &ExternalToolRequest, card: SharpenCard) -> Result<Self, String> {
        let number = |name: &str, default: f64, range: (f64, f64)| {
            number_of(request, Model::Sharpen, name, default, range)
        };
        Ok(Self {
            stars: number(STARS, card.stars, card.shares())?,
            rest: number(REST, card.rest, card.shares())?,
            rolloff: number(ROLLOFF, 0.0, (0.0, MOST_HOLD))?,
            hold_noise: number(HOLD_NOISE, 0.0, (0.0, MOST_HOLD))?,
        })
    }
}

/// What a star removal step asks of the model.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StarRemoval {
    /// The share of the bright stars' halos left in the starless image.
    pub halos: f32,
    /// Whether the halos that leave the starless image are returned apart
    /// from the stars.
    #[serde(default)]
    pub separate_halos: bool,
    /// Whether the stars' diffraction spikes are returned apart from the
    /// stars.
    #[serde(default)]
    pub separate_spikes: bool,
    /// Whether the galaxies leave the starless image and are returned as
    /// an image of their own.
    #[serde(default)]
    pub separate_galaxies: bool,
}

impl StarRemoval {
    /// The settings a request asks for; `card` gives the share a request
    /// leaves out, and a part a request does not ask for apart stays where
    /// it was. Whether the stars are kept is not read: the model returns
    /// them on every run.
    pub fn from_request(request: &ExternalToolRequest, card: StarlessCard) -> Result<Self, String> {
        let apart = |name: &str| switch_of(request, Model::Starless, name);
        Ok(Self {
            halos: number_of(request, Model::Starless, HALOS, card.halos, (0.0, 1.0))?,
            separate_halos: apart(SEPARATE_HALOS)?,
            separate_spikes: apart(SEPARATE_SPIKES)?,
            separate_galaxies: apart(SEPARATE_GALAXIES)?,
        })
    }

    /// The model's settings with no part kept apart, for `halos` of the
    /// halos left in the starless image.
    pub fn with_halos(halos: f32) -> Self {
        Self {
            halos,
            separate_halos: false,
            separate_spikes: false,
            separate_galaxies: false,
        }
    }

    /// Whether the step keeps `made` apart from the stars.
    pub fn separates(&self, made: crate::studio::Made) -> bool {
        use crate::studio::Made;
        match made {
            Made::Halos => self.separate_halos,
            Made::Spikes => self.separate_spikes,
            Made::Galaxies => self.separate_galaxies,
            Made::Stars | Made::Line | Made::Sum => false,
        }
    }

    /// The settings a request asks for, with the card read back from the
    /// step's schema.
    pub fn from_schema(
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
    ) -> Result<Self, String> {
        let card = StarlessCard::of_schema(schema).ok_or_else(|| {
            format!("{STARLESS_NAME}: its schema does not give the share of the halos it keeps")
        })?;
        Self::from_request(request, card)
    }
}

impl StarlessCard {
    /// The card a star removal model's schema was made from, read back
    /// from the default of its halos setting.
    fn of_schema(schema: &ExternalToolSchema) -> Option<Self> {
        let parameter = schema.parameters.iter().find(|found| found.name == HALOS)?;
        match parameter.kind {
            ExternalParameterKind::Float { default, .. } => Some(Self { halos: default }),
            _ => None,
        }
    }
}

/// A star removal's images, which add back to the image given: the
/// starless image, the stars, and each part the step kept apart.
#[derive(Debug, Clone, PartialEq)]
pub struct StarsRemoved {
    /// The image without its stars, and without its galaxies when the step
    /// kept those apart.
    pub starless: LinearImage,
    /// The stars taken out. Linear. Their diffraction spikes and the share
    /// of their halos that left the starless image are in here too, unless
    /// the step kept them apart.
    pub stars: LinearImage,
    /// The halos, the spikes and the galaxies, each when the step kept it
    /// apart. Linear.
    pub parts: crate::star_parts::StarParts,
    /// Where the run had less to go on than the model expects, such as an
    /// object catalog that could not be read, in words for a person.
    pub notes: Vec<String>,
}

/// Why [`Settings`] has no star removal: [`Engine::remove_stars`] runs it,
/// with [`StarRemoval`], because it reads the image's headers and returns
/// two images.
const STAR_REMOVAL_RUNS_APART: &str =
    "The Seiza star removal model returns the stars as a second image, so it runs as a star \
     removal and not as a step with one result";

/// What a noise or sharpen step asks of its model. A star removal step asks
/// with [`StarRemoval`]. On the wire each is an object under its
/// own name, and the noise model's is `amounts`, as a noise model task has
/// always had it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Settings {
    #[serde(rename = "amounts")]
    Noise(Amounts),
    #[serde(rename = "sharpen")]
    Sharpen(Sharpening),
}

impl Settings {
    /// What a chain step asks of the model `identity` is of; a parameter it
    /// leaves out keeps the schema's default.
    pub fn from_request(
        identity: &Identity,
        request: &ExternalToolRequest,
    ) -> Result<Self, String> {
        match (identity.sharpen, identity.starless) {
            (Some(card), _) => Sharpening::from_request(request, card).map(Self::Sharpen),
            (None, Some(_)) => Err(STAR_REMOVAL_RUNS_APART.to_string()),
            (None, None) => Amounts::from_request(request).map(Self::Noise),
        }
    }

    /// [`Self::from_request`] for a caller that has the schema a step was
    /// planned with and not the identity it came from: PSF Guard's server,
    /// which may plan a step with a worker's schema. The schema's defaults
    /// and ranges are the identity's.
    pub fn from_schema(
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
    ) -> Result<Self, String> {
        match Model::from_tool(&schema.key) {
            Some(Model::Noise) => Amounts::from_request(request).map(Self::Noise),
            Some(Model::Sharpen) => {
                let card = SharpenCard::of_schema(schema).ok_or_else(|| {
                    format!("{SHARPEN_NAME}: its schema does not give the shares it runs with")
                })?;
                Sharpening::from_request(request, card).map(Self::Sharpen)
            }
            Some(Model::Starless) => Err(STAR_REMOVAL_RUNS_APART.to_string()),
            None => Err(format!("{} is not one of Seiza's models", schema.name)),
        }
    }

    /// Which model the settings are for.
    pub fn kind(&self) -> Model {
        match self {
            Self::Noise(_) => Model::Noise,
            Self::Sharpen(_) => Model::Sharpen,
        }
    }
}

/// Runs Seiza's models on this machine. PSF Guard's server and worker
/// command and PSF Studio use [`SeizaEngine`]; tests use a stand-in, since
/// they have no ONNX Runtime.
pub trait Engine: Send + Sync {
    /// The `model` this machine would run, or what is missing. Opens ONNX
    /// Runtime when its library is on disk.
    fn identity(&self, model: Model) -> Result<Identity, String>;

    /// Run the model `wanted` over `image` with a step's `settings`: the
    /// noise model removes the amounts of the noise it finds, and the
    /// sharpen model sharpens by the shares. `stop` is read between tiles;
    /// `progress` hears how much is done, from 0 to 1.
    fn run(
        &self,
        wanted: &Identity,
        image: &LinearImage,
        settings: Settings,
        stop: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(f32) + Sync),
    ) -> Result<LinearImage, String>;

    /// Take the stars out of `image` with the star removal model `wanted`.
    /// `headers` are the image's FITS cards. Their plate solution places
    /// the star catalog's stars and the object catalog's galaxies on the
    /// image, and a comet stack's cards give the line its stars drew. An
    /// image whose cards have no plate solution is refused
    /// ([`NO_PLATE_SOLUTION`]). `stop` is read between tiles; `progress`
    /// hears how much is done, from 0 to 1.
    fn remove_stars(
        &self,
        wanted: &Identity,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        settings: StarRemoval,
        stop: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(f32) + Sync),
    ) -> Result<StarsRemoved, String>;
}

/// Where this machine's ONNX Runtime and models are, and what they may
/// use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// An ONNX Runtime a person installed: its library, or the folder that
    /// contains it. It wins over a downloaded one.
    pub onnxruntime: Option<PathBuf>,
    /// The folder the downloads go to.
    pub folder: PathBuf,
    /// A second models folder, read for a model [`Self::models`] does not
    /// have. PSF Studio gives the one of a PSF Guard server on this
    /// computer, so a model the server has is read in place.
    pub more_models: Option<PathBuf>,
    /// Whether a model may run on a GPU. Off keeps it on the CPU.
    pub use_gpu: bool,
    /// Whether a model runs on Apple's GPU and Neural Engine at once on a
    /// machine that has both. Seiza runs the two together only when asked.
    /// It has no effect while [`Self::use_gpu`] is off, and none on a
    /// machine that cannot run both: the model then runs on the backend
    /// Seiza picks.
    pub both_engines: bool,
    /// The program that runs the model, as its messages name it: a process
    /// opens ONNX Runtime once, so some problems end with "Restart …".
    pub program: String,
    /// The star catalog a star removal lists an image's stars from: a
    /// file, or the folder that holds it. `None` reads Seiza's standard
    /// places.
    pub star_catalog: Option<PathBuf>,
    /// The folder of the object catalog, whose galaxies a star removal
    /// keeps whole. `None` reads Seiza's standard places.
    pub object_catalog: Option<PathBuf>,
}

/// ONNX Runtime inside the macOS app `program` runs from: the app's own
/// `Contents/Frameworks`, or that of the PSF Studio the PSF Guard app
/// carries in `Contents/Helpers`. `None` for a program outside an app, and
/// for an app built without the library.
pub fn library_in_app(program: &Path) -> Option<PathBuf> {
    let contents = program.parent()?.parent()?;
    [
        contents.join("Frameworks"),
        contents.join("Helpers/PSF Studio.app/Contents/Frameworks"),
    ]
    .into_iter()
    .map(|folder| folder.join(LIBRARY_FILE))
    .find(|library| library.is_file())
}

/// ONNX Runtime inside the macOS app this program runs from, when the app
/// has one. See [`library_in_app`].
pub fn running_app_library() -> Option<PathBuf> {
    library_in_app(&std::env::current_exe().ok()?)
}

impl Config {
    /// The downloads in PSF Guard's data folder, with `onnxruntime` given
    /// when a person set its path.
    pub fn new(onnxruntime: Option<PathBuf>, use_gpu: bool) -> Self {
        Self {
            onnxruntime: onnxruntime.filter(|path| !path.as_os_str().is_empty()),
            folder: default_folder(),
            more_models: None,
            star_catalog: None,
            object_catalog: None,
            use_gpu,
            both_engines: false,
            program: PSF_GUARD.to_string(),
        }
    }

    /// This configuration with [`Self::both_engines`] set to `both`.
    pub fn with_both_engines(mut self, both: bool) -> Self {
        self.both_engines = both;
        self
    }

    /// The folder the models are installed in, each in a folder of its own.
    pub fn models(&self) -> PathBuf {
        self.folder.join("models")
    }

    /// The folder of the downloaded ONNX Runtime in use. Each download has a
    /// folder of its own, which PSF Guard's download makes.
    pub fn runtime_folder(&self) -> PathBuf {
        current_folder(&self.folder).unwrap_or_else(|| self.folder.join("onnxruntime"))
    }

    /// ONNX Runtime's library, or what a person does to get one. The one
    /// inside a macOS app comes first. A path that was set and leads
    /// nowhere is an error; it never falls through to another library.
    pub fn library(&self) -> Result<PathBuf, String> {
        // A signed macOS app loads only libraries signed as the app is, so
        // the copy inside the app is used whatever else is set or
        // downloaded.
        if let Some(library) = running_app_library() {
            return Ok(library);
        }
        if let Some(path) = &self.onnxruntime {
            return library_at(path).ok_or_else(|| {
                format!(
                    "The ONNX Runtime path {} is not the library {LIBRARY_FILE} or a folder that contains it",
                    path.display()
                )
            });
        }
        if let Some(path) = std::env::var_os("SEIZA_ONNXRUNTIME").filter(|path| !path.is_empty()) {
            let path = PathBuf::from(path);
            return library_at(&path).ok_or_else(|| {
                format!(
                    "SEIZA_ONNXRUNTIME gives {}, which is not the library {LIBRARY_FILE}",
                    path.display()
                )
            });
        }
        let mut places = vec![self.runtime_folder()];
        // Where a package puts a private copy: beside the executable, or in
        // `../lib/seiza` from it.
        if let Some(directory) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
        {
            if let Some(prefix) = directory.parent() {
                places.push(prefix.join("lib").join("seiza"));
            }
            places.push(directory);
        }
        places
            .iter()
            .map(|place| place.join(LIBRARY_FILE))
            .find(|path| path.is_file())
            .ok_or_else(|| RUNTIME_MISSING.to_string())
    }

    /// The installed `model`, or why there is none to run: the one in
    /// [`Self::models`], else the one in [`Self::more_models`].
    pub fn bundle(&self, model: Model) -> Result<seiza_model::ModelBundle, String> {
        let mut problem = None;
        for models in std::iter::once(self.models()).chain(self.more_models.clone()) {
            match seiza_model::ModelStore::new(models).resolve(None, model.task()) {
                Ok(bundle) => return Ok(bundle),
                Err(seiza_model::ModelError::NoModelInstalled { .. }) => {}
                Err(error) => problem = problem.or(Some(error.to_string())),
            }
        }
        Err(problem.unwrap_or_else(|| model.missing().to_string()))
    }
}

/// The library `path` gives: the file itself, or the one in that folder or
/// in its `lib` folder, as ONNX Runtime's release archive has it.
fn library_at(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    [path.join(LIBRARY_FILE), path.join("lib").join(LIBRARY_FILE)]
        .into_iter()
        .find(|candidate| candidate.is_file())
}

/// The program [`Config::new`] names in its messages.
pub const PSF_GUARD: &str = "PSF Guard";

/// The file that says which folder holds the ONNX Runtime in use. A new
/// download goes to a folder of its own and this file is switched to it, so
/// a library a process has open is never deleted from under it.
pub const CURRENT: &str = "onnxruntime.current";
/// Starts the name of each folder a download unpacks into.
pub const INSTALL_PREFIX: &str = "onnxruntime-";

/// The folder of the ONNX Runtime in use, when a download installed one.
pub fn current_folder(folder: &Path) -> Option<PathBuf> {
    let name = std::fs::read_to_string(folder.join(CURRENT)).ok()?;
    let name = name.trim();
    // The file gives a folder beside it, never a path.
    (name.starts_with(INSTALL_PREFIX) && !name.contains(['/', '\\'])).then(|| folder.join(name))
}

/// The release a download installed in `folder`, when its library is there.
pub fn installed_version(folder: &Path) -> Option<String> {
    let current = current_folder(folder)?;
    current.join(LIBRARY_FILE).is_file().then_some(())?;
    Some(
        std::fs::read_to_string(current.join("VERSION"))
            .ok()?
            .trim()
            .to_string(),
    )
}

/// Where the downloads go when nothing says otherwise: `noise-model` in
/// PSF Guard's data folder on this computer. PSF Studio reads the same
/// folder, so a model PSF Guard downloaded runs in both.
pub fn default_folder() -> PathBuf {
    if let Some(folder) = std::env::var_os(FOLDER_VARIABLE).filter(|folder| !folder.is_empty()) {
        return PathBuf::from(folder);
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("psf-guard")
        .join("noise-model")
}

/// One model on this machine.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "NoiseModelState"))]
pub struct ModelState {
    /// The installed model's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub model: Option<String>,
    /// Why there is no usable model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub problem: Option<String>,
    /// What the next run uses, when the model and ONNX Runtime are usable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub identity: Option<Identity>,
}

/// What this machine has, for Settings and the worker's `status` command.
/// The noise model's state is in `model`, `model_problem` and `identity`,
/// where it was before there was a second model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "NoiseModelInstalled"))]
pub struct Installed {
    /// ONNX Runtime's library, when one is on disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub runtime_path: Option<String>,
    /// The version the library reports, once it is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub runtime_version: Option<String>,
    /// Why there is no usable ONNX Runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub runtime_problem: Option<String>,
    /// The installed noise model's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub model: Option<String>,
    /// Why there is no usable noise model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub model_problem: Option<String>,
    /// What the next noise model run uses, when both are usable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub identity: Option<Identity>,
    /// The sharpen model on this machine.
    #[serde(default)]
    pub sharpen: ModelState,
    /// The star removal model's state.
    #[serde(default)]
    pub starless: ModelState,
    /// Each backend Seiza knows, and why it cannot run here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub backends: Vec<BackendLine>,
    /// Whether this machine can run a model on the GPU and the Neural
    /// Engine at once, so Settings can offer it. Known once ONNX Runtime
    /// is open.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub both_engines_available: bool,
    /// The folder the downloads go to.
    pub folder: String,
}

impl Installed {
    /// One model's state.
    pub fn state(&self, model: Model) -> ModelState {
        match model {
            Model::Noise => ModelState {
                model: self.model.clone(),
                problem: self.model_problem.clone(),
                identity: self.identity.clone(),
            },
            Model::Sharpen => self.sharpen.clone(),
            Model::Starless => self.starless.clone(),
        }
    }

    fn set_state(&mut self, model: Model, state: ModelState) {
        match model {
            Model::Noise => {
                self.model = state.model;
                self.model_problem = state.problem;
                self.identity = state.identity;
            }
            Model::Sharpen => self.sharpen = state,
            Model::Starless => self.starless = state,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "NoiseModelBackend"))]
pub struct BackendLine {
    pub backend: String,
    /// Why it cannot run here; absent when it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub unavailable: Option<String>,
    /// Whether PSF Guard picks it. Seiza picks only backends it has
    /// measured on this kind of hardware.
    pub automatic: bool,
    /// Whether it runs only when the settings ask for it:
    /// [`Config::both_engines`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub by_setting: bool,
}

/// Apple's GPU and Neural Engine at once: the backend
/// [`Config::both_engines`] asks for.
const BOTH_ENGINES: seiza_model::Backend =
    seiza_model::Backend::CoreMl(seiza_model::CoreMlUnits::GpuAndNeuralEngine);

/// Whether this kind of computer has both Apple's GPU and its Neural
/// Engine: a Mac with Apple silicon. A settings page that does not open
/// ONNX Runtime offers [`Config::both_engines`] by this.
pub fn computer_has_both_engines() -> bool {
    cfg!(all(target_os = "macos", target_arch = "aarch64"))
}

/// Whether this machine's ONNX Runtime can run [`BOTH_ENGINES`].
fn both_engines_run_here(options: &seiza_model::BackendOptions) -> bool {
    seiza_model::Backend::available(options)
        .iter()
        .any(|status| status.backend == BOTH_ENGINES && status.unavailable.is_none())
}

/// Whether `bundle` can run on [`BOTH_ENGINES`]: its card allows the
/// backend, and it has the f32 graph the GPU runs and the f16 graph the
/// Neural Engine runs.
fn model_runs_on_both_engines(bundle: &seiza_model::ModelBundle) -> bool {
    bundle.card().allows(BOTH_ENGINES)
        && [seiza_model::Precision::F32, seiza_model::Precision::F16]
            .into_iter()
            .all(|precision| bundle.graph(precision).is_some())
}

/// Seiza's models through `seiza-model` and ONNX Runtime.
pub struct SeizaEngine {
    config: Config,
}

impl SeizaEngine {
    pub fn new(config: Config) -> Arc<Self> {
        Arc::new(Self { config })
    }

    /// The Seiza options for `library`. Seiza would otherwise search for
    /// the library itself, and a failed search stays with the process until
    /// it restarts, so the path is given only once the file exists.
    fn options(library: PathBuf) -> seiza_model::BackendOptions {
        seiza_model::BackendOptions {
            library: Some(library),
            ..Default::default()
        }
    }

    /// Open ONNX Runtime at `library`. A process opens the library once: a
    /// library that failed, or another path set later, needs a restart.
    fn open_runtime(&self, library: &Path) -> Result<seiza_model::RuntimeInfo, String> {
        let program = &self.config.program;
        let info =
            seiza_model::runtime_info(&Self::options(library.to_path_buf())).map_err(|error| {
                format!(
                    "{error}. Restart {program} after you replace the library at {}",
                    library.display()
                )
            })?;
        if !same_file(&info.path, library) {
            return Err(format!(
                "{program} already opened ONNX Runtime at {}. Restart {program} to use {}",
                info.path.display(),
                library.display()
            ));
        }
        Ok(info)
    }

    /// The backend a model runs on here: the best Seiza picks for this
    /// machine, the GPU and the Neural Engine at once when the settings ask
    /// for both and this machine and the model can run them, or the CPU
    /// when the GPU is turned off.
    fn backend(
        &self,
        bundle: &seiza_model::ModelBundle,
        options: &seiza_model::BackendOptions,
    ) -> Result<seiza_model::Backend, String> {
        if !self.config.use_gpu {
            return Ok(seiza_model::Backend::Cpu);
        }
        let picked =
            seiza_model::Backend::detect(bundle, options).map_err(|error| error.to_string())?;
        let both = self.config.both_engines
            && both_engines_run_here(options)
            && model_runs_on_both_engines(bundle);
        Ok(if both { BOTH_ENGINES } else { picked })
    }

    fn identity_of(
        &self,
        bundle: &seiza_model::ModelBundle,
        backend: seiza_model::Backend,
        runtime: &seiza_model::RuntimeInfo,
    ) -> Identity {
        let removes_stars = bundle.card().task == seiza_model::Task::Starless;
        Identity {
            catalogs: removes_stars.then(|| catalog_marks(&self.config)),
            runtime: runtime.version.clone(),
            model: bundle.card().name.clone(),
            card_sha256: bundle.card_sha256().to_string(),
            output_version: seiza_model::OUTPUT_VERSION.into(),
            backend: backend.to_string(),
            precision: backend.default_precision().to_string(),
            sharpen: bundle
                .card()
                .sharpen
                .as_ref()
                .filter(|_| bundle.card().task == seiza_model::Task::Sharpen)
                .map(|card| SharpenCard {
                    stars: card.strengths.stars,
                    rest: card.strengths.rest,
                    sharpest: card.sharpest,
                }),
            starless: bundle
                .card()
                .starless
                .as_ref()
                .filter(|_| removes_stars)
                .map(|card| StarlessCard {
                    // The card's share is an f32. Rounded, it reads in a
                    // control as it was written, such as 0.3.
                    halos: (f64::from(card.kept.halos) * 1e6).round() / 1e6,
                }),
        }
    }

    /// The `model` on disk with the options and the backend it runs on
    /// here, once it is the one a step was planned with.
    fn planned(
        &self,
        model: Model,
        wanted: &Identity,
    ) -> Result<
        (
            seiza_model::ModelBundle,
            seiza_model::BackendOptions,
            seiza_model::Backend,
        ),
        String,
    > {
        let bundle = self.config.bundle(model)?;
        let library = self.config.library()?;
        let runtime = self.open_runtime(&library)?;
        let options = Self::options(library);
        let backend = self.backend(&bundle, &options)?;
        let here = self.identity_of(&bundle, backend, &runtime);
        if &here != wanted {
            return Err(format!(
                "This machine runs {}, not the {} the step was planned with. Apply the processing again",
                display_version(&here.version()),
                display_version(&wanted.version()),
            ));
        }
        Ok((bundle, options, backend))
    }

    /// A model's state from what is on disk: its name, or why there is
    /// none.
    fn on_disk_state(bundle: &Result<seiza_model::ModelBundle, String>) -> ModelState {
        match bundle {
            Ok(bundle) => ModelState {
                model: Some(bundle.card().name.clone()),
                ..Default::default()
            },
            Err(problem) => ModelState {
                problem: Some(problem.clone()),
                ..Default::default()
            },
        }
    }

    /// What is on disk, without opening ONNX Runtime: for a process that
    /// must not load the library, such as the desktop app, whose own server
    /// may use another one. A process loads one ONNX Runtime for its life.
    /// The version is the downloaded release's; a library a person
    /// installed gives its path only.
    pub fn on_disk(&self) -> Installed {
        let mut installed = Installed {
            folder: self.config.folder.display().to_string(),
            ..Default::default()
        };
        for model in Model::ALL {
            installed.set_state(model, Self::on_disk_state(&self.config.bundle(model)));
        }
        match self.config.library() {
            Ok(library) => {
                if library.starts_with(&self.config.folder) {
                    installed.runtime_version = installed_version(&self.config.folder);
                }
                installed.runtime_path = Some(library.display().to_string());
            }
            Err(problem) => installed.runtime_problem = Some(problem),
        }
        installed
    }

    /// What this machine has. Opens ONNX Runtime when its library is on
    /// disk; touches nothing else.
    pub fn installed(&self) -> Installed {
        let mut installed = Installed {
            folder: self.config.folder.display().to_string(),
            ..Default::default()
        };
        let bundles = Model::ALL.map(|model| {
            let bundle = self.config.bundle(model);
            installed.set_state(model, Self::on_disk_state(&bundle));
            (model, bundle.ok())
        });
        let library = match self.config.library() {
            Ok(library) => library,
            Err(problem) => {
                installed.runtime_problem = Some(problem);
                return installed;
            }
        };
        installed.runtime_path = Some(library.display().to_string());
        let runtime = match self.open_runtime(&library) {
            Ok(info) => info,
            Err(problem) => {
                installed.runtime_problem = Some(problem);
                return installed;
            }
        };
        installed.runtime_version = Some(runtime.version.clone());
        let options = Self::options(library);
        installed.backends = seiza_model::Backend::available(&options)
            .into_iter()
            .map(|status| BackendLine {
                backend: status.backend.to_string(),
                unavailable: status.unavailable,
                automatic: status.automatic,
                by_setting: status.backend == BOTH_ENGINES,
            })
            .collect();
        installed.both_engines_available = both_engines_run_here(&options);
        for (model, bundle) in bundles {
            let Some(bundle) = bundle else { continue };
            let mut state = installed.state(model);
            match self.backend(&bundle, &options) {
                Ok(backend) => state.identity = Some(self.identity_of(&bundle, backend, &runtime)),
                Err(problem) => state.problem = Some(problem),
            }
            installed.set_state(model, state);
        }
        installed
    }
}

/// The catalogs a star removal with `config` reads, for its identity: the
/// star catalog, then the object catalog, each by its file's name, size and
/// the time it was written, or `none` where Seiza finds none. The star
/// catalog is the one Seiza's star removal reads: the deepest one installed
/// when `config` gives no folder.
fn catalog_marks(config: &Config) -> String {
    let mark = |found: Option<PathBuf>| {
        found
            .and_then(|path| {
                let file = std::fs::metadata(&path).ok()?;
                let written = file
                    .modified()
                    .ok()?
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()?
                    .as_secs();
                Some(format!(
                    "{} {} {written}",
                    path.file_name()?.to_string_lossy(),
                    file.len()
                ))
            })
            .unwrap_or_else(|| "none".into())
    };
    format!(
        "stars {}; objects {}",
        mark(seiza::data_paths::deepest_star_data(config.star_catalog.as_deref()).ok()),
        mark(seiza::data_paths::objects(config.object_catalog.as_deref()).ok())
    )
}

/// Why the star removal model does not run on an image whose headers have
/// no plate solution.
pub const NO_PLATE_SOLUTION: &str = "The Seiza star removal model takes out the stars the star \
    catalog lists, which needs a plate solution of the picture, and this picture has none. PSF \
    Studio plate solves the picture's first stack before the tools run, with the star catalog \
    from Settings, under Catalogs and models. Check that the star catalog is installed, then \
    run the tools again";

/// What a star removal takes out of an image with these FITS cards: the
/// star catalog's stars and the object catalog's galaxies over the cards'
/// plate solution, and a comet stack's track. The notes say, for a person,
/// where the run has less to go on than the model expects.
///
/// An image with no plate solution, or one on a computer where the star
/// catalog cannot be read, is refused. Seiza can take out the stars its
/// detector finds instead, but the detector lists a small share of the
/// stars the catalog does, so most of an image's stars would stay.
fn star_removal_inputs(
    headers: &[(String, seiza_fits::HeaderValue)],
    width: usize,
    height: usize,
    catalogs: &seiza_model::StarlessSources<'_>,
) -> Result<(seiza_model::StarlessInputs, Vec<String>), String> {
    let unlisted = |error| match error {
        seiza_model::FileError::UnsolvedComet => NO_PLATE_SOLUTION.to_string(),
        error => format!(
            "The Seiza star removal model could not list the picture's stars from the star \
             catalog: {error}"
        ),
    };
    let inputs =
        seiza_model::StarlessInputs::find(headers, width, height, catalogs).map_err(unlisted)?;
    let mut notes = Vec::new();
    for note in &inputs.notes {
        match note {
            seiza_model::StarlessNote::Unsolved => return Err(NO_PLATE_SOLUTION.to_string()),
            seiza_model::StarlessNote::ShallowCatalogue { faintest } => notes.push(format!(
                "The star catalog lists stars over this picture only to magnitude \
                 {faintest:.1}. The star removal model expects a catalog to magnitude 17, so \
                 many fainter stars may stay in the starless image. Install a star catalog to \
                 magnitude 17 or deeper, then run the tool again"
            )),
            seiza_model::StarlessNote::NoObjectCatalog(error) => notes.push(format!(
                "The object catalog could not be read, so bright knots of a galaxy may be taken \
                 out as stars: {error}"
            )),
        }
    }
    Ok((inputs, notes))
}

/// Whether two paths are one file, where the system can tell.
fn same_file(left: &Path, right: &Path) -> bool {
    left == right
        || matches!(
            (std::fs::canonicalize(left), std::fs::canonicalize(right)),
            (Ok(left), Ok(right)) if left == right
        )
}

impl Engine for SeizaEngine {
    fn identity(&self, model: Model) -> Result<Identity, String> {
        let bundle = self.config.bundle(model)?;
        let library = self.config.library()?;
        let runtime = self.open_runtime(&library)?;
        let backend = self.backend(&bundle, &Self::options(library))?;
        Ok(self.identity_of(&bundle, backend, &runtime))
    }

    fn run(
        &self,
        wanted: &Identity,
        image: &LinearImage,
        settings: Settings,
        stop: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(f32) + Sync),
    ) -> Result<LinearImage, String> {
        let noun = settings.kind().noun();
        let (bundle, options, backend) = self.planned(settings.kind(), wanted)?;
        let could_not_open = |error: seiza_model::ModelError| {
            format!("The {noun} could not open on {backend}: {error}")
        };
        let failed = |error: seiza_model::ModelError| match error {
            seiza_model::ModelError::Cancelled => format!("The {noun} was stopped"),
            // The sharpen model is given each star's width, so an image
            // with too few stars to measure cannot be sharpened.
            seiza_model::ModelError::PsfField(error) => format!(
                "The {noun} could not measure the image's stars, so it cannot sharpen the \
                 image: {error}"
            ),
            error => format!("The {noun} failed: {error}"),
        };
        let view =
            seiza_model::ImageView::new(&image.data, image.width, image.height, image.channels)
                .map_err(|error| error.to_string())?;
        let report = |step: seiza_model::Progress| {
            let done = step.channel * step.tiles + step.tile;
            let all = (step.channels * step.tiles).max(1);
            progress(done as f32 / all as f32);
        };
        let data = match settings {
            Settings::Noise(amounts) => {
                let mut model = seiza_model::NoiseModel::open(&bundle, backend, &options)
                    .map_err(could_not_open)?;
                let watched = seiza_model::DenoiseOptions {
                    progress: Some(&report),
                    cancel: Some(stop),
                };
                let found = model.denoise(view, &watched).map_err(failed)?;
                found
                    .blend(&amounts.bands())
                    .map_err(|error| error.to_string())?
            }
            Settings::Sharpen(asked) => {
                let mut model = seiza_model::SharpenModel::open(&bundle, backend, &options)
                    .map_err(could_not_open)?;
                let watched = seiza_model::SharpenOptions {
                    stars: Some(asked.stars),
                    rest: Some(asked.rest),
                    rolloff: asked.rolloff,
                    hold_noise: asked.hold_noise,
                    progress: Some(&report),
                    cancel: Some(stop),
                    ..Default::default()
                };
                model.sharpen(view, &watched).map_err(failed)?.into_image()
            }
        };
        LinearImage::new(image.width, image.height, image.channels, data)
            .map_err(|error| error.to_string())
    }

    fn remove_stars(
        &self,
        wanted: &Identity,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        settings: StarRemoval,
        stop: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(f32) + Sync),
    ) -> Result<StarsRemoved, String> {
        let noun = Model::Starless.noun();
        let (bundle, options, backend) = self.planned(Model::Starless, wanted)?;
        let (inputs, notes) = star_removal_inputs(
            headers,
            image.width,
            image.height,
            &seiza_model::StarlessSources {
                star_data: self.config.star_catalog.as_deref(),
                objects: self.config.object_catalog.as_deref(),
                ..Default::default()
            },
        )?;
        let view =
            seiza_model::ImageView::new(&image.data, image.width, image.height, image.channels)
                .map_err(|error| error.to_string())?;
        let report = |step: seiza_model::Progress| {
            let done = step.channel * step.tiles + step.tile;
            let all = (step.channels * step.tiles).max(1);
            progress(done as f32 / all as f32);
        };
        let mut model = seiza_model::StarlessModel::open(&bundle, backend, &options)
            .map_err(|error| format!("The {noun} could not open on {backend}: {error}"))?;
        let watched = seiza_model::StarlessOptions {
            galaxies: &inputs.galaxies,
            fit: None,
            track: inputs.track,
            progress: Some(&report),
            cancel: Some(stop),
        };
        let found =
            model
                .remove_stars(view, &inputs.stars, &watched)
                .map_err(|error| match error {
                    seiza_model::ModelError::Cancelled => format!("The {noun} was stopped"),
                    seiza_model::ModelError::PsfField(error) => format!(
                        "The {noun} could not measure the image's stars, so it cannot take them \
                     out: {error}"
                    ),
                    error => format!("The {noun} failed: {error}"),
                })?;
        use crate::studio::Made;
        let mut notes = notes;
        let plane = |data| {
            LinearImage::new(image.width, image.height, image.channels, data)
                .map_err(|error| error.to_string())
        };
        // The stars with none of their halos, to tell the halos that leave
        // the starless image from the stars. It is asked for before the
        // other layers so that one image more than a plain run is held.
        let bare_stars = if settings.separate_halos {
            let all_kept = seiza_model::KeptShares {
                halos: 1.0,
                galaxies: 1.0,
            };
            Some(
                found
                    .kept(&all_kept)
                    .map_err(|error| error.to_string())?
                    .stars,
            )
        } else {
            None
        };
        // A galaxy stays in the starless image unless the step keeps the
        // galaxies apart. Whatever the step keeps apart, the images add
        // back to the image given.
        let layers = found
            .kept(&seiza_model::KeptShares {
                halos: settings.halos,
                galaxies: if settings.separate_galaxies { 0.0 } else { 1.0 },
            })
            .map_err(|error| error.to_string())?;
        let mut parts = crate::star_parts::StarParts::default();
        let mut stars = layers.stars;
        if let Some(bare) = bare_stars {
            let halos = stars
                .iter()
                .zip(&bare)
                .map(|(with, bare)| with - bare)
                .collect();
            stars = bare;
            parts.set(Made::Halos, plane(halos)?)?;
        }
        if settings.separate_spikes {
            parts.set(Made::Spikes, plane(layers.spikes)?)?;
        } else {
            for (star, spike) in stars.iter_mut().zip(&layers.spikes) {
                *star += *spike;
            }
        }
        if settings.separate_galaxies {
            parts.set(Made::Galaxies, plane(layers.galaxies)?)?;
        }
        // A part the installed model does not give is an empty image.
        for (made, layer) in [
            (Made::Halos, seiza_model::StarlessLayer::Halos),
            (Made::Spikes, seiza_model::StarlessLayer::Spikes),
            (Made::Galaxies, seiza_model::StarlessLayer::Galaxies),
        ] {
            if settings.separates(made) && !found.report.layers.contains(&layer) {
                notes.push(format!(
                    "The installed {noun} gives no {}, so that input is empty",
                    made.word()
                ));
            }
        }
        Ok(StarsRemoved {
            starless: plane(layers.starless)?,
            stars: plane(stars)?,
            parts,
            notes,
        })
    }
}

/// One processing tool this module provides, as a list of tools gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Tool {
    /// The tool's key in a stored step.
    pub key: &'static str,
    /// `sharpen`, `denoise` or `star_removal`.
    pub category: &'static str,
    /// The tool's name, as a person reads it.
    pub name: &'static str,
}

/// One of Seiza's models as a processing tool, for a host that runs it in
/// its own process and has no job system to lease threads from: PSF Studio.
///
/// PSF Guard's server and workers do not use this type. They run
/// [`Engine::run`] inside a pool their own job system leased.
pub struct ModelTool {
    model: Model,
    engine: Arc<dyn Engine>,
    /// Where the downloads are looked for, for the message when they are
    /// missing.
    folder: PathBuf,
    program: String,
    threads: usize,
}

impl ModelTool {
    /// The `model` as `config` finds it, run on `threads` threads; 0 uses
    /// as many as the computer has.
    pub fn new(config: Config, model: Model, threads: usize) -> Self {
        Self {
            model,
            folder: config.folder.clone(),
            program: config.program.clone(),
            engine: SeizaEngine::new(config),
            threads,
        }
    }

    /// The tool over another engine, for tests, which have no ONNX Runtime.
    pub fn with_engine(engine: Arc<dyn Engine>, model: Model, threads: usize) -> Self {
        Self {
            model,
            engine,
            folder: default_folder(),
            program: PSF_GUARD.to_string(),
            threads,
        }
    }

    /// The tools this module provides: one for each model.
    pub fn tools() -> Vec<Tool> {
        Model::ALL.into_iter().map(Self::tool_of).collect()
    }

    fn tool_of(model: Model) -> Tool {
        Tool {
            key: model.tool(),
            category: model.category(),
            name: model.name(),
        }
    }

    /// Which model this tool runs.
    pub fn model(&self) -> Model {
        self.model
    }

    /// This tool: its key, its category and its name.
    pub fn tool(&self) -> Tool {
        Self::tool_of(self.model)
    }

    fn known(&self, provider: &str) -> Result<(), String> {
        if provider == self.model.tool() {
            Ok(())
        } else {
            Err(format!("{provider} is not the {}", self.model.name()))
        }
    }

    /// The model this computer would run, or what is missing, in the
    /// engine's own words: [`RUNTIME_MISSING`], [`Model::missing`], or a
    /// problem with a path or a library.
    pub fn identity(&self) -> Result<Identity, String> {
        self.engine.identity(self.model)
    }

    /// The tool's schema, as a list of tools gives it: its version, which
    /// is the model's [`Identity::version`], and its settings. When the
    /// model cannot run here, the reason says what is missing and where a
    /// person gets it. Opens ONNX Runtime when its library is on disk.
    pub fn tool_schema(&self, provider: &str) -> Result<ExternalToolSchema, String> {
        self.known(provider)?;
        self.identity()
            .map(|identity| identity.schema())
            .map_err(|problem| self.unavailable(&problem))
    }

    /// [`Self::tool_schema`] as JSON.
    pub fn schema(&self, provider: &str) -> Result<serde_json::Value, String> {
        serde_json::to_value(self.tool_schema(provider)?).map_err(|error| error.to_string())
    }

    /// Why the model cannot run here, for a person at this computer: what
    /// the engine found missing, and where it is installed. PSF Guard
    /// downloads the model and ONNX Runtime into the folder this program
    /// reads; another program, PSF Studio, installs them from its own
    /// Settings.
    pub fn unavailable(&self, problem: &str) -> String {
        let name = self.model.name();
        let missing = if problem == RUNTIME_MISSING {
            "ONNX Runtime, which runs the model, is not on this computer"
        } else if problem == self.model.missing() {
            "the model's files are not on this computer"
        } else {
            return format!("The {name} cannot run here: {problem}");
        };
        if self.program != PSF_GUARD {
            return format!(
                "The {name} cannot run here: {missing}. Install it in {}'s Settings, \
                 under Catalogs and models",
                self.program
            );
        }
        format!(
            "The {name} cannot run here: {missing}. PSF Guard downloads the model and ONNX \
             Runtime in Settings › Processing › Processing tools, into {}, where {} looks for \
             them",
            self.folder.display(),
            self.program
        )
    }

    /// The request a stored step's settings make: `parameters` is an object
    /// of the schema's settings by name, such as `{"grain": 0.5}`. A
    /// setting left out keeps the schema's default; one the schema does not
    /// have is refused.
    pub fn request(&self, parameters: &serde_json::Value) -> Result<ExternalToolRequest, String> {
        let name = self.model.name();
        let known: &[&str] = match self.model {
            Model::Noise => &[GRAIN, MOTTLE],
            Model::Sharpen => &[STARS, REST, ROLLOFF, HOLD_NOISE],
            Model::Starless => &[
                KEEP_STARS,
                HALOS,
                SEPARATE_HALOS,
                SEPARATE_SPIKES,
                SEPARATE_GALAXIES,
            ],
        };
        let mut request = ExternalToolRequest {
            tool: self.model.tool().into(),
            parameters: Vec::new(),
            device: None,
        };
        let settings = match parameters {
            serde_json::Value::Null => return Ok(request),
            serde_json::Value::Object(settings) => settings,
            _ => return Err(format!("{name}: its settings must be an object")),
        };
        for (setting, value) in settings {
            if !known.contains(&setting.as_str()) {
                return Err(format!("{name} has no setting named {setting}"));
            }
            let value = match value {
                serde_json::Value::Bool(on) => ExternalParameterValue::Bool(*on),
                value => ExternalParameterValue::Float(
                    value
                        .as_f64()
                        .ok_or_else(|| format!("{name}: {setting} must be a number"))?,
                ),
            };
            request.parameters.push((setting.clone(), value));
        }
        Ok(request)
    }

    /// Runs the tool on `image` with a stored step's settings; see
    /// [`Self::request`] and [`Self::run_request`].
    pub fn run(
        &self,
        provider: &str,
        parameters: &serde_json::Value,
        image: &LinearImage,
        progress: &(dyn Fn(f32) + Sync),
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Result<LinearImage, String> {
        self.known(provider)?;
        self.run_request(&self.request(parameters)?, None, image, progress, stopped)
    }

    /// Runs the model on `image` with the request's settings, on a pool of
    /// this tool's threads. `planned` is the schema version the step was
    /// planned with, when the caller keeps results by it: a computer whose
    /// model is another fails the run instead of writing other pixels under
    /// that version. `stopped` is read between tiles; `progress` hears how
    /// much is done, from 0 to 1.
    pub fn run_request(
        &self,
        request: &ExternalToolRequest,
        planned: Option<&str>,
        image: &LinearImage,
        progress: &(dyn Fn(f32) + Sync),
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Result<LinearImage, String> {
        let here = self
            .identity()
            .map_err(|problem| self.unavailable(&problem))?;
        let settings = Settings::from_request(&here, request)?;
        Self::as_planned(&here, planned)?;
        self.pool()?
            .install(|| self.engine.run(&here, image, settings, stopped, progress))
    }

    /// Takes the stars out of `image` with the request's settings, on a
    /// pool of this tool's threads: the star removal model's
    /// [`Self::run_request`]. `headers` are the image's FITS cards; see
    /// [`Engine::remove_stars`].
    pub fn remove_stars(
        &self,
        request: &ExternalToolRequest,
        planned: Option<&str>,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        progress: &(dyn Fn(f32) + Sync),
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Result<StarsRemoved, String> {
        let here = self
            .identity()
            .map_err(|problem| self.unavailable(&problem))?;
        let card = here
            .starless
            .ok_or_else(|| format!("{} is not the {STARLESS_NAME}", self.model.name()))?;
        let settings = StarRemoval::from_request(request, card)?;
        Self::as_planned(&here, planned)?;
        self.pool()?.install(|| {
            self.engine
                .remove_stars(&here, image, headers, settings, stopped, progress)
        })
    }

    /// Refuses a run on a model that is not the one the step was planned
    /// with.
    fn as_planned(here: &Identity, planned: Option<&str>) -> Result<(), String> {
        match planned.filter(|planned| *planned != here.version()) {
            Some(planned) => Err(format!(
                "This computer runs {}, not the {} the step was planned with. Run the tools again",
                display_version(&here.version()),
                display_version(planned),
            )),
            None => Ok(()),
        }
    }

    /// A pool of this tool's threads. Seiza does its own parallel work in
    /// the calling thread's pool.
    fn pool(&self) -> Result<rayon::ThreadPool, String> {
        let tool = self.model.tool();
        rayon::ThreadPoolBuilder::new()
            .num_threads(self.threads)
            .thread_name(move |index| format!("{tool}-{index}"))
            .build()
            .map_err(|error| {
                format!(
                    "The {} could not start its threads: {error}",
                    self.model.noun()
                )
            })
    }
}

/// Stand-ins for the models, for tests, which have no ONNX Runtime.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// An identity of the kind `model`'s name gives: a name that starts
    /// with `sharpen` is a sharpen model's.
    pub(crate) fn identity(model: &str) -> Identity {
        Identity {
            model: model.into(),
            card_sha256: "c".repeat(64),
            output_version: "0.1.0".into(),
            backend: "cpu".into(),
            precision: "f32".into(),
            runtime: "1.31.1".into(),
            sharpen: model.starts_with("sharpen").then_some(SharpenCard {
                stars: 0.5,
                rest: 0.75,
                sharpest: 0.25,
            }),
            starless: model
                .starts_with("starless")
                .then_some(StarlessCard { halos: 0.25 }),
            catalogs: model
                .starts_with("starless")
                .then(|| "stars s.bin 10 20; objects none".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::identity;
    use super::*;

    /// A stand-in for the models: the noise model moves each pixel toward
    /// zero by the grain amount, and the sharpen model multiplies each by
    /// the stars' share.
    struct Fixed {
        identity: Result<Identity, String>,
        threads: std::sync::atomic::AtomicUsize,
    }

    impl Fixed {
        fn new(identity: Result<Identity, String>) -> Arc<Self> {
            Arc::new(Self {
                identity,
                threads: std::sync::atomic::AtomicUsize::new(0),
            })
        }
    }

    impl Engine for Fixed {
        fn identity(&self, model: Model) -> Result<Identity, String> {
            let identity = self.identity.clone()?;
            if identity.kind() == model {
                Ok(identity)
            } else {
                Err(model.missing().to_string())
            }
        }

        fn run(
            &self,
            wanted: &Identity,
            image: &LinearImage,
            settings: Settings,
            stop: &(dyn Fn() -> bool + Sync),
            progress: &(dyn Fn(f32) + Sync),
        ) -> Result<LinearImage, String> {
            if self.identity.as_ref() != Ok(wanted) {
                return Err("This machine runs another model".into());
            }
            if stop() {
                return Err("The model was stopped".into());
            }
            self.threads.store(
                rayon::current_num_threads(),
                std::sync::atomic::Ordering::SeqCst,
            );
            progress(1.0);
            let factor = match settings {
                Settings::Noise(amounts) => 1.0 - amounts.grain,
                Settings::Sharpen(asked) => asked.stars,
            };
            let mut output = image.clone();
            for sample in &mut output.data {
                *sample *= factor;
            }
            Ok(output)
        }

        /// The stand-in keeps the halos' share of each pixel in the
        /// starless image and returns the rest as the stars. Halos or
        /// spikes kept apart are half of the stars that are left, and
        /// galaxies kept apart are half of the starless image. It notes
        /// an image with no cards.
        fn remove_stars(
            &self,
            wanted: &Identity,
            image: &LinearImage,
            headers: &[(String, seiza_fits::HeaderValue)],
            settings: StarRemoval,
            stop: &(dyn Fn() -> bool + Sync),
            progress: &(dyn Fn(f32) + Sync),
        ) -> Result<StarsRemoved, String> {
            if self.identity.as_ref() != Ok(wanted) {
                return Err("This machine runs another model".into());
            }
            if stop() {
                return Err("The model was stopped".into());
            }
            progress(1.0);
            let mut starless = image.clone();
            let mut stars = image.clone();
            for (kept, star) in starless.data.iter_mut().zip(&mut stars.data) {
                *kept *= settings.halos;
                *star -= *kept;
            }
            let mut parts = crate::star_parts::StarParts::default();
            for made in crate::studio::Made::PARTS {
                if !settings.separates(made) {
                    continue;
                }
                let from = if made == crate::studio::Made::Galaxies {
                    &mut starless
                } else {
                    &mut stars
                };
                let mut part = from.clone();
                for (left, taken) in from.data.iter_mut().zip(&mut part.data) {
                    *left *= 0.5;
                    *taken = *left;
                }
                parts.set(made, part)?;
            }
            Ok(StarsRemoved {
                starless,
                stars,
                parts,
                notes: headers
                    .is_empty()
                    .then(|| "The image has no plate solution".to_string())
                    .into_iter()
                    .collect(),
            })
        }
    }

    #[test]
    fn the_star_removal_model_returns_the_starless_image_and_the_stars() {
        let installed = identity("starless-v1");
        assert_eq!(installed.kind(), Model::Starless);
        let tool = ModelTool::with_engine(Fixed::new(Ok(installed.clone())), Model::Starless, 1);
        assert_eq!(
            serde_json::to_value(tool.tool()).unwrap(),
            serde_json::json!({
                "key": "starless-model",
                "category": "star_removal",
                "name": "Seiza star removal model",
            })
        );
        // The schema has the switch a chain turns on to keep the stars, the
        // share of the halos, whose default is the card's, and a switch
        // for each part a step can keep apart, off to start with.
        let schema = tool.tool_schema(STARLESS_TOOL).unwrap();
        let names: Vec<&str> = schema
            .parameters
            .iter()
            .map(|found| found.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                KEEP_STARS,
                HALOS,
                SEPARATE_HALOS,
                SEPARATE_SPIKES,
                SEPARATE_GALAXIES
            ]
        );
        for switch in &schema.parameters[2..] {
            assert!(matches!(
                switch.kind,
                ExternalParameterKind::Bool { default: false }
            ));
        }
        assert_eq!(
            schema.parameters[2].flag.as_deref(),
            Some("--separate-halos")
        );
        assert_eq!(schema.parameters[0].flag.as_deref(), Some("--stars"));
        assert!(matches!(
            schema.parameters[1].kind,
            ExternalParameterKind::Float {
                default: 0.25,
                min: 0.0,
                max: 1.0
            }
        ));
        assert_eq!(
            StarRemoval::from_schema(&schema, &tool.request(&serde_json::Value::Null).unwrap()),
            Ok(StarRemoval::with_halos(0.25))
        );

        let image = LinearImage::new(2, 1, 1, vec![8.0, 4.0]).unwrap();
        let request = tool
            .request(&serde_json::json!({ "stars": true, "halos": 0.5 }))
            .unwrap();
        let removed = tool
            .remove_stars(
                &request,
                Some(&installed.version()),
                &image,
                &[],
                &|_| {},
                &|| false,
            )
            .unwrap();
        assert_eq!(removed.starless.data, [4.0, 2.0]);
        assert_eq!(removed.stars.data, [4.0, 2.0]);
        assert!(removed.parts.is_empty());
        assert_eq!(removed.notes, ["The image has no plate solution"]);

        // A step keeps each part it asks for apart, and every image still
        // adds back to the image given.
        use crate::studio::Made;
        let apart = tool
            .request(&serde_json::json!({
                "halos": 0.5,
                "separate_halos": true,
                "separate_galaxies": true,
            }))
            .unwrap();
        let removed = tool
            .remove_stars(&apart, None, &image, &[], &|_| {}, &|| false)
            .unwrap();
        assert_eq!(removed.parts.kinds(), [Made::Halos, Made::Galaxies]);
        assert_eq!(removed.stars.data, [2.0, 1.0]);
        assert_eq!(removed.parts.get(Made::Halos).unwrap().data, [2.0, 1.0]);
        assert_eq!(removed.starless.data, [2.0, 1.0]);
        assert_eq!(removed.parts.get(Made::Galaxies).unwrap().data, [2.0, 1.0]);
        let not_a_switch = tool
            .request(&serde_json::json!({ "separate_spikes": 0.5 }))
            .unwrap();
        let why = tool
            .remove_stars(&not_a_switch, None, &image, &[], &|_| {}, &|| false)
            .unwrap_err();
        assert!(why.contains("separate_spikes must be on or off"), "{why}");

        // A share outside 0 to 1 is refused, and so is a run planned with
        // another model.
        let too_much = tool.request(&serde_json::json!({ "halos": 1.5 })).unwrap();
        let why = tool
            .remove_stars(&too_much, None, &image, &[], &|_| {}, &|| false)
            .unwrap_err();
        assert!(why.contains("halos = 1.5 is outside [0, 1]"), "{why}");
        let why = tool
            .remove_stars(&request, Some("starless-v0"), &image, &[], &|_| {}, &|| {
                false
            })
            .unwrap_err();
        assert!(
            why.contains("not the starless-v0 the step was planned with"),
            "{why}"
        );

        // The model has two results, so a step with one result refuses it.
        let why = tool
            .run_request(&request, None, &image, &|_| {}, &|| false)
            .unwrap_err();
        assert!(why.contains("returns the stars as a second image"), "{why}");
        // PSF Guard's server and workers do not run it.
        assert!(!Model::IN_PSF_GUARD.contains(&Model::Starless));
        // The catalogs are part of what a result is kept under, and a
        // person is not shown them.
        assert!(installed
            .version()
            .ends_with(", catalogs stars s.bin 10 20; objects none"));
        assert!(!display_version(&installed.version()).contains("catalogs"));
        assert_eq!(identity("noise-v1").catalogs, None);
    }

    #[test]
    fn a_star_removal_is_identified_by_the_catalogs_it_reads() {
        let folder = tempfile::tempdir().unwrap();
        let empty = tempfile::tempdir().unwrap();
        let mut config = Config::new(None, true);
        config.star_catalog = Some(empty.path().to_path_buf());
        config.object_catalog = Some(empty.path().to_path_buf());
        assert_eq!(catalog_marks(&config), "stars none; objects none");

        // A catalog is marked by its file's name, size and time, so an
        // install or an update makes a star removal run again.
        std::fs::write(folder.path().join("stars-gaia.bin"), b"abc").unwrap();
        std::fs::write(folder.path().join("objects.bin"), b"objects").unwrap();
        config.star_catalog = Some(folder.path().to_path_buf());
        let with_stars = catalog_marks(&config);
        assert!(
            with_stars.starts_with("stars stars-gaia.bin 3 ")
                && with_stars.ends_with("; objects none"),
            "{with_stars}"
        );
        config.object_catalog = Some(folder.path().to_path_buf());
        let with_both = catalog_marks(&config);
        assert!(
            with_both.contains("; objects objects.bin 7 "),
            "{with_both}"
        );
        assert_ne!(with_both, with_stars);
        assert_eq!(Model::from_tool("starless-model"), Some(Model::Starless));
    }

    #[test]
    fn each_model_lists_itself_and_gives_its_schema_or_what_is_missing() {
        assert_eq!(
            serde_json::to_value(ModelTool::tools()).unwrap(),
            serde_json::json!([
                { "key": "noise-model", "category": "denoise", "name": "Seiza noise model" },
                { "key": "sharpen-model", "category": "sharpen", "name": "Seiza sharpen model" },
                {
                    "key": "starless-model",
                    "category": "star_removal",
                    "name": "Seiza star removal model",
                },
            ])
        );
        for (model, installed, first) in [
            (Model::Noise, "noise-v1", GRAIN),
            (Model::Sharpen, "sharpen-v1", STARS),
        ] {
            let name = model.name();
            let tool = ModelTool::with_engine(Fixed::new(Ok(identity(installed))), model, 2);
            assert_eq!(tool.tool().key, model.tool());
            let schema = tool.schema(model.tool()).unwrap();
            assert_eq!(schema["key"], model.tool());
            assert_eq!(schema["name"], name);
            assert_eq!(schema["cli_version"], identity(installed).version());
            assert_eq!(schema["parameters"][0]["name"], first);
            assert!(tool.schema("nxt").is_err());
            // What is missing is said in a person's words, with where to
            // get it.
            for (problem, said) in [
                (
                    RUNTIME_MISSING,
                    "ONNX Runtime, which runs the model, is not on this computer",
                ),
                (
                    model.missing(),
                    "the model's files are not on this computer",
                ),
            ] {
                let missing = ModelTool::with_engine(Fixed::new(Err(problem.into())), model, 0);
                let why = missing.schema(model.tool()).unwrap_err();
                assert!(why.starts_with(&format!("The {name} cannot run here")));
                assert!(why.contains(said), "{why}");
                assert!(
                    why.contains("Settings › Processing › Processing tools"),
                    "{why}"
                );
            }
            let broken =
                ModelTool::with_engine(Fixed::new(Err("the library is damaged".into())), model, 0);
            assert_eq!(
                broken.schema(model.tool()).unwrap_err(),
                format!("The {name} cannot run here: the library is damaged")
            );
        }
        // A computer with one model does not offer the other.
        let other = ModelTool::with_engine(Fixed::new(Ok(identity("noise-v1"))), Model::Sharpen, 0);
        let why = other.schema(SHARPEN_TOOL).unwrap_err();
        assert!(
            why.contains("the model's files are not on this computer"),
            "{why}"
        );
    }

    #[test]
    fn the_tool_runs_a_stored_step_s_settings_on_its_own_threads() {
        let engine = Fixed::new(Ok(identity("noise-v1")));
        let tool = ModelTool::with_engine(engine.clone(), Model::Noise, 3);
        let image = LinearImage::new(2, 1, 1, vec![1.0, 4.0]).unwrap();
        let ran = tool
            .run(
                TOOL,
                &serde_json::json!({ "grain": 0.5 }),
                &image,
                &|_| {},
                &|| false,
            )
            .unwrap();
        assert_eq!(ran.data, [0.5, 2.0]);
        assert_eq!(engine.threads.load(std::sync::atomic::Ordering::SeqCst), 3);
        // No settings keeps the schema's defaults.
        let defaults = tool
            .run(TOOL, &serde_json::Value::Null, &image, &|_| {}, &|| false)
            .unwrap();
        assert!((defaults.data[0] - 0.3).abs() < 1e-6);
        // Settings the schema does not have, or out of range, are refused.
        for refused in [
            serde_json::json!({ "strength": 1.0 }),
            serde_json::json!({ "stars": 0.5 }),
            serde_json::json!({ "grain": "much" }),
            serde_json::json!({ "grain": 1.5 }),
            serde_json::json!([0.5]),
        ] {
            assert!(tool
                .run(TOOL, &refused, &image, &|_| {}, &|| false)
                .is_err());
        }
        assert!(tool
            .run("nxt", &serde_json::Value::Null, &image, &|_| {}, &|| false)
            .is_err());
        // A step planned with another model does not run under its version.
        let request = tool.request(&serde_json::Value::Null).unwrap();
        let other = identity("noise-v2").version();
        let refused = tool
            .run_request(&request, Some(&other), &image, &|_| {}, &|| false)
            .unwrap_err();
        assert!(
            refused.contains("noise-v2") && refused.contains("noise-v1"),
            "{refused}"
        );
        let planned = identity("noise-v1").version();
        assert!(tool
            .run_request(&request, Some(&planned), &image, &|_| {}, &|| false)
            .is_ok());
        // A stop is heard.
        assert!(tool
            .run(TOOL, &serde_json::Value::Null, &image, &|_| {}, &|| true)
            .is_err());
    }

    #[test]
    fn the_sharpen_tool_runs_with_its_card_s_shares_unless_a_step_sets_them() {
        let engine = Fixed::new(Ok(identity("sharpen-v1")));
        let tool = ModelTool::with_engine(engine.clone(), Model::Sharpen, 2);
        let image = LinearImage::new(2, 1, 1, vec![1.0, 4.0]).unwrap();
        let run = |settings: serde_json::Value| {
            tool.run(SHARPEN_TOOL, &settings, &image, &|_| {}, &|| false)
        };
        // The stand-in multiplies by the stars' share: the card's is 0.5.
        assert_eq!(run(serde_json::Value::Null).unwrap().data, [0.5, 2.0]);
        assert_eq!(engine.threads.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(
            run(serde_json::json!({ "stars": 0.25, "hold_noise": 1.0 }))
                .unwrap()
                .data,
            [0.25, 1.0]
        );
        // A share sharper than the model was trained for, a hold below 0
        // and the noise model's settings are refused.
        for refused in [
            serde_json::json!({ "stars": 0.1 }),
            serde_json::json!({ "rest": 1.5 }),
            serde_json::json!({ "rolloff": -1.0 }),
            serde_json::json!({ "grain": 0.5 }),
        ] {
            assert!(run(refused.clone()).is_err(), "{refused}");
        }
        // The noise model's key is another tool's.
        assert!(tool
            .run(TOOL, &serde_json::Value::Null, &image, &|_| {}, &|| false)
            .is_err());
    }

    /// A real run of each installed model, for a computer that has the
    /// downloads where PSF Guard puts them (or in
    /// `PSF_GUARD_NOISE_MODEL_DIR`):
    /// `cargo test -p psf-studio-core --features noise-model the_real_models -- --ignored --nocapture`.
    /// The image is a field of stars on a faint gradient with grain a
    /// pixel wide, since the sharpen model measures the stars. On a
    /// computer with Apple's GPU and Neural Engine, each model also runs on
    /// both at once, over an image of several tiles.
    #[test]
    #[ignore = "needs ONNX Runtime and a model"]
    fn the_real_models_run_through_the_tool() {
        let field = |width: usize, height: usize| {
            let mut data: Vec<f32> = (0..width * height)
                .map(|at| {
                    let (x, y) = (at % width, at / width);
                    let mut hashed = (x as u64) << 32 | y as u64;
                    hashed = (hashed ^ (hashed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                    hashed = (hashed ^ (hashed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                    let grain = ((hashed >> 40) as f32 / (1_u64 << 24) as f32 - 0.5) * 0.004;
                    0.05 + 0.02 * x as f32 / width as f32 + grain
                })
                .collect();
            // Round stars 4 pixels wide at half height, 48 pixels apart.
            let sigma = 4.0_f32 / 2.355;
            for star_y in (24..height).step_by(48) {
                for star_x in (24..width).step_by(48) {
                    let peak = 0.1 + 0.4 * ((star_x * 7 + star_y * 13) % 17) as f32 / 17.0;
                    for y in star_y - 12..star_y + 12 {
                        for x in star_x - 12..star_x + 12 {
                            let (dx, dy) = (x as f32 - star_x as f32, y as f32 - star_y as f32);
                            data[y * width + x] +=
                                peak * (-(dx * dx + dy * dy) / (2.0 * sigma * sigma)).exp();
                        }
                    }
                }
            }
            LinearImage::new(width, height, 1, data).unwrap()
        };
        // The grain: the median difference between neighbours.
        let spread = |image: &LinearImage| {
            let mut differences: Vec<f32> = image
                .data
                .windows(2)
                .step_by(7)
                .map(|pair| (pair[0] - pair[1]).abs())
                .collect();
            differences.sort_by(f32::total_cmp);
            differences[differences.len() / 2]
        };
        // A star's height above the sky beside it.
        let star = |image: &LinearImage| {
            image.data[24 * image.width + 24 + 48] - image.data[24 * image.width + 24 + 48 + 20]
        };
        // Both engines share an image's tiles, so that run has several.
        let mut runs = vec![(false, field(768, 768))];
        if computer_has_both_engines() {
            runs.push((true, field(2304, 1536)));
        }
        let mut ran = 0;
        for (both, image) in &runs {
            for model in Model::ALL {
                let config = Config::new(None, true).with_both_engines(*both);
                let tool = ModelTool::new(config, model, 0);
                let schema = match tool.tool_schema(model.tool()) {
                    Ok(schema) => schema,
                    Err(why) => {
                        println!("not run: {why}");
                        continue;
                    }
                };
                ran += 1;
                let version = display_version(&schema.cli_version);
                println!("runs {version}");
                // A model with one graph, as the star removal model has,
                // runs on the GPU alone whatever the setting.
                let on_both = *both
                    && Config::new(None, true)
                        .bundle(model)
                        .is_ok_and(|bundle| model_runs_on_both_engines(&bundle));
                assert_eq!(
                    version.contains(&format!(" {BOTH_ENGINES} ")),
                    on_both,
                    "{version}"
                );
                let started = std::time::Instant::now();
                if model == Model::Starless {
                    // The model is found, and the field is refused: it
                    // has no plate solution to list the catalog's stars
                    // with. A run on a solved stack is checked in PSF
                    // Studio.
                    let request = tool.request(&serde_json::Value::Null).unwrap();
                    let refused = tool
                        .remove_stars(&request, None, image, &[], &|_| {}, &|| false)
                        .unwrap_err();
                    println!("{}: {refused}", model.name());
                    assert_eq!(refused, NO_PLATE_SOLUTION);
                    continue;
                }
                let after = tool
                    .run(
                        model.tool(),
                        &serde_json::Value::Null,
                        image,
                        &|_| {},
                        &|| false,
                    )
                    .unwrap();
                println!(
                    "{}: {}×{} in {:.2} s; median neighbour difference {} before, {} after; a \
                     star's height {} before, {} after",
                    model.name(),
                    image.width,
                    image.height,
                    started.elapsed().as_secs_f64(),
                    spread(image),
                    spread(&after),
                    star(image),
                    star(&after)
                );
                assert_eq!((after.width, after.height), (image.width, image.height));
                match model {
                    Model::Noise => assert!(spread(&after) < spread(image)),
                    Model::Sharpen => assert!(star(&after) > star(image)),
                    Model::Starless => unreachable!("the star removal model ran above"),
                }
            }
        }
        assert!(ran > 0, "no model is installed");
    }

    fn request(tool: &str, parameters: &[(&str, ExternalParameterValue)]) -> ExternalToolRequest {
        ExternalToolRequest {
            tool: tool.into(),
            parameters: parameters
                .iter()
                .map(|(name, value)| (name.to_string(), *value))
                .collect(),
            device: None,
        }
    }

    #[test]
    fn a_step_keeps_the_schema_s_defaults_for_what_it_leaves_out() {
        assert_eq!(
            Amounts::from_request(&request(TOOL, &[])).unwrap(),
            Amounts {
                grain: 0.7,
                mottle: 0.9
            }
        );
        assert_eq!(
            Amounts::from_request(&request(
                TOOL,
                &[
                    (GRAIN, ExternalParameterValue::Float(0.25)),
                    (MOTTLE, ExternalParameterValue::Int(1)),
                ]
            ))
            .unwrap(),
            Amounts {
                grain: 0.25,
                mottle: 1.0
            }
        );
        let refused = Amounts::from_request(&request(
            TOOL,
            &[(GRAIN, ExternalParameterValue::Float(1.5))],
        ))
        .unwrap_err();
        assert!(refused.contains("outside"), "{refused}");

        // The sharpen model's defaults are its card's.
        let sharpen = identity("sharpen-v1");
        assert_eq!(
            Settings::from_request(&sharpen, &request(SHARPEN_TOOL, &[])).unwrap(),
            Settings::Sharpen(Sharpening {
                stars: 0.5,
                rest: 0.75,
                rolloff: 0.0,
                hold_noise: 0.0
            })
        );
        assert_eq!(
            Settings::from_request(
                &sharpen,
                &request(
                    SHARPEN_TOOL,
                    &[
                        (REST, ExternalParameterValue::Int(1)),
                        (ROLLOFF, ExternalParameterValue::Float(1.5)),
                    ]
                )
            )
            .unwrap(),
            Settings::Sharpen(Sharpening {
                stars: 0.5,
                rest: 1.0,
                rolloff: 1.5,
                hold_noise: 0.0
            })
        );
        let refused = Settings::from_request(
            &sharpen,
            &request(SHARPEN_TOOL, &[(STARS, ExternalParameterValue::Float(0.2))]),
        )
        .unwrap_err();
        assert!(
            refused.contains("Seiza sharpen model: stars = 0.2 is outside [0.25, 1]"),
            "{refused}"
        );
        // The settings of each model are the ones its identity gives.
        assert_eq!(
            Settings::from_request(&identity("noise-v1"), &request(TOOL, &[]))
                .unwrap()
                .kind(),
            Model::Noise
        );
        // A schema gives what its identity gives: the server plans a step
        // with a worker's schema.
        for (model, tool) in [("noise-v1", TOOL), ("sharpen-v1", SHARPEN_TOOL)] {
            let identity = identity(model);
            let asked = request(tool, &[]);
            assert_eq!(
                Settings::from_schema(&identity.schema(), &asked).unwrap(),
                Settings::from_request(&identity, &asked).unwrap()
            );
        }
        let too_sharp = request(SHARPEN_TOOL, &[(REST, ExternalParameterValue::Float(0.2))]);
        assert!(Settings::from_schema(&sharpen.schema(), &too_sharp).is_err());
        let mut unknown = sharpen.schema();
        unknown.key = "bxt".into();
        assert!(Settings::from_schema(&unknown, &request("bxt", &[])).is_err());
    }

    #[test]
    fn a_task_s_settings_are_written_under_each_model_s_own_name() {
        let noise = Settings::Noise(Amounts {
            grain: 0.5,
            mottle: 1.0,
        });
        // A noise model task has always carried `amounts`.
        assert_eq!(
            serde_json::to_value(noise).unwrap(),
            serde_json::json!({ "amounts": { "grain": 0.5, "mottle": 1.0 } })
        );
        let sharpen = Settings::Sharpen(Sharpening {
            stars: 0.5,
            rest: 0.75,
            rolloff: 0.0,
            hold_noise: 1.0,
        });
        let written = serde_json::to_value(sharpen).unwrap();
        assert_eq!(written["sharpen"]["stars"], 0.5);
        assert_eq!(
            serde_json::from_value::<Settings>(written).unwrap(),
            sharpen
        );
    }

    #[test]
    fn the_schema_version_carries_every_part_of_the_identity() {
        for model in ["noise-v1-d33", "sharpen-v1-s102"] {
            let identity = identity(model);
            let version = identity.version();
            for (part, changed) in [
                (
                    "model",
                    Identity {
                        model: format!("{model}-b"),
                        ..identity.clone()
                    },
                ),
                (
                    "card",
                    Identity {
                        card_sha256: "d".repeat(64),
                        ..identity.clone()
                    },
                ),
                (
                    "output version",
                    Identity {
                        output_version: "0.2.0".into(),
                        ..identity.clone()
                    },
                ),
                (
                    "backend",
                    Identity {
                        backend: "coreml-gpu".into(),
                        ..identity.clone()
                    },
                ),
                (
                    "precision",
                    Identity {
                        precision: "f16".into(),
                        ..identity.clone()
                    },
                ),
                (
                    "ONNX Runtime",
                    Identity {
                        runtime: "1.32.0".into(),
                        ..identity.clone()
                    },
                ),
            ] {
                assert_ne!(changed.version(), version, "{model}: {part}");
            }
            assert_eq!(identity.schema().cli_version, version);
            assert!(identity.schema().licensed);
        }
        assert_eq!(
            display_version(&identity("noise-v1-d33").version()),
            "noise-v1-d33 cpu f32, seiza-model 0.1.0, band scale 5, ONNX Runtime 1.31.1"
        );
        assert_eq!(
            display_version(&identity("sharpen-v1-s102").version()),
            "sharpen-v1-s102 cpu f32, seiza-model 0.1.0, ONNX Runtime 1.31.1"
        );
        let parameters = |model: &str| -> Vec<String> {
            identity(model)
                .schema()
                .parameters
                .into_iter()
                .map(|parameter| parameter.name)
                .collect()
        };
        let noise = identity("noise-v1-d33").schema();
        assert_eq!(noise.key, TOOL);
        assert_eq!(parameters("noise-v1-d33"), [GRAIN, MOTTLE]);
        let sharpen = identity("sharpen-v1-s102").schema();
        assert_eq!(sharpen.key, SHARPEN_TOOL);
        assert_eq!(sharpen.name, SHARPEN_NAME);
        assert_eq!(
            parameters("sharpen-v1-s102"),
            [STARS, REST, ROLLOFF, HOLD_NOISE]
        );
        // The shares default to the card's, from the sharpest it was
        // trained for to 1; each hold defaults to 0, which keeps every
        // change.
        let kinds: Vec<ExternalParameterKind> = sharpen
            .parameters
            .iter()
            .map(|parameter| parameter.kind.clone())
            .collect();
        assert!(matches!(
            kinds[0],
            ExternalParameterKind::Float { default, min, max }
                if default == 0.5 && min == 0.25 && max == 1.0
        ));
        assert!(matches!(
            kinds[1],
            ExternalParameterKind::Float { default, min, max }
                if default == 0.75 && min == 0.25 && max == 1.0
        ));
        for hold in &kinds[2..] {
            assert!(matches!(
                hold,
                ExternalParameterKind::Float { default, min, .. } if *default == 0.0 && *min == 0.0
            ));
        }
        assert_eq!(sharpen.parameters[3].flag.as_deref(), Some("--hold-noise"));
    }

    #[test]
    fn an_identity_from_before_the_sharpen_model_reads_as_the_noise_model_s() {
        let written = serde_json::to_value(identity("noise-v1")).unwrap();
        assert!(written.get("sharpen").is_none(), "{written}");
        let read: Identity = serde_json::from_value(written).unwrap();
        assert_eq!(read.kind(), Model::Noise);
        let sharpen = identity("sharpen-v1");
        let read: Identity =
            serde_json::from_value(serde_json::to_value(&sharpen).unwrap()).unwrap();
        assert_eq!(read, sharpen);
        assert_eq!(read.kind(), Model::Sharpen);
        // What a machine reported before the sharpen model has no state
        // for it.
        let installed: Installed =
            serde_json::from_value(serde_json::json!({ "model": "noise-v1", "folder": "/x" }))
                .unwrap();
        assert_eq!(
            installed.state(Model::Noise).model.as_deref(),
            Some("noise-v1")
        );
        assert_eq!(installed.state(Model::Sharpen), ModelState::default());
    }

    #[test]
    fn the_library_inside_a_macos_app_is_found_from_its_program() {
        let folder = tempfile::tempdir().unwrap();
        let contents = folder.path().join("PSF Guard.app/Contents");
        let program = contents.join("MacOS/psf-guard");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        assert_eq!(library_in_app(&program), None);
        // The PSF Studio inside the app has one.
        let studio = contents.join("Helpers/PSF Studio.app/Contents/Frameworks");
        std::fs::create_dir_all(&studio).unwrap();
        std::fs::write(studio.join(LIBRARY_FILE), b"studio's").unwrap();
        assert_eq!(library_in_app(&program), Some(studio.join(LIBRARY_FILE)));
        // The app's own comes first.
        let own = contents.join("Frameworks");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join(LIBRARY_FILE), b"the app's").unwrap();
        assert_eq!(library_in_app(&program), Some(own.join(LIBRARY_FILE)));
    }

    fn config_at(folder: &Path) -> Config {
        Config {
            onnxruntime: None,
            folder: folder.to_path_buf(),
            more_models: None,
            star_catalog: None,
            object_catalog: None,
            use_gpu: true,
            both_engines: false,
            program: PSF_GUARD.into(),
        }
    }

    #[test]
    fn a_set_path_is_the_library_or_its_folder_and_never_falls_through() {
        let folder = tempfile::tempdir().unwrap();
        let config = |onnxruntime: Option<PathBuf>| Config {
            onnxruntime,
            ..config_at(&folder.path().join("downloads"))
        };
        // Nothing set and nothing downloaded.
        let missing = config(None).library();
        if std::env::var_os("SEIZA_ONNXRUNTIME").is_none() {
            assert_eq!(missing.unwrap_err(), "ONNX Runtime is not installed");
        }
        // A release archive unpacks to `lib/<library>`.
        let lib = folder.path().join("onnxruntime-1.0").join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join(LIBRARY_FILE), b"library").unwrap();
        for given in [
            lib.join(LIBRARY_FILE),
            lib.clone(),
            lib.parent().unwrap().to_path_buf(),
        ] {
            assert_eq!(
                config(Some(given.clone())).library().unwrap(),
                lib.join(LIBRARY_FILE),
                "{}",
                given.display()
            );
        }
        // A downloaded copy does not stand in for a set path that is wrong.
        let downloaded = folder.path().join("downloads").join("onnxruntime-1.0-a");
        std::fs::create_dir_all(&downloaded).unwrap();
        std::fs::write(
            folder.path().join("downloads").join(CURRENT),
            "onnxruntime-1.0-a",
        )
        .unwrap();
        assert_eq!(config(None).runtime_folder(), downloaded);
        std::fs::write(downloaded.join(LIBRARY_FILE), b"library").unwrap();
        let wrong = config(Some(folder.path().join("nowhere")))
            .library()
            .unwrap_err();
        assert!(wrong.contains("nowhere"), "{wrong}");
        if std::env::var_os("SEIZA_ONNXRUNTIME").is_none() {
            assert_eq!(
                config(None).library().unwrap(),
                downloaded.join(LIBRARY_FILE)
            );
        }
    }

    #[test]
    fn a_machine_with_no_model_reports_it_without_opening_onnx_runtime() {
        let folder = tempfile::tempdir().unwrap();
        let engine = SeizaEngine::new(config_at(folder.path()));
        assert_eq!(
            engine.identity(Model::Noise).unwrap_err(),
            "The noise model is not installed"
        );
        assert_eq!(
            engine.identity(Model::Sharpen).unwrap_err(),
            "The sharpen model is not installed"
        );
        let installed = engine.installed();
        assert_eq!(installed.model, None);
        assert_eq!(
            installed.model_problem.as_deref(),
            Some("The noise model is not installed")
        );
        assert_eq!(installed.identity, None);
        assert_eq!(
            installed.sharpen,
            ModelState {
                problem: Some("The sharpen model is not installed".into()),
                ..Default::default()
            }
        );
        assert_eq!(installed.runtime_version, None);
    }

    /// Writes the card of a model named `name` under `models`: a sharpen
    /// model's when `sharpen` is set, else a noise model's. A card is
    /// enough for a store to find the model.
    fn write_card(models: &Path, name: &str, sharpen: bool) {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/models");
        let card = std::fs::read_to_string(fixtures.join(if sharpen {
            "sharpen-card.json"
        } else {
            "noise-card.json"
        }))
        .unwrap();
        let folder = models.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("card.json"), card.replace("NAME", name)).unwrap();
    }

    /// A noise model in a folder of its own whose card lists the backends
    /// `parity` and has a graph at each of `precisions`.
    fn bundle_with(parity: &[&str], precisions: &[&str]) -> seiza_model::ModelBundle {
        let folder = tempfile::tempdir().unwrap();
        let config = config_at(folder.path());
        write_card(&config.models(), "noise-test", false);
        let path = config.models().join("noise-test").join("card.json");
        let mut card: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let graph = card["graphs"][0].clone();
        card["graphs"] = precisions
            .iter()
            .map(|precision| {
                let mut graph = graph.clone();
                graph["precision"] = (*precision).into();
                graph["file"] = format!("model-{precision}.onnx").into();
                graph
            })
            .collect();
        card["parity"] = parity.iter().copied().collect();
        std::fs::write(&path, card.to_string()).unwrap();
        config.bundle(Model::Noise).unwrap()
    }

    #[test]
    fn a_model_runs_on_both_engines_when_its_card_allows_them_and_it_has_both_graphs() {
        // A card that lists no backend allows every one.
        assert!(model_runs_on_both_engines(&bundle_with(
            &[],
            &["f32", "f16"]
        )));
        assert!(model_runs_on_both_engines(&bundle_with(
            &["coreml-gpu", "coreml-gpu+neural-engine"],
            &["f32", "f16"]
        )));
        // The GPU runs the f32 graph and the Neural Engine the f16 one.
        assert!(!model_runs_on_both_engines(&bundle_with(&[], &["f32"])));
        assert!(!model_runs_on_both_engines(&bundle_with(&[], &["f16"])));
        // A card that lists backends without this one does not allow it.
        assert!(!model_runs_on_both_engines(&bundle_with(
            &["coreml-gpu", "neural-engine"],
            &["f32", "f16"]
        )));
    }

    #[test]
    fn a_model_stays_on_the_cpu_with_the_gpu_off_whatever_both_engines_asks() {
        let folder = tempfile::tempdir().unwrap();
        let config = Config {
            use_gpu: false,
            both_engines: true,
            ..config_at(folder.path())
        };
        let bundle = bundle_with(&[], &["f32", "f16"]);
        // The GPU switch is read first, so ONNX Runtime is never opened.
        let options = SeizaEngine::options(folder.path().join("no-library"));
        assert_eq!(
            SeizaEngine::new(config).backend(&bundle, &options),
            Ok(seiza_model::Backend::Cpu)
        );
        assert!(!Config::new(None, true).both_engines);
        assert!(Config::new(None, true).with_both_engines(true).both_engines);
    }

    #[test]
    fn each_model_is_found_by_what_its_card_says_it_does() {
        let folder = tempfile::tempdir().unwrap();
        let config = config_at(folder.path());
        write_card(&config.models(), "noise-test", false);
        assert_eq!(
            config.bundle(Model::Noise).unwrap().card().name,
            "noise-test"
        );
        // A noise model is not a sharpen model.
        assert_eq!(
            config.bundle(Model::Sharpen).unwrap_err(),
            SHARPEN_MODEL_MISSING
        );
        write_card(&config.models(), "sharpen-test", true);
        assert_eq!(
            config.bundle(Model::Sharpen).unwrap().card().name,
            "sharpen-test"
        );
        assert_eq!(
            config.bundle(Model::Noise).unwrap().card().name,
            "noise-test"
        );
        // What is on disk lists both without opening ONNX Runtime.
        let on_disk = SeizaEngine::new(config.clone()).on_disk();
        assert_eq!(on_disk.model.as_deref(), Some("noise-test"));
        assert_eq!(on_disk.sharpen.model.as_deref(), Some("sharpen-test"));
        // Two models of one kind are a problem, said as Seiza says it.
        write_card(&config.models(), "sharpen-other", true);
        let several = config.bundle(Model::Sharpen).unwrap_err();
        assert!(several.contains("several sharpening models"), "{several}");
    }

    #[test]
    fn a_model_the_first_folder_lacks_is_read_from_the_second() {
        let (own, server) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let config = Config {
            more_models: Some(server.path().join("models")),
            star_catalog: None,
            object_catalog: None,
            ..config_at(own.path())
        };
        assert_eq!(
            config.bundle(Model::Sharpen).unwrap_err(),
            SHARPEN_MODEL_MISSING
        );
        // The second folder has the sharpen model and the first the noise
        // model: each is read where it is.
        write_card(&server.path().join("models"), "sharpen-there", true);
        write_card(&config.models(), "noise-here", false);
        let sharpen = config.bundle(Model::Sharpen).unwrap();
        assert_eq!(sharpen.card().name, "sharpen-there");
        assert!(sharpen.root().starts_with(server.path()));
        assert!(config
            .bundle(Model::Noise)
            .unwrap()
            .root()
            .starts_with(own.path()));
        // The first folder's own copy comes first.
        write_card(&config.models(), "sharpen-here", true);
        assert_eq!(
            config.bundle(Model::Sharpen).unwrap().card().name,
            "sharpen-here"
        );
    }
}
