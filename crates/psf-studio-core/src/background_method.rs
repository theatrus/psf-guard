//! The methods of a Background extraction step, as its settings hold them.
//!
//! A step's settings are a [`crate::color::StackBackgroundExtraction`]. Its
//! method is which of Seiza's models `config.model` is, or the tool that
//! does the extraction in Seiza's place:
//!
//! - **Surface**: a polynomial or radial-basis surface through sample
//!   windows, chosen automatically. The method PSF Guard has always had.
//! - **Multiscale**: Seiza's multiscale model of the image's own
//!   background, which follows a gradient no low polynomial does and passes
//!   under stars and objects smaller than its scale. With a **reference
//!   image**, the model is of what the image has and the reference has
//!   not.
//! - **GraXpert**: GraXpert's AI background model, run through the
//!   processing tools ([`crate::tools::graxpert`]).
//!
//! PSF Studio's controls read and write the settings through these
//! functions, and PSF Guard's settings take the same shape, so the two
//! agree. The tool and the reference image are two keys beside PSF Guard's
//! settings, [`TOOL_KEY`] and [`REFERENCE_KEY`], which PSF Guard's color
//! previews read past: there GraXpert is a step of a channel's tool chain,
//! and a reference image is not offered.

use crate::studio::LayerFile;
use crate::tools::graxpert;
use serde_json::{json, Value};

/// The key of the tool that extracts the background in place of Seiza's
/// model, as one step of a tool chain: `{"provider": "graxpert",
/// "parameters": {...}}`.
pub const TOOL_KEY: &str = "tool";

/// The key of the reference image a multiscale fit is made against: the
/// file as a file layer records one, kept in the picture's files folder
/// under the name its content gives it, and under
/// [`REFERENCE_SOLUTION_KEY`] the file's plate solution when its header
/// has none.
pub const REFERENCE_KEY: &str = "reference";

/// The key, in a step's reference image, of the plate solution made of
/// the file from its stars: a kept solve, as
/// `crate::calibration::KeptSolve` writes one. A file whose header gives
/// its plate solution has none here.
pub const REFERENCE_SOLUTION_KEY: &str = "solution";

/// How a Background extraction step models the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Surface,
    Multiscale,
    GraXpert,
}

impl Method {
    pub const ALL: [Method; 3] = [Self::Surface, Self::Multiscale, Self::GraXpert];

    /// The method as a person reads it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Surface => "Surface",
            Self::Multiscale => "Multiscale",
            Self::GraXpert => graxpert::NAME,
        }
    }
}

/// GraXpert's Smoothing, as a slider: its key in the tool's parameters, and
/// GraXpert's own range. Its default is [`graxpert::Settings`]'s.
pub const GRAXPERT_SMOOTHING: Setting = Setting {
    key: graxpert::SMOOTHING,
    label: "Smoothing",
    low: 0.0,
    high: 1.0,
    by_ratio: false,
};

/// One setting of the multiscale model: its key in `config.model`, its
/// label, and the ends of its slider. The value a new model starts with is
/// Seiza's: see [`crate::studio::starting_multiscale_background`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setting {
    pub key: &'static str,
    pub label: &'static str,
    pub low: f64,
    pub high: f64,
    /// Whether the slider moves the value by ratio, not by difference: a
    /// scale of a sixty-fourth and one of a half are both worth reaching.
    pub by_ratio: bool,
}

/// The multiscale model's settings, in the order the controls list them.
/// The ranges are Seiza's.
pub const SETTINGS: [Setting; 3] = [
    Setting {
        key: "scale",
        label: "Scale",
        low: 1.0 / 64.0,
        high: 0.5,
        by_ratio: true,
    },
    Setting {
        key: "smoothness",
        label: "Smoothness",
        low: 0.0,
        high: 1.0,
        by_ratio: false,
    },
    Setting {
        key: "protection",
        label: "Object protection",
        low: 0.0,
        high: 1.0,
        by_ratio: false,
    },
];

impl Setting {
    /// The value at a slider position from 0 to 1.
    pub fn at(&self, position: f64) -> f64 {
        let position = position.clamp(0.0, 1.0);
        if self.by_ratio {
            self.low * (self.high / self.low).powf(position)
        } else {
            self.low + (self.high - self.low) * position
        }
    }

    /// The slider position of a value.
    pub fn position(&self, value: f64) -> f64 {
        let value = value.clamp(self.low, self.high);
        if self.by_ratio {
            (value / self.low).ln() / (self.high / self.low).ln()
        } else {
            (value - self.low) / (self.high - self.low)
        }
    }

