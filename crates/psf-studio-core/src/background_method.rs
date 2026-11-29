//! The methods of a Background extraction step, as its settings hold them.
//!
//! A step's settings are a [`crate::color::StackBackgroundExtraction`]. Its
//! method is which of Seiza's models `config.model` is:
//!
//! - **Surface**: a polynomial or radial-basis surface through sample
//!   windows, chosen automatically. The method PSF Guard has always had.
//! - **Multiscale**: Seiza's multiscale model of the image's own
//!   background, which follows a gradient no low polynomial does and passes
//!   under stars and objects smaller than its scale.
//!
//! PSF Studio's controls read and write the settings through these
//! functions, and PSF Guard's settings take the same shape, so the two
//! agree.

use serde_json::{json, Value};

/// How a Background extraction step models the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Surface,
    Multiscale,
}

impl Method {
    pub const ALL: [Method; 2] = [Self::Surface, Self::Multiscale];

    /// The method as a person reads it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Surface => "Surface",
            Self::Multiscale => "Multiscale",
        }
    }
}

/// One setting of the multiscale model: its key in `config.model`, its
/// label, the ends of its slider, and the value a new model starts with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setting {
    pub key: &'static str,
    pub label: &'static str,
    pub low: f64,
    pub high: f64,
    pub start: f64,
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
        start: 0.125,
        by_ratio: true,
    },
    Setting {
        key: "smoothness",
        label: "Smoothness",
        low: 0.0,
        high: 1.0,
        start: 0.5,
        by_ratio: false,
    },
    Setting {
        key: "protection",
        label: "Object protection",
        low: 0.0,
        high: 1.0,
        start: 1.0,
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
    if settings["config"]["model"]["kind"] == "multiscale" {
        Method::Multiscale
    } else {
        Method::Surface
    }
}

/// The surface model a step returns to: the one PSF Guard's default color
/// settings start a background extraction with.
fn surface_model() -> Value {
    serde_json::from_str::<Value>(crate::DEFAULT_COLOR_SETTINGS)
        .ok()
        .map(|settings| settings["background_extraction"]["config"]["model"].clone())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({ "kind": "automatic" }))
}

/// Sets a step's method. A step that already has the method keeps its
/// settings.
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
    settings["config"]["model"] = match to {
        Method::Surface => surface_model(),
        Method::Multiscale => {
            let mut model = json!({ "kind": "multiscale" });
            for setting in SETTINGS {
                model[setting.key] = setting.start.into();
            }
            model
        }
    };
}

/// One setting of a step's multiscale model, or the value it starts with.
pub fn value(settings: &Value, setting: &Setting) -> f64 {
    settings["config"]["model"][setting.key]
        .as_f64()
        .unwrap_or(setting.start)
}

/// Sets one setting of a step's multiscale model, within its range. Does
/// nothing to a step with another model.
pub fn set_value(settings: &mut Value, setting: &Setting, value: f64) {
    if method(settings) == Method::Multiscale {
        settings["config"]["model"][setting.key] = value.clamp(setting.low, setting.high).into();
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
    fn a_slider_reaches_both_ends_of_every_setting() {
        for (index, setting) in SETTINGS.iter().enumerate() {
            assert!((setting.at(0.0) - setting.low).abs() < 1e-12);
            assert!((setting.at(1.0) - setting.high).abs() < 1e-12);
            for value in [setting.low, setting.start, setting.high] {
                let back = setting.at(setting.position(value));
                assert!((back - value).abs() < 1e-9, "{} {value}", setting.key);
            }
            // Seiza takes each end of each range.
            for end in [setting.low, setting.high] {
                let mut values = SETTINGS.map(|setting| setting.start);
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
}