    /// The value as the controls show it.
    pub fn words(&self, value: f64) -> String {
        match self.key {
            // A share of the frame's longest side.
            "scale" => format!("{} {:.1} %", self.label, 100.0 * value),
            _ => format!("{} {:.0} %", self.label, 100.0 * value),
        }
    }
}

/// The method a step's settings hold.
pub fn method(settings: &Value) -> Method {
    if settings[TOOL_KEY]["provider"] == graxpert::KEY {
        Method::GraXpert
    } else if settings["config"]["model"]["kind"] == "multiscale" {
        Method::Multiscale
    } else {
        Method::Surface
    }
}

/// Sets a step's method. A step that already has the method keeps its
/// settings. A reference image belongs to the multiscale method, and goes
/// when the step takes another.
pub fn set_method(settings: &mut Value, to: Method) {
    if !settings.is_object() {
        *settings = json!({});
    }
    if !settings["config"].is_object() {
        settings["config"] = json!({});
    }
    if method(settings) == to && settings["config"]["model"].is_object() {
        return;
    }
    let Some(map) = settings.as_object_mut() else {
        return;
    };
    if to != Method::Multiscale {
        map.remove(REFERENCE_KEY);
    }
    if to == Method::GraXpert {
        // Seiza's model stays as it was: the step returns to it when a
        // person chooses Surface or Multiscale again.
        map.insert(
            TOOL_KEY.to_string(),
            json!({ "provider": graxpert::KEY, "parameters": {} }),
        );
        return;
    }
    let was_tool = map.remove(TOOL_KEY).is_some();
    if was_tool && method(settings) == to {
        return;
    }
    settings["config"]["model"] = match to {
        // Handled above.
        Method::GraXpert => return,
        // The surface model PSF Guard's default color setup starts with.
        Method::Surface => crate::studio::starting_surface_background(),
        // Seiza's multiscale model, every setting written out.
        Method::Multiscale => crate::studio::starting_multiscale_background(),
    };
}

/// One setting of a step's multiscale model: the step's own, or the value
/// Seiza fits the model with when the step leaves the setting out.
pub fn value(settings: &Value, setting: &Setting) -> f64 {
    settings["config"]["model"][setting.key]
        .as_f64()
        .or_else(|| crate::studio::starting_multiscale_background()[setting.key].as_f64())
        .unwrap_or(setting.low)
}

/// Sets one setting of a step's multiscale model, within its range. Does
/// nothing to a step with another model.
pub fn set_value(settings: &mut Value, setting: &Setting, value: f64) {
    if method(settings) == Method::Multiscale {
        settings["config"]["model"][setting.key] = value.clamp(setting.low, setting.high).into();
    }
}

/// The tool that extracts a step's background in place of Seiza's model,
/// as one step of a tool chain: GraXpert, when that is the method.
pub fn tool(settings: &Value) -> Option<&Value> {
    (method(settings) == Method::GraXpert).then(|| &settings[TOOL_KEY])
}

/// GraXpert's Smoothing in a step's settings, or GraXpert's default.
pub fn smoothing(settings: &Value) -> f64 {
    settings[TOOL_KEY]["parameters"][graxpert::SMOOTHING]
        .as_f64()
        .unwrap_or(graxpert::Settings::default().smoothing)
}

/// Sets GraXpert's Smoothing, from 0 to 1. Does nothing to a step with
/// another method.
pub fn set_smoothing(settings: &mut Value, value: f64) {
    if method(settings) == Method::GraXpert {
        settings[TOOL_KEY]["parameters"][graxpert::SMOOTHING] = value.clamp(0.0, 1.0).into();
    }
}

/// Whether GraXpert's background model is divided out of the image. When
/// it is not, the model is subtracted.
pub fn division(settings: &Value) -> bool {
    settings[TOOL_KEY]["parameters"][graxpert::DIVISION]
        .as_bool()
        .unwrap_or(graxpert::Settings::default().division)
}

/// Sets whether GraXpert's background model is divided out. Does nothing
/// to a step with another method.
pub fn set_division(settings: &mut Value, division: bool) {
    if method(settings) == Method::GraXpert {
        settings[TOOL_KEY]["parameters"][graxpert::DIVISION] = division.into();
    }
}

/// The reference image a step's multiscale fit is made against. A step
/// with another method has none.
pub fn reference(settings: &Value) -> Option<LayerFile> {
    if method(settings) != Method::Multiscale {
        return None;
    }
    serde_json::from_value(settings.get(REFERENCE_KEY)?.clone()).ok()
}

/// The plate solution a step keeps with its reference image, for a file
/// whose header has none.
pub fn reference_solution(settings: &Value) -> Option<&Value> {
    if method(settings) != Method::Multiscale {
        return None;
    }
    settings
        .get(REFERENCE_KEY)?
        .get(REFERENCE_SOLUTION_KEY)
        .filter(|solution| !solution.is_null())
}

/// Sets, or with no file removes, the reference image of a step's
/// multiscale fit, with the plate solution made of the file when its
/// header has none. Does nothing to a step with another method.
pub fn set_reference(settings: &mut Value, file: Option<&LayerFile>, solution: Option<&Value>) {
    if method(settings) != Method::Multiscale {
        return;
    }
    let Some(map) = settings.as_object_mut() else {
        return;
    };
    match file.and_then(|file| serde_json::to_value(file).ok()) {
        Some(mut file) => {
            if let Some(solution) = solution {
                file[REFERENCE_SOLUTION_KEY] = solution.clone();
            }
            map.insert(REFERENCE_KEY.to_string(), file);
        }
        None => {
            map.remove(REFERENCE_KEY);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::StackBackgroundExtraction;

    fn default_step() -> Value {
        serde_json::from_str::<Value>(crate::DEFAULT_COLOR_SETTINGS).unwrap()
            ["background_extraction"]
            .clone()
    }

    #[test]
    fn a_step_moves_between_methods_and_stays_readable() {
        let mut settings = default_step();
        assert_eq!(method(&settings), Method::Surface);

        set_method(&mut settings, Method::Multiscale);
        assert_eq!(method(&settings), Method::Multiscale);
        set_value(&mut settings, &SETTINGS[0], 0.25);
        // Choosing the method a step has keeps its settings.
        set_method(&mut settings, Method::Multiscale);
        let read: StackBackgroundExtraction = serde_json::from_value(settings.clone()).unwrap();
        assert_eq!(
            read.config.model,
            seiza_background::ModelConfig::Multiscale {
                scale: 0.25,
                smoothness: 0.5,
                protection: 1.0,
            }
        );
        read.config.validate().unwrap();
        // The regions a person drew stay with the step.
        settings["config"]["protected_regions"] = json!([
            { "kind": "ellipse", "center": [0.5, 0.5], "radii": [0.1, 0.1] }
        ]);

        set_method(&mut settings, Method::Surface);
        assert_eq!(method(&settings), Method::Surface);
        assert_eq!(
            settings["config"]["model"],
            default_step()["config"]["model"]
        );
        assert_eq!(
            settings["config"]["protected_regions"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        // A surface step has no multiscale setting to change.
        let before = settings.clone();
        set_value(&mut settings, &SETTINGS[0], 0.25);
        assert_eq!(settings, before);
    }

    #[test]
    fn graxpert_is_a_method_whose_settings_are_a_tool_step_s() {
        use crate::tools::chain::ProcessingStep;
        let mut settings = default_step();
        set_method(&mut settings, Method::Multiscale);
        set_value(&mut settings, &SETTINGS[0], 0.25);
        assert_eq!(tool(&settings), None);
        // GraXpert's settings change nothing while another method is
        // chosen.
        set_smoothing(&mut settings, 0.5);
        assert_eq!(settings.get(TOOL_KEY), None);

        set_method(&mut settings, Method::GraXpert);
        assert_eq!(method(&settings), Method::GraXpert);
        assert_eq!(smoothing(&settings), 0.0);
        assert!(!division(&settings));
        set_smoothing(&mut settings, 0.4);
        set_division(&mut settings, true);
        set_smoothing(&mut settings, 7.0);
        assert_eq!(smoothing(&settings), 1.0);
        set_smoothing(&mut settings, 0.4);
        // The tool reads as one step of a tool chain, with GraXpert's
        // settings by the names its schema gives them.
        let step: ProcessingStep =
            serde_json::from_value(tool(&settings).unwrap().clone()).unwrap();
        assert_eq!(step.provider, "graxpert");
        assert_eq!(
            step.category(),
            Some(crate::tools::steps::Category::Background)
        );
        let described = crate::tools::graxpert::schema("3.1.0", "1.0.1");
        for name in step.parameters.keys() {
            assert!(
                described
                    .parameters
                    .iter()
                    .any(|parameter| parameter.name == *name),
                "{name}"
            );
        }
        // PSF Guard's settings read past the tool.
        let read: StackBackgroundExtraction = serde_json::from_value(settings.clone()).unwrap();
        assert_eq!(read.strength, 1.0);

        // Back to the method it had, with that method's settings kept.
        set_method(&mut settings, Method::Multiscale);
        assert_eq!(method(&settings), Method::Multiscale);
        assert_eq!(value(&settings, &SETTINGS[0]), 0.25);
        assert_eq!(settings.get(TOOL_KEY), None);
        set_method(&mut settings, Method::GraXpert);
        set_method(&mut settings, Method::Surface);
        assert_eq!(method(&settings), Method::Surface);
        assert_eq!(
            settings["config"]["model"],
            default_step()["config"]["model"]
        );
    }

    #[test]
    fn a_reference_image_belongs_to_the_multiscale_method() {
        use crate::studio::FileStamp;
        let file = LayerFile {
            name: "wide field.fits".into(),
            stamp: FileStamp {
                bytes: 2880,
                modified_nanos: 7,
                sha256: "ab".repeat(32),
            },
            follows: None,
            origin: None,
        };
        let mut settings = default_step();
        // A surface has no reference.
        set_reference(&mut settings, Some(&file), None);
        assert_eq!(reference(&settings), None);
        assert_eq!(settings.get(REFERENCE_KEY), None);

        set_method(&mut settings, Method::Multiscale);
        set_reference(&mut settings, Some(&file), None);
        assert_eq!(reference(&settings), Some(file.clone()));
        assert_eq!(reference_solution(&settings), None);
        // A file with no plate solution in its header keeps the one made
        // of it, beside the file.
        let solution = json!({ "wcs": { "crval": [299.9, 22.7] }, "matched_stars": 80 });
        set_reference(&mut settings, Some(&file), Some(&solution));
        assert_eq!(reference(&settings), Some(file.clone()));
        assert_eq!(reference_solution(&settings), Some(&solution));
        // PSF Guard's settings read past the reference.
        let read: StackBackgroundExtraction = serde_json::from_value(settings.clone()).unwrap();
        read.config.validate().unwrap();
        // Choosing the method again keeps it; another method drops it.
        set_method(&mut settings, Method::Multiscale);
        assert_eq!(reference(&settings), Some(file.clone()));
        set_reference(&mut settings, None, None);
        assert_eq!(settings.get(REFERENCE_KEY), None);
        assert_eq!(reference_solution(&settings), None);
        set_reference(&mut settings, Some(&file), Some(&solution));
        set_method(&mut settings, Method::GraXpert);
        assert_eq!(settings.get(REFERENCE_KEY), None);
        assert_eq!(reference(&settings), None);
        assert_eq!(reference_solution(&settings), None);
    }

    #[test]
    fn a_slider_reaches_both_ends_of_every_setting() {
        // What Seiza starts a multiscale model with.
        let bare = json!({ "config": { "model": { "kind": "multiscale" } } });
        let start = |setting: &Setting| value(&bare, setting);
        for (index, setting) in SETTINGS.iter().enumerate() {
            assert!((setting.at(0.0) - setting.low).abs() < 1e-12);
            assert!((setting.at(1.0) - setting.high).abs() < 1e-12);
            for value in [setting.low, start(setting), setting.high] {
                let back = setting.at(setting.position(value));
                assert!((back - value).abs() < 1e-9, "{} {value}", setting.key);
            }
            // Seiza takes each end of each range.
            for end in [setting.low, setting.high] {
                let mut values = SETTINGS.map(|setting| start(&setting));
                values[index] = end;
                seiza_background::BackgroundConfig {
                    model: seiza_background::ModelConfig::Multiscale {
                        scale: values[0],
                        smoothness: values[1],
                        protection: values[2],
                    },
                    ..Default::default()
                }
                .validate()
                .unwrap();
            }
        }
        assert_eq!(SETTINGS[0].words(0.125), "Scale 12.5 %");
        assert_eq!(SETTINGS[1].words(0.5), "Smoothness 50 %");
    }

    /// A multiscale step that leaves a setting out shows on its slider the
    /// value Seiza fits the model with.
    #[test]
    fn a_slider_shows_the_value_the_model_is_fitted_with() {
        let partial = json!({ "config": { "model": { "kind": "multiscale", "scale": 0.25 } } });
        let read: StackBackgroundExtraction = serde_json::from_value(partial.clone()).unwrap();
        let seiza_background::ModelConfig::Multiscale {
            scale,
            smoothness,
            protection,
        } = read.config.model
        else {
            panic!("not a multiscale model");
        };
        let shown = SETTINGS.map(|setting| value(&partial, &setting));
        assert_eq!(shown, [scale, smoothness, protection]);
        assert_eq!(shown[0], 0.25);
        // A step that changes to the method holds every value written out.
        let mut settings = default_step();
        set_method(&mut settings, Method::Multiscale);
        for setting in SETTINGS {
            assert!(
                settings["config"]["model"][setting.key].is_number(),
                "{}",
                setting.key
            );
        }
    }
}
